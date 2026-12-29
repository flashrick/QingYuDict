//! 调试接口的 HTTP 一侧(架构文档 7.5.3、7.5.4)。
//!
//! 服务跑在自己的线程上,同一时刻只处理一个请求。需要界面的请求变成一条 [`Call`],
//! 用通道发给界面线程,再等它的回复。路由和参数检查是纯函数([`route`]),有单元测试。

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use mcp::http::{self, LoopbackServer, Method, Reply, Request};
use serde_json::{Value, json};

use super::API_VERSION;

/// 请求正文的上限
const MAX_BODY: usize = 1024 * 1024;
/// 普通操作等界面线程的时间
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// 候选词默认列多少条、最多列多少条
const DEFAULT_CANDIDATES: usize = 50;
const MAX_CANDIDATES: usize = 1000;

/// 接口列表(`GET /debug` 的回复)
const ENDPOINTS: &[&str] = &[
    "GET /debug",
    "GET /debug/state?candidates=50&history=50&vocab=50",
    "POST /debug/action/<名称>",
    "POST /debug/wait",
    "POST /debug/eval",
    "GET /debug/screenshot?target=main|popup:<编号>",
    "GET /debug/console?since=<序号>",
    "GET /debug/requests?since=<序号>",
    "GET /debug/online?since=<序号>",
    "POST /debug/options",
    "POST /debug/quit",
];
/// 截图(含编码)最多等多久
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(10);
/// `eval` 的默认等待时间
const DEFAULT_EVAL: Duration = Duration::from_secs(10);
/// `wait` 的默认和最长等待时间、默认的"安静"时间
const DEFAULT_WAIT: Duration = Duration::from_secs(10);
const MAX_WAIT: Duration = Duration::from_secs(60);
const DEFAULT_QUIET: Duration = Duration::from_millis(150);

/// 交给界面线程执行的操作
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    /// 状态里各列表列出前多少项:候选词、查词历史、当前生词本(第 9 阶段 D5)
    State { candidates: usize, history: usize, vocab: usize },
    Action(Action),
    Wait(Wait),
    Eval { script: String, target: Target, timeout: Duration },
    Screenshot(Target),
    /// 改在线服务的地址、禁止联网、超时(`options.online`,只在测试模式,第 7 阶段 D10)
    SetOnline(OnlineOpts),
    /// 在线请求记录里序号大于它的各条
    OnlineLog(u64),
    /// `options.sync`(只在测试模式,第 11 阶段 12.19)
    SetSync(Value),
    Quit,
}

/// `options.online` 的内容。没给的项不变(`timeout_ms` 没给时恢复默认)。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct OnlineOpts {
    /// (哪一家, 地址);已检查过只能是本机地址
    pub endpoints: Vec<(String, String)>,
    /// 把地址恢复成真实地址
    pub reset_endpoints: bool,
    pub block_external: Option<bool>,
    pub timeout_ms: Option<u64>,
}

/// 解析 `options.online`。只在测试模式下可用(待用户决定第 8 条):否则 409。
pub(crate) fn parse_online_options(v: &Value, test_mode: bool) -> Result<OnlineOpts, ApiError> {
    if !test_mode {
        return Err(ApiError::invalid_state("只有测试模式下可以改在线服务的设置"));
    }
    let Value::Object(o) = v else { return Err(ApiError::bad_request("online 应为对象")) };
    let mut out = OnlineOpts::default();
    match o.get("endpoints") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == "default" => out.reset_endpoints = true,
        Some(Value::Object(m)) => {
            for (k, url) in m {
                if !online::Endpoints::NAMES.contains(&k.as_str()) {
                    return Err(ApiError::bad_request(format!("没有这个在线服务: {k}")));
                }
                let url = url.as_str().ok_or_else(|| ApiError::bad_request(format!("{k} 的地址应为字符串")))?;
                online::validate_override(url, test_mode).map_err(|e| ApiError::bad_request(format!("{k}:{e}")))?;
                out.endpoints.push((k.clone(), url.to_string()));
            }
        }
        Some(_) => return Err(ApiError::bad_request("endpoints 应为对象或 \"default\"")),
    }
    out.block_external = match o.get("block_external") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(ApiError::bad_request("block_external 应为 true 或 false")),
    };
    out.timeout_ms = match o.get("timeout_ms") {
        None | Some(Value::Null) => None,
        Some(x) => Some(x.as_u64().filter(|ms| (200..=20000).contains(ms)).ok_or_else(|| {
            ApiError::bad_request("timeout_ms 应为 200 到 20000 的整数")
        })?),
    };
    for k in o.keys() {
        if !["endpoints", "block_external", "timeout_ms"].contains(&k.as_str()) {
            return Err(ApiError::bad_request(format!("online 里没有 {k} 这一项")));
        }
    }
    Ok(out)
}

/// 只在测试模式下可用的操作:`translator_set`(通过调试接口填密钥,待用户决定第 8 条)。
pub(crate) fn gate_action(a: &Action, test_mode: bool) -> Result<(), ApiError> {
    if matches!(a, Action::TranslatorSet { .. }) && !test_mode {
        return Err(ApiError::invalid_state("只有测试模式下可以通过调试接口填写密钥"));
    }
    Ok(())
}

/// 第 10 阶段新增的调试选项(D10),只在测试模式下可用
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Stage10Opts {
    /// 把程序的时钟拨快(毫秒),检查查询次数的 60 秒规则(W-30)
    pub clock_offset_ms: Option<i64>,
    /// 让数据库的写入失败(W-33 在主机上做不了只读文件时用)
    pub db_fail_writes: Option<bool>,
    /// 假时跳过 UI 自动化,逼双击和划词走模拟复制(W-11)
    pub select_uia: Option<bool>,
}

fn parse_stage10_opts(v: &Value, test_mode: bool) -> Result<Stage10Opts, ApiError> {
    let mut o = Stage10Opts::default();
    match v.get("clock_offset_ms") {
        None | Some(Value::Null) => {}
        Some(x) => o.clock_offset_ms = Some(x.as_i64().ok_or_else(|| ApiError::bad_request("clock_offset_ms 应为整数"))?),
    }
    match v.get("db_fail_writes") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => o.db_fail_writes = Some(*b),
        Some(_) => return Err(ApiError::bad_request("db_fail_writes 应为 true 或 false")),
    }
    match v.get("select_uia") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => o.select_uia = Some(*b),
        Some(_) => return Err(ApiError::bad_request("select_uia 应为 true 或 false")),
    }
    // 拨时钟、让写入失败只在测试模式下可以;跳过 UI 自动化不改数据,都可以
    if (o.clock_offset_ms.is_some() || o.db_fail_writes.is_some()) && !test_mode {
        return Err(ApiError::invalid_state("clock_offset_ms、db_fail_writes 只在测试模式下可用"));
    }
    Ok(o)
}

/// 在哪个窗口的页面里执行脚本
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Main,
    Popup(u64),
    /// AI 改句的弹框(第 14 阶段):只能截图、按键,没有页面
    Ai(u64),
}

fn parse_target(s: &str) -> Option<Target> {
    match s {
        "main" => Some(Target::Main),
        _ if s.starts_with("ai:") => s.strip_prefix("ai:")?.parse().ok().map(Target::Ai),
        _ => s.strip_prefix("popup:")?.parse().ok().map(Target::Popup),
    }
}

/// `POST /debug/action/<名称>`(架构文档 7.5.3"操作"表)
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    FocusSearch,
    SetText(String),
    /// 先聚焦搜索框,再逐字派发按键
    Type(String),
    /// 按键名,如 `down`、`alt-left`;依次派发
    Key(Vec<String>),
    Submit,
    /// `click` 为真时与点击该行相同(记入历史),否则与方向键浏览相同;
    /// `list` 是哪个列表(候选 / 历史 / 生词本,第 9 阶段 D5)
    Select { index: usize, click: bool, list: crate::sidebar::SideView },
    Lookup { word: String, record: bool },
    Back,
    Forward,
    SetTheme(u8),
    /// 点外观页的"自定义"卡片:重新读自定义主题文件(第 8 阶段 D6)
    LoadCustomTheme,
    SetView(crate::window::View),
    /// 翻译页的操作(第 12 阶段要点 5)
    Translate(crate::translate_page::TranslateOp),
    /// 分析页的操作(第 14 阶段)
    Analyze(crate::analyze_page::AnalyzeOp),
    /// 第 16 阶段:阅读页
    Reading(crate::reading_page::ReadingOp),
    /// 点模式栏的一项(第 12 阶段第二轮)
    Rail(crate::window::View),
    ScrollToDict(usize),
    /// Ctrl+C+C 的弹框,跳过剪贴板;`at` 代替鼠标位置(物理像素)
    Popup { text: String, at: Option<(i32, i32)> },
    /// 用假剪贴板走完"等剪贴板 → 读文本 → 清理 → 弹框"(第 6 阶段 D2)
    CaptureTrigger { text: String, changed: bool, delay_ms: u64, has_text: bool, at: Option<(i32, i32)> },
    /// 取词框里的操作(顶栏按钮、标签、页面里的查词)
    InPopup { id: u64, op: crate::popup::PopupOp },
    /// 前台窗口变成了这个句柄(跳过"等 50 毫秒、问系统",第 6 阶段 D4)
    Foreground(isize),
    /// 在取词框里按键(Esc)
    PopupKey { id: u64, keys: Vec<String> },
    PinPopup,
    EnableAllOnline,
    FakeTranslatorKeys,
    // 翻译引擎(第 7 阶段 D10):都调用与界面相同的函数
    /// 填写各项(空字符串为删除)并保存,可选地开关;只在测试模式
    TranslatorSet { id: String, fields: Option<Vec<(String, String)>>, enabled: Option<bool> },
    /// 移到第 `to` 位,与拖动后放下相同
    TranslatorMove { id: String, to: usize },
    /// "测试密钥";不给 `fields` 时用已保存的
    TranslatorTest { id: String, fields: Option<Vec<(String, String)>> },
    /// "申请密钥"
    TranslatorOpenKeyPage(String),
    // 词典管理(第 5 阶段 D6):都调用与界面相同的函数
    /// 文件选择框选完之后的处理
    AddDicts(Vec<String>),
    RemoveDict(u64),
    /// 点 × 的效果:出确认行,不移除(A-05)
    AskRemoveDict(u64),
    /// 打开"添加本地词典"的选文件框(和点按钮相同;框是模态的,关掉之前调试接口不响应)
    OpenAddDialog,
    SetDictEnabled { slot: u64, enabled: bool },
    /// 移到第 `to` 位(从 0 起),与拖动后放下相同
    MoveDict { slot: u64, to: usize },
    SetDictInvert { slot: u64, on: bool },
    /// 快捷取词页的开关和间隔(都可选)
    SetCapture { enabled: Option<bool>, interval_ms: Option<u32> },
    /// 开机自启动的开关(与点开关走同一条路)
    AutostartSet(bool),
    /// 选朗读的口音(空为自动)
    SpeechAccent(String),
    /// 在线语音的一张卡片:填密钥、声音、区域,再按 `op`(见 `debug_tts_set`)
    TtsSet { provider: String, fields: [Option<String>; 3], op: String },
    /// 点"试听"
    SpeechSample,
    // 开发者页与样式(第 8 阶段 D11):都调用与界面相同的函数
    /// 开发者模式开关;关掉时调试接口随之停止(先回复)
    SetDeveloper(bool),
    /// 启用 MCP 服务开关
    SetMcp(bool),
    /// "重新生成"令牌
    McpRegenerateToken,
    /// 浏览器扩展接口的开关(第 15 阶段)
    SetBrowser(bool),
    BrowserRegenerateToken,
    /// 词典行的"恢复默认样式"
    ResetDictStyle(u64),
    // 第 9 阶段 D5:都调用与界面相同的函数
    /// 文件夹选择框选完之后的处理;扫描在后台
    AddDictFolder(String),
    /// 点切换条
    SetSidebar(crate::sidebar::SideView),
    /// 清空历史:ask / confirm / cancel
    HistoryClear(String),
    /// 主窗口的星标
    VocabStar(bool),
    VocabCreate(String),
    /// `sync_*`:参数原样交给 sync_ui.rs 检查(第 11 阶段 12.19)
    Sync { name: String, args: Value },
    VocabRename { id: u64, name: String },
    VocabDelete { id: u64, step: String },
    VocabSetCurrent(u64),
    VocabRemove { word: String, id: Option<u64> },
    /// 导出;只在测试模式,`path` 必须在 `QINGYU_DATA_DIR` 之下
    VocabExport { id: u64, path: String },
    /// 词典标签栏(docs/验收/词典标签栏滚动.md):滚轮和拖动派发真实的鼠标事件
    TabStrip { target: Target, op: StripOp },
    // 第 10 阶段 D10:快捷键页的一格、恢复默认
    ShortcutSet { action: crate::shortcuts::Act, slot: usize, keys: Option<crate::shortcuts::Combo>, replace: bool },
    /// 恢复一个动作的默认值
    ShortcutReset(crate::shortcuts::Act),
    /// "全部恢复默认":ask / confirm / cancel
    ShortcutResetAll(String),
    /// 生词本页的操作(D8)
    VocabPage(crate::vocab_page::PageOp),
    /// 收藏页的操作
    Favorites(crate::favorites_page::FavoritesOp),
    /// 设置 · 快捷键与取词 的"鼠标取词"一节和托盘菜单(D4)
    SetSelect {
        double: Option<bool>,
        drag: Option<bool>,
        sensitivity: Option<crate::select::Sensitivity>,
        copy_fallback: Option<bool>,
        excluded: Option<Vec<String>>,
    },
    /// 识别出手势之后的整段,文字来源换成假的(不碰系统剪贴板)
    SelectionTrigger { kind: &'static str, at: (i32, i32), fake: crate::select_flow::FakeTrigger },
    /// 小图标:click / hover / leave / dismiss
    SelectIcon(String),
    /// 钩子收到的鼠标按下(带 at)、按键
    SelectInput(crate::select::UserInput),
    /// 打开 设置 · 快捷键与取词,滚到最上面(假)或取词一节(真)
    ScrollSettings(bool),
    /// 直接用 UI 自动化读一次选中的文字(排查哪些程序读不到;小验证 X1)
    UiaProbe(Option<(i32, i32)>),
    // 第 14 阶段 AI 改句:都调用与界面相同的函数
    /// 填写一家的卡片(给了的项),再"保存""测试""使用这家"或只填(`fill`)
    AiSet { provider: String, fields: [Option<String>; 3], op: String },
    /// 设置页的默认风格
    AiStyle(online::ai::Style),
    /// Alt+C+C 开关
    AiAltCc(bool),
    /// 按快捷键之后的流程,选中的文字换成假的(`None` 为没拿到);`own` 模拟在本程序的窗口里按
    AiTrigger { text: Option<String>, at: Option<(i32, i32)>, own: bool },
    /// 弹框里的按钮
    AiPopupOp { id: u64, op: crate::ai_popup::AiOp },
    /// 在弹框里按键(`key` 的 `target` 为 `ai:<编号>`)
    AiPopupKey { id: u64, keys: Vec<String> },
}

