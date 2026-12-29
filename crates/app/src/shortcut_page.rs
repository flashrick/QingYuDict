//! 快捷键在主窗口里的一端(第 10 阶段 D5):按键派发、页面转发、设置页上半页的"程序内的快捷键"。
//!
//! 快捷键表本身(规则、冲突、读写设置)在 `shortcuts.rs`。

use std::cell::RefCell;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shortcuts::{ACTIONS, Act, Combo, SetError, Shortcuts};
use crate::window::{MainWindow, View};

thread_local! {
    /// 当前的快捷键表,给取词框用(界面线程上只有一份;主窗口改动时更新)
    static CURRENT: RefCell<Shortcuts> = RefCell::new(Shortcuts::default());
}

/// 星标提示里写的快捷键,如 `(Ctrl+D)`;没设时为空
pub(crate) fn star_key_hint() -> String {
    CURRENT.with(|s| s.borrow().get(Act::ToggleStar)[0].as_ref().map(|c| format!("({})", c.display())).unwrap_or_default())
}

/// 这个组合是不是"加入 / 移出生词本"(取词框里的星标,沿用 2026-11-19 修复轮的 Ctrl+D)
pub(crate) fn is_toggle_star(c: &Combo) -> bool {
    CURRENT.with(|s| s.borrow().app_action(c) == Some(Act::ToggleStar))
}

/// 设置页上的录制、出错、冲突、确认
#[derive(Default)]
pub(crate) struct ShortcutUi {
    /// 正在录制的格子
    pub recording: Option<(Act, usize)>,
    /// 不合规的说明,显示在这一行下面
    pub error: Option<(Act, usize, String)>,
    /// 冲突:要设的格子、组合、现在占着它的动作
    pub conflict: Option<(Act, usize, Combo, Act)>,
    /// "全部恢复默认"的确认行
    pub confirming_all: bool,
    /// 读设置文件时有误的说明(A-24)
    pub notice: Option<String>,
    /// 最近一次改动到新组合生效的耗时(T-05)
    pub rebind_us: Option<f64>,
}

impl MainWindow {
    /// 启动时从设置读入快捷键表
    pub(crate) fn init_shortcuts(&mut self) {
        let (table, bad) = Shortcuts::from_settings(&self.settings.shortcuts);
        self.shortcut_ui.notice = crate::shortcuts::notice(&bad);
        if let Some(n) = &self.shortcut_ui.notice {
            self.settings_info.notices.push(n.clone());
        }
        self.shortcuts = table;
        self.publish_shortcuts();
    }

    /// 表改了之后:取词框、页面脚本、调试状态都用新表
    fn publish_shortcuts(&mut self) {
        let t = std::time::Instant::now();
        CURRENT.with(|s| *s.borrow_mut() = self.shortcuts.clone());
        self.store.set_page_keys(self.shortcuts.page_keys());
        self.shortcut_ui.rebind_us = Some(t.elapsed().as_secs_f64() * 1e6);
    }

    /// 主窗口按键的捕获阶段:录制快捷键,或按表派发
    pub(crate) fn on_key_capture(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let Some(combo) = Combo::from_parts(m.control, m.alt, m.shift, m.platform, &e.keystroke.key) else {
            return;
        };
        if let Some((act, slot)) = self.shortcut_ui.recording {
            cx.stop_propagation();
            let plain = !combo.ctrl && !combo.alt && !combo.shift && !combo.win;
            match combo.key.as_str() {
                "escape" if plain => {
                    self.shortcut_ui.recording = None;
                    cx.notify();
                }
                "backspace" | "delete" if plain => {
                    let _ = self.set_shortcut(act, slot, None, false, cx);
                }
                _ => {
                    let _ = self.set_shortcut(act, slot, Some(combo), false, cx);
                }
            }
            return;
        }
        if let Some(act) = self.shortcuts.app_action(&combo) {
            cx.stop_propagation();
            self.run_shortcut(act, window, cx);
        }
    }

    /// 页面转发来的按键(K-09)
    pub(crate) fn on_page_key(&mut self, keys: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcut_ui.recording.is_some() {
            return;
        }
        if let Some(act) = Combo::parse(keys).ok().and_then(|c| self.shortcuts.app_action(&c)) {
            self.run_shortcut(act, window, cx);
        }
    }

