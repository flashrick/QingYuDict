//! 关键字块目录的加密(`Encrypted` 第 2 位)。
//! 密钥 = RIPEMD-128(块的第 4..8 字节 + 0x3695 的小端序 4 字节)。

use ripemd::{Digest, Ripemd128};

pub(crate) fn decrypt_key_info(raw: &[u8]) -> Vec<u8> {
    let mut h = Ripemd128::new();
    h.update(&raw[4..8]);
    h.update(0x3695u32.to_le_bytes());
    let key = h.finalize();

    let mut out = raw.to_vec();
    let mut prev: u8 = 0x36;
    for (i, b) in out[8..].iter_mut().enumerate() {
        let orig = *b;
        let t = orig.rotate_left(4) ^ prev ^ (i as u8) ^ key[i % key.len()];
        prev = orig;
        *b = t;
    }
    out
}
