//! 查词历史、查询次数、生词本的数据库(第 10 阶段 D6):配置目录下的 `words.db`(SQLite)。
//!
//! 界面仍用内存里的列表(R-06),这里只负责保存:启动时在数据库线程上打开、迁移旧的 TXT、整份读出;
//! 之后界面发来的每个改动是一条命令,在同一个线程上按顺序执行,连续到达的合成一个事务。
//! 写失败时命令留着,下一次写入时一起补上(A-30)。数据库打不开时本次只在内存里,不改动文件(R-09)。
//!
//! 第 11 阶段(架构文档 12.4、12.8):版本 2 加了同步用的列和表;每个改动经 `sync::store::apply_local`
//! 执行(连接过 Dropbox 时同时记成操作)。同步引擎的读写也在这个线程上按顺序执行;别人的操作改变了
//! 可见的数据时重新读出,连同"执行到第几条命令"发给界面,界面重做之后的命令。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;

use crate::history::{WordList, key_of};
use crate::sentences::{Sentence, key_of as sentence_key};
use crate::vocab::{BookMeta, BooksFile, DEFAULT_NAME};
use crate::wordlog::{self, HISTORY_HEADER, LoadError};

pub const FILE: &str = "words.db";
/// 程序认识的数据库版本(`PRAGMA user_version`)
pub const VERSION: i32 = 2;

const SCHEMA: &str = "
CREATE TABLE meta    (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE history (key TEXT PRIMARY KEY, word TEXT NOT NULL, at_ms INTEGER NOT NULL);
CREATE INDEX history_at ON history(at_ms);
CREATE TABLE counts  (key TEXT PRIMARY KEY, n INTEGER NOT NULL, last_ms INTEGER NOT NULL);
CREATE TABLE books   (id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_ms INTEGER NOT NULL, pos INTEGER NOT NULL);
CREATE TABLE vocab   (book INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
                      key TEXT NOT NULL, word TEXT NOT NULL, added_ms INTEGER NOT NULL,
                      PRIMARY KEY (book, key));
";

/// 整份读出来的内容。列表都是从旧到新。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub history: Vec<(String, i64)>,
    /// 键(小写)→ (次数, 最近一次计数的时间)
    pub counts: HashMap<String, (u32, i64)>,
    pub books: Vec<(BookMeta, Vec<(String, i64)>)>,
    pub current: u64,
    pub next_id: u64,
    /// 收藏的句子
    pub sentences: Vec<Sentence>,
}

impl Snapshot {
    /// 数据库打不开时:只有一本默认生词本
    pub fn first_run(now: i64) -> Self {
        Self {
            books: vec![(BookMeta { id: 1, name: DEFAULT_NAME.into(), created: now }, Vec::new())],
            current: 1,
            next_id: 2,
            ..Default::default()
        }
    }

    pub fn history_list(&self) -> WordList {
        let mut l = WordList::default();
        for (w, at) in &self.history {
            l.put_front(w, *at);
        }
        l
    }
}

/// 迁移的结果(状态的 `words_db.migration`)
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Migration {
    /// 这次启动做了迁移并提交了
    pub done: bool,
    pub history: usize,
    pub books: usize,
    pub words: usize,
    pub bad_lines: usize,
    /// 没有迁移的文件和原因
    pub skipped: Vec<String>,
    pub backup_dir: Option<String>,
    pub error: Option<String>,
}

/// 测试用的出错开关(A-27)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FailAt {
    #[default]
    Never,
    /// 写入迁移数据的中途
    MigrationWrite,
    /// 移动旧文件
    MigrationMove,
}

/// 打开数据库。不是数据库、被文件夹占着、版本比程序新时返回错误,并且不改动这个文件(A-29)。
pub fn open(path: &Path) -> Result<Connection, String> {
    if path.is_dir() {
        return Err("文件的位置被同名文件夹占着".into());
    }
    let existed = path.exists();
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)
        .map_err(|e| e.to_string())?;
    // 先只读地看一眼:不是数据库时这里就报错,文件没有被写过
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let tables: i64 =
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version > VERSION {
        return Err(format!("数据库的版本({version})比程序认识的({VERSION})新"));
    }
    if version == 0 && tables > 0 {
        return Err("不是轻语的数据库".into());
    }
    let _ = existed;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    if version < VERSION {
        // 全新:建 v1 的表再升级;v1:升到 v2。都在一个事务里
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if version == 0 {
            tx.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        }
        sync::store::upgrade_v2(&tx).map_err(|e| format!("升级数据库失败:{e}"))?;
        tx.execute_batch(&format!("PRAGMA user_version = {VERSION};")).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    sync::store::init_sentences(&conn).map_err(|e| e.to_string())?;
    Ok(conn)
}

fn meta_get(conn: &Connection, k: &str) -> rusqlite::Result<Option<String>> {
    match conn.query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0)) {
        Ok(v) => Ok(Some(v)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e),
    }
}

fn meta_set(conn: &Connection, k: &str, v: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", [k, v])?;
    Ok(())
}

/// 第 9 阶段的文件读出来的内容(迁移用)
struct OldData {
    history: Option<(WordList, HashMap<String, u32>)>,
    vocab: Option<(BooksFile, Vec<(BookMeta, WordList)>)>,
    /// 迁移成功后要移走的文件(相对配置目录)
    files: Vec<PathBuf>,
    bad_lines: usize,
    skipped: Vec<String>,
}

