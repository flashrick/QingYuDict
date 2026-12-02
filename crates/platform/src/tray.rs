//! 托盘图标(托盘与图标验收 T2)。
//!
//! 图标属于一个隐藏的顶层窗口,窗口和它的消息循环在一个专用线程上(与键盘钩子相同的做法):
//! 右键菜单 `TrackPopupMenuEx` 是阻塞的,放在界面线程上会让 gpui 的消息在菜单开着时被另一个循环分发。
//! 不用纯消息窗口(`HWND_MESSAGE`):那种窗口收不到资源管理器重启时广播的 `TaskbarCreated`,
//! 也收不到任务栏深浅变化的 `WM_SETTINGCHANGE`。
//!
//! 窗口类名、标题、回调消息号、菜单命令号都是固定的,检查程序可以找到托盘窗口并向它发消息,
//! 走的是与真实点击相同的处理函数。
//!
//! 回调 `on_event` 在托盘线程上被调用,必须立即返回(通常只是往通道里发一条消息)。

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::{LIM_SMALL, LoadIconMetric};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetMessageW, HICON, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    SetMenuDefaultItem, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_COPYDATA, WM_DESTROY, WM_NULL, WM_SETTINGCHANGE,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCSTR, PCWSTR, w};

/// 托盘窗口的类名。单实例(`instance`)和检查程序用类名加标题找到它。
pub const TRAY_CLASS: &str = "QingYuDict.Tray";
/// 图标的回调消息(`NOTIFYICON_VERSION_4`:低 16 位是事件,`wParam` 是锚点坐标)。
pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
/// 让托盘线程应用新的提示文字、通知(界面线程只改共享数据,再投递这条消息)。
const WM_TRAY_UPDATE: u32 = WM_APP + 2;
/// 图标编号:图标用"窗口句柄 + 编号"标识,不用 GUID(用 GUID 时图标绑定可执行文件的路径,
/// 调试构建和发布构建换来换去会登记失败)。
pub const ICON_UID: u32 = 1;
/// `WM_COPYDATA` 里 `dwData` 必须是这个值,别的程序误发来的数据不处理。
pub const COPYDATA_MAGIC: usize = 0x5159_4431; // "QYD1"
/// 资源编号:深色任务栏用的白色图标、浅色任务栏用的深色图标(`crates/app/resources/qingyu.rc.in`)。
const ICON_FOR_DARK: u16 = 2;
/// 用键盘选中图标后回车(shellapi.h:`NIN_SELECT | NINF_KEY`;windows 包里没有这个常量)
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON_FOR_LIGHT: u16 = 3;
/// 点了通知(shellapi.h:`WM_USER + 5`)
const NIN_BALLOONUSERCLICK: u32 = 0x0400 + 5;

/// 菜单里的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// 命令号,非 0。收到 `WM_COMMAND` 时低 16 位就是它
    pub id: u16,
    pub label: String,
    /// `Some` 时带勾选标记
    pub checked: Option<bool>,
    /// 默认项(粗体)
    pub default: bool,
    /// 在这一项之前加一条分隔线
    pub separator_before: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    /// 单击图标,或用键盘选中图标后回车
    Activate,
    /// 选了菜单里的一项(或收到同样的 `WM_COMMAND`)
    Command(u16),
    /// 另一个实例启动时转来的数据(`WM_COPYDATA`)
    Handoff(Vec<u8>),
    /// 资源管理器重启后,图标已重新登记
    Readded,
    /// 用户点了最近一条通知(`NIN_BALLOONUSERCLICK`)
    NoticeClicked,
}

pub struct TrayConfig {
    /// 托盘窗口的标题,单实例靠它区分不同数据目录的实例
    pub title: String,
    pub tooltip: String,
    pub menu: Vec<TrayItem>,
}

/// 托盘的状态,线程之间共享。
struct Shared {
    tooltip: Mutex<String>,
    menu: Mutex<Vec<TrayItem>>,
    notice: Mutex<Option<(String, String)>>,
    hwnd: AtomicIsize,
    /// `NIM_ADD` 成功的次数(启动时一次,资源管理器每重启一次再加一)
    added: AtomicU32,
    /// 图标已登记、还没删除
    present: AtomicBool,
    /// 当前用的是浅色任务栏的图标
    light: AtomicBool,
}

