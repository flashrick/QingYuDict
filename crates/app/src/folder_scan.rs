//! 添加词典文件夹(第 9 阶段 F-01 ~ F-11):递归找出文件夹里的 `.mdx`。
//!
//! 只列目录,不打开、不写任何文件(A-03)。有深度、数量和链接的防护(A-07)。
//! 文件系统操作经 [`Fs`],单元测试里用假的文件系统模拟出错、链接和深层目录。

use std::path::{Path, PathBuf};

/// 最多进入到第几层(根目录是第 0 层)
pub const MAX_DEPTH: usize = 8;
/// 一共最多查看多少个目录项
pub const MAX_ENTRIES: usize = 50_000;
/// 一次最多添加多少本(F-07)
pub const MAX_ADD: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    /// 符号链接、目录联接等(reparse point):不进入,也不当作文件
    Link,
}

pub trait Fs {
    /// 根目录本身是什么
    fn kind(&self, path: &Path) -> std::io::Result<Kind>;
    /// 列出目录里的各项:(名称, 种类)
    fn list(&self, dir: &Path) -> std::io::Result<Vec<(String, Kind)>>;
}

/// 真实的文件系统
pub struct RealFs;

fn kind_of(m: &std::fs::Metadata) -> Kind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Kind::Link;
        }
    }
    if m.file_type().is_symlink() {
        Kind::Link
    } else if m.is_dir() {
        Kind::Dir
    } else {
        Kind::File
    }
}

impl Fs for RealFs {
    fn kind(&self, path: &Path) -> std::io::Result<Kind> {
        // 根目录本身是联接时照常进入(用户选的就是它)
        std::fs::metadata(path).map(|m| if m.is_dir() { Kind::Dir } else { Kind::File })
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<(String, Kind)>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let kind = match std::fs::symlink_metadata(e.path()) {
                Ok(m) => kind_of(&m),
                Err(_) => continue,
            };
            out.push((e.file_name().to_string_lossy().into_owned(), kind));
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanError {
    NotFound,
    NotADirectory,
    Unreadable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// 找到的 `.mdx`,按 A-06 的顺序
    pub found: Vec<PathBuf>,
    pub unreadable: usize,
    pub links: usize,
    pub truncated: bool,
}

/// 扫描(A-05 ~ A-08)
pub fn scan_folder(fs: &dyn Fs, root: &Path) -> Result<Scan, ScanError> {
    match fs.kind(root) {
        Ok(Kind::Dir) => {}
        Ok(_) => return Err(ScanError::NotADirectory),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ScanError::NotFound),
        Err(_) => return Err(ScanError::Unreadable),
    }
    let mut scan = Scan::default();
    let mut found: Vec<(Vec<String>, PathBuf)> = Vec::new();
    let mut seen = 0usize;
    // (目录, 层级, 相对路径的各级名称)
    let mut stack: Vec<(PathBuf, usize, Vec<String>)> = vec![(root.to_path_buf(), 0, Vec::new())];
    'outer: while let Some((dir, depth, rel)) = stack.pop() {
        let items = match fs.list(&dir) {
            Ok(items) => items,
            Err(_) if depth == 0 => return Err(ScanError::Unreadable),
            Err(_) => {
                scan.unreadable += 1;
                continue;
            }
        };
        for (name, kind) in items {
            seen += 1;
            if seen > MAX_ENTRIES {
                scan.truncated = true;
                break 'outer;
            }
            let mut r = rel.clone();
            r.push(name.to_lowercase());
            match kind {
                Kind::Link => scan.links += 1,
                Kind::Dir => {
                    if depth + 1 > MAX_DEPTH {
                        scan.truncated = true;
                    } else {
                        stack.push((dir.join(&name), depth + 1, r));
                    }
                }
                Kind::File => {
                    let is_mdx = Path::new(&name).extension().is_some_and(|e| e.eq_ignore_ascii_case("mdx"));
                    if is_mdx {
                        found.push((r, dir.join(&name)));
                    }
                }
            }
        }
    }
    // 逐级比较各级名称(小写后按码点)
    found.sort_by(|a, b| a.0.cmp(&b.0));
    scan.found = found.into_iter().map(|(_, p)| p).collect();
    Ok(scan)
}

/// 一次添加文件夹的结果(调试状态的 `folder_scan.last`)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderResult {
    pub path: PathBuf,
    pub found: usize,
    pub added: usize,
    pub already: usize,
    /// 路径不同,但内容和列表里的词典相同,跳过(B-03)
    pub same_content: usize,
    pub unreadable: usize,
    pub links: usize,
    pub truncated: bool,
    pub too_many: bool,
    pub error: Option<ScanError>,
    pub ms: f64,
}