fn read_old(config: &Path) -> OldData {
    let mut d = OldData { history: None, vocab: None, files: Vec::new(), bad_lines: 0, skipped: Vec::new() };
    let hist = config.join("history.txt");
    if hist.is_file() {
        match wordlog::read(&hist, HISTORY_HEADER) {
            Ok(raw) => {
                let (list, bad) = crate::history::from_lines(&raw.lines);
                // 次数 = 这个词在文件里的行数(R-08)
                let mut counts: HashMap<String, u32> = HashMap::new();
                for l in &raw.lines {
                    if let Some((_, w)) = wordlog::split_stamped(l) {
                        *counts.entry(key_of(w)).or_default() += 1;
                    }
                }
                d.bad_lines += raw.bad_lines + bad;
                d.history = Some((list, counts));
                d.files.push("history.txt".into());
            }
            Err(LoadError::Version(_)) => d.skipped.push("history.txt:文件的版本不认识".into()),
            Err(LoadError::Io(e)) => d.skipped.push(format!("history.txt:{e}")),
        }
    }
    let vdir = config.join("vocab");
    if vdir.join("books.toml").is_file() {
        let loaded = crate::vocab::load(&vdir);
        match loaded.file {
            Ok(Some(mut f)) => {
                let _ = f.normalize();
                d.files.push(PathBuf::from("vocab").join("books.toml"));
                let mut books = Vec::new();
                for meta in &f.books {
                    let mut words = WordList::default();
                    let file = crate::vocab::book_path(Path::new("vocab"), meta.id);
                    match loaded.books.iter().find(|(m, _)| m.id == meta.id).map(|(_, r)| r) {
                        Some(Ok(raw)) => {
                            let (w, bad) = crate::vocab::replay(&raw.lines);
                            d.bad_lines += raw.bad_lines + bad;
                            words = w;
                            if config.join(&file).is_file() {
                                d.files.push(file);
                            }
                        }
                        Some(Err(LoadError::Version(_))) => {
                            d.skipped.push(format!("{}:文件的版本不认识", file.display()))
                        }
                        Some(Err(LoadError::Io(e))) => d.skipped.push(format!("{}:{e}", file.display())),
                        None => {}
                    }
                    books.push((meta.clone(), words));
                }
                d.vocab = Some((f, books));
            }
            Ok(None) => {}
            Err(e) => d.skipped.push(format!("vocab\\books.toml:格式错误({e})")),
        }
    }
    d
}

