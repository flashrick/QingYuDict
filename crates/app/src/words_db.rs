//! 查词历史、查询次数、生词本的数据库(第 10 阶段 D6):配置目录下的 `words.db`(SQLite)。
//!
//! 界面仍用内存里的列表(R-06),这里只负责保存:启动时在数据库线程上打开、迁移旧的 TXT、整份读出;
//! 之后界面发来的每个改动是一条命令,在同一个线程上按顺序执行,连续到达的合成一个事务。
//! 写失败时命令留着,下一次写入时一起补上(A-30)。数据库打不开时本次只在内存里,不改动文件(R-09)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;

use crate::history::{WordList, key_of};
use crate::vocab::{BookMeta, BooksFile, DEFAULT_NAME};
use crate::wordlog::{self, HISTORY_HEADER, LoadError};

pub const FILE: &str = "words.db";
/// 程序认识的数据库版本(`PRAGMA user_version`)
pub const VERSION: i32 = 1;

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
    if version == 0 {
        conn.execute_batch(&format!("BEGIN; {SCHEMA} PRAGMA user_version = {VERSION}; COMMIT;"))
            .map_err(|e| e.to_string())?;
    }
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
    let mut q = conn.prepare("SELECT id, name, created_ms FROM books ORDER BY pos, id")?;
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
    let max = s.books.iter().map(|b| b.0.id).max().unwrap_or(0);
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
}

