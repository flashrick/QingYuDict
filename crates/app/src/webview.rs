//! 创建词条区的 WebView:注册 `dict` 协议,接收页面消息。

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use gpui_webview::WebView;
use render::protocol::{self, Reply};
use wry::{WebContext, WebViewBuilder};
use wry::http::{Request, Response, header};

use crate::speak::Part;
use crate::store::Store;

/// 页面发给程序的消息(JSON)。
#[derive(Debug, Clone, PartialEq)]
pub enum PageMessage {
    /// 点击词条跳转链接、双击单词、点击拼写建议
    Lookup(String),
    /// 当前滚动到顶部的词典
    Section(usize),
    /// 点击外部链接
    External(String),
    /// 页面内容的高度(CSS 像素),取词框据此调整自己的高度
    Size(f32),
    /// 点击"去设置"。附要打开的设置页(如 `dicts`,来自 `data-settings` 的值);
    /// 没有时是翻译引擎页(没有可用的翻译引擎时的"去设置")
    OpenSettings(Option<String>),
    /// 结果页加载完成(外壳的 `load` 事件,即所有词典框架都加载完);附页面的查询编号
    Ready(Option<u64>),
    /// 点击"复制译文"
    Copy,
    /// 点击朗读按钮(取词框的翻译状态)
    Speak(Part),
    /// 在页面里按了 Esc(第 6 阶段 D5):取词框关闭,主窗口忽略
    Close,
    /// 点击"重试"(第 7 阶段 D7):在线词典的出错页带词典编号,翻译出错不带
    Retry(Option<usize>),
    /// 焦点在页面里时按的快捷键(B-04),如 `ctrl-d`
    Key(String),
    /// "没有找到"页上的"去翻译"(第 12 阶段 D18);取词框忽略
    Translate,
}

impl PageMessage {
    pub fn parse(json: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        match v.get("t")?.as_str()? {
            "lookup" => Some(Self::Lookup(v.get("word")?.as_str()?.to_string())),
            "section" => Some(Self::Section(v.get("dict")?.as_u64()? as usize)),
            "external" => Some(Self::External(v.get("url")?.as_str()?.to_string())),
            "size" => Some(Self::Size(v.get("h")?.as_f64()? as f32)),
            "settings" => Some(Self::OpenSettings(v.get("tab").and_then(|t| t.as_str()).map(str::to_string))),
            "ready" => Some(Self::Ready(v.get("q").and_then(serde_json::Value::as_u64))),
            "copy" => Some(Self::Copy),
            "speak" => Some(Self::Speak(Part::from_slug(v.get("part")?.as_str()?)?)),
            "close" => Some(Self::Close),
            "translate" => Some(Self::Translate),
            "key" => Some(Self::Key(v.get("k")?.as_str()?.to_string())),
            "retry" => Some(Self::Retry(v.get("dict").and_then(serde_json::Value::as_u64).map(|d| d as usize))),
            _ => None,
        }
    }
}

/// 读 MDD 资源的后台线程池。协议回调在界面线程上被调用,
/// 需要解压的资源请求交给这里处理,不阻塞界面。
#[derive(Clone)]
pub struct ResourcePool {
    tx: mpsc::Sender<Box<dyn FnOnce() + Send>>,
}

impl ResourcePool {
    pub fn new(threads: usize) -> Self {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..threads {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name(format!("qy-res-{i}"))
                .spawn(move || {
                    loop {
                        let job = rx.lock().unwrap().recv();
                        match job {
                            Ok(job) => job(),
                            Err(_) => break,
                        }
                    }
                })
                .expect("启动资源线程失败");
        }
        Self { tx }
    }

    fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.tx.send(Box::new(job));
    }
}

/// 协议请求的计数:正在处理的个数、最近一次请求的时间(调试接口判断"空闲"用,架构文档 7.5.3)。
/// 所有页面请求都经过协议处理函数,所以这里看得到全部。
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);
static LAST_REQUEST_MS: AtomicU64 = AtomicU64::new(0);

/// 进程内的计时起点
fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn request_started() {
    INFLIGHT.fetch_add(1, Ordering::SeqCst);
    LAST_REQUEST_MS.store(epoch().elapsed().as_millis() as u64, Ordering::SeqCst);
}

/// 正在处理的协议请求数
pub fn protocol_inflight() -> usize {
    INFLIGHT.load(Ordering::SeqCst)
}

/// 距最近一次协议请求过了多少毫秒(还没有请求时从计时起点算)
pub fn ms_since_last_request() -> u64 {
    (epoch().elapsed().as_millis() as u64).saturating_sub(LAST_REQUEST_MS.load(Ordering::SeqCst))
}