/// 运行中的托盘图标。丢弃时删除图标并结束线程。
pub struct Tray {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct ThreadState {
    shared: Arc<Shared>,
    on_event: Box<dyn Fn(TrayEvent)>,
    taskbar_created: u32,
    icon: HICON,
}

thread_local! {
    static STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
}

impl Tray {
    pub fn start(cfg: TrayConfig, on_event: impl Fn(TrayEvent) + Send + 'static) -> Result<Tray, String> {
        let shared = Arc::new(Shared {
            tooltip: Mutex::new(cfg.tooltip),
            menu: Mutex::new(cfg.menu),
            notice: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            added: AtomicU32::new(0),
            present: AtomicBool::new(false),
            light: AtomicBool::new(false),
        });
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let s = shared.clone();
        let title = cfg.title;
        let thread = std::thread::Builder::new()
            .name("qy-tray".into())
            .spawn(move || tray_thread(s, title, Box::new(on_event), ready_tx))
            .map_err(|e| format!("启动托盘线程失败: {e}"))?;
        ready_rx.recv().map_err(|_| "托盘线程意外退出".to_string())??;
        Ok(Tray { shared, thread: Some(thread) })
    }

    pub fn hwnd(&self) -> isize {
        self.shared.hwnd.load(Ordering::Relaxed)
    }

    pub fn added_count(&self) -> u32 {
        self.shared.added.load(Ordering::Relaxed)
    }

    pub fn present(&self) -> bool {
        self.shared.present.load(Ordering::Relaxed)
    }

    /// 当前图标:`light` 是浅色任务栏用的深色图标,`dark` 是深色任务栏用的白色图标。
    pub fn icon_kind(&self) -> &'static str {
        if self.shared.light.load(Ordering::Relaxed) { "light" } else { "dark" }
    }

    pub fn tooltip(&self) -> String {
        self.shared.tooltip.lock().unwrap().clone()
    }

    pub fn menu(&self) -> Vec<TrayItem> {
        self.shared.menu.lock().unwrap().clone()
    }

    pub fn set_tooltip(&self, text: &str) {
        *self.shared.tooltip.lock().unwrap() = text.to_string();
        self.post(WM_TRAY_UPDATE);
    }

    /// 菜单在下次右键时按新内容生成。
    pub fn set_menu(&self, items: Vec<TrayItem>) {
        *self.shared.menu.lock().unwrap() = items;
    }

    /// 弹出一条系统通知(不带声音,勿扰时段不弹)。
    pub fn notify(&self, title: &str, text: &str) {
        *self.shared.notice.lock().unwrap() = Some((title.to_string(), text.to_string()));
        self.post(WM_TRAY_UPDATE);
    }

    fn post(&self, msg: u32) {
        // SAFETY: 向自己创建的窗口投递消息;窗口已销毁时调用只是失败。
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd() as _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // WM_CLOSE → DestroyWindow → WM_DESTROY 里删除图标、结束消息循环
        self.post(WM_CLOSE);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 把字符串复制进定长的 UTF-16 数组,超长时截断,保证以 0 结尾。
fn fill<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut i = 0;
    for u in s.encode_utf16() {
        if i + 1 >= N {
            break;
        }
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

fn tray_thread(
    shared: Arc<Shared>,
    title: String,
    on_event: Box<dyn Fn(TrayEvent)>,
    ready: mpsc::Sender<Result<(), String>>,
) {
    // SAFETY: 标准的窗口类注册、窗口创建和消息循环;`wnd_proc` 的签名符合 WNDPROC。
    unsafe {
        let module = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(e) => {
                let _ = ready.send(Err(format!("取模块句柄失败: {e}")));
                return;
            }
        };
        let class = wide(TRAY_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        // 同一进程里第二次注册会失败(类已存在),不影响创建窗口
        RegisterClassExW(&wc);
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.with(|s| {
            *s.borrow_mut() =
                Some(ThreadState { shared: shared.clone(), on_event, taskbar_created, icon: HICON::default() });
        });
        let title_w = wide(&title);
        let hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(class.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(format!("创建托盘窗口失败: {e}")));
                STATE.with(|s| *s.borrow_mut() = None);
                return;
            }
        };
        shared.hwnd.store(hwnd.0 as isize, Ordering::Relaxed);
        if !add_icon(hwnd) {
            let _ = ready.send(Err("登记托盘图标失败".into()));
            let _ = DestroyWindow(hwnd);
            STATE.with(|s| *s.borrow_mut() = None);
            return;
        }
        let _ = ready.send(Ok(()));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().take()
            && !st.icon.is_invalid()
        {
            // SAFETY: 图标由 LoadIconMetric 创建,归我们所有。
            unsafe {
                let _ = DestroyIcon(st.icon);
            }
        }
    });
}

