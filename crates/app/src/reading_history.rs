//! 阅读页的历史(第 16 阶段 D17):最近 [`CAP`] 篇文章存在缓存目录的 `reading\articles.json`
//! (正常模式在 `%LOCALAPPDATA%\QingYuDict`)。先写临时文件再改名;读不出(损坏、版本不对)就当是空的。
//! 不同步。
//!
//! 每个生词用来写过几篇文章(D25)另存在同一个文件夹的 `usage.json`([`Usage`]):历史只留 30 篇,
//! 次数要一直累计。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use online::article::Article;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 最多存多少篇
pub(crate) const CAP: usize = 30;
const VERSION: u32 = 1;

/// 一篇文章和写它时的设置
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Saved {
    /// 编号:写好时的毫秒时间戳(同一毫秒的往后挪)
    pub id: i64,
    pub article: Article,
    pub targets: Vec<String>,
    pub percent: u8,
    pub genre: String,
    pub length: u32,
    pub vocab: u32,
    pub with_zh: bool,
    pub topic: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Row {
    id: i64,
    /// [`Article::to_json`]
    article: Value,
    targets: Vec<String>,
    percent: u8,
    genre: String,
    length: u32,
    vocab: u32,
    #[serde(default)]
    with_zh: bool,
    #[serde(default)]
    topic: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    articles: Vec<Row>,
}

impl From<&Saved> for Row {
    fn from(s: &Saved) -> Self {
        Row {
            id: s.id,
            article: s.article.to_json(),
            targets: s.targets.clone(),
            percent: s.percent,
            genre: s.genre.clone(),
            length: s.length,
            vocab: s.vocab,
            with_zh: s.with_zh,
            topic: s.topic.clone(),
        }
    }
}

impl Row {
    fn into_saved(self) -> Option<Saved> {
        let article = online::article::parse_article(&self.article.to_string()).ok()?;
        Some(Saved {
            id: self.id,
            article,
            targets: self.targets,
            percent: self.percent,
            genre: self.genre,
            length: self.length,
            vocab: self.vocab,
            with_zh: self.with_zh,
            topic: self.topic,
        })
    }
}

/// 历史:最新的在前
#[derive(Debug, Default)]
pub(crate) struct History {
    path: Option<PathBuf>,
    pub items: Vec<Saved>,
}

impl History {
    pub fn default_path() -> PathBuf {
        settings::cache_dir().join("reading").join("articles.json")
    }

    /// 读出文件;没有或读不出时是空的
    pub fn load(path: &Path) -> Self {
        let items = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<File>(&s).ok())
            .filter(|f| f.version == VERSION)
            .map(|f| f.articles.into_iter().filter_map(Row::into_saved).take(CAP).collect())
            .unwrap_or_default();
        Self { path: Some(path.to_path_buf()), items }
    }

    /// 只在内存里(测试)
    #[cfg(test)]
    pub fn memory() -> Self {
        Self::default()
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let file = File { version: VERSION, articles: self.items.iter().map(Row::from).collect() };
        write_atomic(path, &serde_json::to_string(&file).map_err(|e| e.to_string())?)
    }

    /// 新的一篇放在最前,超过 [`CAP`] 时丢掉最旧的。返回它的编号
    pub fn add(&mut self, mut s: Saved) -> Result<i64, String> {
        if let Some(top) = self.items.first()
            && s.id <= top.id
        {
            s.id = top.id + 1;
        }
        let id = s.id;
        self.items.insert(0, s);
        self.items.truncate(CAP);
        self.save().map(|_| id)
    }

    /// 换掉某一篇的文章(换简单词之后),位置不变
    pub fn replace(&mut self, id: i64, article: Article) -> Result<(), String> {
        let Some(s) = self.items.iter_mut().find(|s| s.id == id) else {
            return Err("历史里没有这篇文章".into());
        };
        s.article = article;
        self.save()
    }

    pub fn get(&self, id: i64) -> Option<&Saved> {
        self.items.iter().find(|s| s.id == id)
    }
}

