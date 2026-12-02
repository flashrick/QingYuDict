//! MDX / MDD 文件解析。
//!
//! 支持 1.2 和 2.0 版格式;压缩方式支持不压缩、LZO、zlib;
//! 支持关键字块索引加密(`Encrypted` 第 2 位)。
//! 3.0 版格式和需要注册码的加密词典(`Encrypted` 第 1 位)会返回明确的错误。
//!
//! 打开文件时只读文件头、关键字区的头部和内容块目录,不解压任何数据。
//! 关键字列表只在建索引时完整读取一次([`MdxFile::read_keys`])。

mod block;
mod cache;
mod crypto;
mod header;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use memmap2::Mmap;

pub use cache::BlockCache;
pub use header::Header;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读取文件失败: {0}")]
    Io(#[from] std::io::Error),
    #[error("文件格式错误: {0}")]
    Format(String),
    #[error("不支持的词典格式版本 {0}(目前支持 1.x 和 2.0)")]
    UnsupportedVersion(String),
    #[error("这本词典需要注册码才能读取,暂不支持")]
    NeedsRegcode,
    #[error("不支持的文字编码: {0}")]
    UnsupportedEncoding(String),
    #[error("数据块解压失败: {0}")]
    Decompress(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn format_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Format(msg.into()))
}

/// 文件类型:MDX 存词条文本,MDD 存资源文件。两者结构相同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mdx,
    Mdd,
}

/// 一个内容块在文件里的位置,以及解压后在"全部内容拼接起来"这个空间里的位置。
#[derive(Debug, Clone, Copy)]
pub struct RecordBlock {
    /// 压缩数据在文件中的起始位置
    pub file_offset: u64,
    pub comp_size: u64,
    /// 解压后数据在拼接空间里的起始位置
    pub decomp_offset: u64,
    pub decomp_size: u64,
}

/// 一个关键字及其内容在拼接空间里的范围 `[start, end)`。
#[derive(Debug, Clone)]
pub struct KeyEntry {
    pub key: String,
    pub start: u64,
    pub end: u64,
}

static NEXT_FILE_ID: AtomicU32 = AtomicU32::new(1);

pub struct MdxFile {
    id: u32,
    path: PathBuf,
    kind: Kind,
    mmap: Mmap,
    header: Header,
    encoding: &'static encoding_rs::Encoding,
    utf16: bool,
    number_width: usize,
    key_section: KeySection,
    blocks: Vec<RecordBlock>,
    total_decomp: u64,
    cache: Arc<BlockCache>,
}

#[derive(Debug, Clone, Copy)]
struct KeySection {
    num_entries: u64,
    info_offset: usize,
    info_size: usize,
    blocks_offset: usize,
    blocks_size: usize,
}

