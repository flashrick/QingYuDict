//! 双击和划词取词、取词组合键在主窗口里的一端(第 10 阶段 D1 ~ D5):
//! 鼠标钩子的消息 → 等一会儿 → 判断 → 后台拿文字 → 小图标或不抢焦点的取词框。
//! 纯逻辑在 select.rs;调试接口(`set_select`、`selection_trigger`、`select_icon`、`select_input`)调用这里的同一组函数。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ::platform::clipboard::{self, Busy, Saved, Unsaveable};
use ::platform::hook::{MouseNotice, MouseWatcher};
use ::platform::hotkey::Hotkey;
use ::platform::select_icon::{IconEvent, SelectIcon};
use ::platform::uia::{Uia, UiaResult};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::popup::{Origin, ShowOpts};
use crate::select::{
    ClipboardStore, KeyInput, OpenPopup, Popout, Read, ReadOptions, Rect, Restore, Scene, SelectConfig,
    SelectionSource, Sensitivity, UserInput, after_clean, icon_dismissed_by, icon_position,
    popups_to_close_on_input, read_selection, select_filter,
};
use crate::selection::Selection;
use crate::window::MainWindow;

/// 调试选项 `select_uia` 为假时跳过 UI 自动化(W-11)
static SKIP_UIA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_skip_uia(on: bool) {
    SKIP_UIA.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn skip_uia() -> bool {
    SKIP_UIA.load(std::sync::atomic::Ordering::Relaxed)
}

// ---------------- 真实的和假的文字来源 ----------------

/// 真实的:UI 自动化、当前的前台窗口、修饰键
#[derive(Clone)]
struct RealSource {
    uia: Option<Uia>,
}

/// 调试接口 `uia_probe` 的结果(状态的 `select.uia_probe`)
static PROBE: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

pub(crate) fn set_probe(v: Value) {
    if let Ok(mut g) = PROBE.lock() {
        *g = Some(v);
    }
}

/// 最近一次 UI 自动化的结果和耗时(调试状态的 `select.last_uia`,排查哪些程序读不到)
static LAST_UIA: std::sync::Mutex<Option<(String, f64)>> = std::sync::Mutex::new(None);

impl SelectionSource for RealSource {
    fn uia_selection(&self, at: Option<(i32, i32)>, timeout: Duration) -> UiaResult {
        let t = Instant::now();
        let r = match &self.uia {
            Some(u) => u.selection(at, timeout),
            None => UiaResult::Unsupported,
        };
        let shown = match &r {
            UiaResult::Text(s) => format!("Text({} 字)", s.chars().count()),
            other => format!("{other:?}"),
        };
        if let Ok(mut g) = LAST_UIA.lock() {
            *g = Some((shown, t.elapsed().as_secs_f64() * 1000.));
        }
        r
    }
    fn foreground_class(&self) -> String {
        ::platform::window_info::class_name(::platform::screen::foreground_window())
    }
    fn modifiers_down(&self) -> bool {
        ::platform::hook::modifiers_down()
    }
}

struct SystemStore;

impl ClipboardStore for SystemStore {
    fn sequence(&self) -> u32 {
        clipboard::sequence()
    }
    fn save_all(&self) -> Result<Saved, Unsaveable> {
        clipboard::save_all()
    }
    fn restore(&self, saved: &Saved) -> Result<(), String> {
        clipboard::restore(saved)
    }
    fn read_text(&self) -> Result<Option<String>, Busy> {
        clipboard::read_text()
    }
}

struct RealKeys;

impl KeyInput for RealKeys {
    fn send_copy(&self) -> Result<(), String> {
        ::platform::input::send_copy()
    }
}

/// 调试接口的 `selection_trigger`:识别出手势之后的整段,文字来源换成假的(不碰系统剪贴板)
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FakeTrigger {
    pub text: String,
    /// `uia`:UI 自动化读得到;`copy`:只有模拟复制读得到;`none`:都读不到
    pub source: String,
    pub scene: Scene,
    pub password: bool,
    pub console: bool,
    pub modifiers: bool,
}

impl SelectionSource for FakeTrigger {
    fn uia_selection(&self, _: Option<(i32, i32)>, _: Duration) -> UiaResult {
        if self.password {
            UiaResult::Password
        } else if self.source == "uia" {
            UiaResult::Text(self.text.clone())
        } else {
            UiaResult::Unsupported
        }
    }
    fn foreground_class(&self) -> String {
        if self.console { "ConsoleWindowClass".into() } else { self.scene.class.clone() }
    }
    fn modifiers_down(&self) -> bool {
        self.modifiers
    }
}

/// 内存里的剪贴板(假的触发用)
struct MemStore {
    seq: std::sync::atomic::AtomicU32,
    text: std::sync::Mutex<Option<String>>,
}

impl ClipboardStore for MemStore {
    fn sequence(&self) -> u32 {
        self.seq.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn save_all(&self) -> Result<Saved, Unsaveable> {
        Ok(Saved::default())
    }
    fn restore(&self, _: &Saved) -> Result<(), String> {
        Ok(())
    }
    fn read_text(&self) -> Result<Option<String>, Busy> {
        Ok(self.text.lock().unwrap().clone())
    }
}

struct MemKeys<'a> {
    store: &'a MemStore,
    copied: Option<String>,
}

impl KeyInput for MemKeys<'_> {
    fn send_copy(&self) -> Result<(), String> {
        if let Some(t) = &self.copied {
            *self.store.text.lock().unwrap() = Some(t.clone());
            self.store.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
}

pub(crate) fn run_read(
    fake: Option<&FakeTrigger>,
    uia: Option<Uia>,
    opts: ReadOptions,
) -> (Read, Restore) {
    match fake {
        Some(f) => {
            let store = MemStore { seq: Default::default(), text: Default::default() };
            let keys = MemKeys { store: &store, copied: (f.source == "copy").then(|| f.text.clone()) };
            read_selection(f, &store, &keys, opts)
        }
        None => read_selection(&RealSource { uia }, &SystemStore, &RealKeys, opts),
    }
}

fn run_copy(fake: Option<&FakeTrigger>, opts: ReadOptions) -> (Read, Restore) {
    match fake {
        Some(f) => {
            let store = MemStore { seq: Default::default(), text: Default::default() };
            let keys = MemKeys { store: &store, copied: (f.source == "copy").then(|| f.text.clone()) };
            crate::select::copy_and_restore(f, &store, &keys, opts)
        }
        None => crate::select::copy_and_restore(&RealSource { uia: None }, &SystemStore, &RealKeys, opts),
    }
}

// ---------------- 运行状态 ----------------

struct Pending {
    token: u64,
    kind: &'static str,
    at: (i32, i32),
    hwnd: isize,
    fake: Option<FakeTrigger>,
    started: Instant,
}

/// 出着的小图标
pub(crate) struct IconShown {
    token: u64,
    kind: &'static str,
    at: (i32, i32),
    /// 读到的文字;UI 自动化没读到、要等点了再模拟复制时为 `None`
    selection: Option<Selection>,
    fake: Option<FakeTrigger>,
    rect: Rect,
    hovered: bool,
    popout: Popout,
}

#[derive(Default)]
pub(crate) struct SelectRuntime {
    pub watcher: Option<MouseWatcher>,
    pub hook_error: Option<String>,
    uia: Option<Uia>,
    uia_error: Option<String>,
    icon: Option<SelectIcon>,
    pub icon_shown: Option<IconShown>,
    pending: Option<Pending>,
    next_token: u64,
    pub gestures: u64,
    pub ignored: BTreeMap<&'static str, u64>,
    pub last: Option<Value>,
    notices: Option<async_channel::Sender<MouseNotice>>,
    hotkey_tx: Option<async_channel::Sender<()>>,
    pub hotkey: Option<Hotkey>,
    pub hotkey_error: Option<String>,
    /// 设置页"不在这些程序里取词"的输入框和说明
    excluded_input: Option<Entity<InputState>>,
    pub excluded_error: Option<String>,
    /// Chrome 扩展弹出的不抢焦点的框还开着:鼠标钩子先留着,点框外时关掉它(第 15 阶段)。
    /// 双击和划词都关着时,这样的框只能靠钩子知道"点了框外";最后一个框关掉后卸下。
    pub hold: bool,
}

fn to_rgb(c: Hsla) -> u32 {
    let r: Rgba = c.into();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (ch(r.r) << 16) | (ch(r.g) << 8) | ch(r.b)
}

impl MainWindow {
    pub(crate) fn select_config(&self) -> SelectConfig {
        SelectConfig::from_settings(&self.settings)
    }

    /// 启动:消息通道、小图标、按设置装钩子、注册取词组合键
    pub(crate) fn start_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<MouseNotice>();
        self.select.notices = Some(tx);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(n) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_select_notice(n, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let (itx, irx) = async_channel::unbounded::<IconEvent>();
        match SelectIcon::create(move |e| {
            let _ = itx.try_send(e);
        }) {
            Ok(icon) => self.select.icon = Some(icon),
            Err(e) => self.select.hook_error = Some(e),
        }
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(e) = irx.recv().await {
                if this.update(cx, |this, cx| this.on_icon_event(e, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // 划词框被点进去了:从此与 Ctrl+C+C 的框一样
        let (atx, arx) = async_channel::unbounded::<isize>();
        ::platform::window_info::on_click_activate(move |h| {
            let _ = atx.try_send(h);
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(h) = arx.recv().await {
                if this.update(cx, |this, cx| this.popup_clicked(h, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let (htx, hrx) = async_channel::unbounded::<()>();
        self.select.hotkey_tx = Some(htx);
        cx.spawn_in(window, async move |this, cx| {
            while hrx.recv().await.is_ok() {
                if this.update(cx, |this, cx| this.hotkey_pressed(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let input = cx.new(|cx| InputState::new(window, cx).placeholder("输入程序文件名,如 code.exe"));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.add_excluded_from_input(window, cx);
            }
        });
        self.debug_subscriptions.push(sub);
        self.select.excluded_input = Some(input);

        self.apply_select_settings(cx);
        if let Err(e) = self.apply_hotkey(cx) {
            self.settings_info.notices.push(format!("取词组合键没有生效:{e}"));
        }
    }

    /// 按设置装上或卸下鼠标钩子(A-07、C-15)
    pub(crate) fn apply_select_settings(&mut self, cx: &mut Context<Self>) {
        // 告诉浏览器扩展:程序自己管不管网页里的双击、划词(第 15 阶段 D20)
        crate::browser_host::publish_select(&self.settings);
        let cfg = self.select_config();
        if !cfg.hook_needed() && !self.select.hold {
            self.select.watcher = None;
            self.select.pending = None;
            self.hide_icon();
            return;
        }
        // 只为关框装钩子时不需要 UI 自动化(手势会被 `select_filter` 当作 disabled 丢掉)
        if cfg.hook_needed() && self.select.uia.is_none() && self.select.uia_error.is_none() {
            match Uia::start() {
                Ok(u) => self.select.uia = Some(u),
                Err(e) => self.select.uia_error = Some(e),
            }
        }
        let min = cfg.sensitivity.min_drag();
        if let Some(w) = &self.select.watcher {
            w.set_min_drag(min);
            return;
        }
        let Some(tx) = self.select.notices.clone() else { return };
        match MouseWatcher::start(min, move |n| {
            let _ = tx.try_send(n);
        }) {
            Ok(w) => {
                self.select.watcher = Some(w);
                self.select.hook_error = None;
            }
            Err(e) => {
                self.select.hook_error = Some(e.clone());
                self.set_status(format!("鼠标取词不可用:{e}"), cx);
            }
        }
    }

    /// 设置 · 快捷键与取词 和托盘菜单、调试接口共用
    pub(crate) fn set_select(
        &mut self,
        double: Option<bool>,
        drag: Option<bool>,
        sensitivity: Option<Sensitivity>,
        copy_fallback: Option<bool>,
        excluded: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let s = &mut self.settings;
        if let Some(v) = double {
            s.select_double = v;
        }
        if let Some(v) = drag {
            s.select_drag = v;
        }
        if let Some(v) = sensitivity {
            s.select_sensitivity = v.slug().to_string();
        }
        if let Some(v) = copy_fallback {
            s.select_copy_fallback = v;
        }
        if let Some(v) = excluded {
            s.select_excluded = v;
        }
        self.apply_select_settings(cx);
        self.sync_tray();
        self.save_settings(cx);
        cx.notify();
    }

    fn ignore(&mut self, kind: &str, why: &'static str, ms: Option<f64>) {
        *self.select.ignored.entry(why).or_default() += 1;
        self.select.last = Some(json!({"kind": kind, "outcome": why, "method": null, "chars": 0, "ms": ms}));
    }

    fn on_select_notice(&mut self, n: MouseNotice, cx: &mut Context<Self>) {
        match n {
            MouseNotice::Gesture(g) => {
                let kind = g.kind();
                self.begin_gesture(kind, g.at(), g.hwnd(), None, cx);
            }
            MouseNotice::Down { x, y } => self.select_input(UserInput::MouseDown((x, y)), cx),
            MouseNotice::Wheel => self.hide_icon(),
            MouseNotice::Key => self.select_input(UserInput::Key, cx),
        }
    }

    /// 识别出手势(或调试接口的假触发):等 300 毫秒再去拿文字(A-06)
    pub(crate) fn begin_gesture(
        &mut self,
        kind: &'static str,
        at: (i32, i32),
        hwnd: isize,
        fake: Option<FakeTrigger>,
        cx: &mut Context<Self>,
    ) {
        self.select.gestures += 1;
        self.hide_icon();
        self.select.next_token += 1;
        let token = self.select.next_token;
        self.select.pending = Some(Pending { token, kind, at, hwnd, fake, started: Instant::now() });
        let wait = self.select_config().sensitivity.wait();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.after_wait(token, cx));
        })
        .detach();
    }

    /// 鼠标在别处按下、按了键(钩子报来的,或调试接口的 `select_input`)
    pub(crate) fn select_input(&mut self, input: UserInput, cx: &mut Context<Self>) {
        // 等待中的手势作废(A-06)
        if let Some(p) = self.select.pending.take() {
            self.ignore(p.kind, "cancelled", Some(p.started.elapsed().as_secs_f64() * 1000.));
        }
        if let Some(shown) = &self.select.icon_shown
            && icon_dismissed_by(shown.rect, input)
        {
            self.hide_icon();
        }
        // 还没被点过的划词框(A-19)
        let icon = self.select.icon_shown.as_ref().map(|s| s.rect);
        let list: Vec<OpenPopup> = self
            .popups
            .iter()
            .map(|p| {
                let v = p.view.read(cx);
                let rect = ::platform::screen::window_rect(v.hwnd)
                    .map_or(Rect { left: 0, top: 0, right: 0, bottom: 0 }, |r| Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom });
                OpenPopup { id: p.id, shown: v.shown, pinned: v.pinned, waiting: v.noactivate && !v.clicked, rect }
            })
            .collect();
        // 在还没被点过的框里按下:把框放到前台(点在词条区的 WebView 上时不经过框的子类,第 15 阶段 W-14)
        if let UserInput::MouseDown(at) = input
            && let Some(p) = list.iter().find(|p| p.shown && p.waiting && p.rect.contains(at))
        {
            let hwnd = self.popups.iter().find(|q| q.id == p.id).map(|q| q.view.read(cx).hwnd);
            if let Some(hwnd) = hwnd {
                let ok = ::platform::window_info::activate_clicked(hwnd);
                if cfg!(debug_assertions) {
                    eprintln!("[取词框] 点在框 {hwnd:#x} 里,放到前台:{ok}");
                }
                if ok {
                    self.popup_clicked(hwnd, cx);
                }
            }
        }
        let close = popups_to_close_on_input(&list, icon, input);
        for p in self.popups.iter().filter(|p| close.contains(&p.id)) {
            let (window, view) = (p.window, p.view.clone());
            cx.spawn(async move |_, cx| {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.close(window, cx)));
            })
            .detach();
        }
    }

    pub(crate) fn select_cancel_pending(&mut self) {
        if let Some(p) = self.select.pending.take() {
            self.ignore(p.kind, "cancelled", Some(p.started.elapsed().as_secs_f64() * 1000.));
        }
    }

    /// 前台窗口变了:等待中的手势作废、图标消失(A-06、A-18)
    pub(crate) fn select_foreground_changed(&mut self) {
        if let Some(p) = self.select.pending.take() {
            self.ignore(p.kind, "cancelled", Some(p.started.elapsed().as_secs_f64() * 1000.));
        }
        // 点图标不会改前台;前台变了说明用户去了别处
        self.hide_icon();
    }

    fn popup_clicked(&mut self, hwnd: isize, cx: &mut Context<Self>) {
        for p in &self.popups {
            if p.view.read(cx).hwnd == hwnd {
                p.view.update(cx, |v, cx| {
                    v.clicked = true;
                    cx.notify();
                });
            }
        }
    }

    fn after_wait(&mut self, token: u64, cx: &mut Context<Self>) {
        if self.select.pending.as_ref().is_none_or(|p| p.token != token) {
            return;
        }
        let Some(p) = self.select.pending.take() else { return };
        let cfg = self.select_config();
        let scene = match &p.fake {
            Some(f) => f.scene.clone(),
            None => Scene {
                own: ::platform::window_info::is_own(p.hwnd),
                exe: ::platform::window_info::process_exe(p.hwnd),
                fullscreen: ::platform::window_info::fullscreen_busy(),
                class: ::platform::window_info::class_name(p.hwnd),
            },
        };
        if let Err(why) = select_filter(p.kind, &scene, &cfg) {
            self.ignore(p.kind, why, Some(p.started.elapsed().as_secs_f64() * 1000.));
            cx.notify();
            return;
        }
        let popout = cfg.sensitivity.popout();
        // 出图标的两档:先只用 UI 自动化;读不到的,等点了图标再模拟复制(D3)
        let copy_now = popout == Popout::Direct && cfg.copy_fallback;
        let opts = ReadOptions::new(!skip_uia(), copy_now, Some(p.at));
        let uia = self.select.uia.clone();
        let fake = p.fake.clone();
        let task = cx.background_spawn(async move { run_read(fake.as_ref(), uia, opts) });
        let (kind, at, started) = (p.kind, p.at, p.started);
        let fake = p.fake;
        let copy_later = popout != Popout::Direct && cfg.copy_fallback;
        cx.spawn(async move |this, cx| {
            let (read, restore) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.after_read(token, kind, at, started, read, restore, popout, copy_later, fake, cx)
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn after_read(
        &mut self,
        token: u64,
        kind: &'static str,
        at: (i32, i32),
        started: Instant,
        read: Read,
        restore: Restore,
        popout: Popout,
        copy_later: bool,
        fake: Option<FakeTrigger>,
        cx: &mut Context<Self>,
    ) {
        let ms = Some(started.elapsed().as_secs_f64() * 1000.);
        let has_translator = !self.store.translator_tabs().is_empty();
        match read {
            Read::Ignored(why @ ("no_uia" | "uia_timeout")) if copy_later => {
                // 先出图标,点了再模拟复制
                self.select.last = Some(json!({"kind": kind, "outcome": "icon", "method": null, "chars": 0, "ms": ms, "uia": why}));
                self.show_icon(token, kind, at, None, fake, popout, cx);
            }
            Read::Ignored(why) => self.ignore(kind, why, ms),
            Read::Text { text, method } => match after_clean(&text, has_translator) {
                Err(why) => self.ignore(kind, why, ms),
                Ok(sel) => {
                    self.select.last = Some(json!({
                        "kind": kind,
                        "outcome": if popout == Popout::Direct { "popup" } else { "icon" },
                        "method": method,
                        "chars": sel.text().chars().count(),
                        "ms": ms,
                        "restore": format!("{restore:?}"),
                    }));
                    if popout == Popout::Direct {
                        self.show_select_popup(sel, kind, at, cx);
                    } else {
                        self.show_icon(token, kind, at, Some(sel), fake, popout, cx);
                    }
                }
            },
        }
        cx.notify();
    }

    fn show_select_popup(&mut self, sel: Selection, kind: &str, at: (i32, i32), cx: &mut Context<Self>) {
        let opts = ShowOpts { origin: Origin::from_gesture(kind), activate: false };
        self.show_popup(sel, Some(at), crate::debug::recorder::now_ms(), opts, cx);
    }

    // ---------------- 小图标(D3,A-18) ----------------

    #[allow(clippy::too_many_arguments)]
    fn show_icon(
        &mut self,
        token: u64,
        kind: &'static str,
        at: (i32, i32),
        selection: Option<Selection>,
        fake: Option<FakeTrigger>,
        popout: Popout,
        cx: &mut Context<Self>,
    ) {
        let Some(icon) = &self.select.icon else { return };
        let mon = ::platform::screen::monitor_at(at.0, at.1);
        let size = (crate::select::ICON_SIZE * mon.scale).round() as i32;
        let offset = (crate::select::ICON_OFFSET * mon.scale).round() as i32;
        let w = mon.work;
        let work = Rect { left: w.left, top: w.top, right: w.right, bottom: w.bottom };
        let (x, y) = icon_position(at, size, offset, work);
        let radius = (self.look.theme.shape.control_radius * mon.scale).round() as i32;
        let tip = match &selection {
            Some(s) => format!("查询「{}」", s.text().chars().take(20).collect::<String>()),
            None => "查询选中的文字".to_string(),
        };
        icon.show_at(x, y, size, radius, to_rgb(self.look.accent), to_rgb(self.look.accent_on), &tip);
        self.select.icon_shown = Some(IconShown {
            token,
            kind,
            at,
            selection,
            fake,
            rect: Rect { left: x, top: y, right: x + size, bottom: y + size },
            hovered: false,
            popout,
        });
        // 4 秒内没被停留或点击就消失
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::select::ICON_LIFETIME).await;
            let _ = this.update(cx, |this, cx| {
                if this.select.icon_shown.as_ref().is_some_and(|s| s.token == token && !s.hovered) {
                    this.hide_icon();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn hide_icon(&mut self) {
        if self.select.icon_shown.take().is_some()
            && let Some(icon) = &self.select.icon
        {
            icon.hide();
        }
    }

    /// 图标的点击、停留、离开(真实的鼠标或调试接口的 `select_icon`)
    pub(crate) fn on_icon_event(&mut self, e: IconEvent, cx: &mut Context<Self>) {
        let Some(shown) = self.select.icon_shown.as_mut() else { return };
        match e {
            IconEvent::Click => self.icon_go(cx),
            IconEvent::Hover => {
                shown.hovered = true;
                if shown.popout == Popout::IconHover {
                    let token = shown.token;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(crate::select::ICON_HOVER).await;
                        let _ = this.update(cx, |this, cx| {
                            if this.select.icon_shown.as_ref().is_some_and(|s| s.token == token && s.hovered) {
                                this.icon_go(cx);
                            }
                        });
                    })
                    .detach();
                }
            }
            IconEvent::Leave => {
                shown.hovered = false;
                // 离开之后再给它 4 秒
                let token = shown.token;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(crate::select::ICON_LIFETIME).await;
                    let _ = this.update(cx, |this, _| {
                        if this.select.icon_shown.as_ref().is_some_and(|s| s.token == token && !s.hovered) {
                            this.hide_icon();
                        }
                    });
                })
                .detach();
            }
        }
    }

    /// 图标被点了(或停够了):弹框;文字还没拿到的,现在模拟复制(焦点仍在原程序,选区还在)
    fn icon_go(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.select.icon_shown.take() else { return };
        if let Some(icon) = &self.select.icon {
            icon.hide();
        }
        let (kind, at) = (shown.kind, shown.at);
        if let Some(sel) = shown.selection {
            self.show_select_popup(sel, kind, at, cx);
            return;
        }
        let opts = ReadOptions::new(false, true, Some(at));
        let fake = shown.fake;
        let task = cx.background_spawn(async move { run_copy(fake.as_ref(), opts) });
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            let (read, restore) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.after_read(0, kind, at, started, read, restore, Popout::Direct, false, None, cx)
            });
        })
        .detach();
    }

    // ---------------- 取词组合键(D5,K-07) ----------------

    /// 按快捷键表注册(或注销)取词组合键。注册失败时返回原因(被别的程序占用)。
    pub(crate) fn apply_hotkey(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.select.hotkey = None;
        self.select.hotkey_error = None;
        let Some(combo) = self.shortcuts.hotkey().cloned() else {
            cx.notify();
            return Ok(());
        };
        let Some(vk) = ::platform::hotkey::vk_of(&combo.key) else {
            return Err("取词组合键要用字母、数字或 F1 ~ F12".into());
        };
        let keys = ::platform::hotkey::Keys { ctrl: combo.ctrl, alt: combo.alt, shift: combo.shift, vk };
        let Some(tx) = self.select.hotkey_tx.clone() else { return Ok(()) };
        match Hotkey::register(keys, move || {
            let _ = tx.try_send(());
        }) {
            Ok(h) => {
                self.select.hotkey = Some(h);
                cx.notify();
                Ok(())
            }
            Err(e) => {
                self.select.hotkey_error = Some(e.clone());
                cx.notify();
                Err(e)
            }
        }
    }

    /// 拿选中文字时用的 UI 自动化和"模拟复制"开关(AI 改句的快捷键也用)
    pub(crate) fn read_tools(&self) -> (Option<Uia>, bool) {
        let uia = if skip_uia() {
            None
        } else {
            self.select.uia.clone()
        };
        (
            uia.or_else(|| Uia::start().ok()),
            self.settings.select_copy_fallback,
        )
    }

    /// 按了取词组合键:等修饰键松开(最多 1 秒),拿选中的文字,弹框(与 Ctrl+C+C 一样抢前台)
    fn hotkey_pressed(&mut self, cx: &mut Context<Self>) {
        let uia = if skip_uia() { None } else { self.select.uia.clone() };
        let uia = uia.or_else(|| Uia::start().ok());
        let copy = self.settings.select_copy_fallback;
        let at = ::platform::screen::cursor_pos();
        let started = Instant::now();
        let task = cx.background_spawn(async move {
            let t = Instant::now();
            while ::platform::hook::modifiers_down() && t.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(10));
            }
            run_read(None, uia, ReadOptions::new(true, copy, Some(at)))
        });
        cx.spawn(async move |this, cx| {
            let (read, _) = task.await;
            let _ = this.update(cx, |this, cx| {
                let ms = Some(started.elapsed().as_secs_f64() * 1000.);
                let has_translator = !this.store.translator_tabs().is_empty();
                match read {
                    Read::Ignored(why) => this.ignore("hotkey", why, ms),
                    Read::Text { text, method } => match crate::select::after_clean(&text, true) {
                        Err(why) => this.ignore("hotkey", why, ms),
                        Ok(sel) => {
                            let _ = has_translator;
                            this.select.last = Some(json!({"kind": "hotkey", "outcome": "popup", "method": method, "chars": sel.text().chars().count(), "ms": ms}));
                            let opts = ShowOpts { origin: Origin::Hotkey, activate: true };
                            this.show_popup(sel, Some(at), crate::debug::recorder::now_ms(), opts, cx);
                        }
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------------- 设置页(D4) ----------------

    fn add_excluded_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.select.excluded_input.clone() else { return };
        let text = input.read(cx).value().to_string();
        let mut list = self.settings.select_excluded.clone();
        match crate::select::add_excluded(&mut list, &text) {
            Ok(_) => {
                self.select.excluded_error = None;
                input.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.set_select(None, None, None, None, Some(list), cx);
            }
            Err(e) => {
                self.select.excluded_error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    /// 设置 · 快捷键与取词 的"鼠标取词"一节
    pub(crate) fn render_select_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.settings;
        let on = s.select_double || s.select_drag;
        let sens = Sensitivity::from_setting(&s.select_sensitivity);
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let row = || h_flex().py_3().gap_4().items_center();
        let label = |title: &'static str, hint: String| {
            v_flex()
                .flex_1()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_xs().text_color(look.paper_muted).child(hint))
        };
        v_flex()
            .gap_1()
            .child(div().text_sm().text_color(look.paper_muted).child(
                "在别的程序里双击一个词、或拖选一段文字就取词。弹出的框不抢焦点,原程序可以接着打字;点框外或按键就关。",
            ))
            .when_some(self.select.hook_error.clone(), |el, e| {
                el.child(div().text_xs().text_color(danger).child(format!("鼠标取词不可用:{e}")))
            })
            .child(
                row().child(label("双击取词", "在别的程序里双击一个单词就查".into())).child(
                    Switch::new("select-double")
                        .checked(s.select_double)
                        .on_click(cx.listener(|this, v: &bool, _, cx| this.set_select(Some(*v), None, None, None, None, cx))),
                ),
            )
            .child(
                row().child(label("划词取词", "在别的程序里拖选文字就查".into())).child(
                    Switch::new("select-drag")
                        .checked(s.select_drag)
                        .on_click(cx.listener(|this, v: &bool, _, cx| this.set_select(None, Some(*v), None, None, None, cx))),
                ),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(label("灵敏度", sens.hint().into()))
                    .child(h_flex().gap_1().children(Sensitivity::ALL.into_iter().map(|v| {
                        Button::new(SharedString::from(format!("select-sens-{}", v.slug())))
                            .small()
                            .label(v.label())
                            .when_else(v == sens, |b| b.primary(), |b| b.ghost())
                            .disabled(!on)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_select(None, None, Some(v), None, None, cx)))
                    }))),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(label(
                        "读不到选中的文字时,模拟一次复制",
                        "会暂时用到剪贴板,读完恢复原样;命令行窗口里不会这样做".into(),
                    ))
                    .child(
                        Switch::new("select-copy")
                            .checked(s.select_copy_fallback)
                            .disabled(!on)
                            .on_click(cx.listener(|this, v: &bool, _, cx| this.set_select(None, None, None, Some(*v), None, cx))),
                    ),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                v_flex()
                    .py_3()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("不在这些程序里取词"))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .children(s.select_excluded.iter().enumerate().map(|(i, exe)| {
                                let exe = exe.clone();
                                h_flex()
                                    .pl_2()
                                    .gap_0p5()
                                    .items_center()
                                    .rounded(look.radius)
                                    .border_1()
                                    .border_color(look.paper_line)
                                    .text_sm()
                                    .child(exe.clone())
                                    .child(
                                        Button::new(("select-excluded-remove", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(gpui_kit::assets::IconName::X))
                                            .disabled(!on)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let list: Vec<String> =
                                                    this.settings.select_excluded.iter().filter(|e| **e != exe).cloned().collect();
                                                this.set_select(None, None, None, None, Some(list), cx);
                                            })),
                                    )
                            }))
                            .when_some(self.select.excluded_input.clone(), |el, input| {
                                el.child(div().w(px(220.)).child(Input::new(&input).small().disabled(!on))).child(
                                    Button::new("select-excluded-add")
                                        .small()
                                        .ghost()
                                        .label("添加")
                                        .disabled(!on)
                                        .on_click(cx.listener(|this, _, window, cx| this.add_excluded_from_input(window, cx))),
                                )
                            }),
                    )
                    .when_some(self.select.excluded_error.clone(), |el, e| el.child(div().text_xs().text_color(danger).child(e))),
            )
            // 两个开关都关时整块变灰(D4)
            .when(!on, |el| el.opacity(0.85))
    }

    // ---------------- 调试状态 ----------------

    /// 调试状态的 `select`(D10)
    pub(crate) fn select_state(&self) -> Value {
        let s = &self.settings;
        let w = self.select.watcher.as_ref();
        let timing = w.map(|w| w.timing());
        json!({
            "double": s.select_double,
            "drag": s.select_drag,
            "sensitivity": Sensitivity::from_setting(&s.select_sensitivity).slug(),
            "copy_fallback": s.select_copy_fallback,
            "excluded": s.select_excluded,
            "mouse_hook": w.is_some(),
            "hook_error": self.select.hook_error,
            "uia_error": self.select.uia_error,
            "hook_events": w.map(MouseWatcher::events),
            "hook_keys": w.map(MouseWatcher::keys),
            "not_ibeam": w.map(MouseWatcher::not_ibeam),
            "hook_us": timing.map(|t| json!({"median": t.median_us, "p99": t.p99_us, "max": t.max_us})),
            "gestures": self.select.gestures,
            "hook_gestures": w.map(MouseWatcher::gestures),
            "ignored": self.select.ignored,
            "last": self.select.last,
            "pending": self.select.pending.is_some(),
            "icon": {
                "visible": self.select.icon_shown.is_some(),
                "rect": self.select.icon_shown.as_ref().map(|i| json!({"x": i.rect.left, "y": i.rect.top, "width": i.rect.right - i.rect.left, "height": i.rect.bottom - i.rect.top})),
                "text": self.select.icon_shown.as_ref().map(|i| i.selection.as_ref().map(|s| s.text().to_string())),
                "window_visible": self.select.icon.as_ref().map(SelectIcon::visible),
            },
            "injected_keys": ::platform::input::injected_keys(),
            "skip_uia": skip_uia(),
            "uia_probe": PROBE.lock().ok().and_then(|g| g.clone()),
            "last_uia": LAST_UIA.lock().ok().and_then(|g| g.clone()).map(|(r, ms)| json!({"result": r, "ms": ms})),
        })
    }

    /// 调试状态的 `capture.hotkey`
    pub(crate) fn hotkey_state(&self) -> Value {
        json!({
            "keys": self.shortcuts.hotkey().map(crate::shortcuts::Combo::to_gpui),
            "registered": self.select.hotkey.is_some(),
            "error": self.select.hotkey_error,
        })
    }
}
