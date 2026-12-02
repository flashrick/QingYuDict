//! 选中内容的清理(第 6 阶段 D1):从剪贴板读到的文字变成要查的词,或交给翻译。
//!
//! 只动首尾和空白:词中间的连字符、撇号和点不动(`don't`、`state-of-the-art`、`U.S.`)。
//! 取词框、主窗口页面里的双击查词和选中查询按钮都用这里的函数。

/// 选中内容太长时只取前面一部分
pub(crate) const MAX_TEXT_CHARS: usize = 5000;

/// 清理之后的选中内容
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selection {
    /// 查词典
    Lookup(String),
    /// 超过 3 个词(或很长的一串没有空格的文字):交给翻译引擎
    Translate(String),
}

impl Selection {
    pub fn text(&self) -> &str {
        match self {
            Selection::Lookup(t) | Selection::Translate(t) => t,
        }
    }

    pub fn into_text(self) -> String {
        match self {
            Selection::Lookup(t) | Selection::Translate(t) => t,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Selection::Lookup(_) => "lookup",
            Selection::Translate(_) => "translate",
        }
    }
}

/// 选中内容是否应该交给翻译引擎而不是查词典:超过 3 个词(功能文档 2.3)。
/// 没有空格的长文字(如一句中文)也算。作用于清理之后的文字。
pub(crate) fn needs_translation(text: &str) -> bool {
    let words = text.split_whitespace().count();
    words > 3 || (words == 1 && text.chars().count() > 24)
}

/// 要不要把这个词发给在线词典(第 7 阶段 D4):与取词框同一条规则,
/// 超过 3 个词、或一个"词"超过 24 个字符时只查本地。主窗口和取词框共用。
pub(crate) fn wants_online(word: &str) -> bool {
    !word.trim().is_empty() && !needs_translation(word)
}

