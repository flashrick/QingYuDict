//! 自动更新要用的系统接口(验收文档《自动更新与首个发布》D1):等进程退出、启动进程、
//! 读程序的版本、是否有管理员权限、"以管理员身份运行"、消息框。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessId, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW, IDYES, SW_SHOWNORMAL,
};
use windows::core::PCWSTR;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// 等进程 `pid` 退出,最多 `timeout`。进程已经不在(或打不开)时立即返回真。
pub fn wait_pid(pid: u32, timeout: Duration) -> bool {
    // SAFETY: 打开的句柄在本函数里关闭。
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let r = WaitForSingleObject(h, timeout.as_millis().min(u32::MAX as u128 - 1) as u32);
        let _ = CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

/// 程序的版本信息里的 `FILEVERSION`(只取前三段,`X.Y.Z`)
pub fn file_version(path: &Path) -> Option<String> {
    let p = wide(path.as_os_str());
    // SAFETY: 缓冲区大小由 GetFileVersionInfoSizeW 给出;VerQueryValueW 返回的指针指向缓冲区内部。
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(p.as_ptr()), None, size, buf.as_mut_ptr().cast()).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let root: Vec<u16> = "\\".encode_utf16().chain(Some(0)).collect();
        if !VerQueryValueW(buf.as_ptr().cast(), PCWSTR(root.as_ptr()), &mut ptr, &mut len).as_bool()
            || ptr.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = &*(ptr as *const VS_FIXEDFILEINFO);
        if info.dwSignature != 0xFEEF04BD {
            return None;
        }
        Some(format!("{}.{}.{}", info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xFFFF, info.dwFileVersionLS >> 16))
    }
}

/// 本进程是否以管理员身份(已提升)运行
pub fn is_elevated() -> bool {
    // SAFETY: 令牌句柄在本函数里关闭;输出结构体大小与传入的长度一致。
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut e).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && e.TokenIsElevated != 0
    }
}

/// 本进程不是管理员、而这个窗口所属的程序是(或者查不了它的权限):
/// 系统会静默拦下发给它的按键(AI 改句的"应用"据此不发 Ctrl+V)
pub fn window_above_us(window: isize) -> bool {
    if is_elevated() {
        return false;
    }
    let pid = crate::window_info::window_pid(window);
    if pid == 0 {
        return false;
    }
    // SAFETY: 进程和令牌句柄都在本函数里关闭;输出结构体大小与传入的长度一致。
    unsafe {
        let Ok(process) = OpenProcess(
            windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) else {
            return false;
        };
        let mut token = HANDLE::default();
        // 已提升的进程,普通权限一般打不开它的令牌
        let above = if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_err() {
            true
        } else {
            let mut e = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some((&raw mut e).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && e.TokenIsElevated != 0
        };
        let _ = CloseHandle(process);
        above
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunAsError {
    /// 用户在 UAC 里点了"否"
    Declined,
    Failed(String),
}

/// 以管理员身份启动 `exe`(UAC),返回新进程的进程号。`params` 是拼好的参数串。
pub fn run_as(exe: &Path, params: &str, dir: &Path) -> Result<u32, RunAsError> {
    let (file, params, dir) = (wide(exe.as_os_str()), wide(OsStr::new(params)), wide(dir.as_os_str()));
    let verb = wide(OsStr::new("runas"));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: 各字符串在调用期间有效;返回的进程句柄在本函数里关闭。
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() { RunAsError::Declined } else { RunAsError::Failed(e.to_string()) });
        }
        if info.hProcess.is_invalid() {
            return Err(RunAsError::Failed("没有拿到进程句柄".into()));
        }
        let pid = GetProcessId(info.hProcess);
        let _ = CloseHandle(info.hProcess);
        Ok(pid)
    }
}

/// 模态的系统消息框。会在里面转消息循环,不要在界面线程上调用。
pub fn message(title: &str, text: &str, warning: bool) {
    let (t, x) = (wide(OsStr::new(title)), wide(OsStr::new(text)));
    let icon = if warning { MB_ICONWARNING } else { MB_ICONINFORMATION };
    // SAFETY: 字符串在调用期间有效。
    unsafe {
        MessageBoxW(None, PCWSTR(x.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST);
    }
}

/// 问"是/否",点"是"时返回真。不要在界面线程上调用。
pub fn ask_yes_no(title: &str, text: &str) -> bool {
    let (t, x) = (wide(OsStr::new(title)), wide(OsStr::new(text)));
    // SAFETY: 同上。
    unsafe {
        MessageBoxW(None, PCWSTR(x.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST)
            == IDYES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_helpers() {
        // 测试程序本身没有版本信息
        let exe = std::env::current_exe().unwrap();
        assert_eq!(file_version(&exe), None);
        // 系统程序有
        let notepad = Path::new(r"C:\Windows\System32\notepad.exe");
        if notepad.exists() {
            let v = file_version(notepad).expect("notepad 有版本");
            assert_eq!(v.split('.').count(), 3, "{v}");
        }
        // 不存在的进程:立即返回
        assert!(wait_pid(u32::MAX - 3, Duration::from_secs(5)));
        // 自己:等不到退出
        assert!(!wait_pid(std::process::id(), Duration::from_millis(50)));
        let _ = is_elevated();
    }
}