fn to_response(path: &str, r: Reply, started: Instant, window: &str) -> Response<Cow<'static, [u8]>> {
    // 每个请求恰好在这里结束一次
    let _ = INFLIGHT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    crate::debug::log::record_request(window, path, r.status, r.mime, r.body.len(), started.elapsed().as_secs_f64() * 1000.);
    if cfg!(debug_assertions) {
        eprintln!("[协议] {path} → {} {} 字节", r.status, r.body.len());
    }
    Response::builder()
        .status(r.status)
        .header(header::CONTENT_TYPE, r.mime)
        .header(header::CACHE_CONTROL, if r.cacheable { "max-age=3600" } else { "no-store" })
        .body(Cow::Owned(r.body))
        .expect("组装协议回复失败")
}

/// 地址:Windows 上 WebView2 把自定义协议映射为 `http://<协议名>.localhost/`,
/// 由程序发起的跳转必须用映射后的形式(架构文档 6.1)。
pub fn page_url(id: u64) -> String {
    format!("http://dict.localhost/page/{id}")
}

/// 加载页面用的地址:`page_url` 后面加一个每次都不同的 `?n=`。
///
/// 同一个查询的页面会连着加载好几次(本地结果 → "没有找到";结果 → "正在翻译…" → 译文)。
/// 地址完全相同时,前一次跳转还没完成就发出的下一次跳转偶尔不生效,页面停在旧内容上
/// (第 7 阶段 W-05、W-16 在沙盒里复现)。每次换一个地址,就是一次全新的跳转。
/// 协议处理只看路径,不看查询串;外壳脚本从 `location.pathname` 取查询编号。
pub fn page_load_url(id: u64) -> String {
    static LOADS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}?n={n}", page_url(id))
}

/// wry 在 Windows 上的默认启动参数。用 `with_additional_browser_args` 会整体替换它,所以自己加回去。
const DEFAULT_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// 主窗口和所有取词框共用的 WebView2 环境参数(架构文档 7.5.2)。
/// 同一数据目录下参数必须相同,所以在 `main` 里算好一次。
#[derive(Debug, Clone, PartialEq)]
pub struct WebViewEnv {
    pub data_dir: PathBuf,
    pub browser_args: String,
    /// 远程调试端口;只在页面调试打开时有
    pub devtools_port: Option<u16>,
}

impl WebViewEnv {
    pub fn new(data_dir: PathBuf, devtools_port: Option<u16>) -> Self {
        Self { data_dir, browser_args: browser_args(devtools_port), devtools_port }
    }
}

/// WebView2 的启动参数:wry 的默认参数,页面调试时再加远程调试端口。
pub fn browser_args(devtools_port: Option<u16>) -> String {
    match devtools_port {
        Some(p) => format!("{DEFAULT_BROWSER_ARGS} --remote-debugging-port={p}"),
        None => DEFAULT_BROWSER_ARGS.to_string(),
    }
}

static ENV: OnceLock<WebViewEnv> = OnceLock::new();

/// `main` 里调用一次;重复调用保留第一次的值。
pub fn init_env(env: WebViewEnv) {
    let _ = ENV.set(env);
}

/// 当前的环境参数。没有初始化时用数据目录下的 `webview` 目录、不开调试端口。
pub fn env() -> &'static WebViewEnv {
    ENV.get_or_init(|| WebViewEnv::new(settings::dirs().webview(), None))
}

/// 创建 WebView 需要的参数(主窗口和取词框共用)
pub struct BuilderParams {
    pub store: Arc<Store>,
    pub pool: ResourcePool,
    pub messages: async_channel::Sender<PageMessage>,
    pub background: (u8, u8, u8),
    /// 取词框的备用窗口是隐藏创建的,WebView 不能抢焦点(否则会连带激活所在窗口)
    pub focused: bool,
    /// 调试记录里的窗口名:`main` 或 `popup:<编号>`
    pub label: String,
}

