//! 第 9 阶段的追加写记录文件(查词历史和生词本共用,第 9 阶段 D1)。
//! 第 10 阶段起数据存在数据库里(words_db.rs),这里只留读取和解析,给迁移用(D6)。
//!
//! 文件第一行是格式标记(如 `# QingYuDict history 1`),之后每行一条记录。
//! 读取:坏行(格式不对、不是 UTF-8、写到一半的最后一行)跳过并计数,其余照用;
//! 第一行不认识时整个文件不用,本次也不写它(H-10)。
//! 写入:每个文件一个后台线程,按顺序执行;写失败的行留着,下一次写入时一起补上(H-11)。
//! 不 `fsync`(H-12)。

use std::fs;
use std::path::Path;

pub const HISTORY_HEADER: &str = "# QingYuDict history 1";
pub const VOCAB_HEADER: &str = "# QingYuDict vocab 1";

/// 读出来的原始内容(还没按各自的格式解析)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Raw {
    /// 第一行之后的各行(去掉行尾的 `\r`),不含坏行
    pub lines: Vec<String>,
    /// 不是 UTF-8 的行和写到一半的最后一行
    pub bad_lines: usize,
    /// 文件里的总行数(含第一行)
    pub file_lines: usize,
    /// 最后一行没有换行:下一次追加前先补一个
    pub needs_newline: bool,
    /// 文件是空的(连第一行都没有):下一次追加前先写第一行
    pub needs_header: bool,
}

/// 读文件的错误。版本不认识和读不了都让这次运行不写这个文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// 第一行不是预期的格式标记
    Version(String),
    Io(String),
}


/// 解析文件内容(纯函数)。
pub fn parse(bytes: &[u8], header: &str) -> Result<Raw, LoadError> {
    let mut raw = Raw::default();
    if bytes.is_empty() {
        raw.needs_header = true;
        return Ok(raw);
    }
    let complete = bytes.ends_with(b"\n");
    let mut parts: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if complete {
        parts.pop();
    }
    raw.file_lines = parts.len();
    let strip = |l: &[u8]| -> Option<String> {
        let l = l.strip_suffix(b"\r").unwrap_or(l);
        std::str::from_utf8(l).ok().map(str::to_string)
    };
    let first = strip(parts[0]).unwrap_or_else(|| String::from_utf8_lossy(parts[0]).into_owned());
    let first = first.trim_start_matches('\u{feff}');
    if first != header {
        return Err(LoadError::Version(first.to_string()));
    }
    let last = parts.len() - 1;
    for (i, p) in parts.iter().enumerate().skip(1) {
        if i == last && !complete {
            // 写到一半的最后一行
            raw.bad_lines += 1;
            raw.needs_newline = true;
            continue;
        }
        match strip(p) {
            Some(l) if !l.is_empty() => raw.lines.push(l),
            Some(_) => {}
            None => raw.bad_lines += 1,
        }
    }
    if parts.len() == 1 && !complete {
        raw.needs_newline = true;
    }
    Ok(raw)
}

/// 读文件。不存在时返回空内容(下一次写时建文件)。
pub fn read(path: &Path, header: &str) -> Result<Raw, LoadError> {
    match fs::read(path) {
        Ok(bytes) => parse(&bytes, header),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Raw { needs_header: true, ..Raw::default() }),
        Err(e) => Err(LoadError::Io(io_text(&e))),
    }
}

pub fn io_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "没有写入权限".to_string(),
        _ if e.raw_os_error() == Some(5) => "没有写入权限".to_string(),
        _ => e.to_string(),
    }
}

/// 一条记录的时间戳和词:`<毫秒>\t<词>`
pub fn split_stamped(line: &str) -> Option<(i64, &str)> {
    let (ms, word) = line.split_once('\t')?;
    let ms: i64 = ms.parse().ok()?;
    (!word.is_empty() && !word.contains('\t')).then_some((ms, word))
}

/// 测试用的时钟偏移(调试选项 `clock_offset_ms`,只在测试模式下可设;第 10 阶段 W-30)
static CLOCK_OFFSET_MS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub fn set_clock_offset_ms(ms: i64) {
    CLOCK_OFFSET_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

pub fn clock_offset_ms() -> i64 {
    CLOCK_OFFSET_MS.load(std::sync::atomic::Ordering::Relaxed)
}

/// 现在的 UTC 毫秒(加上测试用的偏移)
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
        + clock_offset_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = HISTORY_HEADER;

    #[test]
    fn parse_basic_and_bad_lines() {
        let mut bytes = format!("{H}\n1\tapple\nbad\n2\twent\n").into_bytes();
        bytes.extend_from_slice(b"\xff\xfe\n3\tpart");
        let r = parse(&bytes, H).unwrap();
        assert_eq!(r.lines, ["1\tapple", "bad", "2\twent"]);
        assert_eq!(r.bad_lines, 2, "非 UTF-8 一行、没写完一行");
        assert!(r.needs_newline);
        assert_eq!(r.file_lines, 6);
        assert!(!r.needs_header);
    }

    #[test]
    fn parse_empty_and_header_only() {
        let r = parse(b"", H).unwrap();
        assert!(r.needs_header && r.lines.is_empty());
        let r = parse(format!("{H}\n").as_bytes(), H).unwrap();
        assert!(r.lines.is_empty() && !r.needs_newline && r.bad_lines == 0);
        let r = parse(format!("{H}\r\n1\ta\r\n").as_bytes(), H).unwrap();
        assert_eq!(r.lines, ["1\ta"], "CRLF 也认");
    }

    #[test]
    fn parse_unknown_version() {
        assert_eq!(parse(b"# QingYuDict history 9\n1\ta\n", H), Err(LoadError::Version("# QingYuDict history 9".into())));
        assert!(parse(b"hello\n", H).is_err());
    }

    #[test]
    fn split_stamped_rules() {
        assert_eq!(split_stamped("17\tapple pie"), Some((17, "apple pie")));
        assert_eq!(split_stamped("x\tapple"), None);
        assert_eq!(split_stamped("17\t"), None);
        assert_eq!(split_stamped("17"), None);
        assert_eq!(split_stamped("17\ta\tb"), None);
    }


}
