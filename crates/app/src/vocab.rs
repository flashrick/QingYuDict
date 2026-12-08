//! 生词本(第 9 阶段):多个生词本、当前生词本、加入 / 移除、导出。
//!
//! 第 10 阶段起存在数据库里(words_db.rs)。第 9 阶段的文件(`vocab\books.toml` 和每本一个
//! 追加写的 `vocab\<编号>.txt`)只在迁移时读,读取和解析的函数留在这里。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::history::WordList;
use crate::wordlog::{self, LoadError, Raw, VOCAB_HEADER};
use crate::words_db::{Cmd, Db, Snapshot};

pub const DEFAULT_NAME: &str = "默认生词本";

/// 生词本的版本号:内存里的生词本每变一次加一(建出来、加词、删词、建本、改名、删本、换当前)。
/// 浏览器扩展接口据此知道要不要重新取一份(第 15 阶段 D14)。全进程只有一份 `Vocab`,所以放全局。
pub static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn bump() {
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// 现在的版本号
pub fn rev() -> u64 {
    REV.load(std::sync::atomic::Ordering::Relaxed)
}
pub const MAX_NAME_CHARS: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookMeta {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub created: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BooksFile {
    pub current: u64,
    pub next_id: u64,
    #[serde(default, rename = "book")]
    pub books: Vec<BookMeta>,
}

impl BooksFile {
    pub fn first_run() -> Self {
        Self { current: 1, next_id: 2, books: vec![BookMeta { id: 1, name: DEFAULT_NAME.into(), created: wordlog::now_ms() }] }
    }

    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map(Some).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(wordlog::io_text(&e)),
        }
    }

    /// 读回来之后的改正(A-20):没有生词本时补默认的;`current` 不存在时改为第一本。
    /// 返回改正的说明。
    pub fn normalize(&mut self) -> Option<String> {
        if self.books.is_empty() {
            *self = Self::first_run();
            return Some("生词本列表是空的,已建一个默认生词本".into());
        }
        let max = self.books.iter().map(|b| b.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        if !self.books.iter().any(|b| b.id == self.current) {
            let old = self.current;
            self.current = self.books[0].id;
            return Some(format!("当前生词本(编号 {old})不存在,改为「{}」", self.books[0].name));
        }
        None
    }
}

/// 名称的规则(A-17)。`except` 是改名时的自己。通过时返回去掉首尾空白的名称。
pub fn validate_name<'a>(name: &str, existing: impl IntoIterator<Item = (u64, &'a str)>, except: Option<u64>) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("名称不能为空");
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err("名称不能超过 30 个字");
    }
    if name.chars().any(char::is_control) {
        return Err("名称里不能有换行或制表符");
    }
    let lower = name.to_lowercase();
    if existing.into_iter().any(|(id, n)| Some(id) != except && n.to_lowercase() == lower) {
        return Err("已有同名的生词本");
    }
    Ok(name.to_string())
}

/// 按顺序重放(A-19)。返回列表和格式不对的行数。
pub fn replay(lines: &[String]) -> (WordList, usize) {
    let mut list = WordList::default();
    let mut bad = 0;
    for l in lines {
        let parsed = l.split_once('\t').and_then(|(op, rest)| Some((op, wordlog::split_stamped(rest)?)));
        match parsed {
            Some(("+", (ms, w))) => {
                list.insert_new(w, ms);
            }
            Some(("-", (_, w))) => {
                list.remove(w);
            }
            _ => bad += 1,
        }
    }
    (list, bad)
}

/// 导出的内容(A-22):每行一个词,最新加入的在前,CRLF
pub fn export_text(list: &WordList) -> String {
    list.iter().map(|e| format!("{}\r\n", e.word)).collect()
}

/// 星标收藏哪个词(A-21):`word` 是当前查询的词,`lemma` 是第一个有结果的本地词典
/// 经词形还原查到时的原形。翻译页没有星标(调用方不调用)。
pub fn star_word(word: &str, lemma: Option<&str>) -> Option<String> {
    let w = crate::history::clean_word(word)?;
    Some(match lemma.and_then(crate::history::clean_word) {
        Some(l) => l,
        None => w,
    })
}

