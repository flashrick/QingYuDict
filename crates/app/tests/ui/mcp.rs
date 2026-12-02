//! 第 8 阶段的"MCP 客户端":按 MCP 的可流式 HTTP 向测试实例的 MCP 地址发 JSON-RPC 请求。
//! 令牌从调试接口的状态里取(架构 7.5.3:调试接口的使用者本来就是可信的)。
//! 记下的请求和回复里令牌换成 `***`、图片只记尺寸。

use std::cell::{Cell, RefCell};
use std::time::Duration;

use serde_json::{Value, json};

use super::http::{self, Response};

pub const VERSION: &str = "2025-06-18";
const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Mcp {
    /// `127.0.0.1:端口`
    pub addr: String,
    pub port: u16,
    pub token: String,
    next_id: Cell<u64>,
    /// 请求和回复的记录(证据)
    pub log: RefCell<Vec<Value>>,
}

/// 工具调用的结果
#[derive(Debug, Clone)]
pub struct ToolResult {
    pub is_error: bool,
    pub content: Vec<Value>,
}

impl ToolResult {
    /// 所有文字段拼起来
    pub fn text(&self) -> String {
        self.content.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
    }
    /// 第一张图片的字节
    pub fn png(&self) -> Option<Vec<u8>> {
        let c = self.content.iter().find(|c| c["type"] == "image")?;
        decode_base64(c["data"].as_str()?)
    }
    /// 文字是 JSON 时解出来
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text()).unwrap_or(Value::Null)
    }
}

impl Mcp {
    /// 从调试接口的状态里取地址和令牌;MCP 没有运行时返回 `None`
    pub fn from_state(s: &Value) -> Option<Mcp> {
        let url = s["mcp"]["url"].as_str()?;
        let token = s["mcp"]["token"].as_str()?.to_string();
        let addr = url.trim_start_matches("http://").split('/').next()?.to_string();
        let port = addr.rsplit(':').next()?.parse().ok()?;
        Some(Mcp { addr, port, token, next_id: Cell::new(1), log: RefCell::new(Vec::new()) })
    }

    /// 发一个原始请求到 `/mcp`。`headers` 里不给 `Authorization` 时不带令牌。
    pub fn raw(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
        http::request_with(&self.addr, method, path, headers, Some(body), TIMEOUT).map_err(|e| format!("MCP {method} {path}: {e}"))
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// 带令牌和标准头发一条消息,返回(状态, 回复的 JSON)
    pub fn post(&self, msg: &Value, extra: &[(&str, &str)]) -> Result<(u16, Value, Response), String> {
        let auth = self.auth();
        let mut headers = vec![
            ("Authorization", auth.as_str()),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        headers.extend_from_slice(extra);
        let body = msg.to_string();
        let r = self.raw("POST", "/mcp", &headers, body.as_bytes())?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        self.record(msg, r.status, &v);
        Ok((r.status, v, r))
    }

    fn record(&self, msg: &Value, status: u16, reply: &Value) {
        let mut reply = reply.clone();
        // 图片只记尺寸
        if let Some(content) = reply.pointer_mut("/result/content").and_then(Value::as_array_mut) {
            for c in content {
                if c["type"] == "image" {
                    let n = c["data"].as_str().map_or(0, str::len);
                    c["data"] = json!(format!("<base64 {n} 字节>"));
                }
            }
        }
        let text = json!({"request": msg, "status": status, "reply": reply}).to_string().replace(&self.token, "***");
        self.log.borrow_mut().push(serde_json::from_str(&text).unwrap_or(Value::Null));
    }

    fn id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    /// 一条 JSON-RPC 请求,返回整条回复
    pub fn rpc(&self, method: &str, params: Value) -> Result<Value, String> {
        let msg = json!({"jsonrpc": "2.0", "id": self.id(), "method": method, "params": params});
        let (status, v, _) = self.post(&msg, &[("MCP-Protocol-Version", VERSION)])?;
        if status != 200 {
            return Err(format!("{method}: HTTP {status} {v}"));
        }
        Ok(v)
    }

    /// 握手:`initialize` + `notifications/initialized`,返回 `initialize` 的结果
    pub fn init(&self) -> Result<Value, String> {
        let msg = json!({"jsonrpc": "2.0", "id": self.id(), "method": "initialize", "params": {
            "protocolVersion": VERSION, "capabilities": {}, "clientInfo": {"name": "stage8-check", "version": "1"}
        }});
        let (status, v, _) = self.post(&msg, &[])?;
        if status != 200 {
            return Err(format!("initialize: HTTP {status}"));
        }
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let (status, _, r) = self.post(&note, &[("MCP-Protocol-Version", VERSION)])?;
        if status != 202 || !r.body.is_empty() {
            return Err(format!("notifications/initialized: HTTP {status},正文 {} 字节", r.body.len()));
        }
        Ok(v["result"].clone())
    }

    /// 调用一个工具。协议错误(`error`)返回 `Err`
    pub fn call(&self, tool: &str, args: Value) -> Result<ToolResult, String> {
        let v = self.rpc("tools/call", json!({"name": tool, "arguments": args}))?;
        if !v["error"].is_null() {
            return Err(format!("{tool}: 协议错误 {}", v["error"]));
        }
        Ok(ToolResult {
            is_error: v["result"]["isError"] == true,
            content: v["result"]["content"].as_array().cloned().unwrap_or_default(),
        })
    }

    /// 调用并要求成功,返回文字
    pub fn ok(&self, tool: &str, args: Value) -> Result<ToolResult, String> {
        let r = self.call(tool, args)?;
        if r.is_error { Err(format!("{tool} 被拒:{}", r.text())) } else { Ok(r) }
    }
}

pub fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        let mut n = 0u32;
        for (i, &b) in chunk.iter().enumerate() {
            n |= if b == b'=' { 0 } else { val(b)? } << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// PNG 的宽高(IHDR)
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}
