//! 索引文件的磁盘格式(全部小端序):
//!
//! ```text
//! 0   "QYIX"          魔数
//! 4   u32             格式版本
//! 8   u8              归一化方式,后补 7 字节
//! 16  u64 u64         FST 的起点、长度
//! 32  u64 u64         组表的起点、组数(组表为 组数+1 个 u32,表示每组在条目表里的起点)
//! 48  u64 u64         条目表的起点、条目数(每条 20 字节:块号、块内偏移、长度、词头起点、词头长度)
//! 64  u64 u64         字符串区的起点、长度(原始词头,UTF-8)
//! 80                  数据开始
//! ```

use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use memmap2::Mmap;

use crate::{Entry, Error, Normalize, Result};

const MAGIC: &[u8; 4] = b"QYIX";
const VERSION: u32 = 2;
const HEADER: usize = 80;
const ENTRY: usize = 20;

/// 由词典路径、大小、修改时间算出索引文件名。词典变了,文件名就变了。
pub(crate) fn cache_file_name(dict: &Path) -> Result<String> {
    let meta = fs::metadata(dict)?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let abs = fs::canonicalize(dict).unwrap_or_else(|_| dict.to_path_buf());
    let mut h = Fnv::new();
    h.write(abs.to_string_lossy().to_lowercase().as_bytes());
    h.write(&meta.len().to_le_bytes());
    h.write(&mtime.to_le_bytes());
    h.write(&VERSION.to_le_bytes());
    let stem = dict.file_stem().and_then(|s| s.to_str()).unwrap_or("dict");
    let ext = dict.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    // 文件名里保留词典名的前一部分,方便人工查看。
    let short: String = stem.chars().filter(|c| c.is_alphanumeric()).take(24).collect();
    Ok(format!("{short}.{ext}.{:016x}.qyx", h.0))
}

struct Fnv(u64);
impl Fnv {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

#[derive(Default)]
pub(crate) struct TableBuilder {
    groups: Vec<u32>,
    entries: Vec<u8>,
    strings: Vec<u8>,
    count: u32,
}

impl TableBuilder {
    pub(crate) fn begin_group(&mut self) -> u64 {
        self.groups.push(self.count);
        (self.groups.len() - 1) as u64
    }

    pub(crate) fn push(&mut self, key: &str, block: u32, offset: u32, len: u32) {
        let key_off = self.strings.len() as u32;
        self.strings.extend_from_slice(key.as_bytes());
        for v in [block, offset, len, key_off, key.len() as u32] {
            self.entries.extend_from_slice(&v.to_le_bytes());
        }
        self.count += 1;
    }
}

pub(crate) fn write(path: &Path, normalize: Normalize, fst: &[u8], t: &TableBuilder) -> Result<()> {
    let fst_off = HEADER as u64;
    let groups_off = fst_off + fst.len() as u64;
    let groups_count = t.groups.len() as u64;
    let entries_off = groups_off + (groups_count + 1) * 4;
    let entries_count = t.count as u64;
    let strings_off = entries_off + t.entries.len() as u64;

    let mut w = BufWriter::new(fs::File::create(path)?);
    w.write_all(MAGIC)?;
    w.write_all(&VERSION.to_le_bytes())?;
    w.write_all(&[normalize as u8, 0, 0, 0, 0, 0, 0, 0])?;
    for v in [
        fst_off,
        fst.len() as u64,
        groups_off,
        groups_count,
        entries_off,
        entries_count,
        strings_off,
        t.strings.len() as u64,
    ] {
        w.write_all(&v.to_le_bytes())?;
    }
    w.write_all(fst)?;
    for g in &t.groups {
        w.write_all(&g.to_le_bytes())?;
    }
    w.write_all(&t.count.to_le_bytes())?;
    w.write_all(&t.entries)?;
    w.write_all(&t.strings)?;
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(())
}

pub(crate) struct Layout {
    pub normalize: Normalize,
    pub fst: (usize, usize),
    groups: (usize, usize),
    entries: (usize, usize),
    strings: (usize, usize),
}

fn u64_at(d: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(d[at..at + 8].try_into().unwrap())
}
fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

impl Layout {
    pub(crate) fn parse(d: &[u8]) -> Result<Self> {
        let bad = |m: &str| Error::Corrupt(m.to_string());
        if d.len() < HEADER || &d[..4] != MAGIC {
            return Err(bad("魔数不符"));
        }
        if u32_at(d, 4) != VERSION {
            return Err(bad("格式版本不符"));
        }
        let normalize = match d[8] {
            0 => Normalize::Word,
            1 => Normalize::ResourcePath,
            2 => Normalize::WordNoDots,
            _ => return Err(bad("未知的归一化方式")),
        };
        // 起点、长度都来自文件,全部用带检查的运算,损坏的索引只会报错(随后重建)。
        let range = |off: usize, len: Option<u64>| -> Result<(usize, usize)> {
            let s = usize::try_from(u64_at(d, off)).ok();
            let len = len.and_then(|l| usize::try_from(l).ok());
            let e = s.zip(len).and_then(|(s, l)| s.checked_add(l)).filter(|&e| e <= d.len());
            s.zip(e).ok_or_else(|| bad("区段越界"))
        };
        let fst = range(16, Some(u64_at(d, 24)))?;
        let groups = range(32, u64_at(d, 40).checked_add(1).and_then(|n| n.checked_mul(4)))?;
        let entries = range(48, u64_at(d, 56).checked_mul(ENTRY as u64))?;
        let strings = range(64, Some(u64_at(d, 72)))?;
        Ok(Self { normalize, fst, groups, entries, strings })
    }
}

pub(crate) struct Table {
    mmap: Arc<Mmap>,
    groups: (usize, usize),
    entries: (usize, usize),
    strings: (usize, usize),
}

impl Table {
    pub(crate) fn new(mmap: Arc<Mmap>, l: &Layout) -> Result<Self> {
        Ok(Self { mmap, groups: l.groups, entries: l.entries, strings: l.strings })
    }

    pub(crate) fn group(&self, g: u64) -> Vec<Entry> {
        let d: &[u8] = &self.mmap;
        let n_groups = (self.groups.1 - self.groups.0) / 4 - 1;
        if g as usize >= n_groups {
            return Vec::new();
        }
        let at = self.groups.0 + g as usize * 4;
        let (from, to) = (u32_at(d, at) as usize, u32_at(d, at + 4) as usize);
        let strings = &d[self.strings.0..self.strings.1];
        (from..to)
            .filter_map(|i| {
                let e = self.entries.0 + i * ENTRY;
                if e + ENTRY > self.entries.1 {
                    return None;
                }
                let ko = u32_at(d, e + 12) as usize;
                let kl = u32_at(d, e + 16) as usize;
                let key = strings.get(ko..ko + kl)?;
                Some(Entry {
                    key: String::from_utf8_lossy(key).into_owned(),
                    block: u32_at(d, e),
                    offset: u32_at(d, e + 4),
                    len: u32_at(d, e + 8),
                })
            })
            .collect()
    }
}
