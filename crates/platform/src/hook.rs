//! 低级键盘钩子:只观察、不拦截,用来检测 Ctrl+C+C;以及"前台窗口变化"的系统事件。
//!
//! 两者各自一个专用线程(钩子和事件的回调在安装它们的线程里执行,该线程必须有消息循环)。
//! 前台事件与快捷取词的开关无关:关掉快捷取词后,已经打开的取词框仍要能"点击框外关闭"
//! (第 6 阶段 G-06),所以不放在键盘钩子的线程上。
//!
//! 回调里只做很少的事:更新判定状态机、计数、命中时调用 `on_trigger`。
//! 回调必须立即返回(通常只是往通道里发一条消息),
//! 否则系统会认为钩子无响应而把它摘掉。

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

use crate::detector::{Detector, Key, KeyEvent};
use crate::gesture::{Gesture, MouseEvent, MouseKind, Params, Recognizer};

/// 本程序注入的按键带的标记(`dwExtraInfo`,"QYDC";第 10 阶段 D2)。
/// 两个键盘钩子见到它都跳过:模拟复制的 Ctrl+C 不会和用户自己按的凑成 Ctrl+C+C(A-17)。
pub const INJECTED_MARK: usize = 0x5159_4443;

/// 按住哪个修饰键连按两下 C:Ctrl(Ctrl+C+C,取词)或 Alt(Alt+C+C,AI 改句)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Ctrl,
    Alt,
}

/// 一次 Ctrl+C+C(或 Alt+C+C)。
#[derive(Debug, Clone, Copy)]
pub struct Trigger {
    /// 按下 Ctrl 时的剪贴板序号。之后序号变了,说明这次确实复制出了内容。
    pub clipboard_seq_before: u32,
}

struct Shared {
    events: AtomicU64,
    triggers: AtomicU64,
    interval_ms: AtomicU32,
    life: Liveness,
}

// ---------------- 钩子是否还活着 ----------------
//
// 低级钩子的回调没有按时返回(系统刚从睡眠唤醒、机器很忙时常见),Windows 会把钩子悄悄摘掉,
// 不通知程序:界面一切正常,Ctrl+C+C 却再也没反应。程序只能自己看出来:系统记下的"最后一次输入"
// 比钩子最后见到的事件新了一截,说明这段输入钩子没收到。

/// 系统"最后一次输入"比钩子见到的新了多少毫秒,算钩子已经掉了
const LAG_MS: u32 = 1500;
/// 装上之后一个事件都没见过的钩子(键盘钩子在只用鼠标时就是这样),至少隔这么久才再判定一次,
/// 免得只动鼠标时每次检查都重装
const QUIET_RETRY_MS: u32 = 60_000;

/// 系统开机以来的毫秒数(与钩子事件、`GetLastInputInfo` 同一个时钟,约 49 天回绕;含睡眠的时间)
pub fn tick_now() -> u32 {
    // SAFETY: 无参数的查询
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }
}

/// 系统最后一次收到键盘或鼠标输入的时刻(`tick_now` 的时钟)。取不到时为 None。
pub fn last_input_tick() -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: 传入初始化好大小的结构体
    unsafe { GetLastInputInfo(&mut info) }.as_bool().then_some(info.dwTime)
}

/// 钩子该不该重装。时刻都是 `tick_now` 的时钟,按回绕处理。
pub(crate) fn hook_stale(last_input: u32, last_seen: u32, installed: u32, now: u32) -> bool {
    let lag = last_input.wrapping_sub(last_seen) as i32;
    if lag <= LAG_MS as i32 {
        return false;
    }
    let seen_any = last_seen != installed;
    seen_any || now.wrapping_sub(installed) >= QUIET_RETRY_MS
}

/// 钩子装上的时刻和最后见到事件的时刻
struct Liveness {
    installed: u32,
    last_seen: AtomicU32,
}

impl Liveness {
    fn new() -> Self {
        let now = tick_now();
        Self { installed: now, last_seen: AtomicU32::new(now) }
    }

    fn saw(&self, time: u32) {
        self.last_seen.store(time, Ordering::Relaxed);
    }

    fn stale(&self) -> bool {
        last_input_tick().is_some_and(|input| {
            hook_stale(input, self.last_seen.load(Ordering::Relaxed), self.installed, tick_now())
        })
    }
}