/// 状态栏文字(A-09,D2 的表)
pub fn folder_notice(r: &FolderResult) -> String {
    let main = match r.error {
        Some(ScanError::NotFound) => return "找不到这个文件夹".into(),
        Some(ScanError::NotADirectory) => return "这不是一个文件夹".into(),
        Some(ScanError::Unreadable) => return "无法读取这个文件夹".into(),
        None if r.too_many => format!(
            "文件夹里有 {} 本新词典,一次最多添加 {MAX_ADD} 本,请选择小一些的文件夹",
            r.found - r.already - r.same_content
        ),
        None if r.found == 0 => "文件夹里没有找到 .mdx 词典".into(),
        None if r.added == 0 && r.same_content == 0 => format!("文件夹里的 {} 本词典都已在列表里", r.already),
        None if r.added == 0 => format!(
            "文件夹里的 {} 本词典都已在列表里(其中 {} 本是内容相同的副本)",
            r.already + r.same_content,
            r.same_content
        ),
        None => {
            let mut s = format!("从文件夹添加了 {} 本词典", r.added);
            if r.already > 0 {
                s += &format!(",{} 本已在列表里", r.already);
            }
            if r.same_content > 0 {
                s += &format!(",{} 本和列表里的词典内容相同", r.same_content);
            }
            s
        }
    };
    let mut parts = vec![main];
    if r.unreadable > 0 {
        parts.push(format!("{} 个子文件夹无法读取,已跳过", r.unreadable));
    }
    if r.truncated {
        parts.push("文件夹太大或层级太深,只查看了一部分".into());
    }
    parts.join(";")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// 假的文件系统:路径(用 `/` 分隔、相对于 `R`)→ 内容
    #[derive(Default)]
    struct FakeFs {
        dirs: HashMap<String, Vec<(String, Kind)>>,
        broken: Vec<String>,
    }

    impl FakeFs {
        fn key(p: &Path) -> String {
            p.to_string_lossy().replace('\\', "/")
        }
        fn dir(mut self, path: &str, items: &[(&str, Kind)]) -> Self {
            self.dirs.insert(path.into(), items.iter().map(|(n, k)| (n.to_string(), *k)).collect());
            self
        }
    }

    impl Fs for FakeFs {
        fn kind(&self, path: &Path) -> std::io::Result<Kind> {
            let k = Self::key(path);
            if self.dirs.contains_key(&k) || self.broken.contains(&k) {
                Ok(Kind::Dir)
            } else if k == "R/file.mdx" {
                Ok(Kind::File)
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }
        fn list(&self, dir: &Path) -> std::io::Result<Vec<(String, Kind)>> {
            self.dirs.get(&Self::key(dir)).cloned().ok_or_else(|| std::io::ErrorKind::PermissionDenied.into())
        }
    }

    use Kind::{Dir, File, Link};

    fn names(s: &Scan) -> Vec<String> {
        s.found.iter().map(|p| FakeFs::key(p).trim_start_matches("R/").to_string()).collect()
    }

    /// A-05、A-06:只认 .mdx 文件,按相对路径排序
    #[test]
    fn a05_a06_find_and_sort() {
        let fs = FakeFs::default()
            .dir("R", &[("b.MDX", File), ("a.mdd", File), ("Sub", Dir), ("dir.mdx", Dir), ("x.txt", File), ("A.mdx", File)])
            .dir("R/Sub", &[("c.mdx", File), ("c.mdd", File)])
            .dir("R/dir.mdx", &[("d.mdx", File)]);
        let s = scan_folder(&fs, Path::new("R")).unwrap();
        assert_eq!(names(&s), ["A.mdx", "b.MDX", "dir.mdx/d.mdx", "Sub/c.mdx"]);
        assert_eq!((s.unreadable, s.links, s.truncated), (0, 0, false));
    }

    /// A-06:真实目录的顺序(测试词典目录不存在时跳过)
    #[test]
    #[ignore = "需要测试词典目录;cargo test -- --ignored 运行"]
    fn a06_real_root_order() {
        let root = std::env::var_os("QINGYU_TEST_DICTS").map_or_else(|| PathBuf::from(r"D:\Program Files\pack_en\content"), PathBuf::from);
        assert!(root.is_dir(), "测试词典目录不存在: {}", root.display());
        let s = scan_folder(&RealFs, &root).unwrap();
        let rel: Vec<String> = s.found.iter().map(|p| p.strip_prefix(&root).unwrap().display().to_string()).collect();
        assert_eq!(rel.len(), 7, "{rel:?}");
        let firsts: Vec<String> = rel.iter().map(|r| r.split('\\').next().unwrap().to_string()).collect();
        assert!(firsts[0].starts_with("21世纪"), "{firsts:?}");
        assert!(firsts[1].starts_with("COCA"), "{firsts:?}");
        assert!(firsts[2].starts_with("collins"), "{firsts:?}");
        assert!(firsts[3].starts_with("LDOCE"), "{firsts:?}");
        assert!(firsts[4].starts_with("USE THE RIGHT WORD"), "{firsts:?}");
        assert!(firsts[5].starts_with("朗文"), "{firsts:?}");
        assert!(firsts[6].starts_with("牛津"), "{firsts:?}");
    }

    /// A-07:深度、数量、链接、读不了的子文件夹
    #[test]
    fn a07_guards() {
        let mut fs = FakeFs::default().dir("R", &[("a.mdx", File), ("loop", Link), ("locked", Dir), ("d1", Dir)]);
        let mut p = "R/d1".to_string();
        for i in 2..=9 {
            fs = fs.dir(&p, &[(&format!("d{i}"), Dir), ("f.mdx", File)]);
            p = format!("{p}/d{i}");
        }
        fs = fs.dir(&p, &[("deep.mdx", File)]);
        let s = scan_folder(&fs, Path::new("R")).unwrap();
        assert_eq!(s.links, 1);
        assert_eq!(s.unreadable, 1);
        assert!(s.truncated, "第 9 层不进入");
        assert!(!names(&s).iter().any(|n| n.ends_with("deep.mdx")));
        assert_eq!(s.found.len(), 1 + 8, "根目录 1 本,d1 ~ d8 各 1 本");

        let many: Vec<(String, Kind)> = (0..MAX_ENTRIES + 10).map(|i| (format!("{i}.mdx"), File)).collect();
        let mut fs = FakeFs::default();
        fs.dirs.insert("R".into(), many);
        let s = scan_folder(&fs, Path::new("R")).unwrap();
        assert!(s.truncated);
        assert_eq!(s.found.len(), MAX_ENTRIES);
    }

    /// A-08:根目录的错误;空文件夹不是错误
    #[test]
    fn a08_root_errors() {
        let fs = FakeFs { broken: vec!["R/locked".into()], ..FakeFs::default() }.dir("R", &[]).dir("R/empty", &[("x.mdd", File)]);
        assert_eq!(scan_folder(&fs, Path::new("R/none")), Err(ScanError::NotFound));
        assert_eq!(scan_folder(&fs, Path::new("R/file.mdx")), Err(ScanError::NotADirectory));
        assert_eq!(scan_folder(&fs, Path::new("R/locked")), Err(ScanError::Unreadable));
        assert_eq!(scan_folder(&fs, Path::new("R")).unwrap().found.len(), 0);
        assert_eq!(scan_folder(&fs, Path::new("R/empty")).unwrap().found.len(), 0);
    }

    /// A-09、A-10:状态栏文字
    #[test]
    fn a09_notices() {
        let r = |found, added, already| FolderResult { found, added, already, ..Default::default() };
        assert_eq!(folder_notice(&r(7, 7, 0)), "从文件夹添加了 7 本词典");
        assert_eq!(folder_notice(&r(7, 5, 2)), "从文件夹添加了 5 本词典,2 本已在列表里");
        assert_eq!(folder_notice(&r(7, 0, 7)), "文件夹里的 7 本词典都已在列表里");
        let dup = FolderResult { found: 7, added: 0, already: 0, same_content: 7, ..Default::default() };
        assert_eq!(folder_notice(&dup), "文件夹里的 7 本词典都已在列表里(其中 7 本是内容相同的副本)");
        let mixed = FolderResult { found: 7, added: 2, already: 1, same_content: 4, ..Default::default() };
        assert_eq!(folder_notice(&mixed), "从文件夹添加了 2 本词典,1 本已在列表里,4 本和列表里的词典内容相同");
        assert_eq!(folder_notice(&r(0, 0, 0)), "文件夹里没有找到 .mdx 词典");
        let x = FolderResult { unreadable: 1, truncated: true, ..r(3, 3, 0) };
        assert_eq!(
            folder_notice(&x),
            "从文件夹添加了 3 本词典;1 个子文件夹无法读取,已跳过;文件夹太大或层级太深,只查看了一部分"
        );
        let t = FolderResult { too_many: true, ..r(101, 0, 0) };
        assert_eq!(folder_notice(&t), "文件夹里有 101 本新词典,一次最多添加 100 本,请选择小一些的文件夹");
        let e = |err| FolderResult { error: Some(err), ..Default::default() };
        assert_eq!(folder_notice(&e(ScanError::NotFound)), "找不到这个文件夹");
        assert_eq!(folder_notice(&e(ScanError::NotADirectory)), "这不是一个文件夹");
        assert_eq!(folder_notice(&e(ScanError::Unreadable)), "无法读取这个文件夹");
    }
}
