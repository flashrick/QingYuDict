//! 浏览器扩展用的本机接口(第 15 阶段):`/api/...`,建在 [`crate::http::LoopbackServer`] 上。
//!
//! 和 MCP 服务是两个独立的服务,各有自己的端口和令牌(这里叫"连接码")。
//! 这里只做与业务无关的检查和分发,实际的事由界面层实现 [`BrowserHost`]:
//!
//! - 只接受没有 `Origin`、或 `Origin` 是浏览器扩展(`chrome-extension://…`)的请求。
//!   网页里的脚本发来的请求带网页自己的来源,一律 403;
//! - `Host` 只认本机名字加本服务的端口(防 DNS 重绑定);
//! - 要 `Authorization: Bearer <连接码>`;
//! - 不回 CORS 头:网页即使发出了请求,也读不到回复;
//! - 正文最多 1 MB,必须是 JSON 对象。
//!
//! `POST /api/wait` 是长时间等待的请求(程序里的生词本或取词设置变了才回),放到单独的线程上等,
//! 不挡住别的请求;同时最多 [`MAX_WAITERS`] 个,再多的回 429。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

use crate::http::{self, LoopbackServer, Method, Reply, Request};

const MAX_BODY: usize = 1024 * 1024;

/// 同时在等的 `/api/wait` 最多几个
pub const MAX_WAITERS: usize = 8;

/// 接口的操作。每个操作对应一个路径和一个方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `GET /api/status`
    Status,
    /// `POST /api/vocab`:某本(或全部)生词本的词
    Vocab,
    /// `POST /api/match`:网页里出现的词,哪些的原形在生词本里
    Match,
    /// `POST /api/word`:一个词在哪些生词本里、查过几次
    Word,
    /// `POST /api/vocab/add`
    Add,
    /// `POST /api/vocab/remove`
    Remove,
    /// `POST /api/lookup`:弹出取词框
    Lookup,
    /// `POST /api/wait`:等到生词本或取词设置变了(或超时)才回
    Wait,
}

impl Op {
    pub const ALL: [Op; 8] = [Op::Status, Op::Vocab, Op::Match, Op::Word, Op::Add, Op::Remove, Op::Lookup, Op::Wait];

    pub fn path(self) -> &'static str {
        match self {
            Op::Status => "/api/status",
            Op::Vocab => "/api/vocab",
            Op::Match => "/api/match",
            Op::Word => "/api/word",
            Op::Add => "/api/vocab/add",
            Op::Remove => "/api/vocab/remove",
            Op::Lookup => "/api/lookup",
            Op::Wait => "/api/wait",
        }
    }

    pub fn method(self) -> Method {
        if self == Op::Status { Method::Get } else { Method::Post }
    }

    /// 调试状态里的名字
    pub fn name(self) -> &'static str {
        match self {
            Op::Status => "status",
            Op::Vocab => "vocab",
            Op::Match => "match",
            Op::Word => "word",
            Op::Add => "add",
            Op::Remove => "remove",
            Op::Lookup => "lookup",
            Op::Wait => "wait",
        }
    }

    fn from_path(path: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|op| op.path() == path)
    }
}

/// 操作失败:HTTP 状态码和给扩展看的说明
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }

    /// 参数不对
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
}

/// 操作的执行者。`call` 在服务线程上被调用,可以阻塞等界面线程的结果;
/// [`Op::Wait`] 在单独的线程上调用,可以等很久(实现方自己限定超时)。
/// `body` 一定是 JSON 对象(`GET` 时是空对象)。
pub trait BrowserHost: Send + Sync + 'static {
    fn call(&self, op: Op, body: &Value) -> Result<Value, ApiError>;
}

/// 运行中的浏览器扩展接口。丢弃时停止监听并等服务线程结束。
pub struct BrowserServer {
    inner: LoopbackServer,
    token: Arc<RwLock<String>>,
}

