//! 最小验证:gpui 窗口 + 嵌入 WebView2 + 自定义协议 + 双向通信。
//!
//! 验证点:
//! 1. gpui 窗口里能嵌入 WebView2,并随布局定位。
//! 2. `dict://` 自定义协议能由 Rust 提供词条 HTML 及其引用的 CSS、图片(模拟 MDD 资源)。
//! 3. 页面 → Rust:页面通过 IPC 上报加载结果、上报 `entry://` 链接点击。
//! 4. Rust → 页面:gpui 输入框回车、以及收到 IPC 后,由 Rust 驱动 WebView 跳转。
//!
//! 所有事件写入当前目录的 `spike.log`,便于无人值守地检查结果。

use std::borrow::Cow;
use std::io::Write as _;

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;
use gpui_webview::WebView;
use wry::WebViewBuilder;
use wry::http::{Request, Response, header::CONTENT_TYPE};

fn log_line(line: &str) {
    eprintln!("{line}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("spike.log")
    {
        let _ = writeln!(file, "{line}");
    }
}

const STYLE_CSS: &str = "
body { font-family: 'Segoe UI', 'Microsoft YaHei', sans-serif; margin: 24px; }
h1 { color: rgb(200, 30, 60); }
.def { font-size: 16px; line-height: 1.7; }
a { color: rgb(20, 90, 200); }
";

const PIC_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40">
<rect width="120" height="40" rx="6" fill="#2a7"/>
<text x="60" y="26" font-size="16" text-anchor="middle" fill="#fff">MDD 资源</text></svg>"##;

fn entry_html(word: &str) -> String {
    let other = if word == "hello" { "world" } else { "hello" };
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8">
<link rel="stylesheet" href="/res/style.css">
</head><body>
<h1>{word}</h1>
<div class="def">这是词条 <b>{word}</b> 的释义,由 Rust 通过 dict:// 协议提供。</div>
<p><img src="/res/pic.svg" alt="pic"></p>
<p>参见:<a href="entry://{other}">{other}</a></p>
<script>
document.addEventListener('click', function (e) {{
  var a = e.target.closest('a[href^="entry://"]');
  if (a) {{
    e.preventDefault();
    window.ipc.postMessage('lookup:' + a.getAttribute('href').slice(8));
  }}
}});
window.addEventListener('load', function () {{
  var img = document.querySelector('img');
  var color = getComputedStyle(document.querySelector('h1')).color;
  window.ipc.postMessage('loaded:{word}|css=' + color + '|img=' + img.naturalWidth + '|url=' + location.href);
}});
</script>
</body></html>"#
    )
}

fn serve(request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path().to_string();
    log_line(&format!("[协议] 请求 {}", request.uri()));

    let (status, mime, body): (u16, &str, Vec<u8>) = if let Some(word) = path.strip_prefix("/entry/")
    {
        (200, "text/html; charset=utf-8", entry_html(word).into_bytes())
    } else if path == "/res/style.css" {
        (200, "text/css; charset=utf-8", STYLE_CSS.as_bytes().to_vec())
    } else if path == "/res/pic.svg" {
        (200, "image/svg+xml", PIC_SVG.as_bytes().to_vec())
    } else {
        (404, "text/plain; charset=utf-8", b"not found".to_vec())
    };

    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, mime)
        .body(Cow::Owned(body))
        .expect("build response")
}

struct Spike {
    input: Entity<InputState>,
    webview: Entity<WebView>,
    status: SharedString,
    auto_navigated: bool,
    _subscriptions: Vec<Subscription>,
}

impl Spike {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded::<String>();

        let builder = WebViewBuilder::new()
            .with_custom_protocol("dict".into(), |_id, request| serve(request))
            .with_ipc_handler(move |request: Request<String>| {
                let _ = tx.try_send(request.body().clone());
            })
            .with_url("dict://localhost/entry/hello");

        let webview = cx.new(|cx| WebView::build(builder, window, cx).expect("创建 WebView 失败"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("输入单词后回车"));

        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let word = state.read(cx).value();
                    this.lookup(&word, "输入框回车", cx);
                }
            },
        );

        // 页面发来的 IPC 消息经通道回到 gpui 的实体上处理。
        cx.spawn(async move |this, cx| {
            while let Ok(message) = rx.recv().await {
                if this
                    .update(cx, |this, cx| this.on_ipc(message, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        Self {
            input,
            webview,
            status: "启动中".into(),
            auto_navigated: false,
            _subscriptions: vec![subscription],
        }
    }

    fn on_ipc(&mut self, message: String, cx: &mut Context<Self>) {
        log_line(&format!("[IPC] 页面→Rust: {message}"));
        self.status = message.clone().into();

        if let Some(word) = message.strip_prefix("lookup:") {
            self.lookup(word, "页面链接点击", cx);
        } else if message.starts_with("loaded:hello") && !self.auto_navigated {
            // 自检:首个词条加载完后,由 Rust 主动驱动一次跳转。
            self.auto_navigated = true;
            self.lookup("world", "Rust 自动跳转", cx);
        }
        cx.notify();
    }

    fn lookup(&mut self, word: &str, source: &str, cx: &mut Context<Self>) {
        let word = word.trim();
        if word.is_empty() {
            return;
        }
        log_line(&format!("[跳转] Rust→页面 ({source}): {word}"));
        // Windows 上 WebView2 把自定义协议映射为 http://<协议名>.localhost/;
        // 初始 URL 会自动改写,但 load_url 不会,所以这里要直接用映射后的形式。
        let url = format!("http://dict.localhost/entry/{word}");
        self.webview.update(cx, |webview, _| webview.load_url(&url));
        cx.notify();
    }
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .p_2()
                    .child(div().flex_1().child(Input::new(&self.input)))
                    .child(Button::new("hello").label("查 hello").on_click(cx.listener(
                        |this, _, _, cx| this.lookup("hello", "gpui 按钮", cx),
                    ))),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_sm()
                    .child(format!("最近一条页面消息:{}", self.status)),
            )
            .child(div().flex_1().child(self.webview.clone()))
    }
}

fn main() {
    let _ = std::fs::remove_file("spike.log");
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(900.), px(640.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Spike::new(window, cx))
        })
        .expect("打开窗口失败");
        cx.activate(true);
    });
}
