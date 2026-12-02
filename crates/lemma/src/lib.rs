//! 英语词形还原:输入一个词,输出按优先级排序的候选原形。
//!
//! 纯函数,不接触词典。调用方拿候选逐个到词典索引里做精确查找,取第一个命中的;
//! 所以规则可以宽一些,不存在的候选会被索引过滤掉。
//!
//! 优先级:不规则变形表 → 规则还原。词组(含空格)对首词和末词分别还原,
//! 如 `gave up` → `give up`、`hot dogs` → `hot dog`。
//!
//! 不规则变形表以文本形式编译进程序(见 `*.txt`),首次使用时建成哈希表。

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// 来自不规则变形表
    Irregular,
    /// 来自构词规则,附规则名(如 `-ing`)
    Rule(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub word: String,
    pub source: Source,
}

/// 每次最多产生的候选数。
pub const MAX_CANDIDATES: usize = 16;

static IRREGULAR: LazyLock<HashMap<&'static str, Vec<&'static str>>> = LazyLock::new(|| {
    let mut m: HashMap<&'static str, Vec<&'static str>> = HashMap::new();
    let mut add = |form: &'static str, base: &'static str| {
        if form != base {
            let v = m.entry(form).or_default();
            if !v.contains(&base) {
                v.push(base);
            }
        }
    };
    for text in [include_str!("verbs_a.txt"), include_str!("verbs_b.txt")] {
        for line in lines(text) {
            let mut cols = line.split_whitespace();
            let Some(base) = cols.next() else { continue };
            for col in cols {
                for form in col.split('/') {
                    add(form, base);
                }
            }
        }
    }
    for line in lines(include_str!("other_forms.txt")) {
        let mut cols = line.split_whitespace();
        let (Some(form), Some(bases)) = (cols.next(), cols.next()) else { continue };
        for base in bases.split('/') {
            add(form, base);
        }
    }
    m
});

fn lines(text: &'static str) -> impl Iterator<Item = &'static str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// 生成候选原形,不含输入本身,按优先级排序,已去重。
pub fn candidates(input: &str) -> Vec<Candidate> {
    let w = input.trim().to_lowercase();
    let mut out = Vec::new();
    if w.contains(' ') {
        phrase(&w, &mut out);
    } else {
        word(&w, &mut out);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| c.word != w && !c.word.is_empty() && seen.insert(c.word.clone()));
    out.truncate(MAX_CANDIDATES);
    out
}

fn phrase(w: &str, out: &mut Vec<Candidate>) {
    let parts: Vec<&str> = w.split_whitespace().collect();
    let joined = |i: usize, rep: &str| {
        let mut p = parts.clone();
        p[i] = rep;
        p.join(" ")
    };
    let mut positions = vec![0];
    if parts.len() > 1 {
        positions.push(parts.len() - 1);
    }
    for i in positions {
        let mut sub = Vec::new();
        word(parts[i], &mut sub);
        out.extend(sub.into_iter().map(|c| Candidate { word: joined(i, &c.word), source: c.source }));
    }
}

fn word(w: &str, out: &mut Vec<Candidate>) {
    if let Some(bases) = IRREGULAR.get(w) {
        out.extend(bases.iter().map(|b| Candidate { word: b.to_string(), source: Source::Irregular }));
    }
    rules(w, out);
}

fn is_vowel(c: u8) -> bool {
    matches!(c, b'a' | b'e' | b'i' | b'o' | b'u')
}

/// 去掉后缀后,若词尾是重复的辅音(stopp → stop),返回去掉一个的结果。
fn undouble(stem: &str) -> Option<String> {
    let b = stem.as_bytes();
    let n = b.len();
    (n >= 3 && b[n - 1] == b[n - 2] && !is_vowel(b[n - 1]))
        .then(|| stem[..n - 1].to_string())
}

fn rules(w: &str, out: &mut Vec<Candidate>) {
    // 规则只处理由 ASCII 字母(及所有格符号)组成的词。
    if w.len() < 3 || !w.bytes().all(|c| c.is_ascii_lowercase() || c == b'\'' || c == b'-') {
        if let Some(s) = w.strip_suffix("\u{2019}s") {
            out.push(Candidate { word: s.to_string(), source: Source::Rule("'s") });
        }
        return;
    }
    let mut push = |s: String, rule: &'static str| {
        if s.len() >= 2 {
            out.push(Candidate { word: s, source: Source::Rule(rule) });
        }
    };

    // 所有格
    if let Some(s) = w.strip_suffix("'s") {
        push(s.to_string(), "'s");
        return;
    }
    if let Some(s) = w.strip_suffix("s'") {
        push(s.to_string(), "s'");
        return;
    }

    // 复数与第三人称单数
    if let Some(s) = w.strip_suffix("ies") {
        push(format!("{s}y"), "-ies");
    }
    if let Some(s) = w.strip_suffix("ves") {
        push(format!("{s}f"), "-ves");
        push(format!("{s}fe"), "-ves");
    }
    if let Some(s) = w.strip_suffix("es") {
        push(format!("{s}e"), "-s");
        push(s.to_string(), "-es");
    } else if let Some(s) = w.strip_suffix('s')
        && !(w.ends_with("ss") || w.ends_with("us") || w.ends_with("is"))
    {
        push(s.to_string(), "-s");
    }

    // 过去式与过去分词
    if let Some(s) = w.strip_suffix("ied") {
        push(format!("{s}y"), "-ied");
    }
    if let Some(s) = w.strip_suffix("ed") {
        stem_forms(s, "-ed", true, &mut push);
    }

    // 现在分词
    if let Some(s) = w.strip_suffix("ying") {
        push(format!("{s}ie"), "-ying");
    }
    if let Some(s) = w.strip_suffix("ing") {
        stem_forms(s, "-ing", false, &mut push);
    }

    // 比较级与最高级
    if let Some(s) = w.strip_suffix("ier") {
        push(format!("{s}y"), "-ier");
    }
    if let Some(s) = w.strip_suffix("iest") {
        push(format!("{s}y"), "-iest");
    }
    if let Some(s) = w.strip_suffix("er") {
        stem_forms(s, "-er", true, &mut push);
    }
    if let Some(s) = w.strip_suffix("est") {
        stem_forms(s, "-est", true, &mut push);
    }
}

