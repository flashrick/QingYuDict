//! 计时(架构文档 7.5.6):查词、联想、启动各阶段的时间点。
//!
//! 只在调试接口打开时创建([`start`]);没有时各个记录点只是一次 `OnceLock` 判断。
//! 时间一律是"距进程创建的毫秒数":`main` 第一行记下 `Instant` 和当时的系统时间,
//! 与进程的创建时间(`GetProcessTimes`)之差作为偏移。取不到创建时间时从 `main` 算起,`main_ms` 为空。

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use serde_json::{Value, json};

/// 查词和联想各保留最近多少次
const KEEP: usize = 32;

struct Query {
    query: u64,
    word: String,
    record: bool,
    started: f64,
    result: Option<f64>,
    ready: Option<f64>,
    /// 还没 `ready` 就被更新的查询取代了
    cancelled: bool,
}

struct Suggest {
    text: String,
    started: f64,
    updated: Option<f64>,
    count: Option<usize>,
}

#[derive(Default)]
struct Startup {
    window: Option<f64>,
    dicts_ready: Option<f64>,
    welcome_ready: Option<f64>,
}

/// 记录下来的时间点。方法都接收"现在"的毫秒数,便于测试。
#[derive(Default)]
pub(crate) struct Timings {
    /// 进程创建到 `main` 第一行
    main_ms: Option<f64>,
    queries: VecDeque<Query>,
    suggests: VecDeque<Suggest>,
    startup: Startup,
}

fn push<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() == KEEP {
        list.pop_front();
    }
    list.push_back(item);
}

/// 保留一位小数
fn round(ms: f64) -> f64 {
    (ms * 10.).round() / 10.
}

impl Timings {
    fn window_shown(&mut self, at: f64) {
        self.startup.window.get_or_insert(at);
    }

    /// 所有启用的本地词典都已打开(或失败)。只记第一次。
    fn dicts_ready(&mut self, at: f64) {
        self.startup.dicts_ready.get_or_insert(at);
    }

    fn query_started(&mut self, query: u64, word: &str, record: bool, at: f64) {
        for q in self.queries.iter_mut().filter(|q| q.ready.is_none()) {
            q.cancelled = true;
        }
        push(
            &mut self.queries,
            Query { query, word: word.to_string(), record, started: at, result: None, ready: None, cancelled: false },
        );
    }

    fn query_result(&mut self, query: u64, at: f64) {
        if let Some(q) = self.queries.iter_mut().find(|q| q.query == query) {
            q.result.get_or_insert(at);
        }
    }

    /// 页面发来 `ready`。编号 0 是提示页:词典全部就绪之后的第一次算作启动完成。
    fn page_ready(&mut self, query: u64, at: f64) {
        if query == 0 {
            if self.startup.dicts_ready.is_some() {
                self.startup.welcome_ready.get_or_insert(at);
            }
        } else if let Some(q) = self.queries.iter_mut().find(|q| q.query == query) {
            q.ready.get_or_insert(at);
            q.cancelled = false;
        }
    }

    fn suggest_input(&mut self, text: &str, at: f64) {
        push(&mut self.suggests, Suggest { text: text.to_string(), started: at, updated: None, count: None });
    }

    /// 这段文字的联想结果已写进候选词列表
    fn suggest_updated(&mut self, text: &str, count: usize, at: f64) {
        if let Some(s) = self.suggests.iter_mut().rev().find(|s| s.text == text && s.updated.is_none()) {
            s.updated = Some(at);
            s.count = Some(count);
        }
    }

    fn to_json(&self) -> Value {
        let r = |v: Option<f64>| v.map(round);
        let queries: Vec<Value> = self
            .queries
            .iter()
            .map(|q| {
                json!({"query": q.query, "word": q.word, "record": q.record, "started_ms": round(q.started),
                       "result_ms": r(q.result), "ready_ms": r(q.ready), "cancelled": q.cancelled})
            })
            .collect();
        let suggests: Vec<Value> = self
            .suggests
            .iter()
            .map(|s| json!({"text": s.text, "started_ms": round(s.started), "updated_ms": r(s.updated), "count": s.count}))
            .collect();
        json!({
            "startup": {
                "main_ms": r(self.main_ms),
                "window_ms": r(self.startup.window),
                "dicts_ready_ms": r(self.startup.dicts_ready),
                "welcome_ready_ms": r(self.startup.welcome_ready),
            },
            "queries": queries,
            "suggests": suggests,
        })
    }
}

struct Recorder {
    /// `main` 第一行的时刻
    base: Instant,
    timings: Mutex<Timings>,
}