pub struct Book {
    pub meta: BookMeta,
    pub words: WordList,
}

/// 第 9 阶段的文件读出来的结果(第 10 阶段只给迁移用)
pub struct Loaded {
    pub file: Result<Option<BooksFile>, String>,
    pub books: Vec<(BookMeta, Result<Raw, LoadError>)>,
}

/// 读第 9 阶段的 `books.toml` 和各本的文件(迁移用)
pub fn load(dir: &Path) -> Loaded {
    let file = BooksFile::load(&dir.join("books.toml"));
    let metas = match &file {
        Ok(Some(f)) => f.books.clone(),
        _ => Vec::new(),
    };
    let books = metas.into_iter().map(|m| {
        let raw = book_path(dir, m.id);
        let r = if raw.is_dir() { Err(LoadError::Io("文件的位置被同名文件夹占着".into())) } else { wordlog::read(&raw, VOCAB_HEADER) };
        (m, r)
    }).collect();
    Loaded { file, books }
}

pub fn book_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id}.txt"))
}

/// 生词本的错误:调试接口据此回 400 / 404 / 409
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VocabError {
    Bad(String),
    NoSuchBook(u64),
    Refused(String),
}

/// 全部生词本(第 10 阶段起存在数据库里,见 words_db.rs;这里是界面用的内存里的一份)
pub struct Vocab {
    pub loaded: bool,
    pub books: Vec<Book>,
    pub current: u64,
    next_id: u64,
    /// 改动发给数据库线程;数据库打不开、测试时为 `None`(只在内存里改)
    db: Option<Db>,
}

impl Vocab {
    /// 还在读取的状态:只有一本默认生词本,不能用
    pub fn loading() -> Self {
        let mut v = Self::from_snapshot(&Snapshot::first_run(wordlog::now_ms()), None);
        v.loaded = false;
        v
    }

    /// 数据库读完之后建出来
    pub fn from_snapshot(s: &Snapshot, db: Option<Db>) -> Self {
        let books = s
            .books
            .iter()
            .map(|(meta, words)| {
                let mut list = WordList::default();
                for (w, at) in words {
                    list.insert_new(w, *at);
                }
                Book { meta: meta.clone(), words: list }
            })
            .collect();
        bump();
        Self { loaded: true, books, current: s.current, next_id: s.next_id, db }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(db) = &self.db {
            db.send(cmd);
        }
    }

    fn index(&self, id: u64) -> Result<usize, VocabError> {
        self.books.iter().position(|b| b.meta.id == id).ok_or(VocabError::NoSuchBook(id))
    }

    pub fn current_book(&self) -> Option<&Book> {
        self.books.iter().find(|b| b.meta.id == self.current)
    }

    /// 当前生词本能不能用(读完了)
    pub fn usable(&self) -> bool {
        self.loaded && self.current_book().is_some()
    }

    pub fn contains(&self, word: &str) -> bool {
        self.current_book().is_some_and(|b| b.words.contains(word))
    }

    pub fn names(&self) -> Vec<(u64, &str)> {
        self.books.iter().map(|b| (b.meta.id, b.meta.name.as_str())).collect()
    }

    /// 第一个不重名的"生词本 N"(D4)
    pub fn suggested_name(&self) -> String {
        (2..).map(|n| format!("生词本 {n}")).find(|n| validate_name(n, self.names(), None).is_ok()).unwrap_or_default()
    }

    pub fn create(&mut self, name: &str) -> Result<u64, VocabError> {
        let name = validate_name(name, self.names(), None).map_err(|e| VocabError::Bad(e.into()))?;
        let id = self.next_id;
        self.next_id += 1;
        let meta = BookMeta { id, name, created: wordlog::now_ms() };
        self.send(Cmd::BookCreate { meta: meta.clone(), pos: self.books.len() });
        self.books.push(Book { meta, words: WordList::default() });
        bump();
        Ok(id)
    }