/// `tab_strip` 的 `op`
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StripOp {
    /// 在标签栏中间滚 `lines` 行(负数是往下滚,标签往左移)
    Wheel(f32),
    /// 从第 `from` 个标签(序号,不给时是标签栏中间)按下左键,横着移动 `dx` 后松开
    Drag { dx: f32, from: Option<usize> },
    /// 点 ⌄ / ⌃ 按钮
    ToggleList,
    /// 点展开面板里的标签
    Pick(usize),
    /// 请求重画一帧(检查程序据状态的 `frames` 等它画完)
    Frame,
}

/// `POST /debug/wait`
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wait {
    pub until: Until,
    pub timeout: Duration,
    pub quiet: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Until {
    /// 全部空闲,并且连续 `quiet` 没有新的协议请求
    Idle,
    /// 没有正在打开的词典
    DictsReady,
    /// 该编号(不给时指当前页面)的页面已发来 `ready`
    PageReady(Option<u64>),
    /// 该取词框当前查询的页面已发来 `ready`(取词框自己记,第 6 阶段 D11)
    PopupReady(u64),
    /// 脚本(函数体)在主窗口页面里的结果为真,每 50 毫秒执行一次
    Js(String),
    /// 没有在途的在线请求和翻译,所有窗口都没有"加载中"的标签(第 7 阶段 D10)
    OnlineIdle,
    /// 同步没有正在进行的一轮,也没有很快要触发的(第 11 阶段)
    SyncIdle,
    /// 这一轮同步已经结束
    SyncRound(u64),
}

/// 界面线程的回复内容
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Out {
    Json(u16, Value),
    /// PNG 图片及其宽高(物理像素)
    Png { bytes: Vec<u8>, width: u32, height: u32 },
}

/// 接口的错误。回复为 `{"error":{"code":..,"message":..}}`。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    /// 附在 `error` 对象里的其他字段(如 `wait` 超时时的 `busy`)
    pub extra: Option<Box<(&'static str, Value)>>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), extra: None }
    }
    pub fn bad_request(m: impl Into<String>) -> Self {
        Self::new(400, "bad_request", m)
    }
    pub fn invalid_state(m: impl Into<String>) -> Self {
        Self::new(409, "invalid_state", m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(404, "not_found", m)
    }
    pub fn window_closed() -> Self {
        Self::new(503, "window_closed", "主窗口已关闭")
    }
    pub fn timeout(m: impl Into<String>) -> Self {
        Self::new(504, "timeout", m)
    }

    pub fn with(mut self, key: &'static str, value: Value) -> Self {
        self.extra = Some(Box::new((key, value)));
        self
    }

    fn reply(&self) -> Reply {
        let mut error = json!({"code": self.code, "message": self.message});
        if let Some((k, v)) = self.extra.as_deref() {
            error[*k] = v.clone();
        }
        http::json(self.status, &json!({ "error": error }))
    }
}

pub(crate) type CallResult = Result<Out, ApiError>;

/// 发给界面线程的一条命令
pub(crate) struct Call {
    pub op: Op,
    pub reply: mpsc::Sender<CallResult>,
}

/// 路由的结果
#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    /// 不需要界面线程
    Index,
    Console(u64),
    Requests(u64),
    /// `open_external`、`activate_popups`、`clipboard`(为真表示 `memory`)的新值(不给时只读),
    /// 以及 `online`(交给界面线程)
    Options {
        open_external: Option<bool>,
        activate_popups: Option<bool>,
        clipboard_memory: Option<bool>,
        online: Option<OnlineOpts>,
        stage10: Stage10Opts,
        /// `sync`(只在测试模式)
        sync: Option<Value>,
    },
    /// 交给界面线程,最多等这么久
    Ui(Op, Duration),
}

/// 地址里的查询参数(不做百分号解码:目前的参数都是数字)
fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let query = url.split_once('?')?.1;
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == name).then_some(v)
    })
}

/// 把请求变成要做的事。`url` 含查询参数;`path` 已确认以 `/debug` 开头。
pub(crate) fn route(method: &Method, url: &str, body: &[u8]) -> Result<Route, ApiError> {
    let path = url.split('?').next().unwrap_or("");
    let path = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    match (method, path) {
        (Method::Get, "/debug") => Ok(Route::Index),
        (Method::Get, "/debug/state") => {
            let count = |name: &str| match query_param(url, name) {
                None => Ok(DEFAULT_CANDIDATES),
                Some(v) => v
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n <= MAX_CANDIDATES)
                    .ok_or_else(|| ApiError::bad_request(format!("{name} 应为 0 到 {MAX_CANDIDATES} 的整数"))),
            };
            let op = Op::State { candidates: count("candidates")?, history: count("history")?, vocab: count("vocab")? };
            Ok(Route::Ui(op, CALL_TIMEOUT))
        }
        (Method::Post, "/debug/quit") => Ok(Route::Ui(Op::Quit, CALL_TIMEOUT)),
        (Method::Get, "/debug/screenshot") => {
            let target = match query_param(url, "target") {
                None => Target::Main,
                Some(t) => parse_target(t).ok_or_else(|| ApiError::bad_request("target 应为 main、popup:<编号> 或 ai:<编号>"))?,
            };
            Ok(Route::Ui(Op::Screenshot(target), SCREENSHOT_TIMEOUT))
        }
        (Method::Get, "/debug/console") => Ok(Route::Console(since(url)?)),
        (Method::Get, "/debug/requests") => Ok(Route::Requests(since(url)?)),
        (Method::Get, "/debug/online") => Ok(Route::Ui(Op::OnlineLog(since(url)?), CALL_TIMEOUT)),
        (Method::Post, "/debug/options") => {
            let v = json_body(body)?;
            let flag = |name: &str| match v.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Bool(b)) => Ok(Some(*b)),
                Some(_) => Err(ApiError::bad_request(format!("{name} 应为 true 或 false"))),
            };
            let clipboard_memory = match v.get("clipboard") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s == "memory" => Some(true),
                Some(Value::String(s)) if s == "system" => Some(false),
                Some(_) => return Err(ApiError::bad_request("clipboard 应为 \"system\" 或 \"memory\"")),
            };
            let online = match v.get("online") {
                None | Some(Value::Null) => None,
                Some(o) => Some(parse_online_options(o, settings::dirs().is_test())?),
            };
            Ok(Route::Options {
                open_external: flag("open_external")?,
                activate_popups: flag("activate_popups")?,
                clipboard_memory,
                online,
                stage10: parse_stage10_opts(&v, settings::dirs().is_test())?,
                sync: match v.get("sync") {
                    None | Some(Value::Null) => None,
                    Some(_) if !settings::dirs().is_test() => return Err(ApiError::invalid_state("sync 选项只在测试模式下可用")),
                    Some(o) if o.is_object() => Some(o.clone()),
                    Some(_) => return Err(ApiError::bad_request("sync 应为对象")),
                },
            })
        }
        (Method::Post, "/debug/eval") => {
            let v = json_body(body)?;
            let script = str_arg(&v, "script")?;
            let target = match v.get("target") {
                None | Some(Value::Null) => Target::Main,
                Some(t) => t
                    .as_str()
                    .and_then(parse_target)
                    .ok_or_else(|| ApiError::bad_request("target 应为 main 或 popup:<编号>"))?,
            };
            let timeout = ms_arg(&v, "timeout_ms", DEFAULT_EVAL, MAX_WAIT)?;
            Ok(Route::Ui(Op::Eval { script, target, timeout }, timeout))
        }
        (Method::Post, "/debug/wait") => {
            let wait = parse_wait(&json_body(body)?)?;
            let timeout = wait.timeout;
            Ok(Route::Ui(Op::Wait(wait), timeout))
        }
        (Method::Post, p) if p.starts_with("/debug/action/") => {
            let action = parse_action(&p["/debug/action/".len()..], &json_body(body)?)?;
            gate_action(&action, settings::dirs().is_test())?;
            Ok(Route::Ui(Op::Action(action), CALL_TIMEOUT))
        }
        (m, p) => Err(ApiError::not_found(format!("没有这个接口: {} {p}", m.as_str()))),
    }
}

/// `eval` 结果的上限
const MAX_EVAL_RESULT: usize = 8 << 20;

/// 把调用方给的函数体包起来:同步执行,自己捕获异常(Windows 上脚本的异常不会报给调用方),
/// 结果用 JSON 字符串带回(架构文档 7.5.3)。
pub(crate) fn wrap_script(script: &str) -> String {
    format!(
        "(function(){{try{{var v=(function(){{\n{script}\n}})();\
         return JSON.stringify({{ok:true,value:v===undefined?null:v}});}}\
         catch(e){{return JSON.stringify({{ok:false,error:String(e&&e.stack||e)}});}}}})()"
    )
}

/// 解出 [`wrap_script`] 的结果。WebView2 把返回值(一个字符串)再序列化一次,所以要解两层。
pub(crate) fn unwrap_result(raw: &str) -> Value {
    if raw.len() > MAX_EVAL_RESULT {
        return json!({"ok": false, "error": format!("结果超过 {} MB", MAX_EVAL_RESULT >> 20)});
    }
    let inner = match serde_json::from_str::<Value>(raw) {
        Ok(Value::String(s)) => s,
        Ok(other) => return json!({"ok": false, "error": format!("脚本没有返回预期的结果: {other}")}),
        Err(e) => return json!({"ok": false, "error": format!("结果不是有效的 JSON: {e}")}),
    };
    serde_json::from_str(&inner).unwrap_or_else(|e| json!({"ok": false, "error": format!("结果不是有效的 JSON: {e}")}))
}

/// `wait` 的 `js` 条件:脚本成功执行且结果为真(按 JavaScript 的真假)
pub(crate) fn js_truthy(result: &Value) -> bool {
    if result["ok"] != json!(true) {
        return false;
    }
    match &result["value"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// 查询参数 `since`(默认 0)
fn since(url: &str) -> Result<u64, ApiError> {
    match query_param(url, "since") {
        None => Ok(0),
        Some(v) => v.parse().map_err(|_| ApiError::bad_request("since 应为非负整数")),
    }
}

/// 正文:空正文当作 `{}`;必须是 JSON 对象
fn json_body(body: &[u8]) -> Result<Value, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err(ApiError::bad_request("正文应为 JSON 对象")),
        Err(e) => Err(ApiError::bad_request(format!("正文不是有效的 JSON: {e}"))),
    }
}

fn str_arg(v: &Value, name: &str) -> Result<String, ApiError> {
    v.get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}(应为字符串)")))
}

fn uint_arg(v: &Value, name: &str) -> Result<Option<u64>, ApiError> {
    match v.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.as_u64().map(Some).ok_or_else(|| ApiError::bad_request(format!("参数 {name} 应为非负整数"))),
    }
}

fn bool_arg(v: &Value, name: &str, default: bool) -> Result<bool, ApiError> {
    match v.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(x) => x.as_bool().ok_or_else(|| ApiError::bad_request(format!("参数 {name} 应为 true 或 false"))),
    }
}

/// 可选的 `fields: {项: 值}`(值都是字符串)
fn fields_arg(v: &Value) -> Result<Option<Vec<(String, String)>>, ApiError> {
    match v.get("fields") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, x)| {
                x.as_str().map(|s| (k.clone(), s.to_string())).ok_or_else(|| ApiError::bad_request(format!("{k} 的值应为字符串")))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(ApiError::bad_request("fields 应为对象")),
    }
}

fn side_view_arg(v: &Value, name: &str) -> Result<crate::sidebar::SideView, ApiError> {
    let s = str_arg(v, name)?;
    crate::sidebar::SideView::from_slug(&s)
        .ok_or_else(|| ApiError::bad_request(format!("{name} 应为 candidates、history 或 vocab,而不是 {s}")))
}

