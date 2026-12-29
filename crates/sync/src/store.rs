//! 本机数据库里同步的那一部分(架构文档 12.6、12.8、12.10、12.11)。
//!
//! 全部是 `rusqlite::Connection` 上的函数,由 app 的数据库线程调用(同步引擎通过它发来的闭包调用)。
//! 本机的改动和别人的操作走同一个 [`apply_op`],所以合并规则只有一份。
//!
//! 与设计的一处不同:次数按设备分开记(`counts_by`,每台设备自己的累计),`counts` 是它们的和。
//! 这样快照里的次数也能按"每台取较大"合并,快照的载入就只是一次普通的合并,不用清表重放。

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::hlc;
use crate::op::{Entry, MAX_REMOVE_KEYS, Op, Parsed, key_of, parse_line, sentence_key, to_line};

/// v1 → v2 新增的表和列
const UPGRADE_V2: &str = "
ALTER TABLE history ADD COLUMN st TEXT NOT NULL DEFAULT '';
ALTER TABLE books   ADD COLUMN uid TEXT;
ALTER TABLE books   ADD COLUMN name_st TEXT NOT NULL DEFAULT '';
ALTER TABLE books   ADD COLUMN ord TEXT NOT NULL DEFAULT '';
ALTER TABLE books   ADD COLUMN ord_st TEXT NOT NULL DEFAULT '';
ALTER TABLE books   ADD COLUMN deleted_st TEXT;
CREATE UNIQUE INDEX books_uid ON books(uid) WHERE uid IS NOT NULL;
ALTER TABLE vocab   ADD COLUMN st TEXT NOT NULL DEFAULT '';
CREATE TABLE vocab_gone  (book INTEGER NOT NULL, key TEXT NOT NULL, st TEXT NOT NULL, PRIMARY KEY (book, key));
CREATE TABLE counts_by   (key TEXT NOT NULL, device TEXT NOT NULL, n INTEGER NOT NULL, last_ms INTEGER NOT NULL,
                          PRIMARY KEY (key, device));
CREATE TABLE sync_outbox (seq INTEGER PRIMARY KEY, hlc INTEGER NOT NULL, body TEXT NOT NULL, chunk INTEGER);
CREATE TABLE sync_cursor (device TEXT PRIMARY KEY, seq INTEGER NOT NULL, chunk INTEGER NOT NULL, rev TEXT NOT NULL);
CREATE TABLE sync_parked (device TEXT NOT NULL, seq INTEGER NOT NULL, hlc INTEGER NOT NULL, body TEXT NOT NULL,
                          PRIMARY KEY (device, seq));
";

/// 别的电脑建的生词本,本机编号从这里起(界面新建的用 `next_id`,小于它)
pub const REMOTE_ID_BASE: u64 = 1 << 32;

pub fn meta_get(conn: &Connection, k: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0)).optional()
}

pub fn meta_set(conn: &Connection, k: &str, v: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", [k, v])?;
    Ok(())
}

fn meta_del(conn: &Connection, k: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM meta WHERE k = ?1", [k])?;
    Ok(())
}

fn meta_u64(conn: &Connection, k: &str) -> rusqlite::Result<u64> {
    Ok(meta_get(conn, k)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// v1 的数据库升到 v2(在一个事务里,由调用方提交)
pub fn upgrade_v2(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(UPGRADE_V2)
}

/// 收藏的句子和它们的墓碑。不升数据库的版本号:旧版程序照样能打开这个文件,只是看不到句子
const SENTENCES: &str = "
CREATE TABLE IF NOT EXISTS sentences (key TEXT PRIMARY KEY, text TEXT NOT NULL, translation TEXT NOT NULL,
                                      added_ms INTEGER NOT NULL, st TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS sentences_gone (key TEXT PRIMARY KEY, st TEXT NOT NULL);
";

/// 每次打开数据库时调用:没有句子的表就建
pub fn init_sentences(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SENTENCES)?;
    // 开发中的版本建的表没有印记
    let has_st: bool = conn.query_row("SELECT count(*) FROM pragma_table_info('sentences') WHERE name = 'st'", [], |r| r.get(0))?;
    if !has_st {
        conn.execute_batch("ALTER TABLE sentences ADD COLUMN st TEXT NOT NULL DEFAULT '';")?;
    }
    Ok(())
}

/// 已经连接过、但还没记成操作的句子(句子能同步之前收藏的):补记,之后照常上传。返回补了几句。
/// 调用方放在一个事务里。
pub fn adopt_sentences(conn: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    if link(conn)? == Link::Never {
        return Ok(0);
    }
    let rows = sentence_rows(conn, "WHERE st = ''")?;
    for (t, tr, at, _) in &rows {
        record(conn, Op::SentenceAdd { t: t.clone(), tr: tr.clone(), at: *at }, now_ms)?;
    }
    Ok(rows.len())
}

/// (原文, 译文, 收藏时间, 印记),从旧到新
type SentenceRow = (String, String, i64, String);

fn sentence_rows(conn: &Connection, filter: &str) -> rusqlite::Result<Vec<SentenceRow>> {
    let mut q = conn.prepare(&format!("SELECT text, translation, added_ms, st FROM sentences {filter} ORDER BY added_ms, rowid"))?;
    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()
}

/// 同步的状态(`meta.sync_state`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// 从没连接过:本机改动不记操作,首次连接时整份导入
    Never,
    Connected,
    /// 断开了但保留同步关系:改动照常记成操作
    Paused,
}

pub fn link(conn: &Connection) -> rusqlite::Result<Link> {
    Ok(match meta_get(conn, "sync_state")?.as_deref() {
        Some("connected") => Link::Connected,
        Some("paused") => Link::Paused,
        _ => Link::Never,
    })
}

pub fn set_link(conn: &Connection, l: Link) -> rusqlite::Result<()> {
    let v = match l {
        Link::Never => "never",
        Link::Connected => "connected",
        Link::Paused => "paused",
    };
    meta_set(conn, "sync_state", v)?;
    if l == Link::Paused {
        meta_set(conn, "sync_paused_ms", &now_hint(conn)?.to_string())?;
    }
    Ok(())
}

fn now_hint(conn: &Connection) -> rusqlite::Result<i64> {
    Ok(hlc::ms_of(meta_u64(conn, "sync_hlc")?))
}

pub fn device(conn: &Connection) -> rusqlite::Result<String> {
    Ok(meta_get(conn, "sync_device")?.unwrap_or_default())
}

/// 本机的一个改动(与 `app::words_db::Cmd` 一一对应)
#[derive(Debug, Clone, PartialEq)]
pub enum Local {
    HistoryPut { word: String, at_ms: i64 },
    CountBump { key: String, at_ms: i64 },
    HistoryClear,
    BookCreate { id: u64, name: String, created: i64, pos: usize },
    BookRename { id: u64, name: String },
    BookDelete { id: u64 },
    SetCurrent(u64),
    VocabAdd { book: u64, word: String, at_ms: i64 },
    VocabRemove { book: u64, keys: Vec<String> },
    SentenceAdd { text: String, translation: String, at_ms: i64 },
    SentenceRemove { key: String },
}

/// 哪些可见的数据变了(要不要让界面重新读)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub history: bool,
    pub counts: bool,
    pub books: bool,
    pub sentences: bool,
}

impl Changed {
    pub const ALL: Changed = Changed { history: true, counts: true, books: true, sentences: true };

    pub fn any(&self) -> bool {
        self.history || self.counts || self.books || self.sentences
    }
    pub fn add(&mut self, o: Changed) {
        self.history |= o.history;
        self.counts |= o.counts;
        self.books |= o.books;
        self.sentences |= o.sentences;
    }
}

// ---------------------------------------------------------------- 本机的改动

/// 执行本机的一个改动。已连接或断开但保留关系时同时记成操作(放进待上传)。
/// 返回是否记了操作(记了就该通知同步引擎)。
pub fn apply_local(conn: &Connection, change: &Local, now_ms: i64) -> rusqlite::Result<bool> {
    if link(conn)? == Link::Never {
        apply_plain(conn, change)?;
        return Ok(false);
    }
    let epoch = meta_u64(conn, "sync_epoch")?;
    let ops: Vec<Op> = match change {
        Local::HistoryPut { word, at_ms } => vec![Op::HistoryPut { w: word.clone(), at: *at_ms, e: epoch }],
        Local::CountBump { key, at_ms } => vec![Op::CountBump { k: key.clone(), at: *at_ms, e: epoch, n: 1 }],
        Local::HistoryClear => vec![Op::HistoryClear { e: epoch + 1 }],
        Local::BookCreate { id, name, created, pos } => {
            let uid = format!("{}-{id}", device(conn)?);
            conn.execute(
                "INSERT INTO books (id, name, created_ms, pos, uid) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![*id as i64, name, created, *pos as i64, uid],
            )?;
            bump_next_id(conn, *id)?;
            vec![Op::BookCreate { b: uid, name: name.clone(), created: *created }]
        }
        Local::BookRename { id, name } => match uid_of(conn, *id, now_ms)? {
            Some(b) => vec![Op::BookRename { b, name: name.clone() }],
            None => vec![],
        },
        Local::BookDelete { id } => match uid_of(conn, *id, now_ms)? {
            Some(b) => vec![Op::BookDelete { b }],
            None => vec![],
        },
        Local::SetCurrent(id) => {
            meta_set(conn, "current_book", &id.to_string())?;
            vec![]
        }
        Local::VocabAdd { book, word, at_ms } => match uid_of(conn, *book, now_ms)? {
            Some(b) => vec![Op::VocabAdd { b, w: word.clone(), at: *at_ms }],
            None => vec![],
        },
        Local::VocabRemove { book, keys } => match uid_of(conn, *book, now_ms)? {
            Some(b) => keys.chunks(MAX_REMOVE_KEYS).map(|k| Op::VocabRemove { b: b.clone(), k: k.to_vec() }).collect(),
            None => vec![],
        },
        Local::SentenceAdd { text, translation, at_ms } => {
            vec![Op::SentenceAdd { t: text.clone(), tr: translation.clone(), at: *at_ms }]
        }
        Local::SentenceRemove { key } => vec![Op::SentenceRemove { k: key.clone() }],
    };
    let recorded = !ops.is_empty();
    for op in ops {
        record(conn, op, now_ms)?;
    }
    Ok(recorded)
}

