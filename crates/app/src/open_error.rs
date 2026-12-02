//! 词典打不开的原因:把错误归类,给出中文说明(第 5 阶段 D3)。
//!
//! 界面上只显示中文说明;原文放在 `detail`,进调试状态和调试构建的控制台。
//! 认不出的错误例外:说明里带上原文,这时原文是唯一的线索。

use std::io;
use std::path::Path;

use dict_core::OpenError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenFailure {
    /// 类别,如 `not_found`(调试状态的 `error_kind`)
    pub kind: &'static str,
    /// 界面上的说明文字
    pub text: String,
    /// 错误的原文
    pub detail: String,
}

/// 路径是一个文件夹(打开前先查,免得得到含糊的"拒绝访问")
pub(crate) fn directory_failure(path: &Path) -> OpenFailure {
    OpenFailure {
        kind: "is_directory",
        text: "这是一个文件夹,不是词典文件".into(),
        detail: format!("{} 是一个文件夹", path.display()),
    }
}

pub(crate) fn open_failure(e: &OpenError) -> OpenFailure {
    let detail = e.to_string();
    let (kind, text) = classify_core(&e.source);
    let text = match (kind, e.mdd) {
        ("other", false) => format!("打不开这本词典:{detail}"),
        ("other", true) => format!("资源文件 {}:打不开:{detail}", file_name(&e.file)),
        (_, true) => format!("资源文件 {}:{text}", file_name(&e.file)),
        (_, false) => text,
    };
    OpenFailure { kind, text, detail }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn classify_core(e: &dict_core::Error) -> (&'static str, String) {
    match e {
        dict_core::Error::Index(i) => classify_index(i),
        dict_core::Error::Cancelled => ("other", String::new()),
    }
}

fn classify_index(e: &index::Error) -> (&'static str, String) {
    match e {
        index::Error::Mdx(m) => classify_mdx(m),
        // 读词典文件的错误在 Mdx 里;这里的是读写索引文件
        index::Error::Io(_) => ("index_write", "索引无法写入缓存目录,请检查磁盘空间和权限".into()),
        index::Error::Corrupt(_) | index::Error::Fst(_) => ("index_corrupt", "索引文件损坏".into()),
        index::Error::QueryTooComplex => ("other", String::new()),
    }
}

fn classify_mdx(e: &mdx::Error) -> (&'static str, String) {
    match e {
        mdx::Error::Io(io) => classify_io(io),
        mdx::Error::Format(_) => ("bad_format", "词典文件已损坏,或不是 MDX 格式".into()),
        mdx::Error::UnsupportedVersion(v) => ("unsupported_version", format!("不支持的词典格式({v} 版)")),
        mdx::Error::NeedsRegcode => ("needs_regcode", "需要注册码的加密词典,暂不支持".into()),
        mdx::Error::UnsupportedEncoding(enc) => ("unsupported_encoding", format!("不支持的文字编码({enc})")),
        mdx::Error::Decompress(_) => ("damaged", "词典数据损坏,无法解压".into()),
    }
}

fn classify_io(e: &io::Error) -> (&'static str, String) {
    // 32:另一个程序正在使用此文件;33:另一个程序已锁定文件的一部分
    match (e.kind(), e.raw_os_error()) {
        (_, Some(32 | 33)) => ("in_use", "词典文件正被其他程序占用".into()),
        (io::ErrorKind::NotFound, _) => ("not_found", "找不到词典文件,可能已被移动或删除".into()),
        (io::ErrorKind::PermissionDenied, _) => ("permission", "没有权限读取词典文件".into()),
        // 文件比文件头要求的短:与格式错误同一类
        (io::ErrorKind::UnexpectedEof, _) => ("bad_format", "词典文件已损坏,或不是 MDX 格式".into()),
        _ => ("other", String::new()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn err(source: impl Into<index::Error>, mdd: bool) -> OpenError {
        let file = PathBuf::from(if mdd { r"D:\词典\朗文.mdd" } else { r"D:\词典\朗文.mdx" });
        OpenError { file, mdd, source: dict_core::Error::Index(source.into()) }
    }

    fn io(kind: io::ErrorKind) -> mdx::Error {
        mdx::Error::Io(io::Error::from(kind))
    }

    /// 说明里不含英文系统信息:除 MDX、MDD、版本号和编码名外没有英文单词
    fn assert_chinese(text: &str, allowed: &[&str]) {
        assert!(!text.contains("os error"), "{text}");
        let mut word = String::new();
        for c in text.chars().chain([' ']) {
            if c.is_ascii_alphabetic() {
                word.push(c);
            } else if !word.is_empty() {
                assert!(["MDX", "MDD"].contains(&word.as_str()) || allowed.contains(&word.as_str()), "{text} 里有英文 {word}");
                word.clear();
            }
        }
    }

    /// A-11:每一类错误的类别和说明
    #[test]
    fn a11_open_failures() {
        let cases: Vec<(OpenError, &str, &str)> = vec![
            (err(io(io::ErrorKind::NotFound), false), "not_found", "找不到词典文件,可能已被移动或删除"),
            (err(io(io::ErrorKind::PermissionDenied), false), "permission", "没有权限读取词典文件"),
            (err(mdx::Error::Io(io::Error::from_raw_os_error(32)), false), "in_use", "词典文件正被其他程序占用"),
            (err(mdx::Error::Io(io::Error::from_raw_os_error(33)), false), "in_use", "词典文件正被其他程序占用"),
            (err(io(io::ErrorKind::UnexpectedEof), false), "bad_format", "词典文件已损坏,或不是 MDX 格式"),
            (err(mdx::Error::Format("x".into()), false), "bad_format", "词典文件已损坏,或不是 MDX 格式"),
            (err(mdx::Error::UnsupportedVersion("3.0".into()), false), "unsupported_version", "不支持的词典格式(3.0 版)"),
            (err(mdx::Error::NeedsRegcode, false), "needs_regcode", "需要注册码的加密词典,暂不支持"),
            (err(mdx::Error::UnsupportedEncoding("EUC-KR".into()), false), "unsupported_encoding", "不支持的文字编码(EUC-KR)"),
            (err(mdx::Error::Decompress("bad".into()), false), "damaged", "词典数据损坏,无法解压"),
            (err(index::Error::Io(io::Error::from(io::ErrorKind::PermissionDenied)), false), "index_write", "索引无法写入缓存目录,请检查磁盘空间和权限"),
            (err(index::Error::Corrupt("x".into()), false), "index_corrupt", "索引文件损坏"),
            (err(mdx::Error::Format("x".into()), true), "bad_format", "资源文件 朗文.mdd:词典文件已损坏,或不是 MDX 格式"),
        ];
        for (e, kind, text) in cases {
            let f = open_failure(&e);
            assert_eq!((f.kind, f.text.as_str()), (kind, text));
            assert_eq!(f.detail, e.to_string(), "原文保留");
            // 文件名的扩展名不算
            assert_chinese(&f.text, &["EUC", "KR", "mdd"]);
        }

        // 认不出的:说明带原文
        let f = open_failure(&err(io(io::ErrorKind::Other), false));
        assert_eq!(f.kind, "other");
        assert!(f.text.starts_with("打不开这本词典:") && f.text.contains(&f.detail), "{}", f.text);
        let f = open_failure(&err(io(io::ErrorKind::Other), true));
        assert!(f.text.starts_with("资源文件 朗文.mdd:"), "{}", f.text);

        let f = directory_failure(Path::new(r"D:\x.mdx"));
        assert_eq!((f.kind, f.text.as_str()), ("is_directory", "这是一个文件夹,不是词典文件"));
    }
}
