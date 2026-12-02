//! 解压与暂存目录校验(U-08、U-09)。
//!
//! zip 库自己也挡路径穿越(`enclosed_name`),这里不依赖它,逐条自己检查;有一条不合格就整个包都不要。

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{EXE_NAME, UpdateError, Version};

/// 解压的上限
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_entries: 1000, max_total: 500 * 1024 * 1024 }
    }
}

const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// 把条目名变成相对路径的各段;不合格时给出原因。`\` 当作分隔符(PowerShell 5.1 打的包会用它)。
pub fn entry_parts(name: &str) -> Result<Vec<String>, String> {
    let norm = name.replace('\\', "/");
    if norm.starts_with('/') {
        return Err(format!("{name}:是绝对路径"));
    }
    if norm.contains(':') {
        return Err(format!("{name}:含有 ':'"));
    }
    let mut parts = Vec::new();
    for (i, p) in norm.split('/').enumerate() {
        if p.is_empty() {
            // 目录条目末尾的 `/` 可以有;中间的空段不行
            if i + 1 == norm.split('/').count() && i > 0 {
                continue;
            }
            return Err(format!("{name}:路径里有空段"));
        }
        if p == "." || p == ".." {
            return Err(format!("{name}:含有 '{p}'"));
        }
        let stem = p.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
        if RESERVED.contains(&stem.as_str()) {
            return Err(format!("{name}:是 Windows 保留名"));
        }
        if p.ends_with('.') || p.ends_with(' ') || p.chars().any(|c| (c as u32) < 32 || "<>\"|?*".contains(c)) {
            return Err(format!("{name}:文件名不合法"));
        }
        parts.push(p.to_string());
    }
    if parts.is_empty() {
        return Err(format!("{name}:空路径"));
    }
    Ok(parts)
}

/// 解压到 `stage`(先清空)。失败时删掉 `stage`,不会有文件落到它外面。
pub fn extract(zip_path: &Path, stage: &Path, limits: Limits) -> Result<usize, UpdateError> {
    if stage.exists() {
        std::fs::remove_dir_all(stage)?;
    }
    let result = extract_inner(zip_path, stage, limits);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(stage);
    }
    result
}

fn extract_inner(zip_path: &Path, stage: &Path, limits: Limits) -> Result<usize, UpdateError> {
    let zerr = |e: zip::result::ZipError| UpdateError::Zip(e.to_string());
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zerr)?;
    if zip.len() > limits.max_entries {
        return Err(UpdateError::Zip(format!("条目太多({} 个)", zip.len())));
    }
    // 先把每一条都检查一遍,再动手写文件
    let mut plan: Vec<(usize, PathBuf, bool)> = Vec::new();
    let mut seen = HashSet::new();
    let mut declared = 0u64;
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(zerr)?;
        let name = String::from_utf8_lossy(f.name_raw()).into_owned();
        let parts = entry_parts(&name).map_err(UpdateError::Zip)?;
        if f.is_symlink() {
            return Err(UpdateError::Zip(format!("{name}:是符号链接")));
        }
        if f.encrypted() {
            return Err(UpdateError::Zip(format!("{name}:是加密的")));
        }
        let key = parts.join("/").to_lowercase();
        if !seen.insert(key) {
            return Err(UpdateError::Zip(format!("{name}:重名")));
        }
        declared = declared.saturating_add(f.size());
        if declared > limits.max_total {
            return Err(UpdateError::Zip("解压后太大".into()));
        }
        let rel: PathBuf = parts.iter().collect();
        plan.push((i, rel, f.is_dir()));
    }
    std::fs::create_dir_all(stage)?;
    let mut written = 0u64;
    let mut files = 0;
    for (i, rel, is_dir) in plan {
        let dest = stage.join(&rel);
        if is_dir {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let f = zip.by_index(i).map_err(zerr)?;
        let budget = limits.max_total - written;
        let mut out = std::fs::File::create(&dest)?;
        // 不信条目里声明的大小:实际解出来的也要限
        let n = std::io::copy(&mut f.take(budget + 1), &mut out)?;
        if n > budget {
            return Err(UpdateError::Zip("解压后太大".into()));
        }
        written += n;
        files += 1;
    }
    Ok(files)
}