/// 迁移(A-26 ~ A-28)。已迁移过的不再读 TXT。
pub fn migrate(conn: &mut Connection, config: &Path, today: &str, fail: FailAt) -> Migration {
    let mut m = Migration::default();
    match meta_get(conn, "migrated_at") {
        Ok(Some(_)) => return m,
        Ok(None) => {}
        Err(e) => {
            m.error = Some(e.to_string());
            return m;
        }
    }
    let old = read_old(config);
    m.bad_lines = old.bad_lines;
    m.skipped = old.skipped.clone();
    let now = wordlog::now_ms();
    let r = (|| -> rusqlite::Result<()> {
        let tx = conn.transaction()?;
        // 上次失败留下的东西清掉,从头导入
        tx.execute_batch("DELETE FROM vocab; DELETE FROM books; DELETE FROM history; DELETE FROM counts; DELETE FROM meta;")?;
        if let Some((list, counts)) = &old.history {
            let mut ins = tx.prepare("INSERT INTO history (key, word, at_ms) VALUES (?1, ?2, ?3)")?;
            for (i, e) in list.iter_oldest_first().enumerate() {
                if fail == FailAt::MigrationWrite && i == list.len() / 2 {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                ins.execute(params![key_of(&e.word), e.word, e.at_ms])?;
            }
            let mut ins = tx.prepare("INSERT INTO counts (key, n, last_ms) VALUES (?1, ?2, ?3)")?;
            for e in list.iter() {
                let k = key_of(&e.word);
                ins.execute(params![k, counts.get(&k).copied().unwrap_or(1), e.at_ms])?;
            }
            m.history = list.len();
        }
        let (current, next_id) = match &old.vocab {
            Some((f, books)) => {
                let mut ins_b = tx.prepare("INSERT INTO books (id, name, created_ms, pos) VALUES (?1, ?2, ?3, ?4)")?;
                let mut ins_w = tx.prepare("INSERT INTO vocab (book, key, word, added_ms) VALUES (?1, ?2, ?3, ?4)")?;
                for (pos, (meta, words)) in books.iter().enumerate() {
                    ins_b.execute(params![meta.id as i64, meta.name, meta.created, pos as i64])?;
                    for e in words.iter_oldest_first() {
                        ins_w.execute(params![meta.id as i64, key_of(&e.word), e.word, e.at_ms])?;
                        m.words += 1;
                    }
                }
                m.books = books.len();
                (f.current, f.next_id)
            }
            None => {
                tx.execute("INSERT INTO books (id, name, created_ms, pos) VALUES (1, ?1, ?2, 0)", params![DEFAULT_NAME, now])?;
                (1, 2)
            }
        };
        meta_set(&tx, "current_book", &current.to_string())?;
        meta_set(&tx, "next_id", &next_id.to_string())?;
        meta_set(&tx, "migrated_at", &now.to_string())?;
        meta_set(&tx, "migrated_from", if old.files.is_empty() { "none" } else { "txt" })?;
        tx.commit()
    })();
    if let Err(e) = r {
        m.error = Some(format!("迁移失败:{e}"));
        m.history = 0;
        m.books = 0;
        m.words = 0;
        return m;
    }
    m.done = !old.files.is_empty();
    if old.files.is_empty() {
        return m;
    }
    // 提交之后才移动旧文件(A-27)
    let backup = free_dir(config, &format!("backup-txt-{today}"));
    m.backup_dir = Some(backup.display().to_string());
    let moved = (|| -> std::io::Result<()> {
        if fail == FailAt::MigrationMove {
            return Err(std::io::Error::other("测试用的出错开关"));
        }
        for f in &old.files {
            let to = backup.join(f);
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::rename(config.join(f), &to)?;
        }
        Ok(())
    })();
    if let Err(e) = moved {
        m.error = Some(format!("旧文件没有移走:{}", wordlog::io_text(&e)));
    }
    // 生词本文件夹空了就删掉(还有没迁移的文件时留着)
    let _ = std::fs::remove_dir(config.join("vocab"));
    m
}

/// `backup-txt-20261120`,已存在时 `-2`、`-3`……
fn free_dir(config: &Path, base: &str) -> PathBuf {
    let first = config.join(base);
    if !first.exists() {
        return first;
    }
    (2..).map(|n| config.join(format!("{base}-{n}"))).find(|p| !p.exists()).expect("总能找到")
}

/// 整份读出
pub fn load(conn: &Connection) -> rusqlite::Result<Snapshot> {
    let mut s = Snapshot::default();
    let mut q = conn.prepare("SELECT word, at_ms FROM history ORDER BY at_ms, rowid")?;
    s.history = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut q = conn.prepare("SELECT key, n, last_ms FROM counts")?;
    s.counts = q
        .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)? as u32, r.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?;
    let mut q = conn.prepare("SELECT id, name, created_ms FROM books WHERE deleted_st IS NULL ORDER BY pos, id")?;
    let metas: Vec<BookMeta> = q
        .query_map([], |r| Ok(BookMeta { id: r.get::<_, i64>(0)? as u64, name: r.get(1)?, created: r.get(2)? }))?
        .collect::<rusqlite::Result<_>>()?;
    let mut q = conn.prepare("SELECT word, added_ms FROM vocab WHERE book = ?1 ORDER BY added_ms, rowid")?;
    for meta in metas {
        let words = q.query_map([meta.id as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        s.books.push((meta, words));
    }
    let num = |k: &str, d: u64| -> rusqlite::Result<u64> { Ok(meta_get(conn, k)?.and_then(|v| v.parse().ok()).unwrap_or(d)) };
    s.current = num("current_book", 1)?;
    // 别的电脑建的生词本编号从 1 << 32 起,不算进本机的 next_id
    let max = s.books.iter().map(|b| b.0.id).filter(|id| *id < sync::store::REMOTE_ID_BASE).max().unwrap_or(0);
    s.next_id = num("next_id", max + 1)?.max(max + 1);
    if s.books.is_empty() {
        // 不应该出现;出现时补一本默认的(和第 9 阶段 A-20 相同)
        let now = wordlog::now_ms();
        conn.execute("INSERT INTO books (id, name, created_ms, pos) VALUES (?1, ?2, ?3, 0)", params![s.next_id as i64, DEFAULT_NAME, now])?;
        s.books.push((BookMeta { id: s.next_id, name: DEFAULT_NAME.into(), created: now }, Vec::new()));
        s.current = s.next_id;
        s.next_id += 1;
    }
    if !s.books.iter().any(|b| b.0.id == s.current) {
        s.current = s.books[0].0.id;
    }
    let mut q = conn.prepare("SELECT text, translation, added_ms FROM sentences ORDER BY added_ms, rowid")?;
    s.sentences = q
        .query_map([], |r| Ok(Sentence { text: r.get(0)?, translation: r.get(1)?, at_ms: r.get(2)? }))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(s)
}

/// 一个改动
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// 记入历史(已有的更新写法和时间)
    HistoryPut { word: String, at_ms: i64 },
    /// 次数加一(60 秒规则由界面判断,这里只管加)
    CountBump { key: String, at_ms: i64 },
    /// 清空历史和次数(R-04)
    HistoryClear,
    BookCreate { meta: BookMeta, pos: usize },
    BookRename { id: u64, name: String },
    BookDelete { id: u64 },
    SetCurrent(u64),
    VocabAdd { book: u64, word: String, at_ms: i64 },
    /// 从一本里删掉这些词(键,小写);一次删很多也是一个事务(A-30)
    VocabRemove { book: u64, keys: Vec<String> },
    /// 收藏、取消收藏一句
    SentenceAdd(Sentence),
    SentenceRemove { key: String },
}

impl Cmd {
    fn local(&self) -> sync::store::Local {
        use sync::store::Local;
        match self.clone() {
            Cmd::HistoryPut { word, at_ms } => Local::HistoryPut { word, at_ms },
            Cmd::CountBump { key, at_ms } => Local::CountBump { key, at_ms },
            Cmd::HistoryClear => Local::HistoryClear,
            Cmd::BookCreate { meta, pos } => Local::BookCreate { id: meta.id, name: meta.name, created: meta.created, pos },
            Cmd::BookRename { id, name } => Local::BookRename { id, name },
            Cmd::BookDelete { id } => Local::BookDelete { id },
            Cmd::SetCurrent(id) => Local::SetCurrent(id),
            Cmd::VocabAdd { book, word, at_ms } => Local::VocabAdd { book, word, at_ms },
            Cmd::VocabRemove { book, keys } => Local::VocabRemove { book, keys },
            Cmd::SentenceAdd(s) => Local::SentenceAdd { text: s.text, translation: s.translation, at_ms: s.at_ms },
            Cmd::SentenceRemove { key } => Local::SentenceRemove { key },
        }
    }
}

/// 执行一个改动;返回是否记了同步的操作
fn apply(conn: &Connection, cmd: &Cmd) -> rusqlite::Result<bool> {
    sync::store::apply_local(conn, &cmd.local(), wordlog::now_ms())
}

/// 换上重新读出的数据后,在内存里重做还没执行的本机命令(12.4)。它们随后由数据库线程执行,
/// 印记比刚应用的都新,结果正好与这里重做的一致。
pub fn replay_pending(s: &mut Snapshot, cmds: &[Cmd]) {
    for c in cmds {
        match c {
            Cmd::HistoryPut { word, at_ms } => {
                let k = key_of(word);
                s.history.retain(|(w, _)| key_of(w) != k);
                s.history.push((word.clone(), *at_ms));
            }
            Cmd::CountBump { key, at_ms } => {
                let e = s.counts.entry(key.clone()).or_insert((0, *at_ms));
                e.0 += 1;
                e.1 = *at_ms;
            }
            Cmd::HistoryClear => {
                s.history.clear();
                s.counts.clear();
            }
            Cmd::BookCreate { meta, pos } => {
                if !s.books.iter().any(|b| b.0.id == meta.id) {
                    let at = (*pos).min(s.books.len());
                    s.books.insert(at, (meta.clone(), Vec::new()));
                }
                s.next_id = s.next_id.max(meta.id + 1);
            }
            Cmd::BookRename { id, name } => {
                if let Some(b) = s.books.iter_mut().find(|b| b.0.id == *id) {
                    b.0.name = name.clone();
                }
            }
            Cmd::BookDelete { id } => {
                if s.books.len() > 1 {
                    s.books.retain(|b| b.0.id != *id);
                }
            }
            Cmd::SetCurrent(id) => s.current = *id,
            Cmd::VocabAdd { book, word, at_ms } => {
                if let Some(b) = s.books.iter_mut().find(|b| b.0.id == *book) {
                    let k = key_of(word);
                    if !b.1.iter().any(|(w, _)| key_of(w) == k) {
                        b.1.push((word.clone(), *at_ms));
                    }
                }
            }
            Cmd::VocabRemove { book, keys } => {
                if let Some(b) = s.books.iter_mut().find(|b| b.0.id == *book) {
                    let keys: std::collections::HashSet<&String> = keys.iter().collect();
                    b.1.retain(|(w, _)| !keys.contains(&key_of(w)));
                }
            }
            // 重新读出只在连接后发生,那时后写的替换已有的
            Cmd::SentenceAdd(x) => {
                let k = sentence_key(&x.text);
                s.sentences.retain(|y| sentence_key(&y.text) != k);
                s.sentences.push(x.clone());
            }
            Cmd::SentenceRemove { key } => s.sentences.retain(|x| sentence_key(&x.text) != *key),
        }
    }
    if !s.books.iter().any(|b| b.0.id == s.current)
        && let Some(b) = s.books.first()
    {
        s.current = b.0.id;
    }
}

/// 写入的情况(状态的 `words_db`)
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// 数据库打开了(打不开时本次只在内存里)
    pub writable: bool,
    pub last_write_error: Option<String>,
    /// 还没写进去的命令
    pub pending: usize,
    pub writes: u64,
    /// 最近一次提交的耗时
    pub write_ms: Option<f64>,
}