/// 去掉零宽字符和软连字符,不换行空格当空格,连续空白并成一个空格,去首尾空白,
/// 最多留 [`MAX_TEXT_CHARS`] 个字符。
fn normalize_space(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_TEXT_CHARS * 4));
    let mut pending_space = false;
    let mut count = 0;
    for ch in raw.chars() {
        let ch = match ch {
            '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}' => continue,
            '\u{00A0}' | '\u{3000}' => ' ',
            c => c,
        };
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if count + 1 >= MAX_TEXT_CHARS {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= MAX_TEXT_CHARS {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

/// 首尾都去掉的标点
fn is_edge_punct(c: char) -> bool {
    matches!(
        c,
        '"' | '“' | '”' | '„' | '«' | '»' | '‹' | '›' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ','
            | '，' | ';' | ':' | '!' | '?' | '…' | '—' | '–' | '。' | '、'
    )
}

/// 只对查词做的首尾清理
fn trim_word(s: &str) -> String {
    let mut chars: Vec<char> = s.chars().collect();
    loop {
        let before = chars.len();
        while let Some(&c) = chars.first() {
            if is_edge_punct(c) || matches!(c, '\'' | '‘' | '’') {
                chars.remove(0);
            } else {
                break;
            }
        }
        while let Some(&c) = chars.last() {
            let n = chars.len();
            let keep_apostrophe = matches!(c, '\'' | '’') && n >= 2 && matches!(chars[n - 2], 's' | 'S');
            if is_edge_punct(c) || c == '‘' || (matches!(c, '\'' | '’') && !keep_apostrophe) {
                chars.pop();
            } else if c == '.' && !chars[..n - 1].contains(&'.') {
                // 句末的点;词里还有别的点时(U.S.)是缩写的一部分,不去
                chars.pop();
            } else {
                break;
            }
        }
        if chars.len() == before {
            break;
        }
    }
    chars.into_iter().map(|c| if c == '’' { '\'' } else { c }).collect::<String>().trim().to_string()
}

/// 清理选中内容。返回 `None` 时不弹框(只有空白、只有标点)。
pub(crate) fn clean_selection(raw: &str) -> Option<Selection> {
    let text = normalize_space(raw);
    if text.is_empty() {
        return None;
    }
    if needs_translation(&text) {
        return Some(Selection::Translate(text));
    }
    let word = trim_word(&text);
    // 清理后不含任何文字(如 "...")
    if !word.chars().any(char::is_alphanumeric) {
        return None;
    }
    Some(Selection::Lookup(word))
}

/// 页面里双击、点查询按钮得到的文字:清理后的文字(主窗口没有翻译,超过 3 个词时照样查)。
pub(crate) fn clean_lookup(raw: &str) -> Option<String> {
    clean_selection(raw).map(Selection::into_text)
}

#[cfg(test)]
mod tests {
    use super::{MAX_TEXT_CHARS, Selection, clean_selection, needs_translation, wants_online};

    #[test]
    fn a16_wants_online() {
        for w in ["hello", "give up", "state-of-the-art", "你好", "  went "] {
            assert!(wants_online(w), "{w}");
        }
        for w in ["the quick brown fox", "abcdefghijklmnopqrstuvwxy", "", "   	"] {
            assert!(!wants_online(w), "{w:?}");
        }
        assert!(wants_online("abcdefghijklmnopqrstuvwx"), "24 个字母还查");
    }

    fn lookup(s: &str) -> Option<Selection> {
        Some(Selection::Lookup(s.into()))
    }

    #[test]
    fn a09_cleaning_table() {
        let cases: &[(&str, Option<Selection>)] = &[
            ("running", lookup("running")),
            ("  “Running,”\r\n", lookup("Running")),
            ("(studies)", lookup("studies")),
            ("give\r\nup", lookup("give up")),
            ("don’t", lookup("don't")),
            ("state-of-the-art", lookup("state-of-the-art")),
            ("U.S.", lookup("U.S.")),
            ("etc.", lookup("etc")),
            ("teachers'", lookup("teachers'")),
            ("-ing", lookup("-ing")),
            ("run\u{200B}ning", lookup("running")),
            ("苹果", lookup("苹果")),
            ("the quick brown fox", Some(Selection::Translate("the quick brown fox".into()))),
            ("“...”", None),
            ("\r\n\r\n", None),
            ("", None),
            ("   \t ", None),
            ("running,", lookup("running")),
            ("'running'", lookup("running")),
            ("[bigger]!", lookup("bigger")),
            ("give\u{00A0}up", lookup("give up")),
            ("soft\u{00AD}ware", lookup("software")),
        ];
        for (input, want) in cases {
            assert_eq!(&clean_selection(input), want, "{input:?}");
        }
    }

    #[test]
    fn a08_long_text_is_cut() {
        let long = "a".repeat(6000);
        let s = clean_selection(&long).unwrap();
        assert_eq!(s.text().chars().count(), MAX_TEXT_CHARS);
        assert!(matches!(s, Selection::Translate(_)));
        // 多个词:按词截断时不留尾随空格
        let words = "word ".repeat(2000);
        let s = clean_selection(&words).unwrap();
        assert!(s.text().chars().count() <= MAX_TEXT_CHARS && !s.text().ends_with(' '));
    }

    #[test]
    fn a10_translation_threshold() {
        assert!(!needs_translation("went"));
        assert!(!needs_translation("give up"));
        assert!(!needs_translation("look forward to"));
        assert!(needs_translation("the quick brown fox"));
        assert!(needs_translation("这是一句没有空格但是很长很长很长很长很长很长的中文句子"));
        assert!(!needs_translation("苹果"));
        assert!(!needs_translation("state-of-the-art"));
        assert!(needs_translation(&"a".repeat(25)));
        assert!(!needs_translation(&"a".repeat(24)));
        assert_eq!(clean_selection("give\nup"), Some(Selection::Lookup("give up".into())));
        assert_eq!(clean_selection("don’t"), Some(Selection::Lookup("don't".into())));
    }
}
