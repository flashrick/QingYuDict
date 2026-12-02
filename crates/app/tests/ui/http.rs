//! 极简 HTTP 客户端:只对我们自己的调试接口用(`127.0.0.1`,`Connection: close`)。

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// 发一个请求。`addr` 是 `127.0.0.1:端口`,`path` 以 `/` 开头。
pub fn request(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<Response> {
    let auth = token.map(|t| format!("Bearer {t}"));
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if let Some(a) = &auth {
        headers.push(("Authorization", a));
    }
    if method != "GET" {
        headers.push(("Content-Type", "application/json"));
    }
    request_with(addr, method, path, &headers, body, timeout)
}

/// 发一个请求,头由调用方给出。没给 `Host` 时用 `addr`;有正文或不是 GET 时加 `Content-Length`。
pub fn request_with(
    addr: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<Response> {
    let mut s = TcpStream::connect(addr)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        head.push_str(&format!("Host: {addr}\r\n"));
    }
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    let body = body.unwrap_or_default();
    if method != "GET" || !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw)?;
    parse(&raw)
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn parse(raw: &[u8]) -> io::Result<Response> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| bad("回复没有头部结束标记"))?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad("头部不是 UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| bad("状态行不对"))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let rest = &raw[split + 4..];
    let chunked = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.eq_ignore_ascii_case("chunked"));
    let body = if chunked { dechunk(rest)? } else { rest.to_vec() };
    Ok(Response { status, headers, body })
}

fn dechunk(mut rest: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(|| bad("分块长度行不完整"))?;
        let len_text = std::str::from_utf8(&rest[..end]).map_err(|_| bad("分块长度不是文字"))?;
        let len = usize::from_str_radix(len_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| bad("分块长度不对"))?;
        rest = &rest[end + 2..];
        if len == 0 {
            return Ok(out);
        }
        if rest.len() < len + 2 {
            return Err(bad("分块不完整"));
        }
        out.extend_from_slice(&rest[..len]);
        rest = &rest[len + 2..];
    }
}

#[test]
fn parses_responses() {
    let r = parse(b"HTTP/1.1 200 OK\r\nX-Width: 3\r\n\r\n{}").unwrap();
    assert_eq!((r.status, r.header("x-width"), r.body.as_slice()), (200, Some("3"), &b"{}"[..]));
    let r = parse(b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n").unwrap();
    assert_eq!((r.status, r.body.as_slice()), (404, &b"abc"[..]));
}
