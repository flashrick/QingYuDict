//! 本进程的创建时间和内存用量(调试接口的计时与内存,架构文档 7.5.6)。

use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// 1601-01-01 到 1970-01-01 之间的 100 纳秒数
const FILETIME_UNIX_OFFSET: u64 = 116_444_736_000_000_000;

/// 本进程的内存用量(字节)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    /// 工作集:当前在物理内存里的页,含读过的内存映射文件
    pub working_set: u64,
    /// 私有提交量:只属于本进程的内存(堆、块缓存等)
    pub private_bytes: u64,
}

/// 本进程的创建时间。
pub fn creation_time() -> Option<SystemTime> {
    let (mut created, mut exited, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: GetCurrentProcess 返回伪句柄,不需要关闭;四个输出参数都指向本函数里的变量。
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user).ok()? };
    filetime_to_system(created)
}

fn filetime_to_system(t: FILETIME) -> Option<SystemTime> {
    let ticks = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let since_unix = ticks.checked_sub(FILETIME_UNIX_OFFSET)?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(since_unix.saturating_mul(100)))
}

/// 本进程现在的内存用量。
pub fn memory() -> Option<Memory> {
    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    // SAFETY: 传入的结构体大小与 cb 一致;EX 版本以 PROCESS_MEMORY_COUNTERS 开头,可以按它传。
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb).ok()?;
    }
    Some(Memory { working_set: c.WorkingSetSize as u64, private_bytes: c.PrivateUsage as u64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_conversion() {
        let t = |ticks: u64| FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        assert_eq!(filetime_to_system(t(FILETIME_UNIX_OFFSET)), Some(SystemTime::UNIX_EPOCH));
        assert_eq!(
            filetime_to_system(t(FILETIME_UNIX_OFFSET + 15_000_000)),
            Some(SystemTime::UNIX_EPOCH + Duration::from_millis(1500))
        );
        assert_eq!(filetime_to_system(t(1)), None);
    }

    #[test]
    fn own_process() {
        let created = creation_time().expect("创建时间");
        let age = SystemTime::now().duration_since(created).expect("创建时间不晚于现在");
        assert!(age < Duration::from_secs(3600), "测试进程刚启动: {age:?}");
        let m = memory().expect("内存用量");
        assert!(m.working_set > 0 && m.private_bytes > 0, "{m:?}");
    }
}