fn step_arg(v: &Value) -> Result<String, ApiError> {
    let s = str_arg(v, "step")?;
    if !["ask", "confirm", "cancel"].contains(&s.as_str()) {
        return Err(ApiError::bad_request(format!("step 应为 ask、confirm 或 cancel,而不是 {s}")));
    }
    Ok(s)
}

fn vocab_page_op(v: &Value) -> Result<crate::vocab_page::PageOp, ApiError> {
    use crate::vocab_page::{PageOp, SortKey};
    let need = |name: &str| -> Result<usize, ApiError> {
        uint_arg(v, name)?.map(|n| n as usize).ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}")))
    };
    let op = str_arg(v, "op")?;
    Ok(match op.as_str() {
        "book" => PageOp::Book(id_arg(v)?),
        "page" => PageOp::Page(need("page")?),
        "page_size" => PageOp::PageSize(need("size")?),
        "sort" => {
            let key = str_arg(v, "key")?;
            let key = SortKey::from_slug(&key)
                .ok_or_else(|| ApiError::bad_request(format!("key 应为 added、count、last 或 word,而不是 {key}")))?;
            let desc = match v.get("desc") {
                None | Some(Value::Null) => None,
                Some(_) => Some(required_bool(v, "desc")?),
            };
            PageOp::Sort { key, desc }
        }
        "select" => PageOp::Select { index: need("index")?, shift: bool_arg(v, "shift", false)? },
        "select_page" => PageOp::SelectPage(bool_arg(v, "on", true)?),
        "select_all" => PageOp::SelectAll,
        "clear" => PageOp::Clear,
        "delete" => PageOp::Delete(step_arg(v)?),
        "lookup" => PageOp::Lookup(need("index")?),
        "remove" => PageOp::Remove(need("index")?),
        other => return Err(ApiError::bad_request(format!("不认识的 op {other}"))),
    })
}

fn shortcut_action_arg(v: &Value) -> Result<crate::shortcuts::Act, ApiError> {
    let s = str_arg(v, "action")?;
    crate::shortcuts::Act::from_id(&s).ok_or_else(|| ApiError::bad_request(format!("不认识的动作 {s}")))
}

fn id_arg(v: &Value) -> Result<u64, ApiError> {
    uint_arg(v, "id")?.ok_or_else(|| ApiError::bad_request("缺少参数 id"))
}

fn slot_arg(v: &Value) -> Result<u64, ApiError> {
    uint_arg(v, "slot")?.ok_or_else(|| ApiError::bad_request("缺少参数 slot"))
}

/// `style`:casual / normal / formal / technical
fn ai_style_arg(v: &Value) -> Result<online::ai::Style, ApiError> {
    let id = str_arg(v, "style")?;
    online::ai::Style::ALL
        .into_iter()
        .find(|s| s.id() == id)
        .ok_or_else(|| ApiError::bad_request(format!("style 应为 casual、normal、formal 或 technical,而不是 {id}")))
}

fn required_bool(v: &Value, name: &str) -> Result<bool, ApiError> {
    v.get(name).and_then(Value::as_bool).ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}(应为 true 或 false)")))
}

fn ms_arg(v: &Value, name: &str, default: Duration, max: Duration) -> Result<Duration, ApiError> {
    let d = uint_arg(v, name)?.map_or(default, Duration::from_millis);
    if d > max {
        return Err(ApiError::bad_request(format!("参数 {name} 不能超过 {} 毫秒", max.as_millis())));
    }
    Ok(d)
}

/// 可选的 `at: [x, y]`(物理像素)
fn point_arg(v: &Value) -> Result<Option<(i32, i32)>, ApiError> {
    match v.get("at") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            let n = |x: &Value| x.as_i64().and_then(|n| i32::try_from(n).ok());
            match (n(&a[0]), n(&a[1])) {
                (Some(x), Some(y)) => Ok(Some((x, y))),
                _ => Err(ApiError::bad_request("at 应为两个整数 [x, y]")),
            }
        }
        Some(_) => Err(ApiError::bad_request("at 应为两个整数 [x, y]")),
    }
}

fn analyze_op(v: &Value) -> Result<crate::analyze_page::AnalyzeOp, ApiError> {
    use crate::analyze_page::AnalyzeOp;
    let index = || -> Result<usize, ApiError> {
        Ok(uint_arg(v, "index")?.ok_or_else(|| ApiError::bad_request("缺少参数 index"))? as usize)
    };
    Ok(match str_arg(v, "op")?.as_str() {
        "set_text" => AnalyzeOp::SetText(str_arg(v, "text")?),
        "submit" => AnalyzeOp::Submit,
        "style" => AnalyzeOp::Style(ai_style_arg(v)?),
        "retry" => AnalyzeOp::Retry,
        "copy" => AnalyzeOp::Copy,
        "clear" => AnalyzeOp::Clear,
        "open_settings" => AnalyzeOp::OpenSettings,
        "select_all" => AnalyzeOp::SelectAll,
        "lookup" => AnalyzeOp::Lookup,
        "history_open" => AnalyzeOp::HistoryOpen(index()?),
        "history_remove" => AnalyzeOp::HistoryRemove(index()?),
        "history_clear" => AnalyzeOp::HistoryClear(str_arg(v, "step")?),
        other => return Err(ApiError::bad_request(format!("没有这个分析页操作: {other}"))),
    })
}

/// 第 16 阶段:阅读页的操作
fn reading_op(v: &Value) -> Result<crate::reading_page::ReadingOp, ApiError> {
    use crate::reading_page::ReadingOp as O;
    let need = |name: &str| -> Result<u64, ApiError> {
        uint_arg(v, name)?.ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}")))
    };
    Ok(match str_arg(v, "op")?.as_str() {
        "start_test" => O::StartTest,
        "toggle" => O::Toggle(str_arg(v, "word")?),
        "next" => O::Next,
        "prev" => O::Prev,
        "exit_test" => O::ExitTest,
        "answer_until" => O::AnswerUntil(need("rank")? as u32),
        "continue" => O::Continue,
        "retest" => O::Retest,
        "pick" => O::Pick(str_arg(v, "word")?, bool_arg(v, "on", true)?),
        "auto_pick" => O::AutoPick,
        "clear_picks" => O::ClearPicks,
        "book" => O::Book(need("id")?),
        "percent" => O::Percent(u8::try_from(need("value")?).map_err(|_| ApiError::bad_request("value 太大"))?),
        "length" => O::Length(u32::try_from(need("value")?).map_err(|_| ApiError::bad_request("value 太大"))?),
        "genre" => O::Genre(str_arg(v, "genre")?),
        "topic" => O::Topic(str_arg(v, "text")?),
        "with_zh" => O::WithZh(required_bool(v, "on")?),
        "generate" => O::Generate,
        "simplify" => O::Simplify,
        "retry" => O::Retry,
        "copy" => O::Copy,
        "open" => O::Open(v.get("id").and_then(Value::as_i64).ok_or_else(|| ApiError::bad_request("缺少参数 id"))?),
        "open_settings" => O::OpenSettings,
        "select_all" => O::SelectAll,
        "select_word" => O::SelectWord(str_arg(v, "word")?),
        "lookup" => O::Lookup,
        "goto" => O::Goto(match str_arg(v, "page")?.as_str() {
            "setup" => crate::reading_page::Phase::Setup,
            "read" => crate::reading_page::Phase::Read,
            _ => return Err(ApiError::bad_request("page 应为 setup 或 read")),
        }),
        "sort" => {
            let key = str_arg(v, "key")?;
            let key = crate::reading_page::SortKey::from_slug(&key)
                .ok_or_else(|| ApiError::bad_request("key 应为 rank、used、added 或 word"))?;
            let desc = v.get("desc").and_then(Value::as_bool);
            O::Sort(key, desc)
        }
        "click" => O::Click { index: need("index")? as usize, ctrl: bool_arg(v, "ctrl", false)?, shift: bool_arg(v, "shift", false)? },
        other => return Err(ApiError::bad_request(format!("没有这个阅读页操作: {other}"))),
    })
}

fn translate_op(v: &Value) -> Result<crate::translate_page::TranslateOp, ApiError> {
    use crate::translate_page::{TextBox, TranslateOp};
    use crate::translate_session::{Lang, ResultView, Side};
    let need = |name: &str| -> Result<usize, ApiError> {
        Ok(uint_arg(v, name)?.ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}")))? as usize)
    };
    let text_box = || -> Result<TextBox, ApiError> {
        match str_arg(v, "box")?.as_str() {
            "input" => Ok(TextBox::Input),
            "result" => Ok(TextBox::Result),
            _ => Err(ApiError::bad_request("box 应为 input 或 result")),
        }
    };
    Ok(match str_arg(v, "op")?.as_str() {
        "set_text" => TranslateOp::SetText(str_arg(v, "text")?),
        "submit" => TranslateOp::Submit,
        "tab" => TranslateOp::Tab(need("key")?),
        "lang" => {
            let side = match str_arg(v, "side")?.as_str() {
                "source" => Side::Source,
                "target" => Side::Target,
                _ => return Err(ApiError::bad_request("side 应为 source 或 target")),
            };
            let lang = Lang::from_slug(&str_arg(v, "lang")?).ok_or_else(|| ApiError::bad_request("lang 应为 auto、en 或 zh"))?;
            TranslateOp::Lang(side, lang)
        }
        "select" => TranslateOp::Select { from: text_box()?, start: need("start")?, end: need("end")? },
        "select_all" => TranslateOp::SelectAll(text_box()?),
        "view" => TranslateOp::View(match str_arg(v, "mode")?.as_str() {
            "rendered" => ResultView::Rendered,
            "source" => ResultView::Source,
            _ => return Err(ApiError::bad_request("mode 应为 rendered 或 source")),
        }),
        "lookup" => TranslateOp::Lookup,
        "copy" => TranslateOp::Copy,
        "star" => TranslateOp::Star(required_bool(v, "on")?),
        "analyze" => TranslateOp::Analyze,
        "speak" => TranslateOp::Speak(
            crate::speak::Part::from_slug(&str_arg(v, "part")?).ok_or_else(|| ApiError::bad_request("part 应为 source 或 result"))?,
        ),
        "retry" => TranslateOp::Retry,
        "clear" => TranslateOp::Clear,
        "open_settings" => TranslateOp::OpenSettings,
        other => return Err(ApiError::bad_request(format!("没有这个翻译页操作: {other}"))),
    })
}

fn parse_view(s: &str) -> Option<crate::window::View> {
    use crate::window::View;
    match s {
        "lookup" => Some(View::Lookup),
        "translate" => Some(View::Translate),
        "analyze" => Some(View::Analyze),
        "reading" => Some(View::Reading),
        "favorites" => Some(View::Favorites),
        "vocab" => Some(View::Vocab),
        _ => s.strip_prefix("settings/").and_then(crate::settings_page::SettingsTab::from_slug).map(View::Settings),
    }
}

