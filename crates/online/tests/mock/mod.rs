//! 测试用的假服务器(第 7 阶段 D2)。`online` 自己的测试和 `app` 的第 2 层检查共用
//! (后者用 `#[path]` 引入这个文件)。
//!
//! - 只监听 `127.0.0.1`,端口由系统分配;按路径前缀分给各家:`/bing`、`/azure`、
//!   `/google`、`/youdao`、`/deepl`、`/deepl-free`(与 `Endpoints::local` 一致)。
//! - 记下每个请求(方法、路径、查询、请求头、正文、时刻)。记录里有假密钥,
//!   写进证据前用 [`Mock::redacted`] 去掉。
//! - Bing:按 `q` 找 `samples/bing_<名字>.html`,找不到回"没有结果"的样本。
//! - 翻译:回什么由密钥决定。`ok-…` 成功,译文为 `<引擎>:<原文>`;`bad-…` 密钥无效;
//!   `quota-…` 额度用完;`down-…` 503;`slow-…` 不回复;`junk-…` 200 加一段 HTML。
//!   有道用应用 ID 决定,并按 v3 规则重算签名:应用 ID 为 `X` 时应用密钥应为 `X-secret`,
//!   对不上回 `errorCode 202`。
//! - 各家的正文格式按官方文档的示例:
//!   Azure https://learn.microsoft.com/azure/ai-services/translator/text-translation/reference/v3/translate
//!   Google https://cloud.google.com/translate/docs/reference/rest/v2/translate
//!   有道 https://ai.youdao.com/DOCSIRMA/html/trans/api/wbfy/index.html
//!   DeepL https://developers.deepl.com/docs/api-reference/translate
//! - 可以按词(Bing)或按家设"规则":晚多少毫秒回、回什么状态和正文、不回复。

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Rec {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub at: Instant,
}

impl Rec {
    pub fn q(&self, k: &str) -> Option<&str> {
        self.query.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
    pub fn form(&self, k: &str) -> Option<String> {
        parse_query(&self.body).into_iter().find(|(a, _)| a == k).map(|(_, v)| v)
    }
    pub fn service(&self) -> &str {
        self.path.trim_start_matches('/').split('/').next().unwrap_or("")
    }
}

/// 一条回复规则。没设的部分用默认的回复。
#[derive(Debug, Clone, Default)]
pub struct Rule {
    pub delay_ms: u64,
    pub status: Option<u16>,
    pub body: Option<String>,
    /// 不回复(连接保持到测试结束)
    pub hang: bool,
}

impl Rule {
    pub fn status(status: u16) -> Self {
        Self { status: Some(status), body: Some(String::new()), ..Default::default() }
    }
    pub fn delay(ms: u64) -> Self {
        Self { delay_ms: ms, ..Default::default() }
    }
    pub fn hang() -> Self {
        Self { hang: true, ..Default::default() }
    }
    pub fn body(body: impl Into<String>) -> Self {
        Self { body: Some(body.into()), ..Default::default() }
    }
}

#[derive(Default)]
struct State {
    recs: Vec<Rec>,
    /// Bing:小写的词 → 规则
    words: HashMap<String, Rule>,
    /// 各家 → 规则
    services: HashMap<String, Rule>,
}

pub struct Mock {
    pub base: String,
    state: Arc<Mutex<State>>,
    server: Arc<tiny_http::Server>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

pub fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("online").join("tests").join("samples")
}

/// 查的词 → 样本文件名里的名字。
fn sample_name(word: &str) -> String {
    match word.trim().to_lowercase().as_str() {
        "你好" => "nihao".into(),
        "the quick brown fox jumps" => "sentence".into(),
        w => w.replace(' ', "_"),
    }
}

impl Mock {
    pub fn start() -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("假服务器"));
        let port = server.server_addr().to_ip().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let (s2, st2) = (server.clone(), state.clone());
        std::thread::spawn(move || {
            for req in s2.incoming_requests() {
                let st = st2.clone();
                std::thread::spawn(move || handle(req, st));
            }
        });
        Self { base: format!("http://127.0.0.1:{port}"), state, server }
    }

    pub fn endpoints(&self) -> online::Endpoints {
        online::Endpoints::local(&self.base)
    }

    pub fn requests(&self) -> Vec<Rec> {
        self.state.lock().unwrap().recs.clone()
    }

    pub fn count(&self, service: &str) -> usize {
        self.requests().iter().filter(|r| r.service() == service).count()
    }

    pub fn clear(&self) {
        self.state.lock().unwrap().recs.clear();
    }

    pub fn set_word(&self, word: &str, rule: Rule) {
        self.state.lock().unwrap().words.insert(word.to_lowercase(), rule);
    }

    pub fn set_service(&self, service: &str, rule: Rule) {
        self.state.lock().unwrap().services.insert(service.into(), rule);
    }

    pub fn reset_rules(&self) {
        let mut s = self.state.lock().unwrap();
        s.words.clear();
        s.services.clear();
    }

    /// 请求记录的文字版,假密钥换成 `***`(写进证据用)。
    pub fn redacted(&self, keys: &[&str]) -> String {
        let mut out = String::new();
        for r in self.requests() {
            let mut line = format!("{} {} {:?} {:?} {}", r.method, r.path, r.query, r.headers, r.body);
            for k in keys {
                line = line.replace(k, "***");
            }
            out.push_str(&line);
            out.push('\n');
        }
        out
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn handle(mut req: tiny_http::Request, state: Arc<Mutex<State>>) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    let rec = Rec {
        method: req.method().to_string(),
        path: path.to_string(),
        query: parse_query(query),
        headers: req.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect(),
        body,
        at: Instant::now(),
    };
    let service = rec.service().to_string();
    let (rule, default) = {
        let mut s = state.lock().unwrap();
        s.recs.push(rec.clone());
        let rule = if service == "bing" {
            rec.q("q").and_then(|w| s.words.get(&w.to_lowercase()).cloned()).or_else(|| s.services.get("bing").cloned())
        } else {
            s.services.get(&service).cloned()
        };
        (rule, respond(&service, &rec))
    };
    let rule = rule.unwrap_or_default();
    // 按密钥决定的"不回复"
    if rule.hang || default.0 == 0 {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    if rule.delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(rule.delay_ms));
    }
    let status = rule.status.unwrap_or(default.0);
    let body = rule.body.unwrap_or(default.1);
    let ctype = if body.trim_start().starts_with('<') { "text/html; charset=utf-8" } else { "application/json" };
    let resp = tiny_http::Response::from_string(body)
        .with_status_code(status)
        .with_header(tiny_http::Header::from_bytes("Content-Type", ctype).unwrap());
    let _ = req.respond(resp);
}