/// 任务栏是不是浅色(读 `SystemUsesLightTheme`;读不到时按深色)。
fn taskbar_is_light() -> bool {
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: 输出缓冲区是一个 u32,大小如实传入。
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok() && value == 1
}

/// 按任务栏深浅载入图标,换掉旧的。
fn load_icon(state: &mut ThreadState) -> HICON {
    let light = taskbar_is_light();
    state.shared.light.store(light, Ordering::Relaxed);
    let id = if light { ICON_FOR_LIGHT } else { ICON_FOR_DARK };
    // SAFETY: 从本程序的资源载入图标;MAKEINTRESOURCE 即把编号当指针传。
    let icon = unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconMetric(Some(module.into()), PCWSTR(id as usize as *const u16), LIM_SMALL).unwrap_or_default()
    };
    if !state.icon.is_invalid() {
        // SAFETY: 旧图标由 LoadIconMetric 创建,归我们所有。
        unsafe {
            let _ = DestroyIcon(state.icon);
        }
    }
    state.icon = icon;
    icon
}

fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_UID, ..Default::default() }
}

/// 登记图标并设为第 4 版的回调方式。启动和资源管理器重启后都走这里。
fn add_icon(hwnd: HWND) -> bool {
    STATE.with(|s| {
        let mut guard = s.borrow_mut();
        let Some(state) = guard.as_mut() else { return false };
        let mut d = base_data(hwnd);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY_CALLBACK;
        d.hIcon = load_icon(state);
        fill(&mut d.szTip, &state.shared.tooltip.lock().unwrap());
        // SAFETY: 结构体按要求填写了 cbSize、hWnd、uID。
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &d).as_bool() };
        if ok {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // SAFETY: 同上。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
            state.shared.added.fetch_add(1, Ordering::Relaxed);
            state.shared.present.store(true, Ordering::Relaxed);
        }
        ok
    })
}

