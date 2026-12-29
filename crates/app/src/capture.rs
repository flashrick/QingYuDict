//! 快捷取词:Ctrl+C+C 检测、读选中内容、取词框的预创建与显示、点击框外关闭。
//! 做法的依据见架构文档 7.3.1;第 6 阶段的修改见 D2、D4。

use std::time::{Duration, Instant};

use ::platform::{ForegroundWatcher, KeyboardWatcher, Trigger, clipboard};
use gpui_kit::*;
use serde_json::{Value, json};

use crate::popup::{INITIAL_HEIGHT, POPUP_WIDTH, Popup};
use crate::selection::{Selection, clean_selection};
use crate::settings_page::SettingsTab;
use crate::window::{MainWindow, View};

/// 主窗口持有的一个取词框。
pub(crate) struct PopupRef {
    pub id: u64,
    pub window: AnyWindowHandle,
    pub view: Entity<Popup>,
}

/// Ctrl+C+C 之后等目标程序完成复制的最长时间
pub(crate) const CLIPBOARD_WAIT: Duration = Duration::from_millis(400);
/// 用掉备用框之后,隔多久补建下一个
const REFILL_DELAY: Duration = Duration::from_millis(400);
/// 收到"前台窗口变化"后,等多久再去确认真正的前台窗口
const FOREGROUND_SETTLE: Duration = Duration::from_millis(50);

/// 读剪贴板的来源:系统剪贴板,或测试和调试接口用的假剪贴板。
pub(crate) trait ClipboardSource {
    fn sequence(&self) -> u32;
    /// 没有文本格式时为 `Ok(None)`;剪贴板打不开时为 `Err`
    fn read_text(&self) -> Result<Option<String>, clipboard::Busy>;
}

pub(crate) struct SystemClipboard;

impl ClipboardSource for SystemClipboard {
    fn sequence(&self) -> u32 {
        clipboard::sequence()
    }
    fn read_text(&self) -> Result<Option<String>, clipboard::Busy> {
        clipboard::read_text()
    }
}

/// 内存里的假剪贴板:序号从 0 开始,`changed` 为真时过 `delay` 之后变成 1。
/// 不碰系统剪贴板(A-05)。
#[derive(Debug, Clone)]
pub(crate) struct FakeClipboard {
    pub text: String,
    pub changed: bool,
    pub delay: Duration,
    pub has_text: bool,
    pub busy: bool,
    pub start: Instant,
}

impl FakeClipboard {
    pub fn new(text: &str) -> Self {
        Self { text: text.into(), changed: true, delay: Duration::ZERO, has_text: true, busy: false, start: Instant::now() }
    }
}

impl ClipboardSource for FakeClipboard {
    fn sequence(&self) -> u32 {
        u32::from(self.changed && self.start.elapsed() >= self.delay)
    }
    fn read_text(&self) -> Result<Option<String>, clipboard::Busy> {
        if self.busy {
            Err(clipboard::Busy)
        } else {
            Ok(self.has_text.then(|| self.text.clone()))
        }
    }
}

/// 一次触发的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Show(Selection),
    /// 不弹框,附原因:`unchanged`(序号没变)、`no_text`(复制的不是文字)、
    /// `busy`(剪贴板打不开)、`empty`(清理后什么都没有)
    Ignored(&'static str),
}

