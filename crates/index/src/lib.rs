//! 词头索引:构建、存盘、加载;精确、前缀、通配、拼写相近查找。
//!
//! 每本词典一个索引文件,包含两部分:
//! - FST:归一化后的词头 → 条目组编号
//! - 条目表:条目组编号 → 若干条(原始词头、内容块编号、块内偏移、长度)
//!
//! 索引文件按词典路径、大小、修改时间命名;词典没变时直接内存映射使用。

mod file;
mod wildcard;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fst::automaton::{Levenshtein, Str};
use fst::{Automaton, IntoStreamer, Map, MapBuilder, Streamer};
use memmap2::Mmap;
use mdx::MdxFile;

pub use wildcard::Wildcard;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读写索引文件失败: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Mdx(#[from] mdx::Error),
    #[error("索引文件损坏: {0}")]
    Corrupt(String),
    #[error("FST 错误: {0}")]
    Fst(#[from] fst::Error),
    #[error("查询词过长或过于复杂")]
    QueryTooComplex,
}

pub type Result<T> = std::result::Result<T, Error>;

/// 归一化方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Normalize {
    /// 词头:去掉首尾空白,统一小写。
    Word = 0,
    /// MDD 资源路径:另外把 `/` 统一成 `\`,并保证以 `\` 开头。
    ResourcePath = 1,
    /// 词头带音节点的词典(如 `hel.lo`):在 `Word` 的基础上去掉夹在两个字母之间的
    /// `.`、`·`、`‧`。建索引时自动判断是否采用。
    WordNoDots = 2,
}

impl Normalize {
    /// 同一类归一化(词头类 / 资源路径类),用于判断缓存的索引是否可用。
    fn family(self) -> u8 {
        match self {
            Normalize::Word | Normalize::WordNoDots => 0,
            Normalize::ResourcePath => 1,
        }
    }

    pub fn apply(self, s: &str) -> String {
        let t = s.trim();
        match self {
            Normalize::Word => t.to_lowercase(),
            Normalize::WordNoDots => strip_syllable_dots(&t.to_lowercase()),
            Normalize::ResourcePath => {
                let mut p = t.replace('/', "\\").to_lowercase();
                if !p.starts_with('\\') {
                    p.insert(0, '\\');
                }
                p
            }
        }
    }
}

fn is_syllable_dot(c: char) -> bool {
    matches!(c, '.' | '\u{00B7}' | '\u{2027}')
}

fn strip_syllable_dots(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| {
            !(is_syllable_dot(c)
                && i > 0
                && i + 1 < chars.len()
                && chars[i - 1].is_alphabetic()
                && chars[i + 1].is_alphabetic())
        })
        .map(|(_, &c)| c)
        .collect()
}

/// 判断词典是否用音节点分隔词头:单个词(无空格)的词头里,
/// 有五分之一以上含有夹在字母之间的点,就认为是。
fn uses_syllable_dots<'a>(keys: impl Iterator<Item = &'a str>) -> bool {
    let (mut words, mut dotted) = (0usize, 0usize);
    for k in keys {
        let k = k.trim();
        if k.is_empty() || k.contains(' ') || !k.chars().any(char::is_alphabetic) {
            continue;
        }
        words += 1;
        if strip_syllable_dots(k).len() != k.len() {
            dotted += 1;
        }
    }
    words >= 100 && dotted * 5 >= words
}

/// 拼写建议排序前最多收集的候选数。
const FUZZY_POOL: usize = 4096;

/// 条目表里的一条:原始词头及其内容位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub block: u32,
    pub offset: u32,
    pub len: u32,
}

/// 查找得到的一个归一化词头。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub word: String,
    pub group: u64,
}

pub struct Index {
    fst: Map<MmapSlice>,
    table: file::Table,
    normalize: Normalize,
    path: PathBuf,
}

#[derive(Clone)]
struct MmapSlice {
    mmap: Arc<Mmap>,
    start: usize,
    end: usize,
}

impl AsRef<[u8]> for MmapSlice {
    fn as_ref(&self) -> &[u8] {
        &self.mmap[self.start..self.end]
    }
}

