//! 用保存下来的 Bing 词典网页样本检查提取规则。
//! 样本在 `tests/samples/`(已去掉脚本和样式),抓取日期见架构文档。
//! 网页改版后重新保存样本,这些测试会指出哪条规则失效了。

use online::bing_rules::parse;
use online::Error;

fn sample(name: &str) -> String {
    let path = format!("{}/tests/samples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("读取样本")
}

#[test]
fn hello() {
    let e = parse(&sample("bing_hello.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "hello");

    assert_eq!(e.prons.len(), 2);
    assert_eq!((e.prons[0].label.as_str(), e.prons[0].ipa.as_str()), ("美", "heˈləʊ"));
    assert_eq!((e.prons[1].label.as_str(), e.prons[1].ipa.as_str()), ("英", "həˈləʊ"));
    let audio = e.prons[0].audio.as_deref().unwrap();
    assert!(audio.starts_with("https://www.bing.com/dict/mediamp3?blob=") && audio.ends_with(".mp3"));

    assert_eq!(e.senses[0].pos, "int.");
    // 网页用全角分号(U+FF1B)分隔各个释义
    assert_eq!(e.senses[0].text, "你好\u{ff1b}喂\u{ff1b}您好\u{ff1b}哈喽");
    assert_eq!(e.senses[1].pos, "网络");

    assert_eq!(e.examples.len(), 5);
    assert!(e.examples[0].en.starts_with("You know"));
    assert!(!e.examples[0].zh.is_empty());
}

#[test]
fn went_has_forms() {
    let e = parse(&sample("bing_went.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "went");
    let forms: Vec<(&str, &str)> = e.forms.iter().map(|f| (f.label.as_str(), f.word.as_str())).collect();
    assert_eq!(forms, [("一般现在时", "goes"), ("过去分词", "gone"), ("现在分词", "going")]);
    assert!(!e.senses.is_empty());
}

#[test]
fn phrase() {
    let e = parse(&sample("bing_give_up.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "give up");
    assert!(e.forms.iter().any(|f| f.word == "gave up"));
    assert!(e.senses.iter().any(|s| s.text.contains("放弃")));
}

#[test]
fn not_found() {
    assert_eq!(parse(&sample("bing_xyzzyq.html")), Ok(None));
}

#[test]
fn changed_page_reports_parse_error() {
    // 把词条区的类名改掉,模拟网页改版
    let html = sample("bing_hello.html").replace("class=\"qdef\"", "class=\"qdef2\"");
    assert!(matches!(parse(&html), Err(Error::Parse(_))));
}

#[test]
fn audio_without_ipa() {
    // 2026-12-07 用户实测:jandal 的美、英两处只有标签和发音按钮,没有音标文字。
    // 发音要保留,音标留空(以前整组丢掉,取词框里就没有发音按钮)
    let e = parse(&sample("bing_jandal.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "Jandal");
    assert_eq!(e.prons.len(), 2);
    for (p, (label, voice)) in e.prons.iter().zip([("美", "tom"), ("英", "george")]) {
        assert_eq!((p.label.as_str(), p.ipa.as_str()), (label, ""));
        let audio = p.audio.as_deref().expect("有发音");
        assert!(audio.starts_with("https://www.bing.com/dict/mediamp3?blob=audio%2F") && audio.contains(voice), "{audio}");
    }
}

#[test]
fn chinese_headword_with_pinyin() {
    let e = parse(&sample("bing_nihao.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "你好");
    assert_eq!(e.prons.len(), 1);
    assert_eq!((e.prons[0].label.as_str(), e.prons[0].ipa.as_str()), ("拼", "nǐ hǎo"));
    assert!(e.prons[0].audio.is_none());
    assert!(e.senses[0].text.contains("hello"));
}

#[test]
fn misspelling_gives_entry_not_parse_error() {
    // 2026-11-18 时 Bing 对 helo 直接给了 helo 自己的词条
    let e = parse(&sample("bing_helo.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "helo");
    assert!(!e.senses.is_empty());
}

#[test]
fn network_only_senses() {
    let e = parse(&sample("bing_hangry.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "hangry");
    assert!(e.senses.iter().all(|s| s.pos == "网络"), "{:?}", e.senses);
}

#[test]
fn proper_noun() {
    let e = parse(&sample("bing_london.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "London");
    assert!(e.senses.iter().any(|s| s.text.contains("伦敦")));
}

#[test]
fn words_missing_from_local_dicts() {
    // W-04 用:三本本地测试词典都没有、Bing 有的词
    let e = parse(&sample("bing_selfie.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "selfie");
    assert_eq!(e.senses[0].text, "自拍照");
    let e = parse(&sample("bing_emoji.html")).unwrap().expect("有结果");
    assert_eq!(e.headword, "emoji");
}

#[test]
fn sentence_is_not_a_word() {
    // 整句:词条区里只有词头和例句,不是解析失败
    assert_eq!(parse(&sample("bing_sentence.html")), Ok(None));
}

#[test]
fn challenge_page_is_a_parse_error() {
    assert!(matches!(parse(&sample("bing_challenge.html")), Err(Error::Parse(_))));
}

/// T-04:每个样本的提取耗时(发布构建,20 次中位数)。
/// `cargo test --release -p online --test bing -- --ignored bing_parse_speed --nocapture`
#[test]
#[ignore = "性能;用发布构建单独跑"]
fn bing_parse_speed() {
    let names = ["hello", "went", "give_up", "xyzzyq", "nihao", "helo", "london", "sentence", "selfie", "hangry"];
    let mut worst = 0.0f64;
    for n in names {
        let html = sample(&format!("bing_{n}.html"));
        let mut times: Vec<f64> = (0..20)
            .map(|_| {
                let t = std::time::Instant::now();
                let _ = parse(&html);
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let median = times[10];
        worst = worst.max(median);
        println!("T-04 {n}: {median:.2} ms");
    }
    println!("T-04 最慢的中位数:{worst:.2} ms");
}
