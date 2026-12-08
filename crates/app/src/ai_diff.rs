//! AI 改句:原文和改好的句子按词比较,标出改了哪里(弹框里删掉的划线、新加的标绿)。
//!
//! 按"词、单个标点、连续空白"切开,做最长公共子序列。只有空白不同的地方不算改动。

/// 一段的种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Same,
    /// 原文里有、改后删掉的
    Del,
    /// 改后新加的
    Ins,
}

/// 比较的规模上限(两边词数之积),再大就不标了
const MAX_CELLS: usize = 4_000_000;

/// 切成词、单个标点、连续空白
pub(crate) fn tokens(s: &str) -> Vec<&str> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Space,
        Other,
    }
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '\'' || c == '\u{2019}' || c == '_' {
            Kind::Word
        } else if c.is_whitespace() {
            Kind::Space
        } else {
            Kind::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<Kind> = None;
    for (i, c) in s.char_indices() {
        let k = kind(c);
        let split = match &prev {
            None => false,
            Some(p) => *p != k || k == Kind::Other,
        };
        if split {
            out.push(&s[start..i]);
            start = i;
        }
        prev = Some(k);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// 原文是不是以英文为主(拉丁字母占字母的一半以上)。不是英文时结果是译文,不标改动。
pub(crate) fn mostly_english(s: &str) -> bool {
    let (mut letters, mut latin) = (0usize, 0usize);
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    letters > 0 && latin * 2 > letters
}

/// 逐段比较。相邻的同类段合并;一处改动里先列删掉的、再列新加的;只差空白的按改后的显示。
/// 太长时返回 `None`。
pub(crate) fn diff(a: &str, b: &str) -> Option<Vec<(Op, String)>> {
    let (x, y) = (tokens(a), tokens(b));
    let (n, m) = (x.len(), y.len());
    if n.saturating_mul(m) > MAX_CELLS || n >= u16::MAX as usize || m >= u16::MAX as usize {
        return None;
    }
    // dp[i][j]:x[i..] 和 y[j..] 的最长公共子序列长度
    let w = m + 1;
    let mut dp = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * w + j] = if x[i] == y[j] {
                dp[(i + 1) * w + j + 1] + 1
            } else {
                dp[(i + 1) * w + j].max(dp[i * w + j + 1])
            };
        }
    }
    let mut raw: Vec<(Op, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && x[i] == y[j] {
            raw.push((Op::Same, x[i]));
            i += 1;
            j += 1;
        } else if j >= m || (i < n && dp[(i + 1) * w + j] >= dp[i * w + j + 1]) {
            raw.push((Op::Del, x[i]));
            i += 1;
        } else {
            raw.push((Op::Ins, y[j]));
            j += 1;
        }
    }
    // 只是空白的增删:删掉的丢掉,新加的当作没改
    let blank = |t: &str| t.chars().all(char::is_whitespace);
    let raw: Vec<(Op, &str)> = raw
        .into_iter()
        .filter(|(op, t)| !(*op == Op::Del && blank(t)))
        .map(|(op, t)| {
            if op == Op::Ins && blank(t) {
                (Op::Same, t)
            } else {
                (op, t)
            }
        })
        .collect();
    // 一处改动(连续的非 Same)里先删后加
    let mut out: Vec<(Op, String)> = Vec::new();
    let push = |out: &mut Vec<(Op, String)>, op: Op, t: &str| match out.last_mut() {
        Some((last, s)) if *last == op => s.push_str(t),
        _ => out.push((op, t.to_string())),
    };
    let mut k = 0;
    while k < raw.len() {
        if raw[k].0 == Op::Same {
            push(&mut out, Op::Same, raw[k].1);
            k += 1;
            continue;
        }
        let end = raw[k..]
            .iter()
            .position(|(op, _)| *op == Op::Same)
            .map_or(raw.len(), |p| k + p);
        let (mut del, mut ins) = (String::new(), String::new());
        for (op, t) in &raw[k..end] {
            if *op == Op::Del {
                del.push_str(t)
            } else {
                ins.push_str(t)
            }
        }
        if !del.is_empty() {
            push(&mut out, Op::Del, &del);
        }
        if !ins.is_empty() {
            push(&mut out, Op::Ins, &ins);
        }
        k = end;
    }
    Some(out)
}

/// 有没有改动
pub(crate) fn changed(segs: &[(Op, String)]) -> bool {
    segs.iter().any(|(op, _)| *op != Op::Same)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(segs: &[(Op, String)]) -> String {
        segs.iter()
            .map(|(op, t)| match op {
                Op::Same => t.clone(),
                Op::Del => format!("[-{t}]"),
                Op::Ins => format!("[+{t}]"),
            })
            .collect()
    }

    #[test]
    fn split() {
        assert_eq!(
            tokens("I don't  know, ok?"),
            vec!["I", " ", "don't", "  ", "know", ",", " ", "ok", "?"]
        );
        assert_eq!(tokens(""), Vec::<&str>::new());
        assert_eq!(tokens("a..b"), vec!["a", ".", ".", "b"]);
    }

    #[test]
    fn words() {
        let d = diff("I has a apple.", "I have an apple.").unwrap();
        assert_eq!(show(&d), "I [-has][+have] [-a][+an] apple.");
        assert!(changed(&d));
        let d = diff("He go to school", "He goes to school.").unwrap();
        assert_eq!(show(&d), "He [-go][+goes] to school[+.]");
        let same = diff("Fine.", "Fine.").unwrap();
        assert!(!changed(&same));
        assert_eq!(show(&same), "Fine.");
        // 只差空白:不算改动,按改后的显示
        let d = diff("a  b", "a b").unwrap();
        assert!(!changed(&d));
        assert_eq!(show(&d), "a b");
        // 一处里先删后加
        let d = diff("I very like it", "I really like it").unwrap();
        assert_eq!(show(&d), "I [-very][+really] like it");
    }

    #[test]
    fn english_or_not() {
        assert!(mostly_english("I has a apple"));
        assert!(!mostly_english("我有一个苹果"));
        assert!(!mostly_english("123"));
        assert!(mostly_english("用 Rust 写 a parser for JSON"));
    }
}
