//! `dict` 自定义协议的路由。Windows 上实际地址为 `http://dict.localhost/<路径>`。
//!
//! | 路径 | 内容 |
//! |---|---|
//! | `/page/<查询>` | 结果页外壳 |
//! | `/entry/<查询>/<词典>` | 该词典本次的词条页 |
//! | `/res/<词典>/<路径>` | 该词典的资源(词典目录里的文件或 MDD) |
//! | `/theme.css` | 当前主题的样式变量 |
//! | `/style/<词典>/user.css` | 该词典的用户覆盖样式 |
//! | `/style/<词典>/<路径>` | 同 `/res/<词典>/<路径>`:覆盖样式里的相对地址解析到这里 |
//! | `/qy/fonts/<文件名>` | 打包的字体(Inter、Nunito) |
//! | `/qy/page.css`、`/qy/shell.js`、`/qy/entry.js` | 内置的外壳样式和脚本 |
//! | `/qy/keys.js` | 页面要转发给程序的快捷键表(第 10 阶段) |
//! | `/qy/online.css` | 在线词典词条的内置样式 |
//!
//! 本模块只做路由和组装回复,数据由 [`Provider`] 提供,便于单独测试。

/// 协议处理所需的数据来源,由界面层实现。
pub trait Provider: Send + Sync {
    fn page(&self, query: u64) -> Option<String>;
    fn entry(&self, query: u64, dict: usize) -> Option<String>;
    /// 读取该词典的资源(词典目录里的文件或 MDD);可能需要解压,应在后台线程调用。
    fn resource(&self, dict: usize, path: &str) -> Option<Vec<u8>>;
    fn theme_css(&self) -> String;
    /// 该词典的用户覆盖样式;没有时返回空字符串。
    fn user_style(&self, dict: usize) -> String;
    /// 页面要转发给程序的快捷键(gpui 写法,如 `ctrl-d`;第 10 阶段 K-09)。
    fn page_keys(&self) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub mime: &'static str,
    pub body: Vec<u8>,
    /// 是否允许 WebView 缓存(资源和内置文件可以,页面不可以)
    pub cacheable: bool,
}

impl Reply {
    fn ok(mime: &'static str, body: Vec<u8>, cacheable: bool) -> Self {
        Self { status: 200, mime, body, cacheable }
    }
    fn not_found() -> Self {
        Self { status: 404, mime: "text/plain; charset=utf-8", body: b"not found".to_vec(), cacheable: false }
    }
}

const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

/// 处理一个请求路径。查询串和 `#` 片段会被去掉(在解码之前,所以 `%3F` 仍是路径的一部分)。
pub fn route(p: &dyn Provider, path: &str) -> Reply {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = percent_decode(path);
    let mut parts = path.trim_start_matches('/').splitn(3, '/');
    let a = parts.next().unwrap_or("");
    let b = parts.next();
    let c = parts.next();
    match (a, b, c) {
        ("page", Some(q), None) => q
            .parse()
            .ok()
            .and_then(|q| p.page(q))
            .map_or_else(Reply::not_found, |h| Reply::ok(HTML, h.into_bytes(), false)),
        ("entry", Some(q), Some(d)) => match (q.parse(), d.parse()) {
            (Ok(q), Ok(d)) => p.entry(q, d).map_or_else(Reply::not_found, |h| Reply::ok(HTML, h.into_bytes(), false)),
            _ => Reply::not_found(),
        },
        ("res", Some(d), Some(res)) => match d.parse() {
            Ok(d) => p
                .resource(d, res)
                .map_or_else(Reply::not_found, |data| Reply::ok(mime_for(res), data, true)),
            Err(_) => Reply::not_found(),
        },
        ("theme.css", None, None) => Reply::ok(CSS, p.theme_css().into_bytes(), false),
        // 用户覆盖层:在词典自己的样式之后加载。没有覆盖时也返回 200 和空内容,页面不会报错。
        // 放在 `/style/<词典>/` 下,覆盖样式里的相对地址 `url(img/a.png)` 就解析到这本词典的资源
        ("style", Some(d), Some(rest)) => match d.parse::<usize>() {
            Ok(d) => {
                if rest == "user.css" {
                    Reply::ok(CSS, p.user_style(d).into_bytes(), false)
                } else if safe_path(rest) {
                    p.resource(d, rest).map_or_else(Reply::not_found, |data| Reply::ok(mime_for(rest), data, true))
                } else {
                    Reply::not_found()
                }
            }
            _ => Reply::not_found(),
        },
        ("qy", Some("fonts"), Some(name)) => crate::fonts::by_file(name)
            .map_or_else(Reply::not_found, |f| Reply::ok("font/ttf", f.data.to_vec(), true)),
        ("qy", Some("page.css"), None) => Reply::ok(CSS, crate::PAGE_CSS.as_bytes().to_vec(), true),
        // 当前的快捷键表,不缓存(改了之后新加载的页面要拿到新表)
        ("qy", Some("keys.js"), None) => {
            let keys: Vec<String> = p.page_keys().iter().map(|k| format!("\"{}\"", k.replace(['"', '\\'], ""))).collect();
            Reply::ok(JS, format!("window.QY_KEYS = [{}];", keys.join(",")).into_bytes(), false)
        }
        ("qy", Some("shell.js"), None) => Reply::ok(JS, crate::SHELL_JS.as_bytes().to_vec(), true),
        ("qy", Some("entry.js"), None) => Reply::ok(JS, crate::ENTRY_JS.as_bytes().to_vec(), true),
        ("qy", Some("online.css"), None) => Reply::ok(CSS, crate::ONLINE_CSS.as_bytes().to_vec(), true),
        _ => Reply::not_found(),
    }
}

