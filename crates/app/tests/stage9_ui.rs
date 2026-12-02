//! 第 9 阶段(词典文件夹、查词历史、生词本)的第 2 层检查:启动程序,通过调试接口操作和检查,不操控桌面。
//!
//!   cargo test -p app --test stage9_ui -- --ignored --test-threads=1
//!
//! 报告、状态快照、截图写到 `target/qy-itest/stage9/`。验收标准见
//! `docs/验收/第9阶段-词典文件夹-查词历史-生词本.md`。
//! 词典根目录只读;合成词典、坏文件、大量的历史和生词本文件都在临时目录里现场生成。

mod ui;

#[path = "../../mdx/tests/builder/mod.rs"]
mod builder;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use builder::{Comp, Spec};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage9";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\ncapture_enabled = false\ntheme = 9\n";
const HISTORY_HEADER: &str = "# QingYuDict history 1";
const VOCAB_HEADER: &str = "# QingYuDict vocab 1";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 9 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

fn write_settings(t: &Path, dicts: &[PathBuf]) {
    let mut s = String::from(DEBUG);
    for d in dicts {
        let _ = write!(s, "\n[[dict]]\npath = '{}'\n", d.display());
    }
    let p = t.join("config").join("settings.toml");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

/// A-04 的目录比对。用户自己的 qingyu.exe 在运行时没法比对(它会正常地改这些目录):
/// 不比对,在报告里写明没验证
fn user_dirs() -> Option<ui::UserDirs> {
    let running = ui::system::processes().into_iter().any(|p| p.name.eq_ignore_ascii_case("qingyu.exe"));
    (!running).then(ui::UserDirs::before)
}

fn after_users(u: Option<ui::UserDirs>, r: &mut Report) {
    match u {
        Some(u) => u.after(r),
        None => r.note("A-04", "没有验证:用户自己的 qingyu.exe 正在运行,用户数据目录的比对跳过"),
    }
}

fn state(app: &App) -> Value {
    app.get("/state?candidates=50&history=1000&vocab=1000").unwrap_or_default()
}

fn wait_ready(app: &App) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        match app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60_000})) {
            Ok(_) => break,
            Err(e) if e.contains("timeout") && start.elapsed() < Duration::from_secs(180) => continue,
            Err(e) => return Err(e),
        }
    }
    app.idle()?;
    Ok(state(app))
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x["word"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn status(s: &Value) -> String {
    s["status"].as_str().unwrap_or("").to_string()
}

fn http_code(r: &Result<Value, String>) -> Option<u16> {
    r.as_ref().err().and_then(|e| e.split("HTTP ").nth(1)).and_then(|x| x.get(..3)).and_then(|x| x.parse().ok())
}

/// 本地词典的路径(小写),按状态里的顺序;在线词典写 `online`
fn order(s: &Value) -> Vec<String> {
    s["dicts"]
        .as_array()
        .map(|a| a.iter().map(|d| d["path"].as_str().map_or("online".to_string(), |p| p.to_lowercase())).collect())
        .unwrap_or_default()
}

fn distinct_colors(png: &[u8]) -> usize {
    let dec = png::Decoder::new(std::io::Cursor::new(png));
    let Ok(mut reader) = dec.read_info() else { return 0 };
    let mut buf = vec![0; reader.output_buffer_size()];
    let Ok(info) = reader.next_frame(&mut buf) else { return 0 };
    let step = info.color_type.samples();
    let mut set = std::collections::HashSet::new();
    for px in buf[..info.buffer_size()].chunks(step).step_by(7) {
        set.insert(px.to_vec());
        if set.len() > 50 {
            break;
        }
    }
    set.len()
}

/// 等文件写完(调试状态的 `busy.wordlog_writing`)
fn settle(app: &App) {
    let _ = app.wait_state(Duration::from_secs(10), |s| s["busy"]["wordlog_writing"] == false);
}

fn wait_loaded(app: &App) -> Value {
    app.wait_state(Duration::from_secs(30), |s| s["busy"]["history_loading"] == false && s["busy"]["vocab_loading"] == false)
        .unwrap_or_default();
    state(app)
}

fn screenshot(app: &App, r: &mut Report, id: &str, name: &str) {
    match app.screenshot("main") {
        Ok((png, _, _)) => {
            let colors = distinct_colors(&png);
            r.check(id, colors > 3, format!("{name}:{colors} 种以上颜色"));
            save(name, &png);
        }
        Err(e) => r.fail(id, format!("{name}:{e}")),
    }
}

// ---------------- 添加文件夹 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage9_folder() {
    ui::require_dicts();
    let users = user_dirs();
    let mut r = report("folder");
    let root = realdict::dicts_dir();
    let before_root = ui::snapshot::take(&root);
    let tmp = Tmp::new("stage9-folder");
    let t = tmp.path();
    write_settings(t, &[]);

    // 合成目录树(W-03)
    let tree = t.join("tree");
    let good = Spec::new("2.0", Comp::Zlib).build();
    let mk = |p: &Path, data: &[u8]| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    };
    mk(&tree.join("a.mdx"), &good);
    mk(&tree.join("sub").join("B.MDX"), &good);
    mk(&tree.join("sub").join("B.mdd"), b"x");
    mk(&tree.join("only-mdd").join("x.mdd"), b"x");
    mk(&tree.join("dir.mdx").join("c.mdx"), &good);
    let mut deep = tree.clone();
    for i in 1..=9 {
        deep = deep.join(format!("d{i}"));
    }
    mk(&deep.join("deep.mdx"), &good);
    let junction = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(tree.join("loop"))
        .arg(&tree)
        .output()
        .is_ok_and(|o| o.status.success());
    // 空的、没有 .mdx 的文件夹,101 本和 100 本(W-04、W-05)
    fs::create_dir_all(t.join("empty")).unwrap();
    mk(&t.join("nomdx").join("a.txt"), b"x");
    mk(&t.join("nomdx").join("a.mdd"), b"x");
    for i in 0..101 {
        mk(&t.join("many").join(format!("{i:03}.mdx")), &good);
    }
    for i in 0..100 {
        mk(&t.join("hundred").join(format!("{i:03}.mdx")), &good);
    }

    let app = App::launch(t);
    let _ = wait_ready(&app);

    // ---------- W-01 ----------
    let add = |p: &Path| app.action("add_dict_folder", json!({"path": p.display().to_string()}));
    let finish = || {
        let _ = app.wait_state(Duration::from_secs(30), |s| s["folder_scan"]["running"] == false);
        wait_ready(&app).unwrap_or_default()
    };
    r.ok("W-01", add(&root));
    let s = finish();
    save("state-w01.json", &pretty(&s));
    let last = &s["folder_scan"]["last"];
    r.check(
        "W-01",
        last["found"] == 7 && last["added"] == 7 && last["already"] == 0 && last["unreadable"] == 0 && last["truncated"] == false,
        format!("folder_scan.last:{last}"),
    );
    let o = order(&s);
    let locals: Vec<&String> = o.iter().filter(|x| *x != "online").collect();
    let firsts: Vec<String> = locals
        .iter()
        .map(|p| Path::new(p.as_str()).strip_prefix(root.display().to_string().to_lowercase()).map(|x| x.display().to_string()).unwrap_or_default())
        .collect();
    let want = ["21世纪", "coca", "collins", "ldoce", "use the right word", "朗文", "牛津"];
    r.check(
        "W-01",
        firsts.len() == 7 && firsts.iter().zip(want).all(|(f, w)| f.starts_with(w)),
        format!("顺序:{firsts:?}"),
    );
    r.check("W-01", o.last().is_some_and(|x| x == "online"), format!("Bing 排在最后:{o:?}"));
    let ready = s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local" && d["enabled"] == true && d["state"] == "ready").count());
    r.check("W-01", ready == Some(7), format!("7 本都已启用、ready:{ready:?}"));
    r.check("W-01", status(&s).starts_with("从文件夹添加了 7 本词典"), format!("状态栏:{}", status(&s)));
    let file = fs::read_to_string(t.join("config").join("settings.toml")).unwrap_or_default();
    r.check("W-01", file.matches("[[dict]]").count() == 8, "settings.toml 里 7 条本地 + 1 条 Bing");
    r.note("T-01", format!("扫描词典根目录 {} 毫秒", last["ms"]));

    // ---------- W-02 ----------
    let saves = s["settings"]["saves"].clone();
    r.ok("W-02", add(&root));
    let s = finish();
    let last = &s["folder_scan"]["last"];
    r.check("W-02", last["added"] == 0 && last["already"] == 7, format!("再做一次:{last}"));
    r.check("W-02", status(&s).starts_with("文件夹里的 7 本词典都已在列表里"), format!("状态栏:{}", status(&s)));
    r.check("W-02", s["settings"]["saves"] == saves, "settings.saves 不变");

    // ---------- W-03 ----------
    r.ok("W-03", add(&tree));
    let s = finish();
    let last = s["folder_scan"]["last"].clone();
    save("state-w03.json", &pretty(&s));
    r.check("W-03", last["found"] == 3 && last["added"] == 3 && last["truncated"] == true, format!("合成目录树:{last}"));
    if junction {
        r.check("W-03", last["links"] == 1, format!("目录联接计为 links:{}", last["links"]));
    } else {
        r.note("W-03", "没能建目录联接(mklink /J),联接由 A-07 的假文件系统覆盖");
    }
    r.note("W-03", "读不了的子文件夹(icacls)没有在这里做,由 A-07 的假文件系统覆盖");
    let o = order(&s);
    let tail: Vec<String> = o.iter().filter(|p| p.starts_with(&tree.display().to_string().to_lowercase())).cloned().collect();
    let rel: Vec<String> = tail.iter().map(|p| p[tree.display().to_string().len() + 1..].to_string()).collect();
    r.check("W-03", rel == ["a.mdx", "dir.mdx\\c.mdx", "sub\\b.mdx"], format!("按相对路径排序:{rel:?}"));
    r.check(
        "W-03",
        status(&s).starts_with("从文件夹添加了 3 本词典;文件夹太大或层级太深,只查看了一部分"),
        format!("状态栏:{}", status(&s)),
    );

    // ---------- W-04 ----------
    let cases = [
        (t.join("empty"), "文件夹里没有找到 .mdx 词典"),
        (t.join("nomdx"), "文件夹里没有找到 .mdx 词典"),
        (t.join("不存在"), "找不到这个文件夹"),
        (tree.join("a.mdx"), "这不是一个文件夹"),
    ];
    for (p, want) in cases {
        let saves = state(&app)["settings"]["saves"].clone();
        let _ = add(&p);
        let s = finish();
        r.check(
            "W-04",
            status(&s).starts_with(want) && s["settings"]["saves"] == saves,
            format!("{}:{}", p.display(), status(&s)),
        );
    }

    // ---------- W-05 ----------
    let before = order(&state(&app)).len();
    let _ = add(&t.join("many"));
    let s = finish();
    r.check(
        "W-05",
        status(&s).starts_with("文件夹里有 101 本新词典,一次最多添加 100 本,请选择小一些的文件夹") && order(&s).len() == before,
        format!("101 本:{}", status(&s)),
    );

    // ---------- W-05(100 本)----------
    let before = order(&state(&app)).len();
    let _ = add(&t.join("hundred"));
    let s = finish();
    r.check(
        "W-05",
        s["folder_scan"]["last"]["added"] == 100 && order(&s).len() == before + 100,
        format!("100 本全部添加:{}", s["folder_scan"]["last"]),
    );

    // ---------- W-06、T-02 扫描期间(2 000 个目录、2 万个文件的大目录树,扫描要一会儿)----------
    let big = t.join("big");
    for d in 0..2000 {
        let dir = big.join(format!("a{}", d % 20)).join(format!("b{}", d / 20 % 10)).join(format!("c{d}"));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..10 {
            fs::write(dir.join(format!("{f}.txt")), b"").unwrap();
        }
    }
    let _ = add(&big);
    let during = state(&app);
    let again = add(&big);
    let mut longest = Duration::ZERO;
    loop {
        let t0 = Instant::now();
        let s = app.get("/state?candidates=0&history=0&vocab=0").unwrap_or_default();
        longest = longest.max(t0.elapsed());
        if s["folder_scan"]["running"] != true {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if during["folder_scan"]["running"] == true {
        r.check("W-06", during["busy"]["folder_scan"] == true, "扫描中 busy.folder_scan 为真");
        r.check("W-06", http_code(&again) == Some(409), format!("扫描中再调用:{again:?}"));
    } else {
        r.fail("W-06", "大目录树也在取状态之前就扫完了,没能检查扫描中的状态");
    }
    let s = finish();
    r.note("T-02", format!("2 万个文件的目录树扫描 {} 毫秒;期间状态往返最长 {} 毫秒", s["folder_scan"]["last"]["ms"], longest.as_millis()));

    // ---------- W-07 ----------
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    std::thread::sleep(Duration::from_millis(500));
    screenshot(&app, &mut r, "W-07", "settings-dicts.png");

    if let Err(e) = app.quit(t) {
        r.fail("W-01", e);
    }
    // A-03:词典根目录不变
    let after_root = ui::snapshot::take(&root);
    let diff = ui::snapshot::diff(&before_root, &after_root);
    r.check("A-03", diff.is_empty(), format!("词典根目录前后一致:{diff:?}"));
    after_users(users, &mut r);
    r.finish();
}

// ---------------- 查词历史与生词本 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage9_history_vocab() {
    let users = user_dirs();
    let mut r = report("history-vocab");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage9-words");
    let t = tmp.path();
    write_settings(t, &dicts);
    let cfg = t.join("config");

    let app = App::launch(t);
    let s = match wait_ready(&app) {
        Ok(s) => s,
        Err(e) => {
            r.fail("W-08", e);
            r.finish();
            return;
        }
    };

    // ---------- W-20 首次运行 ----------
    let books = s["vocab"]["books"].clone();
    r.check(
        "W-20",
        books.as_array().is_some_and(|b| b.len() == 1)
            && books[0]["id"] == 1
            && books[0]["name"] == "默认生词本"
            && books[0]["count"] == 0
            && books[0]["current"] == true,
        format!("vocab.books:{books}"),
    );
    r.check("W-20", !cfg.join("vocab").exists(), "还没有 vocab 文件夹");

    // ---------- W-08 记入的来源 ----------
    let _ = app.action("set_text", json!({"text": "app"}));
    let _ = app.idle();
    let _ = app.action("key", json!({"keys": "down down"}));
    let _ = app.idle();
    let browsed = state(&app)["current"]["word"].as_str().unwrap_or("").to_string();
    let _ = app.action("submit", json!({}));
    let _ = app.idle();
    let _ = app.action("set_text", json!({"text": "ru"}));
    let _ = app.idle();
    let s = state(&app);
    let clicked = s["candidates"]["items"][0].as_str().unwrap_or("").to_string();
    let _ = app.action("select", json!({"index": 0, "mode": "click"}));
    let _ = app.idle();
    let _ = app.lookup("went");
    let _ = app.action("back", json!({}));
    let _ = app.idle();
    let _ = app.action("forward", json!({}));
    let _ = app.idle();
    let p = app.action("popup", json!({"text": "apple"}));
    let _ = app.idle();
    let popup_id = state(&app)["popups"].as_array().and_then(|a| a.last()).and_then(|p| p["id"].as_u64());
    if let Some(id) = popup_id {
        let _ = app.action("popup_action", json!({"id": id, "op": "lookup", "word": "cargo"}));
        let _ = app.post("/wait", json!({"until": "popup_ready", "id": id, "timeout_ms": 20000}));
        let _ = app.action("popup_action", json!({"id": id, "op": "back"}));
        let _ = app.idle();
    } else {
        r.fail("W-08", format!("取词框没有出来:{p:?}"));
    }
    let _ = app.action("popup", json!({"text": "this is a long sentence"}));
    let _ = app.idle();
    let _ = app.action("lookup", json!({"word": "zebra", "record": false}));
    let _ = app.idle();
    settle(&app);
    let s = state(&app);
    save("state-w08.json", &pretty(&s));
    let got = words(&s["search_history"]["items"]);
    let want = vec!["cargo".to_string(), "apple".into(), "went".into(), clicked.clone(), browsed.clone()];
    r.check("W-08", got == want, format!("search_history:{got:?},应为 {want:?}"));
    let file = fs::read_to_string(cfg.join("history.txt")).unwrap_or_default();
    r.check(
        "W-08",
        file.starts_with(HISTORY_HEADER) && file.lines().count() == 6,
        format!("history.txt 有 {} 行(含第一行)", file.lines().count()),
    );

    // ---------- W-09 去重 ----------
    let _ = app.lookup("Apple");
    settle(&app);
    let s = state(&app);
    let got = words(&s["search_history"]["items"]);
    r.check("W-09", got.first().map(String::as_str) == Some("Apple") && got.len() == 5, format!("Apple 移到最前:{got:?}"));
    let _ = app.lookup(&"a".repeat(101));
    let s = state(&app);
    r.check("W-09", s["search_history"]["count"] == 5, "101 个字符的不记");

    // ---------- W-11 视图 ----------
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    let s = state(&app);
    r.check(
        "W-11",
        s["sidebar"]["view"] == "history" && s["sidebar"]["header"] == "查词历史 · 共 5 条",
        format!("sidebar:{}", s["sidebar"]),
    );
    screenshot(&app, &mut r, "W-32", "sidebar-history-09.png");
    for (k, v) in [("ctrl-1", "candidates"), ("ctrl-2", "history"), ("ctrl-3", "vocab")] {
        let _ = app.action("key", json!({"keys": k}));
        let s = state(&app);
        r.check("W-11", s["sidebar"]["view"] == v, format!("{k} → {}", s["sidebar"]["view"]));
    }
    let _ = app.action("set_text", json!({"text": ""}));
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    let _ = app.action("type", json!({"text": "a"}));
    let s = state(&app);
    r.check("W-11", s["sidebar"]["view"] == "candidates", format!("打字切回候选:{}", s["sidebar"]["view"]));
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    let _ = app.action("set_text", json!({"text": ""}));
    let s = state(&app);
    r.check("W-11", s["sidebar"]["view"] == "history", "清空搜索框不切换");

    // ---------- W-12 历史视图里的查词 ----------
    let before = words(&state(&app)["search_history"]["items"]);
    let back_before = state(&app)["history"]["items"].as_array().map_or(0, Vec::len);
    let _ = app.action("key", json!({"keys": "down down"}));
    let _ = app.idle();
    let s = state(&app);
    r.check(
        "W-12",
        s["sidebar"]["selected"] == 1 && s["current"]["word"].as_str() == before.get(1).map(String::as_str),
        format!("方向键选中第 2 项并显示:{} {}", s["sidebar"]["selected"], s["current"]["word"]),
    );
    let _ = app.action("key", json!({"keys": "enter"}));
    let _ = app.idle();
    let s = state(&app);
    let back_after = s["history"]["items"].as_array().map_or(0, Vec::len);
    r.check("W-12", words(&s["search_history"]["items"]) == before, "回车查选中的词,查词历史的顺序不变");
    r.check("W-12", back_after == back_before + 1, format!("后退 / 前进记录多一条:{back_before} → {back_after}"));
    let _ = app.action("select", json!({"list": "history", "index": 3, "mode": "click"}));
    let _ = app.idle();
    let s = state(&app);
    r.check(
        "W-12",
        words(&s["search_history"]["items"]) == before && s["current"]["word"].as_str() == before.get(3).map(String::as_str),
        "点击第 4 项:查它,查词历史不变",
    );

    // ---------- W-21 主窗口的星标 ----------
    let _ = app.lookup("apple");
    let s = state(&app);
    let star = s["vocab"]["star"].clone();
    r.check("W-21", star == json!({"word": "apple", "visible": true, "enabled": true, "on": false}), format!("star:{star}"));
    r.ok("W-21", app.action("vocab_star", json!({"on": true})));
    settle(&app);
    let s = state(&app);
    r.check("W-21", s["vocab"]["star"]["on"] == true && s["vocab"]["books"][0]["count"] == 1, "星标后加入默认生词本");
    let f1 = fs::read_to_string(cfg.join("vocab").join("1.txt")).unwrap_or_default();
    r.check("W-21", f1.starts_with(VOCAB_HEADER) && f1.contains("+\t") && cfg.join("vocab").join("books.toml").exists(), "1.txt 有 + 行,books.toml 已写出");
    let _ = app.action("key", json!({"keys": "ctrl-d"}));
    settle(&app);
    let s = state(&app);
    let f1 = fs::read_to_string(cfg.join("vocab").join("1.txt")).unwrap_or_default();
    r.check("W-21", s["vocab"]["star"]["on"] == false && f1.contains("-\t"), "Ctrl+D 取消,文件多一行 -");
    let _ = app.lookup("went");
    let s = state(&app);
    r.check("W-21", s["vocab"]["star"]["word"] == "go", format!("查 went 时星标收藏 go:{}", s["vocab"]["star"]));
    let _ = app.action("vocab_star", json!({"on": true}));
    let _ = app.lookup("go");
    let s = state(&app);
    r.check("W-21", s["vocab"]["star"]["on"] == true, "再查 go:已收藏");
    let _ = app.lookup("Go");
    r.check("W-21", state(&app)["vocab"]["star"]["on"] == true, "不分大小写");

    // ---------- W-22 取词框的星标 ----------
    let _ = app.action("popup", json!({"text": "went"}));
    let _ = app.idle();
    let s = state(&app);
    let p = s["popups"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default();
    r.check("W-22", p["star"]["word"] == "go" && p["star"]["on"] == true, format!("取词框的星标:{}", p["star"]));
    if let Some(id) = p["id"].as_u64() {
        let _ = app.action("popup_action", json!({"id": id, "op": "star", "on": false}));
        let ok = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"] == false).is_ok();
        r.check("W-22", ok, "取词框里取消后,主窗口(当前词 go)同步");
    }
    let _ = app.action("popup", json!({"text": "this is a long sentence"}));
    let _ = app.idle();
    let s = state(&app);
    let p = s["popups"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default();
    r.check("W-22", p["star"]["visible"] == false, format!("翻译时没有星标:{}", p["star"]));

    // ---------- W-23 生词本的管理 ----------
    let c = app.action("vocab_create", json!({"name": "考研"}));
    r.check("W-23", c.as_ref().is_ok_and(|v| v["id"] == 2), format!("新建:{c:?}"));
    for (name, want) in [
        ("考研", "已有同名的生词本"),
        (" 考研 ", "已有同名的生词本"),
        ("", "名称不能为空"),
        (&"字".repeat(31)[..], "名称不能超过 30 个字"),
        ("a\nb", "名称里不能有换行或制表符"),
    ] {
        let e = app.action("vocab_create", json!({"name": name}));
        r.check("W-23", http_code(&e) == Some(400) && e.as_ref().err().is_some_and(|m| m.contains(want)), format!("{name:?}:{e:?}"));
    }
    r.ok("W-23", app.action("vocab_rename", json!({"id": 2, "name": "考研词汇"})));
    let toml = fs::read_to_string(cfg.join("vocab").join("books.toml")).unwrap_or_default();
    r.check("W-23", toml.contains("考研词汇"), "books.toml 跟着变");
    let _ = app.lookup("apple");
    let _ = app.action("vocab_star", json!({"on": true})); // 默认生词本里有 apple
    r.ok("W-23", app.action("vocab_set_current", json!({"id": 2})));
    r.check("W-23", state(&app)["vocab"]["star"]["on"] == false, "换到空的 2 号:apple 未收藏");
    let _ = app.action("vocab_star", json!({"on": true}));
    let s = state(&app);
    let counts: Vec<Value> = s["vocab"]["books"].as_array().map(|a| a.iter().map(|b| b["count"].clone()).collect()).unwrap_or_default();
    r.check("W-23", counts == [json!(1), json!(1)], format!("只加进 2 号:{counts:?}"));

    // ---------- W-24 删除 ----------
    r.ok("W-24", app.action("vocab_delete", json!({"id": 2, "step": "ask"})));
    r.check("W-24", state(&app)["vocab"]["confirming"] == json!({"id": 2, "count": 1}), "确认行");
    let _ = app.action("vocab_delete", json!({"id": 2, "step": "cancel"}));
    r.check("W-24", state(&app)["vocab"]["confirming"].is_null(), "取消");
    let _ = app.action("vocab_delete", json!({"id": 2, "step": "ask"}));
    let _ = app.action("vocab_delete", json!({"id": 2, "step": "confirm"}));
    settle(&app);
    let s = state(&app);
    r.check("W-24", s["vocab"]["current"] == 1 && s["vocab"]["books"].as_array().is_some_and(|b| b.len() == 1), "2 号没了,当前为 1 号");
    r.check("W-24", !cfg.join("vocab").join("2.txt").exists(), "2.txt 已删除");
    let e = app.action("vocab_delete", json!({"id": 1, "step": "ask"}));
    r.check("W-24", http_code(&e) == Some(409) && s["vocab"]["books"][0]["can_delete"] == false, format!("只剩一本:{e:?}"));

    // ---------- W-25 生词本视图 ----------
    // 默认生词本现在有 apple;按 apple、cargo、zebra 的顺序收藏
    let _ = app.lookup("apple");
    let _ = app.action("vocab_star", json!({"on": false}));
    for w in ["apple", "cargo", "zebra"] {
        let _ = app.lookup(w);
        let _ = app.action("vocab_star", json!({"on": true}));
    }
    let _ = app.action("set_sidebar", json!({"view": "vocab"}));
    let s = state(&app);
    r.check("W-25", s["sidebar"]["header"] == "默认生词本 · 3 个词", format!("header:{}", s["sidebar"]["header"]));
    r.check("W-25", words(&s["vocab"]["items"]) == ["zebra", "cargo", "apple"], format!("items:{:?}", words(&s["vocab"]["items"])));
    screenshot(&app, &mut r, "W-32", "sidebar-vocab-09.png");
    let hist = words(&s["search_history"]["items"]);
    let back = s["history"]["items"].as_array().map_or(0, Vec::len);
    let _ = app.action("select", json!({"list": "vocab", "index": 1, "mode": "click"}));
    let _ = app.idle();
    let s = state(&app);
    r.check(
        "W-25",
        s["current"]["word"] == "cargo" && words(&s["search_history"]["items"]) == hist && s["history"]["items"].as_array().map_or(0, Vec::len) == back + 1,
        "点击 cargo:查它,记入后退 / 前进,不改查词历史",
    );
    let _ = app.action("vocab_remove", json!({"word": "cargo"}));
    let s = state(&app);
    r.check(
        "W-25",
        words(&s["vocab"]["items"]) == ["zebra", "apple"] && s["current"]["word"] == "cargo" && s["vocab"]["star"]["on"] == false,
        "移除 cargo",
    );

    // ---------- W-26 ----------
    let c = app.action("vocab_create", json!({"name": "空的"})).ok().and_then(|v| v["id"].as_u64()).unwrap_or(0);
    let _ = app.action("select", json!({"list": "vocab", "index": 0}));
    let _ = app.action("vocab_set_current", json!({"id": c}));
    let s = state(&app);
    r.check(
        "W-26",
        s["sidebar"]["header"] == "空的 · 0 个词" && s["sidebar"]["selected"].is_null() && s["sidebar"]["empty_text"] == "这个生词本还是空的",
        format!("sidebar:{}", s["sidebar"]),
    );
    let _ = app.action("vocab_set_current", json!({"id": 1}));

    // ---------- W-30 导出 ----------
    let out = t.join("export").join("words.txt");
    r.ok("W-30", app.action("vocab_export", json!({"id": 1, "path": out.display().to_string()})));
    let _ = app.wait_state(Duration::from_secs(5), |s| !s["vocab"]["export"].is_null());
    let text = fs::read(&out).unwrap_or_default();
    r.check("W-30", text == b"zebra\r\napple\r\n", format!("导出内容:{:?}", String::from_utf8_lossy(&text)));
    let e = app.action("vocab_export", json!({"id": 1, "path": "C:\\qy-should-not-exist.txt"}));
    r.check("W-30", http_code(&e) == Some(409), format!("测试目录以外:{e:?}"));

    // ---------- W-19 清空 ----------
    let _ = app.action("set_view", json!({"view": "settings/words"}));
    std::thread::sleep(Duration::from_millis(400));
    screenshot(&app, &mut r, "W-32", "settings-words-09.png");
    let back = state(&app)["history"].clone();
    r.ok("W-19", app.action("history_clear", json!({"step": "ask"})));
    r.check("W-19", state(&app)["search_history"]["confirming"] == true, "确认行");
    screenshot(&app, &mut r, "W-19", "settings-words-confirm.png");
    let _ = app.action("history_clear", json!({"step": "cancel"}));
    let count = state(&app)["search_history"]["count"].clone();
    r.check("W-19", count != 0, "取消:不变");
    let e = app.action("history_clear", json!({"step": "confirm"}));
    r.check("W-19", http_code(&e) == Some(409), "没有 ask 就 confirm:409");
    let _ = app.action("history_clear", json!({"step": "ask"}));
    let _ = app.action("history_clear", json!({"step": "confirm"}));
    settle(&app);
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    let s = state(&app);
    let file = fs::read_to_string(cfg.join("history.txt")).unwrap_or_default();
    r.check("W-19", s["search_history"]["count"] == 0 && file.trim_end() == HISTORY_HEADER, format!("清空后文件:{file:?}"));
    r.check(
        "W-19",
        s["sidebar"]["header"] == "查词历史 · 共 0 条" && s["sidebar"]["empty_text"] == "还没有查词历史" && s["history"] == back,
        format!("sidebar:{};后退 / 前进记录不变", s["sidebar"]),
    );

    // ---------- W-32 其他主题的截图 ----------
    for theme in [4, 17] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        for v in ["candidates", "history", "vocab"] {
            let _ = app.action("set_sidebar", json!({"view": v}));
            std::thread::sleep(Duration::from_millis(300));
            screenshot(&app, &mut r, "W-32", &format!("sidebar-{v}-{theme:02}.png"));
        }
    }
    let _ = app.action("set_theme", json!({"preset": 9}));

    // ---------- W-13、W-27 重启后保持 ----------
    let _ = app.lookup("kitten");
    settle(&app);
    let before = state(&app);
    if let Err(e) = app.quit(t) {
        r.fail("W-13", e);
    }
    let app = App::launch(t);
    let after = wait_loaded(&app);
    r.check(
        "W-13",
        words(&after["search_history"]["items"]) == words(&before["search_history"]["items"]) && !cfg.join("history.txt.tmp").exists(),
        format!("重启后历史:{:?}", words(&after["search_history"]["items"])),
    );
    let names = |s: &Value| s["vocab"]["books"].clone();
    r.check(
        "W-27",
        names(&after) == names(&before) && after["vocab"]["current"] == before["vocab"]["current"] && words(&after["vocab"]["items"]) == words(&before["vocab"]["items"]),
        format!("重启后生词本:{}", names(&after)),
    );

    // ---------- W-10 MCP 不记 ----------
    let _ = app.action("set_mcp", json!({"on": true}));
    let _ = app.wait_state(Duration::from_secs(5), |s| s["mcp"]["running"] == true);
    let s = state(&app);
    if let Some(c) = ui::mcp::Mcp::from_state(&s) {
        let h = s["search_history"]["items"].clone();
        let back = s["history"].clone();
        let _ = c.init();
        let p = c.call("preview", json!({"word": "kitten"}));
        r.check("W-10", p.is_ok(), format!("preview:{:?}", p.as_ref().err()));
        let s = state(&app);
        r.check("W-10", s["search_history"]["items"] == h && s["history"] == back, "MCP 的 preview 不记入两种记录");
    } else {
        r.note("W-10", format!("MCP 没有启动:{}", s["mcp"]));
    }

    if let Err(e) = app.quit(t) {
        r.fail("W-27", e);
    }
    after_users(users, &mut r);
    r.finish();
}

// ---------------- 文件的各种情况、大量数据 ----------------

fn history_file(n: usize) -> String {
    let mut s = format!("{HISTORY_HEADER}\n");
    for i in 0..n {
        let _ = writeln!(s, "{}\tword{i}", 1_700_000_000_000u64 + i as u64);
    }
    s
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage9_files() {
    let users = user_dirs();
    let mut r = report("files");
    let dicts = ui::three_dicts();

    // ---------- W-14、W-31 大量数据 ----------
    {
        let tmp = Tmp::new("stage9-large");
        let t = tmp.path();
        write_settings(t, &dicts);
        let cfg = t.join("config");
        fs::write(cfg.join("history.txt"), history_file(100_000)).unwrap();
        let mut v = format!("{VOCAB_HEADER}\n");
        for i in 0..50_000 {
            let _ = writeln!(v, "+\t{}\tvocab{i}", 1_700_000_000_000u64 + i as u64);
        }
        fs::create_dir_all(cfg.join("vocab")).unwrap();
        fs::write(cfg.join("vocab").join("1.txt"), v).unwrap();
        fs::write(cfg.join("vocab").join("books.toml"), "current = 1\nnext_id = 2\n\n[[book]]\nid = 1\nname = \"默认生词本\"\n").unwrap();
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let s = wait_loaded(&app);
        r.check("W-14", s["search_history"]["count"] == 100_000, format!("count {}", s["search_history"]["count"]));
        r.note("T-04", format!("读 10 万条 {} 毫秒", s["search_history"]["load_ms"]));
        let _ = app.action("set_sidebar", json!({"view": "history"}));
        std::thread::sleep(Duration::from_millis(300));
        let s = state(&app);
        let rows = s["sidebar"]["rendered_rows"].as_u64().unwrap_or(999);
        r.check("W-14", rows <= 40, format!("rendered_rows {rows}"));
        r.note("T-06", format!("切到历史视图 {} 毫秒", s["timings"]["sidebar"]["switch_ms"]));
        let _ = app.action("select", json!({"list": "history", "index": 50_000, "mode": "browse"}));
        let _ = app.idle();
        std::thread::sleep(Duration::from_millis(300));
        let s = state(&app);
        let rows = s["sidebar"]["rendered_rows"].as_u64().unwrap_or(999);
        r.check(
            "W-14",
            s["current"]["word"] == "word49999" && rows <= 40,
            format!("第 50 001 条:{},rendered_rows {rows}", s["current"]["word"]),
        );
        let _ = app.lookup("apple");
        r.note("T-08", format!("10 万条时记入一条 {} 微秒", state(&app)["timings"]["history_record_us"]));
        r.check("W-31", s["vocab"]["books"][0]["count"] == 50_000, format!("生词本 count {}", s["vocab"]["books"][0]["count"]));
        r.note("T-10", format!("读 5 万词的生词本 {} 毫秒", s["vocab"]["load_ms"]));
        let _ = app.action("set_sidebar", json!({"view": "vocab"}));
        let _ = app.action("select", json!({"list": "vocab", "index": 25_000, "mode": "browse"}));
        std::thread::sleep(Duration::from_millis(300));
        let s = state(&app);
        let rows = s["sidebar"]["rendered_rows"].as_u64().unwrap_or(999);
        r.check("W-31", rows <= 40, format!("生词本视图 rendered_rows {rows}"));
        let _ = app.quit(t);
    }

    // ---------- W-15 坏文件 ----------
    {
        let tmp = Tmp::new("stage9-bad");
        let t = tmp.path();
        write_settings(t, &dicts);
        let cfg = t.join("config");
        let mut bytes = format!("{HISTORY_HEADER}\n1\tgood1\nbad line\n2\tgood2\noops\nx\ty\n").into_bytes();
        bytes.extend_from_slice(b"\xff\xfe\n3\tgood3\n4\tpart");
        fs::write(cfg.join("history.txt"), &bytes).unwrap();
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let s = wait_loaded(&app);
        r.check(
            "W-15",
            words(&s["search_history"]["items"]) == ["good3", "good2", "good1"] && s["search_history"]["bad_lines"] == 5,
            format!("读出 {:?},bad_lines {}", words(&s["search_history"]["items"]), s["search_history"]["bad_lines"]),
        );
        r.check("W-15", !status(&s).contains("查词历史"), format!("坏行不提示:{}", status(&s)));
        let _ = app.lookup("apple");
        settle(&app);
        let text = fs::read(cfg.join("history.txt")).unwrap_or_default();
        r.check("W-15", text.ends_with(b"4\tpart\n") || String::from_utf8_lossy(&text).contains("4\tpart\n"), "补了换行");
        r.check("W-15", String::from_utf8_lossy(&text).ends_with("\tapple\n"), "新的一行完整");
        let _ = app.quit(t);

        fs::write(cfg.join("history.txt"), "# QingYuDict history 9\n1\ta\n").unwrap();
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let s = wait_loaded(&app);
        r.check(
            "W-15",
            !s["search_history"]["load_error"].is_null() && status(&s).contains("查词历史文件的版本不认识,本次不会记入历史文件"),
            format!("版本不认识:{}", status(&s)),
        );
        let _ = app.lookup("apple");
        settle(&app);
        r.check("W-15", fs::read_to_string(cfg.join("history.txt")).unwrap_or_default() == "# QingYuDict history 9\n1\ta\n", "文件逐字节不变");
        let _ = app.quit(t);

        // ---------- W-28 生词本的坏文件 ----------
        fs::create_dir_all(cfg.join("vocab")).unwrap();
        fs::write(cfg.join("vocab").join("books.toml"), "[[book").unwrap();
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let s = wait_loaded(&app);
        r.check(
            "W-28",
            status(&s).contains("生词本列表文件格式错误,本次的改动不会保存") && s["vocab"]["writable"] == false,
            format!("books.toml 坏了:{}", status(&s)),
        );
        let _ = app.lookup("apple");
        let ok = app.action("vocab_star", json!({"on": true}));
        r.check("W-28", ok.is_ok() && state(&app)["vocab"]["star"]["on"] == true, "星标照常可以切换(只在内存里)");
        let _ = app.quit(t);
        let files: Vec<String> = fs::read_dir(cfg.join("vocab")).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        r.check(
            "W-28",
            files == ["books.toml"] && fs::read_to_string(cfg.join("vocab").join("books.toml")).unwrap_or_default() == "[[book",
            format!("vocab 下的文件不变:{files:?}"),
        );
    }

    // ---------- W-16、W-29 写不进去 ----------
    {
        let tmp = Tmp::new("stage9-ro");
        let t = tmp.path();
        write_settings(t, &dicts);
        let cfg = t.join("config");
        let hist = cfg.join("history.txt");
        fs::write(&hist, history_file(2)).unwrap();
        let set_ro = |p: &Path, ro: bool| {
            let mut perm = fs::metadata(p).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(ro);
            fs::set_permissions(p, perm).unwrap();
        };
        set_ro(&hist, true);
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let _ = wait_loaded(&app);
        let _ = app.lookup("apple");
        settle(&app);
        let s = state(&app);
        r.check(
            "W-16",
            words(&s["search_history"]["items"]).first().map(String::as_str) == Some("apple")
                && !s["search_history"]["last_write_error"].is_null()
                && status(&s).contains("查词历史没有保存:"),
            format!("只读:{}", status(&s)),
        );
        set_ro(&hist, false);
        let _ = app.lookup("cargo");
        settle(&app);
        let s = state(&app);
        let text = fs::read_to_string(&hist).unwrap_or_default();
        r.check(
            "W-16",
            text.contains("\tapple\n") && text.contains("\tcargo\n") && s["search_history"]["last_write_error"].is_null() && !status(&s).contains("查词历史"),
            "去掉只读后两条都写进文件,提示消失",
        );

        // W-29
        let _ = app.action("vocab_star", json!({"on": true}));
        settle(&app);
        let v1 = cfg.join("vocab").join("1.txt");
        set_ro(&v1, true);
        let _ = app.lookup("apple");
        let _ = app.action("vocab_star", json!({"on": true}));
        settle(&app);
        let s = state(&app);
        r.check(
            "W-29",
            s["vocab"]["star"]["on"] == true && status(&s).contains("生词本没有保存:"),
            format!("只读的 1.txt:{}", status(&s)),
        );
        set_ro(&v1, false);
        let _ = app.lookup("zebra");
        let _ = app.action("vocab_star", json!({"on": true}));
        settle(&app);
        let text = fs::read_to_string(&v1).unwrap_or_default();
        r.check("W-29", text.contains("\tapple\n") && text.contains("\tzebra\n"), format!("两次改动都写进文件:{text:?}"));
        let _ = app.quit(t);
    }

    // ---------- W-18 压缩 ----------
    {
        let tmp = Tmp::new("stage9-compact");
        let t = tmp.path();
        write_settings(t, &dicts);
        let cfg = t.join("config");
        let mut s = format!("{HISTORY_HEADER}\n");
        for i in 0..30_000 {
            let _ = writeln!(s, "{}\tw{}", 1_700_000_000_000u64 + i, i % 10_000);
        }
        fs::write(cfg.join("history.txt"), s).unwrap();
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let before = wait_loaded(&app);
        settle(&app);
        let lines = fs::read_to_string(cfg.join("history.txt")).unwrap_or_default().lines().count();
        r.check(
            "W-18",
            before["search_history"]["compactions"] == 1 && lines == 10_001 && !cfg.join("history.txt.tmp").exists(),
            format!("压缩后 {lines} 行"),
        );
        let _ = app.quit(t);
        let app = App::launch(t);
        let _ = wait_ready(&app);
        let after = wait_loaded(&app);
        r.check("W-18", after["search_history"]["items"] == before["search_history"]["items"], "重启后读出相同");
        let _ = app.quit(t);
    }

    after_users(users, &mut r);
    r.finish();
}

// ---------------- 关掉取词框之后主窗口照常可用(W-34、W-35,2026-11-19 修复) ----------------

fn popup_ids(s: &Value) -> Vec<u64> {
    s["popups"].as_array().map(|a| a.iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default()
}

fn popup_of(s: &Value, id: u64) -> Value {
    s["popups"].as_array().and_then(|a| a.iter().find(|p| p["id"] == id).cloned()).unwrap_or_default()
}

/// 弹一个框,等它查完,返回编号
fn open_popup(app: &App, text: &str) -> Option<u64> {
    let before = popup_ids(&app.state().unwrap_or_default());
    app.action("popup", json!({"text": text})).ok()?;
    let s = app.wait_state(Duration::from_secs(10), |s| popup_ids(s).iter().any(|i| !before.contains(i))).ok()?;
    let id = popup_ids(&s).into_iter().find(|i| !before.contains(i))?;
    let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}));
    Some(id)
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage9_popup_close() {
    let mut r = report("popup-close");
    let tmp = Tmp::new("stage9-popup-close");
    let t = tmp.path();
    let dict = t.join("dicts").join("a.mdx");
    fs::create_dir_all(dict.parent().unwrap()).unwrap();
    fs::write(&dict, Spec::new("2.0", Comp::Zlib).build()).unwrap();
    write_settings(t, std::slice::from_ref(&dict));
    let app = App::launch(t);
    let _ = app.post("/options", json!({"activate_popups": false, "clipboard": "memory", "online": {"block_external": true}}));
    if let Err(e) = wait_ready(&app) {
        r.fail("W-34", e);
        r.finish();
        return;
    }
    let _ = wait_loaded(&app);

    // W-34:弹框 A(有星标)、再弹一个翻译框 B(没有星标)、关掉 A,主窗口之后一直能用。
    // 之前这里会永久失联,quit 也退不出:gpui-pre 把主窗口实体记在"最后一个画面时读了它的窗口"名下,
    // A 画星标时读了主窗口,A 一关主窗口就"没有所属窗口"了。主窗口自己重画一帧会恢复,
    // 所以这一段之前不能动主窗口
    let Some(a) = open_popup(&app, "word05") else {
        r.fail("W-34", "取词框没有出来");
        r.finish();
        return;
    };
    let s = app.wait_state(Duration::from_secs(5), |s| !popup_of(s, a)["star"]["shown"].is_null()).unwrap_or_default();
    let shown = popup_of(&s, a)["star"]["shown"].clone();
    let b = open_popup(&app, "this is a long sentence");
    r.check("W-34", b.is_some(), format!("第二个框(翻译,没有星标) {b:?}"));
    // 让 A 最后再画一帧(A 有标签栏,状态里有它的帧数),保证"最后一个画面时碰到主窗口的"是 A,
    // 然后马上关掉它。不这样做的话,主窗口有时会先重画一帧把记录拿回去,问题就碰不到(3 次里约 1 次)
    let frames = |s: &Value| popup_of(s, a)["tab_strip"]["frames"].as_u64().unwrap_or(0);
    let before = frames(&app.state().unwrap_or_default());
    let _ = app.action("tab_strip", json!({"op": "frame", "target": format!("popup:{a}")}));
    let s = app.wait_state(Duration::from_secs(5), |s| frames(s) > before).unwrap_or_default();
    r.check("W-34", frames(&s) > before, format!("框 {a} 重画了一帧({before} → {})", frames(&s)));
    let _ = app.action("popup_action", json!({"id": a, "op": "close"}));
    let mut fails = Vec::new();
    for i in 0..30 {
        if let Err(e) = app.state() {
            fails.push(format!("第 {i} 次:{}", e.chars().take(120).collect::<String>()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    r.check("W-34", fails.is_empty(), format!("关掉框 {a} 后 3 秒内读状态 30 次全部成功:{fails:?}"));
    match app.lookup("word07") {
        Ok(q) => r.check("W-34", app.wait_page(q).is_ok(), "之后照常查词"),
        Err(e) => r.fail("W-34", format!("之后查词:{e}")),
    }

    // W-35:取词框的星标由主窗口推过去,画面时不读主窗口
    r.check("W-35", shown["on"] == false && shown["enabled"] == true && shown["book"] == "默认生词本", format!("框 {a} 显示的星标:{shown}"));
    if let Some(c) = open_popup(&app, "word05") {
        let _ = app.wait_state(Duration::from_secs(5), |s| !popup_of(s, c)["star"]["shown"].is_null());
        let _ = app.action("popup_action", json!({"id": c, "op": "star", "on": true}));
        let s = app.wait_state(Duration::from_secs(5), |s| popup_of(s, c)["star"]["shown"]["on"] == true).unwrap_or_default();
        r.check("W-35", popup_of(&s, c)["star"]["shown"]["on"] == true, "框里点星标后,框里显示为已收藏");
        let _ = app.action("lookup", json!({"word": "word05"}));
        let _ = app.idle();
        let _ = app.action("vocab_star", json!({"on": false}));
        let s = app.wait_state(Duration::from_secs(5), |s| popup_of(s, c)["star"]["shown"]["on"] == false).unwrap_or_default();
        r.check("W-35", popup_of(&s, c)["star"]["shown"]["on"] == false, "主窗口取消收藏后,框里跟着变");
    } else {
        r.fail("W-35", "第三个框没有出来");
    }
    r.ok("W-34", app.quit(t));
    r.finish();
}
