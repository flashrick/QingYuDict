//! 页面报错和协议请求的记录(架构文档 7.5.3"页面报错和请求记录"),以及外部链接的记录和开关。
//!
//! 记录只在调试接口打开时才写;它们是进程内的全局表,协议处理函数和 ipc 处理函数
//! (在界面线程或资源线程上)直接写入,HTTP 线程直接读取,不经过界面线程。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

/// 每张表最多保留多少条
const MAX_ENTRIES: usize = 2000;
/// 外部链接最多保留多少个
const MAX_LINKS: usize = 32;

/// 调试用的初始化脚本:收集页面报错。Windows 上初始化脚本同时注入内嵌框架;
/// 框架里拿不到程序的消息通道,交给同源的外壳(`top`)转发。
pub(crate) const INIT_SCRIPT: &str = include_str!("debug.js");

/// 一张按序号追加、只保留最近若干条的表
struct Table {
    next: u64,
    entries: VecDeque<Value>,
}

impl Table {
    const fn new() -> Self {
        Self { next: 1, entries: VecDeque::new() }
    }

    fn push(&mut self, mut entry: Value) {
        entry["seq"] = json!(self.next);
        self.next += 1;
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// 序号 ≥ `since` 的记录,以及下一次该传的 `since`
    fn since(&self, since: u64) -> Value {
        let entries: Vec<&Value> =
            self.entries.iter().filter(|e| e["seq"].as_u64().is_some_and(|s| s >= since)).collect();
        json!({"next": self.next, "entries": entries})
    }
}

static CONSOLE: Mutex<Table> = Mutex::new(Table::new());
static REQUESTS: Mutex<Table> = Mutex::new(Table::new());
/// 外部链接:(地址, 窗口)
static LINKS: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 记录是否打开(调试接口打开时)
pub(crate) fn enabled() -> bool {
    super::startup().api
}

/// 进程内的计时起点,换算 `at_ms`
fn at_ms() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// 按出错脚本的地址分类:`builtin`(程序自带的脚本)、`shell`(外壳页面的内联脚本)、
/// `dict`(词典自带的内容和资源)、`other`。
pub(crate) fn category(source: &str, frame: &str) -> &'static str {
    let path_of = |url: &str| -> String {
        let rest = url.strip_prefix("http://dict.localhost").or_else(|| url.strip_prefix("dict://localhost")).unwrap_or(url);
        rest.split(['?', '#']).next().unwrap_or("").to_string()
    };
    let src = path_of(source);
    if src.starts_with("/qy/") {
        return "builtin";
    }
    if src.starts_with("/entry/") || src.starts_with("/res/") {
        return "dict";
    }
    // 内联脚本的报错,来源就是所在文档本身(或为空)
    let frame = path_of(frame);
    if frame.starts_with("/page/") && (src.is_empty() || src == frame) {
        return "shell";
    }
    if frame.starts_with("/entry/") && (src.is_empty() || src == frame) {
        return "dict";
    }
    "other"
}

/// 页面发来的一条报错(`{"t":"dbg", ...}`)。`window` 是 `main` 或 `popup:<编号>`。
pub(crate) fn record_console(window: &str, msg: &Value) {
    if !enabled() {
        return;
    }
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (source, frame) = (s("source"), s("frame"));
    let entry = json!({
        "at_ms": at_ms(),
        "window": window,
        "kind": s("kind"),
        "message": s("message"),
        "source": source,
        "line": msg.get("line").and_then(Value::as_u64),
        "col": msg.get("col").and_then(Value::as_u64),
        "frame": frame,
        "category": category(&source, &frame),
    });
    lock(&CONSOLE).push(entry);
}

/// 一次协议请求
pub(crate) fn record_request(window: &str, path: &str, status: u16, mime: &str, bytes: usize, ms: f64) {
    if !enabled() {
        return;
    }
    let entry = json!({
        "at_ms": at_ms(),
        "window": window,
        "path": path,
        "status": status,
        "mime": mime,
        "bytes": bytes,
        "ms": (ms * 10.).round() / 10.,
    });
    lock(&REQUESTS).push(entry);
}

pub(crate) fn console_since(since: u64) -> Value {
    lock(&CONSOLE).since(since)
}

pub(crate) fn requests_since(since: u64) -> Value {
    lock(&REQUESTS).since(since)
}

// ---------------- 剪贴板(第 7 阶段 D8) ----------------

/// 调试选项 `clipboard`:为真时"复制译文"只记在内存里,不碰系统剪贴板
static CLIPBOARD_MEMORY: AtomicBool = AtomicBool::new(false);
/// 内存模式下写了几次、最后写的内容(最多 200 字)
static CLIPBOARD: Mutex<(u64, String)> = Mutex::new((0, String::new()));