static RECORDER: OnceLock<Recorder> = OnceLock::new();

/// 调试接口打开时在 `main` 里调用一次。`base` 和 `wall` 是 `main` 第一行记下的时刻。
pub(crate) fn start(base: Instant, wall: SystemTime) {
    let main_ms = ::platform::process::creation_time()
        .and_then(|created| wall.duration_since(created).ok())
        .map(|d| d.as_secs_f64() * 1000.);
    let _ = RECORDER.set(Recorder { base, timings: Mutex::new(Timings { main_ms, ..Default::default() }) });
}

fn with(f: impl FnOnce(&mut Timings, f64)) {
    if let Some(r) = RECORDER.get() {
        let mut t = r.timings.lock().unwrap_or_else(|e| e.into_inner());
        let at = t.main_ms.unwrap_or(0.) + r.base.elapsed().as_secs_f64() * 1000.;
        f(&mut t, at);
    }
}

/// 现在距进程创建的毫秒数(与 `timings` 同一个起点);调试接口没打开时为 `None`。
pub(crate) fn now_ms() -> Option<f64> {
    let mut out = None;
    with(|_, at| out = Some(at));
    out
}

pub(crate) fn window_shown() {
    with(|t, at| t.window_shown(at));
}
pub(crate) fn dicts_ready() {
    with(|t, at| t.dicts_ready(at));
}
pub(crate) fn query_started(query: u64, word: &str, record: bool) {
    with(|t, at| t.query_started(query, word, record, at));
}
pub(crate) fn query_result(query: u64) {
    with(|t, at| t.query_result(query, at));
}
pub(crate) fn page_ready(query: u64) {
    with(|t, at| t.page_ready(query, at));
}
pub(crate) fn suggest_input(text: &str) {
    with(|t, at| t.suggest_input(text, at));
}
pub(crate) fn suggest_updated(text: &str, count: usize) {
    with(|t, at| t.suggest_updated(text, count, at));
}

/// 状态里的 `timings`;没有开计时时为空
pub(crate) fn snapshot() -> Value {
    RECORDER.get().map_or(Value::Null, |r| r.timings.lock().unwrap_or_else(|e| e.into_inner()).to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_waits_for_dicts() {
        let mut t = Timings { main_ms: Some(40.), ..Default::default() };
        t.window_shown(300.);
        t.page_ready(0, 350.); // "正在加载词典…"那一次,不算
        t.dicts_ready(900.);
        t.dicts_ready(950.); // 只记第一次
        t.page_ready(0, 1000.);
        t.page_ready(0, 1200.);
        let s = &t.to_json()["startup"];
        assert_eq!(s, &json!({"main_ms": 40.0, "window_ms": 300.0, "dicts_ready_ms": 900.0, "welcome_ready_ms": 1000.0}));
    }

    #[test]
    fn queries_and_cancellation() {
        let mut t = Timings::default();
        t.query_started(1, "went", true, 10.);
        t.query_result(1, 12.34);
        t.query_started(2, "go", false, 13.);
        t.page_ready(2, 30.);
        t.page_ready(2, 40.); // 换主题重新加载,保留第一次
        t.query_result(9, 50.); // 不认识的编号忽略
        let q = &t.to_json()["queries"];
        assert_eq!(q[0], json!({"query": 1, "word": "went", "record": true, "started_ms": 10.0, "result_ms": 12.3, "ready_ms": null, "cancelled": true}));
        assert_eq!(q[1], json!({"query": 2, "word": "go", "record": false, "started_ms": 13.0, "result_ms": null, "ready_ms": 30.0, "cancelled": false}));

        for i in 0..40 {
            t.query_started(100 + i, "x", true, 0.);
        }
        let q = t.to_json()["queries"].as_array().unwrap().clone();
        assert_eq!(q.len(), KEEP);
        assert_eq!(q[0]["query"], json!(108));
    }

    #[test]
    fn suggests_match_latest_text() {
        let mut t = Timings::default();
        t.suggest_input("w", 1.);
        t.suggest_input("we", 2.);
        t.suggest_input("we", 3.);
        t.suggest_updated("we", 7, 5.);
        t.suggest_updated("zz", 1, 6.);
        let s = t.to_json()["suggests"].clone();
        assert_eq!(s[0]["updated_ms"], Value::Null);
        assert_eq!(s[1]["updated_ms"], Value::Null);
        assert_eq!(s[2], json!({"text": "we", "started_ms": 3.0, "updated_ms": 5.0, "count": 7}));
    }
}