    pub(crate) fn run_shortcut(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sidebar::SideView;
        match act {
            Act::FocusSearch => {
                if self.view != View::Lookup {
                    self.set_view(View::Lookup, window, cx);
                }
                self.focus_search(window, cx)
            }
            Act::ToggleTranslate => self.toggle_translate(window, cx),
            // 翻译页的星标收藏句子;其余的页上没有作用
            Act::ToggleStar if self.view == View::Translate => {
                let _ = self.translate_star(!self.translate_star_state().is_some_and(|s| s.on), cx);
            }
            // 查词页以外:后退、前进、星标没有作用;侧栏的三个视图回查词页再切过去(第 12 阶段 D12、D16)
            Act::GoBack | Act::GoForward | Act::ToggleStar if self.view.on_rail() && self.view != View::Lookup => {}
            Act::ShowCandidates | Act::ShowHistory | Act::ShowVocab if self.view.on_rail() && self.view != View::Lookup => {
                self.set_view(View::Lookup, window, cx);
                let side = match act {
                    Act::ShowCandidates => SideView::Candidates,
                    Act::ShowHistory => SideView::History,
                    _ => SideView::Vocab,
                };
                self.set_side_view(side, cx);
            }
            Act::GoBack => self.go(-1, window, cx),
            Act::GoForward => self.go(1, window, cx),
            Act::ShowCandidates => self.set_side_view(SideView::Candidates, cx),
            Act::ShowHistory => self.set_side_view(SideView::History, cx),
            Act::ShowVocab => self.set_side_view(SideView::Vocab, cx),
            Act::OpenVocabPage => self.open_vocab_page(window, cx),
            Act::ToggleStar => {
                let _ = self.toggle_star(cx);
            }
            Act::CaptureHotkey | Act::AiCorrect => {}
        }
    }

    /// 改一格(设置页、调试接口共用)。成功时保存;不合规、冲突时记下说明,表不变。
    pub(crate) fn set_shortcut(
        &mut self,
        act: Act,
        slot: usize,
        keys: Option<Combo>,
        replace: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), SetError> {
        self.shortcut_ui.recording = None;
        self.shortcut_ui.error = None;
        self.shortcut_ui.conflict = None;
        let before = self.shortcuts.clone();
        let r = self.shortcuts.set(act, slot, keys.clone(), replace);
        // 取词组合键、AI 改句:系统注册失败(被别的程序占用)时不保存(K-07)
        let applied = match act {
            Act::CaptureHotkey => Some(self.apply_hotkey(cx)),
            Act::AiCorrect => Some(self.apply_ai_hotkey(cx)),
            _ => None,
        };
        if r.is_ok()
            && let Some(Err(e)) = applied
        {
            self.shortcuts = before;
            let _ = self.apply_hotkey(cx);
            let _ = self.apply_ai_hotkey(cx);
            self.select.hotkey_error = None;
            self.ai.hotkey_error = None;
            self.shortcut_ui.error = Some((act, slot, e.clone()));
            cx.notify();
            return Err(SetError::Invalid(e));
        }
        match &r {
            Ok(()) => self.shortcuts_changed(cx),
            Err(SetError::Invalid(m)) => self.shortcut_ui.error = Some((act, slot, m.clone())),
            Err(SetError::Conflict { act: other, .. }) => {
                if let Some(c) = keys {
                    self.shortcut_ui.conflict = Some((act, slot, c, *other));
                }
            }
        }
        cx.notify();
        r
    }

    pub(crate) fn reset_shortcut(&mut self, act: Act, cx: &mut Context<Self>) {
        self.shortcut_ui = ShortcutUi { notice: self.shortcut_ui.notice.take(), ..Default::default() };
        self.shortcuts.reset(act);
        self.shortcuts_changed(cx);
    }