    pub fn rename(&mut self, id: u64, name: &str) -> Result<(), VocabError> {
        let i = self.index(id)?;
        let name = validate_name(name, self.names(), Some(id)).map_err(|e| VocabError::Bad(e.into()))?;
        self.send(Cmd::BookRename { id, name: name.clone() });
        self.books[i].meta.name = name;
        bump();
        Ok(())
    }

    pub fn can_delete(&self) -> bool {
        self.books.len() > 1
    }

    /// 删除(A-18):删除当前生词本后当前生词本变为列表里的第一本;只剩一本时不能删。
    pub fn delete(&mut self, id: u64) -> Result<(), VocabError> {
        let i = self.index(id)?;
        if !self.can_delete() {
            return Err(VocabError::Refused("只剩一个生词本,不能删除".into()));
        }
        self.books.remove(i);
        self.send(Cmd::BookDelete { id });
        if self.current == id {
            self.current = self.books[0].meta.id;
            self.send(Cmd::SetCurrent(self.current));
        }
        bump();
        Ok(())
    }

    pub fn set_current(&mut self, id: u64) -> Result<(), VocabError> {
        self.index(id)?;
        if self.current != id {
            self.current = id;
            self.send(Cmd::SetCurrent(id));
            bump();
        }
        Ok(())
    }

    fn check_loaded(&self) -> Result<(), VocabError> {
        if !self.loaded {
            return Err(VocabError::Refused("生词本还在读取".into()));
        }
        Ok(())
    }

    /// 把词加入(`on`)或移出某一本。返回是否有变化。
    pub fn set_word(&mut self, id: u64, word: &str, on: bool) -> Result<bool, VocabError> {
        let i = self.index(id)?;
        self.check_loaded()?;
        let now = wordlog::now_ms();
        let b = &mut self.books[i];
        let changed = if on { b.words.insert_new(word, now) } else { b.words.remove(word) };
        if changed {
            bump();
            self.send(if on {
                Cmd::VocabAdd { book: id, word: word.to_string(), at_ms: now }
            } else {
                Cmd::VocabRemove { book: id, keys: vec![crate::history::key_of(word)] }
            });
        }
        Ok(changed)
    }

    pub fn set_current_word(&mut self, word: &str, on: bool) -> Result<bool, VocabError> {
        self.set_word(self.current, word, on)
    }

    /// 一次删掉很多词(生词本页的批量删除,一个事务)。`keys` 是小写的键。返回删掉的个数。
    pub fn remove_many(&mut self, id: u64, keys: &std::collections::HashSet<String>) -> Result<usize, VocabError> {
        let i = self.index(id)?;
        self.check_loaded()?;
        let removed = self.books[i].words.remove_keys(keys);
        if removed > 0 {
            bump();
            self.send(Cmd::VocabRemove { book: id, keys: keys.iter().cloned().collect() });
        }
        Ok(removed)
    }

    pub fn export(&self, id: u64) -> Result<String, VocabError> {
        let i = self.index(id)?;
        Ok(export_text(&self.books[i].words))
    }

