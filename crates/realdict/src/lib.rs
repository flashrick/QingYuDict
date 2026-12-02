//! 真实词典测试的公共部分:词典目录、样本词典清单、临时目录、快照比对。
//!
//! 词典目录由环境变量 `QINGYU_TEST_DICTS` 指定(默认 `D:\Program Files\pack_en\content`),
//! 只读;所有生成的文件(索引缓存、词典副本)写到 [`TempDir`]。
//!
//! 快照放在 `crates/realdict/tests/snapshots/`,只保存词头、长度和 SHA-256,不保存词条正文。
//! 设置 `UPDATE_SNAPSHOTS=1` 重新生成;快照变化时须说明是有意修改还是回归。

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use index::Index;
use mdx::{BlockCache, MdxFile};
use sha2::{Digest, Sha256};

/// 测试词典目录(构建时确定,见 build.rs)。
pub fn dicts_dir() -> PathBuf {
    PathBuf::from(env!("QINGYU_TEST_DICTS_RESOLVED"))
}

/// 测试中点名使用的词典,路径相对于 [`dicts_dir`]。
pub mod dicts {
    /// 朗文 5++:最大的 MDX(190 MB),2.0 版,UTF-8
    pub const LDOCE: &str = "LDOCE 5++ V2.15/LDOCE5++ V 2-15.mdx";
    /// 朗文 5++ 资源文件(1.3 GB)
    pub const LDOCE_MDD: &str = "LDOCE 5++ V2.15/LDOCE5++ V 2-15.mdd";
    /// 21 世纪:1.2 版,Big5,词头带音节点
    pub const C21: &str = "21世纪英汉汉英双向词典.mdx";
    /// Collins 同义词:1.2 版,GBK(GB18030)
    pub const COLLINS: &str = "collins,Collins Thesaurus,darkdickens.mdx";
    /// USE THE RIGHT WORD:最小的 MDX(1 MB,5440 条)
    pub const UTRW: &str = "USE THE RIGHT WORD.mdx";
}

pub fn dict_path(rel: &str) -> PathBuf {
    dicts_dir().join(rel)
}

/// 目录下全部 MDX / MDD,按相对路径排序。
pub fn all_dict_files() -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("mdx") || x.eq_ignore_ascii_case("mdd"))
            {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
                out.push(rel);
            }
        }
    }
    let base = dicts_dir();
    let mut out = Vec::new();
    walk(&base, &base, &mut out);
    out.sort();
    out
}

pub fn open(rel: &str) -> MdxFile {
    MdxFile::open(dict_path(rel), BlockCache::new(64 << 20))
        .unwrap_or_else(|e| panic!("打开 {rel} 失败: {e}"))
}