/// 暂存目录校验:根目录下有 `qingyu.exe`,它的文件版本等于发布的版本(U-09)。
/// `file_version` 读程序的版本信息(`X.Y.Z`),由调用方传入(Windows 接口在 `platform`)。
pub fn validate_stage(stage: &Path, version: Version, file_version: &dyn Fn(&Path) -> Option<String>) -> Result<(), UpdateError> {
    let exe = stage.join(EXE_NAME);
    if !exe.is_file() {
        return Err(UpdateError::Stage(format!("没有 {EXE_NAME}")));
    }
    match file_version(&exe) {
        Some(v) if v == version.to_string() => Ok(()),
        Some(v) => Err(UpdateError::Stage(format!("{EXE_NAME} 的版本是 {v},不是 {version}"))),
        None => Err(UpdateError::Stage(format!("读不出 {EXE_NAME} 的版本"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    pub(crate) fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qy-update-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            w.start_file(*name, opt).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    /// U-08:合格的包
    #[test]
    fn u08_extract_ok() {
        let d = temp("ok");
        let z = d.join("a.zip");
        make_zip(&z, &[("qingyu.exe", b"exe"), ("README.txt", b"hi"), ("sub\\x.txt", b"x")]);
        let stage = d.join("stage-v1.0.0");
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("old.txt"), b"old").unwrap();
        assert_eq!(extract(&z, &stage, Limits::default()).unwrap(), 3);
        assert_eq!(std::fs::read(stage.join("qingyu.exe")).unwrap(), b"exe");
        assert_eq!(std::fs::read(stage.join("sub").join("x.txt")).unwrap(), b"x");
        assert!(!stage.join("old.txt").exists(), "先清空");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// U-08:恶意的包整个被拒绝,没有文件落到暂存目录外面
    #[test]
    fn u08_extract_rejects() {
        let d = temp("bad");
        type Entries<'a> = &'a [(&'a str, &'a [u8])];
        let cases: &[(&str, Entries)] = &[
            ("dotdot", &[("ok.txt", b"1"), ("../evil.txt", b"x")]),
            ("dotdot-bs", &[("..\\evil.txt", b"x")]),
            ("abs", &[("/evil.txt", b"x")]),
            ("drive", &[("C:/evil.txt", b"x")]),
            ("unc", &[("\\\\server\\share\\evil.txt", b"x")]),
            ("colon", &[("a:b.txt", b"x")]),
            ("reserved", &[("CON.txt", b"x")]),
            ("reserved2", &[("sub/nul", b"x")]),
            ("dup", &[("A.txt", b"1"), ("a.TXT", b"2")]),
        ];
        for (tag, entries) in cases {
            let z = d.join(format!("{tag}.zip"));
            make_zip(&z, entries);
            let stage = d.join("s").join(format!("stage-{tag}"));
            let r = extract(&z, &stage, Limits::default());
            assert!(matches!(r, Err(UpdateError::Zip(_))), "{tag}: {r:?}");
            assert!(!stage.exists(), "{tag}: 暂存目录已删");
        }
        assert!(!d.join("evil.txt").exists() && !d.join("s").join("evil.txt").exists());

        // 条目太多、太大
        let z = d.join("many.zip");
        make_zip(&z, &[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        assert!(extract(&z, &d.join("m"), Limits { max_entries: 2, max_total: 100 }).is_err());
        let z = d.join("big.zip");
        make_zip(&z, &[("a", &[0u8; 1000])]);
        assert!(extract(&z, &d.join("b"), Limits { max_entries: 10, max_total: 999 }).is_err());
        assert!(extract(&z, &d.join("b"), Limits { max_entries: 10, max_total: 1000 }).is_ok());
        // 不是 zip
        std::fs::write(d.join("junk.zip"), b"not a zip").unwrap();
        assert!(matches!(extract(&d.join("junk.zip"), &d.join("j"), Limits::default()), Err(UpdateError::Zip(_))));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn u08_entry_parts() {
        assert_eq!(entry_parts("a/b.txt").unwrap(), ["a", "b.txt"]);
        assert_eq!(entry_parts("a\\b.txt").unwrap(), ["a", "b.txt"]);
        assert_eq!(entry_parts("dir/").unwrap(), ["dir"]);
        for bad in ["", "/", "a//b", "./a", "a/./b", "a/..", "COM1", "lpt9.log", "a.", "a ", "a?b", "a|b"] {
            assert!(entry_parts(bad).is_err(), "{bad:?}");
        }
    }

    /// U-09
    #[test]
    fn u09_validate_stage() {
        let d = temp("stage");
        let v = Version::new(0, 2, 0);
        let fv = |s: &'static str| move |_: &Path| Some(s.to_string());
        assert!(matches!(validate_stage(&d, v, &fv("0.2.0")), Err(UpdateError::Stage(_))), "缺 exe");
        std::fs::write(d.join(EXE_NAME), b"x").unwrap();
        assert!(validate_stage(&d, v, &fv("0.2.0")).is_ok());
        assert!(matches!(validate_stage(&d, v, &fv("0.1.0")), Err(UpdateError::Stage(_))), "版本不符");
        assert!(validate_stage(&d, v, &|_: &Path| None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
