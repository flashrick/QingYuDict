//! MCP 服务的 HTTP 端点 `/mcp`,建在 [`crate::http::LoopbackServer`] 上。
//!
//! 安全措施(本机地址、令牌、来源、正文上限)见 [`crate::http`];这里只决定检查的先后和回复的格式。

use std::sync::Arc;

use serde_json::Value;

use crate::Host;
use crate::http::{self, LoopbackServer, Method, Reply, Request};
use crate::protocol::{VERSIONS, handle};

/// 请求正文的上限。覆盖样式最大 64 KB,这里留足余量。
const MAX_BODY: usize = 1024 * 1024;
const PATH: &str = "/mcp";

/// 运行中的 MCP 服务。丢弃时停止监听并等服务线程结束。
pub struct Server {
    inner: LoopbackServer,
    /// 访问令牌;换令牌时不重启服务(端口不变,旧令牌立即失效)
    token: Arc<std::sync::RwLock<String>>,
}

impl Server {
    /// 在 `127.0.0.1:<端口>` 上启动。端口被占用等情况返回错误说明。
    pub fn start(port: u16, token: String, host: Arc<dyn Host>) -> Result<Self, String> {
        if token.len() < http::MIN_TOKEN_LEN {
            return Err("访问令牌太短".into());
        }
        let token = Arc::new(std::sync::RwLock::new(token));
        let shared = token.clone();
        let handler = move |request: &mut Request, port: u16| {
            let token = shared.read().unwrap_or_else(|e| e.into_inner()).clone();
            respond(request, port, &token, host.as_ref())
        };
        let inner = LoopbackServer::start("mcp", port, Arc::new(handler)).map_err(|e| e.replacen("mcp", "MCP", 1))?;
        Ok(Self { inner, token })
    }

    /// 换成新的访问令牌:之后的请求只认新令牌。
    pub fn set_token(&self, token: String) -> Result<(), String> {
        if token.len() < http::MIN_TOKEN_LEN {
            return Err("访问令牌太短".into());
        }
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = token;
        Ok(())
    }

    pub fn port(&self) -> u16 {
        self.inner.port()
    }

    /// 客户端要填的地址。
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{PATH}", self.port())
    }
}

fn respond(request: &mut Request, port: u16, token: &str, host: &dyn Host) -> Reply {
    use http::plain;
    if request.url().split('?').next() != Some(PATH) {
        return plain(404, "not found");
    }
    if !http::origin_allowed(request) {
        return plain(403, "origin not allowed");
    }
    if !http::host_allowed(request, port) {
        return plain(403, "host not allowed");
    }
    if !http::authorized(request, token) {
        return plain(401, "unauthorized").with_header(http::fixed_header("WWW-Authenticate", "Bearer"));
    }
    match request.method() {
        Method::Post => {}
        // 不提供服务端主动推送的事件流
        Method::Get => return plain(405, "method not allowed").with_header(http::fixed_header("Allow", "POST")),
        // 没有会话需要结束
        Method::Delete => return plain(200, ""),
        _ => return plain(405, "method not allowed"),
    }
    // 规范(2025-06-18 起):客户端在握手之后的请求里带 MCP-Protocol-Version;没有时按旧版本处理,
    // 带了不支持的版本回 400
    if let Some(v) = http::header(request, "MCP-Protocol-Version")
        && !VERSIONS.contains(&v.trim())
    {
        return plain(400, &format!("unsupported MCP-Protocol-Version: {}; supported: {}", v.trim(), VERSIONS.join(", ")));
    }
    let Ok(body) = http::read_body(request, MAX_BODY) else {
        return plain(413, "request too large");
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return http::json(400, &serde_json::json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"不是有效的 JSON"}}));
    };
    // 一条消息,或者一组消息
    let reply = match &message {
        Value::Array(list) => {
            let replies: Vec<Value> = list.iter().filter_map(|m| handle(host, m)).collect();
            (!replies.is_empty()).then_some(Value::Array(replies))
        }
        single => handle(host, single),
    };
    match reply {
        Some(v) => http::json(200, &v),
        // 只有通知:接受,没有正文
        None => plain(202, ""),
    }
}