pub(crate) fn set_clipboard_memory(on: bool) {
    CLIPBOARD_MEMORY.store(on, Ordering::SeqCst);
}

/// 剪贴板是否只在内存里(测试中)
pub(crate) fn clipboard_is_memory() -> bool {
    CLIPBOARD_MEMORY.load(Ordering::SeqCst)
}

pub(crate) fn clipboard_mode() -> &'static str {
    if CLIPBOARD_MEMORY.load(Ordering::SeqCst) { "memory" } else { "system" }
}

/// 程序里写剪贴板的地方("复制译文")都走这里。
pub(crate) fn write_clipboard(text: &str, cx: &mut gpui_kit::App) {
    if CLIPBOARD_MEMORY.load(Ordering::SeqCst) {
        let mut c = lock(&CLIPBOARD);
        c.0 += 1;
        c.1 = text.chars().take(200).collect();
    } else {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_string()));
    }
}

/// 调试状态的 `clipboard`
pub(crate) fn clipboard_state() -> Value {
    let c = lock(&CLIPBOARD);
    json!({"mode": clipboard_mode(), "writes": c.0, "last": if c.0 == 0 { Value::Null } else { json!(c.1) }})
}

// ---------------- 外部链接 ----------------

/// 调试选项 `open_external`:调试接口打开时默认为真,测试模式下默认为假(架构文档 7.5.3)
static OPEN_EXTERNAL: OnceLock<AtomicBool> = OnceLock::new();

fn open_external_flag() -> &'static AtomicBool {
    OPEN_EXTERNAL.get_or_init(|| AtomicBool::new(!settings::dirs().is_test()))
}

pub(crate) fn open_external() -> bool {
    open_external_flag().load(Ordering::SeqCst)
}

/// 调试选项 `activate_popups`(第 6 阶段 D8):取词框弹出时抢不抢前台。默认抢(没有调试接口时也是),
/// 只有第 2 层检查程序把它关掉,免得抢走正在用电脑的人的焦点。不跟着测试模式走。
static ACTIVATE_POPUPS: AtomicBool = AtomicBool::new(true);

pub(crate) fn activate_popups() -> bool {
    ACTIVATE_POPUPS.load(Ordering::SeqCst)
}

pub(crate) fn set_activate_popups(on: bool) {
    ACTIVATE_POPUPS.store(on, Ordering::SeqCst);
}

pub(crate) fn set_open_external(on: bool) {
    open_external_flag().store(on, Ordering::SeqCst);
}

/// 页面要求打开一个外部地址:调试接口打开时先记下来。返回是否真的去打开。
/// 正常使用(没有调试接口、不是测试模式)时行为不变:总是打开。
/// `window` 是发出请求的窗口(`main` 或 `popup:<编号>`)。
pub(crate) fn external_link(url: &str, window: &str) -> bool {
    if enabled() {
        let mut links = lock(&LINKS);
        if links.len() == MAX_LINKS {
            links.pop_front();
        }
        links.push_back((url.to_string(), window.to_string()));
    }
    open_external()
}

pub(crate) fn external_links() -> Vec<String> {
    lock(&LINKS).iter().map(|(u, _)| u.clone()).collect()
}

/// 外部链接和发出它的窗口(第 6 阶段 W-20)
pub(crate) fn external_link_records() -> Vec<Value> {
    lock(&LINKS).iter().map(|(u, w)| json!({"url": u, "window": w})).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        let page = "http://dict.localhost/page/12";
        let entry = "http://dict.localhost/entry/0/went";
        assert_eq!(category("http://dict.localhost/qy/shell.js", page), "builtin");
        assert_eq!(category("http://dict.localhost/qy/entry.js?v=1", entry), "builtin");
        assert_eq!(category(page, page), "shell");
        assert_eq!(category("", page), "shell");
        assert_eq!(category("http://dict.localhost/res/0/LM5style.js", entry), "dict");
        assert_eq!(category(entry, entry), "dict");
        assert_eq!(category("", entry), "dict");
        assert_eq!(category("https://cdn.example.com/x.js", entry), "other");
        assert_eq!(category("", "about:blank"), "other");
    }

    #[test]
    fn table_keeps_recent_entries_and_sequence() {
        let mut t = Table::new();
        for i in 0..(MAX_ENTRIES + 5) {
            t.push(json!({"i": i}));
        }
        assert_eq!(t.entries.len(), MAX_ENTRIES);
        let all = t.since(0);
        assert_eq!(all["next"], json!(MAX_ENTRIES as u64 + 6));
        assert_eq!(all["entries"][0]["seq"], json!(6), "最早的 5 条已丢弃");
        let tail = t.since(MAX_ENTRIES as u64 + 4);
        assert_eq!(tail["entries"].as_array().unwrap().len(), 2);
        assert_eq!(t.since(9999)["entries"].as_array().unwrap().len(), 0);
    }
}
