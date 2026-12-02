//! 用现场构造的词典文件检查:不支持的格式给出明确错误、损坏的文件不会 panic、
//! 三种压缩方式(不压缩 / LZO / zlib)都能读回原文。
//!
//! 构造器在 `builder/mod.rs`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use mdx::{BlockCache, Error, Kind, MdxFile};

mod builder;
use builder::{Comp, Spec};

/// 临时文件,离开作用域时删除。
struct TempFile(PathBuf);

impl TempFile {
    fn new(bytes: &[u8]) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("qingyu-tests");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("mdx-{}-{}.mdx", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::write(&p, bytes).unwrap();
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn open(bytes: &[u8]) -> (mdx::Result<MdxFile>, TempFile) {
    let f = TempFile::new(bytes);
    (MdxFile::open(f.path(), BlockCache::new(1 << 20)), f)
}

/// 打开并读出全部词条;任何一步出错都返回错误。
/// 走内存映射的副本,不写临时文件(逐字节破坏的测试要打开上万次)。
fn read_all(bytes: &[u8]) -> mdx::Result<Vec<(String, String)>> {
    let d = MdxFile::from_bytes(bytes, Kind::Mdx, BlockCache::new(1 << 20))?;
    let mut out = Vec::new();
    for k in d.read_keys()? {
        let raw = d.read_range(k.start, k.end)?;
        out.push((k.key, d.decode_text(&raw)));
    }
    Ok(out)
}

// ---------------------------------------------------------------- 测试

/// 两种版本、三种压缩方式都能读回原文。LZO 目前没有真实词典样本,靠这里覆盖(B-06)。
#[test]
fn roundtrip_all_versions_and_compressions() {
    for version in ["1.2", "2.0"] {
        for comp in [Comp::None, Comp::Lzo, Comp::Zlib] {
            let spec = Spec::new(version, comp);
            let got = read_all(&spec.build()).unwrap_or_else(|e| panic!("{version} {comp:?}: {e}"));
            assert_eq!(got, spec.entries, "{version} {comp:?}");
            // 从磁盘文件打开也一样
            let (d, _f) = open(&spec.build());
            let d = d.unwrap();
            assert_eq!(d.num_entries() as usize, spec.entries.len());
            assert_eq!(d.read_keys().unwrap().len(), spec.entries.len());
        }
    }
}

/// 一个词条跨两个内容块时自动拼接。
#[test]
fn entry_spanning_blocks_is_joined() {
    let spec = Spec::new("2.0", Comp::Zlib);
    let (d, _f) = open(&spec.build());
    let d = d.unwrap();
    let keys = d.read_keys().unwrap();
    // 第 7 条是第二个块的第一条;读第 6、7 两条的合并范围
    let raw = d.read_range(keys[6].start, keys[7].end).unwrap();
    let text = d.decode_text(&raw);
    assert_eq!(text, format!("{}\0{}", spec.entries[6].1, spec.entries[7].1));
    assert!(d.read_range(keys[7].end, keys[7].start).is_err(), "起止颠倒应报错");
    assert!(d.read_range(0, u64::MAX).is_err(), "超出内容区应报错");
}

/// B-05:3.0 版格式给出明确错误。
#[test]
fn version_3_is_rejected_with_reason() {
    let spec = Spec::new("3.0", Comp::Zlib);
    let (r, _f) = open(&spec.header());
    let err = r.err().expect("3.0 版应打不开");
    assert!(matches!(err, Error::UnsupportedVersion(ref v) if v == "3.0"), "{err:?}");
    let msg = err.to_string();
    assert!(msg.contains("不支持") && msg.contains("3.0"), "{msg}");
}

/// B-05:需要注册码的加密词典给出明确错误。
#[test]
fn regcode_encryption_is_rejected_with_reason() {
    for attr in ["Encrypted=\"1\"", "Encrypted=\"3\"", "Encrypted=\"Yes\""] {
        let mut spec = Spec::new("2.0", Comp::Zlib);
        spec.extra_attrs = attr;
        let (r, _f) = open(&spec.build());
        let err = r.err().unwrap_or_else(|| panic!("{attr} 应打不开"));
        assert!(matches!(err, Error::NeedsRegcode), "{attr}: {err:?}");
        assert!(err.to_string().contains("注册码"), "{err}");
    }
    // Encrypted="No" / "0" 是普通词典
    for attr in ["Encrypted=\"No\"", "Encrypted=\"0\""] {
        let mut spec = Spec::new("2.0", Comp::Zlib);
        spec.extra_attrs = attr;
        assert!(read_all(&spec.build()).is_ok(), "{attr}");
    }
}

#[test]
fn unknown_encoding_is_rejected_with_reason() {
    let spec = Spec::new("2.0", Comp::Zlib);
    let bytes = spec.build();
    // 把文件头里的 UTF-8 换成等长的未知编码名(UTF-16LE 文本,逐字符替换)
    let from: Vec<u8> = "UTF-8".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let to: Vec<u8> = "XYZ-9".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = bytes.windows(from.len()).position(|w| w == from).unwrap();
    let mut bad = bytes.clone();
    bad[at..at + to.len()].copy_from_slice(&to);
    let (r, _f) = open(&bad);
    let err = r.err().expect("未知编码应打不开");
    assert!(matches!(err, Error::UnsupportedEncoding(ref e) if e == "XYZ-9"), "{err:?}");
}

#[test]
fn missing_or_empty_file_is_an_error() {
    let missing = std::env::temp_dir().join("qingyu-tests").join("不存在的词典.mdx");
    assert!(matches!(MdxFile::open(&missing, BlockCache::new(1 << 20)), Err(Error::Io(_))));
    let (r, _f) = open(&[]);
    assert!(r.is_err());
    let (r, _f) = open(b"this is not a dictionary at all, just some text");
    assert!(r.is_err());
}

/// B-05:文件在任意位置被截断,要么报错,要么读出的内容是原文的一部分,不会 panic。
#[test]
fn truncated_file_never_panics() {
    for (version, comp) in [("2.0", Comp::Zlib), ("1.2", Comp::Lzo), ("2.0", Comp::None)] {
        let spec = Spec::small(version, comp);
        let bytes = spec.build();
        let mut errors = 0;
        for len in 0..bytes.len() {
            match read_all(&bytes[..len]) {
                Err(_) => errors += 1,
                Ok(got) => panic!("{version} {comp:?}: 截断到 {len}/{} 字节仍读出 {} 条", bytes.len(), got.len()),
            }
        }
        assert_eq!(errors, bytes.len());
    }
}

/// B-05:任意一个字节被改坏,不会 panic,也不会申请离谱的内存。
/// 结果要么是错误,要么是能读出的内容(改到校验和、填充等不影响解析的字节)。
#[test]
fn corrupted_bytes_never_panic() {
    for (version, comp) in [("2.0", Comp::Zlib), ("1.2", Comp::Zlib), ("2.0", Comp::Lzo), ("1.2", Comp::None)] {
        let bytes = Spec::small(version, comp).build();
        let (mut ok, mut err) = (0, 0);
        for i in 0..bytes.len() {
            for value in [0x00, 0xff, bytes[i] ^ 0x80, bytes[i].wrapping_add(1)] {
                if value == bytes[i] {
                    continue;
                }
                let mut bad = bytes.clone();
                bad[i] = value;
                match read_all(&bad) {
                    Ok(_) => ok += 1,
                    Err(_) => err += 1,
                }
            }
        }
        assert!(err > 0 && ok + err > bytes.len(), "{version} {comp:?}: ok={ok} err={err}");
    }
}
