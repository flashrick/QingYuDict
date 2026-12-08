//! 只监听本机地址的通用 HTTP 服务。MCP 服务和调试接口(架构文档 7.5)各起一个实例。
//!
//! 这里只放与协议无关的部分:
//! - 只绑定 `127.0.0.1`,局域网里的其他机器连不上;
//! - 令牌比较不提前返回([`authorized`]);
//! - 带 `Origin` 头的请求(来自浏览器里的网页)只接受本机来源([`origin_allowed`]),
//!   防止恶意网页借用户的浏览器访问本机服务;
//! - 带 `Host` 头的请求只接受本机名字加本服务的端口([`host_allowed`]),防 DNS 重绑定;
//! - 请求正文有大小上限([`read_body`]);
//! - 丢弃时停止监听并等服务线程结束。
//!
//! 检查的先后和出错时回什么,由各个服务自己决定(两者的错误格式不同)。

use std::io::{Cursor, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

pub use tiny_http::{Header, Method, Request, Response};

/// 回复的类型:正文都在内存里
pub type Reply = Response<Cursor<Vec<u8>>>;

/// 处理一个请求。在服务线程上调用,同一时刻只处理一个请求,可以阻塞。第二个参数是本服务监听的端口。
pub type Handler = dyn Fn(&mut Request, u16) -> Reply + Send + Sync + 'static;

/// 自己负责回复的处理函数:可以把请求交给别的线程,稍后再回(长时间等待的请求用)。
pub type OwnedHandler = dyn Fn(Request, u16) + Send + Sync + 'static;

/// 令牌的最短长度
pub const MIN_TOKEN_LEN: usize = 16;

/// 运行中的本机 HTTP 服务。丢弃时停止监听并等服务线程结束。
pub struct LoopbackServer {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LoopbackServer {
    /// 在 `127.0.0.1:<端口>` 上启动;端口为 0 时由系统分配。`name` 用于线程名和错误说明。
    pub fn start(name: &str, port: u16, handler: Arc<Handler>) -> Result<Self, String> {
        Self::start_owned(
            name,
            port,
            Arc::new(move |mut request: Request, port: u16| {
                let reply = handler(&mut request, port);
                let _ = request.respond(reply);
            }),
        )
    }

    /// 同 [`Self::start`],但处理函数拿走请求、自己回复。
    pub fn start_owned(name: &str, port: u16, handler: Arc<OwnedHandler>) -> Result<Self, String> {
        let http =
            tiny_http::Server::http(("127.0.0.1", port)).map_err(|e| format!("{name} 服务启动失败(端口 {port}): {e}"))?;
        let port = http.server_addr().to_ip().map_or(port, |a| a.port());
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name(format!("qy-{name}"))
            .spawn(move || {
                while !thread_stop.load(Ordering::Relaxed) {
                    // 带超时地等请求,这样能定期检查停止标记
                    match http.recv_timeout(Duration::from_millis(200)) {
                        Ok(Some(request)) => handler(request, port),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("启动 {name} 线程失败: {e}"))?;
        Ok(Self { port, stop, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 取一个请求头(名字不分大小写)
pub fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

/// 逐字节比较,耗时不随"前面有多少位相同"变化。
pub fn same_token(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 请求是否带了正确的 `Authorization: Bearer <令牌>`
pub fn authorized(request: &Request, token: &str) -> bool {
    header(request, "Authorization")
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|given| same_token(given.trim(), token))
}

/// `Origin` 是否来自本机。
pub fn local_origin(origin: &str) -> bool {
    let rest = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).unwrap_or(origin);
    let host = rest.split('/').next().unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, port)| if port.bytes().all(|b| b.is_ascii_digit()) { h } else { host });
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// 请求的来源是否可以接受:没有 `Origin` 头(命令行客户端)时不检查。
pub fn origin_allowed(request: &Request) -> bool {
    header(request, "Origin").is_none_or(local_origin)
}

/// `Host` 头是否指向本服务:只接受 `127.0.0.1:<端口>`、`localhost:<端口>`、`[::1]:<端口>`。
///
/// 防 DNS 重绑定:恶意网页把自己的域名解析到 127.0.0.1 后,浏览器发来的请求 `Host` 是它的域名。
/// `Origin` 已经拦了一道,这是第二道。没有 `Host` 头(HTTP/1.0 的命令行客户端)时不检查。
pub fn host_allowed(request: &Request, port: u16) -> bool {
    header(request, "Host").is_none_or(|h| local_host(h, port))
}

/// `Host` 头的值是否是本机名字加 `port`。
pub fn local_host(host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|name| host == format!("{name}:{port}"))
}

/// 正文超过上限
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLarge;

/// 读完正文;超过 `max` 字节时返回 [`TooLarge`]。
pub fn read_body(request: &mut Request, max: usize) -> Result<Vec<u8>, TooLarge> {
    if request.body_length().is_some_and(|n| n > max) {
        return Err(TooLarge);
    }
    let mut body = Vec::new();
    if request.as_reader().take(max as u64 + 1).read_to_end(&mut body).is_err() || body.len() > max {
        return Err(TooLarge);
    }
    Ok(body)
}

/// 纯文本回复
pub fn plain(status: u16, text: &str) -> Reply {
    Response::from_string(text).with_status_code(status)
}

/// JSON 回复
pub fn json(status: u16, value: &serde_json::Value) -> Reply {
    bytes(status, "application/json", value.to_string().into_bytes())
}

/// 任意类型的回复
pub fn bytes(status: u16, mime: &str, body: Vec<u8>) -> Reply {
    Response::from_data(body).with_status_code(status).with_header(fixed_header("Content-Type", mime))
}

/// 由程序里写死的名字和值组成的头。值里不能有换行。
pub fn fixed_header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("固定的头")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison() {
        assert!(same_token("abc123", "abc123"));
        assert!(!same_token("abc124", "abc123"));
        assert!(!same_token("abc12", "abc123"));
        assert!(!same_token("", "abc123"));
    }

    #[test]
    fn hosts() {
        for ok in ["127.0.0.1:4000", "localhost:4000", "[::1]:4000", "LOCALHOST:4000"] {
            assert!(local_host(ok, 4000), "{ok}");
        }
        for bad in ["evil.example:4000", "127.0.0.1.evil.example", "127.0.0.1.evil.example:4000", "127.0.0.1:4001", "127.0.0.1", "localhost", ""] {
            assert!(!local_host(bad, 4000), "{bad}");
        }
    }

    #[test]
    fn origins() {
        for ok in ["http://localhost", "http://localhost:3000", "http://127.0.0.1:8080", "https://localhost/x", "http://[::1]:5000"] {
            assert!(local_origin(ok), "{ok}");
        }
        for bad in [
            "https://evil.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.evil.example:80",
            "http://dict.localhost",
            "null",
            "",
        ] {
            assert!(!local_origin(bad), "{bad}");
        }
    }
}
