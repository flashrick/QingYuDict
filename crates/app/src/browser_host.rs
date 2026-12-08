//! 浏览器扩展接口与界面之间的桥,以及"设置 · 浏览器扩展"页(第 15 阶段,验收见 docs/验收/第15阶段-Chrome扩展.md)。
//!
//! 接口跑在自己的线程上(`mcp::browser`)。读的操作(状态、词表、词形匹配)在接口线程上用一份
//! 生词本的快照做,快照只在生词本变了(`vocab::rev()` 变了)时才向界面线程要一份新的;
//! 改的操作(加词、删词)和弹取词框转成一条命令发给界面线程,调用的是星标、生词本页用的同一批函数。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::platform::secrets;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mcp::browser::{ApiError, BrowserHost, BrowserServer, Op};
use serde_json::{Map, Value, json};

use crate::store::Store;
use crate::theme_ui::hsla;
use crate::vocab::VocabError;
use crate::window::MainWindow;
use crate::window::UpdateMain as _;

const TOKEN_SECRET: &str = "browser/token";
/// `/api/wait` 最多等多久
const MAX_WAIT: Duration = Duration::from_secs(25);
/// `/api/wait` 多久看一次有没有变
const WAIT_POLL: Duration = Duration::from_millis(40);

/// 程序自己的双击、划词取词设置(D20)。扩展据此决定还要不要自己管双击查词和选中文字后的图标。
/// 界面线程在 `apply_select_settings` 里更新,接口线程读。
static APP_SELECT: Mutex<Option<Value>> = Mutex::new(None);
/// `APP_SELECT` 每变一次加 1
static SELECT_REV: AtomicU64 = AtomicU64::new(0);

pub(crate) fn publish_select(s: &settings::Settings) {
    let v = json!({"double": s.select_double, "drag": s.select_drag, "excluded": s.select_excluded});
    let mut g = APP_SELECT.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref() != Some(&v) {
        *g = Some(v);
        SELECT_REV.fetch_add(1, Ordering::SeqCst);
    }
}

fn app_select() -> Value {
    APP_SELECT.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| json!({"double": false, "drag": false, "excluded": []}))
}

/// `/api/wait`:生词本的版本号或取词设置和扩展手上的不一样就马上回,否则等到变了或超时
fn wait_for_change(body: &Value, rev: impl Fn() -> u64) -> Value {
    let (have_rev, have_select) = (body.get("rev").and_then(Value::as_u64), body.get("select_rev").and_then(Value::as_u64));
    let timeout = body.get("timeout_ms").and_then(Value::as_u64).map_or(MAX_WAIT, Duration::from_millis).min(MAX_WAIT);
    let start = Instant::now();
    loop {
        let (r, s) = (rev(), SELECT_REV.load(Ordering::SeqCst));
        let changed = have_rev != Some(r) || have_select != Some(s);
        if changed || start.elapsed() >= timeout {
            return json!({"changed": changed, "rev": r, "select_rev": s, "select": app_select()});
        }
        std::thread::sleep(WAIT_POLL.min(timeout.saturating_sub(start.elapsed())));
    }
}
/// 等界面线程的最长时间
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// 一次匹配最多多少个词
pub(crate) const MAX_TOKENS: usize = 5000;
/// 超过这个长度的"词"不做还原
const MAX_TOKEN_CHARS: usize = 48;
/// 查词的文字上限(超过 3 个词的走翻译,翻译页的上限是 5000)
const MAX_LOOKUP_CHARS: usize = 5000;

// ---------------- 生词本的快照 ----------------

#[derive(Debug, Clone)]
pub(crate) struct BookView {
    pub id: u64,
    pub name: String,
    /// 最新加入的在前
    pub words: Vec<String>,
}

/// 接口线程用的一份生词本
#[derive(Debug, Clone)]
pub(crate) struct VocabView {
    pub rev: u64,
    pub loaded: bool,
    pub current: u64,
    pub books: Vec<BookView>,
}

/// 高亮哪些生词本的词(D11)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    All,
    Book(u64),
}

fn key(word: &str) -> String {
    word.trim().replace('’', "'").to_lowercase()
}

impl VocabView {
    pub fn from_vocab(v: &crate::vocab::Vocab) -> Self {
        Self {
            rev: crate::vocab::rev(),
            loaded: v.loaded,
            current: v.current,
            books: v
                .books
                .iter()
                .map(|b| BookView { id: b.meta.id, name: b.meta.name.clone(), words: b.words.iter().map(|e| e.word.clone()).collect() })
                .collect(),
        }
    }

