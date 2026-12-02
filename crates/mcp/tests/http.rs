//! 用真实的 HTTP 请求检查 MCP 服务:令牌、来源、方法、消息往返。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use mcp::{Content, Host, Server};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

struct Echo;
impl Host for Echo {
    fn call(&self, tool: &str, args: &Value) -> Result<Vec<Content>, String> {
        Ok(vec![Content::Text(format!("{tool} {args}"))])
    }
}

/// 发一个原始的 HTTP 请求,返回(状态码, 正文)。
fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    // 真实客户端的 Host 带端口;用例可以自己给一个 Host 来检查拒绝
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
    (status, body)
}

fn auth() -> (&'static str, String) {
    ("Authorization", format!("Bearer {TOKEN}"))
}

fn post(port: u16, msg: Value) -> (u16, Value) {
    let a = auth();
    let (status, body) = request(port, "POST", "/mcp", &[(a.0, &a.1), ("Content-Type", "application/json")], &msg.to_string());
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

#[test]
fn full_session() {
    // 端口 0:让系统挑一个空闲端口
    let server = Server::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();
    assert!(server.url().starts_with("http://127.0.0.1:"));

    let (status, r) = post(port, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}));
    assert_eq!((status, r["result"]["serverInfo"]["name"].as_str()), (200, Some("qingyu-dict")));

    // 通知:202,没有正文
    let a = auth();
    let (status, body) = request(port, "POST", "/mcp", &[(a.0, &a.1)], r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!((status, body.as_str()), (202, ""));

    let (_, r) = post(port, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 9);

    // MCP-Protocol-Version 头:支持的版本照常,不支持的 400
    let ping = r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#;
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("MCP-Protocol-Version", "2025-06-18")], ping).0, 200);
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("MCP-Protocol-Version", "1999-01-01")], ping).0, 400);

    let (_, r) = post(port, json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"set_theme","arguments":{"changes":{"name":"中文"}}}}));
    assert_eq!(r["result"]["content"][0]["text"], "set_theme {\"changes\":{\"name\":\"中文\"}}");

    // 一组消息:只回复其中的请求
    let (status, r) = post(port, json!([{"jsonrpc":"2.0","method":"notifications/x"},{"jsonrpc":"2.0","id":9,"method":"ping"}]));
    assert_eq!((status, r.as_array().map(Vec::len)), (200, Some(1)));
}

#[test]
fn rejects_what_it_should() {
    let server = Server::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let a = auth();

    // 没有令牌、令牌不对
    assert_eq!(request(port, "POST", "/mcp", &[], ping).0, 401);
    assert_eq!(request(port, "POST", "/mcp", &[("Authorization", "Bearer wrong-token-wrong-token-wrong-to")], ping).0, 401);
    assert_eq!(request(port, "POST", "/mcp", &[("Authorization", TOKEN)], ping).0, 401);
    // 令牌对,但请求来自外部网页
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("Origin", "https://evil.example")], ping).0, 403);
    // DNS 重绑定:Host 是别的名字或别的端口
    let evil = format!("evil.example:{port}");
    let other = format!("127.0.0.1:{}", port.wrapping_add(1));
    for host in ["evil.example", evil.as_str(), "127.0.0.1.evil.example", other.as_str()] {
        assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("Host", host)], ping).0, 403, "{host}");
    }
    for host in [format!("localhost:{port}"), format!("[::1]:{port}")] {
        assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("Host", &host)], ping).0, 200, "{host}");
    }
    // 本机网页可以
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1), ("Origin", "http://localhost:3000")], ping).0, 200);
    // 别的路径、别的方法
    assert_eq!(request(port, "POST", "/other", &[(a.0, &a.1)], ping).0, 404);
    assert_eq!(request(port, "GET", "/mcp", &[(a.0, &a.1)], "").0, 405);
    // 不是 JSON
    let (status, body) = request(port, "POST", "/mcp", &[(a.0, &a.1)], "{not json");
    assert_eq!(status, 400);
    assert!(body.contains("-32700"));
    // 正文过大
    let big = "x".repeat(1024 * 1024 + 10);
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1)], &big).0, 413);
}

#[test]
fn replaces_token_in_place() {
    let server = Server::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let new = "fedcba9876543210fedcba9876543210";
    server.set_token(new.into()).unwrap();
    assert_eq!(server.port(), port, "换令牌不换端口");
    let a = auth();
    assert_eq!(request(port, "POST", "/mcp", &[(a.0, &a.1)], ping).0, 401, "旧令牌失效");
    let b = format!("Bearer {new}");
    assert_eq!(request(port, "POST", "/mcp", &[("Authorization", &b)], ping).0, 200);
    assert!(server.set_token("short".into()).is_err());
}

#[test]
fn stops_when_dropped_and_checks_token_length() {
    let server = Server::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();
    drop(server);
    // tiny_http 的 Drop 只通知它的接收线程停下、不等它结束,监听的端口稍后才关。
    // 所以紧接着连可能还连得上(全部测试一起跑、机器忙时偶尔出现):等端口关掉,最多 2 秒
    let start = std::time::Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "服务停止后 2 秒端口 {port} 仍在监听");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(Server::start(0, "short".into(), Arc::new(Echo)).is_err());
}
