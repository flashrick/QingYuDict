//! 操作:种类、JSON 编解码、校验(架构文档 12.6)。
//!
//! 日志里一行一条:`{"s":12,"h":117741977600000000,"op":"history_put","w":"Apple","at":...,"e":0}`。

use serde::{Deserialize, Serialize};

/// 写法最多几个字符(与 `app::history::MAX_WORD_CHARS` 相同)
pub const MAX_WORD_CHARS: usize = 100;
/// 生词本名称最多几个字(与 `app::vocab::MAX_NAME_CHARS` 相同)
pub const MAX_NAME_CHARS: usize = 30;
/// `vocab_remove` 一条最多几个键
pub const MAX_REMOVE_KEYS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    HistoryPut { w: String, at: i64, e: u64 },
    /// 本设备的次数加 `n`
    CountBump { k: String, at: i64, e: u64, n: u64 },
    HistoryClear { e: u64 },
    BookCreate { b: String, name: String, created: i64 },
    BookRename { b: String, name: String },
    BookMove { b: String, ord: String },
    BookDelete { b: String },
    VocabAdd { b: String, w: String, at: i64 },
    VocabRemove { b: String, k: Vec<String> },
}

impl Op {
    /// 引用的生词本
    pub fn book(&self) -> Option<&str> {
        match self {
            Op::BookCreate { b, .. }
            | Op::BookRename { b, .. }
            | Op::BookMove { b, .. }
            | Op::BookDelete { b }
            | Op::VocabAdd { b, .. }
            | Op::VocabRemove { b, .. } => Some(b),
            _ => None,
        }
    }

    /// 各台电脑用同一套校验:不合规的跳过,跳过的结果也一致
    pub fn valid(&self) -> bool {
        let word = |w: &str| !w.is_empty() && w.trim() == w && w.chars().count() <= MAX_WORD_CHARS;
        let name = |n: &str| {
            !n.is_empty() && n.trim() == n && n.chars().count() <= MAX_NAME_CHARS && !n.chars().any(char::is_control)
        };
        let book = |b: &str| !b.is_empty() && b.len() <= 200;
        match self {
            Op::HistoryPut { w, .. } => word(w),
            Op::CountBump { k, n, .. } => word(k) && *k == k.to_lowercase() && *n > 0,
            Op::HistoryClear { .. } => true,
            Op::BookCreate { b, name: n, .. } | Op::BookRename { b, name: n } => book(b) && name(n),
            Op::BookMove { b, ord } => book(b) && ord.len() <= 64,
            Op::BookDelete { b } => book(b),
            Op::VocabAdd { b, w, .. } => book(b) && word(w),
            Op::VocabRemove { b, k } => {
                book(b) && !k.is_empty() && k.len() <= MAX_REMOVE_KEYS && k.iter().all(|k| word(k) && *k == k.to_lowercase())
            }
        }
    }
}

/// 日志里的一行
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// 本设备的序号,从 1 起、连续
    pub s: u64,
    /// HLC
    pub h: u64,
    #[serde(flatten)]
    pub op: Op,
}

/// 解析一行的结果
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Ok(Entry),
    /// 不是合法的 JSON 或不合规:跳过并计数
    Bad,
    /// 有 `s`、`h`,但 `op` 不认识(新版本才有的操作):停在这里,不跳过
    Unknown { s: u64, op: String },
}

pub fn parse_line(line: &str) -> Parsed {
    let v: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Parsed::Bad,
    };
    match serde_json::from_value::<Entry>(v.clone()) {
        Ok(e) if e.s > 0 && e.op.valid() => Parsed::Ok(e),
        Ok(_) => Parsed::Bad,
        Err(_) => {
            let s = v.get("s").and_then(|s| s.as_u64());
            let op = v.get("op").and_then(|o| o.as_str());
            match (s, op) {
                (Some(s), Some(op)) if s > 0 && !KNOWN.contains(&op) => Parsed::Unknown { s, op: op.to_string() },
                _ => Parsed::Bad,
            }
        }
    }
}

const KNOWN: [&str; 9] = [
    "history_put",
    "count_bump",
    "history_clear",
    "book_create",
    "book_rename",
    "book_move",
    "book_delete",
    "vocab_add",
    "vocab_remove",
];

pub fn to_line(e: &Entry) -> String {
    serde_json::to_string(e).expect("操作总能编码")
}

/// 去重用的键:不分大小写(与 `app::history::key_of` 相同)
pub fn key_of(word: &str) -> String {
    word.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let e = Entry { s: 12, h: 117_741_977_600_000_000, op: Op::HistoryPut { w: "Apple".into(), at: 1_796_600_000_000, e: 0 } };
        let line = to_line(&e);
        assert_eq!(line, r#"{"s":12,"h":117741977600000000,"op":"history_put","w":"Apple","at":1796600000000,"e":0}"#);
        assert_eq!(parse_line(&line), Parsed::Ok(e));
        let r = Entry { s: 20, h: 5, op: Op::VocabRemove { b: "n:默认生词本".into(), k: vec!["abandon".into(), "go".into()] } };
        assert_eq!(parse_line(&to_line(&r)), Parsed::Ok(r));
    }

    #[test]
    fn bad_and_unknown() {
        assert_eq!(parse_line("not json"), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"history_put","w":"","at":1,"e":0}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"history_put","w":" a","at":1,"e":0}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"count_bump","k":"Apple","at":1,"e":0,"n":1}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":0,"h":1,"op":"history_clear","e":1}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":3,"h":1,"op":"book_tag","b":"x"}"#), Parsed::Unknown { s: 3, op: "book_tag".into() });
        // 认识的 op 缺字段:坏行,不是新版本
        assert_eq!(parse_line(r#"{"s":3,"h":1,"op":"book_rename","b":"x"}"#), Parsed::Bad);
        let long: String = "a".repeat(101);
        assert_eq!(parse_line(&format!(r#"{{"s":1,"h":1,"op":"vocab_add","b":"x","w":"{long}","at":1}}"#)), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"book_create","b":"x","name":"a\tb","created":1}"#), Parsed::Bad);
    }
}