/// 等剪贴板序号变化 → 读文本 → 清理(D2)。在后台线程上调用,会阻塞最多 `timeout`。
pub(crate) fn take_selection(seq_before: u32, source: &dyn ClipboardSource, timeout: Duration) -> Outcome {
    let start = Instant::now();
    while source.sequence() == seq_before {
        if start.elapsed() >= timeout {
            return Outcome::Ignored("unchanged");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    match source.read_text() {
        Err(_) => Outcome::Ignored("busy"),
        Ok(None) => Outcome::Ignored("no_text"),
        Ok(Some(text)) => clean_selection(&text).map_or(Outcome::Ignored("empty"), Outcome::Show),
    }
}

/// 点击框外关闭的判定用到的一个框的情况
#[derive(Debug, Clone, Copy)]
pub(crate) struct PopupInfo {
    pub id: u64,
    pub shown: bool,
    pub pinned: bool,
    pub hwnd: isize,
    /// 前台变化时鼠标在这个框上
    pub under_cursor: bool,
}

/// 前台窗口变成 `foreground` 之后要关掉哪些框(D4):已显示、未固定、不是前台窗口、鼠标也不在它上面的。
/// 前台为 0(切换途中)时一个都不关。
///
/// 鼠标在框上时不关(第 15 阶段):点框里的词条区(WebView)时,前台可能先报成 WebView 自己的窗口,
/// 不是框,这时框不能关(用户实测:点 Chrome 扩展弹出的框,框就消失)。
pub(crate) fn popups_to_close(popups: &[PopupInfo], foreground: isize) -> Vec<u64> {
    if foreground == 0 {
        return Vec::new();
    }
    popups.iter().filter(|p| p.shown && !p.pinned && p.hwnd != foreground && !p.under_cursor).map(|p| p.id).collect()
}

/// 前台变成 `foreground` 时,哪些不抢焦点、还没被点过的框算作被点进去了:前台就是它。
/// 点词条区(WebView)不经过框的子类(不发 `WM_MOUSEACTIVATE` 给它),框到了前台时在这里补上"点过"(小验证 X3 的另一条路)。
pub(crate) fn popups_clicked_by_foreground(popups: &[(PopupInfo, bool)], foreground: isize) -> Vec<u64> {
    if foreground == 0 {
        return Vec::new();
    }
    popups.iter().filter(|(p, waiting)| p.shown && *waiting && p.hwnd == foreground).map(|(p, _)| p.id).collect()
}

/// 快捷取词的计数(调试状态的 `capture`)
#[derive(Debug, Default)]
pub(crate) struct CaptureStats {
    pub ignored: u64,
    pub last_trigger: Option<Value>,
    /// 因为和上一个框重复而没有弹的次数(第 15 阶段 D7)
    pub deduped: u64,
    /// 低级钩子被系统摘掉后重装的次数和最近一次的情况
    pub hook_reinstalls: u64,
    pub last_reinstall: Option<Value>,
}

/// 多久检查一次低级钩子还在不在
const HOOK_CHECK: Duration = Duration::from_secs(2);
/// 两次检查之间实际过去的时间比 `HOOK_CHECK` 多出这么多:程序被挂起过(睡眠、现代待机)
const HOOK_SUSPENDED_MS: u32 = 10_000;

/// 两次弹框算重复的时间(第 15 阶段 D7)
pub(crate) const DUPLICATE_WINDOW: Duration = Duration::from_millis(1500);

/// 这次弹框是不是上一次的重复(第 15 阶段 D7):同一次双击或划词,从 Chrome 扩展和程序自己的
/// 双击 / 划词取词两条路都来了。只看这两类来源之间、文字相同(不分大小写)、相隔 1.5 秒以内的;
/// 同一来源连着来的(用户自己又双击了一次)不算。
pub(crate) fn duplicate(
    prev_text: &str,
    prev: crate::popup::Origin,
    prev_at: Instant,
    text: &str,
    origin: crate::popup::Origin,
    now: Instant,
) -> bool {
    use crate::popup::Origin::{Browser, Double, Drag};
    let gesture = |o| matches!(o, Double | Drag);
    let pair = (prev == Browser && gesture(origin)) || (gesture(prev) && origin == Browser);
    pair && now.saturating_duration_since(prev_at) < DUPLICATE_WINDOW && prev_text.trim().eq_ignore_ascii_case(text.trim())
}

impl MainWindow {
    /// 启动快捷取词:订阅前台窗口变化(一直装着)、按设置装键盘钩子,并预创建一个备用取词框。
    pub(crate) fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.own_window = Some(window.window_handle());
        if cfg!(debug_assertions) {
            eprintln!("[主窗口] 窗口句柄 {:#x}", crate::popup::hwnd_of(window));
        }
        let (trigger_tx, trigger_rx) = async_channel::unbounded::<Trigger>();
        let (fg_tx, fg_rx) = async_channel::unbounded::<isize>();
        self.capture_channels = Some((trigger_tx, fg_tx.clone()));

        // Ctrl+C+C → 等剪贴板更新 → 读文本 → 清理 → 弹框
        cx.spawn(async move |this, cx| {
            while let Ok(trigger) = trigger_rx.recv().await {
                let at = crate::debug::recorder::now_ms();
                let outcome = cx
                    .background_spawn(async move {
                        take_selection(trigger.clipboard_seq_before, &SystemClipboard, CLIPBOARD_WAIT)
                    })
                    .await;
                if this.update(cx, |this, cx| this.capture_outcome(outcome, None, at, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // 前台窗口变了:关掉已显示、未固定、且不在前台的取词框。
        // 不直接用事件带来的窗口句柄:一个取词框销毁的过程中,系统会短暂地把它报成前台窗口,
        // 照此处理会把刚弹出的新框关掉。所以收到事件后稍等一下,等状态稳定,
        // 再问系统现在的前台窗口到底是谁;这期间积压的事件一并丢弃。
        cx.spawn(async move |this, cx| {
            while let Ok(raw) = fg_rx.recv().await {
                if cfg!(debug_assertions) {
                    eprintln!("[取词框] 前台事件 {raw:#x}");
                }
                cx.background_executor().timer(FOREGROUND_SETTLE).await;
                while fg_rx.try_recv().is_ok() {}
                let foreground = ::platform::screen::foreground_window();
                if this.update(cx, |this, cx| this.on_foreground(foreground, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // 前台事件与快捷取词的开关无关(G-06)
        match ForegroundWatcher::start(move |hwnd| {
            let _ = fg_tx.try_send(hwnd);
        }) {
            Ok(w) => self.fg_watcher = Some(w),
            Err(e) => self.set_status(format!("取词框不能自动关闭:{e}"), cx),
        }

        self.apply_capture_settings(cx);

        // 低级钩子的看门狗:系统睡眠唤醒后、或钩子回调超时被系统悄悄摘掉后,重装钩子
        cx.spawn(async move |this, cx| {
            let mut last = ::platform::hook::tick_now();
            loop {
                cx.background_executor().timer(HOOK_CHECK).await;
                let now = ::platform::hook::tick_now();
                let gap = now.wrapping_sub(last);
                last = now;
                let resumed = gap > HOOK_CHECK.as_millis() as u32 + HOOK_SUSPENDED_MS;
                if this.update(cx, |this, cx| this.check_hooks(resumed, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // 界面起来之后再预创建备用框,不拖慢启动
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, cx| this.prepare_spare(cx));
        })
        .detach();
    }

    /// 一次触发读完剪贴板之后:记下结果,需要时弹框。
    pub(crate) fn capture_outcome(
        &mut self,
        outcome: Outcome,
        at: Option<(i32, i32)>,
        trigger_ms: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let (kind, chars) = match &outcome {
            Outcome::Show(s) => (s.kind(), s.text().chars().count()),
            Outcome::Ignored(why) => (*why, 0),
        };
        self.capture_stats.last_trigger = Some(json!({"at_ms": trigger_ms, "outcome": kind, "chars": chars}));
        // Ctrl+C+C 来了:划词的小图标消失、等待中的手势作废(第 10 阶段 W-05)
        self.hide_icon();
        self.select_cancel_pending();
        match outcome {
            Outcome::Show(s) => {
                self.show_popup(s, at, trigger_ms, crate::popup::ShowOpts::CTRL_CC, cx);
            }
            Outcome::Ignored(_) => self.capture_stats.ignored += 1,
        }
    }

    /// 按当前设置装上或卸下键盘钩子。
    pub(crate) fn apply_capture_settings(&mut self, cx: &mut Context<Self>) {
        // Alt+C+C 用同一个间隔
        if let Some(w) = &self.ai.watcher {
            w.set_interval(self.settings.capture_interval_ms);
        }
        if !self.settings.capture_enabled {
            self.watcher = None;
            return;
        }
        if let Some(w) = &self.watcher {
            w.set_interval(self.settings.capture_interval_ms);
            return;
        }
        let Some((trigger_tx, _)) = self.capture_channels.clone() else { return };
        // 钩子线程上的回调只发消息,立即返回
        let watcher = KeyboardWatcher::start(self.settings.capture_interval_ms, move |t| {
            let _ = trigger_tx.try_send(t);
        });
        match watcher {
            Ok(w) => self.watcher = Some(w),
            Err(e) => self.set_status(format!("快捷取词不可用:{e}"), cx),
        }
    }

    /// 看门狗:`resumed` 为真(程序刚被挂起过)时全部重装,否则只重装像是被摘掉的。
    /// Ctrl+C+C、Alt+C+C 的键盘钩子和划词的鼠标钩子都在这里。
    pub(crate) fn check_hooks(&mut self, resumed: bool, cx: &mut Context<Self>) {
        let need = |stale: Option<bool>| stale.is_some_and(|s| resumed || s);
        let ctrl = need(self.watcher.as_ref().map(KeyboardWatcher::stale));
        let alt = need(self.ai.watcher.as_ref().map(KeyboardWatcher::stale));
        let mouse = need(self.select.watcher.as_ref().map(::platform::hook::MouseWatcher::stale));
        if !(ctrl || alt || mouse) {
            return;
        }
        if ctrl {
            self.watcher = None;
            self.apply_capture_settings(cx);
        }
        if alt {
            self.ai.watcher = None;
            self.apply_ai_alt_cc(cx);
        }
        if mouse {
            self.select.watcher = None;
            self.apply_select_settings(cx);
        }
        self.capture_stats.hook_reinstalls += 1;
        let why = if resumed { "resumed" } else { "stale" };
        self.capture_stats.last_reinstall = Some(json!({
            "at_ms": crate::debug::recorder::now_ms(),
            "why": why,
            "ctrl_cc": ctrl,
            "alt_cc": alt,
            "mouse": mouse,
        }));
        if cfg!(debug_assertions) {
            eprintln!("[钩子] 重装({why}):Ctrl+C+C {ctrl},Alt+C+C {alt},鼠标 {mouse}");
        }
    }

    pub(crate) fn set_capture_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings.capture_enabled = enabled;
        self.apply_capture_settings(cx);
        self.sync_tray();
        self.save_settings(cx);
        cx.notify();
    }

    /// 两次按 C 的最长间隔。不在 300 ~ 1000 毫秒时取最近的边界。
    pub(crate) fn set_capture_interval(&mut self, ms: u32, cx: &mut Context<Self>) {
        let range = settings::CAPTURE_INTERVAL_RANGE;
        self.settings.capture_interval_ms = ms.clamp(*range.start(), *range.end());
        self.apply_capture_settings(cx);
        self.save_settings(cx);
        cx.notify();
    }

    /// 隐藏着创建一个取词框。窗口和里面的 WebView 都不抢焦点。
    fn create_popup(&mut self, cx: &mut Context<Self>) -> Option<PopupRef> {
        let id = self.next_popup;
        self.next_popup += 1;
        let (store, pool, main) = (self.store.clone(), self.pool.clone(), cx.weak_entity());
        let (min_w, min_h) = ::platform::screen::POPUP_MIN_SIZE;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(POPUP_WIDTH), px(INITIAL_HEIGHT)),
            ))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            // 可以拖边框改大小(用户实测 2026-11-14 的要求);拖过之后不再按内容自动调高度
            is_resizable: true,
            // 拖顶栏中间的文字区移动整个框(G-03)
            is_movable: true,
            is_minimizable: false,
            window_min_size: Some(size(px(min_w), px(min_h))),
            ..Default::default()
        };
        let mut view = None;
        let window = cx.open_window(options, |window, cx| {
            let v = cx.new(|cx| Popup::new(id, store, pool, main, window, cx));
            view = Some(v.clone());
            cx.new(|cx| gpui_kit::base::Root::new(v, window, cx))
        });
        match (window, view) {
            (Ok(w), Some(view)) => {
                // 点进不抢焦点的框时激活它(第 10 阶段 C-10)
                ::platform::window_info::install_activate_on_click(view.read(cx).hwnd);
                Some(PopupRef { id, window: w.into(), view })
            }
            (Err(e), _) => {
                self.set_status(format!("创建取词框失败:{e}"), cx);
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

    /// 弹出一个取词框显示选中的内容。每次触发都另开一个新框。
    /// `at` 代替鼠标位置(调试接口);`trigger_ms` 是触发的时刻(计时用)。
    /// 同一次双击从 Chrome 扩展和程序自己的双击取词两条路来时,只弹第一个(第 15 阶段 D7),返回 `false`。
    pub(crate) fn show_popup(
        &mut self,
        selection: Selection,
        at: Option<(i32, i32)>,
        trigger_ms: Option<f64>,
        opts: crate::popup::ShowOpts,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        if let Some((text, origin, when)) = &self.last_shown
            && duplicate(text, *origin, *when, selection.text(), opts.origin, now)
        {
            self.capture_stats.deduped += 1;
            return false;
        }
        self.last_shown = Some((selection.text().to_string(), opts.origin, now));
        let (popup, from_spare) = match self.spare.take() {
            Some(p) => (Some(p), true),
            None => (self.create_popup(cx), false),
        };
        let Some(popup) = popup else { return false };
        let (window, view) = (popup.window, popup.view.clone());
        self.popups.push(popup);
        // 放到下一轮:窗口刚创建时不能在同一次更新里再借用它
        cx.spawn(async move |this, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                view.update(cx, |p, cx| p.present(selection, at, trigger_ms, from_spare, opts, window, cx))
            });
            cx.background_executor().timer(REFILL_DELAY).await;
            let _ = this.update(cx, |this, cx| this.prepare_spare(cx));
        })
        .detach();
        true
    }

    pub(crate) fn on_foreground(&mut self, foreground: isize, cx: &mut Context<Self>) {
        // 双击和划词:等待中的手势作废、小图标消失(第 10 阶段 A-06、A-18)
        self.select_foreground_changed();
        if cfg!(debug_assertions) {
            eprintln!("[取词框] 前台窗口变为 {foreground:#x}");
        }
        let cursor = ::platform::screen::cursor_pos();
        let infos: Vec<(PopupInfo, bool)> = self
            .popups
            .iter()
            .map(|p| {
                let v = p.view.read(cx);
                let under_cursor = ::platform::screen::window_rect(v.hwnd)
                    .is_some_and(|r| cursor.0 >= r.left && cursor.0 < r.right && cursor.1 >= r.top && cursor.1 < r.bottom);
                (PopupInfo { id: p.id, shown: v.shown, pinned: v.pinned, hwnd: v.hwnd, under_cursor }, v.noactivate && !v.clicked)
            })
            .collect();
        for id in popups_clicked_by_foreground(&infos, foreground) {
            if let Some(p) = self.popups.iter().find(|p| p.id == id) {
                p.view.update(cx, |v, cx| {
                    v.clicked = true;
                    // 同子类:从此与 Ctrl+C+C 的框一样,可以激活
                    ::platform::window_info::set_no_activate(v.hwnd, false);
                    cx.notify();
                });
            }
        }
        let infos: Vec<PopupInfo> = infos.into_iter().map(|(p, _)| p).collect();
        let close = popups_to_close(&infos, foreground);
        for p in self.popups.iter().filter(|p| close.contains(&p.id)) {
            let (window, view) = (p.window, p.view.clone());
            cx.spawn(async move |_, cx| {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.close(window, cx)));
            })
            .detach();
        }
    }

    /// 取词框关闭后由它自己回报。
    pub(crate) fn popup_closed(&mut self, id: u64, cx: &mut Context<Self>) {
        self.popups.retain(|p| p.id != id);
        // Chrome 扩展的框都关了:为它装的鼠标钩子卸下(第 15 阶段)
        if self.select.hold
            && !self.popups.iter().any(|p| {
                let v = p.view.read(cx);
                v.origin == crate::popup::Origin::Browser && v.noactivate && !v.clicked
            })
        {
            self.select.hold = false;
            self.apply_select_settings(cx);
        }
    }

    /// 主题变了:通知所有取词框(包括备用的)。
    pub(crate) fn popups_theme_changed(&mut self, cx: &mut Context<Self>) {
        let views: Vec<Entity<Popup>> = self.popups.iter().chain(self.spare.iter()).map(|p| p.view.clone()).collect();
        for v in views {
            v.update(cx, |p, cx| p.theme_changed(cx));
        }
    }

    /// 词典变了(D6):已显示的取词框重查,备用框重新载入。放到下一轮,在各自的窗口里做。
    pub(crate) fn popups_library_changed(&mut self, cx: &mut Context<Self>) {
        let targets: Vec<(AnyWindowHandle, Entity<Popup>)> =
            self.popups.iter().chain(self.spare.iter()).map(|p| (p.window, p.view.clone())).collect();
        for (window, view) in targets {
            cx.spawn(async move |_, cx| {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |p, cx| p.library_changed(window, cx)));
            })
            .detach();
        }
    }

    /// 取词框里点了"去设置":把主窗口带到前面(主窗口在托盘里时也一样),进入那一页设置。
    pub(crate) fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.in_own_window(cx, move |m, window, cx| m.reveal(Some(View::Settings(tab)), window, cx));
    }

    /// 取词框里点了"分析":把主窗口带到前面,到分析页分析这段原文。
    pub(crate) fn analyze_from_popup(&mut self, text: String, cx: &mut Context<Self>) {
        self.in_own_window(cx, move |m, window, cx| {
            m.reveal(None, window, cx);
            m.analyze_text(&text, window, cx);
        });
    }

    /// 在主窗口里做一件要用到 `Window` 的事:放到下一轮(调用时手上只有取词框的窗口)
    fn in_own_window(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let Some(window) = self.own_window else { return };
        let this = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = this.update(cx, |m, cx| f(m, window, cx));
            });
        })
        .detach();
    }

    /// 固定最近弹出的取词框(调试接口的 `pin_popup`)。
    pub(crate) fn pin_last_popup(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.popups.last() {
            let view = p.view.clone();
            cx.spawn(async move |_, cx| {
                view.update(cx, |p, cx| p.set_pinned(true, cx));
            })
            .detach();
        }
    }

    /// 调试状态的 `capture`
    pub(crate) fn capture_state(&self) -> Value {
        json!({
            "enabled": self.settings.capture_enabled,
            "interval_ms": self.settings.capture_interval_ms,
            "hook": self.watcher.is_some(),
            "foreground_hook": self.fg_watcher.is_some(),
            "events": self.watcher.as_ref().map(KeyboardWatcher::events_seen),
            "triggers": self.watcher.as_ref().map(KeyboardWatcher::triggers),
            "ignored": self.capture_stats.ignored,
            "deduped": self.capture_stats.deduped,
            "last_trigger": self.capture_stats.last_trigger,
            "hook_reinstalls": self.capture_stats.hook_reinstalls,
            "last_reinstall": self.capture_stats.last_reinstall,
            "hotkey": self.hotkey_state(),
        })
    }
}