const JUNK: &str = "<html><body>maintenance</body></html>";

/// 默认的回复:(状态码, 正文);状态码 0 表示不回复。
fn respond(service: &str, rec: &Rec) -> (u16, String) {
    match service {
        "bing" => {
            let word = rec.q("q").unwrap_or("");
            let dir = samples_dir();
            let file = dir.join(format!("bing_{}.html", sample_name(word)));
            let html = std::fs::read_to_string(&file)
                .unwrap_or_else(|_| std::fs::read_to_string(dir.join("bing_xyzzyq.html")).expect("样本"));
            (200, html)
        }
        "azure" => {
            let key = rec.header("Ocp-Apim-Subscription-Key").unwrap_or("");
            let text = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v[0]["Text"].as_str().map(str::to_string))
                .unwrap_or_default();
            by_key(key, || {
                (200, serde_json::json!([{"translations": [{"text": format!("azure:{text}"), "to": "zh-Hans"}]}]).to_string())
            }, (401, r#"{"error":{"code":401000,"message":"The request is not authorized because credentials are missing or invalid."}}"#),
               (403, r#"{"error":{"code":403001,"message":"The operation is not allowed because the subscription has exceeded its free quota."}}"#))
        }
        "google" => {
            let key = rec.header("X-goog-api-key").unwrap_or("");
            let text = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v["q"][0].as_str().map(str::to_string))
                .unwrap_or_default();
            by_key(key, || {
                (200, serde_json::json!({"data": {"translations": [{"translatedText": format!("google:{text}")}]}}).to_string())
            }, (400, r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#),
               (403, r#"{"error":{"code":403,"message":"Daily Limit Exceeded","errors":[{"reason":"dailyLimitExceeded"}]}}"#))
        }
        "youdao" => {
            let app = rec.form("appKey").unwrap_or_default();
            let text = rec.form("q").unwrap_or_default();
            let expected = online::translate::youdao_sign(
                &app,
                &text,
                &rec.form("salt").unwrap_or_default(),
                &rec.form("curtime").unwrap_or_default(),
                &format!("{app}-secret"),
            );
            if app.starts_with("ok-") && rec.form("sign").as_deref() != Some(expected.as_str()) {
                return (200, r#"{"errorCode":"202"}"#.into());
            }
            by_key(&app, || {
                (200, serde_json::json!({"errorCode": "0", "translation": [format!("youdao:{text}")], "l": "en2zh-CHS"}).to_string())
            }, (200, r#"{"errorCode":"108"}"#), (200, r#"{"errorCode":"401"}"#))
        }
        "deepl" | "deepl-free" => {
            let auth = rec.header("Authorization").unwrap_or("");
            let key = auth.strip_prefix("DeepL-Auth-Key ").unwrap_or("");
            let text = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v["text"][0].as_str().map(str::to_string))
                .unwrap_or_default();
            let name = service.to_string();
            by_key(key, || {
                (200, serde_json::json!({"translations": [{"detected_source_language": "EN", "text": format!("{name}:{text}")}]}).to_string())
            }, (403, r#"{"message":"Forbidden"}"#), (456, r#"{"message":"Quota Exceeded"}"#))
        }
        _ => (404, "{}".into()),
    }
}

fn by_key(key: &str, ok: impl FnOnce() -> (u16, String), bad: (u16, &str), quota: (u16, &str)) -> (u16, String) {
    let prefix = key.split('-').next().unwrap_or("");
    match prefix {
        "ok" => ok(),
        "bad" => (bad.0, bad.1.into()),
        "quota" => (quota.0, quota.1.into()),
        "down" => (503, "{}".into()),
        "slow" => (0, String::new()),
        "junk" => (200, JUNK.into()),
        _ => (bad.0, bad.1.into()),
    }
}