pub(crate) fn parse_action(name: &str, v: &Value) -> Result<Action, ApiError> {
    Ok(match name {
        "focus_search" => Action::FocusSearch,
        "set_text" => Action::SetText(str_arg(v, "text")?),
        "type" => Action::Type(str_arg(v, "text")?),
        "key" => {
            let keys: Vec<String> = str_arg(v, "keys")?.split_whitespace().map(str::to_string).collect();
            if keys.is_empty() {
                return Err(ApiError::bad_request("keys 不能是空的"));
            }
            match v.get("target") {
                None | Some(Value::Null) => Action::Key(keys),
                Some(t) => match t.as_str().and_then(parse_target) {
                    Some(Target::Main) => Action::Key(keys),
                    Some(Target::Popup(id)) => Action::PopupKey { id, keys },
                    Some(Target::Ai(id)) => Action::AiPopupKey { id, keys },
                    None => return Err(ApiError::bad_request("target 应为 main、popup:<编号> 或 ai:<编号>")),
                },
            }
        }
        "submit" => Action::Submit,
        "select" => {
            let index = uint_arg(v, "index")?.ok_or_else(|| ApiError::bad_request("缺少参数 index"))? as usize;
            let click = match v.get("mode").and_then(Value::as_str).unwrap_or("browse") {
                "browse" => false,
                "click" => true,
                other => return Err(ApiError::bad_request(format!("mode 应为 browse 或 click,而不是 {other}"))),
            };
            let list = match v.get("list") {
                None | Some(Value::Null) => crate::sidebar::SideView::Candidates,
                Some(_) => side_view_arg(v, "list")?,
            };
            Action::Select { index, click, list }
        }
        "lookup" => Action::Lookup { word: str_arg(v, "word")?, record: bool_arg(v, "record", true)? },
        "back" => Action::Back,
        "forward" => Action::Forward,
        "set_theme" => match (v.get("preset").filter(|p| !p.is_null()), v.get("custom").filter(|c| !c.is_null())) {
            (Some(_), Some(_)) => return Err(ApiError::bad_request("preset 和 custom 只能给一个")),
            (None, Some(_)) => {
                if !required_bool(v, "custom")? {
                    return Err(ApiError::bad_request("custom 只能是 true"));
                }
                Action::LoadCustomTheme
            }
            _ => {
                let n = uint_arg(v, "preset")?.filter(|n| (1..=20).contains(n));
                Action::SetTheme(n.ok_or_else(|| ApiError::bad_request("preset 应为 1 到 20 的整数"))? as u8)
            }
        },
        "set_view" => {
            let s = str_arg(v, "view")?;
            let view = parse_view(&s).ok_or_else(|| ApiError::bad_request(format!("没有这个界面: {s}")))?;
            // 旧地址 settings/capture:打开合并后的页并滚到取词一节(W-23)
            if s == "settings/capture" { Action::ScrollSettings(true) } else { Action::SetView(view) }
        }
        "uia_probe" => Action::UiaProbe(point_arg(v)?),
        "scroll_settings" => match str_arg(v, "to")?.as_str() {
            "top" => Action::ScrollSettings(false),
            "bottom" => Action::ScrollSettings(true),
            other => return Err(ApiError::bad_request(format!("to 应为 top 或 bottom,而不是 {other}"))),
        },
        "scroll_to_dict" => {
            Action::ScrollToDict(uint_arg(v, "key")?.ok_or_else(|| ApiError::bad_request("缺少参数 key"))? as usize)
        }
        "popup" => Action::Popup { text: str_arg(v, "text")?, at: point_arg(v)? },
        "translate" => Action::Translate(translate_op(v)?),
        "analyze" => Action::Analyze(analyze_op(v)?),
        "reading" => Action::Reading(reading_op(v)?),
        "favorites" => {
            use crate::favorites_page::FavoritesOp;
            let i = uint_arg(v, "index")?.ok_or_else(|| ApiError::bad_request("缺少参数 index"))? as usize;
            Action::Favorites(match str_arg(v, "op")?.as_str() {
                "toggle" => FavoritesOp::Toggle(i),
                "copy" => FavoritesOp::Copy(i),
                "remove" => FavoritesOp::Remove(i),
                "analyze" => FavoritesOp::Analyze(i),
                other => return Err(ApiError::bad_request(format!("没有这个收藏页操作: {other}"))),
            })
        }
        "rail" => Action::Rail(match str_arg(v, "item")?.as_str() {
            "lookup" => crate::window::View::Lookup,
            "translate" => crate::window::View::Translate,
            "analyze" => crate::window::View::Analyze,
            "reading" => crate::window::View::Reading,
            "favorites" => crate::window::View::Favorites,
            other => return Err(ApiError::bad_request(format!("item 应为 lookup、translate、analyze、reading 或 favorites,而不是 {other}"))),
        }),
        "capture_trigger" => Action::CaptureTrigger {
            text: match v.get("text") {
                None | Some(Value::Null) => String::new(),
                Some(_) => str_arg(v, "text")?,
            },
            changed: bool_arg(v, "changed", true)?,
            delay_ms: ms_arg(v, "delay_ms", Duration::ZERO, Duration::from_secs(5))?.as_millis() as u64,
            has_text: bool_arg(v, "has_text", true)?,
            at: point_arg(v)?,
        },
        "popup_action" => {
            use crate::popup::PopupOp;
            let id = uint_arg(v, "id")?.ok_or_else(|| ApiError::bad_request("缺少参数 id"))?;
            let op = match str_arg(v, "op")?.as_str() {
                "back" => PopupOp::Back,
                "forward" => PopupOp::Forward,
                "pin" => PopupOp::Pin,
                "unpin" => PopupOp::Unpin,
                "close" => PopupOp::Close,
                "tab" => PopupOp::Tab(uint_arg(v, "key")?.ok_or_else(|| ApiError::bad_request("tab 要带参数 key"))? as usize),
                "lookup" => PopupOp::Lookup(str_arg(v, "word")?),
                "star" => PopupOp::Star(required_bool(v, "on")?),
                "analyze" => PopupOp::Analyze,
                other => return Err(ApiError::bad_request(format!("没有这个取词框操作: {other}"))),
            };
            Action::InPopup { id, op }
        }
        "foreground" => {
            let h = v.get("hwnd").and_then(Value::as_i64).ok_or_else(|| ApiError::bad_request("缺少参数 hwnd(应为整数)"))?;
            Action::Foreground(h as isize)
        }
        "pin_popup" => Action::PinPopup,
        "enable_all_online" => Action::EnableAllOnline,
        "fake_translator_keys" => Action::FakeTranslatorKeys,
        "ai_set" => {
            let opt = |name: &str| -> Result<Option<String>, ApiError> {
                match v.get(name) {
                    None | Some(Value::Null) => Ok(None),
                    Some(_) => str_arg(v, name).map(Some),
                }
            };
            let op = match v.get("op") {
                None | Some(Value::Null) => "save".to_string(),
                Some(_) => str_arg(v, "op")?,
            };
            if !["save", "test", "use", "fill"].contains(&op.as_str()) {
                return Err(ApiError::bad_request(format!("op 应为 save、test、use 或 fill,而不是 {op}")));
            }
            Action::AiSet { provider: str_arg(v, "provider")?, fields: [opt("key")?, opt("model")?, opt("base_url")?], op }
        }
        "ai_style" => Action::AiStyle(ai_style_arg(v)?),
        "ai_alt_cc" => Action::AiAltCc(required_bool(v, "on")?),
        "ai_trigger" => Action::AiTrigger {
            text: match v.get("text") {
                None | Some(Value::Null) => None,
                Some(_) => Some(str_arg(v, "text")?),
            },
            at: point_arg(v)?,
            own: bool_arg(v, "own", false)?,
        },
        "ai_popup_action" => {
            use crate::ai_popup::AiOp;
            let id = uint_arg(v, "id")?.ok_or_else(|| ApiError::bad_request("缺少参数 id"))?;
            let op = match str_arg(v, "op")?.as_str() {
                "style" => AiOp::Style(ai_style_arg(v)?),
                "retry" => AiOp::Retry,
                "copy" => AiOp::Copy,
                "apply" => AiOp::Apply,
                "close" => AiOp::Close,
                "open_settings" => AiOp::OpenSettings,
                "hover" => AiOp::Hover(bool_arg(v, "on", true)?),
                other => return Err(ApiError::bad_request(format!("不认识的 op:{other}"))),
            };
            Action::AiPopupOp { id, op }
        }
        "translator_set" => Action::TranslatorSet {
            id: str_arg(v, "id")?,
            fields: fields_arg(v)?,
            enabled: match v.get("enabled") {
                None | Some(Value::Null) => None,
                Some(_) => Some(required_bool(v, "enabled")?),
            },
        },
        "translator_move" => Action::TranslatorMove {
            id: str_arg(v, "id")?,
            to: uint_arg(v, "to")?.ok_or_else(|| ApiError::bad_request("缺少参数 to"))? as usize,
        },
        "translator_test" => Action::TranslatorTest { id: str_arg(v, "id")?, fields: fields_arg(v)? },
        "translator_open_key_page" => Action::TranslatorOpenKeyPage(str_arg(v, "id")?),
        "add_dicts" => {
            let paths = v
                .get("paths")
                .and_then(Value::as_array)
                .and_then(|a| a.iter().map(|p| p.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                .ok_or_else(|| ApiError::bad_request("缺少参数 paths(应为字符串数组)"))?;
            Action::AddDicts(paths)
        }
        "remove_dict" => Action::RemoveDict(slot_arg(v)?),
        "ask_remove_dict" => Action::AskRemoveDict(slot_arg(v)?),
        "open_add_dialog" => Action::OpenAddDialog,
        "set_dict_enabled" => Action::SetDictEnabled { slot: slot_arg(v)?, enabled: required_bool(v, "enabled")? },
        "move_dict" => Action::MoveDict {
            slot: slot_arg(v)?,
            to: uint_arg(v, "to")?.ok_or_else(|| ApiError::bad_request("缺少参数 to"))? as usize,
        },
        "set_dict_invert" => Action::SetDictInvert { slot: slot_arg(v)?, on: required_bool(v, "on")? },
        "set_capture" => {
            let enabled = match v.get("enabled") {
                None | Some(Value::Null) => None,
                Some(_) => Some(required_bool(v, "enabled")?),
            };
            let interval_ms = match uint_arg(v, "interval_ms")? {
                None => None,
                Some(ms) if (300..=1000).contains(&ms) => Some(ms as u32),
                Some(_) => return Err(ApiError::bad_request("interval_ms 应为 300 到 1000 的整数")),
            };
            Action::SetCapture { enabled, interval_ms }
        }
        "set_developer" => Action::SetDeveloper(required_bool(v, "on")?),
        "speech_accent" => Action::SpeechAccent(str_arg(v, "accent")?),
        "tts_set" => {
            let opt = |name: &str| match v.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(_) => str_arg(v, name).map(Some),
            };
            let fields = [opt("key")?, opt("voice")?, opt("region")?];
            Action::TtsSet { provider: str_arg(v, "provider")?, fields, op: opt("op")?.unwrap_or_else(|| "save".into()) }
        }
        "speech_sample" => Action::SpeechSample,
        "autostart_set" => Action::AutostartSet(required_bool(v, "on")?),
        "set_mcp" => Action::SetMcp(required_bool(v, "on")?),
        "mcp_regenerate_token" => Action::McpRegenerateToken,
        "set_browser" => Action::SetBrowser(required_bool(v, "on")?),
        "browser_regenerate_token" => Action::BrowserRegenerateToken,
        "reset_dict_style" => Action::ResetDictStyle(slot_arg(v)?),
        "add_dict_folder" => Action::AddDictFolder(str_arg(v, "path")?),
        "set_sidebar" => Action::SetSidebar(side_view_arg(v, "view")?),
        "history_clear" => Action::HistoryClear(step_arg(v)?),
        "vocab_star" => Action::VocabStar(required_bool(v, "on")?),
        "vocab_create" => Action::VocabCreate(str_arg(v, "name")?),
        "sync_connect" | "sync_disconnect" | "sync_account_choice" | "sync_now" | "sync_set_auto" | "sync_remove_device" => {
            Action::Sync { name: name.to_string(), args: v.clone() }
        }
        "vocab_rename" => Action::VocabRename { id: id_arg(v)?, name: str_arg(v, "name")? },
        "vocab_delete" => Action::VocabDelete { id: id_arg(v)?, step: step_arg(v)? },
        "shortcut_set" => {
            let slot = uint_arg(v, "slot")?.unwrap_or(0);
            if slot > 1 {
                return Err(ApiError::bad_request("slot 应为 0 或 1"));
            }
            let keys = str_arg(v, "keys")?;
            let keys = if keys.trim().is_empty() {
                None
            } else {
                Some(crate::shortcuts::Combo::parse(&keys).map_err(ApiError::bad_request)?)
            };
            Action::ShortcutSet { action: shortcut_action_arg(v)?, slot: slot as usize, keys, replace: bool_arg(v, "replace", false)? }
        }
        "vocab_page" => Action::VocabPage(vocab_page_op(v)?),
        "set_select" => {
            let opt_bool = |name: &str| -> Result<Option<bool>, ApiError> {
                match v.get(name) {
                    None | Some(Value::Null) => Ok(None),
                    Some(_) => required_bool(v, name).map(Some),
                }
            };
            let sensitivity = match v.get("sensitivity") {
                None | Some(Value::Null) => None,
                Some(s) => match s.as_str() {
                    Some(x @ ("low" | "medium" | "high")) => Some(crate::select::Sensitivity::from_setting(x)),
                    _ => return Err(ApiError::bad_request("sensitivity 应为 low、medium 或 high")),
                },
            };
            let excluded = match v.get("excluded") {
                None | Some(Value::Null) => None,
                Some(Value::Array(a)) => {
                    let mut list = Vec::new();
                    for x in a {
                        let s = x.as_str().ok_or_else(|| ApiError::bad_request("excluded 应为字符串数组"))?;
                        crate::select::add_excluded(&mut list, s).map_err(ApiError::bad_request)?;
                    }
                    Some(list)
                }
                Some(_) => return Err(ApiError::bad_request("excluded 应为字符串数组")),
            };
            Action::SetSelect {
                double: opt_bool("double")?,
                drag: opt_bool("drag")?,
                sensitivity,
                copy_fallback: opt_bool("copy_fallback")?,
                excluded,
            }
        }
        "selection_trigger" => {
            let kind = match str_arg(v, "kind")?.as_str() {
                "double" => "double",
                "drag" => "drag",
                other => return Err(ApiError::bad_request(format!("kind 应为 double 或 drag,而不是 {other}"))),
            };
            let at = point_arg(v)?.ok_or_else(|| ApiError::bad_request("缺少参数 at"))?;
            let source = match v.get("source").and_then(Value::as_str).unwrap_or("uia") {
                s @ ("uia" | "copy" | "none") => s.to_string(),
                other => return Err(ApiError::bad_request(format!("source 应为 uia、copy 或 none,而不是 {other}"))),
            };
            let fake = crate::select_flow::FakeTrigger {
                text: str_arg(v, "text")?,
                source,
                scene: crate::select::Scene {
                    own: bool_arg(v, "own", false)?,
                    exe: v.get("exe").and_then(Value::as_str).map(|s| s.to_lowercase()),
                    fullscreen: bool_arg(v, "fullscreen", false)?,
                    class: v.get("class").and_then(Value::as_str).unwrap_or("Notepad").to_string(),
                },
                password: bool_arg(v, "password", false)?,
                console: bool_arg(v, "console", false)?,
                modifiers: bool_arg(v, "modifiers", false)?,
            };
            Action::SelectionTrigger { kind, at, fake }
        }
        "select_icon" => {
            let op = str_arg(v, "op")?;
            if !["click", "hover", "leave", "dismiss"].contains(&op.as_str()) {
                return Err(ApiError::bad_request(format!("op 应为 click、hover、leave 或 dismiss,而不是 {op}")));
            }
            Action::SelectIcon(op)
        }
        "select_input" => match str_arg(v, "kind")?.as_str() {
            "mouse_down" => Action::SelectInput(crate::select::UserInput::MouseDown(
                point_arg(v)?.ok_or_else(|| ApiError::bad_request("mouse_down 要带 at"))?,
            )),
            "key" => Action::SelectInput(crate::select::UserInput::Key),
            other => return Err(ApiError::bad_request(format!("kind 应为 mouse_down 或 key,而不是 {other}"))),
        },
        "shortcut_reset" => {
            if bool_arg(v, "all", false)? {
                Action::ShortcutResetAll(step_arg(v)?)
            } else {
                Action::ShortcutReset(shortcut_action_arg(v)?)
            }
        }
        "vocab_set_current" => Action::VocabSetCurrent(id_arg(v)?),
        "vocab_remove" => Action::VocabRemove { word: str_arg(v, "word")?, id: uint_arg(v, "id")? },
        "vocab_export" => Action::VocabExport { id: id_arg(v)?, path: str_arg(v, "path")? },
        "tab_strip" => {
            let target = match v.get("target") {
                None | Some(Value::Null) => Target::Main,
                Some(t) => t.as_str().and_then(parse_target).ok_or_else(|| ApiError::bad_request("target 应为 main 或 popup:<编号>"))?,
            };
            let num = |name: &str| -> Result<f32, ApiError> {
                v.get(name)
                    .and_then(Value::as_f64)
                    .filter(|x| x.is_finite() && x.abs() <= 10_000.)
                    .map(|x| x as f32)
                    .ok_or_else(|| ApiError::bad_request(format!("缺少参数 {name}(应为绝对值不超过 10000 的数)")))
            };
            let op = match str_arg(v, "op")?.as_str() {
                "wheel" => StripOp::Wheel(num("lines")?),
                "drag" => StripOp::Drag { dx: num("dx")?, from: uint_arg(v, "from")?.map(|x| x as usize) },
                "toggle_list" => StripOp::ToggleList,
                "frame" => StripOp::Frame,
                "pick" => StripOp::Pick(uint_arg(v, "key")?.ok_or_else(|| ApiError::bad_request("pick 要带参数 key"))? as usize),
                other => return Err(ApiError::bad_request(format!("没有这个标签栏操作: {other}"))),
            };
            Action::TabStrip { target, op }
        }
        other => return Err(ApiError::not_found(format!("没有这个操作: {other}"))),
    })
}

pub(crate) fn parse_wait(v: &Value) -> Result<Wait, ApiError> {
    let until = match str_arg(v, "until")?.as_str() {
        "idle" => Until::Idle,
        "dicts_ready" => Until::DictsReady,
        "page_ready" => Until::PageReady(uint_arg(v, "query")?),
        "online_idle" => Until::OnlineIdle,
        "sync_idle" => Until::SyncIdle,
        "sync_round" => Until::SyncRound(uint_arg(v, "round")?.ok_or_else(|| ApiError::bad_request("sync_round 要带参数 round"))?),
        "popup_ready" => {
            Until::PopupReady(uint_arg(v, "popup")?.ok_or_else(|| ApiError::bad_request("popup_ready 要带参数 popup"))?)
        }
        "js" => Until::Js(str_arg(v, "script")?),
        other => {
            return Err(ApiError::bad_request(format!("until 应为 idle、dicts_ready、page_ready、popup_ready、online_idle 或 js,而不是 {other}")));
        }
    };
    Ok(Wait {
        until,
        timeout: ms_arg(v, "timeout_ms", DEFAULT_WAIT, MAX_WAIT)?,
        quiet: ms_arg(v, "quiet_ms", DEFAULT_QUIET, MAX_WAIT)?,
    })
}

/// 处理一个请求:先查路径、来源、令牌,再路由,需要时交给界面线程。
fn handle(request: &mut Request, port: u16, token: &str, tx: &async_channel::Sender<Call>) -> Reply {
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("");
    if path != "/debug" && !path.starts_with("/debug/") {
        return ApiError::not_found(format!("没有这个接口: {path}")).reply();
    }
    if !http::origin_allowed(request) {
        return ApiError::new(403, "forbidden_origin", "只接受本机来源的请求").reply();
    }
    if !http::host_allowed(request, port) {
        return ApiError::new(403, "forbidden_host", "Host 只能是本机地址加本服务的端口").reply();
    }
    if !http::authorized(request, token) {
        return ApiError::new(401, "unauthorized", "缺少令牌或令牌不对")
            .reply()
            .with_header(http::fixed_header("WWW-Authenticate", "Bearer"));
    }
    let body = match request.method() {
        Method::Post => match http::read_body(request, MAX_BODY) {
            Ok(b) => b,
            Err(_) => return ApiError::new(413, "too_large", "请求正文超过 1 MB").reply(),
        },
        _ => Vec::new(),
    };
    let route = match route(request.method(), &url, &body) {
        Ok(r) => r,
        Err(e) => return e.reply(),
    };
    let result = match route {
        Route::Index => Ok(Out::Json(200, json!({"api": API_VERSION, "endpoints": ENDPOINTS}))),
        Route::Console(n) => Ok(Out::Json(200, super::log::console_since(n))),
        Route::Requests(n) => Ok(Out::Json(200, super::log::requests_since(n))),
        Route::Options { open_external, activate_popups, clipboard_memory, online, stage10, sync } => {
            if let Some(ms) = stage10.clock_offset_ms {
                crate::wordlog::set_clock_offset_ms(ms);
            }
            if let Some(on) = stage10.db_fail_writes {
                crate::words_db::set_fail_writes(on);
            }
            if let Some(on) = stage10.select_uia {
                crate::select_flow::set_skip_uia(!on);
            }
            if let Some(on) = open_external {
                super::log::set_open_external(on);
            }
            if let Some(on) = activate_popups {
                super::log::set_activate_popups(on);
            }
            if let Some(on) = clipboard_memory {
                super::log::set_clipboard_memory(on);
            }
            let sync = match sync {
                Some(o) => match call_ui(tx, Op::SetSync(o), CALL_TIMEOUT) {
                    Ok(Out::Json(_, v)) => Some(v),
                    Ok(_) => None,
                    Err(e) => return e.reply(),
                },
                None => None,
            };
            let online = match online {
                Some(o) => match call_ui(tx, Op::SetOnline(o), CALL_TIMEOUT) {
                    Ok(Out::Json(_, v)) => Some(v),
                    Ok(_) => None,
                    Err(e) => return e.reply(),
                },
                None => None,
            };
            Ok(Out::Json(
                200,
                json!({
                    "open_external": super::log::open_external(),
                    "activate_popups": super::log::activate_popups(),
                    "clipboard": super::log::clipboard_mode(),
                    "online": online,
                    "sync": sync,
                    "clock_offset_ms": crate::wordlog::clock_offset_ms(),
                    "db_fail_writes": crate::words_db::fail_writes(),
                    "select_uia": !crate::select_flow::skip_uia(),
                }),
            ))
        }
        Route::Ui(op, timeout) => call_ui(tx, op, timeout),
    };
    match result {
        Ok(Out::Json(status, v)) => http::json(status, &v),
        Ok(Out::Png { bytes, width, height }) => http::bytes(200, "image/png", bytes)
            .with_header(http::fixed_header("X-Width", &width.to_string()))
            .with_header(http::fixed_header("X-Height", &height.to_string())),
        Err(e) => e.reply(),
    }
}

/// 把操作发给界面线程并等回复。等待时间是操作的超时再加 2 秒。
fn call_ui(tx: &async_channel::Sender<Call>, op: Op, timeout: Duration) -> CallResult {
    let (reply, result) = mpsc::channel();
    tx.try_send(Call { op, reply }).map_err(|_| ApiError::window_closed())?;
    match result.recv_timeout(timeout + Duration::from_secs(2)) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ApiError::timeout("界面线程没有及时响应")),
        // 界面线程丢掉了回复端:主窗口已关闭
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(ApiError::window_closed()),
    }
}