fn apply(conn: &Connection, cmd: &Cmd) -> rusqlite::Result<()> {
    match cmd {
        Cmd::HistoryPut { word, at_ms } => {
            conn.execute(
                "INSERT INTO history (key, word, at_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET word = excluded.word, at_ms = excluded.at_ms",
                params![key_of(word), word, at_ms],
            )?;
        }
        Cmd::CountBump { key, at_ms } => {
            conn.execute(
                "INSERT INTO counts (key, n, last_ms) VALUES (?1, 1, ?2)
                 ON CONFLICT(key) DO UPDATE SET n = n + 1, last_ms = excluded.last_ms",
                params![key, at_ms],
            )?;
        }
        Cmd::HistoryClear => conn.execute_batch("DELETE FROM history; DELETE FROM counts;")?,
        Cmd::BookCreate { meta, pos } => {
            conn.execute(
                "INSERT INTO books (id, name, created_ms, pos) VALUES (?1, ?2, ?3, ?4)",
                params![meta.id as i64, meta.name, meta.created, *pos as i64],
            )?;
            conn.execute(
                "INSERT INTO meta (k, v) VALUES ('next_id', ?1) ON CONFLICT(k) DO UPDATE SET v = max(CAST(v AS INTEGER), CAST(excluded.v AS INTEGER))",
                [(meta.id + 1).to_string()],
            )?;
        }
        Cmd::BookRename { id, name } => {
            conn.execute("UPDATE books SET name = ?2 WHERE id = ?1", params![*id as i64, name])?;
        }
        Cmd::BookDelete { id } => {
            conn.execute("DELETE FROM vocab WHERE book = ?1", [*id as i64])?;
            conn.execute("DELETE FROM books WHERE id = ?1", [*id as i64])?;
        }
        Cmd::SetCurrent(id) => meta_set(conn, "current_book", &id.to_string())?,
        Cmd::VocabAdd { book, word, at_ms } => {
            conn.execute(
                "INSERT OR IGNORE INTO vocab (book, key, word, added_ms) VALUES (?1, ?2, ?3, ?4)",
                params![*book as i64, key_of(word), word, at_ms],
            )?;
        }
        Cmd::VocabRemove { book, keys } => {
            let mut del = conn.prepare_cached("DELETE FROM vocab WHERE book = ?1 AND key = ?2")?;
            for k in keys {
                del.execute(params![*book as i64, k])?;
            }
        }
    }
    Ok(())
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

enum Msg {
    Cmd(Cmd),
    /// 正常退出:写完、合并 WAL、关掉连接,然后回话
    Close(std::sync::mpsc::Sender<()>),
}

/// 数据库线程的把手
#[derive(Clone)]
pub struct Db {
    tx: std::sync::mpsc::Sender<Msg>,
    status: Arc<Mutex<Status>>,
}

/// 启动数据库线程:打开、迁移、读出(`loaded` 收到结果),然后按顺序执行命令。
/// `changed`:每次提交(成功或失败)之后通知界面刷新状态栏。
pub fn start(
    config: PathBuf,
    today: String,
    fail: FailAt,
    loaded: async_channel::Sender<Loaded>,
    changed: async_channel::Sender<()>,
) -> Db {
    let file = config.join(FILE);
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    let status = Arc::new(Mutex::new(Status::default()));
    let st = status.clone();
    let path = file.clone();
    std::thread::Builder::new()
        .name("qy-words-db".into())
        .spawn(move || {
            let t = Instant::now();
            let mut conn = match open(&path) {
                Ok(mut c) => {
                    let m = migrate(&mut c, &config, &today, fail);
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
            let writable = conn.is_some();
            let mut pending: Vec<Cmd> = Vec::new();
            let mut need_reopen = false;
            while let Ok(first) = rx.recv() {
                let mut close = None;
                let mut take = |m: Msg, pending: &mut Vec<Cmd>| match m {
                    Msg::Cmd(c) => pending.push(c),
                    Msg::Close(done) => close = Some(done),
                };
                take(first, &mut pending);
                // 连续到达的命令合成一个事务
                while let Ok(m) = rx.try_recv() {
                    take(m, &mut pending);
                }
                if !writable {
                    pending.clear();
                } else if !pending.is_empty() {
                    // 上次失败(如文件只读)之后重新打开连接再试
                    if need_reopen {
                        conn = open(&path).ok().or(conn);
                    }
                    let t = Instant::now();
                    let fail_now = fail_writes();
                    let r = match conn.as_mut() {
                        _ if fail_now => Err("测试用的出错开关".to_string()),
                        Some(c) => write_all(c, &pending).map_err(|e| e.to_string()),
                        None => Err("数据库没有打开".into()),
                    };
                    let mut s = st.lock().unwrap();
                    match r {
                        Ok(()) => {
                            s.writes += 1;
                            s.write_ms = Some(t.elapsed().as_secs_f64() * 1000.);
                            s.last_write_error = None;
                            pending.clear();
                            need_reopen = false;
                        }
                        Err(e) => {
                            s.last_write_error = Some(e);
                            need_reopen = true;
                        }
                    }
                    s.pending = pending.len();
                    drop(s);
                    let _ = changed.try_send(());
                }
                if let Some(done) = close {
                    // 关掉连接:最后一个连接关闭时 SQLite 合并 WAL 并删掉 -wal、-shm(W-34)
                    if let Some(c) = conn.take() {
                        let _ = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                        let _ = c.close();
                    }
                    let _ = done.send(());
                    break;
                }
            }
        })
        .expect("启动数据库线程");
    Db { tx, status }
}

fn write_all(conn: &mut Connection, cmds: &[Cmd]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for c in cmds {
        apply(&tx, c)?;
    }
    tx.commit()
}

impl Db {
    pub fn send(&self, cmd: Cmd) {
        if let Ok(mut s) = self.status.lock() {
            s.pending += 1;
        }
        let _ = self.tx.send(Msg::Cmd(cmd));
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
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
        assert_eq!(v, 1);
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
        write_all(&mut c, &cmds).unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.history, [("apple".to_string(), 2)]);
        assert_eq!(s.counts["apple"], (2, 90_000));
        assert_eq!((s.current, s.next_id, s.books[1].1.len()), (2, 3, 1000));
        let keys: Vec<String> = (0..1000).map(|i| format!("w{i}")).collect();
        let t = Instant::now();
        write_all(&mut c, &[Cmd::VocabRemove { book: 2, keys }]).unwrap();
        assert!(t.elapsed().as_millis() < 2000);
        write_all(&mut c, &[Cmd::HistoryClear, Cmd::BookRename { id: 2, name: "c".into() }]).unwrap();
        let s = load(&c).unwrap();
        assert!(s.history.is_empty() && s.counts.is_empty() && s.books[1].1.is_empty());
        assert_eq!(s.books[1].0.name, "c");
        write_all(&mut c, &[Cmd::BookDelete { id: 2 }, Cmd::SetCurrent(1)]).unwrap();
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
        let db = start(dir.clone(), "20261120".into(), FailAt::Never, ltx, ctx);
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

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(local_date(1_795_132_800_000, 0), "20261120");
        assert_eq!(local_date(1_795_132_800_000 - 1, 13 * 3_600_000), "20261120");
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }
}
