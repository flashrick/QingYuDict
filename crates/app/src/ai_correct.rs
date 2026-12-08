//! AI 改句在主窗口里的一端:AI 服务的密钥管理("设置 · AI 改句")、默认风格、触发方式
//! (Alt+C+C,以及可选的全局组合键),以及触发后拿选中的文字、开弹框(弹框本身在 `ai_popup.rs`)。
//!
//! 密钥存在系统的凭据管理器里(`QingYuDict/ai/<服务>/key`),不写进配置文件;
//! 用哪一家、各家的模型和地址、默认风格存在 `settings.toml` 的 `[ai]`。

use std::time::{Duration, Instant};

use ::platform::KeyboardWatcher;
use ::platform::hotkey::Hotkey;
use ::platform::secrets;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::ai::{AiConfig, PROVIDERS, Provider, Style};
use serde_json::{Value, json};

use crate::ai_popup::{AiPopup, AiRequest};
use crate::select::Read;
use crate::shortcuts::Act;
use crate::translators::TestState;
use crate::window::MainWindow;

/// 一次最多交给 AI 的字数
pub(crate) const MAX_CHARS: usize = 5000;

fn secret_name(provider: &str) -> String {
    format!("ai/{provider}/key")
}

/// 设置页里的一家
pub(crate) struct AiSlot {
    pub provider: &'static Provider,
    /// 已保存的密钥
    pub key: String,
    pub key_input: Entity<InputState>,
    pub model_input: Entity<InputState>,
    pub url_input: Entity<InputState>,
    pub test: TestState,
}

pub(crate) struct AiPopupRef {
    pub id: u64,
    pub view: Entity<AiPopup>,
    /// 弹框的窗口(调试接口在它里面派发按键、点按钮)
    pub window: AnyWindowHandle,
}

#[derive(Default)]
pub(crate) struct AiState {
    pub slots: Vec<AiSlot>,
    hotkey_tx: Option<async_channel::Sender<()>>,
    /// Alt+C+C 的键盘钩子(开关关着时为空)
    pub watcher: Option<KeyboardWatcher>,
    pub watcher_error: Option<String>,
    pub hotkey: Option<Hotkey>,
    pub hotkey_error: Option<String>,
    pub popups: Vec<AiPopupRef>,
    next_id: u64,
    /// 点过"应用"的次数(调试状态)
    pub applied: u64,
    /// 最近一次按快捷键的结果(调试状态)
    pub last: Option<Value>,
    /// 最近一次"应用"的结果(调试状态):`pasted` / `left_on_clipboard` / `clipboard_failed` / `memory`
    pub last_apply: Option<&'static str>,
}

/// 选中的文字为什么不能改
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotUsable {
    NoLetter,
    TooLong,
}

impl NotUsable {
    pub fn id(self) -> &'static str {
        match self {
            NotUsable::NoLetter => "no_letter",
            NotUsable::TooLong => "too_long",
        }
    }

    /// 弹框里的说明
    pub fn message(self) -> String {
        match self {
            NotUsable::NoLetter => "选中的文字里没有字母".into(),
            NotUsable::TooLong => format!("选中的文字超过 {MAX_CHARS} 字,请分几次改"),
        }
    }
}

/// 选中的文字整理一下:去掉首尾空白,统一换行。没有字母、超过 [`MAX_CHARS`] 字时不改
/// (超过时不能只改前一段:"应用"会把整个选区换掉,后面的文字就丢了)。
pub(crate) fn prepare_text(raw: &str) -> Result<String, NotUsable> {
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    if !text.chars().any(char::is_alphabetic) {
        return Err(NotUsable::NoLetter);
    }
    if text.chars().count() > MAX_CHARS {
        return Err(NotUsable::TooLong);
    }
    Ok(text.to_string())
}

/// 选中的文字前后的空白和换行符风格。送去改的是去掉首尾空白的文字;"应用"时把空白原样加回、
/// 换行换回原来的 CRLF,这样选中整行(带行尾换行)时不会把两行粘在一起。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Wrap {
    lead: String,
    trail: String,
    crlf: bool,
}