fn bump_next_id(conn: &Connection, id: u64) -> rusqlite::Result<()> {
    if id < REMOTE_ID_BASE {
        conn.execute(
            "INSERT INTO meta (k, v) VALUES ('next_id', ?1) ON CONFLICT(k) DO UPDATE SET v = max(CAST(v AS INTEGER), CAST(excluded.v AS INTEGER))",
            [(id + 1).to_string()],
        )?;
    }
    Ok(())
}

/// 生词本的全局编号。没有的(连接之后才出现的本子,如数据库补出来的默认生词本)当场给一个,并记一条 `book_create`。
fn uid_of(conn: &Connection, id: u64, now_ms: i64) -> rusqlite::Result<Option<String>> {
    let row: Option<(Option<String>, String, i64, Option<String>)> = conn
        .query_row("SELECT uid, name, created_ms, deleted_st FROM books WHERE id = ?1", [id as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    match row {
        None => Ok(None),
        Some((_, _, _, Some(_))) => Ok(None),
        Some((Some(uid), ..)) => Ok(Some(uid)),
        Some((None, name, created, None)) => {
            let uid = format!("{}-{id}", device(conn)?);
            conn.execute("UPDATE books SET uid = ?2 WHERE id = ?1", params![id as i64, uid])?;
            record(conn, Op::BookCreate { b: uid.clone(), name, created }, now_ms)?;
            Ok(Some(uid))
        }
    }
}

/// 给一条本机的操作编号、打印记,放进待上传,并应用
fn record(conn: &Connection, op: Op, now_ms: i64) -> rusqlite::Result<()> {
    let me = device(conn)?;
    let s = meta_u64(conn, "sync_seq")? + 1;
    let h = hlc::tick(meta_u64(conn, "sync_hlc")?, now_ms);
    let entry = Entry { s, h, op };
    conn.execute("INSERT INTO sync_outbox (seq, hlc, body, chunk) VALUES (?1, ?2, ?3, NULL)", params![s as i64, h as i64, to_line(&entry)])?;
    meta_set(conn, "sync_seq", &s.to_string())?;
    meta_set(conn, "sync_hlc", &h.to_string())?;
    apply_op(conn, &me, &hlc::stamp(h, &me), &entry.op)?;
    Ok(())
}

/// 从没连接过时:和第 10 阶段一样直接改表
fn apply_plain(conn: &Connection, change: &Local) -> rusqlite::Result<()> {
    match change {
        Local::HistoryPut { word, at_ms } => {
            conn.execute(
                "INSERT INTO history (key, word, at_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET word = excluded.word, at_ms = excluded.at_ms",
                params![key_of(word), word, at_ms],
            )?;
        }
        Local::CountBump { key, at_ms } => {
            conn.execute(
                "INSERT INTO counts (key, n, last_ms) VALUES (?1, 1, ?2)
                 ON CONFLICT(key) DO UPDATE SET n = n + 1, last_ms = excluded.last_ms",
                params![key, at_ms],
            )?;
        }
        Local::HistoryClear => conn.execute_batch("DELETE FROM history; DELETE FROM counts; DELETE FROM counts_by;")?,
        Local::BookCreate { id, name, created, pos } => {
            conn.execute(
                "INSERT INTO books (id, name, created_ms, pos) VALUES (?1, ?2, ?3, ?4)",
                params![*id as i64, name, created, *pos as i64],
            )?;
            bump_next_id(conn, *id)?;
        }
        Local::BookRename { id, name } => {
            conn.execute("UPDATE books SET name = ?2 WHERE id = ?1", params![*id as i64, name])?;
        }
        Local::BookDelete { id } => {
            conn.execute("DELETE FROM vocab WHERE book = ?1", [*id as i64])?;
            conn.execute("DELETE FROM books WHERE id = ?1", [*id as i64])?;
        }
        Local::SetCurrent(id) => meta_set(conn, "current_book", &id.to_string())?,
        Local::VocabAdd { book, word, at_ms } => {
            conn.execute(
                "INSERT OR IGNORE INTO vocab (book, key, word, added_ms) VALUES (?1, ?2, ?3, ?4)",
                params![*book as i64, key_of(word), word, at_ms],
            )?;
        }
        Local::VocabRemove { book, keys } => {
            let mut del = conn.prepare_cached("DELETE FROM vocab WHERE book = ?1 AND key = ?2")?;
            for k in keys {
                del.execute(params![*book as i64, k])?;
            }
        }
        Local::SentenceAdd { text, translation, at_ms } => {
            conn.execute(
                "INSERT OR IGNORE INTO sentences (key, text, translation, added_ms) VALUES (?1, ?2, ?3, ?4)",
                params![sentence_key(text), text, translation, at_ms],
            )?;
        }
        Local::SentenceRemove { key } => {
            conn.execute("DELETE FROM sentences WHERE key = ?1", [key])?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 合并规则

/// 应用一条操作的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Applied {
    Done(Changed),
    /// 引用了还不知道的生词本:暂存
    Park,
}

struct BookRow {
    id: i64,
    deleted: bool,
}

fn book_by_uid(conn: &Connection, b: &str) -> rusqlite::Result<Option<BookRow>> {
    conn.query_row("SELECT id, deleted_st IS NOT NULL FROM books WHERE uid = ?1", [b], |r| {
        Ok(BookRow { id: r.get(0)?, deleted: r.get(1)? })
    })
    .optional()
}

fn new_remote_id(conn: &Connection) -> rusqlite::Result<i64> {
    let id = meta_u64(conn, "next_remote_id")?.max(REMOTE_ID_BASE);
    meta_set(conn, "next_remote_id", &(id + 1).to_string())?;
    Ok(id as i64)
}

fn clear_history(conn: &Connection, e: u64) -> rusqlite::Result<()> {
    meta_set(conn, "sync_epoch", &e.to_string())?;
    conn.execute_batch("DELETE FROM history; DELETE FROM counts; DELETE FROM counts_by;")
}

/// 纪元的处理:旧的丢掉(返回假),新的先清空
fn epoch_ok(conn: &Connection, e: u64, changed: &mut Changed) -> rusqlite::Result<bool> {
    let cur = meta_u64(conn, "sync_epoch")?;
    if e < cur {
        return Ok(false);
    }
    if e > cur {
        clear_history(conn, e)?;
        changed.history = true;
        changed.counts = true;
    }
    Ok(true)
}

fn apply_op(conn: &Connection, dev: &str, st: &str, op: &Op) -> rusqlite::Result<Applied> {
    let mut ch = Changed::default();
    match op {
        Op::HistoryPut { w, at, e } => {
            if epoch_ok(conn, *e, &mut ch)? {
                history_put(conn, w, *at, st, &mut ch)?;
            }
        }
        Op::CountBump { k, at, e, n } => {
            if epoch_ok(conn, *e, &mut ch)? {
                conn.execute(
                    "INSERT INTO counts_by (key, device, n, last_ms) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(key, device) DO UPDATE SET n = n + excluded.n, last_ms = max(last_ms, excluded.last_ms)",
                    params![k, dev, *n as i64, at],
                )?;
                count_add(conn, k, *n as i64, *at)?;
                ch.counts = true;
            }
        }
        Op::HistoryClear { e } => {
            if *e > meta_u64(conn, "sync_epoch")? {
                clear_history(conn, *e)?;
                ch.history = true;
                ch.counts = true;
            }
        }
        Op::BookCreate { b, name, created } => match book_by_uid(conn, b)? {
            None => {
                let id = new_remote_id(conn)?;
                let pos: i64 = conn.query_row("SELECT coalesce(max(pos), -1) + 1 FROM books", [], |r| r.get(0))?;
                conn.execute(
                    "INSERT INTO books (id, name, created_ms, pos, uid, name_st) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, name, created, pos, b, st],
                )?;
                ch.books = true;
            }
            Some(r) if r.deleted => {}
            Some(r) => {
                let n = conn.execute(
                    "UPDATE books SET name = ?2, name_st = ?3 WHERE id = ?1 AND name_st < ?3",
                    params![r.id, name, st],
                )?;
                conn.execute("UPDATE books SET created_ms = min(created_ms, ?2) WHERE id = ?1", params![r.id, created])?;
                ch.books |= n > 0;
            }
        },
        Op::BookRename { b, name } => match book_by_uid(conn, b)? {
            None => return Ok(Applied::Park),
            Some(r) if r.deleted => {}
            Some(r) => {
                let n = conn.execute(
                    "UPDATE books SET name = ?2, name_st = ?3 WHERE id = ?1 AND name_st < ?3",
                    params![r.id, name, st],
                )?;
                ch.books |= n > 0;
            }
        },
        Op::BookMove { b, ord } => match book_by_uid(conn, b)? {
            None => return Ok(Applied::Park),
            Some(r) if r.deleted => {}
            Some(r) => {
                let n = conn.execute(
                    "UPDATE books SET ord = ?2, ord_st = ?3 WHERE id = ?1 AND ord_st < ?3",
                    params![r.id, ord, st],
                )?;
                ch.books |= n > 0;
            }
        },
        Op::BookDelete { b } => {
            match book_by_uid(conn, b)? {
                None => {
                    let id = new_remote_id(conn)?;
                    conn.execute(
                        "INSERT INTO books (id, name, created_ms, pos, uid, deleted_st) VALUES (?1, '', 0, 0, ?2, ?3)",
                        params![id, b, st],
                    )?;
                }
                Some(r) if r.deleted => {
                    conn.execute(
                        "UPDATE books SET deleted_st = max(deleted_st, ?2) WHERE id = ?1",
                        params![r.id, st],
                    )?;
                }
                Some(r) => {
                    conn.execute("DELETE FROM vocab WHERE book = ?1", [r.id])?;
                    conn.execute("DELETE FROM vocab_gone WHERE book = ?1", [r.id])?;
                    conn.execute("UPDATE books SET deleted_st = ?2 WHERE id = ?1", params![r.id, st])?;
                    ch.books = true;
                }
            }
        }
        Op::VocabAdd { b, w, at } => match book_by_uid(conn, b)? {
            None => return Ok(Applied::Park),
            Some(r) if r.deleted => {}
            Some(r) => vocab_add(conn, r.id, w, *at, st, &mut ch)?,
        },
        Op::VocabRemove { b, k } => match book_by_uid(conn, b)? {
            None => return Ok(Applied::Park),
            Some(r) if r.deleted => {}
            Some(r) => {
                for key in k {
                    vocab_remove(conn, r.id, key, st, &mut ch)?;
                }
            }
        },
        Op::SentenceAdd { t, tr, at } => sentence_add(conn, t, tr, *at, st, &mut ch)?,
        Op::SentenceRemove { k } => sentence_remove(conn, k, st, &mut ch)?,
    }
    Ok(Applied::Done(ch))
}

fn history_put(conn: &Connection, w: &str, at: i64, st: &str, ch: &mut Changed) -> rusqlite::Result<()> {
    let key = key_of(w);
    let old: Option<(i64, String)> =
        conn.query_row("SELECT at_ms, st FROM history WHERE key = ?1", [&key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    // 最近一次查询为准,写法跟着它;时间相同时印记大的为准
    if old.is_none_or(|(oa, os)| (at, st) > (oa, os.as_str())) {
        conn.execute(
            "INSERT INTO history (key, word, at_ms, st) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET word = excluded.word, at_ms = excluded.at_ms, st = excluded.st",
            params![key, w, at, st],
        )?;
        ch.history = true;
    }
    Ok(())
}

fn count_add(conn: &Connection, k: &str, n: i64, at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO counts (key, n, last_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET n = n + excluded.n, last_ms = max(last_ms, excluded.last_ms)",
        params![k, n, at],
    )?;
    Ok(())
}

/// 这个词在这本里现有记录(在的、墓碑)的印记
fn vocab_st(conn: &Connection, book: i64, key: &str) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let live = conn.query_row("SELECT st FROM vocab WHERE book = ?1 AND key = ?2", params![book, key], |r| r.get(0)).optional()?;
    let gone =
        conn.query_row("SELECT st FROM vocab_gone WHERE book = ?1 AND key = ?2", params![book, key], |r| r.get(0)).optional()?;
    Ok((live, gone))
}

fn vocab_add(conn: &Connection, book: i64, w: &str, at: i64, st: &str, ch: &mut Changed) -> rusqlite::Result<()> {
    let key = key_of(w);
    let (live, gone) = vocab_st(conn, book, &key)?;
    let newest = live.as_deref().max(gone.as_deref());
    if newest.is_none_or(|o| o < st) {
        conn.execute(
            "INSERT INTO vocab (book, key, word, added_ms, st) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(book, key) DO UPDATE SET word = excluded.word, added_ms = excluded.added_ms, st = excluded.st",
            params![book, key, w, at, st],
        )?;
        conn.execute("DELETE FROM vocab_gone WHERE book = ?1 AND key = ?2", params![book, key])?;
        ch.books = true;
    }
    Ok(())
}

fn vocab_remove(conn: &Connection, book: i64, key: &str, st: &str, ch: &mut Changed) -> rusqlite::Result<()> {
    let (live, gone) = vocab_st(conn, book, key)?;
    let newest = live.as_deref().max(gone.as_deref());
    if newest.is_none_or(|o| o < st) {
        if live.is_some() {
            conn.execute("DELETE FROM vocab WHERE book = ?1 AND key = ?2", params![book, key])?;
            ch.books = true;
        }
        conn.execute(
            "INSERT INTO vocab_gone (book, key, st) VALUES (?1, ?2, ?3)
             ON CONFLICT(book, key) DO UPDATE SET st = excluded.st",
            params![book, key, st],
        )?;
    }
    Ok(())
}

/// 这一句现有的记录(在的或墓碑)里最新的印记;`st` 比它新才改
fn sentence_newer(conn: &Connection, key: &str, st: &str) -> rusqlite::Result<bool> {
    let newest: Option<String> = conn.query_row(
        "SELECT max(st) FROM (SELECT st FROM sentences WHERE key = ?1 UNION ALL SELECT st FROM sentences_gone WHERE key = ?1)",
        [key],
        |r| r.get(0),
    )?;
    Ok(newest.is_none_or(|o| o.as_str() < st))
}

fn sentence_add(conn: &Connection, t: &str, tr: &str, at: i64, st: &str, ch: &mut Changed) -> rusqlite::Result<()> {
    let key = sentence_key(t);
    if sentence_newer(conn, &key, st)? {
        conn.execute(
            "INSERT INTO sentences (key, text, translation, added_ms, st) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET text = excluded.text, translation = excluded.translation,
                                            added_ms = excluded.added_ms, st = excluded.st",
            params![key, t, tr, at, st],
        )?;
        conn.execute("DELETE FROM sentences_gone WHERE key = ?1", [&key])?;
        ch.sentences = true;
    }
    Ok(())
}

fn sentence_remove(conn: &Connection, key: &str, st: &str, ch: &mut Changed) -> rusqlite::Result<()> {
    if sentence_newer(conn, key, st)? {
        ch.sentences |= conn.execute("DELETE FROM sentences WHERE key = ?1", [key])? > 0;
        conn.execute(
            "INSERT INTO sentences_gone (key, st) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET st = excluded.st",
            params![key, st],
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 别人的操作

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cursor {
    pub device: String,
    /// 已经应用到对方的第几条
    pub seq: u64,
    /// 最后读的那个块(它的第一条的序号)和它的 rev
    pub chunk: u64,
    pub rev: String,
}

pub fn cursors(conn: &Connection) -> rusqlite::Result<Vec<Cursor>> {
    let mut q = conn.prepare("SELECT device, seq, chunk, rev FROM sync_cursor ORDER BY device")?;
    let rows = q.query_map([], |r| {
        Ok(Cursor { device: r.get(0)?, seq: r.get::<_, i64>(1)? as u64, chunk: r.get::<_, i64>(2)? as u64, rev: r.get(3)? })
    })?;
    rows.collect()
}

pub fn cursor(conn: &Connection, device: &str) -> rusqlite::Result<Cursor> {
    Ok(conn
        .query_row("SELECT seq, chunk, rev FROM sync_cursor WHERE device = ?1", [device], |r| {
            Ok(Cursor {
                device: device.to_string(),
                seq: r.get::<_, i64>(0)? as u64,
                chunk: r.get::<_, i64>(1)? as u64,
                rev: r.get(2)?,
            })
        })
        .optional()?
        .unwrap_or(Cursor { device: device.to_string(), seq: 0, chunk: 0, rev: String::new() }))
}

fn set_cursor(conn: &Connection, c: &Cursor) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_cursor (device, seq, chunk, rev) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(device) DO UPDATE SET seq = excluded.seq, chunk = excluded.chunk, rev = excluded.rev",
        params![c.device, c.seq as i64, c.chunk as i64, c.rev],
    )?;
    Ok(())
}

/// 应用另一台设备的一批操作(序号必须紧接着游标、连续;由调用方保证),并移动游标。
/// `chunk`、`rev` 是这批所在的块。调用方把它放在一个事务里。
pub fn apply_remote(conn: &Connection, device: &str, entries: &[Entry], chunk: u64, rev: &str) -> rusqlite::Result<Changed> {
    let mut ch = Changed::default();
    let mut c = cursor(conn, device)?;
    let mut h = meta_u64(conn, "sync_hlc")?;
    for e in entries {
        if e.s <= c.seq {
            continue;
        }
        debug_assert_eq!(e.s, c.seq + 1, "序号要连续");
        match apply_op(conn, device, &hlc::stamp(e.h, device), &e.op)? {
            Applied::Done(x) => ch.add(x),
            Applied::Park => {
                conn.execute(
                    "INSERT OR REPLACE INTO sync_parked (device, seq, hlc, body) VALUES (?1, ?2, ?3, ?4)",
                    params![device, e.s as i64, e.h as i64, to_line(e)],
                )?;
            }
        }
        c.seq = e.s;
        h = hlc::observe(h, e.h);
    }
    c.chunk = chunk;
    c.rev = rev.to_string();
    set_cursor(conn, &c)?;
    meta_set(conn, "sync_hlc", &h.to_string())?;
    ch.add(retry_parked(conn)?);
    Ok(ch)
}

/// 只更新游标所在的块和 rev(块的内容没有新的操作时)
pub fn touch_cursor(conn: &Connection, device: &str, chunk: u64, rev: &str) -> rusqlite::Result<()> {
    let mut c = cursor(conn, device)?;
    c.chunk = chunk;
    c.rev = rev.to_string();
    set_cursor(conn, &c)
}

/// 暂存的操作:生词本已知就应用,已删除就丢掉
fn retry_parked(conn: &Connection) -> rusqlite::Result<Changed> {
    let mut ch = Changed::default();
    let rows: Vec<(String, i64, String)> = {
        let mut q = conn.prepare("SELECT device, seq, body FROM sync_parked ORDER BY hlc, device")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (dev, seq, body) in rows {
        let Parsed::Ok(e) = parse_line(&body) else {
            conn.execute("DELETE FROM sync_parked WHERE device = ?1 AND seq = ?2", params![dev, seq])?;
            continue;
        };
        if let Applied::Done(x) = apply_op(conn, &dev, &hlc::stamp(e.h, &dev), &e.op)? {
            ch.add(x);
            conn.execute("DELETE FROM sync_parked WHERE device = ?1 AND seq = ?2", params![dev, seq])?;
        }
    }
    Ok(ch)
}

// ---------------------------------------------------------------- 待上传

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutRow {
    pub seq: u64,
    pub hlc: u64,
    pub body: String,
    /// 已经写进了哪个块(块的第一条的序号);`None` = 还没上传
    pub chunk: Option<u64>,
}

pub fn outbox(conn: &Connection) -> rusqlite::Result<Vec<OutRow>> {
    let mut q = conn.prepare("SELECT seq, hlc, body, chunk FROM sync_outbox ORDER BY seq")?;
    let rows = q.query_map([], |r| {
        Ok(OutRow {
            seq: r.get::<_, i64>(0)? as u64,
            hlc: r.get::<_, i64>(1)? as u64,
            body: r.get(2)?,
            chunk: r.get::<_, Option<i64>>(3)?.map(|c| c as u64),
        })
    })?;
    rows.collect()
}

/// 待上传(还没写进任何块)的条数
pub fn pending_count(conn: &Connection) -> rusqlite::Result<u64> {
    Ok(conn.query_row("SELECT count(*) FROM sync_outbox WHERE chunk IS NULL", [], |r| r.get::<_, i64>(0))? as u64)
}

/// 开着的块(第一条的序号、rev;还没建时 rev 为空)
pub fn open_chunk(conn: &Connection) -> rusqlite::Result<(u64, String)> {
    let first = meta_u64(conn, "sync_chunk")?;
    let rev = meta_get(conn, "sync_chunk_rev")?.unwrap_or_default();
    Ok((first, rev))
}

/// 这些序号已经写进了块 `chunk`(新的 rev)。`sealed`:这个块封口了,行可以删掉。
pub fn mark_uploaded(conn: &Connection, upto: u64, chunk: u64, rev: &str, sealed: bool) -> rusqlite::Result<()> {
    if sealed {
        conn.execute("DELETE FROM sync_outbox WHERE seq <= ?1", [upto as i64])?;
        meta_set(conn, "sync_chunk", "0")?;
        meta_set(conn, "sync_chunk_rev", "")?;
    } else {
        conn.execute("UPDATE sync_outbox SET chunk = ?2 WHERE seq <= ?1", params![upto as i64, chunk as i64])?;
        meta_set(conn, "sync_chunk", &chunk.to_string())?;
        meta_set(conn, "sync_chunk_rev", rev)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 状态

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Info {
    pub device: String,
    pub seq: u64,
    pub hlc: u64,
    pub epoch: u64,
    pub pending: u64,
    pub parked: u64,
    pub account: Option<String>,
}

pub fn info(conn: &Connection) -> rusqlite::Result<Info> {
    Ok(Info {
        device: device(conn)?,
        seq: meta_u64(conn, "sync_seq")?,
        hlc: meta_u64(conn, "sync_hlc")?,
        epoch: meta_u64(conn, "sync_epoch")?,
        pending: pending_count(conn)?,
        parked: conn.query_row("SELECT count(*) FROM sync_parked", [], |r| r.get::<_, i64>(0))? as u64,
        account: meta_get(conn, "sync_account")?,
    })
}

pub fn account(conn: &Connection) -> rusqlite::Result<Option<String>> {
    meta_get(conn, "sync_account")
}

/// 丢掉同步的状态(换账户、断开太久):回到"从没连接过",数据本身不动
pub fn reset(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM sync_outbox; DELETE FROM sync_cursor; DELETE FROM sync_parked; DELETE FROM vocab_gone;
         DELETE FROM sentences_gone; UPDATE sentences SET st = '';
         DELETE FROM books WHERE deleted_st IS NOT NULL;
         UPDATE books SET uid = NULL, name_st = '', ord_st = '';
         UPDATE vocab SET st = ''; UPDATE history SET st = '';",
    )?;
    for k in ["sync_state", "sync_device", "sync_seq", "sync_epoch", "sync_chunk", "sync_chunk_rev", "sync_account", "sync_account_name", "sync_account_email", "sync_paused_ms"] {
        meta_del(conn, k)?;
    }
    Ok(())
}

/// 打开数据库时核对本机标识(12.12)。与上次的不同 = 这份数据是从别处复制来的(复制了配置目录、
/// 从别的电脑的备份恢复):换一个设备编号,免得两台电脑写同一份日志。返回是否换了。
pub fn check_fingerprint(conn: &Connection, fingerprint: &str, new_device: &str) -> rusqlite::Result<bool> {
    let old = meta_get(conn, "sync_fingerprint")?;
    if old.as_deref() != Some(fingerprint) {
        meta_set(conn, "sync_fingerprint", fingerprint)?;
    }
    match old {
        Some(o) if o != fingerprint && link(conn)? != Link::Never && !device(conn)?.is_empty() => {
            reidentify(conn, new_device)?;
            meta_set(conn, "sync_notice", "copied")?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// 取出并清掉一次性的提示(数据库线程留给同步引擎的)
pub fn take_notice(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let n = meta_get(conn, "sync_notice")?;
    if n.is_some() {
        meta_del(conn, "sync_notice")?;
    }
    Ok(n)
}

/// 换一个设备编号(12.12):复制来的数据、写自己的块时发现有别人在写、被别的电脑移除。
/// 已经上传过的操作留在旧编号的日志里(本机已包含它们,游标设到那里);
/// 还没上传的改用新编号重新编号。之后旧编号的日志里别人写的操作照常读回来。
pub fn reidentify(conn: &Connection, new_device: &str) -> rusqlite::Result<()> {
    let old = device(conn)?;
    let rows = outbox(conn)?;
    let fresh: Vec<&OutRow> = rows.iter().filter(|r| r.chunk.is_none()).collect();
    let uploaded_upto = match fresh.first() {
        Some(r) => r.seq - 1,
        None => meta_u64(conn, "sync_seq")?,
    };
    if !old.is_empty() {
        set_cursor(conn, &Cursor { device: old.clone(), seq: uploaded_upto, chunk: 0, rev: String::new() })?;
    }
    conn.execute("DELETE FROM sync_outbox", [])?;
    let mut h = meta_u64(conn, "sync_hlc")?;
    let mut n = 0u64;
    for r in &fresh {
        let Parsed::Ok(mut e) = parse_line(&r.body) else { continue };
        h += 1;
        n += 1;
        e.s = n;
        e.h = h;
        conn.execute("INSERT INTO sync_outbox (seq, hlc, body, chunk) VALUES (?1, ?2, ?3, NULL)", params![e.s as i64, e.h as i64, to_line(&e)])?;
    }
    meta_set(conn, "sync_device", new_device)?;
    meta_set(conn, "sync_seq", &n.to_string())?;
    meta_set(conn, "sync_hlc", &h.to_string())?;
    meta_set(conn, "sync_chunk", "0")?;
    meta_set(conn, "sync_chunk_rev", "")?;
    Ok(())
}

// ---------------------------------------------------------------- 快照

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapBook {
    pub b: String,
    pub name: String,
    pub name_st: String,
    pub created: i64,
    pub ord: String,
    pub ord_st: String,
    pub deleted_st: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub qingyu_snapshot: u32,
    pub by: String,
    pub hlc: u64,
    /// 快照包含了每台设备的第几条
    pub vector: BTreeMap<String, u64>,
    pub epoch: u64,
    pub books: Vec<SnapBook>,
    /// (生词本, 写法, 加入时间, 印记)
    pub vocab: Vec<(String, String, i64, String)>,
    /// (生词本, 键, 印记)
    pub vocab_gone: Vec<(String, String, String)>,
    /// (写法, 时间, 印记)
    pub history: Vec<(String, i64, String)>,
    /// (键, 设备, 次数, 最近一次)
    pub counts: Vec<(String, String, u64, i64)>,
    /// (原文, 译文, 收藏时间, 印记)。云端格式版本 1 的快照没有这两项
    #[serde(default)]
    pub sentences: Vec<SentenceRow>,
    /// (键, 印记)
    #[serde(default)]
    pub sentences_gone: Vec<(String, String)>,
}

impl Snapshot {
    /// 云端的格式版本至少要是多少才能上传它(见 [`Op::format`])
    pub fn format(&self) -> u32 {
        if self.sentences.is_empty() && self.sentences_gone.is_empty() { crate::FORMAT_BASE } else { crate::FORMAT_SENTENCES }
    }
}

/// 从本机的状态生成快照。只在本机已读完全部设备的日志、待上传为空时调用。
pub fn build_snapshot(conn: &Connection) -> rusqlite::Result<Snapshot> {
    let mut s = Snapshot {
        qingyu_snapshot: 1,
        by: device(conn)?,
        hlc: meta_u64(conn, "sync_hlc")?,
        epoch: meta_u64(conn, "sync_epoch")?,
        ..Default::default()
    };
    for c in cursors(conn)? {
        s.vector.insert(c.device, c.seq);
    }
    s.vector.insert(s.by.clone(), meta_u64(conn, "sync_seq")?);
    let mut q = conn.prepare("SELECT uid, name, name_st, created_ms, ord, ord_st, deleted_st, id FROM books WHERE uid IS NOT NULL ORDER BY id")?;
    let mut uid_by_id = HashMap::new();
    for r in q.query_map([], |r| {
        Ok((
            SnapBook {
                b: r.get(0)?,
                name: r.get(1)?,
                name_st: r.get(2)?,
                created: r.get(3)?,
                ord: r.get(4)?,
                ord_st: r.get(5)?,
                deleted_st: r.get(6)?,
            },
            r.get::<_, i64>(7)?,
        ))
    })? {
        let (b, id) = r?;
        uid_by_id.insert(id, b.b.clone());
        s.books.push(b);
    }
    let mut q = conn.prepare("SELECT book, word, added_ms, st FROM vocab ORDER BY book, rowid")?;
    for r in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))? {
        let (book, w, at, st) = r?;
        if let Some(b) = uid_by_id.get(&book) {
            s.vocab.push((b.clone(), w, at, st));
        }
    }
    let mut q = conn.prepare("SELECT book, key, st FROM vocab_gone ORDER BY book, key")?;
    for r in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
        let (book, k, st) = r?;
        if let Some(b) = uid_by_id.get(&book) {
            s.vocab_gone.push((b.clone(), k, st));
        }
    }
    let mut q = conn.prepare("SELECT word, at_ms, st FROM history ORDER BY at_ms, rowid")?;
    s.history = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut q = conn.prepare("SELECT key, device, n, last_ms FROM counts_by ORDER BY key, device")?;
    s.counts = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    s.sentences = sentence_rows(conn, "")?;
    let mut q = conn.prepare("SELECT key, st FROM sentences_gone ORDER BY key")?;
    s.sentences_gone = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(s)
}

/// 把快照合并进本机(与应用操作同样的规则),游标取两者较大的。调用方放在一个事务里。
pub fn merge_snapshot(conn: &Connection, s: &Snapshot) -> rusqlite::Result<Changed> {
    let mut ch = Changed::default();
    let me = device(conn)?;
    let epoch_cur = meta_u64(conn, "sync_epoch")?;
    let history_ok = s.epoch >= epoch_cur;
    if s.epoch > epoch_cur {
        clear_history(conn, s.epoch)?;
        ch.history = true;
        ch.counts = true;
    }
    for b in &s.books {
        if let Some(del) = &b.deleted_st {
            if let Applied::Done(x) = apply_op(conn, "", del, &Op::BookDelete { b: b.b.clone() })? {
                ch.add(x);
            }
            continue;
        }
        if let Applied::Done(x) = apply_op(conn, "", &b.name_st, &Op::BookCreate { b: b.b.clone(), name: b.name.clone(), created: b.created })? {
            ch.add(x);
        }
        if !b.ord_st.is_empty()
            && let Applied::Done(x) = apply_op(conn, "", &b.ord_st, &Op::BookMove { b: b.b.clone(), ord: b.ord.clone() })?
        {
            ch.add(x);
        }
    }
    for (b, w, at, st) in &s.vocab {
        if let Some(r) = book_by_uid(conn, b)?
            && !r.deleted
        {
            vocab_add(conn, r.id, w, *at, st, &mut ch)?;
        }
    }
    for (b, k, st) in &s.vocab_gone {
        if let Some(r) = book_by_uid(conn, b)?
            && !r.deleted
        {
            vocab_remove(conn, r.id, k, st, &mut ch)?;
        }
    }
    for (t, tr, at, st) in &s.sentences {
        sentence_add(conn, t, tr, *at, st, &mut ch)?;
    }
    for (k, st) in &s.sentences_gone {
        sentence_remove(conn, k, st, &mut ch)?;
    }
    if history_ok {
        for (w, at, st) in &s.history {
            history_put(conn, w, *at, st, &mut ch)?;
        }
        for (k, dev, n, last) in &s.counts {
            let old: i64 = conn
                .query_row("SELECT n FROM counts_by WHERE key = ?1 AND device = ?2", params![k, dev], |r| r.get(0))
                .optional()?
                .unwrap_or(0);
            if (*n as i64) > old {
                conn.execute(
                    "INSERT INTO counts_by (key, device, n, last_ms) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(key, device) DO UPDATE SET n = excluded.n, last_ms = max(last_ms, excluded.last_ms)",
                    params![k, dev, *n as i64, last],
                )?;
                count_add(conn, k, *n as i64 - old, *last)?;
                ch.counts = true;
            }
        }
    }
    for (dev, seq) in &s.vector {
        if *dev == me {
            continue;
        }
        let mut c = cursor(conn, dev)?;
        if *seq > c.seq {
            c.seq = *seq;
            c.chunk = 0;
            c.rev.clear();
            set_cursor(conn, &c)?;
        }
    }
    let h = hlc::observe(meta_u64(conn, "sync_hlc")?, s.hlc);
    meta_set(conn, "sync_hlc", &h.to_string())?;
    ch.add(retry_parked(conn)?);
    Ok(ch)
}

// ---------------------------------------------------------------- 首次连接

/// 云端的状态:最新的快照和之后各设备的操作
#[derive(Debug, Clone, Default)]
pub struct Cloud {
    pub snapshot: Option<Snapshot>,
    /// (设备, 这批所在的最后一个块, 它的 rev, 操作)
    pub logs: Vec<(String, u64, String, Vec<Entry>)>,
}

/// 首次合并的结果(设置页显示)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MergeReport {
    pub local_words: u64,
    pub cloud_words: u64,
    pub merged_words: u64,
    pub merged_history: u64,
}

fn count(conn: &Connection, sql: &str) -> rusqlite::Result<u64> {
    Ok(conn.query_row(sql, [], |r| r.get::<_, i64>(0))? as u64)
}

const LIVE_WORDS: &str = "SELECT count(*) FROM vocab JOIN books ON books.id = vocab.book WHERE books.deleted_st IS NULL";

/// 首次连接(12.11):本机已有的数据与云端的合并,不丢数据。调用方放在一个事务里。
/// 本机的生词本编号不变(当前生词本不受影响);同名的本子合成一本。
pub fn first_merge(conn: &Connection, me: &str, account: &str, cloud: &Cloud, now_ms: i64) -> rusqlite::Result<MergeReport> {
    conn.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
    // 1. 本机的状态
    type LocalBook = (i64, String, i64, i64, Vec<(String, i64)>);
    let mut books: Vec<LocalBook> = Vec::new();
    {
        let mut q = conn.prepare("SELECT id, name, created_ms, pos FROM books WHERE deleted_st IS NULL ORDER BY pos, id")?;
        let metas: Vec<(i64, String, i64, i64)> =
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut w = conn.prepare("SELECT word, added_ms FROM vocab WHERE book = ?1 ORDER BY added_ms, rowid")?;
        for (id, name, created, pos) in metas {
            let words = w.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            books.push((id, name, created, pos, words));
        }
    }
    let local_words = books.iter().map(|b| b.4.len() as u64).sum();
    let history: Vec<(String, i64)> = {
        let mut q = conn.prepare("SELECT word, at_ms FROM history ORDER BY at_ms, rowid")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let counts: Vec<(String, i64, i64)> = {
        let mut q = conn.prepare("SELECT key, n, last_ms FROM counts ORDER BY key")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let sentences = sentence_rows(conn, "")?;

    // 2. 清空同步的表(当前生词本、next_id 留着)
    conn.execute_batch(
        "DELETE FROM vocab; DELETE FROM vocab_gone; DELETE FROM books; DELETE FROM history; DELETE FROM counts;
         DELETE FROM counts_by; DELETE FROM sentences; DELETE FROM sentences_gone;
         DELETE FROM sync_outbox; DELETE FROM sync_cursor; DELETE FROM sync_parked;",
    )?;
    let hlc_keep = meta_u64(conn, "sync_hlc")?.max(hlc::from_ms(now_ms));
    for (k, v) in [
        ("sync_device", me.to_string()),
        ("sync_account", account.to_string()),
        ("sync_seq", "0".into()),
        ("sync_epoch", "0".into()),
        ("sync_hlc", hlc_keep.to_string()),
        ("sync_chunk", "0".into()),
        ("sync_chunk_rev", String::new()),
        ("next_remote_id", REMOTE_ID_BASE.to_string()),
    ] {
        meta_set(conn, k, &v)?;
    }
    set_link(conn, Link::Connected)?;

    // 3. 云端
    if let Some(s) = &cloud.snapshot {
        merge_snapshot(conn, s)?;
    }
    for (dev, chunk, rev, entries) in &cloud.logs {
        if dev == me {
            continue;
        }
        let from = cursor(conn, dev)?.seq;
        let fresh: Vec<Entry> = entries.iter().filter(|e| e.s > from).cloned().collect();
        apply_remote(conn, dev, &fresh, *chunk, rev)?;
    }
    let cloud_words = count(conn, LIVE_WORDS)?;

    // 4. 本机的数据变成导入操作
    let cloud_books: Vec<(i64, String)> = {
        let mut q = conn.prepare("SELECT id, name FROM books WHERE deleted_st IS NULL ORDER BY pos, id")?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let norm = |s: &str| s.trim().to_lowercase();
    let mut claimed: Vec<i64> = Vec::new();
    for (id, name, created, pos, words) in &books {
        let uid = match cloud_books.iter().find(|(cid, cn)| !claimed.contains(cid) && norm(cn) == norm(name)) {
            Some((cid, _)) => {
                claimed.push(*cid);
                // 云端这本改用本机的编号
                conn.execute("UPDATE books SET id = ?2 WHERE id = ?1", params![cid, id])?;
                conn.execute("UPDATE vocab SET book = ?2 WHERE book = ?1", params![cid, id])?;
                conn.execute("UPDATE vocab_gone SET book = ?2 WHERE book = ?1", params![cid, id])?;
                conn.query_row("SELECT uid FROM books WHERE id = ?1", [id], |r| r.get::<_, String>(0))?
            }
            None => {
                let by_name = format!("n:{}", name.trim());
                let uid = if book_by_uid(conn, &by_name)?.is_some() { format!("{me}-{id}") } else { by_name };
                conn.execute(
                    "INSERT INTO books (id, name, created_ms, pos, uid) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![id, name, created, pos, uid],
                )?;
                record(conn, Op::BookCreate { b: uid.clone(), name: name.clone(), created: *created }, now_ms)?;
                uid
            }
        };
        for (w, at) in words {
            let present: bool = conn
                .query_row("SELECT 1 FROM vocab WHERE book = ?1 AND key = ?2", params![id, key_of(w)], |_| Ok(true))
                .optional()?
                .is_some();
            if !present {
                record(conn, Op::VocabAdd { b: uid.clone(), w: w.clone(), at: *at }, now_ms)?;
            }
        }
    }
    let epoch = meta_u64(conn, "sync_epoch")?;
    for (w, at) in &history {
        record(conn, Op::HistoryPut { w: w.clone(), at: *at, e: epoch }, now_ms)?;
    }
    for (k, n, last) in &counts {
        if *n > 0 {
            record(conn, Op::CountBump { k: k.clone(), at: *last, e: epoch, n: *n as u64 }, now_ms)?;
        }
    }
    // 云端已有的句子保留云端的译文和时间
    for (t, tr, at, _) in sentences {
        let present = conn.query_row("SELECT 1 FROM sentences WHERE key = ?1", [sentence_key(&t)], |_| Ok(())).optional()?.is_some();
        if !present {
            record(conn, Op::SentenceAdd { t, tr, at }, now_ms)?;
        }
    }
    Ok(MergeReport {
        local_words,
        cloud_words,
        merged_words: count(conn, LIVE_WORDS)?,
        merged_history: count(conn, "SELECT count(*) FROM history")?,
    })
}

#[cfg(test)]
pub(crate) mod testdb {
    use super::*;

    /// 与 app 的 v1 相同的表(测试用)
    pub const SCHEMA_V1: &str = "
CREATE TABLE meta    (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE history (key TEXT PRIMARY KEY, word TEXT NOT NULL, at_ms INTEGER NOT NULL);
CREATE INDEX history_at ON history(at_ms);
CREATE TABLE counts  (key TEXT PRIMARY KEY, n INTEGER NOT NULL, last_ms INTEGER NOT NULL);
CREATE TABLE books   (id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_ms INTEGER NOT NULL, pos INTEGER NOT NULL);
CREATE TABLE vocab   (book INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
                      key TEXT NOT NULL, word TEXT NOT NULL, added_ms INTEGER NOT NULL,
                      PRIMARY KEY (book, key));
";

    pub fn open() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        c.execute_batch(SCHEMA_V1).unwrap();
        upgrade_v2(&c).unwrap();
        init_sentences(&c).unwrap();
        c.execute("INSERT INTO books (id, name, created_ms, pos) VALUES (1, '默认生词本', 1, 0)", []).unwrap();
        meta_set(&c, "next_id", "2").unwrap();
        c
    }
}

#[cfg(test)]
mod tests {
    use super::testdb::open;
    use super::*;

    fn words(c: &Connection, book: i64) -> Vec<String> {
        let mut q = c.prepare("SELECT word FROM vocab WHERE book = ?1 ORDER BY key").unwrap();
        q.query_map([book], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    fn connect(c: &Connection, me: &str) {
        let tx = c.unchecked_transaction().unwrap();
        first_merge(&tx, me, "acct", &Cloud::default(), 1000).unwrap();
        tx.commit().unwrap();
    }

    /// 把 a 待上传的操作当作 b 收到的
    fn deliver(from: &Connection, to: &Connection) {
        let dev = device(from).unwrap();
        let start = cursor(to, &dev).unwrap().seq;
        let entries: Vec<Entry> = outbox(from)
            .unwrap()
            .into_iter()
            .filter_map(|r| if let Parsed::Ok(e) = parse_line(&r.body) { Some(e) } else { None })
            .filter(|e| e.s > start)
            .collect();
        apply_remote(to, &dev, &entries, 1, "r").unwrap();
    }

    #[test]
    fn never_connected_is_plain() {
        let c = open();
        assert!(!apply_local(&c, &Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 }, 10).unwrap());
        assert_eq!(words(&c, 1), ["go"]);
        assert_eq!(pending_count(&c).unwrap(), 0);
    }

    #[test]
    fn local_ops_recorded_and_converge() {
        let a = open();
        let b = open();
        connect(&a, "aaaa");
        connect(&b, "bbbb");
        // 两台的默认生词本按名称得到同一个编号
        assert_eq!(
            a.query_row("SELECT uid FROM books WHERE id = 1", [], |r| r.get::<_, String>(0)).unwrap(),
            "n:默认生词本"
        );
        apply_local(&a, &Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 }, 2000).unwrap();
        apply_local(&b, &Local::VocabAdd { book: 1, word: "abandon".into(), at_ms: 6 }, 2000).unwrap();
        apply_local(&b, &Local::HistoryPut { word: "Apple".into(), at_ms: 7 }, 2001).unwrap();
        apply_local(&a, &Local::HistoryPut { word: "apple".into(), at_ms: 9 }, 2002).unwrap();
        apply_local(&a, &Local::CountBump { key: "apple".into(), at_ms: 9 }, 2002).unwrap();
        apply_local(&b, &Local::CountBump { key: "apple".into(), at_ms: 7 }, 2002).unwrap();
        deliver(&a, &b);
        deliver(&b, &a);
        for c in [&a, &b] {
            assert_eq!(words(c, 1), ["abandon", "go"]);
            let (w, at): (String, i64) = c.query_row("SELECT word, at_ms FROM history", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!((w.as_str(), at), ("apple", 9));
            let n: i64 = c.query_row("SELECT n FROM counts WHERE key = 'apple'", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 2);
        }
        // 重复收到不变
        deliver(&a, &b);
        let n: i64 = b.query_row("SELECT n FROM counts WHERE key = 'apple'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn remove_and_readd_last_writer_wins() {
        let a = open();
        let b = open();
        connect(&a, "aaaa");
        connect(&b, "bbbb");
        apply_local(&a, &Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 }, 2000).unwrap();
        deliver(&a, &b);
        // b 先删,a 后来又删了再加
        apply_local(&b, &Local::VocabRemove { book: 1, keys: vec!["go".into()] }, 3000).unwrap();
        apply_local(&a, &Local::VocabRemove { book: 1, keys: vec!["go".into()] }, 3001).unwrap();
        apply_local(&a, &Local::VocabAdd { book: 1, word: "Go".into(), at_ms: 3002 }, 3002).unwrap();
        deliver(&b, &a);
        deliver(&a, &b);
        assert_eq!(words(&a, 1), ["Go"]);
        assert_eq!(words(&b, 1), ["Go"]);
    }

    /// (原文, 译文),从旧到新
    fn sentences(c: &Connection) -> Vec<(String, String)> {
        sentence_rows(c, "").unwrap().into_iter().map(|(t, tr, ..)| (t, tr)).collect()
    }

    fn say(text: &str, translation: &str, at_ms: i64) -> Local {
        Local::SentenceAdd { text: text.into(), translation: translation.into(), at_ms }
    }

    #[test]
    fn sentences_sync_and_last_writer_wins() {
        let a = open();
        let b = open();
        // 连接之前各自收藏的,连接后都在;同一句保留云端的
        apply_local(&a, &say("How are you?", "你好吗?", 1), 10).unwrap();
        apply_local(&b, &say("how are  you?", "你怎么样?", 2), 10).unwrap();
        apply_local(&b, &say("See you.", "再见。", 3), 10).unwrap();
        connect(&a, "aaaa");
        let entries: Vec<Entry> =
            outbox(&a).unwrap().iter().filter_map(|r| if let Parsed::Ok(e) = parse_line(&r.body) { Some(e) } else { None }).collect();
        let tx = b.unchecked_transaction().unwrap();
        first_merge(&tx, "bbbb", "acct", &Cloud { snapshot: None, logs: vec![("aaaa".into(), 1, "r".into(), entries)] }, 1000).unwrap();
        tx.commit().unwrap();
        deliver(&b, &a);
        let both = [("How are you?".to_string(), "你好吗?".to_string()), ("See you.".to_string(), "再见。".to_string())];
        assert_eq!(sentences(&a), both);
        assert_eq!(sentences(&b), both);
        // b 取消,a 之后又取消再收藏:后做的为准
        let gone = Local::SentenceRemove { key: "how are you?".into() };
        assert!(apply_local(&b, &gone, 3000).unwrap(), "记了操作");
        apply_local(&a, &gone, 3001).unwrap();
        apply_local(&a, &say("How are you?", "您好吗?", 3002), 3002).unwrap();
        deliver(&b, &a);
        deliver(&a, &b);
        assert_eq!(sentences(&a), [("See you.".to_string(), "再见。".to_string()), ("How are you?".to_string(), "您好吗?".to_string())]);
        assert_eq!(sentences(&b), sentences(&a));
        // 清空历史不影响句子;丢掉同步状态也不影响
        apply_local(&a, &Local::HistoryClear, 4000).unwrap();
        reset(&a).unwrap();
        assert_eq!(sentences(&a).len(), 2);
    }

    #[test]
    fn sentences_in_snapshot() {
        let a = open();
        let b = open();
        connect(&a, "aaaa");
        assert_eq!(build_snapshot(&a).unwrap().format(), crate::FORMAT_BASE, "没收藏过句子:旧版本也能读");
        apply_local(&a, &say("How are you?", "你好吗?", 1), 2000).unwrap();
        apply_local(&a, &say("See you.", "再见。", 2), 2001).unwrap();
        apply_local(&a, &Local::SentenceRemove { key: "see you.".into() }, 2002).unwrap();
        let snap = build_snapshot(&a).unwrap();
        assert_eq!(snap.format(), crate::FORMAT_SENTENCES);
        let snap: Snapshot = serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
        connect(&b, "bbbb");
        assert!(merge_snapshot(&b, &snap).unwrap().sentences);
        assert_eq!(sentences(&b), sentences(&a));
        assert!(!merge_snapshot(&b, &snap).unwrap().any(), "再合并一次不变");
        // 取消收藏的印记也在快照里:更早的收藏不会让它回来
        let mut ch = Changed::default();
        sentence_add(&b, "See you.", "再见。", 2, &hlc::stamp(1, "cccc"), &mut ch).unwrap();
        assert!(!ch.any());
        // 旧版本的快照没有这两项
        let mut v = serde_json::to_value(&snap).unwrap();
        v.as_object_mut().unwrap().retain(|k, _| !k.starts_with("sentences"));
        assert!(serde_json::from_value::<Snapshot>(v).unwrap().sentences.is_empty());
    }

    /// 句子能同步之前就收藏了、也已经连接了:打开数据库时补上印记这一列,补记成操作,只补一次
    #[test]
    fn sentences_from_before_sync_are_adopted() {
        let a = open();
        let b = open();
        a.execute_batch(
            "DROP TABLE sentences; DROP TABLE sentences_gone;
             CREATE TABLE sentences (key TEXT PRIMARY KEY, text TEXT NOT NULL, translation TEXT NOT NULL, added_ms INTEGER NOT NULL);
             INSERT INTO sentences VALUES ('see you.', 'See you.', '再见。', 5);",
        )
        .unwrap();
        init_sentences(&a).unwrap();
        assert_eq!(adopt_sentences(&a, 10).unwrap(), 0, "没连接过:等首次连接时导入");
        connect(&a, "aaaa");
        a.execute_batch("INSERT INTO sentences (key, text, translation, added_ms) VALUES ('go on.', 'Go on.', '继续。', 6);").unwrap();
        assert_eq!(adopt_sentences(&a, 2000).unwrap(), 1);
        assert_eq!(adopt_sentences(&a, 2001).unwrap(), 0);
        connect(&b, "bbbb");
        deliver(&a, &b);
        assert_eq!(sentences(&b), [("See you.".to_string(), "再见。".to_string()), ("Go on.".to_string(), "继续。".to_string())]);
    }

    #[test]
    fn delete_book_wins_and_parked() {
        let a = open();
        let b = open();
        let c = open();
        connect(&a, "aaaa");
        connect(&b, "bbbb");
        connect(&c, "cccc");
        apply_local(&a, &Local::BookCreate { id: 2, name: "考研".into(), created: 10, pos: 1 }, 2000).unwrap();
        deliver(&a, &b);
        let bid: i64 = b.query_row("SELECT id FROM books WHERE uid = 'aaaa-2'", [], |r| r.get(0)).unwrap();
        assert!(bid as u64 >= REMOTE_ID_BASE);
        apply_local(&b, &Local::VocabAdd { book: bid as u64, word: "x".into(), at_ms: 1 }, 5000).unwrap();
        apply_local(&a, &Local::BookDelete { id: 2 }, 4000).unwrap();
        // c 先收到 b 的加词(生词本还不知道 → 暂存),再收到 a 的
        deliver(&b, &c);
        assert_eq!(info(&c).unwrap().parked, 1);
        deliver(&a, &c);
        assert_eq!(info(&c).unwrap().parked, 0);
        deliver(&a, &b);
        for x in [&b, &c] {
            let live: i64 = x.query_row("SELECT count(*) FROM books WHERE deleted_st IS NULL", [], |r| r.get(0)).unwrap();
            assert_eq!(live, 1);
            assert_eq!(count(x, LIVE_WORDS).unwrap(), 0);
        }
    }

    #[test]
    fn clear_by_epoch() {
        let a = open();
        let b = open();
        connect(&a, "aaaa");
        connect(&b, "bbbb");
        apply_local(&b, &Local::HistoryPut { word: "late".into(), at_ms: 99 }, 9000).unwrap();
        apply_local(&b, &Local::CountBump { key: "late".into(), at_ms: 99 }, 9000).unwrap();
        apply_local(&a, &Local::HistoryClear, 2000).unwrap();
        deliver(&a, &b);
        deliver(&b, &a);
        for x in [&a, &b] {
            assert_eq!(count(x, "SELECT count(*) FROM history").unwrap(), 0);
            assert_eq!(count(x, "SELECT count(*) FROM counts").unwrap(), 0);
        }
        apply_local(&b, &Local::HistoryPut { word: "after".into(), at_ms: 100 }, 9001).unwrap();
        deliver(&b, &a);
        assert_eq!(count(&a, "SELECT count(*) FROM history").unwrap(), 1);
    }

    #[test]
    fn first_merge_keeps_both() {
        // 第一台:已有数据,先连
        let a = open();
        apply_local(&a, &Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 }, 10).unwrap();
        apply_local(&a, &Local::HistoryPut { word: "go".into(), at_ms: 5 }, 10).unwrap();
        apply_local(&a, &Local::CountBump { key: "go".into(), at_ms: 5 }, 10).unwrap();
        connect(&a, "aaaa");
        // 默认生词本、go、历史、次数
        assert_eq!(pending_count(&a).unwrap(), 4);
        // 第二台:也有数据,还有一本"考研"
        let b = open();
        apply_local(&b, &Local::BookCreate { id: 2, name: "考研".into(), created: 3, pos: 1 }, 10).unwrap();
        apply_local(&b, &Local::VocabAdd { book: 1, word: "abandon".into(), at_ms: 6 }, 10).unwrap();
        apply_local(&b, &Local::VocabAdd { book: 2, word: "thesis".into(), at_ms: 7 }, 10).unwrap();
        apply_local(&b, &Local::CountBump { key: "go".into(), at_ms: 8 }, 10).unwrap();
        apply_local(&b, &Local::SetCurrent(2), 10).unwrap();
        let entries: Vec<Entry> =
            outbox(&a).unwrap().iter().filter_map(|r| if let Parsed::Ok(e) = parse_line(&r.body) { Some(e) } else { None }).collect();
        let cloud = Cloud { snapshot: None, logs: vec![("aaaa".into(), 1, "r".into(), entries)] };
        let tx = b.unchecked_transaction().unwrap();
        let rep = first_merge(&tx, "bbbb", "acct", &cloud, 20).unwrap();
        tx.commit().unwrap();
        assert_eq!(rep, MergeReport { local_words: 2, cloud_words: 1, merged_words: 3, merged_history: 1 });
        assert_eq!(words(&b, 1), ["abandon", "go"]);
        assert_eq!(words(&b, 2), ["thesis"]);
        assert_eq!(meta_get(&b, "current_book").unwrap().as_deref(), Some("2"));
        let n: i64 = b.query_row("SELECT n FROM counts WHERE key = 'go'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // a 收到 b 的导入后两边一致
        deliver(&b, &a);
        assert_eq!(words(&a, 1), ["abandon", "go"]);
        let kaoyan: i64 = a.query_row("SELECT id FROM books WHERE uid = 'n:考研'", [], |r| r.get(0)).unwrap();
        assert_eq!(words(&a, kaoyan), ["thesis"]);
        let n: i64 = a.query_row("SELECT n FROM counts WHERE key = 'go'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn snapshot_roundtrip_merges() {
        let a = open();
        let b = open();
        connect(&a, "aaaa");
        apply_local(&a, &Local::VocabAdd { book: 1, word: "go".into(), at_ms: 5 }, 2000).unwrap();
        apply_local(&a, &Local::VocabRemove { book: 1, keys: vec!["go".into()] }, 2001).unwrap();
        apply_local(&a, &Local::VocabAdd { book: 1, word: "up".into(), at_ms: 6 }, 2002).unwrap();
        apply_local(&a, &Local::CountBump { key: "up".into(), at_ms: 6 }, 2003).unwrap();
        apply_local(&a, &Local::CountBump { key: "up".into(), at_ms: 7 }, 2004).unwrap();
        let snap = build_snapshot(&a).unwrap();
        let json = serde_json::to_string(&snap).unwrap();
        let snap: Snapshot = serde_json::from_str(&json).unwrap();
        let tx = b.unchecked_transaction().unwrap();
        first_merge(&tx, "bbbb", "acct", &Cloud { snapshot: Some(snap.clone()), logs: vec![] }, 3000).unwrap();
        tx.commit().unwrap();
        assert_eq!(words(&b, 1), ["up"]);
        let n: i64 = b.query_row("SELECT n FROM counts WHERE key = 'up'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        assert_eq!(cursor(&b, "aaaa").unwrap().seq, 6);
        // 同一个快照再合并一次:不变
        merge_snapshot(&b, &snap).unwrap();
        let n: i64 = b.query_row("SELECT n FROM counts WHERE key = 'up'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // 快照之后 a 的操作照常应用;快照已包含的被游标挡住
        apply_local(&a, &Local::CountBump { key: "up".into(), at_ms: 8 }, 2005).unwrap();
        deliver(&a, &b);
        let n: i64 = b.query_row("SELECT n FROM counts WHERE key = 'up'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3);
    }

    #[test]
    fn fingerprint_changes_device() {
        let c = testdb::open();
        assert!(!check_fingerprint(&c, "pc-1", "x").unwrap(), "第一次只记下");
        meta_set(&c, "sync_device", "aaaa").unwrap();
        set_link(&c, Link::Connected).unwrap();
        assert!(!check_fingerprint(&c, "pc-1", "x").unwrap());
        assert!(check_fingerprint(&c, "pc-2", "bbbb").unwrap());
        assert_eq!(device(&c).unwrap(), "bbbb");
        assert_eq!(take_notice(&c).unwrap().as_deref(), Some("copied"));
        assert_eq!(take_notice(&c).unwrap(), None);
        assert!(!check_fingerprint(&c, "pc-2", "cccc").unwrap());
    }

    #[test]
    fn reidentify_renumbers_pending() {
        let a = open();
        connect(&a, "aaaa");
        apply_local(&a, &Local::HistoryPut { word: "x".into(), at_ms: 1 }, 2000).unwrap();
        apply_local(&a, &Local::HistoryPut { word: "y".into(), at_ms: 2 }, 2000).unwrap();
        let before = info(&a).unwrap().seq;
        // 前两条已经上传了
        mark_uploaded(&a, 2, 1, "r", true).unwrap();
        reidentify(&a, "zzzz").unwrap();
        assert_eq!(device(&a).unwrap(), "zzzz");
        assert_eq!(cursor(&a, "aaaa").unwrap().seq, 2);
        assert_eq!(info(&a).unwrap().seq, before - 2);
        let rows = outbox(&a).unwrap();
        assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), (1..=rows.len() as u64).collect::<Vec<_>>());
    }

    /// 可视的状态(比较用):生词本(名称 → 词)、历史、次数、句子
    type Visible = (Vec<(String, Vec<(String, i64)>)>, Vec<(String, i64)>, Vec<(String, i64)>, Vec<SentenceRow>);

    fn visible(c: &Connection) -> Visible {
        let mut q = c.prepare("SELECT id, uid, name FROM books WHERE deleted_st IS NULL ORDER BY uid").unwrap();
        let books: Vec<(i64, String, String)> =
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let mut w = c.prepare("SELECT word, added_ms FROM vocab WHERE book = ?1 ORDER BY key").unwrap();
        let books = books
            .into_iter()
            .map(|(id, uid, name)| {
                (format!("{uid}:{name}"), w.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap())
            })
            .collect();
        let mut q = c.prepare("SELECT word, at_ms FROM history ORDER BY key").unwrap();
        let hist = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let mut q = c.prepare("SELECT key, n FROM counts ORDER BY key").unwrap();
        let counts = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let mut said = sentence_rows(c, "").unwrap();
        said.sort();
        (books, hist, counts, said)
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// 三台电脑随机改、随机交错地收到别人的操作(每台的顺序不变),最后三台完全一样(F-04)
    #[test]
    fn random_convergence() {
        const WORDS: [&str; 6] = ["go", "Go", "up", "apple", "Apple", "x"];
        for seed in 1..=200u64 {
            let mut rng = Lcg(seed);
            let devs = ["aaaa", "bbbb", "cccc"];
            let dbs: Vec<Connection> = devs.iter().map(|_| open()).collect();
            for (c, d) in dbs.iter().zip(devs) {
                connect(c, d);
            }
            let mut now = 10_000i64;
            for _ in 0..40 {
                let i = rng.next(3) as usize;
                let c = &dbs[i];
                now += rng.next(5) as i64;
                let live: Vec<i64> = {
                    let mut q = c.prepare("SELECT id FROM books WHERE deleted_st IS NULL ORDER BY id").unwrap();
                    q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
                };
                if live.is_empty() {
                    // 别的电脑把这台的本子都删了:新建一本
                    let next: u64 = meta_get(c, "next_id").unwrap().unwrap().parse().unwrap();
                    apply_local(c, &Local::BookCreate { id: next, name: "new".into(), created: now, pos: 0 }, now).unwrap();
                    continue;
                }
                let book = live[rng.next(live.len() as u64) as usize] as u64;
                let w = WORDS[rng.next(WORDS.len() as u64) as usize].to_string();
                let change = match rng.next(12) {
                    0 | 1 => Local::VocabAdd { book, word: w, at_ms: now },
                    2 => Local::VocabRemove { book, keys: vec![key_of(&w)] },
                    3 => Local::HistoryPut { word: w, at_ms: now - rng.next(20) as i64 },
                    4 => Local::CountBump { key: key_of(&w), at_ms: now },
                    5 => {
                        let next: u64 = meta_get(c, "next_id").unwrap().unwrap().parse().unwrap();
                        Local::BookCreate { id: next, name: format!("b{}", rng.next(3)), created: now, pos: 9 }
                    }
                    6 => Local::BookRename { id: book, name: format!("r{}", rng.next(3)) },
                    7 if live.len() > 1 => Local::BookDelete { id: book },
                    8 if rng.next(4) == 0 => Local::HistoryClear,
                    9 | 10 => say(&format!("Say {w}."), &format!("译{}", rng.next(3)), now),
                    11 => Local::SentenceRemove { key: format!("say {}.", key_of(&w)) },
                    _ => Local::HistoryPut { word: w, at_ms: now },
                };
                apply_local(c, &change, now).unwrap();
                // 有时把某台的一部分操作交给另一台
                if rng.next(3) == 0 {
                    let (f, t) = (rng.next(3) as usize, rng.next(3) as usize);
                    if f != t {
                        deliver(&dbs[f], &dbs[t]);
                    }
                }
            }
            for f in 0..3 {
                for t in 0..3 {
                    if f != t {
                        deliver(&dbs[f], &dbs[t]);
                    }
                }
            }
            let v0 = visible(&dbs[0]);
            for (k, c) in dbs.iter().enumerate().skip(1) {
                assert_eq!(visible(c), v0, "种子 {seed},第 {k} 台");
            }
            for c in &dbs {
                assert_eq!(info(c).unwrap().parked, 0, "种子 {seed}");
            }
        }
    }
}
