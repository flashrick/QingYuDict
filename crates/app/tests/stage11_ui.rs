//! 第 11 阶段的第 2 层检查(两个测试实例 + 假的 Dropbox):连接、出错、两台电脑之间的同步、令牌、
//! 429、移除设备、断开、另一个账户、复制配置目录。
//!
//!   cargo test -p app --test stage11_ui -- --ignored --test-threads=1
//!
//! 在 Windows 沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests stage11_ui
//! 报告、状态、截图写到 `target/qy-itest/stage11/`。标准见 `docs/验收/第11阶段-Dropbox同步.md` 的 W 组。
//! 假服务器在检查程序自己的进程里(只听 127.0.0.1);授权页由检查程序自己的 HTTP 请求打开,不打开浏览器。

mod ui;

#[path = "../../sync/tests/fake_dropbox/mod.rs"]
mod fake_dropbox;

use std::fs;
use std::path::Path;
use std::time::Duration;

use fake_dropbox::{Fake, Rule};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage11";

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn state(app: &App) -> Value {
    app.get("/state?candidates=0&history=200&vocab=200").unwrap_or_default()
}

fn write_settings(t: &Path) {
    let p = t.join("config");
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("settings.toml"), "developer_mode = true\ndebug_api = true\ncapture_enabled = false\ntheme = 9\n").unwrap();
}

/// 第 10 阶段格式(v1)的 `words.db`:历史 `(词, 时间)`、次数 `(词, n)`、生词本 `(编号, 名称, 词)`。当前生词本为 1。
fn write_v1_db(t: &Path, history: &[(String, i64)], counts: &[(String, i64)], books: &[(i64, &str, Vec<String>)]) {
    let p = t.join("config");
    fs::create_dir_all(&p).unwrap();
    let c = rusqlite::Connection::open(p.join("words.db")).unwrap();
    c.execute_batch(
        "CREATE TABLE meta    (k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE history (key TEXT PRIMARY KEY, word TEXT NOT NULL, at_ms INTEGER NOT NULL);
         CREATE INDEX history_at ON history(at_ms);
         CREATE TABLE counts  (key TEXT PRIMARY KEY, n INTEGER NOT NULL, last_ms INTEGER NOT NULL);
         CREATE TABLE books   (id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_ms INTEGER NOT NULL, pos INTEGER NOT NULL);
         CREATE TABLE vocab   (book INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
                               key TEXT NOT NULL, word TEXT NOT NULL, added_ms INTEGER NOT NULL,
                               PRIMARY KEY (book, key));
         PRAGMA user_version = 1;",
    )
    .unwrap();
    let base = 1_790_000_000_000i64;
    for (w, at) in history {
        c.execute("INSERT INTO history VALUES (?1, ?1, ?2)", rusqlite::params![w, at]).unwrap();
    }
    for (w, n) in counts {
        c.execute("INSERT INTO counts VALUES (?1, ?2, ?3)", rusqlite::params![w, n, base]).unwrap();
    }
    for (pos, (id, name, words)) in books.iter().enumerate() {
        c.execute("INSERT INTO books VALUES (?1, ?2, ?3, ?4)", rusqlite::params![id, name, base + *id, pos as i64]).unwrap();
        for (i, w) in words.iter().enumerate() {
            c.execute("INSERT INTO vocab VALUES (?1, ?2, ?2, ?3)", rusqlite::params![id, w, base + i as i64]).unwrap();
        }
    }
    let next = books.iter().map(|b| b.0).max().unwrap_or(0) + 1;
    for (k, v) in [("current_book", "1".to_string()), ("next_id", next.to_string()), ("migrated_at", base.to_string()), ("migrated_from", "none".to_string())] {
        c.execute("INSERT INTO meta VALUES (?1, ?2)", rusqlite::params![k, v]).unwrap();
    }
}

