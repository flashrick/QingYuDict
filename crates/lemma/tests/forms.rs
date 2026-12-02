//! 第 3 阶段验收 L 组:词形还原的候选。纯函数,不需要词典。

use lemma::{Candidate, MAX_CANDIDATES, Source, candidates};

fn words(input: &str) -> Vec<String> {
    candidates(input).into_iter().map(|c| c.word).collect()
}

fn position(input: &str, base: &str) -> Option<usize> {
    words(input).iter().position(|w| w == base)
}

/// L-01:不规则变形排在第一位,来源是不规则表。
#[test]
fn l01_irregular_forms_come_first() {
    for (form, base) in [
        ("went", "go"),
        ("gone", "go"),
        ("mice", "mouse"),
        ("children", "child"),
        ("better", "good"),
        ("was", "be"),
        ("criteria", "criterion"),
        ("analyses", "analysis"),
    ] {
        let c = candidates(form);
        assert_eq!(
            c.first(),
            Some(&Candidate { word: base.to_string(), source: Source::Irregular }),
            "{form} 的候选: {c:?}"
        );
    }
}

/// L-02:规则还原的候选里有正确的原形。
#[test]
fn l02_regular_rules() {
    for (form, base) in [
        ("studies", "study"),
        ("boxes", "box"),
        ("knives", "knife"),
        ("cats", "cat"),
        ("stopped", "stop"),
        ("studied", "study"),
        ("liked", "like"),
        ("making", "make"),
        ("running", "run"),
        ("walking", "walk"),
        ("bigger", "big"),
        ("happiest", "happy"),
        ("easier", "easy"),
        ("teacher's", "teacher"),
        ("teachers'", "teacher"),
        ("called", "call"),
        ("passed", "pass"),
    ] {
        let c = candidates(form);
        let hit = c.iter().find(|x| x.word == base);
        assert!(hit.is_some(), "{form} 的候选里没有 {base}: {c:?}");
        assert!(matches!(hit.unwrap().source, Source::Rule(_)), "{form} → {base} 应来自规则: {c:?}");
    }
}

/// L-03:双写辅音的先后顺序。
#[test]
fn l03_doubled_consonant_order() {
    for (form, first, second) in
        [("stopped", "stop", "stopp"), ("running", "run", "runn"), ("bigger", "big", "bigg"), ("called", "call", "cal"), ("passed", "pass", "pas")]
    {
        let (a, b) = (position(form, first), position(form, second));
        assert!(a.is_some() && b.is_some() && a < b, "{form}: {first} 应排在 {second} 前: {:?}", words(form));
    }
}

/// L-04:词组对首词和末词分别还原。
#[test]
fn l04_phrases() {
    for (form, base) in [("gave up", "give up"), ("hot dogs", "hot dog"), ("looked after", "look after")] {
        assert!(position(form, base).is_some(), "{form} 的候选里没有 {base}: {:?}", words(form));
    }
    assert_eq!(words("gave up").first().map(String::as_str), Some("give up"));
}

/// L-05:大小写和首尾空白不影响结果。
#[test]
fn l05_case_and_whitespace_insensitive() {
    for w in ["went", "studies", "gave up", "teacher's"] {
        let plain = candidates(w);
        assert!(!plain.is_empty());
        assert_eq!(candidates(&format!("  {} ", w.to_uppercase())), plain, "{w}");
        let mut cap = w.to_string();
        cap[..1].make_ascii_uppercase();
        assert_eq!(candidates(&cap), plain, "{w}");
    }
}

/// 候选应满足的约束,L-06 的各项检查共用。
fn assert_well_formed(input: &str) {
    let c = candidates(input);
    let norm = input.trim().to_lowercase();
    assert!(c.len() <= MAX_CANDIDATES, "{input:?}: {} 个候选", c.len());
    let mut seen = std::collections::HashSet::new();
    for x in &c {
        assert!(!x.word.is_empty(), "{input:?}: 有空候选");
        assert_ne!(x.word, norm, "{input:?}: 候选里有输入本身");
        assert!(seen.insert(&x.word), "{input:?}: 候选重复: {c:?}");
    }
}

/// L-06(不需要词典的部分):各种怪输入都不 panic,候选满足约束。
/// 用 COCA 全部词头的检查在 `crates/realdict/tests/query.rs`。
#[test]
fn l06_odd_inputs() {
    let long = "abc".repeat(3400);
    let long_phrase = "running ".repeat(1250);
    for input in [
        "",
        " ",
        "\t\n",
        "a",
        "ab",
        "s",
        "es",
        "ing",
        "ed",
        "'s",
        "s'",
        "12345",
        "3.14",
        "!!!",
        "...",
        "词典",
        "查词 studies",
        "naïve",
        "café's",
        "it\u{2019}s",
        "\u{2019}s",
        "🙂",
        "running🙂",
        "ß",
        "İstanbul",
        "a b c d e f g",
        "  multiple   spaces  here ",
        "-",
        "--ing",
        "x-rays",
        long.as_str(),
        long_phrase.as_str(),
    ] {
        assert_well_formed(input);
    }
    assert!(candidates("").is_empty());
    assert!(candidates("   ").is_empty());
}