/// 运行中的调试接口。丢弃时停止服务并删除 `debug-endpoint.json`。
pub(crate) struct Service {
    server: LoopbackServer,
    pub token: String,
    endpoint_file: PathBuf,
}

impl Service {
    /// 在 `127.0.0.1:<端口>` 上启动,并把地址和令牌写进 `endpoint_file`。
    pub fn start(
        port: u16,
        tx: async_channel::Sender<Call>,
        endpoint_file: PathBuf,
        devtools_port: Option<u16>,
    ) -> Result<Self, String> {
        let token = ::platform::secrets::random_token()?;
        let t = token.clone();
        let server = LoopbackServer::start("debug", port, Arc::new(move |r: &mut Request, port: u16| handle(r, port, &t, &tx)))
            .map_err(|e| e.replacen("debug", "调试接口", 1))?;
        let service = Self { server, token, endpoint_file };
        let info = json!({
            "api": API_VERSION,
            "pid": std::process::id(),
            "url": service.url(),
            "token": service.token,
            "devtools_port": devtools_port,
        });
        write_atomically(&service.endpoint_file, info.to_string().as_bytes())
            .map_err(|e| format!("写 {} 失败: {e}", service.endpoint_file.display()))?;
        Ok(service)
    }

    pub fn port(&self) -> u16 {
        self.server.port()
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/debug", self.port())
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.endpoint_file);
    }
}

