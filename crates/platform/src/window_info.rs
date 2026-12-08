//! 双击和划词用到的窗口信息(第 10 阶段 D1、D2、C-12):所在进程、程序文件名、窗口类名、
//! 系统的全屏状态;以及"不抢焦点地显示、点进去才激活"的取词框(C-10,小验证 X3)。

use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    DefSubclassProc, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, MA_ACTIVATE,
    SetForegroundWindow,
    SetWindowLongPtrW, WM_MOUSEACTIVATE, WS_EX_NOACTIVATE,
};

fn hwnd(w: isize) -> HWND {
    HWND(w as *mut _)
}

/// 窗口所属的进程
pub fn window_pid(window: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: 只查询
    unsafe { GetWindowThreadProcessId(hwnd(window), Some(&mut pid)) };
    pid
}

/// 是不是本程序自己的窗口
pub fn is_own(window: isize) -> bool {
    // SAFETY: 无参数的查询
    window != 0 && window_pid(window) == unsafe { GetCurrentProcessId() }
}

/// 窗口所属程序的文件名,小写(如 `notepad.exe`);拿不到时为 None
pub fn process_exe(window: isize) -> Option<String> {
    let pid = window_pid(window);
    if pid == 0 {
        return None;
    }
    // SAFETY: 打开进程只为查询映像名,用完关闭;缓冲区长度正确
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_lowercase)
    }
}

/// 窗口类名
pub fn class_name(window: isize) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: 缓冲区长度正确
    let n = unsafe { GetClassNameW(hwnd(window), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// 命令行窗口的类名:这些窗口里从不模拟复制(C-07,A-12)
pub const CONSOLE_CLASSES: [&str; 5] =
    ["ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "mintty", "PuTTY", "VirtualConsoleClass"];

pub fn is_console_class(name: &str) -> bool {
    CONSOLE_CLASSES.contains(&name)
}

/// 系统报告正在运行全屏的 Direct3D 程序或处于放映模式(C-14,A-08)
pub fn fullscreen_busy() -> bool {
    // SAFETY: 只查询
    match unsafe { SHQueryUserNotificationState() } {
        Ok(s) => s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE,
        Err(_) => false,
    }
}

// ---------------- 不抢焦点的取词框 ----------------

const SUBCLASS_ID: usize = 0x5159_4E41; // "QYNA"

type ActivatedCallback = Box<dyn Fn(isize) + Send>;
static ON_ACTIVATED: Mutex<Option<ActivatedCallback>> = Mutex::new(None);

/// 取词框第一次被点击、因此激活时调用(参数是窗口句柄)。整个程序设一次。
pub fn on_click_activate(f: impl Fn(isize) + Send + 'static) {
    if let Ok(mut g) = ON_ACTIVATED.lock() {
        *g = Some(Box::new(f));
    }
}

/// 设上或去掉 `WS_EX_NOACTIVATE`
pub fn set_no_activate(window: isize, on: bool) {
    // SAFETY: 改本程序窗口的扩展样式
    unsafe {
        let ex = GetWindowLongPtrW(hwnd(window), GWL_EXSTYLE);
        let new = if on { ex | WS_EX_NOACTIVATE.0 as isize } else { ex & !(WS_EX_NOACTIVATE.0 as isize) };
        if new != ex {
            SetWindowLongPtrW(hwnd(window), GWL_EXSTYLE, new);
        }
    }
}

/// 用户刚在不抢焦点的框里按下鼠标、但这一下没经过框的子类(按在了框里别的进程的子窗口上,
/// 比如 WebView2 的页面)时:去掉 `WS_EX_NOACTIVATE`,把框放到前台。
///
/// 不注入 Alt 键(前台若是 Chrome,Alt 会打开它的菜单):直接放不上时,先把本线程的输入状态
/// 挂到前台窗口的线程上再放,放完马上解开。返回框现在是不是前台。
pub fn activate_clicked(window: isize) -> bool {
    set_no_activate(window, false);
    // SAFETY: 只对窗口句柄和线程编号调用系统函数;挂上的输入状态在同一个块里解开
    unsafe {
        if SetForegroundWindow(hwnd(window)).as_bool() && GetForegroundWindow() == hwnd(window) {
            return true;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd(window));
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        GetForegroundWindow() == hwnd(window)
    }
}

pub fn is_no_activate(window: isize) -> bool {
    // SAFETY: 只查询
    unsafe { GetWindowLongPtrW(hwnd(window), GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0 }
}

unsafe extern "system" fn subclass_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE && is_no_activate(window.0 as isize) {
        // 点进了不抢焦点的框:从此与 Ctrl+C+C 的框一样(C-10)
        set_no_activate(window.0 as isize, false);
        // SAFETY: 用户刚点击了这个窗口,系统允许把它放到前台
        unsafe {
            let _ = SetForegroundWindow(window);
        }
        if let Ok(g) = ON_ACTIVATED.lock()
            && let Some(f) = g.as_ref()
        {
            f(window.0 as isize);
        }
        return LRESULT(MA_ACTIVATE as isize);
    }
    unsafe { DefSubclassProc(window, msg, wparam, lparam) }
}

/// 给取词框挂上子类(创建时一次)
pub fn install_activate_on_click(window: isize) -> bool {
    // SAFETY: 给本程序的窗口挂子类
    unsafe { SetWindowSubclass(hwnd(window), Some(subclass_proc), SUBCLASS_ID, 0).as_bool() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_classes() {
        for c in CONSOLE_CLASSES {
            assert!(is_console_class(c));
        }
        assert!(!is_console_class("Notepad") && !is_console_class("Chrome_WidgetWin_1"));
    }
}