    pub fn book(&self, id: u64) -> Option<&Book> {
        self.books.iter().find(|b| b.meta.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Vocab {
        Vocab::from_snapshot(&Snapshot::first_run(0), None)
    }

    /// A-17:名称
    #[test]
    fn a17_names() {
        let names = [(1, "默认生词本"), (2, "考研")];
        assert_eq!(validate_name(" 新本 ", names, None), Ok("新本".into()));
        assert_eq!(validate_name("  ", names, None), Err("名称不能为空"));
        assert_eq!(validate_name(&"字".repeat(31), names, None), Err("名称不能超过 30 个字"));
        assert!(validate_name(&"字".repeat(30), names, None).is_ok());
        assert_eq!(validate_name("a\nb", names, None), Err("名称里不能有换行或制表符"));
        assert_eq!(validate_name("a\tb", names, None), Err("名称里不能有换行或制表符"));
        assert_eq!(validate_name(" 考研 ", names, None), Err("已有同名的生词本"));
        assert_eq!(validate_name("考研", names, Some(2)), Ok("考研".into()), "改名时与自己同名不算");
        let en = [(1, "GRE")];
        assert_eq!(validate_name("gre", en, None), Err("已有同名的生词本"));
    }

    /// A-18:列表操作
    #[test]
    fn a18_book_list() {
        let mut v = mem();
        assert_eq!(v.names(), [(1, DEFAULT_NAME)]);
        assert_eq!(v.current, 1);
        assert_eq!(v.delete(1), Err(VocabError::Refused("只剩一个生词本,不能删除".into())));
        assert_eq!(v.create("考研"), Ok(2));
        assert_eq!(v.create("GRE"), Ok(3));
        assert_eq!(v.suggested_name(), "生词本 2");
        v.set_current(3).unwrap();
        v.delete(3).unwrap();
        assert_eq!(v.current, 1, "删除当前的之后是第一本");
        assert_eq!(v.create("托福"), Ok(4), "编号不复用");
        v.set_current(4).unwrap();
        v.delete(1).unwrap();
        assert_eq!(v.current, 4);
        assert_eq!(v.names(), [(2, "考研"), (4, "托福")]);
        assert_eq!(v.set_current(9), Err(VocabError::NoSuchBook(9)));
        v.rename(2, "考研词汇").unwrap();
        assert_eq!(v.rename(2, "托福"), Err(VocabError::Bad("已有同名的生词本".into())));
    }

    /// A-19:重放
    #[test]
    fn a19_replay() {
        let lines: Vec<String> = ["+\t1\tapple", "+\t2\tApple", "+\t3\tgo", "-\t4\tAPPLE", "+\t5\tapple", "oops", "*\t1\tx"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (l, bad) = replay(&lines);
        assert_eq!(bad, 2);
        let got: Vec<_> = l.iter().map(|e| (e.word.as_str(), e.at_ms)).collect();
        assert_eq!(got, [("apple", 5), ("go", 3)]);
    }

    /// A-20:books.toml 读写与改正
    #[test]
    fn a20_books_file() {
        let dir = std::env::temp_dir().join(format!("qy-vocab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("books.toml");
        let mut f = BooksFile::first_run();
        f.books.push(BookMeta { id: 3, name: "考研".into(), created: 5 });
        f.next_id = 4;
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, toml::to_string(&f).unwrap()).unwrap();
        assert_eq!(BooksFile::load(&p), Ok(Some(f.clone())));
        std::fs::write(&p, "[[book").unwrap();
        assert!(BooksFile::load(&p).is_err());
        let mut g = f.clone();
        g.current = 9;
        assert!(g.normalize().is_some());
        assert_eq!(g.current, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A-21:星标收藏哪个词
    #[test]
    fn a21_star_word() {
        assert_eq!(star_word("went", Some("go")), Some("go".into()));
        assert_eq!(star_word("  apple ", None), Some("apple".into()));
        assert_eq!(star_word(&"a".repeat(101), None), None);
        assert_eq!(star_word("", None), None);
    }

    /// A-22:导出
    #[test]
    fn a22_export() {
        let mut v = mem();
        for w in ["apple", "cargo", "zebra"] {
            assert_eq!(v.set_current_word(w, true), Ok(true));
        }
        assert_eq!(v.set_current_word("Apple", true), Ok(false));
        assert_eq!(v.export(1).unwrap(), "zebra\r\ncargo\r\napple\r\n");
        assert!(v.contains("ZEBRA"));
        assert_eq!(v.set_current_word("CARGO", false), Ok(true));
        assert_eq!(v.export(1).unwrap(), "zebra\r\napple\r\n");
        v.create("空").unwrap();
        assert_eq!(v.export(2).unwrap(), "");
        let keys = ["zebra".to_string(), "nope".to_string()].into_iter().collect();
        assert_eq!(v.remove_many(1, &keys), Ok(1));
        assert_eq!(v.export(1).unwrap(), "apple\r\n");
        assert!(Vocab::loading().set_current_word("x", true).is_err(), "读完之前不能改");
    }
}
