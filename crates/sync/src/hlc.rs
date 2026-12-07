//! 混合逻辑时钟与印记(架构文档 12.5)。
//!
//! HLC 是 64 位整数:高 48 位是物理毫秒,低 16 位是计数。印记是 `{hlc:016x}-{设备}`,
//! 固定长度,按字符串比较就是全序。合并时"印记大的为准"。

/// 物理毫秒 → 这一毫秒里最小的 HLC
pub fn from_ms(ms: i64) -> u64 {
    (ms.max(0) as u64) << 16
}

/// HLC 里的物理毫秒
pub fn ms_of(h: u64) -> i64 {
    (h >> 16) as i64
}

/// 本机产生一条操作时的 HLC:不小于现在,且比上一个大
pub fn tick(last: u64, now_ms: i64) -> u64 {
    from_ms(now_ms).max(last + 1)
}

/// 收到别人的操作之后:本机的时钟不落在它后面
pub fn observe(last: u64, remote: u64) -> u64 {
    last.max(remote)
}

pub fn stamp(h: u64, device: &str) -> String {
    format!("{h:016x}-{device}")
}

/// 印记里的 HLC(格式不对时为 0)
pub fn stamp_hlc(st: &str) -> u64 {
    st.get(..16).and_then(|s| u64::from_str_radix(s, 16).ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order() {
        let a = tick(0, 1_796_600_000_000);
        let b = tick(a, 1_796_600_000_000);
        assert_eq!(b, a + 1);
        // 时钟往回拨也不变小
        assert_eq!(tick(b, 1_000), b + 1);
        assert_eq!(ms_of(a), 1_796_600_000_000);
        assert!(stamp(a, "ffff") < stamp(b, "0000"));
        assert!(stamp(a, "0001") < stamp(a, "0002"));
        assert_eq!(stamp_hlc(&stamp(b, "8f3a")), b);
        assert_eq!(stamp(117_741_977_600_000_000, "8f3a2c1d9e0b4a77"), "01a24db46e000000-8f3a2c1d9e0b4a77");
        assert_eq!(stamp_hlc(""), 0);
        assert_eq!(observe(5, 9), 9);
        assert_eq!(observe(9, 5), 9);
    }
}