struct HookState {
    detector: Detector,
    shared: Arc<Shared>,
    on_trigger: Box<dyn Fn(Trigger)>,
    ctrl_held: bool,
    seq_at_ctrl_down: u32,
    hold: Hold,
}

type ForegroundCallback = Box<dyn Fn(isize)>;
pub(crate) type Cleanup = Box<dyn FnOnce()>;

thread_local! {
    static STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
    static FOREGROUND: RefCell<Option<ForegroundCallback>> = const { RefCell::new(None) };
}

/// 一个带消息循环的专用线程。丢弃时让它退出并等它结束。
pub(crate) struct LoopThread {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl LoopThread {
    /// `install` 在新线程上安装钩子;成功时返回一个清理函数。随后进入消息循环,
    /// 循环结束(收到 `WM_QUIT`)后调用清理函数。
    pub(crate) fn start(name: &str, install: impl FnOnce() -> Result<Cleanup, String> + Send + 'static) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let cleanup = match install() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                // SAFETY: 标准的消息循环。
                unsafe {
                    let _ = ready_tx.send(Ok(GetCurrentThreadId()));
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                cleanup();
            })
            .map_err(|e| format!("启动钩子线程失败: {e}"))?;
        let thread_id = ready_rx.recv().map_err(|_| "钩子线程意外退出".to_string())??;
        Ok(Self { thread_id, thread: Some(thread) })
    }
}

impl Drop for LoopThread {
    fn drop(&mut self) {
        // SAFETY: 向自己创建的线程投递退出消息;线程不存在时调用只是失败。
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 运行中的键盘观察者。丢弃时卸载钩子并结束线程。
pub struct KeyboardWatcher {
    _thread: LoopThread,
    shared: Arc<Shared>,
}

impl KeyboardWatcher {
    /// 安装钩子。`interval_ms` 是两次按 C 的最长间隔。
    /// `on_trigger` 在钩子线程上被调用(检测到 Ctrl+C+C),必须立即返回。
    pub fn start(interval_ms: u32, on_trigger: impl Fn(Trigger) + Send + 'static) -> Result<Self, String> {
        Self::start_with(Hold::Ctrl, interval_ms, on_trigger)
    }

    /// 同 [`Self::start`],但可以选按住的修饰键。每个观察者有自己的钩子线程。
    pub fn start_with(hold: Hold, interval_ms: u32, on_trigger: impl Fn(Trigger) + Send + 'static) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            events: AtomicU64::new(0),
            triggers: AtomicU64::new(0),
            interval_ms: AtomicU32::new(interval_ms),
            life: Liveness::new(),
        });
        let thread_shared = shared.clone();
        let thread = LoopThread::start("qy-keyboard-hook", move || {
            STATE.with(|s| {
                *s.borrow_mut() = Some(HookState {
                    detector: Detector::new(interval_ms),
                    shared: thread_shared,
                    on_trigger: Box::new(on_trigger),
                    ctrl_held: false,
                    seq_at_ctrl_down: 0,
                    hold,
                });
            });
            // SAFETY: `hook_proc` 的签名符合 HOOKPROC。
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0) }
                .map_err(|e| format!("安装键盘钩子失败: {e}"))?;
            let cleanup: Cleanup = Box::new(move || {
                // SAFETY: 卸载本线程装的钩子。
                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                }
                STATE.with(|s| *s.borrow_mut() = None);
            });
            Ok(cleanup)
        })?;
        Ok(Self { _thread: thread, shared })
    }

    /// 钩子收到的按键事件总数(用于确认钩子在工作)。
    pub fn events_seen(&self) -> u64 {
        self.shared.events.load(Ordering::Relaxed)
    }

    /// 已触发的次数。
    pub fn triggers(&self) -> u64 {
        self.shared.triggers.load(Ordering::Relaxed)
    }

    /// 修改两次按 C 的最长间隔,立即生效。
    pub fn set_interval(&self, interval_ms: u32) {
        self.shared.interval_ms.store(interval_ms, Ordering::Relaxed);
    }

    /// 钩子像是被系统摘掉了(有输入它却没收到),应当重装
    pub fn stale(&self) -> bool {
        self.shared.life.stale()
    }
}