/// 先写临时文件再改名,读的一方不会读到半截内容。
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(url: &str) -> Result<Route, ApiError> {
        route(&Method::Get, url, b"")
    }

    #[test]
    fn routes() {
        assert_eq!(get("/debug"), Ok(Route::Index));
        assert_eq!(get("/debug/"), Ok(Route::Index));
        assert_eq!(get("/debug/state"), Ok(Route::Ui(Op::State { candidates: 50, history: 50, vocab: 50 }, CALL_TIMEOUT)));
        assert_eq!(get("/debug/state?candidates=7"), Ok(Route::Ui(Op::State { candidates: 7, history: 50, vocab: 50 }, CALL_TIMEOUT)));
        assert_eq!(get("/debug/state?x=1&candidates=1000"), Ok(Route::Ui(Op::State { candidates: 1000, history: 50, vocab: 50 }, CALL_TIMEOUT)));
        assert_eq!(route(&Method::Post, "/debug/quit", b""), Ok(Route::Ui(Op::Quit, CALL_TIMEOUT)));
    }

    #[test]
    fn bad_requests() {
        assert_eq!(get("/debug/state?history=3&vocab=0"), Ok(Route::Ui(Op::State { candidates: 50, history: 3, vocab: 0 }, CALL_TIMEOUT)));
        for bad in ["/debug/state?candidates=1001", "/debug/state?candidates=-1", "/debug/state?candidates=", "/debug/state?history=1001", "/debug/state?vocab=x"] {
            assert_eq!(get(bad).unwrap_err().code, "bad_request", "{bad}");
        }
        assert_eq!(get("/debug/nope").unwrap_err().status, 404);
        assert_eq!(get("/debug/quit").unwrap_err().status, 404, "退出只接受 POST");
        assert_eq!(route(&Method::Post, "/debug/state", b"").unwrap_err().status, 404);
        assert_eq!(route(&Method::Post, "/debug/action/nope", b"").unwrap_err().status, 404);
        assert_eq!(route(&Method::Post, "/debug/action/set_text", b"[1]").unwrap_err().code, "bad_request");
        assert_eq!(route(&Method::Post, "/debug/action/set_text", b"{oops").unwrap_err().code, "bad_request");
    }

    fn action(name: &str, body: Value) -> Result<Action, ApiError> {
        parse_action(name, &body)
    }

    /// 第 12 阶段 A-15
    #[test]
    fn stage12_translate_actions() {
        use crate::translate_page::{TextBox, TranslateOp as T};
        use crate::translate_session::{Lang, Side};
        let t = |v: Value| action("translate", v);
        assert_eq!(action("set_view", json!({"view": "translate"})), Ok(Action::SetView(crate::window::View::Translate)));
        assert_eq!(t(json!({"op": "set_text", "text": "hi"})), Ok(Action::Translate(T::SetText("hi".into()))));
        assert_eq!(t(json!({"op": "submit"})), Ok(Action::Translate(T::Submit)));
        assert_eq!(action("rail", json!({"item": "translate"})), Ok(Action::Rail(crate::window::View::Translate)));
        assert_eq!(action("rail", json!({"item": "lookup"})), Ok(Action::Rail(crate::window::View::Lookup)));
        assert!(action("rail", json!({"item": "vocab"})).is_err());
        assert_eq!(t(json!({"op": "tab", "key": 3})), Ok(Action::Translate(T::Tab(3))));
        assert_eq!(
            t(json!({"op": "lang", "side": "target", "lang": "en"})),
            Ok(Action::Translate(T::Lang(Side::Target, Lang::En)))
        );
        assert_eq!(
            t(json!({"op": "select", "box": "result", "start": 1, "end": 4})),
            Ok(Action::Translate(T::Select { from: TextBox::Result, start: 1, end: 4 }))
        );
        assert_eq!(t(json!({"op": "speak", "part": "result"})), Ok(Action::Translate(T::Speak(crate::speak::Part::Result))));
        for op in ["lookup", "copy", "retry", "clear", "open_settings"] {
            assert!(t(json!({"op": op})).is_ok(), "{op}");
        }
        for bad in [
            json!({}),
            json!({"op": "nope"}),
            json!({"op": "set_text"}),
            json!({"op": "tab"}),
            json!({"op": "lang", "side": "x", "lang": "en"}),
            json!({"op": "lang", "side": "source", "lang": "fr"}),
            json!({"op": "select", "box": "input", "start": 1}),
            json!({"op": "select", "box": "side", "start": 1, "end": 2}),
            json!({"op": "speak", "part": "x"}),
        ] {
            assert_eq!(t(bad.clone()).unwrap_err().status, 400, "{bad}");
        }
    }

    /// 第 13 阶段 A-21:新增的翻译页操作
    #[test]
    fn stage14_a22_analyze_actions() {
        use crate::analyze_page::AnalyzeOp as O;
        use online::ai::Style;
        let t = |v| action("analyze", v);
        assert_eq!(t(json!({"op": "set_text", "text": "hi"})), Ok(Action::Analyze(O::SetText("hi".into()))));
        assert_eq!(t(json!({"op": "submit"})), Ok(Action::Analyze(O::Submit)));
        assert_eq!(t(json!({"op": "style", "style": "technical"})), Ok(Action::Analyze(O::Style(Style::Technical))));
        for (op, o) in [("retry", O::Retry), ("copy", O::Copy), ("clear", O::Clear), ("open_settings", O::OpenSettings), ("select_all", O::SelectAll), ("lookup", O::Lookup)] {
            assert_eq!(t(json!({"op": op})), Ok(Action::Analyze(o)));
        }
        assert_eq!(t(json!({"op": "history_open", "index": 2})), Ok(Action::Analyze(O::HistoryOpen(2))));
        assert_eq!(t(json!({"op": "history_remove", "index": 0})), Ok(Action::Analyze(O::HistoryRemove(0))));
        assert_eq!(t(json!({"op": "history_clear", "step": "ask"})), Ok(Action::Analyze(O::HistoryClear("ask".into()))));
        assert!(t(json!({"op": "history_open"})).is_err());
        assert!(t(json!({"op": "nope"})).is_err());
        assert!(t(json!({"op": "style", "style": "loud"})).is_err());
        assert_eq!(action("set_view", json!({"view": "analyze"})), Ok(Action::SetView(crate::window::View::Analyze)));
        assert_eq!(action("rail", json!({"item": "analyze"})), Ok(Action::Rail(crate::window::View::Analyze)));
    }

    /// 第 16 阶段:阅读页的操作
    #[test]
    fn stage16_reading_actions() {
        use crate::reading_page::ReadingOp as O;
        let t = |v| action("reading", v);
        assert_eq!(t(json!({"op": "toggle", "word": "go"})), Ok(Action::Reading(O::Toggle("go".into()))));
        assert_eq!(t(json!({"op": "answer_until", "rank": 4000})), Ok(Action::Reading(O::AnswerUntil(4000))));
        assert_eq!(t(json!({"op": "pick", "word": "serene"})), Ok(Action::Reading(O::Pick("serene".into(), true))));
        assert_eq!(t(json!({"op": "pick", "word": "x", "on": false})), Ok(Action::Reading(O::Pick("x".into(), false))));
        assert_eq!(t(json!({"op": "percent", "value": 3})), Ok(Action::Reading(O::Percent(3))));
        assert_eq!(t(json!({"op": "length", "value": 500})), Ok(Action::Reading(O::Length(500))));
        assert_eq!(t(json!({"op": "genre", "genre": "xianxia"})), Ok(Action::Reading(O::Genre("xianxia".into()))));
        assert_eq!(t(json!({"op": "with_zh", "on": true})), Ok(Action::Reading(O::WithZh(true))));
        assert_eq!(t(json!({"op": "open", "id": 12})), Ok(Action::Reading(O::Open(12))));
        assert_eq!(t(json!({"op": "book", "id": 2})), Ok(Action::Reading(O::Book(2))));
        for (op, o) in [("start_test", O::StartTest), ("next", O::Next), ("generate", O::Generate), ("simplify", O::Simplify), ("lookup", O::Lookup)] {
            assert_eq!(t(json!({"op": op})), Ok(Action::Reading(o)));
        }
        assert!(t(json!({"op": "percent", "value": 300})).is_err());
        assert!(t(json!({"op": "with_zh"})).is_err());
        assert!(t(json!({"op": "nope"})).is_err());
        use crate::reading_page::{Phase, SortKey};
        assert_eq!(t(json!({"op": "goto", "page": "read"})), Ok(Action::Reading(O::Goto(Phase::Read))));
        assert!(t(json!({"op": "goto", "page": "intro"})).is_err());
        assert_eq!(t(json!({"op": "sort", "key": "used"})), Ok(Action::Reading(O::Sort(SortKey::Used, None))));
        assert_eq!(t(json!({"op": "sort", "key": "added", "desc": false})), Ok(Action::Reading(O::Sort(SortKey::Added, Some(false)))));
        assert!(t(json!({"op": "sort", "key": "coca"})).is_err());
        assert_eq!(t(json!({"op": "click", "index": 3, "shift": true})), Ok(Action::Reading(O::Click { index: 3, ctrl: false, shift: true })));
        assert_eq!(t(json!({"op": "click", "index": 0, "ctrl": true})), Ok(Action::Reading(O::Click { index: 0, ctrl: true, shift: false })));
        assert_eq!(action("set_view", json!({"view": "reading"})), Ok(Action::SetView(crate::window::View::Reading)));
        assert_eq!(action("rail", json!({"item": "reading"})), Ok(Action::Rail(crate::window::View::Reading)));
        assert_eq!(action("rail", json!({"item": "favorites"})), Ok(Action::Rail(crate::window::View::Favorites)));
        use crate::favorites_page::FavoritesOp;
        assert_eq!(action("favorites", json!({"op": "toggle", "index": 2})), Ok(Action::Favorites(FavoritesOp::Toggle(2))));
        assert_eq!(action("favorites", json!({"op": "analyze", "index": 1})), Ok(Action::Favorites(FavoritesOp::Analyze(1))));
        assert_eq!(action("translate", json!({"op": "analyze"})), Ok(Action::Translate(crate::translate_page::TranslateOp::Analyze)));
        assert!(action("favorites", json!({"op": "toggle"})).is_err() && action("favorites", json!({"op": "x", "index": 0})).is_err());
    }

    #[test]
    fn stage14_a19_ai_actions() {
        use crate::ai_popup::AiOp;
        use online::ai::Style;
        assert_eq!(
            action("ai_set", json!({"provider": "openai", "key": "ok-1"})),
            Ok(Action::AiSet { provider: "openai".into(), fields: [Some("ok-1".into()), None, None], op: "save".into() })
        );
        assert_eq!(
            action("ai_set", json!({"provider": "custom", "model": "m", "base_url": "http://x", "op": "test"})),
            Ok(Action::AiSet { provider: "custom".into(), fields: [None, Some("m".into()), Some("http://x".into())], op: "test".into() })
        );
        assert_eq!(action("ai_style", json!({"style": "formal"})), Ok(Action::AiStyle(Style::Formal)));
        assert_eq!(action("ai_alt_cc", json!({"on": false})), Ok(Action::AiAltCc(false)));
        assert_eq!(
            action("ai_trigger", json!({"text": "I has", "at": [1, 2]})),
            Ok(Action::AiTrigger { text: Some("I has".into()), at: Some((1, 2)), own: false })
        );
        assert_eq!(action("ai_trigger", json!({"text": null, "own": true})), Ok(Action::AiTrigger { text: None, at: None, own: true }));
        let p = |v: Value| action("ai_popup_action", v);
        assert_eq!(p(json!({"id": 3, "op": "style", "style": "casual"})), Ok(Action::AiPopupOp { id: 3, op: AiOp::Style(Style::Casual) }));
        for (name, op) in [
            ("retry", AiOp::Retry),
            ("copy", AiOp::Copy),
            ("apply", AiOp::Apply),
            ("close", AiOp::Close),
            ("open_settings", AiOp::OpenSettings),
            ("hover", AiOp::Hover(true)),
        ] {
            assert_eq!(p(json!({"id": 1, "op": name})), Ok(Action::AiPopupOp { id: 1, op }), "{name}");
        }
        assert_eq!(action("key", json!({"keys": "enter", "target": "ai:2"})), Ok(Action::AiPopupKey { id: 2, keys: vec!["enter".into()] }));
        assert_eq!(parse_target("ai:7"), Some(Target::Ai(7)));
        for (name, bad) in [
            ("ai_set", json!({})),
            ("ai_set", json!({"provider": "openai", "op": "delete"})),
            ("ai_set", json!({"provider": "openai", "key": 1})),
            ("ai_style", json!({"style": "poetic"})),
            ("ai_alt_cc", json!({})),
            ("ai_trigger", json!({"text": 5})),
            ("ai_popup_action", json!({"op": "copy"})),
            ("ai_popup_action", json!({"id": 1, "op": "dance"})),
            ("ai_popup_action", json!({"id": 1, "op": "style"})),
            ("key", json!({"keys": "enter", "target": "ai:x"})),
        ] {
            assert!(action(name, bad.clone()).is_err(), "{name} {bad}");
        }
    }

    #[test]
    fn stage13_translate_actions() {
        use crate::translate_page::{TextBox, TranslateOp as T};
        use crate::translate_session::ResultView;
        let t = |v: Value| action("translate", v);
        assert_eq!(t(json!({"op": "view", "mode": "source"})), Ok(Action::Translate(T::View(ResultView::Source))));
        assert_eq!(t(json!({"op": "view", "mode": "rendered"})), Ok(Action::Translate(T::View(ResultView::Rendered))));
        assert_eq!(t(json!({"op": "select_all", "box": "result"})), Ok(Action::Translate(T::SelectAll(TextBox::Result))));
        assert_eq!(t(json!({"op": "select_all", "box": "input"})), Ok(Action::Translate(T::SelectAll(TextBox::Input))));
        for bad in [
            json!({"op": "view"}),
            json!({"op": "view", "mode": "preview"}),
            json!({"op": "select_all"}),
            json!({"op": "select_all", "box": "side"}),
        ] {
            assert_eq!(t(bad.clone()).unwrap_err().status, 400, "{bad}");
        }
    }

    #[test]
    fn actions() {
        use crate::settings_page::SettingsTab;
        use crate::window::View;
        assert_eq!(
            route(&Method::Post, "/debug/action/focus_search", b""),
            Ok(Route::Ui(Op::Action(Action::FocusSearch), CALL_TIMEOUT))
        );
        assert_eq!(action("set_text", json!({"text": "appl"})), Ok(Action::SetText("appl".into())));
        assert_eq!(
            action("key", json!({"keys": " down  alt-left "})),
            Ok(Action::Key(vec!["down".into(), "alt-left".into()]))
        );
        assert_eq!(action("select", json!({"index": 3})), Ok(Action::Select { index: 3, click: false, list: crate::sidebar::SideView::Candidates }));
        assert_eq!(action("select", json!({"index": 0, "mode": "click"})), Ok(Action::Select { index: 0, click: true, list: crate::sidebar::SideView::Candidates }));
        assert_eq!(
            action("select", json!({"index": 2, "mode": "click", "list": "history"})),
            Ok(Action::Select { index: 2, click: true, list: crate::sidebar::SideView::History })
        );
        assert_eq!(action("lookup", json!({"word": "went"})), Ok(Action::Lookup { word: "went".into(), record: true }));
        assert_eq!(
            action("lookup", json!({"word": "go", "record": false})),
            Ok(Action::Lookup { word: "go".into(), record: false })
        );
        assert_eq!(action("set_theme", json!({"preset": 20})), Ok(Action::SetTheme(20)));
        assert_eq!(action("set_theme", json!({"custom": true})), Ok(Action::LoadCustomTheme));
        assert_eq!(action("set_developer", json!({"on": false})), Ok(Action::SetDeveloper(false)));
        assert_eq!(action("set_mcp", json!({"on": true})), Ok(Action::SetMcp(true)));
        assert_eq!(action("mcp_regenerate_token", json!({})), Ok(Action::McpRegenerateToken));
        assert_eq!(action("set_browser", json!({"on": true})), Ok(Action::SetBrowser(true)));
        assert_eq!(action("browser_regenerate_token", json!({})), Ok(Action::BrowserRegenerateToken));
        assert_eq!(action("reset_dict_style", json!({"slot": 3})), Ok(Action::ResetDictStyle(3)));
        assert_eq!(action("set_view", json!({"view": "lookup"})), Ok(Action::SetView(View::Lookup)));
        assert_eq!(
            action("set_view", json!({"view": "settings/developer"})),
            Ok(Action::SetView(View::Settings(SettingsTab::Developer)))
        );
        assert_eq!(action("scroll_to_dict", json!({"key": 2})), Ok(Action::ScrollToDict(2)));
        // 词典标签栏(词典标签栏滚动.md A-03)
        assert_eq!(
            action("tab_strip", json!({"op": "wheel", "lines": -3})),
            Ok(Action::TabStrip { target: Target::Main, op: StripOp::Wheel(-3.) })
        );
        assert_eq!(
            action("tab_strip", json!({"op": "drag", "dx": -200.5, "from": 2, "target": "popup:4"})),
            Ok(Action::TabStrip { target: Target::Popup(4), op: StripOp::Drag { dx: -200.5, from: Some(2) } })
        );
        assert_eq!(
            action("tab_strip", json!({"op": "toggle_list", "target": "main"})),
            Ok(Action::TabStrip { target: Target::Main, op: StripOp::ToggleList })
        );
        assert_eq!(action("tab_strip", json!({"op": "pick", "key": 7})), Ok(Action::TabStrip { target: Target::Main, op: StripOp::Pick(7) }));
        assert_eq!(action("tab_strip", json!({"op": "frame"})), Ok(Action::TabStrip { target: Target::Main, op: StripOp::Frame }));

        // A-16:词典管理的操作
        assert_eq!(
            action("add_dicts", json!({"paths": [r"C:\a.mdx", "b"]})),
            Ok(Action::AddDicts(vec![r"C:\a.mdx".into(), "b".into()]))
        );
        assert_eq!(action("add_dicts", json!({"paths": []})), Ok(Action::AddDicts(vec![])));
        assert_eq!(action("remove_dict", json!({"slot": 3})), Ok(Action::RemoveDict(3)));
        assert_eq!(
            action("set_dict_enabled", json!({"slot": 3, "enabled": false})),
            Ok(Action::SetDictEnabled { slot: 3, enabled: false })
        );
        assert_eq!(action("move_dict", json!({"slot": 3, "to": 0})), Ok(Action::MoveDict { slot: 3, to: 0 }));
        assert_eq!(action("set_dict_invert", json!({"slot": 1, "on": true})), Ok(Action::SetDictInvert { slot: 1, on: true }));
        assert_eq!(
            action("set_capture", json!({"interval_ms": 700})),
            Ok(Action::SetCapture { enabled: None, interval_ms: Some(700) })
        );
        assert_eq!(
            action("set_capture", json!({"enabled": true})),
            Ok(Action::SetCapture { enabled: Some(true), interval_ms: None })
        );

        for (name, body) in [
            ("add_dicts", json!({})),
            ("add_dicts", json!({"paths": "C:\\a.mdx"})),
            ("add_dicts", json!({"paths": [1]})),
            ("remove_dict", json!({})),
            ("remove_dict", json!({"slot": "1"})),
            ("set_dict_enabled", json!({"slot": 1})),
            ("set_dict_enabled", json!({"slot": 1, "enabled": "yes"})),
            ("move_dict", json!({"slot": 1})),
            ("move_dict", json!({"slot": 1, "to": -1})),
            ("set_dict_invert", json!({"slot": 1})),
            ("set_capture", json!({"interval_ms": 50})),
            ("set_capture", json!({"interval_ms": 1001})),
            ("set_capture", json!({"enabled": 1})),
            ("set_text", json!({})),
            ("set_text", json!({"text": 1})),
            ("key", json!({"keys": "  "})),
            ("select", json!({"index": -1})),
            ("select", json!({"index": 1, "mode": "hover"})),
            ("lookup", json!({"word": "x", "record": "yes"})),
            ("set_theme", json!({"preset": 0})),
            ("set_theme", json!({"preset": 21})),
            // A-15:第 8 阶段新增的操作
            ("set_theme", json!({"preset": 4, "custom": true})),
            ("set_theme", json!({"custom": false})),
            ("set_theme", json!({"custom": "yes"})),
            ("set_developer", json!({})),
            ("set_developer", json!({"on": "no"})),
            ("set_mcp", json!({})),
            ("set_mcp", json!({"on": 1})),
            ("reset_dict_style", json!({})),
            ("reset_dict_style", json!({"slot": -1})),
            ("set_view", json!({"view": "settings/nope"})),
            ("scroll_to_dict", json!({})),
            ("tab_strip", json!({})),
            ("tab_strip", json!({"op": "spin"})),
            ("tab_strip", json!({"op": "wheel"})),
            ("tab_strip", json!({"op": "wheel", "lines": "3"})),
            ("tab_strip", json!({"op": "wheel", "lines": 1e9})),
            ("tab_strip", json!({"op": "drag"})),
            ("tab_strip", json!({"op": "drag", "dx": 10, "from": -1})),
            ("tab_strip", json!({"op": "pick"})),
            ("tab_strip", json!({"op": "toggle_list", "target": "side"})),
        ] {
            assert_eq!(action(name, body.clone()).unwrap_err().code, "bad_request", "{name} {body}");
        }
    }

    #[test]
    fn waits() {
        let w = parse_wait(&json!({"until": "idle"})).unwrap();
        assert_eq!(w, Wait { until: Until::Idle, timeout: DEFAULT_WAIT, quiet: DEFAULT_QUIET });
        let w = parse_wait(&json!({"until": "page_ready", "query": 12, "timeout_ms": 3000, "quiet_ms": 0})).unwrap();
        assert_eq!(w, Wait { until: Until::PageReady(Some(12)), timeout: Duration::from_secs(3), quiet: Duration::ZERO });
        assert_eq!(parse_wait(&json!({"until": "page_ready"})).unwrap().until, Until::PageReady(None));
        assert_eq!(parse_wait(&json!({"until": "dicts_ready"})).unwrap().until, Until::DictsReady);
        // 调用方的等待时间就是 wait 的超时
        let w = Wait { until: Until::Idle, timeout: Duration::from_millis(500), quiet: DEFAULT_QUIET };
        assert_eq!(
            route(&Method::Post, "/debug/wait", br#"{"until":"idle","timeout_ms":500}"#),
            Ok(Route::Ui(Op::Wait(w), Duration::from_millis(500)))
        );
        for bad in [
            json!({}),
            json!({"until": "soon"}),
            json!({"until": "idle", "timeout_ms": 60001}),
            json!({"until": "page_ready", "query": "x"}),
        ] {
            assert_eq!(parse_wait(&bad).unwrap_err().code, "bad_request", "{bad}");
        }
    }

    /// 第 7 阶段 A-18:`options.online` 和翻译引擎的操作
    #[test]
    fn a18_online_options_and_translators() {
        let ok = parse_online_options(
            &json!({"endpoints": {"bing": "http://127.0.0.1:9/bing", "deepl_free": "http://[::1]:9"}, "block_external": true, "timeout_ms": 1500}),
            true,
        )
        .unwrap();
        assert_eq!(ok.endpoints.len(), 2);
        assert_eq!((ok.block_external, ok.timeout_ms, ok.reset_endpoints), (Some(true), Some(1500), false));
        assert!(parse_online_options(&json!({"endpoints": "default"}), true).unwrap().reset_endpoints);
        for bad in [
            json!({"endpoints": {"bing": "https://127.0.0.1:9"}}),
            json!({"endpoints": {"bing": "http://example.com"}}),
            json!({"endpoints": {"bing": "http://u:p@127.0.0.1:9"}}),
            json!({"endpoints": {"cambridge": "http://127.0.0.1:9"}}),
            json!({"endpoints": {"bing": 1}}),
            json!({"timeout_ms": 100}),
            json!({"timeout_ms": 20001}),
            json!({"block_external": "yes"}),
            json!({"nope": 1}),
            json!("x"),
        ] {
            assert_eq!(parse_online_options(&bad, true).unwrap_err().status, 400, "{bad}");
        }
        // 非测试模式一律 409(地址合法也不行)
        let e = parse_online_options(&json!({"endpoints": {"bing": "http://127.0.0.1:9"}}), false).unwrap_err();
        assert_eq!(e.status, 409);

        let a = |name: &str, v: Value| parse_action(name, &v);
        assert_eq!(
            a("translator_set", json!({"id": "azure", "fields": {"key": "k", "region": ""}, "enabled": true})),
            Ok(Action::TranslatorSet {
                id: "azure".into(),
                fields: Some(vec![("key".into(), "k".into()), ("region".into(), String::new())]),
                enabled: Some(true),
            })
        );
        assert_eq!(
            a("translator_set", json!({"id": "azure"})),
            Ok(Action::TranslatorSet { id: "azure".into(), fields: None, enabled: None })
        );
        assert_eq!(a("translator_move", json!({"id": "deepl", "to": 0})), Ok(Action::TranslatorMove { id: "deepl".into(), to: 0 }));
        assert_eq!(a("translator_test", json!({"id": "google"})), Ok(Action::TranslatorTest { id: "google".into(), fields: None }));
        assert_eq!(a("translator_open_key_page", json!({"id": "youdao"})), Ok(Action::TranslatorOpenKeyPage("youdao".into())));
        for (name, v) in [
            ("translator_set", json!({})),
            ("translator_set", json!({"id": "azure", "fields": {"key": 1}})),
            ("translator_set", json!({"id": "azure", "fields": []})),
            ("translator_set", json!({"id": "azure", "enabled": "on"})),
            ("translator_move", json!({"id": "deepl"})),
            ("translator_move", json!({"to": 1})),
            ("translator_test", json!({})),
            ("translator_open_key_page", json!({})),
        ] {
            assert_eq!(a(name, v.clone()).unwrap_err().status, 400, "{name} {v}");
        }
        let set = Action::TranslatorSet { id: "azure".into(), fields: None, enabled: None };
        assert_eq!(gate_action(&set, false).unwrap_err().status, 409);
        assert!(gate_action(&set, true).is_ok());
        assert!(gate_action(&Action::TranslatorTest { id: "azure".into(), fields: None }, false).is_ok());
        assert_eq!(parse_wait(&json!({"until": "online_idle"})).unwrap().until, Until::OnlineIdle);
    }

    #[test]
    fn page_inspection_routes() {
        assert_eq!(get("/debug/console"), Ok(Route::Console(0)));
        assert_eq!(get("/debug/requests?since=42"), Ok(Route::Requests(42)));
        assert_eq!(get("/debug/console?since=x").unwrap_err().code, "bad_request");
        assert_eq!(
            route(&Method::Post, "/debug/options", b""),
            Ok(Route::Options { open_external: None, activate_popups: None, clipboard_memory: None, online: None, stage10: Default::default(), sync: None })
        );
        assert_eq!(
            route(&Method::Post, "/debug/options", br#"{"open_external":false,"activate_popups":false}"#),
            Ok(Route::Options {
                open_external: Some(false),
                activate_popups: Some(false),
                clipboard_memory: None,
                online: None,
                stage10: Default::default(),
                sync: None,
            })
        );
        assert_eq!(
            route(&Method::Post, "/debug/options", br#"{"clipboard":"memory"}"#),
            Ok(Route::Options { open_external: None, activate_popups: None, clipboard_memory: Some(true), online: None, stage10: Default::default(), sync: None })
        );
        assert_eq!(route(&Method::Post, "/debug/options", br#"{"clipboard":"x"}"#).unwrap_err().code, "bad_request");
        // 第 10 阶段 A-42
        assert_eq!(parse_stage10_opts(&json!({"clock_offset_ms": 61000}), true).unwrap().clock_offset_ms, Some(61000));
        assert_eq!(parse_stage10_opts(&json!({"db_fail_writes": true}), true).unwrap().db_fail_writes, Some(true));
        assert_eq!(parse_stage10_opts(&json!({"clock_offset_ms": 1}), false).unwrap_err().status, 409);
        assert_eq!(parse_stage10_opts(&json!({"clock_offset_ms": "x"}), true).unwrap_err().status, 400);
        assert_eq!(parse_stage10_opts(&json!({}), false), Ok(Stage10Opts::default()));
        assert_eq!(parse_stage10_opts(&json!({"select_uia": false}), false).unwrap().select_uia, Some(false));
        // 双击和划词的操作
        let a = |n: &str, v: Value| parse_action(n, &v);
        assert!(matches!(a("set_select", json!({"double": true, "sensitivity": "high", "excluded": ["Code"]})),
            Ok(Action::SetSelect { double: Some(true), drag: None, excluded: Some(ref e), .. }) if e == &vec!["code.exe".to_string()]));
        assert!(matches!(a("selection_trigger", json!({"kind": "double", "text": "studies", "at": [100, 200]})),
            Ok(Action::SelectionTrigger { kind: "double", at: (100, 200), .. })));
        assert_eq!(a("select_icon", json!({"op": "click"})), Ok(Action::SelectIcon("click".into())));
        assert_eq!(a("select_input", json!({"kind": "key"})), Ok(Action::SelectInput(crate::select::UserInput::Key)));
        for (n, v) in [
            ("set_select", json!({"sensitivity": "max"})),
            ("set_select", json!({"double": "yes"})),
            ("set_select", json!({"excluded": [""]})),
            ("selection_trigger", json!({"kind": "triple", "text": "x", "at": [1, 2]})),
            ("selection_trigger", json!({"kind": "double", "text": "x"})),
            ("selection_trigger", json!({"kind": "double", "text": "x", "at": [1, 2], "source": "ocr"})),
            ("select_icon", json!({"op": "poke"})),
            ("select_input", json!({"kind": "mouse_down"})),
        ] {
            assert_eq!(a(n, v.clone()).unwrap_err().status, 400, "{n} {v}");
        }
        assert_eq!(get("/debug/online?since=3"), Ok(Route::Ui(Op::OnlineLog(3), CALL_TIMEOUT)));
        assert_eq!(route(&Method::Post, "/debug/options", br#"{"activate_popups":"no"}"#).unwrap_err().code, "bad_request");
        assert_eq!(route(&Method::Post, "/debug/options", br#"{"open_external":1}"#).unwrap_err().code, "bad_request");

        let eval = |b: &[u8]| route(&Method::Post, "/debug/eval", b);
        assert_eq!(
            eval(br#"{"script":"return 1"}"#),
            Ok(Route::Ui(Op::Eval { script: "return 1".into(), target: Target::Main, timeout: DEFAULT_EVAL }, DEFAULT_EVAL))
        );
        assert_eq!(
            eval(br#"{"script":"x","target":"popup:3","timeout_ms":200}"#),
            Ok(Route::Ui(Op::Eval { script: "x".into(), target: Target::Popup(3), timeout: Duration::from_millis(200) }, Duration::from_millis(200)))
        );
        for bad in [&br#"{}"#[..], br#"{"script":"x","target":"popup:"}"#, br#"{"script":"x","target":"side"}"#] {
            assert_eq!(eval(bad).unwrap_err().code, "bad_request");
        }
        assert_eq!(parse_wait(&json!({"until": "js", "script": "return true"})).unwrap().until, Until::Js("return true".into()));
        assert_eq!(parse_wait(&json!({"until": "js"})).unwrap_err().code, "bad_request");
    }

    #[test]
    fn eval_results() {
        let wrapped = wrap_script("return document.title");
        assert!(wrapped.contains("return document.title") && wrapped.starts_with("(function(){try{"));
        // WebView2 回传的是"字符串的 JSON"
        let raw = serde_json::to_string(r#"{"ok":true,"value":{"n":3}}"#).unwrap();
        assert_eq!(unwrap_result(&raw), json!({"ok": true, "value": {"n": 3}}));
        let raw = serde_json::to_string(r#"{"ok":false,"error":"TypeError: x"}"#).unwrap();
        assert_eq!(unwrap_result(&raw)["error"], json!("TypeError: x"));
        assert_eq!(unwrap_result("null")["ok"], json!(false));
        assert_eq!(unwrap_result("{oops")["ok"], json!(false));

        let ok = |v: Value| json!({"ok": true, "value": v});
        assert!(js_truthy(&ok(json!(true))) && js_truthy(&ok(json!(1))) && js_truthy(&ok(json!("x"))) && js_truthy(&ok(json!([]))));
        assert!(!js_truthy(&ok(json!(false))) && !js_truthy(&ok(json!(0))) && !js_truthy(&ok(json!(""))) && !js_truthy(&ok(Value::Null)));
        assert!(!js_truthy(&json!({"ok": false, "error": "x"})));
    }

    #[test]
    fn screenshot_routes() {
        let shot = |t| Ok(Route::Ui(Op::Screenshot(t), SCREENSHOT_TIMEOUT));
        assert_eq!(get("/debug/screenshot"), shot(Target::Main));
        assert_eq!(get("/debug/screenshot?target=main"), shot(Target::Main));
        assert_eq!(get("/debug/screenshot?target=popup:2"), shot(Target::Popup(2)));
        for bad in ["/debug/screenshot?target=popup:x", "/debug/screenshot?target="] {
            assert_eq!(get(bad).unwrap_err().code, "bad_request", "{bad}");
        }
        assert_eq!(route(&Method::Post, "/debug/screenshot", b"").unwrap_err().status, 404);
    }

    #[test]
    fn error_extra_fields() {
        let e = ApiError::timeout("x").with("busy", json!({"query_pending": true}));
        assert_eq!(e.extra.as_deref(), Some(&("busy", json!({"query_pending": true}))));
    }

    #[test]
    fn query_params() {
        assert_eq!(query_param("/a?b=1&c=2", "c"), Some("2"));
        assert_eq!(query_param("/a?b", "b"), Some(""));
        assert_eq!(query_param("/a", "b"), None);
        assert_eq!(query_param("/a?bb=1", "b"), None);
    }

    #[test]
    fn closed_window_and_timeout() {
        // 界面线程那头已经关闭
        let (tx, rx) = async_channel::unbounded::<Call>();
        drop(rx);
        assert_eq!(call_ui(&tx, Op::Quit, Duration::ZERO).unwrap_err().code, "window_closed");
        // 收到了命令但丢掉了回复端
        let (tx, rx) = async_channel::unbounded::<Call>();
        let t = std::thread::spawn(move || drop(rx.recv_blocking().unwrap()));
        assert_eq!(call_ui(&tx, Op::Quit, Duration::from_secs(5)).unwrap_err().code, "window_closed");
        t.join().unwrap();
    }

    /// 第 6 阶段 A-17:取词框的操作和等待
    #[test]
    fn stage6_popup_actions() {
        use crate::popup::PopupOp;
        assert_eq!(action("popup", json!({"text": "went"})), Ok(Action::Popup { text: "went".into(), at: None }));
        assert_eq!(
            action("popup", json!({"text": "went", "at": [-100, 20]})),
            Ok(Action::Popup { text: "went".into(), at: Some((-100, 20)) })
        );
        assert_eq!(
            action("capture_trigger", json!({"text": "x"})),
            Ok(Action::CaptureTrigger { text: "x".into(), changed: true, delay_ms: 0, has_text: true, at: None })
        );
        assert_eq!(
            action("capture_trigger", json!({"changed": false, "delay_ms": 150, "has_text": false, "at": [1, 2]})),
            Ok(Action::CaptureTrigger { text: String::new(), changed: false, delay_ms: 150, has_text: false, at: Some((1, 2)) })
        );
        let op = |body: Value| action("popup_action", body);
        assert_eq!(op(json!({"id": 3, "op": "back"})), Ok(Action::InPopup { id: 3, op: PopupOp::Back }));
        assert_eq!(op(json!({"id": 3, "op": "unpin"})), Ok(Action::InPopup { id: 3, op: PopupOp::Unpin }));
        assert_eq!(op(json!({"id": 3, "op": "tab", "key": 1})), Ok(Action::InPopup { id: 3, op: PopupOp::Tab(1) }));
        assert_eq!(
            op(json!({"id": 3, "op": "lookup", "word": "go"})),
            Ok(Action::InPopup { id: 3, op: PopupOp::Lookup("go".into()) })
        );
        assert_eq!(action("foreground", json!({"hwnd": 0})), Ok(Action::Foreground(0)));
        assert_eq!(action("foreground", json!({"hwnd": 132098})), Ok(Action::Foreground(132098)));
        assert_eq!(
            action("key", json!({"keys": "escape", "target": "popup:4"})),
            Ok(Action::PopupKey { id: 4, keys: vec!["escape".into()] })
        );
        assert_eq!(action("key", json!({"keys": "escape", "target": "main"})), Ok(Action::Key(vec!["escape".into()])));
        assert_eq!(parse_wait(&json!({"until": "popup_ready", "popup": 7})).unwrap().until, Until::PopupReady(7));

        for (name, body) in [
            ("popup", json!({"text": "x", "at": [1]})),
            ("popup", json!({"text": "x", "at": "1,2"})),
            ("popup", json!({"text": "x", "at": [1.5, 2]})),
            ("capture_trigger", json!({"text": 1})),
            ("capture_trigger", json!({"changed": "yes"})),
            ("capture_trigger", json!({"delay_ms": 60000})),
            ("popup_action", json!({"op": "back"})),
            ("popup_action", json!({"id": 1})),
            ("popup_action", json!({"id": 1, "op": "jump"})),
            ("popup_action", json!({"id": 1, "op": "tab"})),
            ("popup_action", json!({"id": 1, "op": "lookup"})),
            ("foreground", json!({})),
            ("foreground", json!({"hwnd": "0x10"})),
            ("key", json!({"keys": "escape", "target": "popup:x"})),
        ] {
            assert_eq!(action(name, body.clone()).unwrap_err().code, "bad_request", "{name} {body}");
        }
        assert_eq!(parse_wait(&json!({"until": "popup_ready"})).unwrap_err().code, "bad_request");
    }

    /// 第 9 阶段 A-23:新增操作的参数
    #[test]
    fn stage9_actions() {
        use crate::sidebar::SideView;
        let a = |n: &str, v: Value| parse_action(n, &v);
        assert_eq!(a("add_dict_folder", json!({"path": "C:\\d"})), Ok(Action::AddDictFolder("C:\\d".into())));
        assert_eq!(a("set_sidebar", json!({"view": "vocab"})), Ok(Action::SetSidebar(SideView::Vocab)));
        assert_eq!(a("history_clear", json!({"step": "ask"})), Ok(Action::HistoryClear("ask".into())));
        assert_eq!(a("vocab_star", json!({"on": true})), Ok(Action::VocabStar(true)));
        assert_eq!(a("vocab_create", json!({"name": "考研"})), Ok(Action::VocabCreate("考研".into())));
        assert_eq!(a("vocab_rename", json!({"id": 2, "name": "x"})), Ok(Action::VocabRename { id: 2, name: "x".into() }));
        assert_eq!(a("vocab_delete", json!({"id": 2, "step": "confirm"})), Ok(Action::VocabDelete { id: 2, step: "confirm".into() }));
        assert_eq!(a("vocab_set_current", json!({"id": 1})), Ok(Action::VocabSetCurrent(1)));
        assert_eq!(a("vocab_remove", json!({"word": "go"})), Ok(Action::VocabRemove { word: "go".into(), id: None }));
        assert_eq!(a("vocab_export", json!({"id": 1, "path": "x"})), Ok(Action::VocabExport { id: 1, path: "x".into() }));
        assert_eq!(
            a("popup_action", json!({"id": 3, "op": "star", "on": false})),
            Ok(Action::InPopup { id: 3, op: crate::popup::PopupOp::Star(false) })
        );
        assert_eq!(a("popup_action", json!({"id": 3, "op": "analyze"})), Ok(Action::InPopup { id: 3, op: crate::popup::PopupOp::Analyze }));
        for (n, v) in [
            ("add_dict_folder", json!({})),
            ("set_sidebar", json!({"view": "x"})),
            ("set_sidebar", json!({"view": 1})),
            ("history_clear", json!({"step": "yes"})),
            ("history_clear", json!({})),
            ("vocab_star", json!({"on": "1"})),
            ("vocab_create", json!({"name": 3})),
            ("vocab_rename", json!({"name": "x"})),
            ("vocab_delete", json!({"id": 1})),
            ("vocab_set_current", json!({"id": -1})),
            ("vocab_remove", json!({"id": 1})),
            ("vocab_export", json!({"id": 1})),
            ("select", json!({"index": 0, "list": "nope"})),
            ("popup_action", json!({"id": 1, "op": "star"})),
        ] {
            assert_eq!(a(n, v.clone()).unwrap_err().status, 400, "{n} {v}");
        }
    }

    /// 第 10 阶段 A-42:快捷键的操作
    #[test]
    fn a42_shortcut_actions() {
        use crate::shortcuts::{Act, Combo};
        let a = |n: &str, v: Value| parse_action(n, &v);
        assert_eq!(
            a("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": "ctrl-b"})),
            Ok(Action::ShortcutSet { action: Act::ToggleStar, slot: 0, keys: Some(Combo::parse("ctrl-b").unwrap()), replace: false })
        );
        assert_eq!(
            a("shortcut_set", json!({"action": "focus_search", "slot": 1, "keys": "", "replace": true})),
            Ok(Action::ShortcutSet { action: Act::FocusSearch, slot: 1, keys: None, replace: true })
        );
        assert_eq!(a("shortcut_reset", json!({"action": "toggle_star"})), Ok(Action::ShortcutReset(Act::ToggleStar)));
        // 生词本页
        use crate::vocab_page::{PageOp, SortKey};
        assert_eq!(a("vocab_page", json!({"op": "page", "page": 200})), Ok(Action::VocabPage(PageOp::Page(200))));
        assert_eq!(
            a("vocab_page", json!({"op": "sort", "key": "count", "desc": true})),
            Ok(Action::VocabPage(PageOp::Sort { key: SortKey::Count, desc: Some(true) }))
        );
        assert_eq!(a("vocab_page", json!({"op": "select", "index": 2, "shift": true})), Ok(Action::VocabPage(PageOp::Select { index: 2, shift: true })));
        assert_eq!(a("vocab_page", json!({"op": "delete", "step": "ask"})), Ok(Action::VocabPage(PageOp::Delete("ask".into()))));
        for v in [json!({}), json!({"op": "page"}), json!({"op": "sort", "key": "x"}), json!({"op": "nope"}), json!({"op": "delete"})] {
            assert_eq!(a("vocab_page", v.clone()).unwrap_err().status, 400, "{v}");
        }
        assert_eq!(a("shortcut_reset", json!({"all": true, "step": "ask"})), Ok(Action::ShortcutResetAll("ask".into())));
        for (n, v) in [
            ("shortcut_set", json!({"action": "nope", "keys": "ctrl-b"})),
            ("shortcut_set", json!({"action": "toggle_star", "keys": "ctrl-what"})),
            ("shortcut_set", json!({"action": "toggle_star", "slot": 2, "keys": "ctrl-b"})),
            ("shortcut_set", json!({"action": "toggle_star"})),
            ("shortcut_set", json!({"action": "toggle_star", "keys": 5})),
            ("shortcut_reset", json!({})),
            ("shortcut_reset", json!({"all": true})),
        ] {
            assert_eq!(a(n, v.clone()).unwrap_err().status, 400, "{n} {v}");
        }
    }
}