/// 按 [`env`] 的数据目录和启动参数创建词条区的 WebView。
pub fn build(params: BuilderParams, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> wry::Result<WebView> {
    use wry::WebViewBuilderExtWindows;
    let env = env();
    // Windows 上 WebContext 只携带数据目录的路径,创建完就可以丢掉
    let mut ctx = WebContext::new(Some(env.data_dir.clone()));
    let builder =
        configure(WebViewBuilder::new_with_web_context(&mut ctx), params).with_additional_browser_args(&env.browser_args);
    WebView::build(builder, window, cx)
}

/// 取词框 WebView 的初始化脚本(第 7 阶段 D5)
const POPUP_INIT_SCRIPT: &str = "window.__qyWindow = \"popup\";";

fn configure(builder: WebViewBuilder<'_>, params: BuilderParams) -> WebViewBuilder<'_> {
    let BuilderParams { store, pool, messages, background, focused, label } = params;
    let label: Arc<str> = label.into();
    let ipc_label = label.clone();
    let is_popup = label.starts_with("popup:");
    let page_debug = crate::debug::log::enabled();
    let builder = builder
        .with_asynchronous_custom_protocol("dict".into(), move |_id, request: Request<Vec<u8>>, responder| {
            request_started();
            let started = Instant::now();
            let path = request.uri().path().to_string();
            if protocol::is_resource(&path) {
                let store = store.clone();
                let label = label.clone();
                pool.run(move || responder.respond(to_response(&path, protocol::route(&*store, &path), started, &label)));
            } else {
                responder.respond(to_response(&path, protocol::route(&*store, &path), started, &label));
            }
        })
        .with_ipc_handler(move |request: Request<String>| {
            let body = request.body();
            // 调试初始化脚本发来的页面报错:直接记下,不进 PageMessage
            if page_debug
                && body.contains("\"dbg\"")
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(body)
                && v.get("t").and_then(serde_json::Value::as_str) == Some("dbg")
            {
                crate::debug::log::record_console(&ipc_label, &v);
                return;
            }
            if cfg!(debug_assertions) && !body.contains("\"size\"") {
                eprintln!("[页面] {body}");
            }
            if let Some(m) = PageMessage::parse(body) {
                let _ = messages.try_send(m);
            }
        })
        .with_background_color((background.0, background.1, background.2, 255))
        .with_focused(focused)
        .with_devtools(cfg!(debug_assertions) || page_debug)
        .with_url(format!("dict://localhost/page/{}", crate::store::WELCOME_PAGE));
    // 取词框的页面始终带这一段:在线词典的词头按窗口缩小(第 7 阶段 D5)。初始化脚本同时注入内嵌框架
    let builder = if is_popup { builder.with_initialization_script(POPUP_INIT_SCRIPT) } else { builder };
    if page_debug { builder.with_initialization_script(crate::debug::log::INIT_SCRIPT) } else { builder }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_load_urls_differ_but_keep_the_path() {
        let (a, b) = (page_load_url(7), page_load_url(7));
        assert_ne!(a, b, "同一页面连着加载两次,地址要不同");
        for u in [&a, &b] {
            let (path, query) = u.split_once('?').expect("带查询串");
            assert_eq!(path, page_url(7));
            assert!(query.starts_with("n="));
        }
    }

    #[test]
    fn parse_messages() {
        assert_eq!(PageMessage::parse(r#"{"t":"lookup","word":"go"}"#), Some(PageMessage::Lookup("go".into())));
        assert_eq!(PageMessage::parse(r#"{"t":"section","dict":2}"#), Some(PageMessage::Section(2)));
        assert_eq!(PageMessage::parse(r#"{"t":"size","h":312.5}"#), Some(PageMessage::Size(312.5)));
        assert_eq!(PageMessage::parse(r#"{"t":"settings"}"#), Some(PageMessage::OpenSettings(None)));
        // A-15:提示页的按钮带上设置页的名字
        assert_eq!(
            PageMessage::parse(r#"{"t":"settings","tab":"dicts"}"#),
            Some(PageMessage::OpenSettings(Some("dicts".into())))
        );
        assert_eq!(PageMessage::parse(r#"{"t":"ready","q":12}"#), Some(PageMessage::Ready(Some(12))));
        assert_eq!(PageMessage::parse(r#"{"t":"ready","q":null}"#), Some(PageMessage::Ready(None)));
        assert_eq!(PageMessage::parse(r#"{"t":"ready"}"#), Some(PageMessage::Ready(None)));
        assert_eq!(PageMessage::parse(r#"{"t":"speak","part":"source"}"#), Some(PageMessage::Speak(Part::Source)));
        assert_eq!(PageMessage::parse(r#"{"t":"speak","part":"x"}"#), None);
        assert_eq!(PageMessage::parse(r#"{"t":"close"}"#), Some(PageMessage::Close));
        assert_eq!(PageMessage::parse(r#"{"t":"key","k":"ctrl-d"}"#), Some(PageMessage::Key("ctrl-d".into())));
        assert_eq!(PageMessage::parse(r#"{"t":"key"}"#), None);
        // 第 12 阶段 A-14:"没有找到"页的"去翻译"
        assert_eq!(PageMessage::parse(r#"{"t":"translate"}"#), Some(PageMessage::Translate));
        assert_eq!(PageMessage::parse(r#"{"t":"retry"}"#), Some(PageMessage::Retry(None)));
        assert_eq!(PageMessage::parse(r#"{"t":"retry","dict":1000}"#), Some(PageMessage::Retry(Some(1000))));
        assert_eq!(PageMessage::parse(r#"{"t":"x"}"#), None);
        assert_eq!(PageMessage::parse("not json"), None);
    }

    #[test]
    fn browser_args_keep_wry_defaults() {
        assert_eq!(browser_args(None), DEFAULT_BROWSER_ARGS);
        let a = browser_args(Some(9333));
        assert!(a.starts_with(DEFAULT_BROWSER_ARGS));
        assert!(a.ends_with(" --remote-debugging-port=9333"));
        let env = WebViewEnv::new(PathBuf::from(r"C:\x\webview"), None);
        assert!(!env.browser_args.contains("remote-debugging"));
    }
}