/// "前台窗口变化"事件的订阅。丢弃时退订并结束线程。
///
/// 取词框用它判断"点击了框外":比界面框架自己的激活通知可靠
/// (实测 gpui 在同一程序的另一个窗口销毁时,会给仍在前台的窗口误报"失去激活")。
pub struct ForegroundWatcher {
    _thread: LoopThread,
}

impl ForegroundWatcher {
    /// `on_foreground` 在事件线程上被调用,参数是新的前台窗口句柄,必须立即返回。
    pub fn start(on_foreground: impl Fn(isize) + Send + 'static) -> Result<Self, String> {
        let thread = LoopThread::start("qy-foreground", move || {
            FOREGROUND.with(|f| *f.borrow_mut() = Some(Box::new(on_foreground)));
            // 进程外回调(WINEVENT_OUTOFCONTEXT = 0),经本线程的消息循环送达
            // SAFETY: `foreground_proc` 的签名符合 WINEVENTPROC。
            let hook = unsafe {
                SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground_proc), 0, 0, 0)
            };
            if hook.is_invalid() {
                return Err("订阅前台窗口变化失败".into());
            }
            let cleanup: Cleanup = Box::new(move || {
                // SAFETY: 退订本线程的订阅。
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
                FOREGROUND.with(|f| *f.borrow_mut() = None);
            });
            Ok(cleanup)
        })?;
        Ok(Self { _thread: thread })
    }
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;

unsafe extern "system" fn foreground_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    FOREGROUND.with(|f| {
        if let Ok(guard) = f.try_borrow()
            && let Some(cb) = guard.as_ref()
        {
            cb(hwnd.0 as isize);
        }
    });
}

/// 按键码分类。`0xE5`(输入法正在处理)和其余键都是普通键。
pub(crate) fn classify(vk: u32) -> Key {
    match vk {
        0x11 | 0xA2 | 0xA3 => Key::Ctrl,
        0x43 => Key::C,
        // Shift、Alt、Win
        0x10 | 0xA0 | 0xA1 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C => Key::OtherModifier,
        _ => Key::Other,
    }
}

