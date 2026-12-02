//! 第 3 阶段验收 Q 组(多词典查询)和 L-06(用 COCA 全部词头检查词形还原的约束)。

use std::fmt::Write as _;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dict_core::{CancelToken, Library, LocalDict, Outcome, Via};
use realdict::{
    TempDir, assert_snapshot, cache, dict_path, dicts, find_dict, five_dicts, library, open, open_local, summarize,
};

#[path = "../../mdx/tests/builder/mod.rs"]
mod builder;
use builder::{Comp, Spec};

/// Q-04 的 12 个样本词。
const SAMPLES: &[&str] = &[
    "studies", "bigger", "happiest", "mice", "children", "gave up", "looked after", "teachers'", "analyses",
    "criteria", "was", "went",
];

fn ldoce(tmp: &TempDir) -> LocalDict {
    open_local(&dict_path(dicts::LDOCE), tmp, &cache())
}

fn found(d: &LocalDict, word: &str) -> dict_core::Found {
    d.lookup(word, &CancelToken::new())
        .unwrap_or_else(|e| panic!("查 {word:?} 出错: {e}"))
        .unwrap_or_else(|| panic!("{word:?} 应能查到"))
}

/// 把构造的词典写进临时目录并打开。
fn synthetic(tmp: &TempDir, name: &str, bytes: &[u8]) -> LocalDict {
    let path = tmp.path().join(format!("{name}.mdx"));
    fs::write(&path, bytes).unwrap();
    open_local(&path, tmp, &cache())
}

fn spec(entries: &[(&str, &str)]) -> Spec {
    let mut s = Spec::new("2.0", Comp::Zlib);
    s.entries = entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    s.per_block = 3;
    s
}

/// Q-01:直接命中。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q01_direct_hit() {
    let tmp = TempDir::new("q01");
    let d = ldoce(&tmp);
    let base = found(&d, "apple");
    assert_eq!(base.via, Via::Direct);
    assert_eq!(base.headword, "apple");
    assert!(!base.articles.is_empty() && base.articles.iter().all(|a| !a.text.starts_with("@@@LINK=")));
    for variant in ["Apple", " apple ", "APPLE"] {
        let f = found(&d, variant);
        assert_eq!(f.via, Via::Direct, "{variant:?}");
        assert_eq!(f.headword, "apple", "{variant:?}");
        assert_eq!(f.articles.len(), base.articles.len(), "{variant:?}");
    }
}

/// Q-02:词典内跳转。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q02_link_is_followed() {
    let tmp = TempDir::new("q02");
    let d = ldoce(&tmp);
    let f = found(&d, "hello");
    assert_eq!(f.via, Via::Link { from: "hello".to_string() });
    assert_eq!(f.headword, "Hello!");
    assert!(f.articles[0].text.len() > 100);
}

/// Q-03:一个词同时有正文和跳转时都保留,且不重复。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q03_body_and_link_both_kept() {
    let tmp = TempDir::new("q03");
    let d = ldoce(&tmp);
    let f = found(&d, "went");
    assert_eq!(f.via, Via::Direct);
    let keys: Vec<&str> = f.articles.iter().map(|a| a.key.as_str()).collect();
    assert!(keys.contains(&"went") && keys.contains(&"go"), "{keys:?}");
    assert!(f.articles.iter().all(|a| !a.text.starts_with("@@@LINK=")));
    let mut texts: Vec<&str> = f.articles.iter().map(|a| a.text.as_str()).collect();
    texts.sort_unstable();
    let n = texts.len();
    texts.dedup();
    assert_eq!(texts.len(), n, "有重复的词条: {keys:?}");
}