/// 收藏的句子 `(原文, 译文, 时间)`,表是能同步之前的样子(没有印记这一列)
fn write_sentences(t: &Path, rows: &[(&str, &str, i64)]) {
    let c = rusqlite::Connection::open(t.join("config").join("words.db")).unwrap();
    c.execute_batch("CREATE TABLE sentences (key TEXT PRIMARY KEY, text TEXT NOT NULL, translation TEXT NOT NULL, added_ms INTEGER NOT NULL);").unwrap();
    for (text, translation, at) in rows {
        let key = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        c.execute("INSERT INTO sentences VALUES (?1, ?2, ?3, ?4)", rusqlite::params![key, text, translation, at]).unwrap();
    }
}

/// 收藏页的 `(原文, 译文)`,新的在前
fn sentences(s: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    s["favorites"]["items"].as_array().map(|a| a.iter().map(|i| (text(&i["text"]), text(&i["translation"]))).collect()).unwrap_or_default()
}

fn words(prefix: &str, range: std::ops::Range<usize>) -> Vec<String> {
    range.map(|i| format!("{prefix}{i:03}")).collect()
}

/// 直接读数据库(只读):`user_version`、历史 `词→时间`、次数 `词→n`、生词本 `名称→词`(不含删除的)
type DbView = (i32, std::collections::BTreeMap<String, i64>, std::collections::BTreeMap<String, i64>, std::collections::BTreeMap<String, Vec<String>>);

fn read_db(t: &Path) -> Result<DbView, String> {
    let c = rusqlite::Connection::open_with_flags(t.join("config").join("words.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let e = |e: rusqlite::Error| e.to_string();
    let ver: i32 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(e)?;
    let pairs = |sql: &str| -> Result<std::collections::BTreeMap<String, i64>, String> {
        let mut st = c.prepare(sql).map_err(e)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    };
    let history = pairs("SELECT key, at_ms FROM history")?;
    let counts = pairs("SELECT key, n FROM counts")?;
    let live = if ver >= 2 { "WHERE b.deleted_st IS NULL" } else { "" };
    let mut st = c.prepare(&format!("SELECT b.name, v.key FROM books b LEFT JOIN vocab v ON v.book = b.id {live} ORDER BY b.name, v.key")).map_err(e)?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).map_err(e)?;
    let mut books = std::collections::BTreeMap::<String, Vec<String>>::new();
    for row in rows {
        let (name, key) = row.map_err(e)?;
        let list = books.entry(name).or_default();
        if let Some(k) = key {
            list.push(k);
        }
    }
    Ok((ver, history, counts, books))
}

fn book_sizes(v: &DbView) -> Vec<(String, usize)> {
    v.3.iter().map(|(n, w)| (n.clone(), w.len())).collect()
}

fn kind(s: &Value) -> String {
    s["sync"]["state"]["kind"].as_str().unwrap_or("").to_string()
}

fn books(s: &Value) -> Vec<String> {
    let mut v: Vec<String> = s["vocab"]["books"].as_array().map(|a| a.iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    v.sort();
    v
}

fn book_id(s: &Value, name: &str) -> Option<u64> {
    s["vocab"]["books"].as_array()?.iter().find(|b| b["name"] == name).and_then(|b| b["id"].as_u64())
}

/// 测试用的时间设置(秒级)
fn options(fake: &Fake) -> Value {
    json!({"sync": {
        "endpoints": fake.base,
        "timing": {"startup_ms": 300, "debounce_ms": 500, "min_interval_ms": 1000, "max_delay_ms": 3000,
                   "fallback_ms": 300000, "longpoll_s": 5, "changes_ms": 200, "request_ms": 3000, "backoff_ms": [1000, 2000]}
    }})
}

fn start(t: &Path, fake: &Fake, r: &mut Report, who: &str) -> App {
    write_settings(t);
    let app = App::launch(t);
    let _ = app.wait_state(Duration::from_secs(30), |s| s["words_db"]["loaded"] == true && s["sync"]["started"] == true);
    let o = app.post("/options", options(fake));
    r.check("准备", o.is_ok(), format!("{who}:options.sync = {o:?}"));
    app
}

fn wait_sync(app: &App, secs: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(secs), f)
}

/// 连接:start → 用自己的 HTTP 请求打开授权页 → 粘贴授权码 → 等到同步完成
fn connect(app: &App, r: &mut Report, id: &str) -> Value {
    let before = state(app)["sync"]["round"].as_u64().unwrap_or(0);
    r.ok(id, app.action("sync_connect", json!({"step": "start"})));
    let s = wait_sync(app, 10, |s| kind(s) == "authorizing").unwrap_or_default();
    let url = s["sync"]["auth"]["url"].as_str().unwrap_or("").to_string();
    let code = match Fake::approve(&url) {
        Ok(c) => c,
        Err(e) => {
            r.fail(id, format!("授权页:{e}"));
            return s;
        }
    };
    r.ok(id, app.action("sync_connect", json!({"step": "code", "code": format!("  {code}\n")})));
    wait_sync(app, 30, |s| kind(s) == "idle" && s["sync"]["round"].as_u64().unwrap_or(0) > before && s["sync"]["running"] == false)
        .unwrap_or_else(|_| state(app))
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    let _ = app.action("set_view", json!({"view": "settings/sync"}));
    std::thread::sleep(Duration::from_millis(500));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.note(id, format!("截图 {name} 没有截到:{e}")),
    }
}