/// 测试用:让写入失败(调试选项 `db_fail_writes`;W-33 在主机上做不了只读文件时用)
static FAIL_WRITES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_fail_writes(on: bool) {
    FAIL_WRITES.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn fail_writes() -> bool {
    FAIL_WRITES.load(std::sync::atomic::Ordering::Relaxed)
}

/// 启动后读出来的东西
pub struct Loaded {
    pub snapshot: Snapshot,
    pub migration: Migration,
    pub load_error: Option<String>,
    pub load_ms: f64,
}

/// 同步引擎要在数据库线程上做的事(一个事务);数据库没打开时得到 `None`
type SyncJob = Box<dyn FnOnce(Option<&mut Connection>) + Send>;

/// 记下操作后通知同步引擎
type Hook = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

enum Msg {
    /// 编号、命令
    Cmd(u64, Cmd),
    Sync(SyncJob),
    /// 别人的操作改变了这些数据:重新读出
    Reload(sync::store::Changed),
    /// 正常退出:写完、合并 WAL、关掉连接,然后回话
    Close(std::sync::mpsc::Sender<()>),
}

/// 重新读出的内容(12.4"数据库线程和界面的配合")
pub struct Reloaded {
    pub snapshot: Snapshot,
    pub changed: sync::store::Changed,
    /// 编号不大于它的本机命令都已执行;界面换上列表后重做编号更大的
    pub upto: u64,
}

/// 打开时核对本机标识用(12.12)
#[derive(Debug, Clone, Default)]
pub struct SyncInit {
    pub fingerprint: String,
    /// 标识不同时换用的设备编号
    pub spare_device: String,
}

/// 数据库线程的把手
#[derive(Clone)]
pub struct Db {
    tx: std::sync::mpsc::Sender<Msg>,
    status: Arc<Mutex<Status>>,
    next: Arc<AtomicU64>,
    /// 发出了、还没执行的命令
    queue: Arc<Mutex<VecDeque<(u64, Cmd)>>>,
    hook: Hook,
}

/// 线程上的写入状态
struct Writer {
    conn: Option<Connection>,
    path: PathBuf,
    writable: bool,
    need_reopen: bool,
    pending: Vec<(u64, Cmd)>,
    /// 已执行到的编号
    executed: u64,
    st: Arc<Mutex<Status>>,
    queue: Arc<Mutex<VecDeque<(u64, Cmd)>>>,
    hook: Hook,
    changed: async_channel::Sender<()>,
}

impl Writer {
    fn done_upto(&mut self, upto: u64) {
        self.executed = self.executed.max(upto);
        let e = self.executed;
        if let Ok(mut q) = self.queue.lock() {
            q.retain(|(n, _)| *n > e);
        }
    }

    /// 把攒着的命令写成一个事务
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let last = self.pending.last().map(|p| p.0).unwrap_or(0);
        if !self.writable {
            self.pending.clear();
            self.done_upto(last);
            return;
        }
        // 上次失败(如文件只读)之后重新打开连接再试
        if self.need_reopen {
            self.conn = open(&self.path).ok().or(self.conn.take());
        }
        let t = Instant::now();
        let r = match self.conn.as_mut() {
            _ if fail_writes() => Err("测试用的出错开关".to_string()),
            Some(c) => write_all(c, &self.pending).map_err(|e| e.to_string()),
            None => Err("数据库没有打开".into()),
        };
        let recorded = matches!(r, Ok(true));
        {
            let mut s = self.st.lock().unwrap();
            match r {
                Ok(_) => {
                    s.writes += 1;
                    s.write_ms = Some(t.elapsed().as_secs_f64() * 1000.);
                    s.last_write_error = None;
                    self.need_reopen = false;
                }
                Err(e) => {
                    s.last_write_error = Some(e);
                    self.need_reopen = true;
                }
            }
        }
        if !self.need_reopen {
            self.pending.clear();
            self.done_upto(last);
        }
        self.st.lock().unwrap().pending = self.pending.len();
        let _ = self.changed.try_send(());
        if recorded {
            let h = self.hook.lock().ok().and_then(|h| h.clone());
            if let Some(h) = h {
                h();
            }
        }
    }
}