fn modify(hwnd: HWND, f: impl FnOnce(&mut NOTIFYICONDATAW)) {
    let mut d = base_data(hwnd);
    f(&mut d);
    // SAFETY: 同 add_icon。
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

fn emit(event: TrayEvent) {
    STATE.with(|s| {
        if let Ok(guard) = s.try_borrow()
            && let Some(state) = guard.as_ref()
        {
            (state.on_event)(event);
        }
    });
}

/// 菜单的深浅跟随任务栏。用的是 uxtheme 没有公开名字的两个函数(按序号取):
/// 135 `SetPreferredAppMode`、136 `FlushMenuThemes`;取不到时菜单保持浅色。
fn theme_menus(light: bool) {
    // SAFETY: 按序号取函数指针并按已知的签名调用;取不到时什么也不做。
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        let set_mode = GetProcAddress(ux, PCSTR(135 as *const u8));
        let flush = GetProcAddress(ux, PCSTR(136 as *const u8));
        if let (Some(set_mode), Some(flush)) = (set_mode, flush) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            // 2 = 强制深色,3 = 强制浅色
            set_mode(if light { 3 } else { 2 });
            flush();
        }
    }
}

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    let (items, light) = STATE.with(|s| match s.borrow().as_ref() {
        Some(st) => (st.shared.menu.lock().unwrap().clone(), st.shared.light.load(Ordering::Relaxed)),
        None => (Vec::new(), false),
    });
    if items.is_empty() {
        return;
    }
    theme_menus(light);
    // SAFETY: 菜单由本函数创建和销毁;字符串在调用期间有效。
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for it in &items {
            if it.separator_before {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            }
            let label = wide(&it.label);
            let flags = if it.checked == Some(true) { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, flags, it.id as usize, PCWSTR(label.as_ptr()));
            if it.default {
                let _ = SetMenuDefaultItem(menu, it.id as u32, 0);
            }
        }
        // 先把托盘窗口设为前台,否则点菜单外的地方菜单不消失;结束后发一个 WM_NULL(微软知识库的做法)
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if cmd.0 > 0 {
            emit(TrayEvent::Command(cmd.0 as u16));
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = STATE.with(|s| s.borrow().as_ref().map(|st| st.taskbar_created).unwrap_or(0));
    match msg {
        WM_TRAY_CALLBACK => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                NIN_SELECT | NIN_KEYSELECT => emit(TrayEvent::Activate),
                NIN_BALLOONUSERCLICK => emit(TrayEvent::NoticeClicked),
                WM_CONTEXTMENU => {
                    // 第 4 版:wParam 的低、高 16 位是锚点的屏幕坐标(有符号)
                    let x = (wparam.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    show_menu(hwnd, x, y);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            if id != 0 {
                emit(TrayEvent::Command(id));
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            // SAFETY: WM_COPYDATA 的 lParam 指向系统复制过来的 COPYDATASTRUCT,在处理期间有效。
            let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if cds.dwData != COPYDATA_MAGIC || cds.lpData.is_null() || cds.cbData as usize > 64 * 1024 {
                return LRESULT(0);
            }
            // SAFETY: 同上,长度为 cbData。
            let data = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }.to_vec();
            emit(TrayEvent::Handoff(data));
            LRESULT(1)
        }
        WM_TRAY_UPDATE => {
            let (tip, notice) = STATE.with(|s| match s.borrow().as_ref() {
                Some(st) => (st.shared.tooltip.lock().unwrap().clone(), st.shared.notice.lock().unwrap().take()),
                None => (String::new(), None),
            });
            modify(hwnd, |d| {
                d.uFlags = NIF_TIP | NIF_SHOWTIP;
                fill(&mut d.szTip, &tip);
            });
            if let Some((title, text)) = notice {
                modify(hwnd, |d| {
                    d.uFlags = NIF_INFO;
                    fill(&mut d.szInfoTitle, &title);
                    fill(&mut d.szInfo, &text);
                    d.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
                });
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // 任务栏深浅变了:换图标
            if lparam.0 != 0 {
                // SAFETY: WM_SETTINGCHANGE 的 lParam 为 0 或指向以 0 结尾的 UTF-16 字符串。
                let area = unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.unwrap_or_default();
                if area == "ImmersiveColorSet" {
                    let icon = STATE.with(|s| s.borrow_mut().as_mut().map(load_icon));
                    if let Some(icon) = icon {
                        modify(hwnd, |d| {
                            d.uFlags = NIF_ICON;
                            d.hIcon = icon;
                        });
                    }
                }
            }
            // SAFETY: 其余交给默认处理。
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => {
            let d = base_data(hwnd);
            // SAFETY: 删除本窗口登记的图标;已不存在时调用只是失败。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
                PostQuitMessage(0);
            }
            STATE.with(|s| {
                if let Some(st) = s.borrow().as_ref() {
                    st.shared.present.store(false, Ordering::Relaxed);
                }
            });
            LRESULT(0)
        }
        m if m != 0 && m == taskbar_created => {
            // 先删一次:资源管理器重启后图标已不在,删除只是失败;
            // 但有时广播时图标还在(或检查程序发来的),这时直接 NIM_ADD 会失败
            // SAFETY: 删除本窗口登记的图标。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &base_data(hwnd));
            }
            if add_icon(hwnd) {
                emit(TrayEvent::Readded);
            }
            LRESULT(0)
        }
        // SAFETY: 其余消息交给默认处理(WM_CLOSE 由它调用 DestroyWindow)。
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 托盘窗口的标题。
pub fn window_title(instance_key: &str) -> String {
    format!("QingYuDict-{instance_key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_truncates_and_terminates() {
        let mut a = [1u16; 5];
        fill(&mut a, "轻语托盘图标");
        assert_eq!(a[4], 0);
        assert_eq!(String::from_utf16_lossy(&a[..4]), "轻语托盘");
        let mut b = [1u16; 8];
        fill(&mut b, "ab");
        assert_eq!(&b[..3], &[b'a' as u16, b'b' as u16, 0]);
    }

    #[test]
    fn title_contains_key() {
        assert_eq!(window_title("0123abcd"), "QingYuDict-0123abcd");
    }
}