/// Q-04:12 个样本词在 5 本词典里的结果。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q04_lemma_samples() {
    let tmp = TempDir::new("q04");
    let lib = library(&tmp);
    let names = five_dicts();
    let mut out = String::new();
    for w in SAMPLES {
        writeln!(out, "{w}").unwrap();
        let results = lib.query_all(w, &CancelToken::new());
        assert_eq!(results.len(), 5);
        let mut hits = 0;
        for r in &results {
            writeln!(out, "  {}\n    {}", names[r.dict], summarize(&r.outcome)).unwrap();
            match &r.outcome {
                Outcome::Found(f) => {
                    hits += 1;
                    if let Via::Lemma { from, to, .. } = &f.via {
                        assert_eq!(from, w, "还原信息里的原词不对");
                        assert!(!to.is_empty() && to != w, "{w}: 还原到了 {to:?}");
                    }
                }
                Outcome::NotFound => {}
                Outcome::Failed(e) => panic!("{w} 在 {} 出错: {e}", names[r.dict]),
            }
        }
        assert!(hits >= 3, "{w} 只在 {hits} 本词典里查到");
    }
    assert_snapshot("query_lemma_samples", &out);
}

/// Q-05:原词能查到时不做词形还原。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q05_no_lemma_when_word_exists() {
    let tmp = TempDir::new("q05");
    let d = ldoce(&tmp);
    assert!(d.index().exact("running").is_some(), "前提:朗文 5++ 收录了 running");
    let f = found(&d, "running");
    assert!(!matches!(f.via, Via::Lemma { .. }), "{:?}", f.via);
}

/// Q-06:跳转循环和过长的跳转链。
#[test]
fn q06_link_loops_terminate() {
    let tmp = TempDir::new("q06");
    let d = synthetic(
        &tmp,
        "loops",
        &spec(&[
            // 纯循环
            ("aaa", "@@@LINK=bbb"),
            ("bbb", "@@@LINK=aaa"),
            // 自己指向自己
            ("self", "@@@LINK=self"),
            // 带正文的循环:mmm 有正文并指向 nnn,nnn 有正文并指回 mmm
            ("mmm", "mmm 的正文"),
            ("mmm", "@@@LINK=nnn"),
            ("nnn", "nnn 的正文"),
            ("nnn", "@@@LINK=mmm"),
            // 8 层的链,正文在最后
            ("c0", "@@@LINK=c1"),
            ("c1", "@@@LINK=c2"),
            ("c2", "@@@LINK=c3"),
            ("c3", "@@@LINK=c4"),
            ("c4", "@@@LINK=c5"),
            ("c5", "@@@LINK=c6"),
            ("c6", "@@@LINK=c7"),
            ("c7", "@@@LINK=c8"),
            ("c8", "链的终点"),
            // 指向不存在的词
            ("dangling", "@@@LINK=nowhere"),
        ])
        .build(),
    );
    let cancel = CancelToken::new();
    let t = Instant::now();

    for w in ["aaa", "bbb", "self", "dangling"] {
        assert!(d.lookup(w, &cancel).unwrap().is_none(), "{w} 没有正文,应查不到");
    }

    let f = found(&d, "mmm");
    let texts: Vec<&str> = f.articles.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, ["mmm 的正文", "nnn 的正文"], "每条正文恰好出现一次");
    assert_eq!(f.via, Via::Direct);

    // 最多跟 5 次跳转:c3 → c8 正好 5 次,能到;c2、c0 到不了,按查不到处理,不报错。
    let f = found(&d, "c3");
    assert_eq!(f.via, Via::Link { from: "c3".to_string() });
    assert_eq!(f.articles[0].text, "链的终点");
    assert!(d.lookup("c2", &cancel).unwrap().is_none());
    assert!(d.lookup("c0", &cancel).unwrap().is_none());

    assert!(t.elapsed() < Duration::from_secs(1), "耗时 {:?}", t.elapsed());
}