impl Wrap {
    pub fn of(raw: &str) -> Self {
        let lead = &raw[..raw.len() - raw.trim_start().len()];
        let trail = if lead.len() == raw.len() {
            ""
        } else {
            &raw[raw.trim_end().len()..]
        };
        Self {
            lead: lead.to_string(),
            trail: trail.to_string(),
            crlf: raw.contains("\r\n"),
        }
    }

    /// 要粘贴回去的文字
    pub fn apply(&self, text: &str) -> String {
        let body = text.replace("\r\n", "\n");
        let body = if self.crlf {
            body.replace('\n', "\r\n")
        } else {
            body
        };
        format!("{}{}{}", self.lead, body, self.trail)
    }
}

/// 没拿到选中文字时弹框里的说明
const NO_SELECTION: &str = "没有拿到选中的文字。先选中一段英文再按快捷键";

/// 选用的服务:设置里写了且可用就用它;否则按顺序第一家填了密钥的
pub(crate) fn pick_provider(chosen: &str, usable: &[(&str, bool)]) -> Option<usize> {
    usable
        .iter()
        .position(|(id, ok)| *id == chosen && *ok)
        .or_else(|| usable.iter().position(|(_, ok)| *ok))
}

impl MainWindow {
    /// 启动:读出各家的密钥、建好输入框、注册快捷键
    pub(crate) fn start_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut errors = Vec::new();
        for p in PROVIDERS.iter() {
            let key = match secrets::get(&secret_name(p.id)) {
                Ok(v) => v.unwrap_or_default(),
                Err(e) => {
                    errors.push(e);
                    String::new()
                }
            };
            let model = self
                .settings
                .ai
                .models
                .get(p.id)
                .cloned()
                .unwrap_or_default();
            let url = self
                .settings
                .ai
                .base_urls
                .get(p.id)
                .cloned()
                .unwrap_or_default();
            let k = key.clone();
            let key_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("密钥")
                    .default_value(k)
            });
            let model_placeholder = if p.default_model.is_empty() {
                "模型名(必填)".to_string()
            } else {
                format!("模型名(不填为 {})", p.default_model)
            };
            let model_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(model_placeholder)
                    .default_value(model)
            });
            let url_placeholder = if p.service.is_some() {
                "接口地址(一般不用填)"
            } else {
                "接口根地址(必填),如 https://example.com/v1"
            };
            let url_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(url_placeholder)
                    .default_value(url)
            });
            self.ai.slots.push(AiSlot {
                provider: p,
                key,
                key_input,
                model_input,
                url_input,
                test: TestState::Idle,
            });
        }
        if let Some(e) = errors.first() {
            self.set_status(e.clone(), cx);
        }

        let (tx, rx) = async_channel::unbounded::<()>();
        self.ai.hotkey_tx = Some(tx);
        cx.spawn_in(window, async move |this, cx| {
            while rx.recv().await.is_ok() {
                if this
                    .update(cx, |this, cx| this.ai_hotkey_pressed(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if let Err(e) = self.apply_ai_hotkey(cx) {
            self.settings_info
                .notices
                .push(format!("AI 改句的组合键没有生效:{e}"));
        }
        self.apply_ai_alt_cc(cx);
    }

    /// 按设置装上或卸下 Alt+C+C 的键盘钩子(间隔与 Ctrl+C+C 相同)
    pub(crate) fn apply_ai_alt_cc(&mut self, cx: &mut Context<Self>) {
        self.ai.watcher_error = None;
        if !self.settings.ai.alt_cc {
            self.ai.watcher = None;
            cx.notify();
            return;
        }
        if self.ai.watcher.is_some() {
            return;
        }
        let Some(tx) = self.ai.hotkey_tx.clone() else {
            return;
        };
        // 钩子线程上的回调只发消息,立即返回
        match KeyboardWatcher::start_with(
            ::platform::Hold::Alt,
            self.settings.capture_interval_ms,
            move |_| {
                let _ = tx.try_send(());
            },
        ) {
            Ok(w) => self.ai.watcher = Some(w),
            Err(e) => {
                self.set_status(format!("Alt+C+C 不可用:{e}"), cx);
                self.ai.watcher_error = Some(e);
            }
        }
        cx.notify();
    }

    pub(crate) fn set_ai_alt_cc(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.ai.alt_cc = on;
        self.apply_ai_alt_cc(cx);
        self.save_settings(cx);
        // 托盘菜单的"Alt+C+C 改句"跟着变
        self.sync_tray();
        cx.notify();
    }

    /// 按快捷键表注册(或注销)AI 改句的快捷键。注册失败时返回原因(被别的程序占用)。
    pub(crate) fn apply_ai_hotkey(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.ai.hotkey = None;
        self.ai.hotkey_error = None;
        let Some(combo) = self.shortcuts.global(Act::AiCorrect).cloned() else {
            cx.notify();
            return Ok(());
        };
        let Some(vk) = ::platform::hotkey::vk_of(&combo.key) else {
            return Err("快捷键要用字母、数字或 F1 ~ F12".into());
        };
        let keys = ::platform::hotkey::Keys {
            ctrl: combo.ctrl,
            alt: combo.alt,
            shift: combo.shift,
            vk,
        };
        let Some(tx) = self.ai.hotkey_tx.clone() else {
            return Ok(());
        };
        match Hotkey::register(keys, move || {
            let _ = tx.try_send(());
        }) {
            Ok(h) => {
                self.ai.hotkey = Some(h);
                cx.notify();
                Ok(())
            }
            Err(e) => {
                self.ai.hotkey_error = Some(e.clone());
                cx.notify();
                Err(e)
            }
        }
    }

    /// 默认风格
    pub(crate) fn ai_style(&self) -> Style {
        Style::from_id(&self.settings.ai.style)
    }

    fn slot_config(&self, slot: &AiSlot) -> AiConfig {
        let p = slot.provider;
        AiConfig {
            provider: p.id.to_string(),
            key: slot.key.clone(),
            model: self
                .settings
                .ai
                .models
                .get(p.id)
                .cloned()
                .unwrap_or_default(),
            base_url: self
                .settings
                .ai
                .base_urls
                .get(p.id)
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// 这一家能不能用:填了密钥;"自定义"还要有地址和模型
    fn slot_usable(&self, slot: &AiSlot) -> bool {
        let p = slot.provider;
        let has = |m: &std::collections::BTreeMap<String, String>| {
            m.get(p.id).is_some_and(|v| !v.trim().is_empty())
        };
        !slot.key.trim().is_empty()
            && (p.service.is_some() || has(&self.settings.ai.base_urls))
            && (!p.default_model.is_empty() || has(&self.settings.ai.models))
    }

    /// 正在用的一家(下标)
    /// 正在用的服务的设置和名字;没有可用的服务时为 `(None, "未设置")`
    pub(crate) fn ai_current(&self) -> (Option<AiConfig>, String) {
        match self.ai_active() {
            Some(i) => {
                let s = &self.ai.slots[i];
                (Some(self.slot_config(s)), s.provider.name.to_string())
            }
            None => (None, "未设置".to_string()),
        }
    }

    pub(crate) fn ai_active(&self) -> Option<usize> {
        let usable: Vec<(&str, bool)> = self
            .ai
            .slots
            .iter()
            .map(|s| (s.provider.id, self.slot_usable(s)))
            .collect();
        pick_provider(&self.settings.ai.provider, &usable)
    }

    /// 按了 Alt+C+C 或 AI 改句的组合键:记下前台窗口,等修饰键松开,拿选中的文字,开弹框
    fn ai_hotkey_pressed(&mut self, cx: &mut Context<Self>) {
        let source = ::platform::screen::foreground_window();
        // 在本程序自己的窗口里按的(比如 AI 弹框):不处理
        if ::platform::window_info::is_own(source) {
            self.ai.last = Some(json!({"outcome": "ignored", "why": "own_window"}));
            return;
        }
        let (uia, copy) = self.read_tools();
        let at = ::platform::screen::cursor_pos();
        let started = Instant::now();
        let task = cx.background_spawn(async move {
            let t = Instant::now();
            while ::platform::hook::modifiers_down() && t.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(10));
            }
            crate::select_flow::run_read(
                None,
                uia,
                crate::select::ReadOptions::new(true, copy, Some(at)),
            )
        });
        cx.spawn(async move |this, cx| {
            let (read, _) = task.await;
            let _ = this.update(cx, |this, cx| {
                let ms = started.elapsed().as_secs_f64() * 1000.;
                this.ai_read_done(read, source, at, ms, cx);
            });
        })
        .detach();
    }

    /// 拿到(或没拿到)选中的文字之后:开弹框或说明框
    fn ai_read_done(&mut self, read: Read, source: isize, at: (i32, i32), ms: f64, cx: &mut Context<Self>) {
        match read {
            // 没拿到、不能改:也开框说明一下(主窗口常在托盘里,状态栏看不到),几秒后自动关
            Read::Ignored(why) => {
                self.ai.last = Some(json!({"outcome": "ignored", "why": why, "ms": ms}));
                self.show_ai_notice(NO_SELECTION.into(), true, at, cx);
            }
            Read::Text { text: raw, method } => match prepare_text(&raw) {
                Err(why) => {
                    self.ai.last = Some(json!({"outcome": "ignored", "why": why.id(), "ms": ms}));
                    self.show_ai_notice(why.message(), why == NotUsable::NoLetter, at, cx);
                }
                Ok(text) => {
                    self.ai.last = Some(json!({"outcome": "popup", "method": method, "chars": text.chars().count(), "ms": ms}));
                    self.show_ai_popup(text, Wrap::of(&raw), source, at, cx);
                }
            },
        }
        cx.notify();
    }

    /// 调试接口的 `ai_trigger`:假的选中文字(`None` 表示没拿到),走按键之后同一段处理;`source` 为 0
    pub(crate) fn debug_ai_trigger(&mut self, text: Option<String>, at: Option<(i32, i32)>, own: bool, cx: &mut Context<Self>) {
        if own {
            self.ai.last = Some(json!({"outcome": "ignored", "why": "own_window"}));
            cx.notify();
            return;
        }
        let at = at.unwrap_or_else(::platform::screen::cursor_pos);
        let read = match text {
            Some(text) => Read::Text { text, method: "fake" },
            None => Read::Ignored("no_text"),
        };
        self.ai_read_done(read, 0, at, 0., cx);
    }

    /// 调试接口的 `ai_set`:把给了的各项填进这一家卡片的输入框,再按 `op` 点"保存""测试""使用这家"
    pub(crate) fn debug_ai_set(
        &mut self,
        provider: &str,
        fields: [Option<String>; 3],
        op: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let pos = self.ai.slots.iter().position(|s| s.provider.id == provider).ok_or_else(|| format!("没有这一家:{provider}"))?;
        let [key, model, url] = fields;
        let slot = &self.ai.slots[pos];
        for (input, v) in [(slot.key_input.clone(), key), (slot.model_input.clone(), model), (slot.url_input.clone(), url)] {
            if let Some(v) = v {
                input.update(cx, |s, cx| s.set_value(v, window, cx));
            }
        }
        match op {
            "save" => self.save_ai_slot(pos, cx),
            "test" => self.test_ai_slot(pos, cx),
            "use" => {
                if !self.slot_usable(&self.ai.slots[pos]) {
                    return Err("这一家还不能用(\u{201c}使用这家\u{201d}是灰的)".into());
                }
                self.use_ai_slot(pos, cx)
            }
            "fill" => {}
            other => return Err(format!("op 应为 save、test、use 或 fill,而不是 {other}")),
        }
        Ok(())
    }

    /// 开一个只有说明的框(没拿到文字、没有字母、超过字数)
    fn show_ai_notice(
        &mut self,
        message: String,
        auto_close: bool,
        at: (i32, i32),
        cx: &mut Context<Self>,
    ) {
        self.open_ai_popup(String::new(), Wrap::default(), 0, at, Some((message, auto_close)), cx);
    }

    /// 开一个 AI 改句的弹框(调试接口也用它,`source` 为 0 时"应用"不切换窗口)
    pub(crate) fn show_ai_popup(
        &mut self,
        text: String,
        wrap: Wrap,
        source: isize,
        at: (i32, i32),
        cx: &mut Context<Self>,
    ) {
        self.open_ai_popup(text, wrap, source, at, None, cx);
    }

    fn open_ai_popup(
        &mut self,
        text: String,
        wrap: Wrap,
        source: isize,
        at: (i32, i32),
        // 只显示的说明,以及要不要几秒后自动关
        notice: Option<(String, bool)>,
        cx: &mut Context<Self>,
    ) {
        let (notice, auto_close) = match notice {
            Some((m, a)) => (Some(m), a),
            None => (None, false),
        };
        let (config, provider_name) = self.ai_current();
        let req = AiRequest {
            text,
            wrap,
            source,
            config,
            provider_name,
            style: self.ai_style(),
            at,
            notice,
            auto_close,
        };
        let id = self.ai.next_id;
        self.ai.next_id += 1;
        let (look, store, main) = (self.look.clone(), self.store.clone(), cx.weak_entity());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(crate::ai_popup::WIDTH), px(crate::ai_popup::HEIGHT)),
            ))),
            titlebar: None,
            focus: true,
            show: false,
            kind: WindowKind::PopUp,
            is_resizable: true,
            is_movable: true,
            is_minimizable: false,
            window_min_size: Some(size(px(360.), px(260.))),
            ..Default::default()
        };
        let mut view = None;
        let window = cx.open_window(options, |window, cx| {
            let v = cx.new(|cx| AiPopup::new(id, &req, look, store, main, window, cx));
            view = Some(v.clone());
            cx.new(|cx| gpui_kit::base::Root::new(v, window, cx))
        });
        match (window, view) {
            (Ok(w), Some(view)) => {
                let handle: AnyWindowHandle = w.into();
                let at = req.at;
                let v = view.clone();
                // 放到下一轮:窗口刚建好
                cx.spawn(async move |_, cx| {
                    let _ = cx.update_window(handle, |_, window, cx| {
                        v.update(cx, |p, cx| p.present(at, window, cx));
                    });
                })
                .detach();
                self.ai.popups.push(AiPopupRef { id, view, window: handle });
            }
            (Err(e), _) => self.set_status(format!("打开 AI 改句的弹框失败:{e}"), cx),
            _ => {}
        }
    }

    pub(crate) fn ai_popup_closed(&mut self, id: u64) {
        self.ai.popups.retain(|p| p.id != id);
    }

    /// 弹框里点了"应用":在后台粘贴进原来的窗口;没粘贴成时在状态栏说明
    pub(crate) fn ai_apply(
        &mut self,
        _id: u64,
        source: isize,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.ai.applied += 1;
        if crate::debug::log::clipboard_is_memory() {
            // 测试中:弹框已经写了内存剪贴板,不碰系统剪贴板、不发按键
            self.ai.last_apply = Some("memory");
            return;
        }
        let task = cx.background_spawn(async move { crate::ai_popup::paste_into(source, &text) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                use crate::ai_popup::Pasted;
                this.ai.last_apply = Some(match r {
                    Pasted::Done => "pasted",
                    Pasted::ClipboardFailed => "clipboard_failed",
                    Pasted::LeftOnClipboard => "left_on_clipboard",
                });
                match r {
                    Pasted::Done => {}
                    Pasted::ClipboardFailed => this.set_status(
                        "AI 改句:剪贴板打不开,没有替换。可以重新按快捷键后点\u{201c}复制\u{201d}",
                        cx,
                    ),
                    Pasted::LeftOnClipboard => this.set_status(
                        "AI 改句:没能粘贴进原来的程序,改好的句子已放进剪贴板,请手动粘贴",
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 调试状态的 `ai`
    pub(crate) fn ai_state(&self, cx: &App) -> Value {
        json!({
            "alt_cc": self.settings.ai.alt_cc,
            "cache": crate::ai_cache::with(|c| { let (correct, zh) = c.len(); json!({"correct": correct, "zh": zh}) }),
            "alt_cc_hook": self.ai.watcher.is_some(),
            "alt_cc_triggers": self.ai.watcher.as_ref().map(KeyboardWatcher::triggers),
            "keys": self.shortcuts.global(Act::AiCorrect).map(crate::shortcuts::Combo::to_gpui),
            "registered": self.ai.hotkey.is_some(),
            "hotkey_error": self.ai.hotkey_error,
            "style": self.ai_style().id(),
            "active": self.ai_active().map(|i| self.ai.slots[i].provider.id),
            "providers": self.ai.slots.iter().map(|s| json!({
                "id": s.provider.id,
                "has_key": !s.key.is_empty(),
                "usable": self.slot_usable(s),
                "test": s.test.debug().0,
            })).collect::<Vec<_>>(),
            "popups": self.ai.popups.iter().map(|p| p.view.read(cx).state()).collect::<Vec<_>>(),
            "applied": self.ai.applied,
            "last_apply": self.ai.last_apply,
            "last": self.ai.last,
        })
    }

    // ---------------- 设置页的操作 ----------------

    fn ai_inputs(&self, pos: usize, cx: &App) -> (String, String, String) {
        let s = &self.ai.slots[pos];
        let v = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        (v(&s.key_input), v(&s.model_input), v(&s.url_input))
    }

    fn put_map(map: &mut std::collections::BTreeMap<String, String>, id: &str, v: String) {
        if v.is_empty() {
            map.remove(id);
        } else {
            map.insert(id.to_string(), v);
        }
    }

    /// "保存":密钥写凭据管理器(清空为删除),模型和地址写设置
    fn save_ai_slot(&mut self, pos: usize, cx: &mut Context<Self>) {
        let (key, model, url) = self.ai_inputs(pos, cx);
        let id = self.ai.slots[pos].provider.id;
        if let Err(e) = secrets::set(&secret_name(id), &key) {
            self.set_status(e, cx);
        }
        self.ai.slots[pos].key = key;
        self.ai.slots[pos].test = TestState::Idle;
        Self::put_map(&mut self.settings.ai.models, id, model);
        Self::put_map(&mut self.settings.ai.base_urls, id, url);
        // 还没选过服务时,第一次保存的这一家就是正在用的
        if self.settings.ai.provider.is_empty() && self.slot_usable(&self.ai.slots[pos]) {
            self.settings.ai.provider = id.to_string();
        }
        self.save_settings(cx);
        cx.notify();
    }

    fn use_ai_slot(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.settings.ai.provider = self.ai.slots[pos].provider.id.to_string();
        self.save_settings(cx);
        cx.notify();
    }

    pub(crate) fn set_ai_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.settings.ai.style = if style == Style::Normal {
            String::new()
        } else {
            style.id().to_string()
        };
        self.save_settings(cx);
        cx.notify();
    }

    /// "测试":用输入框里现在的内容改一句话,不必先保存
    fn test_ai_slot(&mut self, pos: usize, cx: &mut Context<Self>) {
        let (key, model, url) = self.ai_inputs(pos, cx);
        let p = self.ai.slots[pos].provider;
        let config = AiConfig {
            provider: p.id.to_string(),
            key,
            model,
            base_url: url,
        };
        let Some(rx) = self.store.ai_test(config) else {
            self.ai.slots[pos].test = TestState::Failed("网络线程没有启动".into());
            cx.notify();
            return;
        };
        self.ai.slots[pos].test = TestState::Running;
        cx.notify();
        let name = p.name;
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            let _ = this.update(cx, |this, cx| {
                this.ai.slots[pos].test = match result {
                    Ok(Ok(text)) => TestState::Passed(format!("可以使用:{text}")),
                    Ok(Err(e)) => TestState::Failed(crate::ai_analysis::failure(name, &e).0),
                    Err(_) => TestState::Failed("请求被中断".into()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn open_ai_key_page(&mut self, pos: usize, cx: &mut Context<Self>) {
        let url = self.ai.slots[pos].provider.key_url;
        if !url.is_empty() && crate::debug::log::external_link(url, "settings") {
            cx.open_url(url);
        }
    }

    // ---------------- 设置 · AI 改句 ----------------

    pub(crate) fn render_ai_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let style = self.ai_style();
        let heading = |t: &'static str| {
            div()
                .pt_2()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(t)
        };
        let active = self.ai_active();
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "在任何程序里选中一句英文,按住 Alt 连按两下 C(Alt+C+C),弹框里显示 AI 改好的句子:点\u{201c}应用\u{201d}直接替换选中的文字,\
                 或者点\u{201c}复制\u{201d}。选中中文时会译成英文。选中的文字会发给你选用的 AI 服务;\
                 需要你自己的密钥,密钥保存在本机的 Windows 凭据管理器里,不写进配置文件。",
            ))
            .child(heading("触发方式"))
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Alt+C+C"))
                            .child(div().text_xs().text_color(look.paper_muted).child(
                                "选中文字后按住 Alt,连按两下 C(和 Ctrl+C+C 取词一样,两次的间隔用\u{201c}快捷键与取词\u{201d}里的设置)。\
                                 个别老式程序按 Alt+C 时会\u{201c}叮\u{201d}一声",
                            ))
                            .when_some(self.ai.watcher_error.clone(), |el, e| {
                                el.child(div().text_xs().text_color(danger).child(format!("不可用:{e}")))
                            }),
                    )
                    .child(
                        gpui_kit::component::switch::Switch::new("ai-alt-cc")
                            .checked(self.settings.ai.alt_cc)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_ai_alt_cc(*on, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("组合键(可选)"))
                            .child(div().text_xs().text_color(look.paper_muted).child(
                                "另设一个全局组合键,至少要有两个修饰键,如 Ctrl+Alt+G。点右边的格子后按新的组合键",
                            ))
                            .when_some(self.ai.hotkey_error.clone(), |el, e| {
                                el.child(div().text_xs().text_color(danger).child(format!("没有生效:{e}")))
                            }),
                    )
                    .child(self.render_global_cell(Act::AiCorrect, cx)),
            )
            .children(self.shortcut_feedback(Act::AiCorrect, danger, cx))
            .child(heading("默认风格"))
            .child(div().text_xs().text_color(look.paper_muted).child("弹框里还可以临时换成别的风格"))
            .child(h_flex().gap_2().children(Style::ALL.into_iter().map(|s| {
                Button::new(("ai-default-style", s as usize))
                    .small()
                    .label(s.label())
                    .when_else(s == style, |b| b.primary(), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_ai_style(s, cx)))
            })))
            .child(heading("AI 服务"))
            .child(div().text_xs().text_color(look.paper_muted).child(
                "填好密钥后点\u{201c}保存\u{201d};有几家填了密钥时,点\u{201c}使用这家\u{201d}选定一家。",
            ))
            .children((0..self.ai.slots.len()).map(|pos| self.render_ai_card(pos, active == Some(pos), cx).into_any_element()))
    }

    fn render_ai_card(&self, pos: usize, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.ai.slots[pos];
        let p = s.provider;
        let usable = self.slot_usable(s);
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let (test_text, test_bad) = match &s.test {
            TestState::Idle => (String::new(), false),
            TestState::Running => ("正在测试…".to_string(), false),
            TestState::Passed(m) => (m.clone(), false),
            TestState::Failed(m) => (format!("不能使用:{m}"), true),
        };
        let row = |label: &'static str, input: &Entity<InputState>| {
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .w(px(120.))
                        .text_xs()
                        .text_color(look.paper_muted)
                        .child(label),
                )
                .child(div().flex_1().child(Input::new(input).small()))
        };
        v_flex()
            .id(("ai-card", pos))
            .p_3()
            .gap_2p5()
            .rounded(look.radius)
            .border(if active { px(2.) } else { look.line })
            .border_color(if active { look.accent } else { look.paper_line })
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(p.name),
                            )
                            .child(div().text_xs().text_color(look.paper_muted).child(format!(
                                "{} · {}",
                                if active {
                                    "正在使用"
                                } else if usable {
                                    "已填写密钥"
                                } else {
                                    "需要密钥"
                                },
                                p.note
                            ))),
                    )
                    .when(!active, |el| {
                        el.child(
                            Button::new(("ai-use", pos))
                                .small()
                                .label("使用这家")
                                .disabled(!usable)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.use_ai_slot(pos, cx)),
                                ),
                        )
                    }),
            )
            .child(row("密钥", &s.key_input))
            .child(row("模型", &s.model_input))
            .child(row("接口地址", &s.url_input))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new(("ai-save", pos))
                            .small()
                            .primary()
                            .label("保存")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.save_ai_slot(pos, cx)),
                            ),
                    )
                    .child(
                        Button::new(("ai-test", pos))
                            .small()
                            .label("测试")
                            .disabled(matches!(s.test, TestState::Running))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.test_ai_slot(pos, cx)),
                            ),
                    )
                    .when(!p.key_url.is_empty(), |el| {
                        el.child(
                            Button::new(("ai-apply-key", pos))
                                .small()
                                .ghost()
                                .label("申请密钥")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_ai_key_page(pos, cx)
                                })),
                        )
                    })
                    .when(!test_text.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(if test_bad { danger } else { look.paper_muted })
                                .child(test_text),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn wrap_keeps_whitespace_and_line_ends() {
        use super::Wrap;
        let w = Wrap::of("  I has a apple.\r\nHe go.\r\n");
        assert_eq!(
            w.apply("I have an apple.\nHe goes."),
            "  I have an apple.\r\nHe goes.\r\n"
        );
        let w = Wrap::of("one line\n");
        assert_eq!(w.apply("One line."), "One line.\n");
        assert_eq!(Wrap::of("x").apply("y"), "y");
        assert_eq!(Wrap::of("   ").apply("y"), "   y");
    }

    use super::{MAX_CHARS, NotUsable, pick_provider, prepare_text};

    #[test]
    fn prepare() {
        assert_eq!(
            prepare_text("  I has a apple.\r\n"),
            Ok("I has a apple.".into())
        );
        assert_eq!(prepare_text("a\r\nb\rc"), Ok("a\nb\nc".into()));
        assert_eq!(prepare_text(" 123 ,. "), Err(NotUsable::NoLetter));
        assert_eq!(
            prepare_text(&"a".repeat(MAX_CHARS)).map(|t| t.len()),
            Ok(MAX_CHARS)
        );
        assert_eq!(
            prepare_text(&"a".repeat(MAX_CHARS + 1)),
            Err(NotUsable::TooLong),
            "超过时不截断:应用会换掉整个选区"
        );
    }

    #[test]
    fn pick() {
        let u = [("openai", false), ("anthropic", true), ("deepseek", true)];
        assert_eq!(pick_provider("deepseek", &u), Some(2));
        assert_eq!(
            pick_provider("openai", &u),
            Some(1),
            "选的那家不能用时用第一家能用的"
        );
        assert_eq!(pick_provider("", &u), Some(1));
        assert_eq!(pick_provider("", &[("openai", false)]), None);
    }
}