impl MdxFile {
    /// 打开词典文件。文件类型按扩展名判断(`.mdd` 为资源文件,其余按 MDX 处理)。
    pub fn open(path: impl AsRef<Path>, cache: Arc<BlockCache>) -> Result<Self> {
        let path = path.as_ref();
        let kind = match path.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("mdd") => Kind::Mdd,
            _ => Kind::Mdx,
        };
        let file = File::open(path)?;
        // SAFETY: 词典文件只读打开;程序不修改它。若用户在使用期间改写文件,
        // 读到的数据可能不一致,解析层对所有长度和偏移都做了越界检查。
        let mmap = unsafe { Mmap::map(&file)? };
        Self::from_mmap(path.to_path_buf(), kind, mmap, cache)
    }

    /// 从内存里的一份数据打开(复制到匿名映射)。测试用:不必为每份构造的数据写临时文件。
    #[doc(hidden)]
    pub fn from_bytes(bytes: &[u8], kind: Kind, cache: Arc<BlockCache>) -> Result<Self> {
        // 长度为 0 的映射在 Windows 上建不出来,空数据按 1 字节映射,解析时照样报"数据意外结束"。
        let mut m = memmap2::MmapMut::map_anon(bytes.len().max(1))?;
        m[..bytes.len()].copy_from_slice(bytes);
        let mmap = m.make_read_only()?;
        if bytes.is_empty() {
            return format_err("数据意外结束");
        }
        Self::from_mmap(PathBuf::new(), kind, mmap, cache)
    }

    fn from_mmap(path: PathBuf, kind: Kind, mmap: Mmap, cache: Arc<BlockCache>) -> Result<Self> {
        let data: &[u8] = &mmap;
        let mut r = Reader::new(data, 0);

        // ---- 文件头 ----
        let header_size = r.u32_be()? as usize;
        let header_bytes = r.bytes(header_size)?;
        let _header_checksum = r.bytes(4)?;
        let header = Header::parse(header_bytes)?;

        let version = header.version();
        if version >= 3.0 {
            return Err(Error::UnsupportedVersion(header.get("GeneratedByEngineVersion").unwrap_or("").to_string()));
        }
        let number_width = if version >= 2.0 { 8 } else { 4 };
        let encrypt = header.encrypt_flags();
        if encrypt & 1 != 0 {
            return Err(Error::NeedsRegcode);
        }

        let (encoding, utf16) = match kind {
            Kind::Mdd => (encoding_rs::UTF_16LE, true),
            Kind::Mdx => header::resolve_encoding(header.get("Encoding").unwrap_or(""))?,
        };

        // ---- 关键字区头部 ----
        r.width = number_width;
        let num_key_blocks;
        let num_entries;
        let info_size;
        let blocks_size;
        if version >= 2.0 {
            num_key_blocks = r.num()?;
            num_entries = r.num()?;
            let _info_decomp_size = r.num()?;
            info_size = r.num()? as usize;
            blocks_size = r.num()? as usize;
            let _checksum = r.bytes(4)?;
        } else {
            num_key_blocks = r.num()?;
            num_entries = r.num()?;
            info_size = r.num()? as usize;
            blocks_size = r.num()? as usize;
        }
        let _ = num_key_blocks;
        let info_offset = r.pos;
        r.skip(info_size)?;
        let blocks_offset = r.pos;
        r.skip(blocks_size)?;
        let key_section = KeySection { num_entries, info_offset, info_size, blocks_offset, blocks_size };

        // ---- 内容区目录 ----
        let num_record_blocks = r.num()? as usize;
        let _num_entries = r.num()?;
        let record_info_size = r.num()? as usize;
        let _record_blocks_size = r.num()?;
        // 这些数字都来自文件,损坏时可能是任意值:先核对再用来申请内存。
        if num_record_blocks.checked_mul(number_width * 2) != Some(record_info_size)
            || record_info_size > data.len() - r.pos
        {
            return format_err("内容块目录大小与块数量不符");
        }
        let mut blocks = Vec::with_capacity(num_record_blocks);
        let mut file_offset = (r.pos + record_info_size) as u64;
        let mut decomp_offset = 0u64;
        for _ in 0..num_record_blocks {
            let comp_size = r.num()?;
            let decomp_size = r.num()?;
            blocks.push(RecordBlock { file_offset, comp_size, decomp_offset, decomp_size });
            let next = file_offset.checked_add(comp_size).filter(|&e| e <= data.len() as u64);
            let Some(next) = next else {
                return format_err("内容区超出文件末尾,文件可能不完整");
            };
            file_offset = next;
            let Some(next) = decomp_offset.checked_add(decomp_size) else {
                return format_err("内容块目录里的长度无效");
            };
            decomp_offset = next;
        }

        Ok(Self {
            id: NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed),
            path,
            kind,
            mmap,
            header,
            encoding,
            utf16,
            number_width,
            key_section,
            blocks,
            total_decomp: decomp_offset,
            cache,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn header(&self) -> &Header {
        &self.header
    }
    /// 文件头声明的词条数。
    pub fn num_entries(&self) -> u64 {
        self.key_section.num_entries
    }
    pub fn record_blocks(&self) -> &[RecordBlock] {
        &self.blocks
    }
    pub fn encoding_name(&self) -> &'static str {
        self.encoding.name()
    }

    /// 读出全部关键字。用于建索引,会解压所有关键字块。
    ///
    /// 返回顺序与文件中的顺序一致;`end` 由下一个不同的内容起点算出。
    pub fn read_keys(&self) -> Result<Vec<KeyEntry>> {
        self.read_keys_with_progress(&mut |_| {})
    }

    /// 同 [`MdxFile::read_keys`],每解压完一个关键字块报告一次进度(0.0..=1.0,按块数)。
    pub fn read_keys_with_progress(&self, progress: &mut dyn FnMut(f32)) -> Result<Vec<KeyEntry>> {
        let ks = self.key_section;
        let info = &self.mmap[ks.info_offset..ks.info_offset + ks.info_size];
        let block_sizes = self.decode_key_block_info(info)?;

        // 文件头声明的词条数只用来预留空间,设个上限,防止损坏的文件让程序申请过多内存。
        let mut keys: Vec<KeyEntry> = Vec::with_capacity(ks.num_entries.min(1 << 22) as usize);
        let key_blocks = &self.mmap[ks.blocks_offset..ks.blocks_offset + ks.blocks_size];
        let mut pos = 0usize;
        let total = block_sizes.len().max(1);
        for (n, (comp, decomp)) in block_sizes.into_iter().enumerate() {
            let end = usize::try_from(comp).ok().and_then(|c| pos.checked_add(c)).filter(|&e| e <= key_blocks.len());
            let Some(end) = end else { return format_err("关键字块超出范围") };
            let Ok(decomp) = usize::try_from(decomp) else { return format_err("关键字块长度无效") };
            let block = block::decompress(&key_blocks[pos..end], decomp)?;
            self.split_key_block(&block, &mut keys)?;
            pos = end;
            progress((n + 1) as f32 / total as f32);
        }

        // 计算每个词条的结束位置:下一个比它大的起点。
        let mut starts: Vec<u64> = keys.iter().map(|k| k.start).collect();
        starts.sort_unstable();
        starts.dedup();
        for k in &mut keys {
            let i = starts.partition_point(|&s| s <= k.start);
            // 起点超出内容区的词条(文件损坏)得到空范围,读取时再报错。
            k.end = starts.get(i).copied().unwrap_or(self.total_decomp).max(k.start);
        }
        Ok(keys)
    }

    fn decode_key_block_info(&self, raw: &[u8]) -> Result<Vec<(u64, u64)>> {
        let v2 = self.number_width == 8;
        let owned;
        let info: &[u8] = if v2 {
            if raw.len() < 8 || raw[..4] != [2, 0, 0, 0] {
                return format_err("关键字块目录的压缩标记不正确");
            }
            let decrypted;
            let src = if self.header.encrypt_flags() & 2 != 0 {
                decrypted = crypto::decrypt_key_info(raw);
                &decrypted[..]
            } else {
                raw
            };
            owned = block::zlib(&src[8..], 0)?;
            &owned
        } else {
            raw
        };

        let (size_width, term) = if v2 { (2, 1) } else { (1, 0) };
        let char_bytes = if self.utf16 { 2 } else { 1 };
        let mut r = Reader::new(info, 0);
        r.width = self.number_width;
        let mut out = Vec::new();
        while r.pos < info.len() {
            let _n = r.num()?;
            let head = if size_width == 2 { r.u16_be()? as usize } else { r.u8()? as usize };
            r.skip((head + term) * char_bytes)?;
            let tail = if size_width == 2 { r.u16_be()? as usize } else { r.u8()? as usize };
            r.skip((tail + term) * char_bytes)?;
            let comp = r.num()?;
            let decomp = r.num()?;
            out.push((comp, decomp));
        }
        Ok(out)
    }

    fn split_key_block(&self, block: &[u8], out: &mut Vec<KeyEntry>) -> Result<()> {
        let mut r = Reader::new(block, 0);
        r.width = self.number_width;
        while r.pos < block.len() {
            let start = r.num()?;
            let rest = &block[r.pos..];
            let len = if self.utf16 {
                rest.chunks_exact(2).position(|c| c == [0, 0]).map(|i| i * 2)
            } else {
                rest.iter().position(|&b| b == 0)
            };
            let Some(len) = len else { return format_err("关键字缺少结束符") };
            let key = self.decode_text(&rest[..len]);
            r.skip(len + if self.utf16 { 2 } else { 1 })?;
            out.push(KeyEntry { key, start, end: 0 });
        }
        Ok(())
    }

    /// 按词典的编码把字节转成文字,去掉末尾的空字符。
    pub fn decode_text(&self, bytes: &[u8]) -> String {
        let (s, _) = self.encoding.decode_without_bom_handling(bytes);
        s.trim_end_matches('\0').to_string()
    }

    /// 找到拼接空间里某个位置所在的内容块:返回(块编号, 块内偏移)。
    pub fn locate(&self, pos: u64) -> Option<(u32, u32)> {
        let i = self.blocks.partition_point(|b| b.decomp_offset + b.decomp_size <= pos);
        let b = self.blocks.get(i)?;
        (pos >= b.decomp_offset).then(|| (i as u32, (pos - b.decomp_offset) as u32))
    }

    /// 读取(并缓存)一个解压后的内容块。
    pub fn block(&self, index: u32) -> Result<Arc<[u8]>> {
        let key = (self.id, index);
        if let Some(b) = self.cache.get(&key) {
            return Ok(b);
        }
        let Some(b) = self.blocks.get(index as usize) else { return format_err("内容块编号超出范围") };
        let start = b.file_offset as usize;
        let raw = &self.mmap[start..start + b.comp_size as usize];
        let data: Arc<[u8]> = block::decompress(raw, b.decomp_size as usize)?.into();
        self.cache.put(key, data.clone());
        Ok(data)
    }

    /// 读取拼接空间里 `[start, end)` 范围的原始字节。一般只落在一个块内,
    /// 跨块时自动拼接。
    pub fn read_range(&self, start: u64, end: u64) -> Result<Vec<u8>> {
        if end < start || end > self.total_decomp {
            return format_err("词条范围超出内容区");
        }
        let mut out = Vec::with_capacity((end - start) as usize);
        let mut pos = start;
        while pos < end {
            let Some((bi, off)) = self.locate(pos) else { return format_err("词条位置无效") };
            let data = self.block(bi)?;
            let take = ((end - pos) as usize).min(data.len() - off as usize);
            out.extend_from_slice(&data[off as usize..off as usize + take]);
            pos += take as u64;
        }
        Ok(out)
    }

    /// 读取一个已知块位置的词条:`block` 块内从 `offset` 开始的 `len` 字节。
    pub fn read_at(&self, block: u32, offset: u32, len: u32) -> Result<Vec<u8>> {
        let Some(b) = self.blocks.get(block as usize) else { return format_err("内容块编号超出范围") };
        let start = b.decomp_offset + offset as u64;
        self.read_range(start, start + len as u64)
    }

    /// 读取 MDX 词条文本。
    pub fn read_text_at(&self, block: u32, offset: u32, len: u32) -> Result<String> {
        Ok(self.decode_text(&self.read_at(block, offset, len)?))
    }
}

/// 简单的定长数字读取器,所有数字均为大端序。
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    width: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos, width: 4 }
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len());
        let Some(end) = end else { return format_err("数据意外结束") };
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> Result<()> {
        self.bytes(n).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16_be(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    fn u32_be(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn num(&mut self) -> Result<u64> {
        if self.width == 8 {
            Ok(u64::from_be_bytes(self.bytes(8)?.try_into().unwrap()))
        } else {
            self.u32_be().map(u64::from)
        }
    }
}