/// Q-07:查不到和各种怪输入。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q07_not_found_and_odd_inputs() {
    let tmp = TempDir::new("q07");
    let lib = library(&tmp);
    let cancel = CancelToken::new();
    let long = "x".repeat(10_000);
    for w in ["qwertyzxcv", "", "   ", "\t\r\n", long.as_str()] {
        let results = lib.query_all(w, &cancel);
        assert_eq!(results.len(), 5, "{:?}", &w[..w.len().min(20)]);
        for r in &results {
            assert!(matches!(r.outcome, Outcome::NotFound), "{:?}: {}", &w[..w.len().min(20)], summarize(&r.outcome));
        }
    }
    // 通配符、标点、非英语、控制字符:不要求查不到,只要求不出错、不 panic
    for w in ["*", "?", "a*", "c?t", "@@@LINK=go", "词典", "🙂", "\0", "a\0b", "'", "-", "\\", "/", "<b>", "running!!"] {
        for r in lib.query_all(w, &cancel) {
            assert!(!matches!(r.outcome, Outcome::Failed(_)), "{w:?}: {}", summarize(&r.outcome));
        }
        let _ = lib.suggest(w, 10);
        let _ = lib.spelling(w, 10);
    }
    let _ = lib.spelling(&long, 10);
    let _ = lib.suggest(&long, 10);
}

/// Q-08:并行查询每本词典恰好回调一次,结果与逐本单独查询相同。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q08_parallel_matches_sequential() {
    let tmp = TempDir::new("q08");
    let lib = library(&tmp);
    let cancel = CancelToken::new();
    for w in SAMPLES.iter().chain(&["apple", "hello", "qwertyzxcv"]) {
        let seen = std::sync::Mutex::new(Vec::new());
        lib.query(w, &cancel, &|r| seen.lock().unwrap().push((r.dict, summarize(&r.outcome))));
        let mut seen = seen.into_inner().unwrap();
        seen.sort();
        assert_eq!(seen.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3, 4], "{w}: 每本词典应恰好回调一次");

        for (i, d) in lib.dicts().iter().enumerate() {
            let alone = match d.lookup(w, &cancel) {
                Ok(Some(f)) => Outcome::Found(f),
                Ok(None) => Outcome::NotFound,
                Err(e) => Outcome::Failed(e),
            };
            assert_eq!(seen[i].1, summarize(&alone), "{w}: 第 {i} 本词典并行与单独查询的结果不同");
        }

        let all = lib.query_all(w, &cancel);
        assert_eq!(all.iter().map(|r| r.dict).collect::<Vec<_>>(), [0, 1, 2, 3, 4], "query_all 应按词典顺序返回");
    }
}

/// Q-09:取消。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q09_cancel() {
    let tmp = TempDir::new("q09");
    let lib = library(&tmp);
    // 先查一次,让线程和缓存热起来
    assert_eq!(lib.query_all("went", &CancelToken::new()).len(), 5);

    // 开始前已取消:没有任何回调
    let cancel = CancelToken::new();
    cancel.cancel();
    let t = Instant::now();
    let results = lib.query_all("went", &cancel);
    let elapsed = t.elapsed();
    assert!(results.is_empty(), "已取消的查询不应交出结果");
    assert!(elapsed < Duration::from_millis(10), "已取消的查询耗时 {elapsed:?}");
    for d in lib.dicts() {
        assert!(matches!(d.lookup("went", &cancel), Err(dict_core::Error::Cancelled)));
    }

    // 进行中取消:在第一个回调里取消。正常返回,回调次数不超过词典数。
    for w in SAMPLES {
        let cancel = CancelToken::new();
        let calls = AtomicUsize::new(0);
        lib.query(w, &cancel, &|_| {
            calls.fetch_add(1, Ordering::SeqCst);
            cancel.cancel();
        });
        let n = calls.load(Ordering::SeqCst);
        assert!((1..=5).contains(&n), "{w}: 回调了 {n} 次");
    }

    // 取消标记可以跨线程共享:另一个线程取消,查询照常返回
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    std::thread::scope(|s| {
        s.spawn(move || c2.cancel());
        for _ in 0..50 {
            let _ = lib.query_all("studies", &cancel);
        }
    });
    assert!(cancel.is_cancelled());
}