/// 打开词典并在临时目录里建索引。
pub fn open_indexed(rel: &str, tmp: &TempDir) -> (MdxFile, Index) {
    let d = open(rel);
    let (ix, _) = Index::open_or_build(&d, tmp.path(), &mut |_| {})
        .unwrap_or_else(|e| panic!("为 {rel} 建索引失败: {e}"));
    (d, ix)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let h = Sha256::digest(data);
    h.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// 测试专用临时目录,离开作用域时删除。
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join("qingyu-tests").join(format!(
            "{}-{}-{tag}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("创建临时目录");
        Self(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 与 `tests/snapshots/<name>.txt` 比对。快照不存在或设置了 `UPDATE_SNAPSHOTS=1` 时写入。
pub fn assert_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("{name}.txt"));
    let update = std::env::var("UPDATE_SNAPSHOTS").is_ok_and(|v| v == "1");
    match fs::read_to_string(&path) {
        Ok(expected) if !update => {
            let expected = expected.replace("\r\n", "\n");
            if expected != actual {
                let diff: Vec<String> = expected
                    .lines()
                    .zip(actual.lines())
                    .enumerate()
                    .filter(|(_, (e, a))| e != a)
                    .take(10)
                    .map(|(i, (e, a))| format!("  第 {} 行\n    快照: {e}\n    实际: {a}", i + 1))
                    .collect();
                panic!(
                    "快照 {name} 不一致(快照 {} 行,实际 {} 行):\n{}\n确认是有意修改后用 UPDATE_SNAPSHOTS=1 重新生成",
                    expected.lines().count(),
                    actual.lines().count(),
                    diff.join("\n")
                );
            }
        }
        _ => {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, actual).unwrap();
            eprintln!("已写入快照 {}", path.display());
        }
    }
}

/// 读取一个索引条目的内容。
pub fn read_entry(d: &MdxFile, e: &index::Entry) -> Vec<u8> {
    d.read_at(e.block, e.offset, e.len).unwrap_or_else(|err| panic!("读取「{}」失败: {err}", e.key))
}

/// 共享的块缓存,基准测试用。
pub fn cache() -> Arc<BlockCache> {
    BlockCache::new(64 << 20)
}

/// 按文件名里的一段文字找词典(有些文件名带全角括号,不便写成常量)。
pub fn find_dict(part: &str, ext: &str) -> String {
    let hits: Vec<String> =
        all_dict_files().into_iter().filter(|f| f.contains(part) && f.to_lowercase().ends_with(ext)).collect();
    assert_eq!(hits.len(), 1, "按「{part}」「{ext}」应恰好找到一本词典: {hits:?}");
    hits.into_iter().next().unwrap()
}

/// 多词典测试用的 5 本词典,顺序即显示顺序:
/// 朗文 5++、牛津 9 反查、21 世纪、Collins 同义词、朗文 5 反查。
pub fn five_dicts() -> Vec<String> {
    vec![
        dicts::LDOCE.to_string(),
        find_dict("牛津高阶", ".mdx"),
        dicts::C21.to_string(),
        dicts::COLLINS.to_string(),
        find_dict("朗文当代", ".mdx"),
    ]
}

pub fn open_local(path: &Path, tmp: &TempDir, cache: &Arc<BlockCache>) -> dict_core::LocalDict {
    dict_core::LocalDict::open(path, tmp.path(), cache.clone(), &mut |_, _, _| {})
        .unwrap_or_else(|e| panic!("打开 {} 失败: {e}", path.display()))
}

/// 打开 [`five_dicts`],索引建在临时目录里。
pub fn library(tmp: &TempDir) -> dict_core::Library {
    let cache = cache();
    let dicts = five_dicts().iter().map(|f| Arc::new(open_local(&dict_path(f), tmp, &cache))).collect();
    dict_core::Library::new(dicts)
}

/// 一次查询结果的摘要:查到方式、词头、各词条的词头 / 长度 / SHA-256。不含词条正文。
pub fn summarize(outcome: &dict_core::Outcome) -> String {
    use dict_core::{Outcome, Via};
    match outcome {
        Outcome::NotFound => "查不到".to_string(),
        Outcome::Failed(e) => format!("出错: {e}"),
        Outcome::Found(f) => {
            let via = match &f.via {
                Via::Direct => "直接".to_string(),
                Via::Link { from } => format!("跳转(自 {from})"),
                Via::Lemma { from, to, source } => format!("还原({from} → {to},{source:?})"),
            };
            let arts: Vec<String> = f
                .articles
                .iter()
                .map(|a| format!("「{}」{}:{}", a.key, a.text.len(), &sha256_hex(a.text.as_bytes())[..12]))
                .collect();
            format!("{via} 词头「{}」 {} 条 [{}]", f.headword, f.articles.len(), arts.join(" "))
        }
    }
}

/// 性能阈值检查:读 criterion 写出的结果,与验收文档里的阈值比较。
pub mod thresholds {
    use std::fs;
    use std::path::Path;

    pub const US: f64 = 1_000.0;
    pub const MS: f64 = 1_000_000.0;

    /// (基准名, 验收编号, 说明, 阈值 ns)
    pub type Item = (&'static str, &'static str, &'static str, f64);

    /// 读 `estimates.json` 里的平均值(纳秒)。基准在分组里时,`groups` 给出可能的分组名。
    /// 没跑到的基准返回 None。
    pub fn mean_ns(out_dir: &Path, groups: &[&str], name: &str) -> Option<f64> {
        let path = std::iter::once(out_dir.join(name))
            .chain(groups.iter().map(|g| out_dir.join(g).join(name)))
            .map(|d| d.join("new/estimates.json"))
            .find(|p| p.exists())?;
        let text = fs::read_to_string(path).ok()?;
        let mean = &text[text.find("\"mean\"")?..];
        let key = "\"point_estimate\":";
        let at = mean.find(key)? + key.len();
        let end = mean[at..].find([',', '}'])?;
        mean[at..at + end].trim().parse().ok()
    }

    pub fn fmt(ns: f64) -> String {
        if ns >= MS {
            format!("{:.2} ms", ns / MS)
        } else if ns >= US {
            format!("{:.2} µs", ns / US)
        } else {
            format!("{ns:.0} ns")
        }
    }

    /// 打印对照表。有项目超出阈值或没有运行时返回 false。
    pub fn check(out_dir: &Path, groups: &[&str], items: &[Item]) -> bool {
        let mut ok = true;
        eprintln!("
{:<6} {:<28} {:>12} {:>12}  结果", "编号", "项目", "平均耗时", "阈值");
        for (name, id, what, limit) in items {
            match mean_ns(out_dir, groups, name) {
                Some(ns) => {
                    let pass = ns <= *limit;
                    ok &= pass;
                    let verdict = if pass { "通过" } else { "超出阈值" };
                    eprintln!("{id:<6} {what:<28} {:>12} {:>12}  {verdict}", fmt(ns), fmt(*limit));
                }
                None => {
                    ok = false;
                    eprintln!("{id:<6} {what:<28} {:>12} {:>12}  未运行", "-", fmt(*limit));
                }
            }
        }
        ok
    }
}
