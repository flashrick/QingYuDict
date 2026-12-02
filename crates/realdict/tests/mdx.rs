//! 第 2 阶段验收 B 组:用真实词典检查 MDX / MDD 解析。

use std::collections::BTreeSet;
use std::fmt::Write as _;

use realdict::{TempDir, all_dict_files, assert_snapshot, dicts, open, open_indexed, read_entry, sha256_hex};

/// B-01:全部词典能打开,文件头信息与快照一致。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn b01_headers() {
    let files = all_dict_files();
    let mdx = files.iter().filter(|f| f.to_lowercase().ends_with(".mdx")).count();
    let mdd = files.len() - mdx;
    assert_eq!((mdx, mdd), (7, 2), "测试目录应有 7 本 MDX、2 本 MDD,实际: {files:#?}");

    let mut out = String::new();
    for f in &files {
        let d = open(f);
        let h = d.header();
        writeln!(
            out,
            "{f}\n  类型={:?} 版本={} 编码={} Encrypted={} 词条数={} 内容块={}",
            d.kind(),
            h.get("GeneratedByEngineVersion").unwrap_or("?"),
            d.encoding_name(),
            h.get("Encrypted").unwrap_or("(无)"),
            d.num_entries(),
            d.record_blocks().len()
        )
        .unwrap();
    }
    assert_snapshot("mdx_headers", &out);
}

/// B-02:逐条读取每个文件的全部词条 / 资源,失败数为 0。
/// 同时把关键字数和全部关键字、内容的 SHA-256 写入快照。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn b02_read_every_entry() {
    let mut out = String::new();
    let mut failures = Vec::new();
    for f in all_dict_files() {
        let d = open(&f);
        let keys = d.read_keys().unwrap_or_else(|e| panic!("{f}: 读关键字失败: {e}"));
        assert_eq!(keys.len() as u64, d.num_entries(), "{f}: 关键字数与文件头声明不符");
        let mut key_hash = sha2::Sha256::default();
        let mut content_hash = sha2::Sha256::default();
        let mut bytes = 0u64;
        let mut failed = 0usize;
        for k in &keys {
            use sha2::Digest;
            key_hash.update(k.key.as_bytes());
            key_hash.update([0]);
            match d.read_range(k.start, k.end) {
                Ok(v) => {
                    bytes += v.len() as u64;
                    content_hash.update(&v);
                }
                Err(e) => {
                    failed += 1;
                    if failures.len() < 20 {
                        failures.push(format!("{f}: 「{}」: {e}", k.key));
                    }
                }
            }
        }
        use sha2::Digest;
        writeln!(
            out,
            "{f}\n  关键字={} 失败={failed} 内容字节={bytes}\n  关键字 sha256={}\n  内容 sha256={}",
            keys.len(),
            hex(&key_hash.finalize()),
            hex(&content_hash.finalize())
        )
        .unwrap();
    }
    assert!(failures.is_empty(), "读取失败:\n{}", failures.join("\n"));
    assert_snapshot("mdx_read_all", &out);
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// B-03:朗文 5++ 中 `hello` 有内容;`went` 同时有正文和 `@@@LINK=` 跳转。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn b03_ldoce_samples() {
    let tmp = TempDir::new("b03");
    let (d, ix) = open_indexed(dicts::LDOCE, &tmp);

    let hello = ix.exact("hello").expect("朗文 5++ 应收录 hello");
    // 朗文里 hello 本身是跳转到「Hello!」的条目。跳转由 dict-core 展开(第 3 阶段),
    // 这里只手工跟一层,确认目标有正文。
    let text = d.decode_text(&read_entry(&d, &hello[0]));
    assert!(!text.trim().is_empty(), "hello 的内容为空");
    let target = text.trim().strip_prefix("@@@LINK=").unwrap_or("hello").to_string();
    let body = ix.exact(&target).unwrap_or_else(|| panic!("跳转目标「{target}」不存在"));
    let texts: Vec<String> = body.iter().map(|e| d.decode_text(&read_entry(&d, e))).collect();
    assert!(
        texts.iter().any(|t| !t.starts_with("@@@LINK=") && t.len() > 100),
        "「{target}」应有正文条目: {body:?}"
    );

    let went = ix.exact("went").expect("朗文 5++ 应收录 went");
    let texts: Vec<String> = went.iter().map(|e| d.decode_text(&read_entry(&d, e))).collect();
    assert!(texts.iter().any(|t| t.starts_with("@@@LINK=")), "went 应有跳转条目: {:?}", went);
    assert!(texts.iter().any(|t| !t.starts_with("@@@LINK=")), "went 应有正文条目: {:?}", went);
}

/// 词条样本快照:每本 MDX 抽查若干词,记录原始词头、长度、内容 SHA-256。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn entry_samples() {
    const WORDS: &[&str] = &["hello", "went", "run", "dictionary", "set", "make up", "colour", "a"];
    let tmp = TempDir::new("samples");
    let mut out = String::new();
    for f in all_dict_files().iter().filter(|f| f.to_lowercase().ends_with(".mdx")) {
        let (d, ix) = open_indexed(f, &tmp);
        writeln!(out, "{f}").unwrap();
        for w in WORDS {
            match ix.exact(w) {
                None => writeln!(out, "  {w}: (无)").unwrap(),
                Some(es) => {
                    for e in es {
                        let data = read_entry(&d, &e);
                        writeln!(out, "  {w}: 「{}」 len={} sha256={}", e.key, data.len(), &sha256_hex(&data)[..16])
                            .unwrap();
                    }
                }
            }
        }
    }
    assert_snapshot("mdx_entry_samples", &out);
}

/// B-04:格式覆盖。版本 1.2 与 2.0、UTF-8 / GB18030 / Big5 各至少一本。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn b04_format_coverage() {
    let mut versions = BTreeSet::new();
    let mut encodings = BTreeSet::new();
    let mut encrypted_key_index = false;
    for f in all_dict_files().iter().filter(|f| f.to_lowercase().ends_with(".mdx")) {
        let d = open(f);
        versions.insert(d.header().get("GeneratedByEngineVersion").unwrap_or("").trim().to_string());
        encodings.insert(d.encoding_name());
        encrypted_key_index |= d.header().get("Encrypted").is_some_and(|v| v.trim() == "2");
    }
    for v in ["1.2", "2.0"] {
        assert!(versions.contains(v), "缺少 {v} 版样本: {versions:?}");
    }
    for e in ["UTF-8", "gb18030", "Big5"] {
        assert!(encodings.contains(e), "缺少 {e} 编码样本: {encodings:?}");
    }
    eprintln!("版本 {versions:?} 编码 {encodings:?} 含 Encrypted=2: {encrypted_key_index}");
}