#[cfg(test)]
mod tests {
    /// 第 15 阶段 D7:只有扩展和双击 / 划词之间、1.5 秒内、文字相同的算重复
    #[test]
    fn d7_duplicate() {
        use crate::popup::Origin::*;
        let t0 = Instant::now();
        let soon = t0 + Duration::from_millis(400);
        let late = t0 + Duration::from_millis(1600);
        assert!(duplicate("study", Double, t0, "Study", Browser, soon));
        assert!(duplicate("study", Browser, t0, "study", Double, soon));
        assert!(duplicate("give up", Browser, t0, "give up", Drag, soon));
        assert!(!duplicate("study", Double, t0, "study", Browser, late));
        assert!(!duplicate("study", Double, t0, "studies", Browser, soon));
        assert!(!duplicate("study", Browser, t0, "study", Browser, soon));
        assert!(!duplicate("study", Double, t0, "study", Double, soon));
        assert!(!duplicate("study", CtrlCc, t0, "study", Browser, soon));
        assert!(!duplicate("study", Browser, t0, "study", Hotkey, soon));
    }

    use std::time::{Duration, Instant};

    use super::{FakeClipboard, Outcome, PopupInfo, duplicate, popups_clicked_by_foreground, popups_to_close, take_selection};
    use crate::selection::Selection;