/// 按住的修饰键当作判定里的 `Key::Ctrl`,其余修饰键(含 Ctrl)都是 `OtherModifier`。
/// AltGr 会同时报左 Ctrl 和右 Alt,所以 Alt 模式下 AltGr+C+C 不算。
pub(crate) fn classify_for(hold: Hold, vk: u32) -> Key {
    match hold {
        Hold::Ctrl => classify(vk),
        Hold::Alt => match vk {
            0x12 | 0xA4 | 0xA5 => Key::Ctrl,
            0x43 => Key::C,
            0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x5B | 0x5C => Key::OtherModifier,
            _ => Key::Other,
        },
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: code 为 HC_ACTION 时,lparam 指向系统提供的 KBDLLHOOKSTRUCT。
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        // 本程序模拟复制时注入的按键:不喂给判定(A-17)
        let injected = info.dwExtraInfo == INJECTED_MARK;
        STATE.with(|s| {
            // try_borrow:回调重入时(理论上不会发生)直接放过,绝不阻塞
            if let Ok(mut guard) = s.try_borrow_mut()
                && let Some(state) = guard.as_mut()
            {
                // 注入的也算"钩子还活着"
                state.shared.life.saw(info.time);
                if injected {
                    return;
                }
                let event = KeyEvent {
                    key: classify_for(state.hold, info.vkCode),
                    down,
                    time_ms: info.time,
                };
                state.shared.events.fetch_add(1, Ordering::Relaxed);
                if event.key == Key::Ctrl {
                    // Ctrl 刚按下时记下剪贴板序号(一次很快的系统调用),
                    // 触发后据此判断这期间有没有复制出新内容
                    if down && !state.ctrl_held {
                        state.seq_at_ctrl_down = crate::clipboard::sequence();
                    }
                    state.ctrl_held = down;
                }
                state.detector.set_interval(state.shared.interval_ms.load(Ordering::Relaxed));
                if state.detector.feed(event) {
                    state.shared.triggers.fetch_add(1, Ordering::Relaxed);
                    (state.on_trigger)(Trigger { clipboard_seq_before: state.seq_at_ctrl_down });
                }
            }
        });
    }
    // 始终交给下一个钩子:只观察,不拦截
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

// ---------------- 鼠标钩子(第 10 阶段 D1) ----------------

/// 鼠标钩子线程发给程序的消息
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseNotice {
    /// 识别出了双击或拖选
    Gesture(Gesture),
    /// 任意一个鼠标键按下(关掉划词框和小图标、作废等待中的手势,A-06、A-19)
    Down { x: i32, y: i32 },
    /// 滚轮
    Wheel,
    /// 按了一个键(单独的修饰键、本程序注入的不算)
    Key,
}

/// 回调耗时的分布:0 ~ 50 µs 每 0.5 µs 一格,50 µs ~ 5 ms 每 50 µs 一格,再往上一格
const HIST_FINE: usize = 100;
const HIST_COARSE: usize = 99;
const HIST_LEN: usize = HIST_FINE + HIST_COARSE + 1;

pub(crate) struct MouseShared {
    events: AtomicU64,
    gestures: AtomicU64,
    not_ibeam: AtomicU64,
    keys: AtomicU64,
    /// 最短拖动距离(逻辑像素);按下时乘上那块显示器的缩放
    min_drag_logical: AtomicU32,
    hist: [AtomicU64; HIST_LEN],
    max_ns: AtomicU64,
    life: Liveness,
}

impl MouseShared {
    fn record(&self, ns: u64) {
        let i = if ns < 50_000 {
            (ns / 500) as usize
        } else if ns < 5_000_000 {
            HIST_FINE + ((ns - 50_000) / 50_000) as usize
        } else {
            HIST_LEN - 1
        };
        self.hist[i.min(HIST_LEN - 1)].fetch_add(1, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
    }

    /// 某个分位数(0..=1)所在格子的上界,微秒
    fn percentile_us(&self, q: f64) -> Option<f64> {
        let counts: Vec<u64> = self.hist.iter().map(|c| c.load(Ordering::Relaxed)).collect();
        let total: u64 = counts.iter().sum();
        if total == 0 {
            return None;
        }
        let target = ((total as f64) * q).ceil().max(1.0) as u64;
        let mut acc = 0;
        for (i, c) in counts.iter().enumerate() {
            acc += c;
            if acc >= target {
                return Some(if i < HIST_FINE {
                    (i as f64 + 1.0) * 0.5
                } else if i < HIST_LEN - 1 {
                    50.0 + (i - HIST_FINE + 1) as f64 * 50.0
                } else {
                    self.max_ns.load(Ordering::Relaxed) as f64 / 1000.0
                });
            }
        }
        None
    }
}

struct MouseState {
    recognizer: Recognizer,
    shared: Arc<MouseShared>,
    on_notice: Box<dyn Fn(MouseNotice)>,
    ibeam: isize,
}

thread_local! {
    static MOUSE: RefCell<Option<MouseState>> = const { RefCell::new(None) };
}

/// 鼠标钩子的回调耗时(T-01)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HookTiming {
    pub median_us: Option<f64>,
    pub p99_us: Option<f64>,
    pub max_us: f64,
}

/// 运行中的鼠标钩子(连同一个只用来看"有没有按键"的键盘钩子)。丢弃时卸载并结束线程。
pub struct MouseWatcher {
    _thread: LoopThread,
    shared: Arc<MouseShared>,
}

impl MouseWatcher {
    /// 安装钩子。`min_drag_logical` 是最短拖动距离(逻辑像素)。
    /// `on_notice` 在钩子线程上被调用,必须立即返回(只往通道里发一条消息)。
    pub fn start(min_drag_logical: u32, on_notice: impl Fn(MouseNotice) + Send + 'static) -> Result<Self, String> {
        let shared = Arc::new(MouseShared {
            events: AtomicU64::new(0),
            gestures: AtomicU64::new(0),
            not_ibeam: AtomicU64::new(0),
            keys: AtomicU64::new(0),
            min_drag_logical: AtomicU32::new(min_drag_logical),
            hist: std::array::from_fn(|_| AtomicU64::new(0)),
            max_ns: AtomicU64::new(0),
            life: Liveness::new(),
        });
        let thread_shared = shared.clone();
        let thread = LoopThread::start("qy-mouse-hook", move || {
            use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
            use windows::Win32::UI::WindowsAndMessaging::{
                GetSystemMetrics, IDC_IBEAM, LoadCursorW, SM_CXDOUBLECLK, SM_CYDOUBLECLK, WH_MOUSE_LL,
            };
            // SAFETY: 无副作用的查询
            let params = unsafe {
                Params {
                    double_time_ms: GetDoubleClickTime(),
                    double_cx: (GetSystemMetrics(SM_CXDOUBLECLK) / 2).max(1),
                    double_cy: (GetSystemMetrics(SM_CYDOUBLECLK) / 2).max(1),
                    min_drag_px: min_drag_logical as i32,
                }
            };
            // SAFETY: 取系统的共享光标,不需要释放
            let ibeam = unsafe { LoadCursorW(None, IDC_IBEAM) }.map(|h| h.0 as isize).unwrap_or(0);
            MOUSE.with(|m| {
                *m.borrow_mut() = Some(MouseState {
                    recognizer: Recognizer::new(params),
                    shared: thread_shared,
                    on_notice: Box::new(on_notice),
                    ibeam,
                })
            });
            // SAFETY: 回调的签名符合 HOOKPROC
            let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) }
                .map_err(|e| format!("安装鼠标钩子失败: {e}"))?;
            let keys = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(mouse_key_proc), None, 0) } {
                Ok(h) => h,
                Err(e) => {
                    unsafe {
                        let _ = UnhookWindowsHookEx(mouse);
                    }
                    return Err(format!("安装键盘钩子失败: {e}"));
                }
            };
            let cleanup: Cleanup = Box::new(move || {
                // SAFETY: 卸载本线程装的钩子
                unsafe {
                    let _ = UnhookWindowsHookEx(mouse);
                    let _ = UnhookWindowsHookEx(keys);
                }
                MOUSE.with(|m| *m.borrow_mut() = None);
            });
            Ok(cleanup)
        })?;
        Ok(Self { _thread: thread, shared })
    }

    pub fn set_min_drag(&self, logical: u32) {
        self.shared.min_drag_logical.store(logical, Ordering::Relaxed);
    }

    pub fn events(&self) -> u64 {
        self.shared.events.load(Ordering::Relaxed)
    }

    pub fn gestures(&self) -> u64 {
        self.shared.gestures.load(Ordering::Relaxed)
    }

    pub fn not_ibeam(&self) -> u64 {
        self.shared.not_ibeam.load(Ordering::Relaxed)
    }

    pub fn keys(&self) -> u64 {
        self.shared.keys.load(Ordering::Relaxed)
    }

    /// 鼠标或键盘钩子像是被系统摘掉了(有输入它们却没收到),应当重装
    pub fn stale(&self) -> bool {
        self.shared.life.stale()
    }

    pub fn timing(&self) -> HookTiming {
        HookTiming {
            median_us: self.shared.percentile_us(0.5),
            p99_us: self.shared.percentile_us(0.99),
            max_us: self.shared.max_ns.load(Ordering::Relaxed) as f64 / 1000.0,
        }
    }
}