/// 原子写一个 JSON 文件(分析页的历史也用):先写 `.tmp` 再改名
pub(crate) fn write_atomic(path: &Path, json: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// 生词的使用记录:用来写过几篇文章、最近一次的时间(D25)。键是小写的词
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Use {
    pub count: u32,
    pub last_ms: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct UsageFile {
    version: u32,
    #[serde(default)]
    words: HashMap<String, Use>,
}

#[derive(Debug, Default)]
pub(crate) struct Usage {
    path: Option<PathBuf>,
    words: HashMap<String, Use>,
    /// 每改一次加 1:生词表据此知道要不要重排
    pub version: u64,
}

pub(crate) fn word_key(w: &str) -> String {
    w.trim().to_lowercase()
}

impl Usage {
    pub fn default_path() -> PathBuf {
        settings::cache_dir().join("reading").join("usage.json")
    }

    /// 读出文件;还没有这个文件时按历史里的文章算一遍(之前写的文章也算上)
    pub fn load(path: &Path, history: &History) -> Self {
        let file = std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<UsageFile>(&s).ok());
        let mut u = Self { path: Some(path.to_path_buf()), ..Default::default() };
        match file {
            Some(f) if f.version == VERSION => u.words = f.words,
            _ if !path.exists() => {
                for s in history.items.iter().rev() {
                    u.count(&s.targets, s.id);
                }
                if !u.words.is_empty() {
                    let _ = u.save();
                }
            }
            _ => {}
        }
        u
    }

    fn count(&mut self, targets: &[String], at_ms: i64) {
        let mut seen = std::collections::HashSet::new();
        for t in targets {
            let k = word_key(t);
            if k.is_empty() || !seen.insert(k.clone()) {
                continue;
            }
            let e = self.words.entry(k).or_default();
            e.count += 1;
            e.last_ms = e.last_ms.max(at_ms);
        }
        self.version += 1;
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let file = UsageFile { version: VERSION, words: self.words.clone() };
        write_atomic(path, &serde_json::to_string(&file).map_err(|e| e.to_string())?)
    }

    /// 写好一篇文章:每个目标词记一次
    pub fn add(&mut self, targets: &[String], at_ms: i64) -> Result<(), String> {
        self.count(targets, at_ms);
        self.save()
    }

    pub fn get(&self, word: &str) -> Use {
        self.words.get(&word_key(word)).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: i64, title: &str) -> Saved {
        Saved {
            id,
            article: Article { title: title.into(), paragraphs: vec!["Hello there.".into()], ..Default::default() },
            targets: vec!["serene".into()],
            percent: 2,
            genre: "news".into(),
            length: 300,
            vocab: 4000,
            with_zh: false,
            topic: String::new(),
        }
    }

    #[test]
    fn stage16_a12_history() {
        let dir = std::env::temp_dir().join(format!("qy-reading-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("reading").join("articles.json");
        let mut h = History::load(&path);
        assert!(h.items.is_empty());
        for i in 0..(CAP as i64 + 5) {
            h.add(saved(100, &format!("T{i}"))).unwrap();
        }
        assert_eq!(h.items.len(), CAP);
        assert_eq!(h.items[0].article.title, format!("T{}", CAP + 4), "最新的在前");
        assert_eq!(h.items[CAP - 1].article.title, "T5", "丢掉最旧的");
        // 同一毫秒的编号往后挪,不重复
        let ids: std::collections::HashSet<i64> = h.items.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), CAP);
        // 读回来相同;没有留下临时文件
        let back = History::load(&path);
        assert_eq!(back.items, h.items);
        assert!(!path.with_extension("json.tmp").exists());
        // 换文章
        let id = h.items[3].id;
        let mut a = h.items[3].article.clone();
        a.paragraphs = vec!["Simple.".into()];
        h.replace(id, a.clone()).unwrap();
        assert_eq!(History::load(&path).get(id).unwrap().article, a);
        assert!(h.replace(-1, a).is_err());
        // 坏文件当空
        std::fs::write(&path, "{oops").unwrap();
        assert!(History::load(&path).items.is_empty());
        std::fs::write(&path, r#"{"version":9,"articles":[]}"#).unwrap();
        assert!(History::load(&path).items.is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let mut m = History::memory();
        assert_eq!(m.add(saved(5, "x")).unwrap(), 5);
    }

    #[test]
    fn stage16_a15_usage() {
        let dir = std::env::temp_dir().join(format!("qy-reading-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("usage.json");
        // 第一次:按历史算(每篇每个词记一次,同一篇里重复的只算一次)
        let mut h = History::memory();
        let mut a = saved(10, "a");
        a.targets = vec!["Serene".into(), "abandon".into(), "serene".into()];
        h.add(a).unwrap();
        h.add(saved(20, "b")).unwrap();
        let mut u = Usage::load(&path, &h);
        assert_eq!(u.get("serene"), Use { count: 2, last_ms: 20 });
        assert_eq!(u.get("ABANDON").count, 1);
        assert_eq!(u.get("vivid"), Use::default());
        assert!(path.exists(), "算好就存下");
        // 之后累计,不再按历史算
        let v = u.version;
        u.add(&["vivid".into(), "serene".into()], 30).unwrap();
        assert!(u.version > v);
        let back = Usage::load(&path, &History::memory());
        assert_eq!(back.get("serene"), Use { count: 3, last_ms: 30 });
        assert_eq!(back.get("vivid").count, 1);
        // 坏文件:当空,不按历史重算(以免覆盖)
        std::fs::write(&path, "{oops").unwrap();
        assert_eq!(Usage::load(&path, &h).get("serene").count, 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
