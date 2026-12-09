//! 核对一篇文章(验收文档 D2、D3、D16):逐词判断认识、目标生词、超纲、人名,算出实际的生词占比。
//!
//! - 认识:原形的名次不超过词汇量(`words::word_rank`);
//! - 目标生词:与选中的生词原形相同(`went` 算 `go`);词组(`give up`)要连着出现;
//! - 超纲:不在词频表里或名次超过词汇量,以及生词本里没被选中的词;
//! - 人名:句中大写、小写形式不在表里或超纲的词;句首大写、小写形式不在表里或在别处句中大写过的词。
//!   不算生词;
//! - 生词占比 = (目标生词出现的词数 + 超纲词出现的词数) ÷ 总词数(人名算在总词数里)。

use std::collections::{HashMap, HashSet};

use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Known,
    /// 第几个目标生词
    Target(usize),
    /// 超出词汇量
    Off,
    Name,
}

/// 文章里的一个词:在这一段里的字节范围
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// 一段文字里的词(字母开头,中间可以有撇号、连字符;数字不算词)。返回字节范围
pub fn tokenize(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (s, c) = chars[i];
        if !c.is_alphabetic() {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() {
            let c = chars[j].1;
            let joins = matches!(c, '\'' | '\u{2019}' | '-')
                && chars.get(j + 1).is_some_and(|(_, n)| n.is_alphabetic());
            if c.is_alphanumeric() || joins {
                j += 1;
            } else {
                break;
            }
        }
        let e = chars.get(j).map_or(text.len(), |(p, _)| *p);
        // 夹着数字的(如 mp3、4x4)不算词
        if !text[s..e].chars().any(|c| c.is_ascii_digit()) {
            out.push((s, e));
        }
        i = j;
    }
    out
}

/// 核对的结果
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// 每段的词
    pub paragraphs: Vec<Vec<Token>>,
    /// 总词数
    pub total: usize,
    /// 每个目标生词出现了几次(与 `targets` 一一对应)
    pub target_hits: Vec<usize>,
    /// 超纲词(小写),按出现次数从多到少,次数相同按先出现
    pub off: Vec<(String, usize)>,
    /// 生词占比(百分数)
    pub unknown_pct: f32,
}

impl Checked {
    /// 用上了几个目标生词
    pub fn targets_used(&self) -> usize {
        self.target_hits.iter().filter(|&&n| n > 0).count()
    }
}

/// 句子开头:前面(跳过空白、引号、括号)是段首或 `.` `!` `?` `:`
fn starts_sentence(text: &str, at: usize) -> bool {
    for c in text[..at].chars().rev() {
        if c.is_whitespace() || matches!(c, '"' | '\u{201C}' | '\u{201D}' | '\'' | '\u{2018}' | '(' | '[' | '*' | '-' | '\u{2014}') {
            continue;
        }
        return matches!(c, '.' | '!' | '?' | ':' | '\u{2026}');
    }
    true
}

