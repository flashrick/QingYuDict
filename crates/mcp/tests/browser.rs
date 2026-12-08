//! 用真实的 HTTP 请求检查浏览器扩展接口(第 15 阶段 A-02):连接码、来源、Host、路径、方法、正文。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use mcp::browser::{ApiError, BrowserHost, BrowserServer, Op};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";

/// 回显操作名和正文;`word` 为 `busy` 时回 409
struct Echo;
impl BrowserHost for Echo {
    fn call(&self, op: Op, body: &Value) -> Result<Value, ApiError> {
        if body["word"] == "busy" {
            return Err(ApiError::new(409, "生词本还在读取"));
        }
        Ok(json!({"op": op.name(), "body": body}))
    }
}

fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    // 大正文:服务端可能读到上限就回复并关闭连接,写不完不算错
    let _ = s.write_all(body.as_bytes());
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, body) = out.split_once("\r\n\r\n").map(|(h, b)| (h.to_string(), b.to_string())).unwrap_or_default();
    (status, head, body)
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn call(port: u16, method: &str, path: &str, origin: Option<&str>, body: &str) -> (u16, Value) {
    let auth = bearer(TOKEN);
    let mut h = vec![("Authorization", auth.as_str()), ("Content-Type", "application/json")];
    if let Some(o) = origin {
        h.push(("Origin", o));
    }
    let (status, _, body) = request(port, method, path, &h, body);
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

#[test]
fn routes_and_bodies() {
    let server = BrowserServer::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();

    let (s, v) = call(port, "GET", "/api/status", Some(EXT), "");
    assert_eq!((s, v["op"].as_str()), (200, Some("status")));
    // 没有 Origin(命令行客户端)也行
    let (s, v) = call(port, "POST", "/api/match", None, r#"{"tokens":["went"]}"#);
    assert_eq!((s, v["op"].as_str(), v["body"]["tokens"][0].as_str()), (200, Some("match"), Some("went")));
    for op in Op::ALL {
        let method = if op == Op::Status { "GET" } else { "POST" };
        let (s, v) = call(port, method, op.path(), Some(EXT), "{}");
        assert_eq!((s, v["op"].as_str()), (200, Some(op.name())), "{}", op.path());
    }
    // 查询串不影响路径
    assert_eq!(call(port, "GET", "/api/status?x=1", Some(EXT), "").0, 200);
    // 执行者的错误原样回
    let (s, v) = call(port, "POST", "/api/vocab/add", Some(EXT), r#"{"word":"busy"}"#);
    assert_eq!((s, v["error"].as_str()), (409, Some("生词本还在读取")));
    // 回复不能被缓存,也不带 CORS 头
    let auth = bearer(TOKEN);
    let (_, head, _) = request(port, "GET", "/api/status", &[("Authorization", &auth), ("Origin", EXT)], "");
    let head = head.to_ascii_lowercase();
    assert!(head.contains("cache-control: no-store"), "{head}");
    assert!(!head.contains("access-control-allow-origin"), "{head}");
}

#[test]
fn rejects_what_it_should() {
    let server = BrowserServer::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();

    // 连接码
    assert_eq!(request(port, "GET", "/api/status", &[("Origin", EXT)], "").0, 401);
    let wrong = bearer("0123456789abcdef0123456789abcdee");
    assert_eq!(request(port, "GET", "/api/status", &[("Authorization", &wrong)], "").0, 401);
    // 网页的来源
    for origin in ["https://evil.example", "http://localhost:3000", "null", "chrome-extension://x.evil"] {
        assert_eq!(call(port, "GET", "/api/status", Some(origin), "").0, 403, "{origin}");
    }
    // DNS 重绑定
    let auth = bearer(TOKEN);
    let host = format!("evil.example:{port}");
    assert_eq!(request(port, "GET", "/api/status", &[("Authorization", &auth), ("Host", &host)], "").0, 403);
    // 路径、方法
    assert_eq!(call(port, "GET", "/mcp", Some(EXT), "").0, 404);
    assert_eq!(call(port, "GET", "/api/statusx", Some(EXT), "").0, 404);
    assert_eq!(call(port, "GET", "/api/match", Some(EXT), "").0, 405);
    assert_eq!(call(port, "POST", "/api/status", Some(EXT), "{}").0, 405);
    assert_eq!(call(port, "OPTIONS", "/api/match", Some(EXT), "").0, 405);
    // 正文
    assert_eq!(call(port, "POST", "/api/match", Some(EXT), "not json").0, 400);
    assert_eq!(call(port, "POST", "/api/match", Some(EXT), "[1,2]").0, 400);
    let big = format!(r#"{{"tokens":["{}"]}}"#, "a".repeat(1024 * 1024 + 10));
    assert_eq!(call(port, "POST", "/api/match", Some(EXT), &big).0, 413);
}

#[test]
fn replaces_token_and_stops() {
    let server = BrowserServer::start(0, TOKEN.into(), Arc::new(Echo)).unwrap();
    let port = server.port();
    let new = "fedcba9876543210fedcba9876543210".to_string();
    server.set_token(new.clone()).unwrap();
    assert_eq!(server.port(), port);
    assert_eq!(call(port, "GET", "/api/status", Some(EXT), "").0, 401);
    let auth = bearer(&new);
    assert_eq!(request(port, "GET", "/api/status", &[("Authorization", &auth)], "").0, 200);
    assert!(server.set_token("short".into()).is_err());
    assert!(BrowserServer::start(0, "short".into(), Arc::new(Echo)).is_err());

    drop(server);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "停止后端口应已释放");
}

/// `wait` 等到放行才回;等着的时候别的请求照常
struct Gate(std::sync::Mutex<bool>, std::sync::Condvar);
impl BrowserHost for Gate {
    fn call(&self, op: Op, _: &Value) -> Result<Value, ApiError> {
        if op == Op::Wait {
            let mut open = self.0.lock().unwrap();
            while !*open {
                open = self.1.wait(open).unwrap();
            }
        }
        Ok(json!({"op": op.name()}))
    }
}

#[test]
fn wait_does_not_block_others() {
    let gate = Arc::new(Gate(std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let server = BrowserServer::start(0, TOKEN.into(), gate.clone()).unwrap();
    let port = server.port();
    let waiting: Vec<_> = (0..2).map(|_| std::thread::spawn(move || call(port, "POST", "/api/wait", Some(EXT), "{}"))).collect();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let t = std::time::Instant::now();
    let (s, v) = call(port, "POST", "/api/lookup", Some(EXT), r#"{"text":"go"}"#);
    assert_eq!((s, v["op"].as_str()), (200, Some("lookup")));
    assert!(t.elapsed() < std::time::Duration::from_secs(1), "wait 挡住了别的请求:{:?}", t.elapsed());
    assert!(waiting.iter().all(|w| !w.is_finished()), "wait 应该还在等");
    // 等着的太多:回 429
    let more: Vec<_> = (0..mcp::browser::MAX_WAITERS).map(|_| std::thread::spawn(move || call(port, "POST", "/api/wait", Some(EXT), "{}"))).collect();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let finished: Vec<_> = more.into_iter().filter(|w| w.is_finished()).map(|w| w.join().unwrap().0).collect();
    assert_eq!(finished, [429, 429], "超过 {} 个的立刻回 429", mcp::browser::MAX_WAITERS);
    // 也要先过检查:没有连接码 401,不占名额
    assert_eq!(request(port, "POST", "/api/wait", &[], "{}").0, 401);
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for w in waiting {
        assert_eq!(w.join().unwrap().0, 200);
    }
}