/// 该路径是否需要读 MDD(可能较慢,应放到后台线程)。
pub fn is_resource(path: &str) -> bool {
    let path = path.trim_start_matches('/');
    path.starts_with("res/")
        || path.strip_prefix("style/").is_some_and(|rest| {
            rest.split_once('/').is_some_and(|(_, file)| !file.starts_with("user.css"))
        })
}

/// 覆盖样式引用的资源路径:不能有 `..` 段、反斜杠、盘符(解码之后判断)。
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && !path.starts_with('/')
        && path.split('/').all(|seg| seg != ".." && seg != ".")
}

pub fn mime_for(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "css" => CSS,
        "js" => JS,
        "html" | "htm" => HTML,
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "spx" => "audio/ogg",
        "m4a" => "audio/mp4",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// 解码 `%XX`(按 UTF-8)。
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        // 按字节取两位十六进制数。不能按字符串切片:`%` 后面跟着多字节字符时
        // 切片位置不在字符边界上,会 panic。
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct P;
    impl Provider for P {
        fn page(&self, q: u64) -> Option<String> {
            (q == 1).then(|| "page".into())
        }
        fn entry(&self, q: u64, d: usize) -> Option<String> {
            Some(format!("entry {q} {d}"))
        }
        fn resource(&self, d: usize, path: &str) -> Option<Vec<u8>> {
            (d == 0).then(|| path.as_bytes().to_vec())
        }
        fn theme_css(&self) -> String {
            ":root{}".into()
        }
        fn user_style(&self, d: usize) -> String {
            if d == 3 { ".x{}".into() } else { String::new() }
        }
    }

    #[test]
    fn routes() {
        assert_eq!(route(&P, "/page/1").body, b"page");
        assert_eq!(route(&P, "/page/2").status, 404);
        assert_eq!(route(&P, "/entry/3/4").body, b"entry 3 4");
        let r = route(&P, "/res/0/img/%E5%9B%BE.png");
        assert_eq!(r.mime, "image/png");
        assert_eq!(String::from_utf8(r.body).unwrap(), "img/图.png");
        assert_eq!(route(&P, "/res/1/x.css").status, 404);
        assert_eq!(route(&P, "/theme.css").mime, CSS);
        assert_eq!(route(&P, "/qy/entry.js").status, 200);
        assert_eq!(route(&P, "/style/3/user.css").body, b".x{}");
        assert_eq!((route(&P, "/style/4/user.css").status, route(&P, "/style/4/user.css").body.len()), (200, 0));
        assert_eq!(route(&P, "/style/x/user.css").status, 404);
        assert_eq!(route(&P, "/style/3.css").status, 404);
        let r = route(&P, "/style/0/img/a.png");
        assert_eq!((r.status, r.mime, r.body.as_slice()), (200, "image/png", b"img/a.png".as_slice()));
        for bad in ["/style/0/%2E%2E/4/user.css", "/style/0/../x", "/style/0/a%5Cb.png", "/style/0/c:/x", "/style/0//x"] {
            assert_eq!(route(&P, bad).status, 404, "{bad}");
        }
        assert!(is_resource("/style/0/img/a.png"));
        assert!(!is_resource("/style/0/user.css"));
        let f = route(&P, "/qy/fonts/Inter-Regular.ttf");
        assert_eq!((f.status, f.mime, f.cacheable), (200, "font/ttf", true));
        assert_eq!(f.body, crate::fonts::by_file("Inter-Regular.ttf").unwrap().data);
        assert_eq!(route(&P, "/qy/fonts/Arial.ttf").status, 404);
        assert_eq!(route(&P, "/nope").status, 404);
        assert!(is_resource("/res/0/a.css"));
    }
}