/// 启动数据库线程:打开、迁移、读出(`loaded` 收到结果),然后按顺序执行命令。
/// `changed`:每次提交(成功或失败)之后通知界面刷新状态栏;`reloaded`:别人的操作改变了数据之后重新读出的内容。
pub fn start(
    config: PathBuf,
    today: String,
    fail: FailAt,
    init: SyncInit,
    loaded: async_channel::Sender<Loaded>,
    changed: async_channel::Sender<()>,
    reloaded: async_channel::Sender<Reloaded>,
) -> Db {
    let file = config.join(FILE);
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    let status = Arc::new(Mutex::new(Status::default()));
    let queue: Arc<Mutex<VecDeque<(u64, Cmd)>>> = Arc::default();
    let hook: Hook = Arc::default();
    let st = status.clone();
    let (q2, h2) = (queue.clone(), hook.clone());
    let path = file.clone();
    std::thread::Builder::new()
        .name("qy-words-db".into())
        .spawn(move || {
            let t = Instant::now();
            let conn = match open(&path) {
                Ok(mut c) => {
                    let m = migrate(&mut c, &config, &today, fail);
                    if !init.fingerprint.is_empty() {
                        let _ = sync::store::check_fingerprint(&c, &init.fingerprint, &init.spare_device);
                    }
                    let _ = adopt_sentences(&c);
                    match load(&c) {
                        Ok(s) => {
                            st.lock().unwrap().writable = true;
                            let _ = loaded.send_blocking(Loaded {
                                snapshot: s,
                                migration: m,
                                load_error: None,
                                load_ms: t.elapsed().as_secs_f64() * 1000.,
                            });
                            Some(c)
                        }
                        Err(e) => {
                            let _ = loaded.send_blocking(Loaded {
                                snapshot: Snapshot::first_run(wordlog::now_ms()),
                                migration: m,
                                load_error: Some(e.to_string()),
                                load_ms: t.elapsed().as_secs_f64() * 1000.,
                            });
                            None
                        }
                    }
                }
                Err(e) => {
                    let _ = loaded.send_blocking(Loaded {
                        snapshot: Snapshot::first_run(wordlog::now_ms()),
                        migration: Migration::default(),
                        load_error: Some(e),
                        load_ms: t.elapsed().as_secs_f64() * 1000.,
                    });
                    None
                }
            };
            let mut w = Writer {
                writable: conn.is_some(),
                conn,
                path,
                need_reopen: false,
                pending: Vec::new(),
                executed: 0,
                st,
                queue: q2,
                hook: h2,
                changed,
            };
            while let Ok(first) = rx.recv() {
                let mut batch = vec![first];
                // 连续到达的命令合成一个事务
                while let Ok(m) = rx.try_recv() {
                    batch.push(m);
                }
                let mut close = None;
                for m in batch {
                    match m {
                        Msg::Cmd(n, c) => w.pending.push((n, c)),
                        Msg::Sync(job) => {
                            // 先执行之前到达的本机命令:顺序与到达的顺序一致
                            w.flush();
                            job(w.conn.as_mut().filter(|_| w.writable));
                        }
                        Msg::Reload(ch) => {
                            w.flush();
                            if let Some(c) = &w.conn
                                && let Ok(snapshot) = load(c)
                            {
                                let _ = reloaded.try_send(Reloaded { snapshot, changed: ch, upto: w.executed });
                            }
                        }
                        Msg::Close(done) => close = Some(done),
                    }
                }
                w.flush();
                if let Some(done) = close {
                    // 关掉连接:最后一个连接关闭时 SQLite 合并 WAL 并删掉 -wal、-shm(W-34)
                    if let Some(c) = w.conn.take() {
                        let _ = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                        let _ = c.close();
                    }
                    let _ = done.send(());
                    break;
                }
            }
        })
        .expect("启动数据库线程");
    Db { tx, status, next: Arc::new(AtomicU64::new(0)), queue, hook }
}

/// 句子能同步之前收藏的,补记成操作(见 `sync::store::adopt_sentences`)
fn adopt_sentences(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    sync::store::adopt_sentences(&tx, wordlog::now_ms())?;
    tx.commit()
}

fn write_all(conn: &mut Connection, cmds: &[(u64, Cmd)]) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    let mut recorded = false;
    for (_, c) in cmds {
        recorded |= apply(&tx, c)?;
    }
    tx.commit()?;
    Ok(recorded)
}

