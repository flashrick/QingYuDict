//! 生词本与历史的同步(第 11 阶段,架构文档第 12 节)。
//!
//! 每台电脑往 Dropbox 里自己的日志追加操作,别的电脑下载后应用;合并规则可交换、可重复。

pub mod dropbox;
pub mod engine;
pub mod hlc;
pub mod layout;
pub mod oauth;
pub mod op;
pub mod remote;
pub mod round;
pub mod status;
pub mod store;

#[cfg(test)]
#[path = "../tests/fake_dropbox/mod.rs"]
mod fake_dropbox;

/// Dropbox 应用的 App key(公开客户端,PKCE;不是秘密,验收文档"待用户决定"第 8 条)
pub const DROPBOX_APP_KEY: &str = "ip5j0igtijtxtl5";

/// 本机标识(12.12):几项拼起来的 SHA-256 的前 16 个十六进制字符。不同版本之间稳定
pub fn fingerprint(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// 程序认识的最新的格式版本(Dropbox 里的 `format.json`);比它新的停止同步
pub const FORMAT: u32 = FORMAT_SENTENCES;
/// 新建时写的版本
pub const FORMAT_BASE: u32 = 1;
/// 云端有收藏的句子时的版本。第一次上传句子之前才改成它:v0.8.0 及更早的程序读快照时会漏掉句子,
/// 要让它们停下来;没收藏过句子的,旧版本照常同步
pub const FORMAT_SENTENCES: u32 = 2;