    fn scoped(&self, scope: Scope) -> Result<Vec<&BookView>, ApiError> {
        match scope {
            Scope::All => Ok(self.books.iter().collect()),
            Scope::Book(id) => {
                self.books.iter().find(|b| b.id == id).map(|b| vec![b]).ok_or_else(|| ApiError::new(404, format!("没有编号为 {id} 的生词本")))
            }
        }
    }

    /// 范围里的词,去重(不分大小写),原样大小写
    pub fn words(&self, scope: Scope) -> Result<Vec<String>, ApiError> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for b in self.scoped(scope)? {
            for w in &b.words {
                if seen.insert(key(w)) {
                    out.push(w.clone());
                }
            }
        }
        Ok(out)
    }

    /// D9、D10:网页里的词 → 生词本里的原形。只列"本身不是生词、也不是生词本里词组的首词,
    /// 但还原出的候选是"的词。候选只要在生词本里就算(规则可以宽,不会多出不存在的词)。
    pub fn match_tokens(&self, scope: Scope, tokens: &[String]) -> Result<Map<String, Value>, ApiError> {
        let mut known: HashSet<String> = HashSet::new();
        for w in self.words(scope)? {
            let k = key(&w);
            if let Some(head) = k.split(|c: char| c.is_whitespace() || c == '-').find(|p| !p.is_empty())
                && head.len() < k.len()
            {
                known.insert(head.to_string());
            }
            known.insert(k);
        }
        let mut out = Map::new();
        for t in tokens {
            let k = key(t);
            if k.is_empty() || k.chars().count() > MAX_TOKEN_CHARS || known.contains(&k) || out.contains_key(t) {
                continue;
            }
            let bases: Vec<Value> =
                lemma::candidates(&k).into_iter().filter(|c| known.contains(&c.word)).map(|c| Value::String(c.word)).collect();
            if !bases.is_empty() {
                out.insert(t.clone(), Value::Array(bases));
            }
        }
        Ok(out)
    }

    pub fn status(&self) -> Value {
        let current = self.books.iter().find(|b| b.id == self.current);
        json!({
            "app": "QingYuDict",
            "version": env!("CARGO_PKG_VERSION"),
            "rev": self.rev,
            "loaded": self.loaded,
            "current": current.map(|b| json!({"id": b.id, "name": b.name})),
            "books": self.books.iter().map(|b| json!({"id": b.id, "name": b.name, "count": b.words.len()})).collect::<Vec<_>>(),
        })
    }
}

fn scope_arg(body: &Value) -> Result<Scope, ApiError> {
    match body.get("book") {
        None | Some(Value::Null) => Ok(Scope::All),
        Some(Value::String(s)) if s == "all" => Ok(Scope::All),
        Some(v) => v.as_u64().map(Scope::Book).ok_or_else(|| ApiError::bad("book 应为 \"all\" 或生词本的编号")),
    }
}

fn str_arg<'a>(body: &'a Value, name: &str) -> Result<&'a str, ApiError> {
    body.get(name).and_then(Value::as_str).ok_or_else(|| ApiError::bad(format!("缺少参数 {name}(应为字符串)")))
}

/// 加词、删词用的词:去掉首尾空白,不能为空、不能有换行(同 `history::clean_word`)
fn word_arg(body: &Value) -> Result<String, ApiError> {
    crate::history::clean_word(str_arg(body, "word")?).ok_or_else(|| ApiError::bad("词不能为空"))
}

fn tokens_arg(body: &Value) -> Result<Vec<String>, ApiError> {
    let list = body.get("tokens").and_then(Value::as_array).ok_or_else(|| ApiError::bad("缺少参数 tokens(应为字符串数组)"))?;
    if list.len() > MAX_TOKENS {
        return Err(ApiError::bad(format!("一次最多 {MAX_TOKENS} 个词")));
    }
    list.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| ApiError::bad("tokens 里应全是字符串"))).collect()
}

fn vocab_error(e: VocabError) -> ApiError {
    match e {
        VocabError::Bad(m) => ApiError::bad(m),
        VocabError::NoSuchBook(id) => ApiError::new(404, format!("没有编号为 {id} 的生词本")),
        VocabError::Refused(m) => ApiError::new(409, m),
    }
}