impl Db {
    pub fn send(&self, cmd: Cmd) {
        if let Ok(mut s) = self.status.lock() {
            s.pending += 1;
        }
        let n = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut q) = self.queue.lock() {
            q.push_back((n, cmd.clone()));
        }
        let _ = self.tx.send(Msg::Cmd(n, cmd));
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// 编号大于 `upto`、还没执行的命令(界面换上重新读出的列表后重做它们)
    pub fn unexecuted_after(&self, upto: u64) -> Vec<Cmd> {
        self.queue.lock().map(|q| q.iter().filter(|(n, _)| *n > upto).map(|(_, c)| c.clone()).collect()).unwrap_or_default()
    }

    /// 记下同步的操作之后调用(通知同步引擎)
    pub fn set_sync_hook(&self, f: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut h) = self.hook.lock() {
            *h = f;
        }
    }

    /// 在数据库线程上执行(一个事务),等结果。同步线程用
    pub fn run_sync<R, F>(&self, f: F) -> Result<R, String>
    where
        R: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<R> + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let job: SyncJob = Box::new(move |c| {
            let r = match c {
                _ if fail_writes() => Err("测试用的出错开关".to_string()),
                Some(c) => (|| {
                    let t = c.transaction()?;
                    let r = f(&t)?;
                    t.commit()?;
                    Ok(r)
                })()
                .map_err(|e: rusqlite::Error| e.to_string()),
                None => Err("数据库没有打开".to_string()),
            };
            let _ = tx.send(r);
        });
        self.tx.send(Msg::Sync(job)).map_err(|_| "数据库线程已退出".to_string())?;
        rx.recv().map_err(|_| "数据库线程已退出".to_string())?
    }

    /// 别人的操作改变了可见的数据:让数据库线程重新读出,发给界面
    pub fn reload(&self, changed: sync::store::Changed) {
        let _ = self.tx.send(Msg::Reload(changed));
    }

    /// 正常退出时调用:把没写的写完、合并 WAL。最多等 `timeout`。
    pub fn close(&self, timeout: std::time::Duration) {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.tx.send(Msg::Close(tx)).is_ok() {
            let _ = rx.recv_timeout(timeout);
        }
    }
}

/// 本地日期 `20261120`(备份文件夹的名字)
pub fn local_date(now_ms: i64, offset_ms: i64) -> String {
    let days = (now_ms + offset_ms).div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}")
}

