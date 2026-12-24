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
//!   多段(第 13 阶段):按数组回,每条都是 `<引擎>:<原条>`;有道把 `q` 按行分开,每行加前缀。
//!   `drop-…` 删掉每条的第一个标签或占位符;`swap-…` 把每条里的头两个链接对调;
//!   `space-…` 标签两边加空格、标签名大写、引号改单引号;`count-…` 少回一条。
//!   有道用应用 ID 决定,并按 v3 规则重算签名:应用 ID 为 `X` 时应用密钥应为 `X-secret`,
//!   对不上回 `errorCode 202`。
//! - 各家的正文格式按官方文档的示例:
//!   Azure https://learn.microsoft.com/azure/ai-services/translator/text-translation/reference/v3/translate
//!   Google https://cloud.google.com/translate/docs/reference/rest/v2/translate
//!   有道 https://ai.youdao.com/DOCSIRMA/html/trans/api/wbfy/index.html
//!   DeepL https://developers.deepl.com/docs/api-reference/translate
//! - AI 改句(第 14 阶段):`/openai`、`/deepseek`、`/gemini`、`/custom`(OpenAI 的 `chat/completions`)和
//!   `/anthropic`(`messages`)。回什么由密钥前缀决定:`ok-` 改句回 `[<风格>] <原文>`(风格从系统提示里认),
//!   系统提示要 JSON 的(弹框、分析页)回带改句和讲解的 JSON(见 `ai_lesson`);`bad-` 401;`quota-` 额度用完
//!   (Anthropic 为 400 credit balance);`rate-` 429;`reject-` 404 模型不存在;`down-` 503;`busy-` 529;
//!   `hang-` 不回复;`empty-` 空内容;`quoted-` 结果外面包引号;`length-` 截断标记;
//!   阅读页(第 16 阶段):系统提示要 `"paragraphs"` 的回一篇假文章(见 `ai_article`):每个目标词用两次,
//!   另有一个超纲词 `ubiquitous`;换简单词的请求回同一篇、去掉超纲词;
//!   `junk-` 回一段不是 JSON 的文字;
//!   思考:OpenAI 类接口里,模型名 `noff-` 开头时请求带 `reasoning`/`thinking`(关思考)回 400;
//!   密钥 `think-` 在没关思考、`max_tokens` < 32768 时回"思考用完了长度"的截断,否则同 `ok-`;
//! - 在线语音:`/google-tts`、`/azure-tts`。`ok-` 回的"音频"是文字 `RIFF:<声音>:<原文>`;
//!   `bad-` 密钥无效;其余额度用完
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
    /// 只用于设规则之后这一家的第 n 个请求(从 1 数);其余请求照默认回复
    pub only_nth: Option<usize>,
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
    /// 只用于第 n 个请求
    pub fn nth(self, n: usize) -> Self {
        Self { only_nth: Some(n), ..self }
    }
}

