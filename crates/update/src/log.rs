//! `updates\update.log`(U-28):更新的每一步都记下来,带时间(UTC)。超过 256 KB 时改名为 `update.log.1`。
//! 发布构建没有控制台,这是更新出问题时唯一的线索。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_LOG: u64 = 256 * 1024;

#[derive(Debug, Clone)]
pub struct Log {
    path: Option<PathBuf>,
}

impl Log {
    pub fn new(updates_dir: &Path) -> Self {
        Log { path: Some(updates_dir.join("update.log")) }
    }

    /// 什么都不写(测试用)
    pub fn none() -> Self {
        Log { path: None }
    }

    pub fn line(&self, msg: impl AsRef<str>) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::metadata(path).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
            let _ = std::fs::rename(path, path.with_extension("log.1"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{} [{}] {}", timestamp(SystemTime::now()), std::process::id(), msg.as_ref());
        }
    }
}

/// `2026-12-01 08:30:05Z`
pub fn timestamp(t: SystemTime) -> String {
    let secs = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // 由天数推公历日期(Howard Hinnant 的算法)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn u28_timestamp_and_rotation() {
        assert_eq!(timestamp(SystemTime::UNIX_EPOCH), "1970-01-01 00:00:00Z");
        assert_eq!(timestamp(SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_577_805)), "2025-12-01 08:30:05Z");
        assert_eq!(timestamp(SystemTime::UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29 00:00:00Z");

        let d = std::env::temp_dir().join(format!("qy-update-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let log = Log::new(&d);
        log.line("第一行");
        let p = d.join("update.log");
        assert!(std::fs::read_to_string(&p).unwrap().contains("第一行"));
        std::fs::write(&p, vec![b'x'; (MAX_LOG + 1) as usize]).unwrap();
        log.line("新文件");
        assert!(d.join("update.log.1").exists());
        assert!(std::fs::metadata(&p).unwrap().len() < 200);
        let _ = std::fs::remove_dir_all(&d);
    }
}