/// Q-10:一本词典出错不影响其他词典。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q10_broken_dict_is_isolated() {
    let tmp = TempDir::new("q10");
    // 所有词条放在一个内容块里,然后把这个块(文件末尾)改坏。
    // 关键字区完好,所以能打开、能建索引,读词条时才出错。
    let mut s = spec(&[("apple", "构造词典里的 apple"), ("banana", "构造词典里的 banana")]);
    s.per_block = 10;
    let mut bytes = s.build();
    let n = bytes.len();
    for b in &mut bytes[n - 12..n - 4] {
        *b ^= 0xff;
    }
    let broken = Arc::new(synthetic(&tmp, "broken", &bytes));
    let good = Arc::new(ldoce(&tmp));
    let lib = Library::new(vec![broken, good]);

    let results = lib.query_all("apple", &CancelToken::new());
    assert_eq!(results.len(), 2);
    match &results[0].outcome {
        Outcome::Failed(e) => {
            let msg = e.to_string();
            assert!(msg.contains("解压") || msg.contains("格式"), "错误信息应说明原因: {msg}");
        }
        other => panic!("坏词典应报错,实际: {}", summarize(other)),
    }
    assert!(matches!(&results[1].outcome, Outcome::Found(f) if f.headword == "apple"), "{}", summarize(&results[1].outcome));

    // 联想和拼写建议只用索引,不受内容块损坏影响
    assert!(lib.suggest("apple", 10).iter().any(|w| w == "apple"));
    assert!(!lib.spelling("aple", 10).is_empty());
}

/// Q-11:联想归并。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q11_suggest() {
    let tmp = TempDir::new("q11");
    let lib = library(&tmp);

    let got = lib.suggest("appl", 30);
    assert_eq!(got.len(), 30);
    let lower: Vec<String> = got.iter().map(|w| w.to_lowercase()).collect();
    assert!(lower.iter().all(|w| w.starts_with("appl")), "{got:?}");
    assert!(lower.windows(2).all(|p| p[0].as_bytes() < p[1].as_bytes()), "应按字母序且无重复: {got:?}");
    assert_snapshot("query_suggest_appl", &(got.join("\n") + "\n"));

    // 大小写、首尾空白不影响
    assert_eq!(lib.suggest(" APPL ", 30), got);
    // 上限
    assert_eq!(lib.suggest("appl", 5), got[..5]);
    assert!(lib.suggest("appl", 0).is_empty());
    assert!(lib.suggest("", 10).is_empty());
    assert!(lib.suggest("   ", 10).is_empty());
    assert!(lib.suggest("qwertyzxcv", 10).is_empty());

    // 保留词典里的大写
    let lond = lib.suggest("lond", 30);
    assert!(lond.iter().any(|w| w == "London"), "{lond:?}");
    assert!(!lond.iter().any(|w| w == "london"), "{lond:?}");

    // 没有词典时
    assert!(Library::default().suggest("appl", 10).is_empty());
}

/// Q-12:拼写建议。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q12_spelling() {
    let tmp = TempDir::new("q12");
    let lib = library(&tmp);
    let mut out = String::new();
    for (wrong, right) in [
        ("recieve", "receive"),
        ("dictionery", "dictionary"),
        ("acommodate", "accommodate"),
        ("wierd", "weird"),
        ("beleive", "believe"),
        ("goverment", "government"),
    ] {
        let got = lib.spelling(wrong, 10);
        assert_eq!(got.first().map(String::as_str), Some(right), "{wrong}: {got:?}");
        assert!(!got.iter().any(|w| w == wrong), "建议里不应有输入本身");
        writeln!(out, "{wrong}: {}", got.join(", ")).unwrap();
    }
    let got = lib.spelling("teh", 10);
    assert!(got.iter().any(|w| w == "the"), "teh: {got:?}");
    writeln!(out, "teh: {}", got.join(", ")).unwrap();

    // 输入本身是正确的词时,建议里也不含它
    assert!(!lib.spelling("receive", 10).iter().any(|w| w == "receive"));
    assert!(lib.spelling("receive", 0).is_empty());
    assert!(Library::default().spelling("recieve", 10).is_empty());
    assert_snapshot("query_spelling", &out);
}