#[derive(Default)]
struct State {
    recs: Vec<Rec>,
    /// Bing:小写的词 → 规则
    words: HashMap<String, Rule>,
    /// 各家 → 规则
    services: HashMap<String, Rule>,
    /// 各家设规则之后收到的请求数
    seen: HashMap<String, usize>,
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
        let mut s = self.state.lock().unwrap();
        s.seen.remove(service);
        s.services.insert(service.into(), rule);
    }

    pub fn reset_rules(&self) {
        let mut s = self.state.lock().unwrap();
        s.words.clear();
        s.services.clear();
        s.seen.clear();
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
            let n = {
                let c = s.seen.entry(service.clone()).or_insert(0);
                *c += 1;
                *c
            };
            s.services.get(&service).cloned().filter(|r| r.only_nth.is_none_or(|k| k == n))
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

/// 在线语音的默认回复;不是语音的请求返回 `None`
fn respond_tts(service: &str, rec: &Rec) -> Option<(u16, String)> {
    use base64::Engine as _;
    use serde_json::json;
    let (key, ok) = match (service, rec.path.as_str()) {
        ("google-tts", "/google-tts/v1/text:synthesize") => {
            let b: serde_json::Value = serde_json::from_str(&rec.body).unwrap_or_default();
            let sound = format!("RIFF:{}:{}", b["voice"]["name"].as_str().unwrap_or("?"), b["input"]["text"].as_str().unwrap_or("?"));
            let data = base64::engine::general_purpose::STANDARD.encode(sound);
            (rec.header("x-goog-api-key"), json!({"audioContent": data}).to_string())
        }
        ("azure-tts", "/azure-tts/cognitiveservices/v1") => {
            let voice = rec.body.split("name='").nth(1).and_then(|s| s.split('\'').next());
            let text = rec.body.split("'>").last().and_then(|s| s.split('<').next());
            (rec.header("Ocp-Apim-Subscription-Key"), format!("RIFF:{}:{}", voice.unwrap_or("?"), text.unwrap_or("?")))
        }
        _ => return None,
    };
    let key = key.unwrap_or("");
    Some(if key.starts_with("ok-") {
        (200, ok)
    } else if key.starts_with("bad-") {
        (401, r#"{"error":{"message":"Invalid API Key"}}"#.into())
    } else {
        (402, r#"{"error":{"message":"Insufficient balance"}}"#.into())
    })
}

/// 默认的回复:(状态码, 正文);状态码 0 表示不回复。
fn respond(service: &str, rec: &Rec) -> (u16, String) {
    if let Some(r) = respond_tts(service, rec) {
        return r;
    }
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
            let texts: Vec<String> = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v.as_array().map(|a| a.iter().map(|i| i["Text"].as_str().unwrap_or("").to_string()).collect()))
                .unwrap_or_default();
            let out = items(key, "azure", texts);
            by_key(key, || {
                let arr: Vec<serde_json::Value> =
                    out.iter().map(|t| serde_json::json!({"translations": [{"text": t, "to": "zh-Hans"}]})).collect();
                (200, serde_json::Value::Array(arr).to_string())
            }, (401, r#"{"error":{"code":401000,"message":"The request is not authorized because credentials are missing or invalid."}}"#),
               (403, r#"{"error":{"code":403001,"message":"The operation is not allowed because the subscription has exceeded its free quota."}}"#))
        }
        "google" => {
            let key = rec.header("X-goog-api-key").unwrap_or("");
            let texts: Vec<String> = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v["q"].as_array().map(|a| a.iter().map(|i| i.as_str().unwrap_or("").to_string()).collect()))
                .unwrap_or_default();
            let out = items(key, "google", texts);
            by_key(key, || {
                let arr: Vec<serde_json::Value> = out.iter().map(|t| serde_json::json!({"translatedText": t})).collect();
                (200, serde_json::json!({"data": {"translations": arr}}).to_string())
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
            let out = items(&app, "youdao", text.split('\n').map(str::to_string).collect()).join("\n");
            by_key(&app, || {
                (200, serde_json::json!({"errorCode": "0", "translation": [out], "l": "en2zh-CHS"}).to_string())
            }, (200, r#"{"errorCode":"108"}"#), (200, r#"{"errorCode":"401"}"#))
        }
        "deepl" | "deepl-free" => {
            let auth = rec.header("Authorization").unwrap_or("");
            let key = auth.strip_prefix("DeepL-Auth-Key ").unwrap_or("");
            let texts: Vec<String> = serde_json::from_str::<serde_json::Value>(&rec.body)
                .ok()
                .and_then(|v| v["text"].as_array().map(|a| a.iter().map(|i| i.as_str().unwrap_or("").to_string()).collect()))
                .unwrap_or_default();
            let out = items(key, service, texts);
            by_key(key, || {
                let arr: Vec<serde_json::Value> =
                    out.iter().map(|t| serde_json::json!({"detected_source_language": "EN", "text": t})).collect();
                (200, serde_json::json!({"translations": arr}).to_string())
            }, (403, r#"{"message":"Forbidden"}"#), (456, r#"{"message":"Quota Exceeded"}"#))
        }
        "openai" | "deepseek" | "gemini" | "custom" => {
            let key = rec.header("Authorization").unwrap_or("").strip_prefix("Bearer ").unwrap_or("").to_string();
            let v: serde_json::Value = serde_json::from_str(&rec.body).unwrap_or_default();
            let system = v["messages"][0]["content"].as_str().unwrap_or("").to_string();
            let user = v["messages"][1]["content"].as_str().unwrap_or("").to_string();
            let off = v.get("reasoning").is_some() || v.get("thinking").is_some();
            if v["model"].as_str().is_some_and(|m| m.starts_with("noff-")) && off {
                // 不许关思考的模型
                return (400, r#"{"error":{"message":"Reasoning is mandatory for this endpoint and cannot be disabled."}}"#.into());
            }
            if key.starts_with("think-") && !off && v["max_tokens"].as_u64().unwrap_or(0) < 32768 {
                // 关不掉思考、上限不够:思考用完了回复长度
                let usage = serde_json::json!({"completion_tokens": 8192, "completion_tokens_details": {"reasoning_tokens": 8150}});
                let msg = serde_json::json!({"role": "assistant", "content": "", "reasoning": "Let me plan the story..."});
                return (200, serde_json::json!({"choices": [{"index": 0, "message": msg, "finish_reason": "length"}], "usage": usage}).to_string());
            }
            let key = key.strip_prefix("think-").map(|k| format!("ok-{k}")).unwrap_or(key);
            ai_reply(&key, &system, &user, false)
        }
        "anthropic" => {
            let key = rec.header("x-api-key").unwrap_or("").to_string();
            let v: serde_json::Value = serde_json::from_str(&rec.body).unwrap_or_default();
            let system = v["system"].as_str().unwrap_or("").to_string();
            let user = v["messages"][0]["content"].as_str().unwrap_or("").to_string();
            ai_reply(&key, &system, &user, true)
        }
        _ => (404, "{}".into()),
    }
}

/// 假讲解里的一处修改
pub const AI_WHY: &str = "主语是 I,动词用 have";

/// 一次请求的假回复(JSON):弹框只有改句和为什么改,分析页六节全有
fn ai_lesson(corrected: &str, full: bool) -> String {
    let changes = serde_json::json!([{"from": "has", "to": "have", "why": AI_WHY}]);
    if !full {
        return serde_json::json!({"corrected": corrected, "changes": changes}).to_string();
    }
    serde_json::json!({
        "corrected": corrected, "zh": format!("中文:{corrected}"), "changes": changes,
        "chunks": [{"text": corrected, "meaning": "整句"}], "tip": "先听动词",
        "spoken": format!("spoken: {corrected}"), "written": format!("written: {corrected}"),
        "expressions": [{"phrase": "have got", "meaning": "有", "usage": "口语里常用", "example": "I've got time."}],
    })
    .to_string()
}

/// 假文章里的超纲词
pub const AI_HARD: &str = "ubiquitous";

/// 阅读页的假文章:标题里写上要的字数;每个目标词出现两次;写文章时多一个超纲词,换简单词时没有
fn ai_article(system: &str, user: &str) -> String {
    let simplify = system.contains("too-difficult word");
    let targets: Vec<String> = if simplify {
        serde_json::from_str::<serde_json::Value>(user)
            .ok()
            .and_then(|v| v["target_words"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()))
            .unwrap_or_default()
    } else {
        user.lines()
            .next()
            .and_then(|l| l.strip_prefix("Target words: "))
            .map(|l| l.split(", ").map(str::to_string).collect())
            .unwrap_or_default()
    };
    let length = system
        .split("Length: about ")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    let mut paragraphs: Vec<String> = targets
        .iter()
        .map(|t| format!("The old man saw the {t} near the river. He told his friend about the {t} at night."))
        .collect();
    paragraphs.push(if simplify {
        "It was a common problem in the town.".to_string()
    } else {
        format!("It was a {AI_HARD} problem in the town.")
    });
    let glossary: Vec<serde_json::Value> =
        targets.iter().map(|t| serde_json::json!({"word": t, "zh": format!("中文:{t}"), "note": "常用"})).collect();
    // 换简单词时标题不变
    let title = if simplify {
        serde_json::from_str::<serde_json::Value>(user).ok().and_then(|v| v["title"].as_str().map(str::to_string)).unwrap_or_default()
    } else {
        format!("A Story of {length} Words")
    };
    let mut v = serde_json::json!({"title": title, "paragraphs": paragraphs, "glossary": glossary});
    if system.contains("\"zh\":[") {
        let n = v["paragraphs"].as_array().map_or(0, Vec::len);
        v["zh"] = serde_json::json!((1..=n).map(|i| format!("第 {i} 段")).collect::<Vec<_>>());
    }
    v.to_string()
}

/// 从系统提示里认出风格
fn ai_style(system: &str) -> &'static str {
    if system.contains("conversational") {
        "casual"
    } else if system.contains("formal, polished") {
        "formal"
    } else if system.contains("software engineering") {
        "technical"
    } else {
        "normal"
    }
}

/// AI 的回复:按密钥前缀决定
fn ai_reply(key: &str, system: &str, user: &str, anthropic: bool) -> (u16, String) {
    let prefix = key.split('-').next().unwrap_or("");
    // 系统提示里要 JSON 的是一次请求的改句 + 讲解("chunks" 的是分析页),否则只改句(设置页的测试)
    let full = system.contains("\"chunks\"");
    let lesson = full || system.contains("\"corrected\"");
    let ok = |text: &str, cut: bool| -> (u16, String) {
        if anthropic {
            let stop = if cut { "max_tokens" } else { "end_turn" };
            (200, serde_json::json!({"content": [{"type": "text", "text": text}], "stop_reason": stop}).to_string())
        } else {
            let finish = if cut { "length" } else { "stop" };
            (200, serde_json::json!({"choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": finish}]}).to_string())
        }
    };
    let corrected = format!("[{}] {}", ai_style(system), user);
    let answer = if system.contains("\"paragraphs\"") {
        ai_article(system, user)
    } else if lesson {
        ai_lesson(&corrected, full)
    } else {
        corrected
    };
    match prefix {
        "ok" => ok(&answer, false),
        "quoted" => ok(&format!("\"{answer}\""), false),
        "empty" => ok("", false),
        "length" => ok(&answer, true),
        "junk" => ok("I cannot write that.", false),
        "bad" if anthropic => (401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into()),
        "bad" => (401, r#"{"error":{"message":"Incorrect API key provided","code":"invalid_api_key"}}"#.into()),
        "quota" if anthropic => {
            (400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#.into())
        }
        "quota" => (429, r#"{"error":{"message":"You exceeded your current quota","type":"insufficient_quota"}}"#.into()),
        "rate" => (429, r#"{"error":{"message":"Rate limit reached"}}"#.into()),
        "reject" => (404, r#"{"error":{"message":"The model `x` does not exist"}}"#.into()),
        "down" => (503, "{}".into()),
        "busy" => (529, "{}".into()),
        "hang" => (0, String::new()),
        _ => (401, r#"{"error":{"message":"Incorrect API key provided"}}"#.into()),
    }
}

/// 第一个标签(`<…>`)或占位符(`{{…}}`)的范围
fn first_mark(s: &str) -> Option<std::ops::Range<usize>> {
    let a = s.find('<').and_then(|p| s[p..].find('>').map(|e| p..p + e + 1));
    let b = s.find("{{").and_then(|p| s[p..].find("}}").map(|e| p..p + e + 2));
    match (a, b) {
        (Some(a), Some(b)) => Some(if a.start < b.start { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// `<a …>…</a>` 的范围
fn links(s: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = s[from..].find("<a ").map(|p| p + from) {
        let Some(e) = s[p..].find("</a>").map(|e| p + e + 4) else { break };
        out.push(p..e);
        from = e;
    }
    out
}

/// 多段的译文:每条加 `<引擎>:` 前缀,再按密钥前缀做手脚
fn items(key: &str, name: &str, texts: Vec<String>) -> Vec<String> {
    let mode = key.split('-').next().unwrap_or("");
    let mut out: Vec<String> = texts
        .into_iter()
        .map(|t| {
            let t = if t.is_empty() { t } else { format!("{name}:{t}") };
            match mode {
                "drop" => match first_mark(&t) {
                    Some(r) => format!("{}{}", &t[..r.start], &t[r.end..]),
                    None => t,
                },
                "swap" => {
                    let l = links(&t);
                    if l.len() >= 2 {
                        let (a, b) = (l[0].clone(), l[1].clone());
                        format!("{}{}{}{}{}", &t[..a.start], &t[b.clone()], &t[a.end..b.start], &t[a], &t[b.end..])
                    } else {
                        t
                    }
                }
                "space" => {
                    let mut r = String::new();
                    let mut rest = t.as_str();
                    while let Some(p) = rest.find('<') {
                        let Some(e) = rest[p..].find('>').map(|e| p + e) else { break };
                        let tag = rest[p + 1..e].replace('"', "'");
                        let (slash, body) = tag.strip_prefix('/').map_or(("", tag.as_str()), |b| ("/", b));
                        let n = body.find(' ').unwrap_or(body.len());
                        r.push_str(&rest[..p]);
                        r.push_str(&format!(" <{slash}{}{}> ", body[..n].to_uppercase(), &body[n..]));
                        rest = &rest[e + 1..];
                    }
                    r.push_str(rest);
                    r
                }
                _ => t,
            }
        })
        .collect();
    if mode == "count" {
        out.pop();
    }
    out
}

fn by_key(key: &str, ok: impl FnOnce() -> (u16, String), bad: (u16, &str), quota: (u16, &str)) -> (u16, String) {
    let prefix = key.split('-').next().unwrap_or("");
    match prefix {
        "ok" | "drop" | "swap" | "space" | "count" => ok(),
        "bad" => (bad.0, bad.1.into()),
        "quota" => (quota.0, quota.1.into()),
        "down" => (503, "{}".into()),
        "slow" => (0, String::new()),
        "junk" => (200, JUNK.into()),
        _ => (bad.0, bad.1.into()),
    }
}
