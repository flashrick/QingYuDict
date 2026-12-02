//! 查词历史(第 9 阶段):持久保存、数量不限、一个词只出现一次、最新的在前。
//!
//! 与 `nav.rs` 里只在内存的后退 / 前进记录是两回事(H-01)。
//! 文件格式见 wordlog.rs:`<毫秒>\t<词>`,同一个词出现多次时以最后一次为准。

use std::collections::HashSet;

/// 超过这个字符数的不记(H-08)
pub const MAX_WORD_CHARS: usize = 100;

/// 清理要记入的词(A-12):去首尾空白,连续空白(含制表符、换行)并成一个空格;
/// 空的、超过 100 个字符的返回 `None`。
pub fn clean_word(raw: &str) -> Option<String> {
    let word = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!word.is_empty() && word.chars().count() <= MAX_WORD_CHARS).then_some(word)
}

/// 去重用的键:不分大小写
pub fn key_of(word: &str) -> String {
    word.to_lowercase()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub word: String,
    pub at_ms: i64,
}

/// 词的列表:内部从旧到新存放,对外从新到旧编号(第 0 项是最新的)。
/// 记入一个已有的词时把它移到最前;常见的情况(新词)只是在末尾追加。
#[derive(Debug, Default, Clone)]
pub struct WordList {
    entries: Vec<Entry>,
    /// 与 `entries` 一一对应的去重键
    entry_keys: Vec<String>,
    keys: HashSet<String>,
}

impl WordList {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 第 `i` 项(0 是最新的)
    pub fn get(&self, i: usize) -> Option<&Entry> {
        let n = self.entries.len();
        (i < n).then(|| &self.entries[n - 1 - i])
    }

    pub fn contains(&self, word: &str) -> bool {
        self.keys.contains(&key_of(word))
    }

    fn position(&self, key: &str) -> Option<usize> {
        if !self.keys.contains(key) {
            return None;
        }
        // 最近的词通常在末尾附近
        self.entry_keys.iter().rposition(|k| k == key)
    }

    /// 放到最前(已有的移过来,写法和时间用这一次的)
    pub fn put_front(&mut self, word: &str, at_ms: i64) {
        let key = key_of(word);
        if let Some(i) = self.position(&key) {
            self.entries.remove(i);
            self.entry_keys.remove(i);
        } else {
            self.keys.insert(key.clone());
        }
        self.entries.push(Entry { word: word.to_string(), at_ms });
        self.entry_keys.push(key);
    }

    /// 没有时加到最前,已有时不变(生词本,V-09)。返回是否加了。
    pub fn insert_new(&mut self, word: &str, at_ms: i64) -> bool {
        let key = key_of(word);
        if !self.keys.insert(key.clone()) {
            return false;
        }
        self.entries.push(Entry { word: word.to_string(), at_ms });
        self.entry_keys.push(key);
        true
    }

    /// 移除(不分大小写)。返回是否有。
    pub fn remove(&mut self, word: &str) -> bool {
        let key = key_of(word);
        match self.position(&key) {
            Some(i) => {
                self.entries.remove(i);
                self.entry_keys.remove(i);
                self.keys.remove(&key);
                true
            }
            None => false,
        }
    }

    /// 一次删掉多个(键是小写的);整个列表只走一遍(批量删除 1 万个词也快,T-07)。返回删掉的个数。
    pub fn remove_keys(&mut self, keys: &HashSet<String>) -> usize {
        let before = self.entries.len();
        let mut i = 0;
        let entry_keys = &self.entry_keys;
        self.entries.retain(|_| {
            let keep = !keys.contains(&entry_keys[i]);
            i += 1;
            keep
        });
        self.entry_keys.retain(|k| !keys.contains(k));
        for k in keys {
            self.keys.remove(k);
        }
        before - self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.entry_keys.clear();
        self.keys.clear();
    }

    /// 从新到旧
    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().rev()
    }

    /// 从旧到新(写文件用)
    pub fn iter_oldest_first(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }
}

/// 从文件的各行建出列表(A-11)。返回列表和格式不对的行数。
pub fn from_lines(lines: &[String]) -> (WordList, usize) {
    let mut bad = 0;
    let parsed: Vec<(i64, &str, String)> = lines
        .iter()
        .filter_map(|l| match crate::wordlog::split_stamped(l) {
            Some((ms, word)) => Some((ms, word, key_of(word))),
            None => {
                bad += 1;
                None
            }
        })
        .collect();
    // 每个词只留最后一次出现的那一行,顺序也按那一行
    let mut last = std::collections::HashMap::with_capacity(parsed.len());
    for (i, (_, _, k)) in parsed.iter().enumerate() {
        last.insert(k.as_str(), i);
    }
    let mut list = WordList::default();
    for (i, (ms, word, key)) in parsed.iter().enumerate() {
        if last.get(key.as_str()) == Some(&i) {
            list.entries.push(Entry { word: word.to_string(), at_ms: *ms });
            list.entry_keys.push(key.clone());
            list.keys.insert(key.clone());
        }
    }
    (list, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-12:清理和去重
    #[test]
    fn a12_clean_and_dedupe() {
        assert_eq!(clean_word("  give \t up\n "), Some("give up".into()));
        assert_eq!(clean_word("   "), None);
        assert_eq!(clean_word(&"a".repeat(100)), Some("a".repeat(100)));
        assert_eq!(clean_word(&"a".repeat(101)), None);
        assert_eq!(clean_word(&"字".repeat(100)).map(|s| s.chars().count()), Some(100));

        let mut l = WordList::default();
        l.put_front("apple", 1);
        l.put_front("went", 2);
        l.put_front("Apple", 3);
        assert_eq!(l.len(), 2);
        assert_eq!(l.get(0), Some(&Entry { word: "Apple".into(), at_ms: 3 }), "移到最前、显示最近一次的写法");
        assert_eq!(l.get(1).unwrap().word, "went");
        assert!(l.contains("APPLE"));
        assert_eq!(l.get(2), None);
    }

    /// A-11:同一个词以最后一次为准;坏行计数
    #[test]
    fn a11_from_lines() {
        let lines: Vec<String> =
            ["1\tapple", "2\twent", "oops", "3\tApple", "x\ty"].iter().map(|s| s.to_string()).collect();
        let (l, bad) = from_lines(&lines);
        assert_eq!(bad, 2);
        let words: Vec<_> = l.iter().map(|e| (e.word.as_str(), e.at_ms)).collect();
        assert_eq!(words, [("Apple", 3), ("went", 2)]);
    }

    /// 生词本的加入和移除(V-09)
    #[test]
    fn insert_new_and_remove() {
        let mut l = WordList::default();
        assert!(l.insert_new("go", 1));
        assert!(!l.insert_new("Go", 2), "已有时不变");
        assert_eq!(l.get(0).unwrap(), &Entry { word: "go".into(), at_ms: 1 });
        assert!(l.remove("GO"));
        assert!(!l.remove("go"));
        assert!(l.is_empty());
        // 第 10 阶段:一次删掉多个
        for (i, w) in ["a", "B", "c", "d"].iter().enumerate() {
            l.insert_new(w, i as i64);
        }
        let keys = ["b", "d", "zz"].iter().map(|s| s.to_string()).collect();
        assert_eq!(l.remove_keys(&keys), 2);
        let left: Vec<_> = l.iter().map(|e| e.word.as_str()).collect();
        assert_eq!(left, ["c", "a"]);
        assert!(!l.contains("b") && l.contains("C"));
        l.put_front("b", 9);
        assert_eq!(l.get(0).unwrap().word, "b");
    }
}
