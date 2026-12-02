//! 第二次验证:Ctrl+C+C 检测、取词框(鼠标位置、置顶、失去激活即关闭)、
//! 多个 WebView 的启动耗时。不是正式代码,验证完可整体删除;
//! 可复用的部分已经放在 `crates/platform`。
//!
//! 用法:
//!   capture-spike              交互:在任意程序里选中文字,按住 Ctrl 连按两次 C
//!   capture-spike --prewarm    同上,但预先创建一个隐藏的取词框,触发时直接拿来用
//!   capture-spike --auto [--prewarm]
//!                              无人值守:注入一次 Ctrl 键确认钩子在工作,
//!                              然后模拟三次触发,记录耗时和窗口行为,约 10 秒后退出
//!
//! 所有事件写入当前目录的 `capture-spike.log`。

use std::borrow::Cow;
use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use gpui_webview::WebView;
// gpui_kit 也导出了一个叫 platform 的模块,这里要写 `::platform` 指明是我们自己的 crate
use ::platform::{ForegroundWatcher, KeyboardWatcher, Trigger, clipboard, screen};
use gpui_kit::prelude::FluentBuilder as _;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wry::WebViewBuilder;
use wry::http::{Request, Response, header::CONTENT_TYPE};

const POPUP_W: f32 = 380.;
const POPUP_H: f32 = 300.;
const INTERVAL_MS: u32 = 500;

fn log_file(line: &str) {
    eprintln!("{line}");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("capture-spike.log") {
        let _ = writeln!(f, "{line}");
    }
}

fn hwnd_of(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ---------------------------------------------------------------- 取词框

struct Popup {
    id: u64,
    hwnd: isize,
    text: Arc<Mutex<String>>,
    webview: Entity<WebView>,
    pinned: bool,
    /// 已经显示给用户(预创建的框在用上之前是隐藏的)
    shown: bool,
    control: WeakEntity<Control>,
}

impl Popup {
    fn new(id: u64, control: WeakEntity<Control>, loaded: async_channel::Sender<u64>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = Arc::new(Mutex::new(String::new()));
        let page_text = text.clone();
        let builder = WebViewBuilder::new()
            .with_custom_protocol("pop".into(), move |_id, _req: Request<Vec<u8>>| {
                let t = page_text.lock().unwrap().clone();
                let html = format!(
                    "<!doctype html><meta charset=utf-8><body style=\"font:15px 'Segoe UI','Microsoft YaHei UI';margin:14px\">\
                     <div style=\"color:#7b7f8a;font-size:12px\">选中的内容</div><p>{}</p>\
                     <script>window.addEventListener('load',()=>window.ipc.postMessage('loaded'))</script>",
                    escape(&t)
                );
                Response::builder()
                    .header(CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Cow::Owned(html.into_bytes()))
                    .unwrap()
            })
            .with_ipc_handler(move |_req: Request<String>| {
                let _ = loaded.try_send(id);
            })
            // WebView 创建时默认会抢焦点,连带把所在窗口激活;备用框是隐藏的,不能这样
            .with_focused(false)
            .with_url("pop://localhost/blank");
        let webview = cx.new(|cx| WebView::build(builder, window, cx).expect("创建 WebView 失败"));

        // gpui 的激活通知只用来记录、对照。实测它不可靠:同一程序的另一个窗口销毁时,
        // 仍在前台的窗口也会收到"未激活"。是否关闭改由系统的前台窗口变化事件决定
        // (见 Control::on_foreground)。
        cx.observe_window_activation(window, |this: &mut Popup, window, cx| {
            let active = window.is_window_active();
            let fg = screen::foreground_window();
            this.note(
                format!(
                    "取词框 #{} 激活状态 → {}(自己 {:#x},此刻前台窗口 {:#x})",
                    this.id,
                    if active { "激活" } else { "未激活" },
                    this.hwnd,
                    fg
                ),
                cx,
            );
        })
        .detach();

        Self { id, hwnd: hwnd_of(window), text, webview, pinned: false, shown: false, control }
    }

    fn note(&self, line: String, cx: &mut Context<Self>) {
        if let Some(c) = self.control.upgrade() {
            c.update(cx, |c, cx| c.log(line, cx));
        } else {
            log_file(&line);
        }
    }

    /// 放到鼠标位置并显示。
    fn present(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        *self.text.lock().unwrap() = text.to_string();
        let url = format!("http://pop.localhost/p{}", self.id);
        self.webview.update(cx, |w, _| w.load_url(&url));

        let cursor = screen::cursor_pos();
        let mon = screen::monitor_at(cursor.0, cursor.1);
        let size = ((POPUP_W * mon.scale) as i32, (POPUP_H * mon.scale) as i32);
        let p = screen::place_popup(cursor, size, size.1, mon.work);
        let (x, y) = (p.x, p.y);
        screen::move_window(self.hwnd, x, y, size.0, size.1);
        screen::show_window(self.hwnd, true);
        self.shown = true;
        window.activate_window();
        let accepted = screen::activate(self.hwnd);
        self.note(
            format!(
                "取词框 #{} 显示:鼠标 {:?},缩放 {:.2},位置 ({x},{y}),大小 {:?};系统{}前台请求",
                self.id,
                cursor,
                mon.scale,
                size,
                if accepted { "接受了" } else { "拒绝了" }
            ),
            cx,
        );
        cx.notify();
    }

    fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.pinned = pinned;
        screen::set_topmost(self.hwnd, pinned);
        self.note(format!("取词框 #{} {}", self.id, if pinned { "已固定(置顶)" } else { "取消固定" }), cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note(format!("取词框 #{} 关闭", self.id), cx);
        let id = self.id;
        if let Some(c) = self.control.upgrade() {
            c.update(cx, |c, _| c.popups.retain(|p| p.id != id));
        }
        window.remove_window();
    }
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text: String = self.text.lock().unwrap().chars().take(40).collect();
        v_flex()
            .size_full()
            .bg(rgb(0xF3F4F6))
            .border_1()
            .border_color(rgb(0xD0D3DA))
            .child(
                h_flex()
                    .h(px(34.))
                    .flex_shrink_0()
                    .px_2()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .text_sm()
                            .whitespace_nowrap()
                            // 拖动顶栏移动整个框
                            .window_control_area(WindowControlArea::Drag)
                            .child(format!("#{} {text}", self.id)),
                    )
                    .child(
                        Button::new("pin")
                            .small()
                            .when_else(self.pinned, |b| b.primary(), |b| b.ghost())
                            .label(if self.pinned { "已固定" } else { "固定" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let p = !this.pinned;
                                this.set_pinned(p, cx);
                            })),
                    )
                    .child(
                        Button::new("close")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(div().flex_1().child(self.webview.clone()))
    }
}

