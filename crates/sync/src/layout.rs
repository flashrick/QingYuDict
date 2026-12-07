//! Dropbox 里的文件(架构文档 12.7)。
//!
//! ```text
//! /format.json                                {"format":1,"created_ms":...}
//! /devices/<设备>.json                        设备信息
//! /log/<设备>/<第一条的序号:12 位>.jsonl      操作日志的块
//! /snapshot/<HLC:16 位十六进制>-<设备>.json.gz  快照
//! /snapshot/<HLC:16 位十六进制>-<设备>.json     快照的说明(写在快照之后,有它才算完整)
//! ```
//!
//! 与设计的一处不同:块按"第一条的序号"命名(设计里是块号),
//! 这样只看文件名就知道每个块包含哪些序号,压缩时不必下载。

use std::collections::BTreeMap;
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

use crate::op::{Entry, Parsed, parse_line, to_line};
use crate::store::Snapshot;

pub const FORMAT_PATH: &str = "/format.json";

pub fn device_path(dev: &str) -> String {
    format!("/devices/{dev}.json")
}

pub fn chunk_path(dev: &str, first: u64) -> String {
    format!("/log/{dev}/{first:012}.jsonl")
}

pub fn snapshot_paths(hlc: u64, dev: &str) -> (String, String) {
    (format!("/snapshot/{hlc:016x}-{dev}.json.gz"), format!("/snapshot/{hlc:016x}-{dev}.json"))
}

/// 路径的种类
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Format,
    Device(String),
    Chunk { dev: String, first: u64 },
    /// 快照的说明文件(`hlc`、设备)
    SnapMeta { hlc: u64, dev: String },
    SnapData { hlc: u64, dev: String },
    Other,
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn kind(path: &str) -> Kind {
    let p = path.to_lowercase();
    if p == FORMAT_PATH {
        return Kind::Format;
    }
    let parts: Vec<&str> = p.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        ["devices", f] => match f.strip_suffix(".json") {
            Some(d) if is_hex(d) => Kind::Device(d.to_string()),
            _ => Kind::Other,
        },
        ["log", d, f] if is_hex(d) => match f.strip_suffix(".jsonl").and_then(|n| n.parse().ok()) {
            Some(first) => Kind::Chunk { dev: d.to_string(), first },
            None => Kind::Other,
        },
        ["snapshot", f] => {
            let (name, data) = match f.strip_suffix(".json.gz") {
                Some(n) => (n, true),
                None => match f.strip_suffix(".json") {
                    Some(n) => (n, false),
                    None => return Kind::Other,
                },
            };
            match name.split_once('-') {
                Some((h, d)) if h.len() == 16 && is_hex(h) && is_hex(d) => {
                    let hlc = u64::from_str_radix(h, 16).unwrap_or(0);
                    if data { Kind::SnapData { hlc, dev: d.to_string() } } else { Kind::SnapMeta { hlc, dev: d.to_string() } }
                }
                _ => Kind::Other,
            }
        }
        _ => Kind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatFile {
    pub format: u32,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub by: String,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceFile {
    pub device: String,
    pub name: String,
    pub joined_ms: i64,
    pub last_seen_ms: i64,
    pub last_seq: u64,
    pub app: String,
    pub format: u32,
    #[serde(default)]
    pub removed: Option<Removed>,
}

/// 快照的说明
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapMeta {
    pub by: String,
    pub hlc: u64,
    pub vector: BTreeMap<String, u64>,
    pub epoch: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ChunkHeader {
    qingyu_log: u32,
    device: String,
    first_seq: u64,
}

/// 块的内容:第一行是说明,之后一行一条操作
pub fn chunk_text(dev: &str, first: u64, lines: &[&str]) -> String {
    let mut s = serde_json::to_string(&ChunkHeader { qingyu_log: 1, device: dev.to_string(), first_seq: first }).expect("能编码");
    s.push('\n');
    for l in lines {
        s.push_str(l);
        s.push('\n');
    }
    s
}

/// 读出来的块
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chunk {
    pub entries: Vec<Entry>,
    /// 读不出来、跳过了的行
    pub bad: u64,
    /// 不认识的操作(新版本才有的):在这条之前停下
    pub unknown: Option<String>,
}

pub fn parse_chunk(data: &[u8]) -> Chunk {
    let text = String::from_utf8_lossy(data);
    let mut c = Chunk::default();
    for (i, line) in text.lines().enumerate() {
        if i == 0 || line.trim().is_empty() {
            continue;
        }
        match parse_line(line) {
            Parsed::Ok(e) => c.entries.push(e),
            Parsed::Bad => c.bad += 1,
            Parsed::Unknown { op, .. } => {
                c.unknown = Some(op);
                break;
            }
        }
    }
    c
}

pub fn entry_line(e: &Entry) -> String {
    to_line(e)
}

pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).expect("写进内存");
    enc.finish().expect("写进内存")
}

pub fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(data).read_to_end(&mut out).ok()?;
    Some(out)
}

pub fn encode_snapshot(s: &Snapshot) -> Vec<u8> {
    gzip(serde_json::to_string(s).expect("能编码").as_bytes())
}

pub fn decode_snapshot(data: &[u8]) -> Option<Snapshot> {
    serde_json::from_slice(&gunzip(data)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::Op;

    #[test]
    fn paths() {
        assert_eq!(kind("/format.json"), Kind::Format);
        assert_eq!(kind("/devices/8f3a.json"), Kind::Device("8f3a".into()));
        assert_eq!(chunk_path("8f3a", 2001), "/log/8f3a/000000002001.jsonl");
        assert_eq!(kind("/log/8f3a/000000002001.jsonl"), Kind::Chunk { dev: "8f3a".into(), first: 2001 });
        let (d, m) = snapshot_paths(0x01a2, "8f3a");
        assert_eq!(kind(&d), Kind::SnapData { hlc: 0x01a2, dev: "8f3a".into() });
        assert_eq!(kind(&m), Kind::SnapMeta { hlc: 0x01a2, dev: "8f3a".into() });
        assert_eq!(kind("/Log/8F3A/000000000001.jsonl"), Kind::Chunk { dev: "8f3a".into(), first: 1 });
        assert_eq!(kind("/notes.txt"), Kind::Other);
        assert_eq!(kind("/log/zz/1.jsonl"), Kind::Other);
    }

    #[test]
    fn chunks() {
        let e1 = Entry { s: 1, h: 5, op: Op::HistoryClear { e: 1 } };
        let e2 = Entry { s: 2, h: 6, op: Op::HistoryPut { w: "go".into(), at: 1, e: 1 } };
        let (l1, l2) = (to_line(&e1), to_line(&e2));
        let text = chunk_text("ab", 1, &[&l1, "garbage", &l2, r#"{"s":3,"h":7,"op":"book_tag"}"#, &l1]);
        let c = parse_chunk(text.as_bytes());
        assert_eq!(c.entries, vec![e1, e2]);
        assert_eq!(c.bad, 1);
        assert_eq!(c.unknown.as_deref(), Some("book_tag"));
        let s = Snapshot { qingyu_snapshot: 1, by: "ab".into(), ..Default::default() };
        assert_eq!(decode_snapshot(&encode_snapshot(&s)), Some(s));
    }
}
