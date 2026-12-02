//! 取词组合键(第 10 阶段 D5,K-07):`RegisterHotKey` 注册在一个带消息循环的专用线程上,
//! 挂在线程里的一个只收消息的窗口上(小验证 X5)。

use std::cell::RefCell;
use std::sync::mpsc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_HOTKEY, WNDCLASSW,
};
use windows::core::w;

use crate::hook::{Cleanup, LoopThread};

const HOTKEY_ID: i32 = 0x5159;

thread_local! {
    static ON_PRESS: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wnd_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_HOTKEY && wparam.0 as i32 == HOTKEY_ID {
        ON_PRESS.with(|f| {
            if let Ok(g) = f.try_borrow()
                && let Some(f) = g.as_ref()
            {
                f();
            }
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

/// 组合键:Ctrl、Alt、Shift 和一个虚拟键码
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u32,
}

/// 字母、数字、F1 ~ F12 的虚拟键码(其余为 None)
pub fn vk_of(key: &str) -> Option<u32> {
    let k = key.to_ascii_lowercase();
    if k.len() == 1 {
        let c = k.as_bytes()[0];
        return match c {
            b'a'..=b'z' => Some(u32::from(c - b'a') + 0x41),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 0x30),
            _ => None,
        };
    }
    let n: u32 = k.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&n).then(|| 0x70 + n - 1)
}

/// 注册着的取词组合键。丢弃时注销并结束线程。
pub struct Hotkey {
    _thread: LoopThread,
}

impl Hotkey {
    /// 注册。被别的程序占用时返回错误"这个组合键已被其他程序占用"(K-07)。
    /// `on_press` 在热键线程上被调用,必须立即返回。
    pub fn register(keys: Keys, on_press: impl Fn() + Send + 'static) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let thread = LoopThread::start("qy-hotkey", move || {
            // SAFETY: 注册窗口类、建只收消息的窗口;失败时都清理
            unsafe {
                let inst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
                let class = w!("QingYuHotkey");
                let wc = WNDCLASSW { lpfnWndProc: Some(wnd_proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
                RegisterClassW(&wc);
                let win = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(inst.into()),
                    None,
                )
                .map_err(|e| e.to_string())?;
                let mut mods = MOD_NOREPEAT;
                if keys.ctrl {
                    mods |= MOD_CONTROL;
                }
                if keys.alt {
                    mods |= MOD_ALT;
                }
                if keys.shift {
                    mods |= MOD_SHIFT;
                }
                if RegisterHotKey(Some(win), HOTKEY_ID, HOT_KEY_MODIFIERS(mods.0), keys.vk).is_err() {
                    let _ = DestroyWindow(win);
                    let _ = tx.send(Err("这个组合键已被其他程序占用".into()));
                    return Err("这个组合键已被其他程序占用".into());
                }
                ON_PRESS.with(|f| *f.borrow_mut() = Some(Box::new(on_press)));
                let _ = tx.send(Ok(()));
                let cleanup: Cleanup = Box::new(move || {
                    let _ = UnregisterHotKey(Some(win), HOTKEY_ID);
                    let _ = DestroyWindow(win);
                    ON_PRESS.with(|f| *f.borrow_mut() = None);
                });
                Ok(cleanup)
            }
        });
        // 注册失败时线程已经退出,start 返回错误;成功时 rx 里是 Ok
        let thread = thread?;
        rx.recv().map_err(|_| "取词组合键线程意外退出".to_string())??;
        Ok(Self { _thread: thread })
    }
}

#[cfg(test)]
mod tests {
    use super::vk_of;

    #[test]
    fn virtual_keys() {
        assert_eq!(vk_of("q"), Some(0x51));
        assert_eq!(vk_of("A"), Some(0x41));
        assert_eq!(vk_of("0"), Some(0x30));
        assert_eq!(vk_of("f1"), Some(0x70));
        assert_eq!(vk_of("f12"), Some(0x7B));
        assert_eq!(vk_of("f13"), None);
        assert_eq!(vk_of("left"), None);
    }
}