// ---------------------------------------------------------------- 控制窗口

struct PopupRef {
    id: u64,
    window: AnyWindowHandle,
    view: Entity<Popup>,
    /// 触发时刻,用来算"触发 → 页面加载完"的耗时
    triggered: Option<Instant>,
}

struct Control {
    lines: Vec<SharedString>,
    watcher: Option<KeyboardWatcher>,
    popups: Vec<PopupRef>,
    /// 预创建好、还没用上的取词框
    spare: Option<PopupRef>,
    prewarm: bool,
    next_id: u64,
    loaded_tx: async_channel::Sender<u64>,
}

impl Control {
    fn new(prewarm: bool, auto: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (trigger_tx, trigger_rx) = async_channel::unbounded::<(Trigger, Instant)>();
        let (loaded_tx, loaded_rx) = async_channel::unbounded::<u64>();

        let (fg_tx, fg_rx) = async_channel::unbounded::<isize>();
        // 钩子线程上的回调都只发消息,立即返回
        let watcher = KeyboardWatcher::start(INTERVAL_MS, move |t| {
            let _ = trigger_tx.try_send((t, Instant::now()));
        });
        // 前台窗口变化的订阅一直装到程序退出(验证程序,不必卸下)
        if let Ok(fg) = ForegroundWatcher::start(move |hwnd| {
            let _ = fg_tx.try_send(hwnd);
        }) {
            std::mem::forget(fg);
        }

        log_file(&format!("控制窗口句柄 {:#x}", hwnd_of(window)));
        let mut this = Self {
            lines: Vec::new(),
            watcher: None,
            popups: Vec::new(),
            spare: None,
            prewarm,
            next_id: 1,
            loaded_tx,
        };
        match watcher {
            Ok(w) => {
                this.watcher = Some(w);
                this.log(format!("键盘钩子已安装;两次 C 的间隔上限 {INTERVAL_MS} 毫秒;预创建:{}", if prewarm { "开" } else { "关" }), cx);
            }
            Err(e) => this.log(format!("!! {e}"), cx),
        }

        // Ctrl+C+C → 等剪贴板更新 → 读文本 → 弹框
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((trigger, t0)) = trigger_rx.recv().await {
                let read = cx
                    .background_spawn(async move {
                        let changed = clipboard::wait_for_change(trigger.clipboard_seq_before, Duration::from_millis(400));
                        (changed, clipboard::read_text().ok().flatten(), t0.elapsed())
                    })
                    .await;
                let _ = this.update_in(cx, |this, _, cx| {
                    let (changed, text, waited) = read;
                    this.log(
                        format!(
                            "Ctrl+C+C 触发;剪贴板{},等了 {:.0?};文本:{:?}",
                            if changed { "有更新" } else { "没有更新" },
                            waited,
                            text.as_deref().map(|t| t.chars().take(30).collect::<String>())
                        ),
                        cx,
                    );
                    match text {
                        Some(t) if changed && !t.trim().is_empty() => this.show_popup(t, t0, cx),
                        _ => this.log("没有复制到新的文字,不弹出取词框", cx),
                    }
                });
            }
        })
        .detach();

        // 前台窗口变了:关掉所有"已显示、未固定、且不是新前台窗口"的取词框
        cx.spawn(async move |this, cx| {
            while let Ok(hwnd) = fg_rx.recv().await {
                let _ = this.update(cx, |this, cx| this.on_foreground(hwnd, cx));
            }
        })
        .detach();

        // 页面加载完成的回报
        cx.spawn(async move |this, cx| {
            while let Ok(id) = loaded_rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    let line = this.popups.iter_mut().find(|p| p.id == id).and_then(|p| {
                        p.triggered.take().map(|t| format!("取词框 #{id} 内容加载完成:触发后 {:.0?}", t.elapsed()))
                    });
                    if let Some(line) = line {
                        this.log(line, cx);
                    }
                });
            }
        })
        .detach();

        if prewarm {
            this.prepare_spare(cx);
        }
        if auto {
            this.run_auto(window, cx);
        }
        this
    }

    fn log(&mut self, line: impl Into<String>, cx: &mut Context<Self>) {
        let line = line.into();
        log_file(&line);
        self.lines.push(line.into());
        if self.lines.len() > 200 {
            self.lines.remove(0);
        }
        cx.notify();
    }

    fn on_foreground(&mut self, foreground: isize, cx: &mut Context<Self>) {
        let targets: Vec<(AnyWindowHandle, Entity<Popup>)> = self
            .popups
            .iter()
            .filter(|p| {
                let v = p.view.read(cx);
                v.shown && !v.pinned && v.hwnd != foreground
            })
            .map(|p| (p.window, p.view.clone()))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.log(format!("前台窗口变为 {foreground:#x},关闭 {} 个未固定的取词框", targets.len()), cx);
        for (window, view) in targets {
            cx.spawn(async move |_, cx| {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.close(window, cx)));
            })
            .detach();
        }
    }

    /// 创建一个隐藏的取词框。
    fn create_popup(&mut self, cx: &mut Context<Self>) -> Option<PopupRef> {
        let id = self.next_id;
        self.next_id += 1;
        let t = Instant::now();
        let control = cx.weak_entity();
        let loaded = self.loaded_tx.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(POPUP_W), px(POPUP_H))))),
            titlebar: None,
            // 创建时不要抢焦点:否则新建隐藏的备用框会让正在显示的框"失去激活"而自己关掉
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let mut view = None;
        let window = cx.open_window(options, |window, cx| {
            let v = cx.new(|cx| Popup::new(id, control, loaded, window, cx));
            view = Some(v.clone());
            cx.new(|cx| gpui_kit::base::Root::new(v, window, cx))
        });
        match (window, view) {
            (Ok(w), Some(view)) => {
                self.log(format!("取词框 #{id} 创建完成(隐藏),耗时 {:.0?}", t.elapsed()), cx);
                Some(PopupRef { id, window: w.into(), view, triggered: None })
            }
            (Err(e), _) => {
                self.log(format!("!! 创建取词框失败: {e}"), cx);
                None
            }
            _ => None,
        }
    }

    fn prepare_spare(&mut self, cx: &mut Context<Self>) {
        if self.spare.is_none() {
            self.spare = self.create_popup(cx);
        }
    }

    fn show_popup(&mut self, text: String, t0: Instant, cx: &mut Context<Self>) {
        let (popup, how) = match self.spare.take() {
            Some(p) => (Some(p), "预创建"),
            None => (self.create_popup(cx), "现场创建"),
        };
        let Some(mut popup) = popup else { return };
        popup.triggered = Some(t0);
        let (window, view, id) = (popup.window, popup.view.clone(), popup.id);
        self.popups.push(popup);
        // 窗口刚创建时不能在同一次更新里再借用它,放到下一轮
        cx.spawn(async move |this, cx| {
            let _ = cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.present(&text, window, cx)));
            let _ = this.update(cx, |this, cx| {
                this.log(format!("取词框 #{id} 已显示({how}):触发后 {:.0?}", t0.elapsed()), cx);
                // 用掉一个之后,稍后在后台补建下一个
                if this.prewarm {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(400)).await;
                        let _ = this.update(cx, |this, cx| this.prepare_spare(cx));
                    })
                    .detach();
                }
            });
        })
        .detach();
    }

    /// 无人值守的检查流程。
    fn run_auto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let wait = async |ms: u64, cx: &mut AsyncWindowContext| cx.background_executor().timer(Duration::from_millis(ms)).await;

            // 1. 注入一次 Ctrl 键(按下再松开,对任何程序都没有作用),确认钩子收得到事件
            wait(1200, cx).await;
            let before = this.update(cx, |t, _| t.watcher.as_ref().map_or(0, |w| w.events_seen())).unwrap_or(0);
            inject_ctrl_tap();
            wait(300, cx).await;
            let _ = this.update(cx, |t, cx| {
                let after = t.watcher.as_ref().map_or(0, |w| w.events_seen());
                t.log(format!("[自测] 注入一次 Ctrl 键:钩子收到 {} 个事件(应为 2)", after - before), cx);
            });

            // 2. 模拟三次触发(跳过剪贴板)
            for (i, text) in ["went", "The quick brown fox jumps over the lazy dog", "第三个取词框"].into_iter().enumerate() {
                wait(1500, cx).await;
                let _ = this.update(cx, |t, cx| {
                    t.log(format!("[自测] 模拟第 {} 次触发", i + 1), cx);
                    t.show_popup(text.to_string(), Instant::now(), cx);
                });
                wait(900, cx).await;
                let last = this
                    .update(cx, |t, cx| {
                        let open: Vec<String> = t
                            .popups
                            .iter()
                            .map(|p| {
                                let v = p.view.read(cx);
                                format!(
                                    "#{}{}{}",
                                    p.id,
                                    if v.pinned { "(已固定)" } else { "" },
                                    if screen::is_foreground(v.hwnd) { "(前台)" } else { "" }
                                )
                            })
                            .collect();
                        t.log(format!("[自测] 现在打开的取词框:{}", open.join(" ")), cx);
                        t.popups.last().map(|p| p.view.clone())
                    })
                    .ok()
                    .flatten();
                // 第二个框固定住,看第三个出现时它还在不在。
                // 要在控制窗口的更新之外做:固定时取词框会回头写控制窗口的日志。
                if i == 1 && let Some(view) = last {
                    view.update(cx, |p, cx| p.set_pinned(true, cx));
                }
            }
            wait(1500, cx).await;
            let _ = this.update(cx, |t, cx| {
                let n = t.watcher.as_ref().map_or(0, |w| w.triggers());
                t.log(format!("[自测] 结束;真实的 Ctrl+C+C 触发次数 {n}"), cx);
            });
            wait(1500, cx).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}

impl Render for Control {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tail = self.lines.iter().rev().take(18).rev().cloned().collect::<Vec<_>>();
        v_flex()
            .size_full()
            .p_3()
            .gap_1()
            .bg(rgb(0xFFFFFF))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Ctrl+C+C 验证:在任意程序里选中文字,按住 Ctrl 连按两次 C"))
            .children(tail.into_iter().map(|l| div().text_xs().child(l)))
    }
}

/// 注入一次 Ctrl 键的按下和松开。
fn inject_ctrl_tap() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL,
    };
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_CONTROL, dwFlags: flags, ..Default::default() } },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: 传入长度正确的 INPUT 数组。
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let prewarm = args.iter().any(|a| a == "--prewarm");
    let auto = args.iter().any(|a| a == "--auto");
    log_file(&format!("==== 启动 prewarm={prewarm} auto={auto}"));

    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets::new(""));
    app.run(move |cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(760.), px(420.)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Control::new(prewarm, auto, window, cx)))
            .expect("打开窗口失败");
        cx.activate(true);
    });
}