    const WAIT: Duration = super::CLIPBOARD_WAIT;

    #[test]
    fn a08_take_selection() {
        // 400 毫秒内序号不变
        let t = Instant::now();
        let fake = FakeClipboard { changed: false, ..FakeClipboard::new("running") };
        assert_eq!(take_selection(0, &fake, WAIT), Outcome::Ignored("unchanged"));
        assert!(t.elapsed() >= WAIT);
        // 第 150 毫秒序号变了
        let fake = FakeClipboard { delay: Duration::from_millis(150), ..FakeClipboard::new("running") };
        let t = Instant::now();
        assert_eq!(take_selection(0, &fake, WAIT), Outcome::Show(Selection::Lookup("running".into())));
        let ms = t.elapsed().as_millis();
        assert!((150..400).contains(&ms), "{ms}");
        // 复制的是图片
        let fake = FakeClipboard { has_text: false, ..FakeClipboard::new("") };
        assert_eq!(take_selection(0, &fake, WAIT), Outcome::Ignored("no_text"));
        // 剪贴板一直被占用
        let fake = FakeClipboard { busy: true, ..FakeClipboard::new("x") };
        assert_eq!(take_selection(0, &fake, WAIT), Outcome::Ignored("busy"));
        // 只有空白
        assert_eq!(take_selection(0, &FakeClipboard::new(" \r\n\t "), WAIT), Outcome::Ignored("empty"));
        // 6000 字:清理之后取前 5000 字
        let Outcome::Show(s) = take_selection(0, &FakeClipboard::new(&"a".repeat(6000)), WAIT) else { panic!() };
        assert_eq!(s.text().chars().count(), 5000);
    }

