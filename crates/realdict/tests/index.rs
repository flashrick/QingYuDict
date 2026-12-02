//! 第 2 阶段验收 C 组:用真实词典检查索引。

use std::fmt::Write as _;
use std::fs;
use std::time::{Duration, SystemTime};

use index::Index;
use mdx::{BlockCache, MdxFile};
use realdict::{TempDir, assert_snapshot, dict_path, dicts, open_indexed, read_entry};

const BS: char = '\u{5c}';

fn words(hits: &[index::Hit]) -> Vec<&str> {
    hits.iter().map(|h| h.word.as_str()).collect()
}

/// C-01:前缀联想。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c01_prefix() {
    let tmp = TempDir::new("c01");
    let (_d, ix) = open_indexed(dicts::LDOCE, &tmp);
    let hits = ix.prefix("appl", 20);
    let w = words(&hits);
    assert_eq!(w.len(), 20);
    assert!(w.iter().all(|x| x.starts_with("appl")), "{w:?}");
    assert!(w.windows(2).all(|p| p[0].as_bytes() < p[1].as_bytes()), "应按字节序排列且无重复: {w:?}");
    assert_snapshot("index_prefix_appl", &(w.join("\n") + "\n"));
}

/// C-02:通配。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c02_wildcard() {
    let tmp = TempDir::new("c02");
    let (_d, ix) = open_indexed(dicts::LDOCE, &tmp);

    let hits = ix.wildcard("c?t", 100).unwrap();
    let w = words(&hits);
    assert!(w.contains(&"cat") && w.contains(&"cut"), "{w:?}");
    assert!(w.iter().all(|x| x.chars().count() == 3 && x.starts_with('c') && x.ends_with('t')), "{w:?}");

    let hits = ix.wildcard("*ology", 20).unwrap();
    let w = words(&hits);
    assert_eq!(w.len(), 20);
    assert!(w.iter().all(|x| x.ends_with("ology")), "{w:?}");
    assert_snapshot("index_wildcard_ology", &(w.join("\n") + "\n"));
}

/// C-03:拼写建议。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c03_fuzzy() {
    let tmp = TempDir::new("c03");
    let (_d, ix) = open_indexed(dicts::LDOCE, &tmp);

    // 字母互换在 FST 的编辑距离自动机里算 2 步,所以用距离 2 搜索;
    // 排序按互换算 1 步的距离,receive 应排在最前面一档。
    let hits = ix.fuzzy("recieve", 2, 10).unwrap();
    let w = words(&hits);
    assert!(w.iter().take(3).any(|x| *x == "receive"), "receive 应在前 3 位: {w:?}");

    let hits = ix.fuzzy("dictionery", 2, 10).unwrap();
    assert!(words(&hits).contains(&"dictionary"), "{:?}", words(&hits));

    let hits = ix.fuzzy("helo", 1, 50).unwrap();
    let w = words(&hits);
    assert!(w.contains(&"hello") && w.contains(&"help"), "{w:?}");
    assert_snapshot("index_fuzzy_helo_d1", &(w.join("\n") + "\n"));
}

/// C-04:21 世纪词典的词头带音节点,查 `hello` 能找到 `hel.lo`。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c04_syllable_dots() {
    let tmp = TempDir::new("c04");
    let (_d, ix) = open_indexed(dicts::C21, &tmp);
    assert_eq!(ix.normalize(), index::Normalize::WordNoDots);
    let es = ix.exact("hello").expect("应能查到 hello");
    assert!(es.iter().any(|e| e.key == "hel.lo"), "{es:?}");
    // 原写法也能查到同一条
    assert_eq!(ix.exact("hel.lo"), Some(es));

    // 不带音节点的词典不受影响
    let (_d, ix) = open_indexed(dicts::LDOCE, &tmp);
    assert_eq!(ix.normalize(), index::Normalize::Word);
}

