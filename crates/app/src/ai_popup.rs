//! AI 改句的弹框:原文、风格、结果,以及"应用"(替换原程序里选中的文字)和"复制"。
//!
//! 结果区(改好的句子标出改动、中文译文、为什么改,以及本地缓存)
//! 与主窗口的"分析"页共用 `ai_analysis`。
//!
//! 纯 gpui 界面,不用 WebView。每次按快捷键另开一个框;框失去激活(点了别处)、按 Esc、
//! 点关闭、应用之后都会关掉。

use std::sync::Arc;
use std::time::Duration;

use ::platform::screen;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::ai::{AiConfig, Style};

use crate::ai_analysis::{Analysis, AnalysisHost};

use crate::ai_correct::Wrap;
use crate::store::Store;
use crate::theme_ui::Look;
use crate::window::MainWindow;

/// 框的大小(逻辑像素)
pub(crate) const WIDTH: f32 = 560.;
pub(crate) const HEIGHT: f32 = 540.;

/// 一次弹框需要的东西
pub(crate) struct AiRequest {
    pub text: String,
    /// 选中的文字前后的空白和换行风格("应用"时加回去)
    pub wrap: Wrap,
    /// 选中文字所在的窗口(按快捷键时的前台窗口),"应用"时回到它
    pub source: isize,
    /// 没有可用的服务时为 `None`:框里显示"去设置"
    pub config: Option<AiConfig>,
    /// 服务的名字(出错的文字里用)
    pub provider_name: String,
    pub style: Style,
    pub at: (i32, i32),
    /// 不发请求、只显示这句说明(没拿到文字、没有字母、超过字数)
    pub notice: Option<String>,
    /// 几秒后自动关(没拿到文字、没有字母时)
    pub auto_close: bool,
}

/// 只显示说明的框过多久自动关
const AUTO_CLOSE: Duration = Duration::from_secs(4);

/// 调试接口能点的按钮
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AiOp {
    Style(Style),
    /// "重试"或"重新生成"(不用缓存)
    Retry,
    Copy,
    Apply,
    Close,
    OpenSettings,
    /// 鼠标停在 / 离开"应用"
    Hover(bool),
}

pub(crate) struct AiPopup {
    pub id: u64,
    pub hwnd: isize,
    /// 改句、译文、讲解(与分析页共用,见 `ai_analysis`)
    analysis: Analysis,
    wrap: Wrap,
    source: isize,
    look: Look,
    main: WeakEntity<MainWindow>,
    focus: FocusHandle,
    /// 激活过一次之后,失去激活才关
    was_active: bool,
    closing: bool,
    /// 只显示说明,不发请求
    notice_only: bool,
    /// 鼠标停在"应用""复制"上(马上显示快捷键)
    hover_apply: bool,
    hover_copy: bool,
    _activation: Option<Subscription>,
}

impl AnalysisHost for AiPopup {
    fn analysis(&mut self) -> &mut Analysis {
        &mut self.analysis
    }

    fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }
}

