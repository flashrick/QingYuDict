//! 单实例(托盘与图标验收 T4)。
//!
//! 实例标识由数据目录算出,所以测试实例(各自的 `QINGYU_DATA_DIR`)与用户的程序互不影响。
//! 第二次启动时找到已有实例的托盘窗口,把一段数据用 `WM_COPYDATA` 交给它,然后退出;
//! 这一路上不读设置、不建目录、不写文件。数据的格式由调用方定(这里只管传)。

use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_COPYDATA,
};
use windows::core::PCWSTR;

use crate::tray::{COPYDATA_MAGIC, TRAY_CLASS, window_title};

/// 实例标识:数据目录规范化后(`/` 换成 `\`、去掉末尾的 `\`、转小写)的 FNV-1a 64 位散列,16 位十六进制。
pub fn instance_key(config_dir: &Path) -> String {
    let s = config_dir.to_string_lossy().replace('/', "\\");
    let s = s.trim_end_matches('\\').to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// 本进程持有的实例锁。进程结束时由系统释放(崩溃也一样),所以不提供释放的方法。
pub struct InstanceLock(#[allow(dead_code)] HANDLE);

// 句柄只在创建它的进程里有意义,不在线程之间使用
unsafe impl Send for InstanceLock {}
unsafe impl Sync for InstanceLock {}

pub enum Acquire {
    /// 本进程是第一个实例
    First(InstanceLock),
    /// 已有实例在运行
    AlreadyRunning,
}

/// 取实例锁(`Local\QingYuDict-<标识>` 互斥体)。
pub fn acquire(key: &str) -> Result<Acquire, String> {
    let name: Vec<u16> = format!("Local\\QingYuDict-{key}").encode_utf16().chain(Some(0)).collect();
    // SAFETY: 名字以 0 结尾;返回的句柄由 InstanceLock 持有到进程结束。
    unsafe {
        let h = CreateMutexW(None, false, PCWSTR(name.as_ptr())).map_err(|e| format!("创建实例锁失败: {e}"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(h);
            return Ok(Acquire::AlreadyRunning);
        }
        Ok(Acquire::First(InstanceLock(h)))
    }
}

/// 找已有实例的托盘窗口;对方可能还在启动,最多等 `wait`。
pub fn find_tray(key: &str, wait: Duration) -> Option<isize> {
    let class: Vec<u16> = TRAY_CLASS.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = window_title(key).encode_utf16().chain(Some(0)).collect();
    let start = Instant::now();
    loop {
        // SAFETY: 两个字符串都以 0 结尾。
        if let Ok(h) = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr())) }
            && !h.is_invalid()
        {
            return Some(h.0 as isize);
        }
        if start.elapsed() >= wait {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 把 `data` 交给已有实例:把"抢前台"的许可转给它,再发 `WM_COPYDATA`。
/// 返回已有实例的进程号。
pub fn hand_off(key: &str, data: &[u8]) -> Result<u32, String> {
    let hwnd = find_tray(key, Duration::from_secs(5)).ok_or("找不到已有实例的托盘窗口")?;
    let hwnd = HWND(hwnd as _);
    let mut pid = 0u32;
    // SAFETY: 窗口句柄来自 FindWindowW;数据在 SendMessageTimeoutW 返回前一直有效。
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // 用户刚启动了本进程,本进程有抢前台的许可;转给已有实例,它显示主窗口时才能到前台
        let _ = AllowSetForegroundWindow(pid);
        let cds = COPYDATASTRUCT { dwData: COPYDATA_MAGIC, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
        let mut result = 0usize;
        let r = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            3000,
            Some(&mut result),
        );
        if r.0 == 0 {
            return Err("已有实例没有回应".into());
        }
        if result != 1 {
            return Err("已有实例拒绝了消息".into());
        }
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-04:同一目录的不同写法得到同一个标识,不同目录不同。
    #[test]
    fn a04_key_normalization() {
        let k = instance_key(Path::new(r"C:\Users\Me\AppData\Roaming\QingYuDict"));
        assert_eq!(k.len(), 16);
        for same in [
            r"c:\users\me\appdata\roaming\qingyudict",
            r"C:\Users\Me\AppData\Roaming\QingYuDict\",
            "C:/Users/Me/AppData/Roaming/QingYuDict",
            r"C:/Users\Me/AppData\Roaming/QingYuDict//",
        ] {
            assert_eq!(instance_key(Path::new(same)), k, "{same}");
        }
        assert_ne!(instance_key(Path::new(r"C:\Users\Me\AppData\Roaming\QingYuDict2")), k);
        assert_ne!(instance_key(Path::new(r"E:\tmp\qy-test\config")), k);
        assert_ne!(instance_key(Path::new(r"E:\tmp\qy-test\config")), instance_key(Path::new(r"E:\tmp\qy-test2\config")));
    }

    #[test]
    fn mutex_detects_second_acquire() {
        let key = format!("unit-test-{}", std::process::id());
        let first = acquire(&key).unwrap();
        assert!(matches!(first, Acquire::First(_)));
        assert!(matches!(acquire(&key).unwrap(), Acquire::AlreadyRunning));
        let _keep = first;
    }
}