/// Q-13:资源读取。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn q13_resources() {
    let tmp = TempDir::new("q13");
    let d = ldoce(&tmp);
    let mdds: Vec<_> = d.mdd_paths().collect();
    assert_eq!(mdds.len(), 1, "应自动找到同目录的 MDD");
    assert_eq!(mdds[0], dict_path(dicts::LDOCE_MDD));

    let css = d.resource("LM5style.css").unwrap().expect("应有 LM5style.css");
    assert!(css.len() > 1000);
    for variant in ["/LM5style.css", "\\lm5style.css", "LM5STYLE.CSS", "LM5style.css?v=2", "LM5style.css#top"] {
        assert_eq!(d.resource(variant).unwrap().as_deref(), Some(&css[..]), "{variant}");
    }
    for missing in ["no-such-file.png", "", "/", "../LM5style.css.bak"] {
        assert!(d.resource(missing).unwrap().is_none(), "{missing:?}");
    }

    // 没有 MDD 的词典:读资源返回"没有"
    let c21 = open_local(&dict_path(dicts::C21), &tmp, &cache());
    assert_eq!(c21.mdd_paths().count(), 0);
    assert!(c21.resource("LM5style.css").unwrap().is_none());

    // 词典目录里的文件(第 4 阶段人工实测发现:这些样式和脚本不在 MDD 里,
    // 朗文因此默认显示中文,牛津反查的词条没有样式)。
    for name in ["LM5style_switch.css", "LM5Switch.js", "LM5pp_config.ini", "/jquery-3.2.1.min.js"] {
        let data = d.resource(name).unwrap().unwrap_or_else(|| panic!("朗文目录里的 {name} 应能读到"));
        assert!(!data.is_empty(), "{name}");
    }
    let switch = String::from_utf8(d.resource("LM5style_switch.css").unwrap().unwrap()).unwrap();
    assert!(switch.contains(".cn_txt") && switch.contains("display:none"), "默认隐藏中文的样式");
    for outside in ["../21世纪英汉汉英双向词典.mdx", "LDOCE5++ V 2-15.mdx", "LDOCE5++ V 2-15.mdd"] {
        assert!(d.resource(outside).unwrap().is_none(), "{outside:?} 不该当作资源");
    }
    let oxford = open_local(&dict_path(&find_dict("牛津高阶反向词典", ".mdx")), &tmp, &cache());
    let css = oxford.resource("hytycfc.css").unwrap().expect("牛津反查目录里的 hytycfc.css 应能读到");
    assert!(css.len() > 1000);
}

/// 词典标题:文件头的标题是占位文字或为空时,用文件名。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn titles() {
    let tmp = TempDir::new("titles");
    let lib = library(&tmp);
    let titles: Vec<&str> = lib.dicts().iter().map(|d| d.title()).collect();
    assert!(titles.iter().all(|t| !t.trim().is_empty() && !t.starts_with("Title (")), "{titles:?}");
    let coca = open_local(&dict_path(&find_dict("COCA", ".mdx")), &tmp, &cache());
    assert_eq!(coca.title(), "COCA Frequency 60000");
    assert_snapshot("query_titles", &(titles.join("\n") + "\n"));
}

/// L-06:COCA 的全部词头逐个生成候选,检查约束。
#[test]
#[cfg_attr(not(has_test_dicts), ignore = "未找到测试词典目录(QINGYU_TEST_DICTS)")]
fn l06_candidates_over_coca_headwords() {
    let keys = open(&find_dict("COCA", ".mdx")).read_keys().unwrap();
    assert!(keys.len() > 50_000);
    let (mut with_candidates, mut most) = (0usize, 0usize);
    for k in &keys {
        let c = lemma::candidates(&k.key);
        let norm = k.key.trim().to_lowercase();
        assert!(c.len() <= lemma::MAX_CANDIDATES, "{:?}: {} 个候选", k.key, c.len());
        let mut seen = std::collections::HashSet::new();
        for x in &c {
            assert!(!x.word.is_empty(), "{:?}: 有空候选", k.key);
            assert_ne!(x.word, norm, "{:?}: 候选里有输入本身", k.key);
            assert!(seen.insert(&x.word), "{:?}: 候选重复: {c:?}", k.key);
        }
        with_candidates += usize::from(!c.is_empty());
        most = most.max(c.len());
    }
    eprintln!("COCA {} 个词头,{with_candidates} 个有候选,单个词最多 {most} 个候选", keys.len());
    assert!(with_candidates > 1000);
}
