//! 压缩块:前 4 字节为压缩方式(小端序,0 不压缩 / 1 LZO / 2 zlib),
//! 接着 4 字节校验和,之后是数据。

use std::io::Read;

use crate::{Error, Result};

/// 单个数据块解压后的长度上限。正常词典的块在几十 KB 到几 MB;
/// 超过这个值只可能是文件损坏,直接报错,不去申请内存。
const MAX_BLOCK: usize = 1 << 30;

pub(crate) fn decompress(raw: &[u8], decomp_size: usize) -> Result<Vec<u8>> {
    if raw.len() < 8 {
        return Err(Error::Decompress("数据块过短".into()));
    }
    if decomp_size > MAX_BLOCK {
        return Err(Error::Decompress(format!("声明的解压后长度 {decomp_size} 过大")));
    }
    let kind = u32::from_le_bytes(raw[..4].try_into().unwrap());
    let data = &raw[8..];
    let out = match kind {
        0 => data.to_vec(),
        1 => lzo(data, decomp_size)?,
        2 => zlib(data, decomp_size)?,
        k => return Err(Error::Decompress(format!("未知的压缩方式 {k}"))),
    };
    if decomp_size != 0 && out.len() != decomp_size {
        return Err(Error::Decompress(format!("解压后长度 {} 与声明的 {} 不符", out.len(), decomp_size)));
    }
    Ok(out)
}

pub(crate) fn zlib(data: &[u8], size_hint: usize) -> Result<Vec<u8>> {
    // 预留空间以声明的长度为准,但不超过压缩数据能解出的合理上限;
    // 读取量也设上限,损坏或恶意的数据不会无限膨胀。
    let mut out = Vec::with_capacity(size_hint.min(data.len().saturating_mul(64)));
    let limit = if size_hint == 0 { MAX_BLOCK } else { size_hint.saturating_add(1) } as u64;
    flate2::read::ZlibDecoder::new(data)
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| Error::Decompress(format!("zlib: {e}")))?;
    Ok(out)
}

/// LZO 用纯 Rust、MIT 许可的 `lzokay-native`(原来的 `rust-lzo` 是 GPL-2.0,不能随 MIT 的程序分发)。
/// 输出不超过块头里写的解压后大小。
fn lzo(data: &[u8], decomp_size: usize) -> Result<Vec<u8>> {
    lzokay_native::decompress_all_bounded(data, decomp_size).map_err(|e| Error::Decompress(format!("LZO: {e}")))
}