/// 按下处那块显示器的缩放(96 = 100%)
fn dpi_at(x: i32, y: i32) -> u32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: 查询显示器信息,参数都是本地变量
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx.max(96)
}

/// 鼠标下的顶层窗口
fn root_at(x: i32, y: i32) -> isize {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
    // SAFETY: 只查询
    unsafe {
        let w = WindowFromPoint(POINT { x, y });
        if w.0.is_null() {
            return 0;
        }
        GetAncestor(w, GA_ROOT).0 as isize
    }
}

fn cursor_is(handle: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{CURSORINFO, GetCursorInfo};
    let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    // SAFETY: 传入初始化好大小的结构体
    unsafe { GetCursorInfo(&mut ci) }.is_ok() && ci.hCursor.0 as isize == handle && handle != 0
}

/// Ctrl、Alt、Shift、Win 有没有按着(模拟复制前检查,A-12)
pub fn modifiers_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // Ctrl、Alt、Shift、左右 Win
    // SAFETY: 只查询按键状态
    [0x11, 0x12, 0x10, 0x5B, 0x5C].iter().any(|vk| unsafe { GetAsyncKeyState(*vk) } as u16 & 0x8000 != 0)
}

/// 某个键(虚拟键码)现在是不是按着
pub fn key_down(vk: i32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: 只查询按键状态
    unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        MSLLHOOKSTRUCT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
        WM_XBUTTONDOWN,
    };
    if code == HC_ACTION as i32 {
        let start = std::time::Instant::now();
        // SAFETY: code 为 HC_ACTION 时,lparam 指向系统提供的 MSLLHOOKSTRUCT
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        MOUSE.with(|m| {
            let Ok(mut guard) = m.try_borrow_mut() else { return };
            let Some(st) = guard.as_mut() else { return };
            st.shared.events.fetch_add(1, Ordering::Relaxed);
            st.shared.life.saw(info.time);
            let (x, y) = (info.pt.x, info.pt.y);
            let kind = match msg {
                WM_LBUTTONDOWN => Some(MouseKind::LeftDown),
                WM_LBUTTONUP => Some(MouseKind::LeftUp),
                WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => Some(MouseKind::OtherDown),
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    (st.on_notice)(MouseNotice::Wheel);
                    None
                }
                // 移动:什么都不做(C-15)
                _ => None,
            };
            if let Some(kind) = kind {
                if kind != MouseKind::LeftUp {
                    (st.on_notice)(MouseNotice::Down { x, y });
                }
                if kind == MouseKind::LeftDown {
                    let logical = st.shared.min_drag_logical.load(Ordering::Relaxed);
                    st.recognizer.params.min_drag_px = (logical * dpi_at(x, y)).div_ceil(96) as i32;
                }
                let touch = crate::gesture::is_touch(info.dwExtraInfo);
                let event = MouseEvent {
                    kind,
                    x,
                    y,
                    time_ms: info.time,
                    ibeam: kind == MouseKind::LeftDown && !touch && cursor_is(st.ibeam),
                    root: if touch { 0 } else { root_at(x, y) },
                    modifiers: !touch && modifiers_down(),
                    touch,
                };
                let before = st.recognizer.last_skip;
                st.recognizer.last_skip = None;
                if let Some(g) = st.recognizer.feed(event) {
                    st.shared.gestures.fetch_add(1, Ordering::Relaxed);
                    (st.on_notice)(MouseNotice::Gesture(g));
                } else if st.recognizer.last_skip == Some(crate::gesture::Skip::NotIbeam) {
                    st.shared.not_ibeam.fetch_add(1, Ordering::Relaxed);
                }
                if st.recognizer.last_skip.is_none() {
                    st.recognizer.last_skip = before;
                }
            }
            st.shared.record(start.elapsed().as_nanos() as u64);
        });
    }
    // 只观察,不拦截
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// 鼠标钩子线程上的键盘钩子:只报告"按了一个键"
unsafe extern "system" fn mouse_key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: code 为 HC_ACTION 时,lparam 指向 KBDLLHOOKSTRUCT
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let modifier = matches!(classify(info.vkCode), Key::Ctrl | Key::OtherModifier);
        MOUSE.with(|m| {
            if let Ok(guard) = m.try_borrow()
                && let Some(st) = guard.as_ref()
            {
                st.shared.life.saw(info.time);
                if down && info.dwExtraInfo != INJECTED_MARK && !modifier {
                    st.shared.keys.fetch_add(1, Ordering::Relaxed);
                    (st.on_notice)(MouseNotice::Key);
                }
            }
        });
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::{Hold, classify, classify_for};
    use crate::detector::Key;

    #[test]
    fn t01_histogram() {
        use super::{HIST_LEN, MouseShared};
        use std::sync::atomic::{AtomicU32, AtomicU64};
        let s = MouseShared {
            events: AtomicU64::new(0),
            gestures: AtomicU64::new(0),
            not_ibeam: AtomicU64::new(0),
            keys: AtomicU64::new(0),
            min_drag_logical: AtomicU32::new(20),
            hist: std::array::from_fn(|_| AtomicU64::new(0)),
            max_ns: AtomicU64::new(0),
            life: super::Liveness::new(),
        };
        assert_eq!(s.percentile_us(0.5), None);
        for _ in 0..98 {
            s.record(1_200);
        }
        s.record(80_000);
        s.record(9_000_000);
        assert_eq!(s.percentile_us(0.5), Some(1.5));
        assert_eq!(s.percentile_us(0.99), Some(100.0));
        assert_eq!(s.percentile_us(1.0), Some(9_000.0));
        let _ = HIST_LEN;
    }

    #[test]
    fn alt_mode_classify() {
        use crate::detector::Detector;
        assert_eq!(classify_for(Hold::Alt, 0xA4), Key::Ctrl);
        assert_eq!(classify_for(Hold::Alt, 0xA2), Key::OtherModifier);
        assert_eq!(classify_for(Hold::Ctrl, 0xA4), Key::OtherModifier);
        // 左 Alt 按住、C 两下:触发;AltGr(左 Ctrl + 右 Alt)+ C 两下:不触发
        let feed = |d: &mut Detector, vk: u32, down: bool, t: u32| {
            d.feed(crate::detector::KeyEvent {
                key: classify_for(Hold::Alt, vk),
                down,
                time_ms: t,
            })
        };
        let mut d = Detector::new(500);
        let r = [
            feed(&mut d, 0xA4, true, 0),
            feed(&mut d, 0x43, true, 10),
            feed(&mut d, 0x43, false, 50),
            feed(&mut d, 0x43, true, 200),
        ];
        assert_eq!(r, [false, false, false, true]);
        let mut d = Detector::new(500);
        let r = [
            feed(&mut d, 0xA2, true, 0),
            feed(&mut d, 0xA5, true, 0),
            feed(&mut d, 0x43, true, 10),
            feed(&mut d, 0x43, false, 50),
            feed(&mut d, 0x43, true, 200),
        ];
        assert!(!r.iter().any(|x| *x));
    }

    #[test]
    fn stage14_a11_alt_mode_rejects() {
        use crate::detector::{Detector, KeyEvent};
        let run = |events: &[(u32, bool, u32)]| {
            let mut d = Detector::new(500);
            events.iter().any(|&(vk, down, t)| d.feed(KeyEvent { key: classify_for(Hold::Alt, vk), down, time_ms: t }))
        };
        // 太慢(两下 C 之间超过间隔)
        assert!(!run(&[(0xA4, true, 0), (0x43, true, 10), (0x43, false, 50), (0x43, true, 700)]));
        // 中间夹了别的键
        assert!(!run(&[(0xA4, true, 0), (0x43, true, 10), (0x43, false, 50), (0x41, true, 80), (0x41, false, 90), (0x43, true, 120)]));
        // Shift 按着
        assert!(!run(&[(0xA4, true, 0), (0xA0, true, 5), (0x43, true, 10), (0x43, false, 50), (0x43, true, 120)]));
        // 右 Alt 单独按着(不是 AltGr)也算
        assert!(run(&[(0xA5, true, 0), (0x43, true, 10), (0x43, false, 50), (0x43, true, 120)]));
    }

    /// 钩子被系统摘掉的判定
    #[test]
    fn hook_stale_rules() {
        use super::hook_stale;
        let t0 = 1_000_000u32;
        // 钩子见到了最后一次输入,或只落后一点:没事
        assert!(!hook_stale(t0 + 5000, t0 + 5000, t0, t0 + 6000));
        assert!(!hook_stale(t0 + 5000, t0 + 4000, t0, t0 + 6000));
        // 见过事件、之后输入它没收到:重装
        assert!(hook_stale(t0 + 5000, t0 + 1000, t0, t0 + 6000));
        // 装上后一个事件都没见过(只动鼠标的键盘钩子):一分钟内不重装,过了才重装
        assert!(!hook_stale(t0 + 5000, t0, t0, t0 + 6000));
        assert!(hook_stale(t0 + 61_000, t0, t0, t0 + 61_000));
        // 钩子见到的比系统记的还新(同一毫秒里先后到达):没事
        assert!(!hook_stale(t0, t0 + 3, t0, t0 + 10));
        // 时钟回绕
        let w = u32::MAX - 500;
        assert!(hook_stale(w.wrapping_add(3000), w.wrapping_add(10), w, w.wrapping_add(3000)));
        assert!(!hook_stale(w.wrapping_add(3000), w.wrapping_add(2900), w, w.wrapping_add(3000)));
    }

    #[test]
    fn a07_classify() {
        for vk in [0x11, 0xA2, 0xA3] {
            assert_eq!(classify(vk), Key::Ctrl, "{vk:#x}");
        }
        assert_eq!(classify(0x43), Key::C);
        for vk in [0x10, 0xA0, 0xA1, 0x12, 0xA4, 0xA5, 0x5B, 0x5C] {
            assert_eq!(classify(vk), Key::OtherModifier, "{vk:#x}");
        }
        for vk in [0xE5, 0x56, 0x41, 0x0D, 0x1B, 0x20] {
            assert_eq!(classify(vk), Key::Other, "{vk:#x}");
        }
    }
}