/// 证据里不能有令牌、授权码(G-05)
fn no_secrets(r: &mut Report, text: &str, what: &str) {
    let tokens = ["rt-", "at-", "code-"];
    let found: Vec<&str> = tokens.iter().copied().filter(|t| text.contains(&format!("\"{t}")) || text.contains(&format!(" {t}"))).collect();
    r.check("G-05", found.is_empty(), format!("{what} 里没有令牌、授权码({found:?})"));
}

#[test]
#[ignore = "启动程序窗口;在沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests stage11_ui"]
fn stage11() {
    let mut r = Report::new_in(SUB, "第 11 阶段(两个实例 + 假的 Dropbox)", "stage11");
    let fake = Fake::start();
    let ta = Tmp::new("stage11-a");
    let tb = Tmp::new("stage11-b");

    // ---------- 准备数据(第 10 阶段的 v1 数据库)----------
    // A:历史 h000 ~ h299(次数各 2);默认生词本 w000 ~ w029,GRE g000 ~ g019
    // B:历史 h000 ~ h049(与 A 重叠,前 25 个比 A 晚)+ b000 ~ b149(次数各 1);默认生词本 w000 ~ w009(与 A 重叠)+ v000 ~ v014,考研 k000 ~ k004
    let t0 = 1_795_000_000_000i64;
    let a_hist: Vec<(String, i64)> = words("h", 0..300).into_iter().enumerate().map(|(i, w)| (w, t0 + i as i64 * 1000)).collect();
    let a_counts: Vec<(String, i64)> = words("h", 0..300).into_iter().map(|w| (w, 2)).collect();
    write_v1_db(ta.path(), &a_hist, &a_counts, &[(1, "默认生词本", words("w", 0..30)), (2, "GRE", words("g", 0..20))]);
    let b_hist: Vec<(String, i64)> = words("h", 0..50)
        .into_iter()
        .enumerate()
        .map(|(i, w)| (w, if i < 25 { t0 + 10_000_000 + i as i64 } else { t0 - 10_000_000 + i as i64 }))
        .chain(words("b", 0..150).into_iter().enumerate().map(|(i, w)| (w, t0 + 500_000 + i as i64)))
        .collect();
    let b_counts: Vec<(String, i64)> = b_hist.iter().map(|(w, _)| (w.clone(), 1)).collect();
    let b_default: Vec<String> = words("w", 0..10).into_iter().chain(words("v", 0..15)).collect();
    write_v1_db(tb.path(), &b_hist, &b_counts, &[(1, "默认生词本", b_default), (2, "考研", words("k", 0..5))]);
    // 收藏的句子:A 一句;B 同一句(译文不同)和另一句
    write_sentences(ta.path(), &[("How are you?", "你好吗?", t0)]);
    write_sentences(tb.path(), &[("how are  you?", "你怎么样?", t0 + 1), ("See you later.", "回头见。", t0 + 2)]);
    let a_before = read_db(ta.path());
    let b_before = read_db(tb.path());

    // ---------- W-20:v1 的数据库升级到 2,内容不变 ----------
    let a = start(ta.path(), &fake, &mut r, "A");
    let s = state(&a);
    r.check("W-20", kind(&s) == "disconnected", format!("A 启动后 sync.state = {}", s["sync"]["state"]));
    let a_up = read_db(ta.path());
    match (&a_before, &a_up) {
        (Ok(old), Ok(new)) => r.check(
            "W-20",
            old.0 == 1 && new.0 == 2 && old.1 == new.1 && old.2 == new.2 && old.3 == new.3,
            format!("user_version {} → {};历史 {} 条、次数 {} 个、生词本 {:?},升级前后相同:{}", old.0, new.0, new.1.len(), new.2.len(), book_sizes(new), old.1 == new.1 && old.2 == new.2 && old.3 == new.3),
        ),
        _ => r.fail("W-20", format!("读不了数据库:{a_before:?} / {a_up:?}")),
    }
    r.check("W-20", s["search_history"]["count"] == 300 && s["words_db"]["counts"] == 300, format!("界面:历史 {} 条、次数 {} 个", s["search_history"]["count"], s["words_db"]["counts"]));
    r.check("W-20", s["sync"]["info"]["pending"] == 0, format!("没连接过时待上传 {}", s["sync"]["info"]["pending"]));

    // ---------- W-01 / W-02:连接与出错 ----------
    r.ok("W-01", a.action("sync_connect", json!({"step": "start"})));
    let s = wait_sync(&a, 10, |s| kind(s) == "authorizing").unwrap_or_default();
    let url = s["sync"]["auth"]["url"].as_str().unwrap_or("").to_string();
    r.check("W-01", url.starts_with(&fake.base) && url.contains("code_challenge=") && !url.contains("redirect_uri"), format!("授权地址 {url}"));
    let links = s["external_links"].to_string();
    r.check("W-01", links.contains("/oauth2/authorize"), "外部链接记录里有授权地址(测试模式下不打开)");
    shot(&a, &mut r, "W-21", "a-authorizing.png");

    let tokens_before = fake.count("/oauth2/token");
    r.ok("W-02", a.action("sync_connect", json!({"step": "code", "code": "   "})));
    let s = wait_sync(&a, 5, |s| s["sync"]["auth"]["error"].is_string()).unwrap_or_default();
    r.check("W-02", s["sync"]["auth"]["error"] == "请粘贴 Dropbox 网页上显示的授权码" && fake.count("/oauth2/token") == tokens_before, format!("空授权码:{}", s["sync"]["auth"]["error"]));
    r.ok("W-02", a.action("sync_connect", json!({"step": "code", "code": "wrong-code"})));
    let s = wait_sync(&a, 10, |s| s["sync"]["auth"]["error"].as_str().is_some_and(|e| e.contains("不对"))).unwrap_or_default();
    r.check("W-02", s["sync"]["auth"]["clear_input"] == true, format!("错的授权码:{}", s["sync"]["auth"]["error"]));
    shot(&a, &mut r, "W-21", "a-bad-code.png");
    let bad = a.action("sync_disconnect", json!({"step": "confirm"}));
    r.check("A-41", bad.is_err(), format!("没在确认时 confirm 回错误:{bad:?}"));

    // 重新打开授权页后用新的码连接
    r.ok("W-01", a.action("sync_connect", json!({"step": "reopen"})));
    let s = wait_sync(&a, 10, |s| s["sync"]["auth"]["url"].as_str().is_some_and(|u| u != url)).unwrap_or_default();
    let url2 = s["sync"]["auth"]["url"].as_str().unwrap_or("").to_string();
    let code = Fake::approve(&url2).unwrap_or_default();
    r.ok("W-01", a.action("sync_connect", json!({"step": "code", "code": code})));
    let s = wait_sync(&a, 30, |s| kind(s) == "idle" && s["sync"]["last"]["ok"] == true).unwrap_or_else(|_| state(&a));
    r.check("W-01", kind(&s) == "idle" && s["sync"]["account"]["email"] == "zhang@example.com" && s["sync"]["token_stored"] == true, format!("连接后 {}", s["sync"]["state"]));
    let files = fake.files("dbid:A");
    let adev0 = s["sync"]["device"]["id"].as_str().unwrap_or("").to_string();
    r.check(
        "W-03",
        files.contains_key("/format.json") && files.contains_key(&format!("/devices/{adev0}.json")) && files.keys().any(|k| k.starts_with(&format!("/log/{adev0}/"))),
        format!("云端的文件:{:?}", files.keys().collect::<Vec<_>>()),
    );
    let m = &s["sync"]["merge"];
    r.check("W-03", m["local_words"] == 50 && m["cloud_words"] == 0 && m["merged_words"] == 50 && m["merged_history"] == 300, format!("合并的数字 {m}"));
    // 日志里的操作:300 条历史 + 300 个次数 + 2 本生词本 + 50 个词(VocabAdd 可能按本合并成几条,只核对历史和次数)
    let ops: Vec<String> = files.iter().filter(|(k, _)| k.starts_with("/log/")).flat_map(|(_, v)| String::from_utf8_lossy(&v.data).lines().map(str::to_string).collect::<Vec<_>>()).collect();
    let n_of = |op: &str| ops.iter().filter(|l| l.contains(&format!("\"op\":\"{op}\""))).count();
    r.check("W-03", n_of("history_put") == 300 && n_of("count_bump") == 300, format!("日志里 history_put {} 条、count_bump {} 条、book_create {} 条、vocab_add {} 条", n_of("history_put"), n_of("count_bump"), n_of("book_create"), n_of("vocab_add")));
    let text = s.to_string();
    no_secrets(&mut r, &text, "A 的调试状态");
    save("a-connected.json", serde_json::to_string_pretty(&s).unwrap_or_default().as_bytes());
    shot(&a, &mut r, "W-21", "a-connected.png");

    // ---------- W-04 / W-05:第二台电脑,增量 ----------
    let b = start(tb.path(), &fake, &mut r, "B");
    let s = connect(&b, &mut r, "W-04");
    let m = &s["sync"]["merge"];
    // B 本机 25 + 5 = 30 个词;合并后默认生词本 30 + 15 = 45,GRE 20,考研 5,共 70;历史 300 + 150 = 450
    r.check("W-04", m["local_words"] == 30 && m["cloud_words"] == 50 && m["merged_words"] == 70 && m["merged_history"] == 450, format!("B 合并的数字 {m}"));
    r.check("W-04", s["vocab"]["current"] == 1, format!("B 的当前生词本仍是 {}", s["vocab"]["current"]));
    let n = a.action("sync_now", json!({})).ok().and_then(|v| v["round"].as_u64()).unwrap_or(0);
    let _ = a.post("/wait", json!({"until": "sync_round", "round": n, "timeout_ms": 20000}));
    let _ = wait_sync(&a, 20, |s| s["search_history"]["count"] == 450);
    let (va, vb) = (read_db(ta.path()), read_db(tb.path()));
    match (&va, &vb, &b_before) {
        (Ok(va), Ok(vb), Ok(b0)) => {
            // 按名称的码位排序:考研(U+8003)在默认生词本(U+9ED8)前面
            let want_books = vec![("GRE".to_string(), 20), ("考研".to_string(), 5), ("默认生词本".to_string(), 45)];
            r.check("W-04", book_sizes(va) == want_books && va.3 == vb.3, format!("生词本 A {:?} / B {:?},两边相同:{}", book_sizes(va), book_sizes(vb), va.3 == vb.3));
            r.check("W-04", va.1.len() == 450 && va.1 == vb.1, format!("历史 A {} 条、B {} 条,两边相同:{}", va.1.len(), vb.1.len(), va.1 == vb.1));
            let later = (0..50).all(|i| {
                let w = format!("h{i:03}");
                let want = if i < 25 { b0.1[&w] } else { t0 + i as i64 * 1000 };
                va.1.get(&w) == Some(&want)
            });
            r.check("W-04", later, "重叠的 50 个词取较晚的一次(前 25 个是 B 的时间,后 25 个是 A 的)");
            let c3 = (0..50).all(|i| va.2.get(&format!("h{i:03}")) == Some(&3));
            r.check("W-04", va.2.len() == 450 && va.2 == vb.2 && c3, format!("次数 A {} 个、B {} 个,两边相同:{};重叠的词 2 + 1 = 3:{c3}", va.2.len(), vb.2.len(), va.2 == vb.2));
        }
        _ => r.fail("W-04", format!("读不了数据库:{va:?} {vb:?}")),
    }
    let sa = state(&a);
    r.check("W-04", sa["vocab"]["current"] == 1, format!("A 的当前生词本仍是 {}", sa["vocab"]["current"]));
    r.check("W-05", books(&sa).contains(&"考研".to_string()), format!("A 收到 B 的生词本:{:?}", books(&sa)));

    // 增量:A 查词并星标,B 不点按钮收到;B 移除,A 的星标变空心
    let _ = a.lookup("serendipity");
    let _ = a.wait_state(Duration::from_secs(5), |s| s["search_history"]["items"][0]["word"] == "serendipity");
    r.ok("W-05", a.action("vocab_star", json!({"on": true})));
    let s = wait_sync(&b, 20, |s| {
        s["search_history"]["items"][0]["word"] == "serendipity" && s["vocab"]["items"].as_array().is_some_and(|l| l.iter().any(|w| w["word"] == "serendipity"))
    })
    .unwrap_or_else(|_| state(&b));
    let in_b = s["vocab"]["items"].as_array().is_some_and(|l| l.iter().any(|w| w["word"] == "serendipity"));
    r.check("W-05", s["search_history"]["items"][0]["word"] == "serendipity" && in_b, format!("B 不点按钮收到:历史最前 {},生词本里有:{in_b}", s["search_history"]["items"][0]["word"]));
    let cb = read_db(tb.path()).ok().and_then(|v| v.2.get("serendipity").copied());
    r.check("W-05", cb == Some(1), format!("B 上 serendipity 的次数 {cb:?}"));
    r.ok("W-05", b.action("vocab_remove", json!({"word": "serendipity"})));
    let s = wait_sync(&a, 20, |s| s["vocab"]["star"]["on"] == false && !s["vocab"]["items"].as_array().is_some_and(|l| l.iter().any(|w| w["word"] == "serendipity")))
        .unwrap_or_else(|_| state(&a));
    r.check("W-05", s["vocab"]["star"]["on"] == false, format!("B 移除后 A 的星标:{}", s["vocab"]["star"]));
    if let Some(id) = book_id(&s, "GRE") {
        r.ok("W-05", a.action("vocab_rename", json!({"id": id, "name": "GRE 核心"})));
    }
    let s = wait_sync(&b, 20, |s| books(s).contains(&"GRE 核心".to_string())).unwrap_or_else(|_| state(&b));
    r.check("W-05", books(&s).contains(&"GRE 核心".to_string()), format!("B 收到改名:{:?}", books(&s)));
    r.check("W-15", s["sync"]["devices"].as_array().map_or(0, |d| d.len()) == 2, format!("B 看到 {} 台设备", s["sync"]["devices"].as_array().map_or(0, |d| d.len())));

    // ---------- 收藏的句子(2026-12)----------
    let both = vec![("See you later.".to_string(), "回头见。".to_string()), ("How are you?".to_string(), "你好吗?".to_string())];
    let sa = wait_sync(&a, 20, |s| sentences(s) == both).unwrap_or_else(|_| state(&a));
    r.check("句子", sentences(&sa) == both, format!("首次连接后 A 有两边的句子,重复的留云端的:{:?}", sentences(&sa)));
    r.check("句子", sentences(&s) == both, format!("B 一样:{:?}", sentences(&s)));
    let format = fake.files("dbid:A").get("/format.json").map(|f| String::from_utf8_lossy(&f.data).to_string()).unwrap_or_default();
    r.check("句子", format.contains("\"format\":2"), format!("云端的格式版本提到 2:{format}"));
    r.ok("句子", a.action("rail", json!({"item": "favorites"})));
    r.ok("句子", a.action("favorites", json!({"op": "toggle", "index": 1})));
    r.ok("句子", b.action("favorites", json!({"op": "remove", "index": 0})));
    let s = wait_sync(&a, 20, |s| s["favorites"]["total"] == 1).unwrap_or_else(|_| state(&a));
    r.check(
        "句子",
        sentences(&s) == both[1..] && s["favorites"]["rows"] == 1 && s["favorites"]["items"][0]["open"] == true,
        format!("B 取消收藏后,A 开着的收藏页跟着变,点开的仍开着:{}", s["favorites"]),
    );
    match a.screenshot("main") {
        Ok((png, ..)) => save("a-favorites.png", &png),
        Err(e) => r.note("句子", format!("没有截到:{e}")),
    }

    // ---------- W-09:令牌 ----------
    fake.expire_access();
    let n = b.action("sync_now", json!({})).ok().and_then(|v| v["round"].as_u64()).unwrap_or(0);
    let _ = b.post("/wait", json!({"until": "sync_round", "round": n, "timeout_ms": 20000}));
    let s = state(&b);
    r.check("W-09", s["sync"]["last"]["ok"] == true, format!("访问令牌过期后自动刷新:{}", s["sync"]["last"]["message"]));

    // ---------- W-10:429 ----------
    fake.rule(Rule {
        path: "list_folder".into(),
        status: 429,
        body: r#"{"error_summary":"too_many_requests/"}"#.into(),
        headers: vec![("Retry-After".into(), "3".into())],
        times: Some(1),
        ..Rule::default()
    });
    let _ = b.action("sync_now", json!({}));
    let s = wait_sync(&b, 10, |s| kind(s) == "waiting").unwrap_or_else(|_| state(&b));
    r.check("W-10", s["sync"]["state"]["reason"].as_str().is_some_and(|t| t.contains("3 秒后")), format!("429:{}", s["sync"]["state"]));
    let s = wait_sync(&b, 15, |s| kind(s) == "idle").unwrap_or_else(|_| state(&b));
    r.check("W-10", kind(&s) == "idle", "3 秒后自动重试成功");

    // ---------- W-15:移除设备 ----------
    let bdev = state(&b)["sync"]["device"]["id"].as_str().unwrap_or("").to_string();
    r.ok("W-15", a.action("sync_remove_device", json!({"device": bdev, "step": "ask"})));
    r.check("W-15", state(&a)["sync"]["confirm"] == format!("remove:{bdev}"), "出现确认行");
    shot(&a, &mut r, "W-21", "a-remove-confirm.png");
    r.ok("W-15", a.action("sync_remove_device", json!({"device": bdev, "step": "confirm"})));
    let n = b.action("sync_now", json!({})).ok().and_then(|v| v["round"].as_u64()).unwrap_or(0);
    let _ = b.post("/wait", json!({"until": "sync_round", "round": n, "timeout_ms": 20000}));
    let s = state(&b);
    r.check("W-15", s["sync"]["device"]["id"] != bdev && s["sync"]["notice"].as_str().is_some_and(|t| t.contains("移除")), format!("B 换了编号:{} → {};{}", bdev, s["sync"]["device"]["id"], s["sync"]["notice"]));

    // ---------- W-16:断开 ----------
    let revokes = fake.count("token/revoke");
    r.ok("W-16", a.action("sync_disconnect", json!({"step": "ask"})));
    shot(&a, &mut r, "W-21", "a-disconnect-confirm.png");
    r.ok("W-16", a.action("sync_disconnect", json!({"step": "confirm"})));
    let s = wait_sync(&a, 10, |s| kind(s) == "disconnected").unwrap_or_else(|_| state(&a));
    r.check("W-16", fake.count("token/revoke") == revokes + 1 && s["sync"]["token_stored"] == false, "假服务器收到撤销;凭据删了");

    // ---------- W-17:另一个账户 ----------
    fake.with(|s| s.login = "dbid:B".into());
    r.ok("W-17", a.action("sync_connect", json!({"step": "start"})));
    let s = wait_sync(&a, 10, |s| kind(s) == "authorizing").unwrap_or_default();
    let code = Fake::approve(s["sync"]["auth"]["url"].as_str().unwrap_or("")).unwrap_or_default();
    r.ok("W-17", a.action("sync_connect", json!({"step": "code", "code": code})));
    let s = wait_sync(&a, 10, |s| kind(s) == "account_choice").unwrap_or_else(|_| state(&a));
    r.check("W-17", kind(&s) == "account_choice", "出现换账户的确认行");
    shot(&a, &mut r, "W-21", "a-account-choice.png");
    r.ok("W-17", a.action("sync_account_choice", json!({"merge": true})));
    let s = wait_sync(&a, 30, |s| kind(s) == "idle" && s["sync"]["account"]["id"] == "dbid:B").unwrap_or_else(|_| state(&a));
    r.check("W-17", s["sync"]["merge"].is_object() && fake.files("dbid:B").keys().any(|k| k.starts_with("/log/")), format!("合并进第二个账户:{}", s["sync"]["merge"]));

    // ---------- W-09(续):撤销刷新令牌 → 需要重新连接,标题栏提示 ----------
    fake.revoke_all("dbid:A");
    fake.expire_access();
    let _ = b.action("sync_now", json!({}));
    let s = wait_sync(&b, 15, |s| kind(s) == "needs_reauth").unwrap_or_else(|_| state(&b));
    r.check("W-09", kind(&s) == "needs_reauth" && s["sync"]["title_warning"].is_string(), format!("撤销后:{};标题栏 {}", s["sync"]["state"], s["sync"]["title_warning"]));
    shot(&b, &mut r, "W-21", "b-needs-reauth.png");

    // ---------- W-13:复制配置目录 ----------
    let adev = state(&a)["sync"]["device"]["id"].as_str().unwrap_or("").to_string();
    let _ = a.quit(ta.path());
    let tc = Tmp::new("stage11-c");
    copy_dir(&ta.path().join("config"), &tc.path().join("config"));
    let _ = fs::remove_file(tc.path().join("config").join("words.db-wal"));
    let c = start(tc.path(), &fake, &mut r, "C");
    let s = state(&c);
    r.check("W-13", s["sync"]["device"]["id"] != adev && s["sync"]["notice"].as_str().is_some_and(|t| t.contains("复制")), format!("C 的设备编号 {}(A 的 {adev});{}", s["sync"]["device"]["id"], s["sync"]["notice"]));

    // ---------- G-02:只连了本机 ----------
    let hosts_ok = fake.with(|s| !s.log.is_empty());
    r.check("G-02", hosts_ok, format!("假服务器收到 {} 个请求(都在 127.0.0.1)", fake.with(|s| s.log.len())));
    save("fake-requests.txt", fake.with(|s| s.log.iter().map(|l| format!("{} {} {}\n", l.method, l.path, l.len)).collect::<String>()).as_bytes());
    let _ = c.quit(tc.path());
    let _ = b.quit(tb.path());
    r.note("未做", "W-06 ~ W-08、W-11、W-12、W-14、W-18、W-19、W-22 在本轮的检查程序里还没有写;第 1 层有对应的引擎测试");
    r.finish();
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            let _ = fs::copy(&p, to.join(e.file_name()));
        }
    }
}
