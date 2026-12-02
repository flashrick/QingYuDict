//! 查询次数(第 10 阶段 R-01 ~ R-03,A-32 ~ A-35):每个词一个次数,不分生词本。
//!
//! 什么算一次查询由调用方决定:与查词历史的记入完全相同(`record_search` 里调用 [`Counts::bump`])。
//! 经词形还原查到时,结果到了之后原形再算一次(`bump` 原形)。同一个词 60 秒内只算一次。

use std::collections::HashMap;

use crate::history::key_of;

/// 同一个词多久之内只算一次
pub const WINDOW_MS: i64 = 60_000;

#[derive(Debug, Default)]
pub struct Counts {
    /// 键(小写)→ (次数, 最近一次计数的时间)
    map: HashMap<String, (u32, i64)>,
    pub loaded: bool,
    /// 数据库读完之前算的(键, 时间);读完后补进去
    early: Vec<(String, i64)>,
}

impl Counts {
    pub fn get(&self, word: &str) -> u32 {
        self.map.get(&key_of(word)).map_or(0, |c| c.0)
    }

    #[cfg(test)]
    pub fn last_ms(&self, word: &str) -> Option<i64> {
        self.map.get(&key_of(word)).map(|c| c.1)
    }

    pub fn get_key(&self, key: &str) -> Option<(u32, i64)> {
        self.map.get(key).copied()
    }

    /// 算一次(A-33):距上一次计数不到 60 秒不加。返回加了的键(要写进数据库)。
    pub fn bump(&mut self, word: &str, now: i64) -> Option<String> {
        let key = key_of(word);
        if let Some(&(_, last)) = self.map.get(&key)
            && now - last < WINDOW_MS
            && now >= last
        {
            return None;
        }
        let e = self.map.entry(key.clone()).or_insert((0, now));
        e.0 += 1;
        e.1 = now;
        if !self.loaded {
            self.early.push((key.clone(), now));
        }
        Some(key)
    }

    /// 清空历史时一起清零(R-04)
    pub fn clear(&mut self) {
        self.map.clear();
        self.early.clear();
    }

    /// 数据库读完:用读出来的,再补上读完之前算的
    pub fn set_loaded(&mut self, map: HashMap<String, (u32, i64)>) {
        let early = std::mem::take(&mut self.early);
        self.map = map;
        self.loaded = true;
        for (key, at) in early {
            let e = self.map.entry(key).or_insert((0, at));
            e.0 += 1;
            e.1 = e.1.max(at);
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// 顶部显示的文字(A-35):`star` 是星标会收藏的词,`query` 是查的词;次数小于 2 时不显示。
pub fn count_text(star: &str, query: &str, n: u32) -> Option<String> {
    if n < 2 {
        return None;
    }
    Some(if key_of(star) == key_of(query.trim()) { format!("查过 {n} 次") } else { format!("{star} 查过 {n} 次") })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-33:60 秒内只算一次;满 60 秒再加
    #[test]
    fn a33_sixty_seconds() {
        let mut c = Counts { loaded: true, ..Default::default() };
        assert_eq!(c.bump("Apple", 0), Some("apple".into()));
        assert_eq!(c.bump("apple", 30_000), None);
        assert_eq!(c.get("APPLE"), 1);
        assert_eq!(c.bump("apple", 59_999), None);
        assert_eq!(c.bump("apple", 60_000), Some("apple".into()));
        assert_eq!(c.get("apple"), 2);
        assert_eq!(c.last_ms("apple"), Some(60_000));
        // 时钟往回拨了:照常算
        assert!(c.bump("apple", 10).is_some());
        assert_eq!(c.get("nope"), 0);
    }

    /// A-34:查的词和原形各算一次,原形也受 60 秒约束;相同时只算一次(由调用方比较键,这里验证 bump 的结果)
    #[test]
    fn a34_lemma() {
        let mut c = Counts { loaded: true, ..Default::default() };
        assert!(c.bump("went", 0).is_some());
        assert!(c.bump("go", 0).is_some());
        assert!(c.bump("goes", 61_000).is_some());
        assert!(c.bump("go", 61_000).is_some());
        assert_eq!((c.get("went"), c.get("goes"), c.get("go")), (1, 1, 2));
        assert!(c.bump("goes", 62_000).is_none(), "原形之外的写法也受 60 秒约束");
    }

    /// 读完之前算的补进读出来的
    #[test]
    fn early_bumps_merge() {
        let mut c = Counts::default();
        c.bump("apple", 100);
        c.set_loaded([("apple".to_string(), (5, 50)), ("go".to_string(), (2, 10))].into_iter().collect());
        assert_eq!(c.get("apple"), 6);
        assert_eq!(c.last_ms("apple"), Some(100));
        assert_eq!(c.get("go"), 2);
        c.clear();
        assert_eq!(c.len(), 0);
    }

    /// A-35:顶部的文字
    #[test]
    fn a35_text() {
        assert_eq!(count_text("apple", "apple", 1), None);
        assert_eq!(count_text("apple", "Apple ", 2), Some("查过 2 次".into()));
        assert_eq!(count_text("go", "went", 3), Some("go 查过 3 次".into()));
        assert_eq!(count_text("go", "went", 0), None);
    }
}