// ---------------- 统计 ----------------

/// 本次运行收到的请求(调试状态和设置页用)。不记请求的内容。
#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub calls: u64,
    pub by_op: HashMap<&'static str, u64>,
    pub last: Option<(&'static str, bool, Instant)>,
    /// 向界面线程要了几次生词本的快照
    pub snapshots: u64,
}

impl Stats {
    fn record(&mut self, op: Op, ok: bool) {
        self.calls += 1;
        *self.by_op.entry(op.name()).or_default() += 1;
        self.last = Some((op.name(), ok, Instant::now()));
    }
}

// ---------------- 与界面线程的桥 ----------------

pub(crate) enum Req {
    Snapshot,
    Word(String),
    Add { word: String, book: Option<u64> },
    Remove { word: String, book: Option<u64> },
    Lookup(String),
}

pub(crate) enum Answer {
    View(Arc<VocabView>),
    Json(Value),
}

pub(crate) struct Call {
    req: Req,
    reply: std::sync::mpsc::Sender<Result<Answer, ApiError>>,
}

struct Bridge {
    tx: async_channel::Sender<Call>,
    store: Arc<Store>,
    view: Mutex<Option<Arc<VocabView>>>,
    stats: Arc<Mutex<Stats>>,
}

impl Bridge {
    fn ask(&self, req: Req) -> Result<Answer, ApiError> {
        let (reply, result) = std::sync::mpsc::channel();
        self.tx.try_send(Call { req, reply }).map_err(|_| ApiError::new(503, "软件正在退出"))?;
        result.recv_timeout(CALL_TIMEOUT).unwrap_or_else(|_| Err(ApiError::new(503, "轻语词典没有及时响应")))
    }

    fn json(&self, req: Req) -> Result<Value, ApiError> {
        match self.ask(req)? {
            Answer::Json(v) => Ok(v),
            Answer::View(_) => Err(ApiError::new(500, "回复的类型不对")),
        }
    }

    /// 生词本没变就用缓存的快照,变了向界面线程要一份
    fn view(&self) -> Result<Arc<VocabView>, ApiError> {
        let rev = crate::vocab::rev();
        if let Some(v) = self.view.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|v| v.rev == rev) {
            return Ok(v.clone());
        }
        let Answer::View(v) = self.ask(Req::Snapshot)? else {
            return Err(ApiError::new(500, "回复的类型不对"));
        };
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).snapshots += 1;
        *self.view.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.clone());
        Ok(v)
    }

    fn run(&self, op: Op, body: &Value) -> Result<Value, ApiError> {
        match op {
            Op::Status => {
                let mut v = self.view()?.status();
                v["select"] = app_select();
                v["select_rev"] = json!(SELECT_REV.load(Ordering::SeqCst));
                Ok(v)
            }
            Op::Wait => Ok(wait_for_change(body, crate::vocab::rev)),
            Op::Vocab => {
                let scope = scope_arg(body)?;
                let v = self.view()?;
                Ok(json!({"rev": v.rev, "words": v.words(scope)?}))
            }
            Op::Match => {
                let (scope, tokens) = (scope_arg(body)?, tokens_arg(body)?);
                let v = self.view()?;
                Ok(json!({"rev": v.rev, "bases": v.match_tokens(scope, &tokens)?}))
            }
            Op::Word => self.json(Req::Word(word_arg(body)?)),
            Op::Add => {
                let word = word_arg(body)?;
                let book = match scope_arg(body)? {
                    Scope::All => None,
                    Scope::Book(id) => Some(id),
                };
                let exact = body.get("exact").and_then(Value::as_bool).unwrap_or(false);
                // D13:经词形还原查到时加原形(同星标),在本线程查词典,不占界面线程
                let word = if exact { word } else { self.store.lemma_of(&word).unwrap_or(word) };
                self.json(Req::Add { word, book })
            }
            Op::Remove => {
                let word = word_arg(body)?;
                let book = match scope_arg(body)? {
                    Scope::All => None,
                    Scope::Book(id) => Some(id),
                };
                self.json(Req::Remove { word, book })
            }
            Op::Lookup => {
                let text = str_arg(body, "text")?;
                if text.chars().count() > MAX_LOOKUP_CHARS {
                    return Err(ApiError::bad(format!("文字太长(最多 {MAX_LOOKUP_CHARS} 个字)")));
                }
                self.json(Req::Lookup(text.to_string()))
            }
        }
    }
}