/// 去掉 `-ed`/`-ing`/`-er`/`-est` 后的词干可能对应的原形,按可能性排序:
/// - 词干以双写辅音结尾(stopp、bigg、runn)时,先试去掉一个(stop、big、run);
///   但 l、s、f、z 的双写常是原形本身(call、pass、staff、buzz),此时后试。
/// - `e_first`:先试补 e(liked → like),否则先试词干本身(walking → walk)。
fn stem_forms(s: &str, rule: &'static str, e_first: bool, push: &mut impl FnMut(String, &'static str)) {
    let undoubled = undouble(s);
    let prefer_undouble = undoubled.is_some() && !s.ends_with(['l', 's', 'f', 'z']);
    if prefer_undouble {
        push(undoubled.clone().unwrap(), rule);
    }
    if e_first {
        push(format!("{s}e"), rule);
        push(s.to_string(), rule);
    } else {
        push(s.to_string(), rule);
        push(format!("{s}e"), rule);
    }
    if !prefer_undouble && let Some(u) = undoubled {
        push(u, rule);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: &str) -> Vec<String> {
        candidates(w).into_iter().map(|c| c.word).collect()
    }

    fn has(w: &str, base: &str) -> bool {
        words(w).iter().any(|c| c == base)
    }

    #[test]
    fn irregular_first() {
        let c = candidates("went");
        assert_eq!(c[0], Candidate { word: "go".into(), source: Source::Irregular });
        assert_eq!(words("mice")[0], "mouse");
        assert_eq!(words("better")[..2], ["good", "well"]);
        assert_eq!(words("Was")[0], "be");
        assert!(has("lay", "lie"));
    }

    #[test]
    fn regular_rules() {
        for (form, base) in [
            ("studies", "study"),
            ("boxes", "box"),
            ("makes", "make"),
            ("cats", "cat"),
            ("wolves", "wolf"),
            ("knives", "knife"),
            ("studied", "study"),
            ("liked", "like"),
            ("walked", "walk"),
            ("stopped", "stop"),
            ("making", "make"),
            ("running", "run"),
            ("walking", "walk"),
            ("dying", "die"),
            ("happier", "happy"),
            ("happiest", "happy"),
            ("bigger", "big"),
            ("biggest", "big"),
            ("larger", "large"),
            ("taller", "tall"),
            ("john's", "john"),
            ("teachers'", "teacher"),
        ] {
            assert!(has(form, base), "{form} 应能还原为 {base},实际 {:?}", words(form));
        }
    }

    #[test]
    fn no_self_and_bounded() {
        assert!(words("go").is_empty());
        assert!(!has("class", "clas"));
        assert!(candidates("antidisestablishmentarianisms").len() <= MAX_CANDIDATES);
        assert!(words("苹果").is_empty());
    }

    #[test]
    fn doubled_consonant_order() {
        let pos = |w: &str, base: &str| words(w).iter().position(|c| c == base).unwrap();
        assert!(pos("bigger", "big") < pos("bigger", "bigg"));
        assert!(pos("stopped", "stop") < pos("stopped", "stopp"));
        assert!(pos("running", "run") < pos("running", "runn"));
        assert!(pos("called", "call") < pos("called", "cal"));
        assert!(pos("passed", "pass") < pos("passed", "pas"));
    }

    #[test]
    fn phrases() {
        assert!(has("gave up", "give up"));
        assert!(has("looked after", "look after"));
        assert!(has("hot dogs", "hot dog"));
    }

    /// 不规则表的每一行都符合格式,没有会被悄悄跳过的行。
    #[test]
    fn table_files_are_well_formed() {
        let ok = |w: &str| {
            w.split('/').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || "'-".contains(c)))
        };
        for (name, text) in [("verbs_a.txt", include_str!("verbs_a.txt")), ("verbs_b.txt", include_str!("verbs_b.txt"))] {
            let mut n = 0;
            for line in lines(text) {
                let cols: Vec<&str> = line.split_whitespace().collect();
                assert_eq!(cols.len(), 3, "{name}: 应为「原形 过去式 过去分词」三列: {line:?}");
                assert!(!cols[0].contains('/') && cols.iter().all(|c| ok(c)), "{name}: 含非法字符: {line:?}");
                n += 1;
            }
            assert!(n >= 50, "{name}: 只有 {n} 行");
        }
        let mut n = 0;
        for line in lines(include_str!("other_forms.txt")) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(cols.len(), 2, "other_forms.txt: 应为「变形 原形」两列: {line:?}");
            assert!(!cols[0].contains('/') && ok(cols[0]) && ok(cols[1]), "other_forms.txt: 含非法字符: {line:?}");
            assert!(cols[1].split('/').all(|b| b != cols[0]), "other_forms.txt: 变形与原形相同: {line:?}");
            n += 1;
        }
        assert!(n >= 50, "other_forms.txt: 只有 {n} 行");
        // 建成的表里没有"变形 = 原形"的条目
        for (form, bases) in IRREGULAR.iter() {
            assert!(!bases.is_empty() && !bases.contains(form), "{form} → {bases:?}");
        }
    }
}