impl AiPopup {
    pub fn new(
        id: u64,
        req: &AiRequest,
        look: Look,
        store: Arc<Store>,
        main: WeakEntity<MainWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hwnd = crate::popup::hwnd_of(window);
        let activation = cx.observe_window_activation(window, |this: &mut Self, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
                // 激活后把焦点放回弹框,回车、Esc、Ctrl+C 才能收到
                window.focus(&this.focus, cx);
            } else if this.was_active && !this.closing {
                this.close(window, cx);
            }
        });
        let mut me = Self {
            id,
            hwnd,
            analysis: Analysis::new(store, req.style, online::ai::Depth::Quick),
            wrap: req.wrap.clone(),
            source: req.source,
            look,
            main,
            focus: cx.focus_handle(),
            was_active: false,
            closing: false,
            notice_only: req.notice.is_some(),
            hover_apply: false,
            hover_copy: false,
            _activation: Some(activation),
        };
        match req.notice.clone() {
            Some(message) => {
                me.analysis.notice(req.text.clone(), message);
                if req.auto_close {
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(AUTO_CLOSE).await;
                        let _ = this.update_in(cx, |this, window, cx| this.close(window, cx));
                    })
                    .detach();
                }
            }
            None => me.analysis.start(
                req.text.clone(),
                req.config.clone(),
                req.provider_name.clone(),
                cx,
            ),
        }
        me
    }
    /// 摆到鼠标旁边、显示、抢前台(放到下一轮,在 gpui 的更新之外做)
    pub fn present(&mut self, at: (i32, i32), window: &mut Window, cx: &mut Context<Self>) {
        let mon = screen::monitor_at(at.0, at.1);
        let (fw, fh) = screen::frame_extra(self.hwnd);
        let w = ((WIDTH * mon.scale).round() as i32 + fw).min(mon.work.right - mon.work.left);
        let h = ((HEIGHT * mon.scale).round() as i32 + fh).min(mon.work.bottom - mon.work.top);
        let p = screen::place_popup(at, (w, h), h, mon.work);
        let hwnd = self.hwnd;
        window.focus(&self.focus, cx);
        cx.spawn(async move |_, _| {
            screen::move_window(hwnd, p.x, p.y, p.w, p.h);
            if screen::window_rect(hwnd)
                .is_some_and(|r| (r.right - r.left, r.bottom - r.top) != (p.w, p.h))
            {
                screen::move_window(hwnd, p.x, p.y, p.w, p.h);
            }
            screen::show_window(hwnd, true);
            if crate::debug::log::activate_popups() {
                screen::activate(hwnd);
            }
        })
        .detach();
    }

    /// 调试状态
    pub fn state(&self) -> serde_json::Value {
        let mut v = self.analysis.state();
        v["id"] = serde_json::json!(self.id);
        v["hwnd"] = serde_json::json!(self.hwnd);
        v["notice_only"] = serde_json::json!(self.notice_only);
        v["can_apply"] = serde_json::json!(self.analysis.result_text().is_some());
        v["hover_apply"] = serde_json::json!(self.hover_apply);
        v
    }

    /// 调试接口的 `ai_popup_action`:与点对应的按钮相同
    pub fn debug_op(&mut self, op: AiOp, window: &mut Window, cx: &mut Context<Self>) {
        match op {
            AiOp::Style(s) => self.set_style(s, cx),
            AiOp::Retry => self.analysis.retry(cx),
            AiOp::Copy => {
                self.analysis.copy(cx);
            }
            AiOp::Apply => self.apply(window, cx),
            AiOp::Close => self.close(window, cx),
            AiOp::OpenSettings => self.open_settings(window, cx),
            AiOp::Hover(on) => {
                self.hover_apply = on;
                cx.notify();
            }
        }
    }

    fn set_style(&mut self, style: Style, cx: &mut Context<Self>) {
        if !self.notice_only {
            self.analysis.set_style(style, cx);
        }
    }

    /// "应用":关掉框,回到原来的窗口,把改好的句子粘贴进去替换选中的文字;之后换回原来的剪贴板
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.analysis.result_text() else {
            return;
        };
        let text = self.wrap.apply(&text);
        let source = self.source;
        if crate::debug::log::clipboard_is_memory() {
            // 测试中不碰系统剪贴板,也不向别的程序发按键
            crate::debug::log::write_clipboard(&text, cx);
        }
        if let Some(main) = self.main.upgrade() {
            let id = self.id;
            cx.spawn(async move |_, cx| {
                main.update(cx, |m, cx| m.ai_apply(id, source, text, cx));
            })
            .detach();
        }
        self.close(window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(main) = self.main.upgrade() {
            cx.spawn(async move |_, cx| {
                main.update(cx, |m, cx| {
                    m.open_settings(crate::settings_page::SettingsTab::Ai, cx)
                });
            })
            .detach();
        }
        self.close(window, cx);
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        let id = self.id;
        if let Some(main) = self.main.upgrade() {
            cx.spawn(async move |_, cx| {
                main.update(cx, |m, _| m.ai_popup_closed(id));
            })
            .detach();
        }
        window.remove_window();
    }
}


/// "应用"的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pasted {
    /// 发了 Ctrl+V
    Done,
    /// 剪贴板打不开,什么都没做
    ClipboardFailed,
    /// 原来的窗口没回到前台,或者按键没发出去:改好的句子留在剪贴板里,请用户手动粘贴
    LeftOnClipboard,
}

