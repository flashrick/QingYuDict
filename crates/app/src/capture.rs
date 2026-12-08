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
}

/// 前台窗口变成 `foreground` 之后要关掉哪些框(D4):已显示、未固定、不是前台窗口的。
/// 前台为 0(切换途中)时一个都不关。
pub(crate) fn popups_to_close(popups: &[PopupInfo], foreground: isize) -> Vec<u64> {
    if foreground == 0 {
        return Vec::new();
    }
    popups.iter().filter(|p| p.shown && !p.pinned && p.hwnd != foreground).map(|p| p.id).collect()
}

/// 快捷取词的计数(调试状态的 `capture`)
#[derive(Debug, Default)]
pub(crate) struct CaptureStats {
    pub ignored: u64,
    pub last_trigger: Option<Value>,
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
            while fg_rx.recv().await.is_ok() {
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
            Outcome::Show(s) => self.show_popup(s, at, trigger_ms, crate::popup::ShowOpts::CTRL_CC, cx),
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
    pub(crate) fn show_popup(
        &mut self,
        selection: Selection,
        at: Option<(i32, i32)>,
        trigger_ms: Option<f64>,
        opts: crate::popup::ShowOpts,
        cx: &mut Context<Self>,
    ) {
        let (popup, from_spare) = match self.spare.take() {
            Some(p) => (Some(p), true),
            None => (self.create_popup(cx), false),
        };
        let Some(popup) = popup else { return };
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
    }

    pub(crate) fn on_foreground(&mut self, foreground: isize, cx: &mut Context<Self>) {
        // 双击和划词:等待中的手势作废、小图标消失(第 10 阶段 A-06、A-18)
        self.select_foreground_changed();
        if cfg!(debug_assertions) {
            eprintln!("[取词框] 前台窗口变为 {foreground:#x}");
        }
        let infos: Vec<PopupInfo> = self
            .popups
            .iter()
            .map(|p| {
                let v = p.view.read(cx);
                PopupInfo { id: p.id, shown: v.shown, pinned: v.pinned, hwnd: v.hwnd }
            })
            .collect();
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
    pub(crate) fn popup_closed(&mut self, id: u64) {
        self.popups.retain(|p| p.id != id);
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
        let Some(window) = self.own_window else { return };
        let this = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = this.update(cx, |m, cx| m.reveal(Some(View::Settings(tab)), window, cx));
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
            "last_trigger": self.capture_stats.last_trigger,
            "hotkey": self.hotkey_state(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{FakeClipboard, Outcome, PopupInfo, popups_to_close, take_selection};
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
        let p = |id, shown, pinned, hwnd| PopupInfo { id, shown, pinned, hwnd };
        let list = [p(1, true, false, 10), p(2, true, true, 20), p(3, false, false, 30), p(4, true, false, 40)];
        assert_eq!(popups_to_close(&list, 99), vec![1, 4], "固定的、备用的不关");
        assert_eq!(popups_to_close(&list, 10), vec![4], "前台是它自己时不关它");
        assert!(popups_to_close(&list, 0).is_empty(), "前台为 0 时一个都不关");
        let ab = [p(1, true, true, 10), p(2, true, false, 20)];
        assert_eq!(popups_to_close(&ab, 10), vec![2], "前台为固定的 A:只关 B");
    }
}
