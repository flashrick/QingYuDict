//! 收藏的句子:原文和收藏时的译文。存在 `words.db` 的 `sentences` 表里(见 words_db.rs),
//! 连接了 Dropbox 时和生词本一起同步(架构文档 12.6)。
//!
//! 取词框的翻译状态、翻译页的星标把句子加进来,收藏页(favorites_page.rs)列出来。

use std::collections::HashSet;

use crate::wordlog;
use crate::words_db::{Cmd, Db, Snapshot};

/// 汉字连着写、没有空格:这么多个字起算一句
const MIN_CJK_CHARS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    pub text: String,
    /// 收藏时的译文
    pub translation: String,
    pub at_ms: i64,
}

/// 去重用的键(各台电脑要一致,所以在 `sync` 里)
pub use sync::op::sentence_key as key_of;

/// 是不是句子(单个的词收到生词本,不收到这里):两个词起,或没有空格的几个汉字起
pub fn is_sentence(text: &str) -> bool {
    text.split_whitespace().nth(1).is_some()
        || (online::translate::has_cjk(text) && text.trim().chars().count() >= MIN_CJK_CHARS)
}

/// 界面用的内存里的一份;改动发给数据库线程
pub struct Sentences {
    pub loaded: bool,
    /// 从旧到新
    list: Vec<Sentence>,
    keys: HashSet<String>,
    db: Option<Db>,
}

impl Sentences {
    /// 数据库还没读完:不能用
    pub fn loading() -> Self {
        Self { loaded: false, list: Vec::new(), keys: HashSet::new(), db: None }
    }

    pub fn from_snapshot(s: &Snapshot, db: Option<Db>) -> Self {
        let keys = s.sentences.iter().map(|x| key_of(&x.text)).collect();
        Self { loaded: true, list: s.sentences.clone(), keys, db }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// 第 `i` 句(0 是最新收藏的)
    pub fn get(&self, i: usize) -> Option<&Sentence> {
        self.list.len().checked_sub(i + 1).map(|n| &self.list[n])
    }

    pub fn iter(&self) -> impl Iterator<Item = &Sentence> {
        self.list.iter().rev()
    }

    pub fn contains(&self, text: &str) -> bool {
        self.has_key(&key_of(text))
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    fn send(&self, cmd: Cmd) {
        if let Some(db) = &self.db {
            db.send(cmd);
        }
    }

    /// 收藏;已经有的不变。返回是否加了。
    pub fn add(&mut self, text: &str, translation: &str) -> bool {
        let (text, translation) = (text.trim(), translation.trim());
        if !self.loaded || text.is_empty() || translation.is_empty() || !self.keys.insert(key_of(text)) {
            return false;
        }
        let s = Sentence { text: text.to_string(), translation: translation.to_string(), at_ms: wordlog::now_ms() };
        self.send(Cmd::SentenceAdd(s.clone()));
        self.list.push(s);
        true
    }

    /// 取消收藏。返回是否有这一句。
    pub fn remove(&mut self, text: &str) -> bool {
        let key = key_of(text);
        if !self.loaded || !self.keys.remove(&key) {
            return false;
        }
        self.list.retain(|s| key_of(&s.text) != key);
        self.send(Cmd::SentenceRemove { key });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_sentence() {
        assert!(is_sentence("The quick brown fox jumps over the lazy dog."));
        assert!(is_sentence("Good morning."));
        assert!(is_sentence("今天天气很好"));
        for word in ["", "  ", "apple", " apple\n", "苹果", "pneumonoultramicroscopicsilicovolcanoconiosis"] {
            assert!(!is_sentence(word), "{word:?}");
        }
    }

    #[test]
    fn add_and_remove() {
        let mut s = Sentences::from_snapshot(&Snapshot::first_run(0), None);
        assert!(s.add(" How are you? ", "你好吗?"));
        assert!(!s.add("how  are\nyou?", "别的译文"), "空白、大小写不同算同一句");
        assert!(s.add("See you later.", "回头见。"));
        assert!(!s.add("No translation yet", " "), "没有译文的不收");
        let got: Vec<_> = s.iter().map(|x| (x.text.as_str(), x.translation.as_str())).collect();
        assert_eq!(got, [("See you later.", "回头见。"), ("How are you?", "你好吗?")], "新的在前,译文是收藏时的");
        assert_eq!(s.get(0).map(|x| x.text.as_str()), Some("See you later."));
        assert_eq!(s.get(2), None);
        assert!(s.contains("HOW ARE YOU?"));
        assert!(s.remove("how are you?") && !s.remove("how are you?"));
        assert_eq!(s.len(), 1);
        assert!(s.add("How are you?", "你好吗?"), "取消后可以再收藏");
        assert!(!Sentences::loading().add("a b", "x"), "读完之前不能改");
    }
}