/// 回到原来的窗口并粘贴(在后台线程上做:中间要等几十毫秒)。
/// 剪贴板:先存下原来的内容 → 放进改好的句子 → Ctrl+V → 等对方读走 → 没被别人改过就换回原来的。
/// 原来的窗口没到前台、或按键发不出去时不粘贴,也不换回剪贴板:改好的句子留着给用户手动粘贴。
pub(crate) fn paste_into(source: isize, text: &str) -> Pasted {
    use ::platform::clipboard;
    // 等用户松开修饰键和回车(按回车"应用"时回车还按着;按着回车切回原程序,
    // 编辑器会收到回车的自动重复,或者把 Ctrl+V 当成 Ctrl+回车)
    const VK_RETURN: i32 = 0x0D;
    let t = std::time::Instant::now();
    while (::platform::hook::modifiers_down() || ::platform::hook::key_down(VK_RETURN))
        && t.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    let saved = clipboard::save_all().ok();
    if clipboard::write_text(text).is_err() {
        return Pasted::ClipboardFailed;
    }
    let ours = clipboard::sequence();
    if source != 0 {
        screen::activate(source);
    }
    // 等原来的窗口真的到前台
    let t = std::time::Instant::now();
    while source != 0 && !screen::is_foreground(source) && t.elapsed() < Duration::from_millis(500)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    // 原窗口没回到前台,或者是管理员程序(系统会静默拦下按键):不发 Ctrl+V,句子留在剪贴板里
    if source == 0 || !screen::is_foreground(source) || ::platform::elevate::window_above_us(source)
    {
        return Pasted::LeftOnClipboard;
    }
    // 编辑器(尤其 VS Code 这类 Electron 程序)回到前台后要一会儿才把焦点放回编辑区
    std::thread::sleep(Duration::from_millis(150));
    if ::platform::input::send_paste().is_err() {
        return Pasted::LeftOnClipboard;
    }
    // 对方处理粘贴要一点时间(有的编辑器是异步读剪贴板,换回得太早会贴进原来的内容);
    // 之后剪贴板还是我们放的内容才换回去(别人又复制了就不动)
    std::thread::sleep(Duration::from_millis(1500));
    if let Some(saved) = saved
        && clipboard::sequence() == ours
    {
        let _ = clipboard::restore(&saved);
    }
    Pasted::Done
}

/// 按钮外面包一层:鼠标停上去马上在按钮上方显示快捷键(不等系统提示的延时)
fn key_hint(look: &Look, id: &'static str, keys: &'static str, shown: bool) -> Stateful<Div> {
    div().id(id).relative().when(shown, |el| {
        el.child(
            div()
                .absolute()
                .bottom(px(38.))
                .right_0()
                .px_1p5()
                .py_0p5()
                .rounded(look.radius)
                .border_1()
                .border_color(look.shell_line)
                .bg(look.paper_bg)
                .text_sm()
                .whitespace_nowrap()
                .text_color(look.paper_text)
                .child(keys),
        )
    })
}

impl Render for AiPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let done = self.analysis.result_text().is_some();
        v_flex()
            .size_full()
            .bg(look.shell_bg)
            .text_color(look.shell_text)
            .font_family(look.font.clone())
            .border_1()
            .border_color(look.shell_line)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let m = &e.keystroke.modifiers;
                match e.keystroke.key.as_str() {
                    "escape" => this.close(window, cx),
                    "enter" if !m.control && !m.alt && !m.shift => this.apply(window, cx),
                    "c" if m.control && !m.alt && !m.shift => { this.analysis.copy(cx); },
                    _ => {}
                }
            }))
            // 顶栏:标题(拖动区)和关闭
            .child(
                h_flex()
                    .h(px(38.))
                    .flex_shrink_0()
                    .px_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .px_2()
                            .flex()
                            .items_center()
                            .window_control_area(WindowControlArea::Drag)
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("AI 改句 · {}", self.analysis.provider_name)),
                    )
                    .child(
                        Button::new("ai-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .id("ai-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .bg(look.paper_bg)
                    .p_3()
                    .gap_3()
                    .when(!self.analysis.text.is_empty(), |el| {
                        el.child(
                            div()
                                .text_base()
                                .text_color(look.paper_muted)
                                .child(self.analysis.text.clone()),
                        )
                    })
                    .when(!self.notice_only, |el| el.child(self.analysis.render_styles(cx)))
                    .child(self.analysis.render_result(&look, cx)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .border_t_1()
                    .border_color(look.shell_line)
                    .child(div().flex_1().text_sm().text_color(look.shell_muted).child(
                        if self.analysis.copied {
                            "已复制"
                        } else {
                            "回车:替换选中的文字 · Esc:关闭"
                        },
                    ))
                    .child(
                        key_hint(&look, "ai-copy-wrap", "Ctrl+C", self.hover_copy)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.hover_copy = *h;
                                cx.notify();
                            }))
                            .child(
                                Button::new("ai-copy")
                                    .label("复制")
                                    .disabled(!done)
                                    .on_click(cx.listener(|this, _, _, cx| { this.analysis.copy(cx); })),
                            ),
                    )
                    .child(
                        key_hint(&look, "ai-apply-wrap", "Enter", self.hover_apply)
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.hover_apply = *h;
                                cx.notify();
                            }))
                            .child(
                                Button::new("ai-apply")
                                    .primary()
                                    .label("应用")
                                    .disabled(!done)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.apply(window, cx)),
                                    ),
                            ),
                    ),
            )
    }
}