/// 核对。`targets` 是目标生词(词或词组,任意大小写);`vocab` 是词汇量;
/// `book` 是生词本里的词(小写),没被选中的也算超纲。
pub fn check(paragraphs: &[String], targets: &[String], vocab: u32, book: &HashSet<String>) -> Checked {
    let targets: Vec<Vec<String>> = targets
        .iter()
        .map(|t| t.to_lowercase().split_whitespace().map(str::to_string).collect())
        .collect();
    // 生词本里的词:原样和原形都记下(`went` 收在本里时 `go` 不算,只认原样和它自己的变形)
    let in_book = |w: &str| book.contains(w) || lemma::candidates(w).iter().any(|c| book.contains(&c.word));
    // 先找出句中大写过的超纲词(人名、地名):它们在句首出现时也算人名
    let mut names: HashSet<String> = HashSet::new();
    for text in paragraphs {
        for (s, e) in tokenize(text) {
            let capital = text[s..].chars().next().is_some_and(char::is_uppercase);
            let w = text[s..e].to_lowercase();
            if capital && w != "i" && !starts_sentence(text, s) && words::word_rank(&w).is_none_or(|r| r > vocab) {
                names.insert(w);
            }
        }
    }
    let mut target_hits = vec![0usize; targets.len()];
    let mut off_count: HashMap<String, (usize, usize)> = HashMap::new();
    let mut total = 0;
    let mut unknown = 0;
    let mut out = Vec::new();
    for text in paragraphs {
        let spans = tokenize(text);
        let lower: Vec<String> = spans.iter().map(|&(s, e)| text[s..e].to_lowercase().replace('\u{2019}', "'")).collect();
        let mut kinds: Vec<Option<Kind>> = vec![None; spans.len()];
        // 先认目标生词(词组要连着出现)
        let mut i = 0;
        while i < spans.len() {
            let hit = targets.iter().position(|t| {
                !t.is_empty() && i + t.len() <= spans.len() && t.iter().enumerate().all(|(k, tw)| words::same_base(&lower[i + k], tw))
            });
            match hit {
                Some(ti) => {
                    let n = targets[ti].len();
                    for k in kinds.iter_mut().skip(i).take(n) {
                        *k = Some(Kind::Target(ti));
                    }
                    target_hits[ti] += 1;
                    i += n;
                }
                None => i += 1,
            }
        }
        let mut tokens = Vec::with_capacity(spans.len());
        for (idx, &(s, e)) in spans.iter().enumerate() {
            let w = &lower[idx];
            let kind = match kinds[idx] {
                Some(k) => k,
                None => {
                    let rank = words::word_rank(w);
                    let level = rank.is_some_and(|r| r <= vocab);
                    let capital = text[s..].chars().next().is_some_and(char::is_uppercase) && w != "i";
                    let first = starts_sentence(text, s);
                    let name = if first { rank.is_none() || names.contains(w) } else { !level };
                    if capital && name {
                        Kind::Name
                    } else if !level || in_book(w) {
                        Kind::Off
                    } else {
                        Kind::Known
                    }
                }
            };
            total += 1;
            match kind {
                Kind::Target(_) => unknown += 1,
                Kind::Off => {
                    unknown += 1;
                    let order = off_count.len();
                    off_count.entry(w.clone()).or_insert((0, order)).0 += 1;
                }
                _ => {}
            }
            tokens.push(Token { start: s, end: e, kind });
        }
        out.push(tokens);
    }
    let mut off: Vec<(String, usize, usize)> = off_count.into_iter().map(|(w, (n, o))| (w, n, o)).collect();
    off.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    let unknown_pct = if total == 0 { 0. } else { unknown as f32 * 100. / total as f32 };
    Checked {
        paragraphs: out,
        total,
        target_hits,
        off: off.into_iter().map(|(w, n, _)| (w, n)).collect(),
        unknown_pct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, c: &Checked) -> Vec<(String, Kind)> {
        c.paragraphs[0].iter().map(|t| (text[t.start..t.end].to_string(), t.kind)).collect()
    }

    #[test]
    fn tokenize_words() {
        let t = "Don't stop—it's a well-known mp3 'thing', 42 times.";
        let words: Vec<&str> = tokenize(t).into_iter().map(|(s, e)| &t[s..e]).collect();
        assert_eq!(words, ["Don't", "stop", "it's", "a", "well-known", "thing", "times"]);
        assert!(tokenize("").is_empty());
        assert_eq!(tokenize("café naïve").len(), 2);
    }

    #[test]
    fn stage16_a07_check() {
        let text = "Lily went to London. She felt a strange tranquility there, and the tranquility stayed with Lily. \
Her colleague gave up the plan; Mary said nothing.";
        let paras = vec![text.to_string()];
        let targets = vec!["tranquility".to_string(), "give up".to_string(), "absent".to_string()];
        let book: HashSet<String> = ["strange".to_string()].into_iter().collect();
        let vocab = 2000;
        let c = check(&paras, &targets, vocab, &book);
        let k = kinds(text, &c);
        let find = |w: &str| k.iter().find(|(x, _)| x == w).unwrap().1;
        assert_eq!(find("Lily"), Kind::Name, "句首,别处句中大写过");
        assert_eq!(find("London"), Kind::Name);
        assert_eq!(find("Mary"), Kind::Name);
        assert_eq!(find("She"), Kind::Known, "句首大写的普通词");
        assert_eq!(find("went"), Kind::Known);
        assert_eq!(find("tranquility"), Kind::Target(0));
        assert_eq!(find("gave"), Kind::Target(1));
        assert_eq!(find("up"), Kind::Target(1));
        assert_eq!(find("strange"), Kind::Off, "生词本里没被选中的词");
        assert_eq!(find("colleague"), Kind::Off, "超过 2000 名");
        assert_eq!(c.target_hits, vec![2, 1, 0]);
        assert_eq!(c.targets_used(), 2);
        assert_eq!(c.total, 25);
        let off: Vec<&str> = c.off.iter().map(|(w, _)| w.as_str()).collect();
        assert!(off.contains(&"strange") && off.contains(&"colleague"), "{off:?}");
        let off_tokens: usize = c.off.iter().map(|(_, n)| n).sum();
        let want = (2 + 2 + off_tokens) as f32 * 100. / 25.;
        assert!((c.unknown_pct - want).abs() < 1e-4, "{} vs {want}", c.unknown_pct);
        // 次数多的排前面
        let c = check(&["A zygote met a zygote and a xylem.".to_string()], &[], 300, &HashSet::new());
        assert_eq!(c.off.first().map(|(w, n)| (w.as_str(), *n)), Some(("zygote", 2)), "{:?}", c.off);
        // 空文章
        let c = check(&[], &targets, vocab, &book);
        assert_eq!((c.total, c.unknown_pct), (0, 0.));
    }
}