impl BrowserHost for Bridge {
    fn call(&self, op: Op, body: &Value) -> Result<Value, ApiError> {
        let r = self.run(op, body);
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).record(op, r.is_ok());
        r
    }
}

/// 主窗口上的浏览器扩展接口
#[derive(Default)]
pub(crate) struct BrowserState {
    calls: Option<async_channel::Sender<Call>>,
    pub server: Option<BrowserServer>,
    pub token: Option<String>,
    pub error: Option<String>,
    stats: Arc<Mutex<Stats>>,
}

/// 扩展所在的文件夹:安装目录里的 `chrome-extension`;开发时是仓库里的
pub(crate) fn extension_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let installed = exe.parent()?.join("chrome-extension");
    if installed.join("manifest.json").is_file() {
        return Some(installed);
    }
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("chrome-extension");
    repo.join("manifest.json").is_file().then(|| repo.canonicalize().unwrap_or(repo))
}

impl MainWindow {
    /// 启动时调用一次:接好通道,按设置决定要不要启动接口。
    pub(crate) fn start_browser_bridge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<Call>();
        self.browser.calls = Some(tx);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(call) = rx.recv().await {
                match this.update_main(cx, |this, _, cx| this.run_browser(call.req, cx)) {
                    Ok(r) => {
                        let _ = call.reply.send(r);
                    }
                    Err(_) => {
                        let _ = call.reply.send(Err(ApiError::new(503, "主窗口已关闭")));
                        break;
                    }
                }
            }
        })
        .detach();
        self.apply_browser_settings(cx);
    }

    fn run_browser(&mut self, req: Req, cx: &mut Context<Self>) -> Result<Answer, ApiError> {
        match req {
            Req::Snapshot => Ok(Answer::View(Arc::new(VocabView::from_vocab(&self.vocab)))),
            Req::Word(word) => {
                let books: Vec<Value> = self
                    .vocab
                    .books
                    .iter()
                    .filter(|b| b.words.contains(&word))
                    .map(|b| json!({"id": b.meta.id, "name": b.meta.name}))
                    .collect();
                Ok(Answer::Json(json!({"word": word, "books": books, "count": self.counts.get(&word)})))
            }
            Req::Add { word, book } => {
                let id = book.unwrap_or(self.vocab.current);
                let r = self.vocab.set_word(id, &word, true);
                self.after_vocab_change(cx);
                let added = r.map_err(vocab_error)?;
                let name = self.vocab.book(id).map(|b| b.meta.name.clone()).unwrap_or_default();
                Ok(Answer::Json(json!({"word": word, "added": added, "book": {"id": id, "name": name}})))
            }
            Req::Remove { word, book } => {
                let ids: Vec<u64> = match book {
                    Some(id) => vec![id],
                    None => self.vocab.books.iter().filter(|b| b.words.contains(&word)).map(|b| b.meta.id).collect(),
                };
                let mut removed = 0;
                let mut failed = None;
                for id in ids {
                    match self.vocab.set_word(id, &word, false) {
                        Ok(true) => removed += 1,
                        Ok(false) => {}
                        Err(e) => failed = Some(e),
                    }
                }
                self.after_vocab_change(cx);
                match failed {
                    Some(e) if removed == 0 => Err(vocab_error(e)),
                    _ => Ok(Answer::Json(json!({"removed": removed}))),
                }
            }
            Req::Lookup(text) => {
                let has_translator = !self.store.translator_tabs().is_empty();
                match crate::select::after_clean(&text, has_translator) {
                    Err(why) => Ok(Answer::Json(json!({"shown": false, "reason": why}))),
                    Ok(sel) => {
                        // 网页里查词时,程序自己划词的小图标和等待中的手势作废
                        self.hide_icon();
                        let opts = crate::popup::ShowOpts { origin: crate::popup::Origin::Browser, activate: false };
                        let shown = self.show_popup(sel, None, crate::debug::recorder::now_ms(), opts, cx);
                        if shown && !self.select.hold {
                            // 框不抢焦点,Chrome 仍在前台:装上鼠标钩子,点框外时关掉它
                            self.select.hold = true;
                            self.apply_select_settings(cx);
                        }
                        let mut v = json!({"shown": shown});
                        if !shown {
                            v["reason"] = json!("duplicate");
                        }
                        Ok(Answer::Json(v))
                    }
                }
            }
        }
    }

    fn browser_token(&mut self) -> Result<String, String> {
        if let Some(t) = &self.browser.token {
            return Ok(t.clone());
        }
        // 不保存设置时(测试模式等)用一次性的连接码,不写进凭据管理器
        let stored = if self.persist { secrets::get(TOKEN_SECRET)? } else { None };
        let token = match stored {
            Some(t) if t.len() >= 32 => t,
            _ => {
                let t = secrets::random_token()?;
                if self.persist {
                    secrets::set(TOKEN_SECRET, &t)?;
                }
                t
            }
        };
        self.browser.token = Some(token.clone());
        Ok(token)
    }

    /// 按设置启动或停止接口
    pub(crate) fn apply_browser_settings(&mut self, cx: &mut Context<Self>) {
        self.browser.server = None;
        self.browser.error = None;
        if !self.settings.browser_enabled {
            cx.notify();
            return;
        }
        let started = self.browser_token().and_then(|token| {
            let tx = self.browser.calls.clone().ok_or("界面还没有准备好")?;
            let bridge = Bridge { tx, store: self.store.clone(), view: Mutex::new(None), stats: self.browser.stats.clone() };
            BrowserServer::start(self.settings.browser_port, token, Arc::new(bridge))
        });
        match started {
            Ok(server) => {
                if cfg!(debug_assertions) {
                    eprintln!("[浏览器扩展] 已启动 127.0.0.1:{}", server.port());
                }
                self.browser.server = Some(server);
            }
            Err(e) => self.browser.error = Some(e),
        }
        cx.notify();
    }

    pub(crate) fn set_browser_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.browser_enabled = on;
        self.apply_browser_settings(cx);
        self.save_settings(cx);
    }

    pub(crate) fn regenerate_browser_token(&mut self, cx: &mut Context<Self>) {
        match secrets::random_token() {
            Ok(t) => {
                if self.persist
                    && let Err(e) = secrets::set(TOKEN_SECRET, &t)
                {
                    self.set_status(e, cx);
                }
                self.browser.token = Some(t.clone());
                match &self.browser.server {
                    Some(server) => {
                        if let Err(e) = server.set_token(t) {
                            self.set_status(e, cx);
                        }
                        cx.notify();
                    }
                    None => self.apply_browser_settings(cx),
                }
            }
            Err(e) => self.set_status(e, cx),
        }
    }

    /// 调试状态的 `browser`
    pub(crate) fn browser_state(&self) -> Value {
        let b = &self.browser;
        let stats = b.stats.lock().unwrap_or_else(|e| e.into_inner());
        json!({
            "enabled": self.settings.browser_enabled,
            "running": b.server.is_some(),
            "port": b.server.as_ref().map(BrowserServer::port),
            "token": b.token.as_ref().filter(|_| b.server.is_some()),
            "error": b.error,
            "calls": stats.calls,
            "by_op": stats.by_op,
            "snapshots": stats.snapshots,
            "last": stats.last.map(|(op, ok, at)| json!({"op": op, "ok": ok, "ago_ms": at.elapsed().as_millis() as u64})),
            "rev": crate::vocab::rev(),
            "extension_dir": extension_dir().map(|p| p.display().to_string()),
        })
    }

    // ---------------- 设置页 ----------------

    pub(crate) fn render_browser_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let b = &self.browser;
        let enabled = self.settings.browser_enabled;
        let row = || h_flex().py_3().gap_4().items_center();
        let note = |text: String| div().text_xs().text_color(look.paper_muted).child(text);
        let label = |title: &'static str, text: String| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_xs().text_color(look.paper_muted).overflow_hidden().text_ellipsis().whitespace_nowrap().child(text))
        };
        let last = b.stats.lock().unwrap_or_else(|e| e.into_inner()).last;
        let status = match (&b.server, &b.error) {
            (Some(s), _) => {
                let seen = match last {
                    Some((_, _, at)) => format!("扩展 {} 前连接过", ago(at.elapsed())),
                    None => "本次运行还没有扩展连接".to_string(),
                };
                format!("正在运行:127.0.0.1:{} · {seen}", s.port())
            }
            (None, Some(e)) => e.clone(),
            _ => "已停止".to_string(),
        };
        let failed = b.error.is_some();
        let token = b.token.clone().filter(|_| b.server.is_some());
        let dir = extension_dir();
        let steps = [
            "1. 在 Chrome 里打开 chrome://extensions,打开右上角的“开发者模式”",
            "2. 点“加载已解压的扩展程序”,选下面的扩展文件夹",
            "3. 点工具栏上轻语词典助手的图标 → 设置,粘贴连接码,点“连接”",
        ];

        v_flex()
            .gap_1()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "配合 Chrome 扩展“轻语词典助手”:网页里生词本里的词高亮显示;在网页里双击单词或选中文字,\
                 弹出轻语的取词框;右键把词加入生词本。",
            ))
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("允许浏览器扩展连接"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if failed { hsla(render::theme::Rgb(0xD83A2E)) } else { look.paper_muted })
                                    .child(format!("只监听本机,需要连接码 · {status}")),
                            ),
                    )
                    .child(
                        Switch::new("browser-enabled")
                            .checked(enabled)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_browser_enabled(*on, cx))),
                    ),
            )
            .when_some(token, |el, token| {
                let shown = token.clone();
                el.child(crate::theme_ui::rule(look)).child(
                    row()
                        .child(label("连接码", format!("{shown}(保存在 Windows 凭据管理器里)")))
                        .child(Button::new("copy-browser-token").small().label("复制").on_click(cx.listener(
                            move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(token.clone())),
                        )))
                        .child(
                            Button::new("new-browser-token")
                                .small()
                                .ghost()
                                .label("重新生成")
                                .on_click(cx.listener(|this, _, _, cx| this.regenerate_browser_token(cx))),
                        ),
                )
            })
            .child(crate::theme_ui::rule(look))
            .child(
                v_flex()
                    .py_3()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("安装扩展"))
                    .children(steps.into_iter().map(|s| note(s.to_string())))
                    .child(note("重新生成连接码后,要在扩展的设置里重新粘贴。".to_string())),
            )
            .when_some(dir, |el, dir| {
                let shown = dir.display().to_string();
                let path = shown.clone();
                el.child(
                    row()
                        .child(label("扩展文件夹", shown))
                        .child(Button::new("open-extension-dir").small().label("打开文件夹").on_click(cx.listener(
                            move |_, _, _, cx| {
                                if crate::debug::log::open_external() {
                                    cx.open_url(&path);
                                }
                            },
                        ))),
                )
            })
    }
}