    #[test]
    fn a13_popups_to_close() {
        let p = |id, shown, pinned, hwnd| PopupInfo { id, shown, pinned, hwnd, under_cursor: false };
        let list = [p(1, true, false, 10), p(2, true, true, 20), p(3, false, false, 30), p(4, true, false, 40)];
        assert_eq!(popups_to_close(&list, 99), vec![1, 4], "固定的、备用的不关");
        assert_eq!(popups_to_close(&list, 10), vec![4], "前台是它自己时不关它");
        assert!(popups_to_close(&list, 0).is_empty(), "前台为 0 时一个都不关");
        let ab = [p(1, true, true, 10), p(2, true, false, 20)];
        assert_eq!(popups_to_close(&ab, 10), vec![2], "前台为固定的 A:只关 B");
        // 第 15 阶段:鼠标在框上(点了框里的 WebView,前台报成别的窗口)时不关它
        let under = [PopupInfo { under_cursor: true, ..p(1, true, false, 10) }, p(4, true, false, 40)];
        assert_eq!(popups_to_close(&under, 77), vec![4], "鼠标在 1 上:只关 4");
    }

    /// 第 15 阶段:点进不抢焦点的框的词条区,框到了前台,算作点过
    #[test]
    fn x3_clicked_by_foreground() {
        let p = |id, hwnd, under_cursor| PopupInfo { id, shown: true, pinned: false, hwnd, under_cursor };
        let list = [(p(1, 10, false), true), (p(2, 20, true), true), (p(3, 30, false), true), (p(4, 40, true), false)];
        assert_eq!(popups_clicked_by_foreground(&list, 10), vec![1], "前台是 1;鼠标在 2 上不算(它没到前台,算点过就关不掉了)");
        assert!(popups_clicked_by_foreground(&list, 99).is_empty(), "前台是别的:一个都不算");
        assert!(popups_clicked_by_foreground(&list, 40).is_empty(), "4 已经点过");
        assert!(popups_clicked_by_foreground(&list, 0).is_empty());
    }
}