impl BrowserServer {
    pub fn start(port: u16, token: String, host: Arc<dyn BrowserHost>) -> Result<Self, String> {
        if token.len() < http::MIN_TOKEN_LEN {
            return Err("连接码太短".into());
        }
        let token = Arc::new(RwLock::new(token));
        let shared = token.clone();
        let waiters = Arc::new(AtomicUsize::new(0));
        let handler = move |mut request: Request, port: u16| {
            let token = shared.read().unwrap_or_else(|e| e.into_inner()).clone();
            let reply = match prepare(&mut request, port, &token) {
                Err(reply) => reply,
                Ok((Op::Wait, body)) => {
                    if waiters.fetch_add(1, Ordering::SeqCst) < MAX_WAITERS {
                        let (host, done) = (host.clone(), waiters.clone());
                        let spawned = std::thread::Builder::new().name("qy-browser-wait".into()).spawn(move || {
                            let _ = request.respond(answer(host.as_ref(), Op::Wait, &body));
                            done.fetch_sub(1, Ordering::SeqCst);
                        });
                        if spawned.is_err() {
                            // 请求随闭包丢掉了,连接被关闭;扩展会重试
                            waiters.fetch_sub(1, Ordering::SeqCst);
                        }
                        return;
                    }
                    waiters.fetch_sub(1, Ordering::SeqCst);
                    error(429, "等待的请求太多")
                }
                Ok((op, body)) => answer(host.as_ref(), op, &body),
            };
            let _ = request.respond(reply);
        };
        let inner = LoopbackServer::start_owned("browser", port, Arc::new(handler))
            .map_err(|e| e.replacen("browser", "浏览器扩展接口", 1))?;
        Ok(Self { inner, token })
    }

    /// 换连接码:之后的请求只认新的,端口不变。
    pub fn set_token(&self, token: String) -> Result<(), String> {
        if token.len() < http::MIN_TOKEN_LEN {
            return Err("连接码太短".into());
        }
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = token;
        Ok(())
    }

    pub fn port(&self) -> u16 {
        self.inner.port()
    }
}

/// `Origin` 是否是浏览器扩展:`chrome-extension://<编号>`(Edge 等 Chromium 浏览器相同),编号只有字母和数字。
pub fn extension_origin(origin: &str) -> bool {
    origin
        .strip_prefix("chrome-extension://")
        .map(|id| id.strip_suffix('/').unwrap_or(id))
        .is_some_and(|id| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn error(status: u16, message: &str) -> Reply {
    http::json(status, &json!({ "error": message }))
}

/// 与业务无关的检查,通过后回操作和正文
fn prepare(request: &mut Request, port: u16, token: &str) -> Result<(Op, Value), Reply> {
    let path = request.url().split('?').next().unwrap_or("").to_string();
    let Some(op) = Op::from_path(&path) else {
        return Err(error(404, "没有这个接口"));
    };
    if !http::header(request, "Origin").is_none_or(extension_origin) {
        return Err(error(403, "只接受浏览器扩展的请求"));
    }
    if !http::host_allowed(request, port) {
        return Err(error(403, "Host 不对"));
    }
    if !http::authorized(request, token) {
        return Err(error(401, "连接码不对").with_header(http::fixed_header("WWW-Authenticate", "Bearer")));
    }
    if *request.method() != op.method() {
        let allow = if op.method() == Method::Get { "GET" } else { "POST" };
        return Err(error(405, "方法不对").with_header(http::fixed_header("Allow", allow)));
    }
    let body = if op.method() == Method::Get {
        json!({})
    } else {
        let Ok(bytes) = http::read_body(request, MAX_BODY) else {
            return Err(error(413, "请求太大"));
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v @ Value::Object(_)) => v,
            _ => return Err(error(400, "正文应为 JSON 对象")),
        }
    };
    Ok((op, body))
}

fn answer(host: &dyn BrowserHost, op: Op, body: &Value) -> Reply {
    match host.call(op, body) {
        Ok(v) => http::json(200, &v).with_header(http::fixed_header("Cache-Control", "no-store")),
        Err(e) => error(e.status, &e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        for ok in ["chrome-extension://abcdefghijklmnopabcdefghijklmnop", "chrome-extension://abc/", "chrome-extension://A1"] {
            assert!(extension_origin(ok), "{ok}");
        }
        for bad in [
            "https://evil.example",
            "chrome-extension://",
            "chrome-extension://abc.evil.example",
            "chrome-extension://abc/x",
            "http://localhost",
            "null",
            "",
            "moz-extension://abc",
        ] {
            assert!(!extension_origin(bad), "{bad}");
        }
    }

    #[test]
    fn ops() {
        for op in Op::ALL {
            assert_eq!(Op::from_path(op.path()), Some(op));
        }
        assert_eq!(Op::from_path("/api"), None);
        assert_eq!(Op::Status.method(), Method::Get);
        assert_eq!(Op::Lookup.method(), Method::Post);
    }
}