/// C-05:MDD 资源路径的不同写法指向同一资源。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c05_resource_paths() {
    let tmp = TempDir::new("c05");
    let (d, ix) = open_indexed(dicts::LDOCE_MDD, &tmp);
    assert_eq!(ix.normalize(), index::Normalize::ResourcePath);

    // 取几个真实存在的资源:最前面的 3 个,加上第一个位于子目录里的。
    let root = BS.to_string();
    let all = ix.prefix(&root, 50_000);
    let mut picked: Vec<String> = all.iter().take(3).map(|h| h.word.clone()).collect();
    picked.extend(all.iter().find(|h| h.word.matches(BS).count() >= 2).map(|h| h.word.clone()));
    picked.sort();
    picked.dedup();
    assert!(!picked.is_empty());

    let mut out = String::new();
    for p in &picked {
        let base = ix.exact(p).unwrap_or_else(|| panic!("{p} 应存在"));
        let data = read_entry(&d, &base[0]);
        assert!(!data.is_empty(), "{p} 内容为空");
        let forward = p.replace(BS, "/");
        let variants =
            [forward.clone(), forward.trim_start_matches('/').to_string(), p.to_uppercase(), format!("  {p} ")];
        for v in &variants {
            let es = ix.exact(v).unwrap_or_else(|| panic!("写法 {v:?} 查不到"));
            assert_eq!(read_entry(&d, &es[0]), data, "写法 {v:?} 的内容不同");
        }
        writeln!(out, "{forward} len={} sha256={}", data.len(), &realdict::sha256_hex(&data)[..16]).unwrap();
    }
    assert_snapshot("index_mdd_resources", &out);
}

fn list(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> =
        fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// C-06:索引缓存。对临时目录里的词典副本操作,不动原词典。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn c06_cache() {
    let tmp = TempDir::new("c06");
    let cache_dir = tmp.path().join("index");
    let copy = tmp.path().join("copy.mdx");
    fs::copy(dict_path(dicts::UTRW), &copy).unwrap();
    let open = || MdxFile::open(&copy, BlockCache::new(1 << 20)).unwrap();
    let mut progress = Vec::new();

    // 第一次:构建
    let (ix, built) = Index::open_or_build(&open(), &cache_dir, &mut |p| progress.push(p)).unwrap();
    assert!(built, "第一次应构建索引");
    assert_eq!(progress.first(), Some(&0.0));
    assert_eq!(progress.last(), Some(&1.0));
    assert!(progress.windows(2).all(|w| w[0] <= w[1]), "进度应单调: {progress:?}");
    let first_path = ix.path().to_path_buf();
    let n = ix.len();
    assert!(n > 1000);
    assert_eq!(list(&cache_dir).len(), 1, "缓存目录里应只有一个索引文件,没有残留的临时文件");
    drop(ix);

    // 第二次:直接加载
    let (ix, built) = Index::open_or_build(&open(), &cache_dir, &mut |_| panic!("加载时不应回调进度")).unwrap();
    assert!(!built, "第二次应直接加载");
    assert_eq!((ix.path(), ix.len()), (first_path.as_path(), n));
    drop(ix);

    // 索引文件格式版本号不符:重建
    let mut bytes = fs::read(&first_path).unwrap();
    bytes[4..8].copy_from_slice(&999u32.to_le_bytes());
    fs::write(&first_path, &bytes).unwrap();
    let (ix, built) = Index::open_or_build(&open(), &cache_dir, &mut |_| {}).unwrap();
    assert!(built, "格式版本不符时应重建");
    assert_eq!(ix.len(), n);
    drop(ix);

    // 索引文件被截断:重建
    fs::write(&first_path, &bytes[..bytes.len() / 2]).unwrap();
    let (ix, built) = Index::open_or_build(&open(), &cache_dir, &mut |_| {}).unwrap();
    assert!(built, "索引损坏时应重建");
    assert_eq!(ix.len(), n);
    drop(ix);

    // 词典修改时间变化:重建,索引文件名不同
    let f = fs::File::options().write(true).open(&copy).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
    drop(f);
    let (ix, built) = Index::open_or_build(&open(), &cache_dir, &mut |_| {}).unwrap();
    assert!(built, "词典修改时间变化后应重建");
    assert_ne!(ix.path(), first_path);
    assert_eq!(ix.len(), n);
    assert_eq!(list(&cache_dir).len(), 2);
}
