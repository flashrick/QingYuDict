//! 词频表:`data/words.txt` 编进程序,第一次用时建成哈希表。来源和许可见 `data/README.md`。

use std::collections::HashMap;
use std::sync::LazyLock;

static LIST: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    include_str!("../data/words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
});

static RANKS: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    let mut m = HashMap::with_capacity(LIST.len());
    for (i, w) in LIST.iter().enumerate() {
        m.entry(*w).or_insert(i as u32 + 1);
    }
    m
});

/// 全部原形,按频率从高到低(第 0 项名次为 1)
pub fn list() -> &'static [&'static str] {
    &LIST
}

/// 词表里的词数
pub fn len() -> usize {
    LIST.len()
}

/// 原形的名次(1 起);不在表里为 `None`。只认小写的原样
pub fn rank(lemma: &str) -> Option<u32> {
    RANKS.get(lemma).copied()
}

/// 名次为 `r`(1 起)的词
pub fn at(r: u32) -> Option<&'static str> {
    LIST.get((r as usize).checked_sub(1)?).copied()
}

/// 缩写的后半截:`'s`、`'re`、`'ll`、`'ve`、`'d`、`'m`,`n't` 另算
const CLITICS: [&str; 6] = ["s", "re", "ll", "ve", "d", "m"];

/// 文章里的一个词(任意大小写)的名次:原样查,再查 `lemma` 给的候选原形,取最靠前的。
/// `don't`、`it's` 按前半个词;`well-known` 按各部分里最难的(有一部分不在表里就是 `None`)。
/// 没有字母的为 `None`。
pub fn word_rank(word: &str) -> Option<u32> {
    let w = word.trim().to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    let w = w.trim_matches(|c: char| !c.is_alphanumeric());
    if !w.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    if w.contains('-') {
        let mut worst = 0;
        for part in w.split('-').filter(|p| !p.is_empty()) {
            worst = worst.max(word_rank(part)?);
        }
        return (worst > 0).then_some(worst);
    }
    if let Some((head, tail)) = w.split_once('\'') {
        let head = match (head, tail) {
            ("won", "t") => "will",
            ("can", "t") => "can",
            ("shan", "t") => "shall",
            ("ain", "t") => "be",
            (h, "t") if h.ends_with('n') => &h[..h.len() - 1],
            (h, t) if CLITICS.contains(&t) => h,
            _ => "",
        };
        if !head.is_empty() {
            return word_rank(head);
        }
        // o'clock 之类:去掉撇号再查
        return base_rank(&w.replace('\'', ""));
    }
    base_rank(w)
}

/// 小写的词:原样和候选原形里最靠前的名次
fn base_rank(w: &str) -> Option<u32> {
    let mut best = rank(w);
    for c in lemma::candidates(w) {
        if let Some(r) = rank(&c.word) {
            best = Some(best.map_or(r, |b| b.min(r)));
        }
    }
    best
}

/// `form` 是不是 `base` 的原样或变形(都要小写;`went` 是 `go` 的,`studies` 是 `study` 的)
pub fn same_base(form: &str, base: &str) -> bool {
    form == base || lemma::candidates(form).iter().any(|c| c.word == base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn stage16_a01_list() {
        assert_eq!(len(), 25780);
        let set: HashSet<&str> = list().iter().copied().collect();
        assert_eq!(set.len(), len(), "有重复");
        assert!(list().iter().all(|w| w.bytes().all(|b| b.is_ascii_lowercase())));
        assert_eq!(rank("the"), Some(1));
        assert!(rank("go").unwrap() < 200);
        assert_eq!(rank("went"), None);
        assert_eq!(rank("studies"), None);
        assert_eq!(at(1), Some("the"));
        assert_eq!(at(0), None);
        // 缩写、专名、民族名不在表里(朗文的词头是大写的)
        for w in ["nba", "usa", "uk", "fbi", "bbc", "cd", "americans", "christmas", "monday"] {
            assert_eq!(rank(w), None, "{w}");
        }
        // 朗文的键大写、词头小写的普通词在表里(`Cheer`、`Sun, The`)
        for w in ["cheer", "sun", "wave", "hello", "president", "cafe", "ok", "okay"] {
            assert!(rank(w).is_some(), "{w}");
        }
    }

    #[test]
    fn stage16_a02_word_rank() {
        let go = rank("go").unwrap();
        assert_eq!(word_rank("went"), Some(go));
        assert_eq!(word_rank("Went"), Some(go));
        assert_eq!(word_rank("studies"), rank("study"));
        assert_eq!(word_rank("don't"), rank("do"));
        assert_eq!(word_rank("Don\u{2019}t"), rank("do"));
        assert_eq!(word_rank("won't"), rank("will"));
        assert_eq!(word_rank("it's"), rank("it"));
        assert_eq!(word_rank("well-known"), word_rank("well").max(word_rank("known")));
        assert!(word_rank("well-known").is_some());
        assert_eq!(word_rank("\"apple,\""), rank("apple"));
        assert_eq!(word_rank("123"), None);
        assert_eq!(word_rank(""), None);
        assert_eq!(word_rank("qwzx"), None);
        assert!(same_base("went", "go") && same_base("studies", "study") && same_base("go", "go"));
        assert!(!same_base("going", "goat"));
    }
}
