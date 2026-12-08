//! 注入按键:全部在这里(第 10 阶段 G-06)。三处用到:
//! 模拟复制(D2,向别的程序发 Ctrl+C),第 6 阶段起抢前台时的一次 Alt(`screen::activate`),
//! 以及 AI 改句的"应用"(向原来的程序发 Ctrl+V)。
//!
//! 每个注入的按键都带本程序的标记 [`crate::hook::INJECTED_MARK`],两个键盘钩子见到它都跳过(A-17)。

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL,
    VK_MENU,
};

use crate::hook::INJECTED_MARK;

static INJECTED: AtomicU64 = AtomicU64::new(0);

/// 本程序注入过的按键个数(状态里的 `select.injected_keys`)
pub fn injected_keys() -> u64 {
    INJECTED.load(Ordering::Relaxed)
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: INJECTED_MARK,
            },
        },
    }
}

/// 按一下 Alt(系统拒绝抢前台时的通行办法,见 `screen::activate`)
pub fn tap_alt() {
    let inputs = [key(VK_MENU, false), key(VK_MENU, true)];
    // SAFETY: 同下
    let n = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    INJECTED.fetch_add(u64::from(n), Ordering::Relaxed);
}

/// 发 Ctrl 按下、C 按下、C 松开、Ctrl 松开(A-13)。返回系统接受的个数是否为 4。
pub fn send_copy() -> Result<(), String> {
    let c = VIRTUAL_KEY(0x43);
    let inputs = [key(VK_CONTROL, false), key(c, false), key(c, true), key(VK_CONTROL, true)];
    // SAFETY: 传入有效的 INPUT 数组和它的元素大小
    let n = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    INJECTED.fetch_add(u64::from(n), Ordering::Relaxed);
    if n as usize == inputs.len() { Ok(()) } else { Err(format!("系统只接受了 {n} 个按键")) }
}

/// 发 Ctrl 按下、V 按下、V 松开、Ctrl 松开(AI 改句的"应用")。返回系统接受的个数是否为 4。
pub fn send_paste() -> Result<(), String> {
    let v = VIRTUAL_KEY(0x56);
    let inputs = [
        key(VK_CONTROL, false),
        key(v, false),
        key(v, true),
        key(VK_CONTROL, true),
    ];
    // SAFETY: 传入有效的 INPUT 数组和它的元素大小
    let n = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    INJECTED.fetch_add(u64::from(n), Ordering::Relaxed);
    if n as usize == inputs.len() {
        Ok(())
    } else {
        Err(format!("系统只接受了 {n} 个按键"))
    }
}