    pub(crate) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcut_ui = ShortcutUi { notice: self.shortcut_ui.notice.take(), ..Default::default() };
        self.shortcuts.reset_all();
        self.shortcuts_changed(cx);
    }

    fn shortcuts_changed(&mut self, cx: &mut Context<Self>) {
        self.settings.shortcuts = self.shortcuts.to_settings();
        self.publish_shortcuts();
        self.apply_page_keys(cx);
        if let Err(e) = self.apply_hotkey(cx) {
            self.set_status(format!("取词组合键没有生效:{e}"), cx);
        }
        if let Err(e) = self.apply_ai_hotkey(cx) {
            self.set_status(format!("AI 改句的组合键没有生效:{e}"), cx);
        }
        self.save_settings(cx);
        cx.notify();
    }

    /// 已经加载了的页面马上换成新表(主窗口和取词框);之后加载的页面从 `/qy/keys.js` 拿
    fn apply_page_keys(&self, cx: &mut Context<Self>) {
        let keys = self.shortcuts.page_keys();
        let js = format!(
            "window.QY_KEYS = {}",
            serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into())
        );
        let _ = self.webview.read(cx).raw().evaluate_script(&js);
        for p in &self.popups {
            p.view.read(cx).eval(&js, cx);
        }
    }

    pub(crate) fn start_recording(&mut self, act: Act, slot: usize, cx: &mut Context<Self>) {
        self.shortcut_ui.recording = Some((act, slot));
        self.shortcut_ui.error = None;
        self.shortcut_ui.conflict = None;
        cx.notify();
    }

    // ---------------- 设置页上半页 ----------------

    /// 一格"键帽"
    fn keycap(&self, act: Act, slot: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let recording = self.shortcut_ui.recording == Some((act, slot));
        let combo = self.shortcuts.get(act)[slot].clone();
        let label = if recording {
            "按下新的组合键…".to_string()
        } else {
            combo.as_ref().map_or("未设置".to_string(), Combo::display)
        };
        let id = act as usize * 2 + slot;
        div()
            .id(("keycap", id))
            .min_w(px(112.))
            .h(px(28.))
            .px_2()
            .flex()
            .items_center()
            .justify_center()
            .rounded(look.radius)
            .border(px(if recording { 2. } else { 1. }))
            .border_color(if recording { look.accent } else { look.paper_line })
            .bg(look.paper_bg)
            .text_sm()
            .text_color(if combo.is_some() || recording { look.paper_text } else { look.paper_muted })
            .cursor_pointer()
            .hover(|s| s.bg(look.hover))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.start_recording(act, slot, cx)))
            .when(recording, |el| {
                el.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.shortcut_ui.recording = None;
                    cx.notify();
                }))
            })
    }

    /// 程序内的快捷键,以及取词组合键那一格(取词一节里用)
    pub(crate) fn render_shortcut_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let mut list = v_flex().gap_0p5();
        list = list.child(
            h_flex()
                .gap_3()
                .pb_1()
                .text_xs()
                .text_color(look.paper_muted)
                .child(div().w(px(150.)).child("动作"))
                .child(div().flex_1().child("作用"))
                .child(div().w(px(112.)).child("快捷键"))
                .child(div().w(px(112.)).child("备用"))
                .child(div().w(px(64.))),
        );
        for info in ACTIONS.iter().filter(|a| !a.global) {
            let act = info.act;
            list = list.child(
                h_flex()
                    .py_1()
                    .gap_3()
                    .items_center()
                    .child(div().w(px(150.)).text_sm().font_weight(FontWeight::MEDIUM).child(info.name))
                    .child(div().flex_1().min_w_0().text_xs().text_color(look.paper_muted).child(info.desc))
                    .child(self.keycap(act, 0, cx))
                    .child(self.keycap(act, 1, cx))
                    .child(div().w(px(64.)).when(!self.shortcuts.is_default(act), |el| {
                        el.child(
                            Button::new(("shortcut-reset", act as usize))
                                .xsmall()
                                .ghost()
                                .label("恢复默认")
                                .on_click(cx.listener(move |this, _, _, cx| this.reset_shortcut(act, cx))),
                        )
                    })),
            );
            list = list.children(self.shortcut_feedback(act, danger, cx));
        }
        list.child(
            h_flex().pt_2().justify_end().child(
                Button::new("shortcut-reset-all")
                    .small()
                    .ghost()
                    .label("全部恢复默认")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shortcut_ui.confirming_all = true;
                        cx.notify();
                    })),
            ),
        )
        .when(self.shortcut_ui.confirming_all, |el| {
            el.child(crate::sidebar::confirm_row(
                look,
                "把全部快捷键恢复成默认值?改过的都会丢掉。".to_string(),
                "全部恢复",
                ("shortcut-all-yes", 0),
                ("shortcut-all-no", 0),
                cx.listener(|this, _, _, cx| this.reset_all_shortcuts(cx)),
                cx.listener(|this, _, _, cx| {
                    this.shortcut_ui.confirming_all = false;
                    cx.notify();
                }),
            ))
        })
    }

    /// 这一行下面的红字说明或冲突提示
    pub(crate) fn shortcut_feedback(&self, act: Act, danger: Hsla, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = &self.look;
        if let Some((a, _, m)) = &self.shortcut_ui.error
            && *a == act
        {
            return Some(div().pl(px(162.)).pb_1().text_xs().text_color(danger).child(m.clone()).into_any_element());
        }
        if let Some((a, slot, combo, other)) = self.shortcut_ui.conflict.clone()
            && a == act
        {
            return Some(
                h_flex()
                    .pl(px(162.))
                    .pb_1()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(look.paper_text)
                            .child(format!("{} 已用于「{}」", combo.display(), other.info().name)),
                    )
                    .child(
                        Button::new(("shortcut-replace", act as usize))
                            .xsmall()
                            .primary()
                            .label("替换")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.set_shortcut(act, slot, Some(combo.clone()), true, cx);
                            })),
                    )
                    .child(
                        Button::new(("shortcut-cancel", act as usize))
                            .xsmall()
                            .ghost()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shortcut_ui.conflict = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    /// 取词组合键没有生效的原因(K-07)
    pub(crate) fn hotkey_error(&self) -> Option<String> {
        self.select.hotkey_error.as_ref().map(|e| format!("没有生效:{e}"))
    }

    /// 调试状态的 `shortcuts`(D10)
    pub(crate) fn shortcuts_state(&self) -> serde_json::Value {
        let list: Vec<serde_json::Value> = ACTIONS
            .iter()
            .map(|a| {
                let slots = self.shortcuts.get(a.act);
                let keys: Vec<Option<String>> = slots.iter().map(|c| c.as_ref().map(Combo::to_gpui)).collect();
                let error = self.shortcut_ui.error.as_ref().filter(|e| e.0 == a.act).map(|e| e.2.clone());
                serde_json::json!({
                    "action": a.id,
                    "name": a.name,
                    "desc": a.desc,
                    "keys": if a.global { keys[..1].to_vec() } else { keys },
                    "display": slots.iter().map(|c| c.as_ref().map(Combo::display)).collect::<Vec<_>>(),
                    "default": self.shortcuts.is_default(a.act),
                    "global": a.global,
                    "error": error,
                })
            })
            .collect();
        serde_json::Value::Array(list)
    }

    /// 调试状态里快捷键页的其他情况
    pub(crate) fn shortcut_page_state(&self) -> serde_json::Value {
        serde_json::json!({
            "notice": self.shortcut_ui.notice,
            "conflict": self.shortcut_ui.conflict.as_ref().map(|(a, s, c, o)| serde_json::json!({
                "action": a.info().id, "slot": s, "keys": c.to_gpui(), "owner": o.info().id,
            })),
            "recording": self.shortcut_ui.recording.map(|(a, s)| serde_json::json!({"action": a.info().id, "slot": s})),
            "page_keys": self.shortcuts.page_keys(),
            "rebind_us": self.shortcut_ui.rebind_us,
        })
    }

    /// 取词组合键那一格(放在取词一节里,D4)
    pub(crate) fn render_hotkey_cell(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.keycap(Act::CaptureHotkey, 0, cx)
    }

    /// 某个全局动作那一格(AI 改句放在设置 · AI 里)
    pub(crate) fn render_global_cell(&self, act: Act, cx: &mut Context<Self>) -> impl IntoElement {
        self.keycap(act, 0, cx)
    }
}
