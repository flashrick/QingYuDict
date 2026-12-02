//! 本机时区(查词历史的时间显示,第 9 阶段 A-16)。

use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

/// 本地时间比 UTC 早多少毫秒(东八区为 8 小时)。取不到时为 0。
/// 用的是现在的偏移(含夏令时),旧记录在夏令时切换前后可能差一小时,只影响显示。
pub fn utc_offset_ms() -> i64 {
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: 传入有效的结构体指针,系统只往里写
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = match id {
        // TIME_ZONE_ID_DAYLIGHT
        2 => tz.Bias + tz.DaylightBias,
        // TIME_ZONE_ID_INVALID
        u32::MAX => return 0,
        _ => tz.Bias + tz.StandardBias,
    };
    -(i64::from(bias)) * 60_000
}