fn ago(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s} 秒")
    } else if s < 3600 {
        format!("{} 分钟", s / 60)
    } else {
        format!("{} 小时", s / 3600)
    }
}

#[cfg(test)]
mod tests {
    // 不用 `super::*`:那会带进 gpui 的 `test` 宏,遮住标准的 `#[test]`
    use super::{BookView, MAX_TOKENS, SELECT_REV, Scope, VocabView, scope_arg, tokens_arg, wait_for_change, word_arg};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    /// D14:`wait` 手上的版本号过时了马上回;没变就等,一变就回;都没变时到点回 changed=false
    #[test]
    fn d14_wait() {
        let sel = SELECT_REV.load(Ordering::SeqCst);
        let t = Instant::now();
        let v = wait_for_change(&json!({"rev": 3, "select_rev": sel}), || 4);
        assert!(v["changed"] == true && v["rev"] == 4 && t.elapsed() < Duration::from_millis(100), "{v}");
        let v = wait_for_change(&json!({"rev": 4}), || 4);
        assert!(v["changed"] == true && v["select_rev"] == sel, "没带 select_rev 也算变了:{v}");

        let rev = Arc::new(AtomicU64::new(4));
        let r = rev.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            r.store(5, Ordering::SeqCst);
        });
        let t = Instant::now();
        let v = wait_for_change(&json!({"rev": 4, "select_rev": sel, "timeout_ms": 5000}), || rev.load(Ordering::SeqCst));
        let took = t.elapsed();
        assert!(v["changed"] == true && v["rev"] == 5, "{v}");
        assert!(took >= Duration::from_millis(250) && took < Duration::from_millis(600), "变了马上回:{took:?}");

        let t = Instant::now();
        let v = wait_for_change(&json!({"rev": 5, "select_rev": sel, "timeout_ms": 200}), || 5);
        assert!(v["changed"] == false && t.elapsed() >= Duration::from_millis(200) && t.elapsed() < Duration::from_millis(400), "{v}");
        // 超时不能超过 25 秒
        assert!(v["select"].is_object());
    }

    fn view(books: &[(u64, &[&str])]) -> VocabView {
        VocabView {
            rev: 7,
            loaded: true,
            current: books[0].0,
            books: books
                .iter()
                .map(|(id, words)| BookView { id: *id, name: format!("本{id}"), words: words.iter().map(|w| w.to_string()).collect() })
                .collect(),
        }
    }

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// A-03:词形匹配
    #[test]
    fn a03_match() {
        let v = view(&[(1, &["study", "go", "give up"]), (2, &["mouse", "Study", "state-of-the-art"])]);
        let m = v.match_tokens(Scope::All, &tokens(&["studies", "Studied", "went", "gave", "giving", "mice", "study", "give", "xyzzy", "going", "STATES", "teacher's"])).unwrap();
        let get = |t: &str| m.get(t).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>());
        assert_eq!(get("studies"), Some(vec!["study".to_string()]));
        assert_eq!(get("Studied"), Some(vec!["study".to_string()]));
        assert_eq!(get("went"), Some(vec!["go".to_string()]));
        assert_eq!(get("going"), Some(vec!["go".to_string()]));
        // 词组的首词
        assert_eq!(get("gave"), Some(vec!["give".to_string()]));
        assert_eq!(get("giving"), Some(vec!["give".to_string()]));
        assert_eq!(get("mice"), Some(vec!["mouse".to_string()]));
        // 带连字符的词的首段
        assert_eq!(get("STATES"), Some(vec!["state".to_string()]));
        // 本身就是生词或首词的不列;不存在的不列
        for t in ["study", "give", "xyzzy", "teacher's"] {
            assert_eq!(get(t), None, "{t}");
        }
        // 只看某一本
        let m = v.match_tokens(Scope::Book(2), &tokens(&["went", "mice"])).unwrap();
        assert!(!m.contains_key("went") && m.contains_key("mice"));
        assert_eq!(v.match_tokens(Scope::Book(9), &tokens(&["went"])).unwrap_err().status, 404);
    }

    #[test]
    fn a03_words_and_args() {
        let v = view(&[(1, &["study", "go"]), (2, &["Study", "mouse"])]);
        assert_eq!(v.words(Scope::All).unwrap(), vec!["study", "go", "mouse"]);
        assert_eq!(v.words(Scope::Book(2)).unwrap(), vec!["Study", "mouse"]);
        assert_eq!(scope_arg(&json!({})).unwrap(), Scope::All);
        assert_eq!(scope_arg(&json!({"book": "all"})).unwrap(), Scope::All);
        assert_eq!(scope_arg(&json!({"book": 3})).unwrap(), Scope::Book(3));
        assert_eq!(scope_arg(&json!({"book": "x"})).unwrap_err().status, 400);
        let many: Vec<Value> = (0..MAX_TOKENS).map(|i| json!(format!("w{i}"))).collect();
        assert_eq!(tokens_arg(&json!({"tokens": many})).unwrap().len(), MAX_TOKENS);
        let too_many: Vec<Value> = (0..=MAX_TOKENS).map(|i| json!(format!("w{i}"))).collect();
        assert_eq!(tokens_arg(&json!({"tokens": too_many})).unwrap_err().status, 400);
        assert_eq!(tokens_arg(&json!({"tokens": [1]})).unwrap_err().status, 400);
        assert_eq!(word_arg(&json!({"word": "  "})).unwrap_err().status, 400);
        assert_eq!(word_arg(&json!({"word": " study "})).unwrap(), "study");
        let s = v.status();
        assert_eq!((s["app"].as_str(), s["rev"].as_u64(), s["current"]["id"].as_u64()), (Some("QingYuDict"), Some(7), Some(1)));
        assert_eq!(s["books"][1]["count"].as_u64(), Some(2));
    }

    /// 5000 个词的匹配要快(在接口线程上做)
    #[test]
    fn a03_match_is_fast() {
        let words: Vec<String> = (0..3000).map(|i| format!("word{i}")).collect();
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let v = view(&[(1, &refs)]);
        let toks: Vec<String> = (0..MAX_TOKENS).map(|i| format!("token{i}ings")).collect();
        let start = Instant::now();
        v.match_tokens(Scope::All, &toks).unwrap();
        assert!(start.elapsed() < Duration::from_millis(if cfg!(debug_assertions) { 2000 } else { 200 }), "{:?}", start.elapsed());
    }
}