impl Index {
    /// 打开某本词典的索引;缓存目录里没有可用的索引时现场构建并存盘。
    /// `progress` 在构建时被调用,参数为 0.0..=1.0。
    pub fn open_or_build(
        dict: &MdxFile,
        cache_dir: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(Self, bool)> {
        let normalize = match dict.kind() {
            mdx::Kind::Mdx => Normalize::Word,
            mdx::Kind::Mdd => Normalize::ResourcePath,
        };
        let path = cache_dir.join(file::cache_file_name(dict.path())?);
        if path.exists() {
            match Self::load(&path) {
                Ok(ix) if ix.normalize.family() == normalize.family() => return Ok((ix, false)),
                _ => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        fs::create_dir_all(cache_dir)?;
        Self::build(dict, normalize, &path, progress)?;
        Ok((Self::load(&path)?, true))
    }

    /// 从词典构建索引并写入 `out`。
    pub fn build(
        dict: &MdxFile,
        normalize: Normalize,
        out: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<()> {
        progress(0.0);
        // 读关键字占建索引的大半时间:按关键字块报告进度(0 → 0.5)
        let keys = dict.read_keys_with_progress(&mut |f| progress(f * 0.5))?;
        let normalize = if normalize == Normalize::Word
            && uses_syllable_dots(keys.iter().map(|k| k.key.as_str()))
        {
            Normalize::WordNoDots
        } else {
            normalize
        };
        progress(0.5);

        let mut items: Vec<(String, u32)> = keys
            .iter()
            .enumerate()
            .filter_map(|(i, k)| {
                let n = normalize.apply(&k.key);
                (!n.is_empty()).then_some((n, i as u32))
            })
            .collect();
        items.sort_unstable_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()).then(a.1.cmp(&b.1)));
        progress(0.7);

        let mut fst_builder = MapBuilder::memory();
        let mut table = file::TableBuilder::default();
        let mut i = 0;
        // 写词表:每 1/20 报告一次进度(0.7 → 0.9)
        let step = (items.len() / 20).max(1);
        let mut next = step;
        while i < items.len() {
            if i >= next {
                progress(0.7 + 0.2 * i as f32 / items.len() as f32);
                next += step;
            }
            let word = &items[i].0;
            let group = table.begin_group();
            let mut j = i;
            while j < items.len() && items[j].0 == *word {
                let k = &keys[items[j].1 as usize];
                let Some((block, offset)) = dict.locate(k.start) else {
                    return Err(Error::Corrupt(format!("词条「{}」的位置无效", k.key)));
                };
                let len = u32::try_from(k.end - k.start)
                    .map_err(|_| Error::Corrupt("词条过长".into()))?;
                table.push(&k.key, block, offset, len);
                j += 1;
            }
            fst_builder.insert(word.as_bytes(), group)?;
            i = j;
        }
        let fst_bytes = fst_builder.into_inner()?;
        progress(0.9);

        // 先写临时文件再改名,避免中途退出留下半截索引。
        let tmp = out.with_extension("tmp");
        file::write(&tmp, normalize, &fst_bytes, &table)?;
        fs::rename(&tmp, out)?;
        progress(1.0);
        Ok(())
    }

    /// 映射一个已存在的索引文件。
    pub fn load(path: &Path) -> Result<Self> {
        let f = fs::File::open(path)?;
        // SAFETY: 索引文件由本程序生成并只读映射;写入时用改名保证原子性。
        let mmap = Arc::new(unsafe { Mmap::map(&f)? });
        let layout = file::Layout::parse(&mmap)?;
        let fst = Map::new(MmapSlice { mmap: mmap.clone(), start: layout.fst.0, end: layout.fst.1 })?;
        let table = file::Table::new(mmap, &layout)?;
        Ok(Self { fst, table, normalize: layout.normalize, path: path.to_path_buf() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 归一化后的词头数量。
    pub fn len(&self) -> usize {
        self.fst.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fst.is_empty()
    }

    pub fn normalize(&self) -> Normalize {
        self.normalize
    }

    /// 直接访问 FST,供多词典归并联想使用。
    pub fn fst(&self) -> &Map<impl AsRef<[u8]>> {
        &self.fst
    }

    /// 某个条目组里的全部条目。
    pub fn entries(&self, group: u64) -> Vec<Entry> {
        self.table.group(group)
    }

    /// 精确查找(先归一化)。
    pub fn exact(&self, word: &str) -> Option<Vec<Entry>> {
        let n = self.normalize.apply(word);
        self.fst.get(n.as_bytes()).map(|g| self.entries(g))
    }

    /// 前缀联想,按字节序返回最多 `limit` 个。
    pub fn prefix(&self, prefix: &str, limit: usize) -> Vec<Hit> {
        let n = self.normalize.apply(prefix);
        self.collect(Str::new(&n).starts_with(), limit)
    }

    /// 通配查找:`*` 匹配任意多个字符,`?` 匹配一个字符。
    pub fn wildcard(&self, pattern: &str, limit: usize) -> Result<Vec<Hit>> {
        let n = self.normalize.apply(pattern);
        let w = Wildcard::new(&n).ok_or(Error::QueryTooComplex)?;
        Ok(self.collect(w, limit))
    }

    /// 拼写相近的词:编辑距离不超过 `distance`(1 或 2),按距离从近到远排序。
    /// 排序用的距离把字母互换算 1 步(见 [`edit_distance`])。
    pub fn fuzzy(&self, word: &str, distance: u32, limit: usize) -> Result<Vec<Hit>> {
        let n = self.normalize.apply(word);
        let lev = Levenshtein::new(&n, distance).map_err(|_| Error::QueryTooComplex)?;
        // 自动机按字典序输出,先多取一些再按距离排序截断,
        // 否则短词在距离 2 下会因字典序靠后而丢掉最近的结果(teh → the)。
        let mut hits = self.collect(lev, limit.saturating_mul(8).max(FUZZY_POOL));
        let target: Vec<char> = n.chars().collect();
        hits.sort_by_cached_key(|h| (edit_distance(&target, &h.word), h.word.len()));
        hits.truncate(limit);
        Ok(hits)
    }

    fn collect<A: Automaton>(&self, aut: A, limit: usize) -> Vec<Hit> {
        let mut out = Vec::new();
        let mut s = self.fst.search(aut).into_stream();
        while let Some((k, g)) = s.next() {
            out.push(Hit { word: String::from_utf8_lossy(k).into_owned(), group: g });
            if out.len() >= limit {
                break;
            }
        }
        out
    }
}

/// 编辑距离(按字符计)。
///
/// 相邻两字符互换算 1 步(OSA 距离),这样 `recieve` 与 `receive` 的距离是 1,
/// 用于给拼写建议排序。FST 上的编辑距离自动机不支持互换,搜索时要用距离 2 才能找到。
pub fn edit_distance(a: &[char], b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    // 只需要最近三行
    let mut rows = [vec![0usize; m + 1], (0..=m).collect::<Vec<_>>(), vec![0usize; m + 1]];
    for i in 1..=n {
        let (pp, p, c) = (0, 1, 2);
        rows[c][0] = i;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (rows[p][j - 1] + cost).min(rows[p][j] + 1).min(rows[c][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(rows[pp][j - 2] + 1);
            }
            rows[c][j] = v;
        }
        rows.rotate_left(1);
    }
    rows[1][m]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_word() {
        assert_eq!(Normalize::Word.apply("  Hello "), "hello");
    }

    #[test]
    fn normalize_path() {
        assert_eq!(Normalize::ResourcePath.apply("img/A.png"), "\\img\\a.png");
        assert_eq!(Normalize::ResourcePath.apply("\\x.css"), "\\x.css");
    }

    #[test]
    fn syllable_dots() {
        assert_eq!(Normalize::WordNoDots.apply("Hel.lo"), "hello");
        assert_eq!(Normalize::WordNoDots.apply("hel\u{00B7}i\u{00B7}cab"), "helicab");
        assert_eq!(Normalize::WordNoDots.apply("etc."), "etc.");
        assert_eq!(Normalize::WordNoDots.apply("3.5"), "3.5");
        let dotted: Vec<String> = (0..200).map(|i| format!("ab.c{i}")).collect();
        assert!(uses_syllable_dots(dotted.iter().map(String::as_str)));
        let plain: Vec<String> = (0..200).map(|i| format!("word{i}")).collect();
        assert!(!uses_syllable_dots(plain.iter().map(String::as_str)));
    }

    #[test]
    fn distance() {
        let a: Vec<char> = "kitten".chars().collect();
        assert_eq!(edit_distance(&a, "sitting"), 3);
        assert_eq!(edit_distance(&a, "kitten"), 0);
        let r: Vec<char> = "recieve".chars().collect();
        assert_eq!(edit_distance(&r, "receive"), 1);
        assert_eq!(edit_distance(&r, "relieve"), 1);
        assert_eq!(edit_distance(&[], "abc"), 3);
    }
}