/// 1970-01-01 起的天数 → 年月日(Howard Hinnant 的算法)
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn num(cmds: Vec<Cmd>) -> Vec<(u64, Cmd)> {
        cmds.into_iter().enumerate().map(|(i, c)| (i as u64 + 1, c)).collect()
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qy-wordsdb-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_old(dir: &Path) {
        let mut hist = format!("{HISTORY_HEADER}\n");
        for (i, w) in ["apple", "went", "Apple", "oops-no-tab", "go", "apple"].iter().enumerate() {
            if w.contains("no-tab") {
                hist.push_str("garbage\n");
            } else {
                hist.push_str(&format!("{}\t{w}\n", 1000 + i));
            }
        }
        fs::write(dir.join("history.txt"), hist).unwrap();
        let v = dir.join("vocab");
        fs::create_dir_all(&v).unwrap();
        fs::write(
            v.join("books.toml"),
            "current = 2\nnext_id = 3\n[[book]]\nid = 1\nname = \"默认生词本\"\ncreated = 5\n[[book]]\nid = 2\nname = \"考研\"\ncreated = 6\n",
        )
        .unwrap();
        let h = wordlog::VOCAB_HEADER;
        fs::write(v.join("1.txt"), format!("{h}\n+\t10\tgo\n+\t11\tserendipity\n-\t12\tgo\n")).unwrap();
        fs::write(v.join("2.txt"), format!("{h}\n+\t20\tabandon\n")).unwrap();
    }

    /// A-25:全新时建表、版本 1、一本默认生词本、WAL
    #[test]
    fn a25_fresh() {
        let dir = temp("fresh");
        let mut c = open(&dir.join(FILE)).unwrap();
        let v: i32 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 2);
        let mode: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");
        let m = migrate(&mut c, &dir, "20261120", FailAt::Never);
        assert!(!m.done && m.error.is_none());
        let s = load(&c).unwrap();
        assert_eq!(s.books.len(), 1);
        assert_eq!((s.books[0].0.id, s.books[0].0.name.as_str(), s.current), (1, DEFAULT_NAME, 1));
        assert!(!dir.join("backup-txt-20261120").exists());
        // 已经有标记:再迁移什么都不做
        assert_eq!(migrate(&mut c, &dir, "20261120", FailAt::Never), Migration::default());
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-26:迁移的内容与第 9 阶段读出的相同;次数是行数;坏行计数;旧文件移到备份
    #[test]
    fn a26_migrate() {
        let dir = temp("migrate");
        write_old(&dir);
        let hist_bytes = fs::read(dir.join("history.txt")).unwrap();
        let stage9 = crate::vocab::load(&dir.join("vocab"));
        let stage9_books: Vec<(u64, Vec<String>)> = stage9
            .books
            .iter()
            .map(|(m, r)| (m.id, crate::vocab::replay(&r.as_ref().unwrap().lines).0.iter().map(|e| e.word.clone()).collect()))
            .collect();
        let mut c = open(&dir.join(FILE)).unwrap();
        let m = migrate(&mut c, &dir, "20261120", FailAt::Never);
        assert!(m.done, "{m:?}");
        assert_eq!((m.history, m.books, m.words, m.bad_lines), (3, 2, 2, 1));
        let s = load(&c).unwrap();
        let hist: Vec<&str> = s.history.iter().map(|h| h.0.as_str()).collect();
        assert_eq!(hist, ["went", "go", "apple"], "从旧到新;同一个词取最后一次");
        assert_eq!(s.counts["apple"].0, 3);
        assert_eq!(s.counts["went"].0, 1);
        assert_eq!(s.current, 2);
        assert_eq!(s.next_id, 3);
        let books: Vec<(u64, Vec<String>)> =
            s.books.iter().map(|(m, w)| (m.id, w.iter().rev().map(|x| x.0.clone()).collect())).collect();
        assert_eq!(books, stage9_books);
        assert_eq!(s.books[1].0.name, "考研");
        let backup = dir.join("backup-txt-20261120");
        assert_eq!(m.backup_dir.as_deref(), Some(backup.display().to_string().as_str()));
        assert_eq!(fs::read(backup.join("history.txt")).unwrap(), hist_bytes);
        assert!(backup.join("vocab").join("2.txt").is_file());
        assert!(!dir.join("history.txt").exists() && !dir.join("vocab").exists());
        // 重启后不再迁移
        drop(c);
        let mut c = open(&dir.join(FILE)).unwrap();
        assert!(!migrate(&mut c, &dir, "20261121", FailAt::Never).done);
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-27:中途失败不留下任何东西,旧文件不动;移动失败时文件留在原处、标记已写
    #[test]
    fn a27_migration_is_atomic() {
        let dir = temp("atomic");
        write_old(&dir);
        let mut c = open(&dir.join(FILE)).unwrap();
        let m = migrate(&mut c, &dir, "20261120", FailAt::MigrationWrite);
        assert!(!m.done && m.error.is_some());
        let rows: i64 = c.query_row("SELECT (SELECT count(*) FROM history) + (SELECT count(*) FROM books) + (SELECT count(*) FROM meta)", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        assert!(dir.join("history.txt").is_file() && dir.join("vocab").join("books.toml").is_file());
        // 下次重新迁移;这次移动失败
        let m = migrate(&mut c, &dir, "20261120", FailAt::MigrationMove);
        assert!(m.done && m.error.as_deref().is_some_and(|e| e.starts_with("旧文件没有移走")), "{m:?}");
        assert!(dir.join("history.txt").is_file());
        assert!(!migrate(&mut c, &dir, "20261120", FailAt::Never).done, "有标记,不会再导入");
        // 备份文件夹重名时加 -2
        fs::create_dir_all(dir.join("backup-txt-20261120")).unwrap();
        assert_eq!(free_dir(&dir, "backup-txt-20261120"), dir.join("backup-txt-20261120-2"));
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-28:版本不认识的文件不迁移、不移动;books.toml 坏了生词本整个不迁移
    #[test]
    fn a28_special_cases() {
        let dir = temp("special");
        write_old(&dir);
        fs::write(dir.join("vocab").join("1.txt"), "# QingYuDict vocab 9\n+\t1\tx\n").unwrap();
        let mut c = open(&dir.join(FILE)).unwrap();
        let m = migrate(&mut c, &dir, "20261120", FailAt::Never);
        assert!(m.done);
        assert_eq!(m.skipped.len(), 1, "{m:?}");
        assert!(m.skipped[0].contains("1.txt"));
        assert!(dir.join("vocab").join("1.txt").is_file(), "没迁移的文件留在原处");
        drop(c);
        let _ = fs::remove_dir_all(&dir);

        let dir = temp("badtoml");
        write_old(&dir);
        fs::write(dir.join("vocab").join("books.toml"), "current = [").unwrap();
        let mut c = open(&dir.join(FILE)).unwrap();
        let m = migrate(&mut c, &dir, "20261120", FailAt::Never);
        assert!(m.done && m.history == 3 && m.books == 0, "{m:?}");
        assert!(dir.join("vocab").join("books.toml").is_file() && !dir.join("history.txt").exists());
        assert_eq!(load(&c).unwrap().books.len(), 1, "只有默认生词本");
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-29:打不开的情况都不改动文件
    #[test]
    fn a29_unopenable() {
        let dir = temp("bad");
        let p = dir.join(FILE);
        let junk: Vec<u8> = (0..100u8).collect();
        fs::write(&p, &junk).unwrap();
        assert!(open(&p).is_err());
        assert_eq!(fs::read(&p).unwrap(), junk);
        fs::remove_file(&p).unwrap();
        fs::create_dir_all(&p).unwrap();
        assert!(open(&p).unwrap_err().contains("文件夹"));
        fs::remove_dir(&p).unwrap();
        {
            let c = Connection::open(&p).unwrap();
            c.execute_batch("PRAGMA user_version = 9;").unwrap();
        }
        let before = fs::read(&p).unwrap();
        assert!(open(&p).unwrap_err().contains("新"));
        assert_eq!(fs::read(&p).unwrap(), before);
        let _ = fs::remove_dir_all(dir);
    }

    /// A-30:命令、批量删除、清空历史连次数
    #[test]
    fn a30_commands() {
        let dir = temp("cmds");
        let mut c = open(&dir.join(FILE)).unwrap();
        migrate(&mut c, &dir, "20261120", FailAt::Never);
        let mut cmds = vec![
            Cmd::HistoryPut { word: "Apple".into(), at_ms: 1 },
            Cmd::HistoryPut { word: "apple".into(), at_ms: 2 },
            Cmd::CountBump { key: "apple".into(), at_ms: 2 },
            Cmd::CountBump { key: "apple".into(), at_ms: 90_000 },
            Cmd::BookCreate { meta: BookMeta { id: 2, name: "b".into(), created: 3 }, pos: 1 },
            Cmd::SetCurrent(2),
        ];
        for i in 0..1000 {
            cmds.push(Cmd::VocabAdd { book: 2, word: format!("w{i}"), at_ms: i });
        }
        write_all(&mut c, &num(cmds)).unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.history, [("apple".to_string(), 2)]);
        assert_eq!(s.counts["apple"], (2, 90_000));
        assert_eq!((s.current, s.next_id, s.books[1].1.len()), (2, 3, 1000));
        let keys: Vec<String> = (0..1000).map(|i| format!("w{i}")).collect();
        let t = Instant::now();
        write_all(&mut c, &num(vec![Cmd::VocabRemove { book: 2, keys }])).unwrap();
        assert!(t.elapsed().as_millis() < 2000);
        write_all(&mut c, &num(vec![Cmd::HistoryClear, Cmd::BookRename { id: 2, name: "c".into() }])).unwrap();
        let s = load(&c).unwrap();
        assert!(s.history.is_empty() && s.counts.is_empty() && s.books[1].1.is_empty());
        assert_eq!(s.books[1].0.name, "c");
        write_all(&mut c, &num(vec![Cmd::BookDelete { id: 2 }, Cmd::SetCurrent(1)])).unwrap();
        assert_eq!(load(&c).unwrap().books.len(), 1);
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// 线程:读出、写入、失败后补写、关闭后没有 -wal
    #[test]
    fn thread_retries_and_closes() {
        let dir = temp("thread");
        let (ltx, lrx) = async_channel::unbounded();
        let (ctx, crx) = async_channel::unbounded();
        let (rtx, _rrx) = async_channel::unbounded();
        let db = start(dir.clone(), "20261120".into(), FailAt::Never, SyncInit::default(), ltx, ctx, rtx);
        let l = lrx.recv_blocking().unwrap();
        assert!(l.load_error.is_none());
        set_fail_writes(true);
        db.send(Cmd::HistoryPut { word: "a".into(), at_ms: 1 });
        crx.recv_blocking().unwrap();
        let s = db.status();
        assert!(s.last_write_error.is_some() && s.pending == 1, "{s:?}");
        set_fail_writes(false);
        db.send(Cmd::HistoryPut { word: "b".into(), at_ms: 2 });
        crx.recv_blocking().unwrap();
        let s = db.status();
        assert!(s.last_write_error.is_none() && s.pending == 0, "{s:?}");
        db.close(std::time::Duration::from_secs(5));
        let c = Connection::open(dir.join(FILE)).unwrap();
        assert_eq!(load(&c).unwrap().history.len(), 2, "失败的那条补上了");
        drop(c);
        assert!(!dir.join("words.db-wal").exists() || fs::metadata(dir.join("words.db-wal")).unwrap().len() == 0);
        let _ = fs::remove_dir_all(dir);
    }

    /// 重新读出后重做未执行的命令,与直接执行的结果相同
    #[test]
    fn replay_matches_db() {
        let dir = temp("replay");
        let mut c = open(&dir.join(FILE)).unwrap();
        migrate(&mut c, &dir, "20261120", FailAt::Never);
        write_all(&mut c, &num(vec![Cmd::VocabAdd { book: 1, word: "a".into(), at_ms: 1 }, Cmd::HistoryPut { word: "x".into(), at_ms: 1 }])).unwrap();
        let mut snap = load(&c).unwrap();
        let later = vec![
            Cmd::HistoryPut { word: "y".into(), at_ms: 2 },
            Cmd::HistoryPut { word: "X".into(), at_ms: 3 },
            Cmd::CountBump { key: "x".into(), at_ms: 3 },
            Cmd::BookCreate { meta: BookMeta { id: 2, name: "b".into(), created: 4 }, pos: 1 },
            Cmd::VocabAdd { book: 2, word: "w".into(), at_ms: 5 },
            Cmd::VocabRemove { book: 1, keys: vec!["a".into()] },
            Cmd::SetCurrent(2),
            Cmd::SentenceAdd(Sentence { text: "How are you?".into(), translation: "你好吗?".into(), at_ms: 6 }),
            Cmd::SentenceAdd(Sentence { text: "See you.".into(), translation: "再见。".into(), at_ms: 7 }),
            Cmd::SentenceRemove { key: "how are you?".into() },
        ];
        replay_pending(&mut snap, &later);
        write_all(&mut c, &num(later)).unwrap();
        assert_eq!(snap, load(&c).unwrap());
        drop(c);
        let _ = fs::remove_dir_all(dir);
    }

    /// 收藏的句子:存取、重复的不覆盖;原来没有这张表的数据库打开时补上,版本号不变
    #[test]
    fn sentences_saved() {
        let dir = temp("sentences");
        let p = dir.join(FILE);
        let mut c = open(&p).unwrap();
        migrate(&mut c, &dir, "20261226", FailAt::Never);
        c.execute_batch("DROP TABLE sentences; DROP TABLE sentences_gone;").unwrap();
        drop(c);
        let mut c = open(&p).unwrap();
        assert_eq!(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0)).unwrap(), VERSION);
        let s = |text: &str, translation: &str, at_ms| Sentence { text: text.into(), translation: translation.into(), at_ms };
        let recorded = write_all(
            &mut c,
            &num(vec![
                Cmd::SentenceAdd(s("How are you?", "你好吗?", 1)),
                Cmd::SentenceAdd(s("See you later.", "回头见。", 2)),
                Cmd::SentenceAdd(s("how are  you?", "别的译文", 3)),
            ]),
        )
        .unwrap();
        assert!(!recorded, "没连接过,不记同步的操作");
        assert_eq!(load(&c).unwrap().sentences, [s("How are you?", "你好吗?", 1), s("See you later.", "回头见。", 2)]);
        write_all(&mut c, &num(vec![Cmd::SentenceRemove { key: crate::sentences::key_of("How are you?") }])).unwrap();
        drop(c);
        assert_eq!(load(&open(&p).unwrap()).unwrap().sentences, [s("See you later.", "回头见。", 2)]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(local_date(1_795_132_800_000, 0), "20261120");
        assert_eq!(local_date(1_795_132_800_000 - 1, 13 * 3_600_000), "20261120");
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }
}
