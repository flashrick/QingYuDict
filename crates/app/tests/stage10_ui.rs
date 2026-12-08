//! 第 10 阶段的第 2 层检查(调试接口用例):快捷键、数据库与迁移、查询次数、生词本页、深色主题反色。
//!
//!   cargo test -p app --test stage10_ui -- --ignored --test-threads=1
//!
//! 在 Windows 沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests stage10_ui
//! 报告、状态、截图写到 `target/qy-itest/stage10/`。标准见 `docs/验收/第10阶段-取词方式-快捷键-生词本增强.md`。
//! 双击和划词(W-01 ~ W-15)在本阶段的取词部分做好后加进来。

mod ui;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage10";

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn state(app: &App) -> Value {
    app.get("/state?candidates=20&history=500&vocab=500").unwrap_or_default()
}

fn wait_ready(app: &App) -> Value {
    let start = Instant::now();
    loop {
        match app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60_000})) {
            Ok(_) => break,
            Err(e) if e.contains("timeout") && start.elapsed() < Duration::from_secs(300) => continue,
            Err(_) => break,
        }
    }
    let _ = app.wait_state(Duration::from_secs(30), |s| s["words_db"]["loaded"] == true);
    let _ = app.idle();
    state(app)
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    let _ = app.idle();
    std::thread::sleep(Duration::from_millis(400));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("{name}:{e}")),
    }
}

/// 第 9 阶段格式的设置文件:词典都没写 `invert_dark`
fn write_settings(t: &Path, dicts: &[PathBuf], theme: u8, extra: &str) {
    let mut s = format!("developer_mode = true\ndebug_api = true\ncapture_enabled = false\ntheme = {theme}\n{extra}\n");
    for d in dicts {
        s.push_str(&format!("\n[[dict]]\npath = '{}'\n", d.display()));
    }
    let p = t.join("config").join("settings.toml");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn settings_text(t: &Path) -> String {
    fs::read_to_string(t.join("config").join("settings.toml")).unwrap_or_default()
}

/// 第 9 阶段格式的历史和生词本:历史 300 行、120 个不同的词;两本生词本,当前为 2 号
fn write_stage9_files(config: &Path) -> (usize, Vec<(u64, Vec<String>)>) {
    let mut h = String::from("# QingYuDict history 1\n");
    for i in 0..300 {
        h.push_str(&format!("{}\tword{:03}\n", 1_700_000_000_000i64 + i * 1000, i % 120));
    }
    fs::write(config.join("history.txt"), h).unwrap();
    let v = config.join("vocab");
    fs::create_dir_all(&v).unwrap();
    fs::write(
        v.join("books.toml"),
        "current = 2\nnext_id = 3\n[[book]]\nid = 1\nname = \"默认生词本\"\ncreated = 5\n[[book]]\nid = 2\nname = \"考研\"\ncreated = 6\n",
    )
    .unwrap();
    let mut b1 = String::from("# QingYuDict vocab 1\n");
    let mut b2 = b1.clone();
    for i in 0..30 {
        b1.push_str(&format!("+\t{}\tword{i:03}\n", 1_700_000_100_000i64 + i));
    }
    for i in 0..12 {
        b2.push_str(&format!("+\t{}\tterm{i:02}\n", 1_700_000_200_000i64 + i));
    }
    fs::write(v.join("1.txt"), b1).unwrap();
    fs::write(v.join("2.txt"), b2).unwrap();
    // 新的在前
    let books = vec![
        (1, (0..30).rev().map(|i| format!("word{i:03}")).collect()),
        (2, (0..12).rev().map(|i| format!("term{i:02}")).collect()),
    ];
    (120, books)
}

fn snapshot_dir(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push((p.strip_prefix(base).unwrap().display().to_string(), fs::read(&p).unwrap_or_default()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// 在词条区(第一个内嵌框架)或外壳页面里派发按键;返回页面是否拦下(preventDefault)
fn key_in_page(app: &App, in_entry: bool, key: &str, code: &str, ctrl: bool, alt: bool, shift: bool) -> Result<Value, String> {
    let target = if in_entry {
        "var f=document.querySelector('iframe');if(!f)return 'no-iframe';var d=f.contentWindow.document;"
    } else {
        "var d=document;"
    };
    app.eval(&format!(
        "return (function(){{{target}var e=new KeyboardEvent('keydown',{{key:'{key}',code:'{code}',ctrlKey:{ctrl},altKey:{alt},shiftKey:{shift},bubbles:true,cancelable:true}});\
         d.dispatchEvent(e);return e.defaultPrevented?'prevented':'not-prevented';}})()"
    ))
}

fn star_on(app: &App) -> Option<bool> {
    state(app)["vocab"]["star"]["on"].as_bool()
}

fn ignored(app: &App, why: &str) -> u64 {
    state(app)["select"]["ignored"][why].as_u64().unwrap_or(0)
}

fn popup_count(app: &App) -> usize {
    state(app)["popups"].as_array().map_or(0, |a| a.iter().filter(|p| p["visible"] == true).count())
}

fn last_popup(app: &App) -> Value {
    state(app)["popups"].as_array().and_then(|a| a.iter().rev().find(|p| p["visible"] == true).cloned()).unwrap_or(Value::Null)
}

fn trigger(app: &App, body: Value) {
    let _ = app.action("selection_trigger", body);
}

/// 等待手势处理完(300 毫秒的等待 + 读文字)
fn settle(app: &App) {
    std::thread::sleep(Duration::from_millis(700));
    let _ = app.idle();
}

fn close_popups(app: &App) {
    let _ = app.action("select_input", json!({"kind": "key"}));
    let _ = app.action("key", json!({"keys": "escape", "target": "main"}));
    for p in state(app)["popups"].as_array().cloned().unwrap_or_default() {
        if let Some(id) = p["id"].as_u64() {
            let _ = app.action("popup_action", json!({"id": id, "op": "close"}));
        }
    }
    // 关框会改前台窗口;前台变化的事件晚到,会把接着的手势作废(A-06),等它过去
    std::thread::sleep(Duration::from_millis(1000));
}

fn select_checks(app: &App, r: &mut Report, t: &Path) {
    // W-01:钩子的装卸
    let _ = app.action("set_select", json!({"double": true}));
    let s = state(app);
    r.check("W-01", s["select"]["mouse_hook"] == true, format!("开双击后 mouse_hook = {}", s["select"]["mouse_hook"]));
    let menu = s["tray"]["menu"].as_array().cloned().unwrap_or_default();
    let item = |label: &str| menu.iter().find(|m| m["label"] == label).map(|m| m["checked"].clone());
    r.check("W-01", item("双击取词") == Some(json!(true)) && item("划词取词") == Some(json!(false)), format!("托盘菜单:{}", Value::Array(menu.clone())));
    r.check("W-01", settings_text(t).contains("select_double = true"), "settings.toml 里 select_double = true");
    let _ = app.action("set_select", json!({"double": false, "drag": false}));
    r.check("W-01", state(app)["select"]["mouse_hook"] == false, "两个都关:不装钩子");
    // W-15:设置页截图(都关、都开)
    for theme in [9u64, 4] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        let _ = app.action("set_view", json!({"view": "settings/shortcuts"}));
        let _ = app.action("set_select", json!({"double": false, "drag": false}));
        shot_scrolled(app, r, &format!("w15-select-off-theme{theme:02}.png"));
        let _ = app.action("set_select", json!({"double": true, "drag": true, "excluded": ["code.exe", "excel.exe"]}));
        shot_scrolled(app, r, &format!("w15-select-on-theme{theme:02}.png"));
    }
    let _ = app.action("set_theme", json!({"preset": 9}));
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.action("set_select", json!({"double": true, "drag": true, "excluded": ["notepad.exe"]}));

    // W-02:三档灵敏度
    let _ = app.action("set_select", json!({"sensitivity": "low"}));
    let before = popup_count(app);
    trigger(app, json!({"kind": "double", "text": "studies", "source": "uia", "at": [400, 300]}));
    settle(app);
    let s = state(app);
    let icon = &s["select"]["icon"];
    r.check("W-02", icon["visible"] == true && popup_count(app) == before, format!("低档:出图标,没有新框:{icon}"));
    r.note("W-02", format!("图标位置 {}(松开处 400,300 右下 8 逻辑像素)", icon["rect"]));
    let _ = app.action("select_icon", json!({"op": "click"}));
    let _ = app.wait_state(Duration::from_secs(5), |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true)));
    let _ = app.idle();
    let p = last_popup(app);
    r.check("W-02", p["word"] == "studies" || p["text"] == "studies", format!("点图标后弹框:{}", json!({"text": p["text"], "word": p["word"]})));
    r.check("W-02", p["focus_mode"] == "noactivate" && p["origin"] == "double", format!("focus_mode {} origin {}", p["focus_mode"], p["origin"]));
    close_popups(app);
    let _ = app.action("set_select", json!({"sensitivity": "medium"}));
    trigger(app, json!({"kind": "drag", "text": "serendipity", "source": "uia", "at": [500, 300]}));
    settle(app);
    r.check("W-02", state(app)["select"]["icon"]["visible"] == true, "中档:出图标");
    let n = popup_count(app);
    let _ = app.action("select_icon", json!({"op": "hover"}));
    let ok = app.wait_state(Duration::from_millis(1500), |s| s["popups"].as_array().map_or(0, |a| a.iter().filter(|p| p["visible"] == true).count()) > n).is_ok();
    r.check("W-02", ok, "中档:停在图标上就弹框");
    r.check("W-02", last_popup(app)["origin"] == "drag", format!("origin {}", last_popup(app)["origin"]));
    close_popups(app);
    let _ = app.action("set_select", json!({"sensitivity": "high"}));
    let n = popup_count(app);
    trigger(app, json!({"kind": "double", "text": "abandon", "source": "uia", "at": [500, 300]}));
    settle(app);
    r.check("W-02", state(app)["select"]["icon"]["visible"] == false && popup_count(app) > n, "高档:不出图标,直接弹框");
    shot_screen_note(r);

    // W-04:划词框的关闭
    let p = last_popup(app);
    let rect = &p["outer"];
    let inside = json!([rect["x"].as_i64().unwrap_or(0) + 20, rect["y"].as_i64().unwrap_or(0) + 20]);
    let _ = app.action("select_input", json!({"kind": "mouse_down", "at": inside}));
    std::thread::sleep(Duration::from_millis(500));
    r.check("W-04", popup_count(app) >= 1, format!("框内按下不关(rect {rect})"));
    let _ = app.action("select_input", json!({"kind": "mouse_down", "at": [5, 5]}));
    let ok = app.wait_state(Duration::from_millis(1500), |s| s["popups"].as_array().is_none_or(|a| a.iter().all(|p| p["visible"] != true))).is_ok();
    r.check("W-04", ok, "框外按下:500 毫秒内关闭");
    trigger(app, json!({"kind": "double", "text": "abandon", "source": "uia", "at": [500, 300]}));
    settle(app);
    let _ = app.action("select_input", json!({"kind": "key"}));
    let ok = app.wait_state(Duration::from_millis(1500), |s| s["popups"].as_array().is_none_or(|a| a.iter().all(|p| p["visible"] != true))).is_ok();
    r.check("W-04", ok, "按键:关闭");
    trigger(app, json!({"kind": "double", "text": "abandon", "source": "uia", "at": [500, 300]}));
    settle(app);
    let _ = app.action("pin_popup", json!({}));
    let _ = app.action("select_input", json!({"kind": "key"}));
    let _ = app.action("select_input", json!({"kind": "mouse_down", "at": [5, 5]}));
    std::thread::sleep(Duration::from_millis(600));
    r.check("W-04", popup_count(app) >= 1, "固定的划词框两种都不关");
    close_popups(app);
    // Ctrl+C+C 的框不受 select_input 影响
    let _ = app.action("capture_trigger", json!({"text": "apple"}));
    let _ = app.wait_state(Duration::from_secs(5), |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true)));
    let _ = app.action("select_input", json!({"kind": "key"}));
    std::thread::sleep(Duration::from_millis(600));
    let p = last_popup(app);
    r.check("W-04", p["origin"] == "ctrl_cc" && p["visible"] == true, format!("Ctrl+C+C 的框不关:origin {}", p["origin"]));
    close_popups(app);

    // W-03:不处理的情况
    let cases: [(&str, Value); 7] = [
        ("own", json!({"kind": "double", "text": "apple", "at": [300, 300], "own": true})),
        ("excluded", json!({"kind": "double", "text": "apple", "at": [300, 300], "exe": "NOTEPAD.EXE"})),
        ("fullscreen", json!({"kind": "drag", "text": "apple", "at": [300, 300], "fullscreen": true})),
        ("password", json!({"kind": "double", "text": "secret", "at": [300, 300], "password": true})),
        ("no_letter", json!({"kind": "double", "text": "2026", "at": [300, 300]})),
        ("no_translator", json!({"kind": "drag", "text": "the quick brown fox", "at": [300, 300]})),
        ("cancelled", json!({"kind": "double", "text": "apple", "at": [300, 300]})),
    ];
    for (why, body) in cases {
        let before = ignored(app, why);
        let n = popup_count(app);
        trigger(app, body);
        if why == "cancelled" {
            std::thread::sleep(Duration::from_millis(100));
            let _ = app.action("select_input", json!({"kind": "mouse_down", "at": [10, 10]}));
        }
        settle(app);
        let s = state(app);
        r.check("W-03", ignored(app, why) == before + 1 && popup_count(app) == n && s["select"]["icon"]["visible"] == false, format!("{why}:计数 {} → {},last {}", before, ignored(app, why), s["select"]["last"]));
    }
    // 模拟复制(假的剪贴板)与关掉模拟复制
    let n = popup_count(app);
    trigger(app, json!({"kind": "double", "text": "quixotic", "source": "copy", "at": [300, 300]}));
    settle(app);
    r.check("W-10", popup_count(app) > n && state(app)["select"]["last"]["method"] == "copy", format!("UI 自动化读不到时模拟复制:{}", state(app)["select"]["last"]));
    close_popups(app);
    let _ = app.action("set_select", json!({"copy_fallback": false}));
    let before = ignored(app, "no_uia");
    trigger(app, json!({"kind": "double", "text": "quixotic", "source": "copy", "at": [300, 300]}));
    settle(app);
    r.check("W-10", ignored(app, "no_uia") == before + 1, "关掉模拟复制:no_uia");
    let _ = app.action("set_select", json!({"copy_fallback": true}));
    let before = ignored(app, "console");
    trigger(app, json!({"kind": "drag", "text": "ping", "source": "copy", "console": true, "at": [300, 300]}));
    settle(app);
    r.check("W-11", ignored(app, "console") == before + 1, "命令行窗口里不模拟复制");

    // W-05:与 Ctrl+C+C 并存
    let _ = app.action("set_select", json!({"sensitivity": "low"}));
    trigger(app, json!({"kind": "double", "text": "studies", "source": "uia", "at": [400, 300]}));
    settle(app);
    let had_icon = state(app)["select"]["icon"]["visible"] == true;
    let _ = app.action("capture_trigger", json!({"text": "apple"}));
    let _ = app.wait_state(Duration::from_secs(5), |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true)));
    let s = state(app);
    r.check("W-05", had_icon && s["select"]["icon"]["visible"] == false && last_popup(app)["origin"] == "ctrl_cc", "出着图标时 Ctrl+C+C:图标消失、只弹 Ctrl+C+C 的框");
    close_popups(app);

    // W-06:记入历史
    let _ = app.action("set_select", json!({"sensitivity": "high"}));
    trigger(app, json!({"kind": "double", "text": "ephemeral", "source": "uia", "at": [400, 300]}));
    settle(app);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["search_history"]["items"][0]["word"] == "ephemeral");
    r.check("W-06", state(app)["search_history"]["items"][0]["word"] == "ephemeral", "划词弹框查词记入历史");
    close_popups(app);

    // W-21:取词组合键
    let e = app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": "ctrl-q"}));
    r.check("W-21", e.as_ref().is_err_and(|e| e.contains("至少要有两个修饰键")), format!("ctrl-q:{e:?}"));
    r.ok("W-21", app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": "ctrl-alt-q"})));
    let hk = state(app)["capture"]["hotkey"].clone();
    r.check("W-21", hk["registered"] == true && hk["keys"] == "ctrl-alt-q", format!("hotkey {hk}"));
    let _ = app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": ""}));
    r.check("W-21", state(app)["capture"]["hotkey"]["registered"] == false, "清空后不再注册");
    let _ = app.action("set_select", json!({"double": false, "drag": false, "excluded": []}));
}

/// 设置页滚到底部再截图(鼠标取词一节在下半页)
fn shot_scrolled(app: &App, r: &mut Report, name: &str) {
    let _ = app.action("scroll_settings", json!({"to": "bottom"}));
    shot(app, r, "W-15", name);
}

fn shot_screen_note(r: &mut Report) {
    r.note("W-02", "划词框不抢焦点:沙盒里用真实输入检查(stage10_sandbox)");
}

#[test]
#[ignore = "启动程序窗口;在沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests stage10_ui"]
fn stage10() {
    let mut r = Report::new_in(SUB, "第 10 阶段(调试接口用例)", "stage10");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage10");
    let t = tmp.path();
    let config = t.join("config");
    write_settings(t, &dicts, 9, "");
    let (distinct, books9) = write_stage9_files(&config);
    let hist_bytes = fs::read(config.join("history.txt")).unwrap();
    let vocab_before = snapshot_dir(&config.join("vocab"));

    let app = App::launch(t);
    let s = wait_ready(&app);
    let ready = s["dicts"].as_array().map_or(0, |a| a.iter().filter(|d| d["state"] == "ready").count());
    r.check("准备", ready >= 3, format!("{ready} 本词典就绪"));

    // ---------- W-31:迁移 ----------
    let m = &s["words_db"]["migration"];
    r.check("W-31", m["done"] == true && m["history"] == distinct && m["books"] == 2 && m["words"] == 42 && m["bad_lines"] == 0, format!("migration = {m}"));
    r.check("W-31", s["search_history"]["count"] == distinct, format!("历史 {} 个词", s["search_history"]["count"]));
    let got_books: Vec<(u64, Vec<String>)> = s["vocab"]["books"]
        .as_array()
        .map(|a| a.iter().map(|b| (b["id"].as_u64().unwrap_or(0), Vec::new())).collect())
        .unwrap_or_default();
    r.check("W-31", got_books.len() == 2 && s["vocab"]["current"] == 2, format!("生词本 {:?},当前 {}", got_books.iter().map(|b| b.0).collect::<Vec<_>>(), s["vocab"]["current"]));
    let items: Vec<String> = s["vocab"]["items"].as_array().map(|a| a.iter().map(|x| x["word"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
    r.check("W-31", items == books9[1].1, format!("当前生词本(2 号)的词与第 9 阶段读出的相同:{items:?}"));
    let backup = m["backup_dir"].as_str().map(PathBuf::from);
    match &backup {
        Some(b) => {
            r.check("W-31", fs::read(b.join("history.txt")).ok() == Some(hist_bytes.clone()), "备份里的 history.txt 逐字节不变");
            r.check("W-31", snapshot_dir(&b.join("vocab")) == vocab_before, "备份里的 vocab\\ 逐字节不变");
        }
        None => r.fail("W-31", "没有备份文件夹"),
    }
    r.check("W-31", !config.join("history.txt").exists() && !config.join("vocab").exists(), "原位置没有 history.txt 和 vocab\\");
    let word5 = s["search_history"]["items"][0]["word"].as_str().unwrap_or("").to_string();
    r.note("W-31", format!("最新的历史:{word5};迁移耗时 {} ms", s["words_db"]["load_ms"]));

    // ---------- W-36:深色主题默认反色(设置文件里没写 invert_dark) ----------
    let local_keys: Vec<u64> = s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()).unwrap_or_default();
    let all_inverted = s["dicts"].as_array().is_some_and(|a| a.iter().filter(|d| d["kind"] == "local").all(|d| d["invert_dark"] == true));
    r.check("W-36", all_inverted, format!("本地词典的 invert_dark:{:?}", s["dicts"].as_array().map(|a| a.iter().map(|d| d["invert_dark"].clone()).collect::<Vec<_>>())));
    let _ = app.action("set_theme", json!({"preset": 4}));
    let _ = app.idle();
    // 不用 went:W-30 要从头数 went 和 go 的次数
    let _ = app.lookup("abandon");
    std::thread::sleep(Duration::from_millis(800));
    let filters = app.eval(
        "return (function(){return Array.from(document.querySelectorAll('section[data-local] iframe')).map(function(f){\
         var d=f.contentDocument;var cs=getComputedStyle(f);return {key:f.closest('section').dataset.dict,\
         filter:d&&d.documentElement?getComputedStyle(d.documentElement).filter:null,margin:cs.marginTop};});})()",
    );
    r.note("W-36", format!("主题 04 各本地词典:{filters:?}"));
    let ok = filters.as_ref().ok().and_then(Value::as_array).is_some_and(|a| {
        !a.is_empty() && a.iter().all(|f| f["filter"].as_str().is_some_and(|x| x.contains("invert")) && f["margin"] == "0px")
    });
    r.check("W-36", ok, "主题 04 下 L、O、C 都是反色、没有纸");
    shot(&app, &mut r, "W-36", "w36-theme04-inverted.png");
    if let Some(l_slot) = s["dicts"].as_array().and_then(|a| a.iter().find(|d| d["kind"] == "local")).and_then(|d| d["slot"].as_u64()) {
        let _ = app.action("set_dict_invert", json!({"slot": l_slot, "on": false}));
        let _ = app.lookup("apple");
        std::thread::sleep(Duration::from_millis(800));
        let text = settings_text(t);
        r.check("W-36", text.matches("invert_dark = false").count() == 1 && !text.contains("invert_dark = true"), "settings.toml 里只有关掉的那一条写着 invert_dark = false");
        shot(&app, &mut r, "W-36", "w36-theme04-one-paper.png");
        let _ = app.action("set_dict_invert", json!({"slot": l_slot, "on": true}));
    }
    let _ = local_keys;
    let _ = app.action("set_theme", json!({"preset": 9}));
    let _ = app.idle();

    // ---------- W-16:快捷键默认值 ----------
    let s = state(&app);
    let list = s["shortcuts"].as_array().cloned().unwrap_or_default();
    let keys_of = |id: &str| list.iter().find(|a| a["action"] == id).map(|a| a["keys"].clone()).unwrap_or(Value::Null);
    // 第 14 阶段加"AI 改句(组合键)":10 → 11
    r.check("W-16", list.len() == 11, format!("{} 个动作", list.len()));
    r.check("W-16", keys_of("focus_search") == json!(["ctrl-k", "ctrl-l"]) && keys_of("toggle_star") == json!(["ctrl-d", null]) && keys_of("open_vocab_page") == json!(["ctrl-4", null]), format!("默认:{}", Value::Array(list.clone())));
    r.check("W-16", list.iter().all(|a| a["desc"].as_str().is_some_and(|d| !d.is_empty())), "每个动作都有作用说明");
    for theme in [9u64, 4, 17] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        let _ = app.action("set_view", json!({"view": "settings/shortcuts"}));
        shot(&app, &mut r, "W-16", &format!("w16-shortcuts-theme{theme:02}.png"));
    }
    let _ = app.action("set_theme", json!({"preset": 9}));

    // ---------- W-23:合并 ----------
    let _ = app.action("set_view", json!({"view": "settings/capture"}));
    r.check("W-23", state(&app)["view"] == "settings/shortcuts", format!("旧地址 settings/capture 打开 {}", state(&app)["view"]));

    // ---------- W-17:修改生效 ----------
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.lookup("apple");
    r.ok("W-17", app.action("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": "ctrl-b"})));
    let before = star_on(&app);
    let _ = app.action("key", json!({"keys": "ctrl-b"}));
    let after = star_on(&app);
    r.check("W-17", before == Some(false) && after == Some(true), format!("key ctrl-b:星标 {before:?} → {after:?}"));
    let _ = app.action("key", json!({"keys": "ctrl-d"}));
    r.check("W-17", star_on(&app) == Some(true), "ctrl-d 没有作用");
    let text = settings_text(t);
    r.check("W-17", text.contains("[shortcuts]") && text.contains("toggle_star = [\"ctrl-b\"]"), "settings.toml 的 [shortcuts]");

    // ---------- W-18:冲突和规则 ----------
    let e = app.action("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": "ctrl-1"}));
    r.check("W-18", e.as_ref().is_err_and(|e| e.contains("409") && e.contains("show_candidates")), format!("设成 ctrl-1:{e:?}"));
    r.ok("W-18", app.action("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": "ctrl-1", "replace": true})));
    let s = state(&app);
    let cand = s["shortcuts"].as_array().and_then(|a| a.iter().find(|x| x["action"] == "show_candidates")).map(|x| x["keys"][0].clone());
    r.check("W-18", cand == Some(Value::Null), format!("候选词的主快捷键变为未设置:{cand:?}"));
    let before = star_on(&app);
    let _ = app.action("key", json!({"keys": "ctrl-1"}));
    r.check("W-18", star_on(&app) != before, "key ctrl-1 星标");
    for (k, msg) in [("ctrl-c", "系统或编辑用的快捷键"), ("a", "要包含 Ctrl 或 Alt"), ("alt-f4", "系统或编辑用的快捷键"), ("win-d", "不能使用 Win 键")] {
        let e = app.action("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": k}));
        r.check("W-18", e.as_ref().is_err_and(|e| e.contains("400") && e.contains(msg)), format!("{k}:{e:?}"));
    }

    // ---------- W-19:恢复默认 ----------
    let _ = app.action("shortcut_reset", json!({"action": "toggle_star"}));
    let _ = app.action("shortcut_reset", json!({"action": "show_candidates"}));
    let s = state(&app);
    let ts = s["shortcuts"].as_array().and_then(|a| a.iter().find(|x| x["action"] == "toggle_star")).map(|x| x["keys"][0].clone());
    r.check("W-19", ts == Some(json!("ctrl-d")), format!("toggle_star 回到 {ts:?}"));
    let _ = app.action("shortcut_set", json!({"action": "go_back", "slot": 1, "keys": "alt-b"}));
    let _ = app.action("shortcut_reset", json!({"all": true, "step": "ask"}));
    r.check("W-19", state(&app)["shortcuts_confirming"] == true, "全部恢复默认的确认行");
    let _ = app.action("set_view", json!({"view": "settings/shortcuts"}));
    shot(&app, &mut r, "W-19", "w19-reset-all-confirm.png");
    let _ = app.action("shortcut_reset", json!({"all": true, "step": "confirm"}));
    r.check("W-19", !settings_text(t).contains("[shortcuts]"), "[shortcuts] 从文件里消失");

    // ---------- W-20:焦点在词条区 ----------
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.lookup("hello");
    let before = star_on(&app);
    let res = key_in_page(&app, true, "d", "KeyD", true, false, false);
    let ok = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"].as_bool() != before).is_ok();
    r.check("W-20", ok, format!("词条框架里 Ctrl+D:{res:?}"));
    let before = star_on(&app);
    let res = key_in_page(&app, false, "d", "KeyD", true, false, false);
    let ok = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"].as_bool() != before).is_ok();
    r.check("W-20", ok, format!("外壳页面里 Ctrl+D:{res:?}"));
    let res = key_in_page(&app, true, "2", "Digit2", true, false, false);
    let ok = app.wait_state(Duration::from_secs(5), |s| s["sidebar"]["view"] == "history").is_ok();
    r.check("W-20", ok, format!("Ctrl+2 切到历史:{res:?}"));
    let res = key_in_page(&app, true, "f", "KeyF", true, false, false);
    r.check("W-20", res.as_ref().is_ok_and(|v| v == "not-prevented"), format!("Ctrl+F 不是快捷键,页面不拦:{res:?}"));
    // 改了之后页面跟着新表走
    let _ = app.action("shortcut_set", json!({"action": "toggle_star", "slot": 0, "keys": "ctrl-shift-b"}));
    let before = star_on(&app);
    let res = key_in_page(&app, true, "B", "KeyB", true, false, true);
    let ok = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"].as_bool() != before).is_ok();
    r.check("W-20", ok, format!("改成 Ctrl+Shift+B 后,词条框架里按它:{res:?}"));
    let res = key_in_page(&app, true, "d", "KeyD", true, false, false);
    r.check("W-20", res.as_ref().is_ok_and(|v| v == "not-prevented"), format!("旧的 Ctrl+D 页面不再拦:{res:?}"));
    let _ = app.action("shortcut_reset", json!({"action": "toggle_star"}));
    let _ = app.action("set_sidebar", json!({"view": "candidates"}));

    // ---------- W-30:查询次数 ----------
    let set_clock = |ms: i64| app.post("/options", json!({"clock_offset_ms": ms}));
    let count = |app: &App| {
        let s = state(app);
        (s["current"]["lookup_count"].clone(), s["current"]["count_text"].clone())
    };
    r.ok("W-30", set_clock(0));
    let _ = app.lookup("serendipity");
    r.check("W-30", count(&app) == (json!(1), Value::Null), format!("第一次:{:?}", count(&app)));
    let _ = set_clock(30_000);
    let _ = app.lookup("serendipity");
    r.check("W-30", count(&app).0 == json!(1), format!("30 秒后:{:?}", count(&app)));
    let _ = set_clock(91_000);
    let _ = app.lookup("serendipity");
    r.check("W-30", count(&app) == (json!(2), json!("查过 2 次")), format!("61 秒后:{:?}", count(&app)));
    shot(&app, &mut r, "W-30", "w30-count-main.png");
    let _ = app.lookup("went");
    let s = state(&app);
    r.note("W-30", format!("查 went:星标的词 {},{:?}", s["vocab"]["star"]["word"], count(&app)));
    r.check("W-30", count(&app) == (json!(1), Value::Null), "went → go:go 1 次,不显示");
    let _ = set_clock(160_000);
    let _ = app.lookup("goes");
    r.check("W-30", count(&app) == (json!(2), json!("go 查过 2 次")), format!("再查 goes:{:?}", count(&app)));
    let r_preview = app.action("lookup", json!({"word": "serendipity", "record": false}));
    let _ = r_preview.as_ref().ok().and_then(|v| v["query"].as_u64()).map(|q| app.wait_page(q));
    r.check("W-30", count(&app).0 == json!(2), format!("record:false(与 MCP 预览相同)不算:{:?}", count(&app)));
    let _ = set_clock(0);

    // ---------- W-24 ~ W-28:生词本页 ----------
    let _ = app.action("vocab_set_current", json!({"id": 1}));
    let _ = app.action("key", json!({"keys": "ctrl-4"}));
    let s = state(&app);
    r.check("W-24", s["view"] == "vocab", format!("Ctrl+4 进入:{}", s["view"]));
    let vp = &s["vocab_page"];
    r.check("W-24", vp["book"] == 1 && vp["total"] == 30 && vp["page"] == 1 && vp["pages"] == 1 && vp["page_size"] == 50, format!("vocab_page = {}", json!({"book": vp["book"], "total": vp["total"], "pages": vp["pages"]})));
    r.check("W-24", vp["sort"] == json!({"key": "added", "desc": true}), format!("默认排序 {}", vp["sort"]));
    shot(&app, &mut r, "W-24", "w24-vocab-page.png");
    let _ = app.action("vocab_page", json!({"op": "select", "index": 1}));
    let _ = app.action("vocab_page", json!({"op": "select", "index": 4}));
    let _ = app.action("vocab_page", json!({"op": "select", "index": 8, "shift": true}));
    r.check("W-26", state(&app)["vocab_page"]["selected_count"] == 6, format!("选第 2、5 行,Shift 到第 9 行:{}", state(&app)["vocab_page"]["selected_count"]));
    let _ = app.action("vocab_page", json!({"op": "delete", "step": "ask"}));
    r.check("W-26", state(&app)["vocab_page"]["confirming"] == json!({"count": 6}), "确认行");
    shot(&app, &mut r, "W-26", "w26-delete-confirm.png");
    let _ = app.action("vocab_page", json!({"op": "delete", "step": "cancel"}));
    r.check("W-26", state(&app)["vocab_page"]["total"] == 30, "取消后不变");
    let _ = app.action("vocab_page", json!({"op": "delete", "step": "ask"}));
    let _ = app.action("vocab_page", json!({"op": "delete", "step": "confirm"}));
    let s = state(&app);
    r.check("W-26", s["vocab_page"]["total"] == 24 && s["vocab_page"]["selected_count"] == 0, format!("删除后 {} 个,选中 {}", s["vocab_page"]["total"], s["vocab_page"]["selected_count"]));
    let side = s["vocab"]["books"].as_array().and_then(|a| a.iter().find(|b| b["id"] == 1)).map(|b| b["count"].clone());
    r.check("W-26", side == Some(json!(24)), format!("侧栏生词本视图里也没了:{side:?}"));
    let _ = app.action("vocab_page", json!({"op": "sort", "key": "word", "desc": false}));
    let first = state(&app)["vocab_page"]["rows"][0]["word"].clone();
    r.check("W-25", first == "word000", format!("按字母升序第一行 {first}"));
    let _ = app.action("vocab_page", json!({"op": "select_page"}));
    let _ = app.action("vocab_page", json!({"op": "select_all"}));
    r.check("W-27", state(&app)["vocab_page"]["all_selected"] == true, "选中全部");
    shot(&app, &mut r, "W-27", "w27-all-selected.png");
    let _ = app.action("vocab_page", json!({"op": "clear"}));
    let _ = app.action("vocab_page", json!({"op": "lookup", "index": 0}));
    let _ = app.idle();
    let s = state(&app);
    r.check("W-28", s["view"] == "lookup" && s["current"]["word"] == "word000", format!("点词查词:{} {}", s["view"], s["current"]["word"]));
    let _ = app.action("key", json!({"keys": "ctrl-4"}));
    let s = state(&app);
    r.check("W-28", s["vocab_page"]["sort"] == json!({"key": "word", "desc": false}), "再进来排序不变");
    let e = app.action("vocab_page", json!({"op": "page", "page": 99}));
    r.check("W-25", e.as_ref().is_err_and(|e| e.contains("400")), format!("页码越界:{e:?}"));
    // 空生词本
    let _ = app.action("vocab_create", json!({"name": "空本"}));
    let id = state(&app)["vocab"]["books"].as_array().and_then(|a| a.last()).and_then(|b| b["id"].as_u64()).unwrap_or(0);
    let _ = app.action("vocab_page", json!({"op": "book", "id": id}));
    let s = state(&app);
    r.check("W-27", s["vocab_page"]["empty_text"] == "这个生词本还是空的", format!("空:{}", s["vocab_page"]["empty_text"]));
    shot(&app, &mut r, "W-27", "w27-empty.png");
    let _ = app.action("set_view", json!({"view": "lookup"}));

    // ---------- W-01 ~ W-06、W-15、W-21:双击和划词、取词组合键(调试接口,假的文字来源) ----------
    select_checks(&app, &mut r, t);

    // ---------- W-34:重启后保持,没有 -wal / -shm ----------
    let before = state(&app);
    let hist_n = before["search_history"]["count"].clone();
    let books_n = before["vocab"]["books"].as_array().map_or(0, Vec::len);
    r.ok("W-34", app.quit(t));
    let leftover: Vec<String> = fs::read_dir(&config).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with("-wal") || n.ends_with("-shm")).collect()).unwrap_or_default();
    r.check("W-34", leftover.is_empty(), format!("退出后遗留:{leftover:?}"));
    let app = App::launch(t);
    let s = wait_ready(&app);
    r.check("W-34", s["search_history"]["count"] == hist_n, format!("历史 {} → {}", hist_n, s["search_history"]["count"]));
    r.check("W-34", s["vocab"]["books"].as_array().map_or(0, Vec::len) == books_n, "生词本个数相同");
    r.check("W-31", s["words_db"]["migration"]["done"] == false, "重启后不再迁移");
    let _ = app.lookup("serendipity");
    r.note("W-34", format!("重启后 serendipity 的次数:{:?}", count(&app)));

    // ---------- W-33:写不进去 ----------
    r.ok("W-33", app.post("/options", json!({"db_fail_writes": true})));
    let _ = app.lookup("quixotic");
    let ok = app.wait_state(Duration::from_secs(5), |s| s["words_db"]["last_write_error"].is_string()).is_ok();
    let st = state(&app);
    r.check("W-33", ok && st["status"].as_str().is_some_and(|x| x.contains("查词记录没有保存")), format!("状态栏:{}", st["status"]));
    let _ = app.post("/options", json!({"db_fail_writes": false}));
    let _ = app.lookup("ephemeral");
    let ok = app.wait_state(Duration::from_secs(5), |s| s["words_db"]["last_write_error"].is_null() && s["words_db"]["pending"] == 0).is_ok();
    r.check("W-33", ok, "恢复后补写进去");
    r.ok("W-33", app.quit(t));

    // ---------- W-32:坏的数据库 ----------
    let db = config.join("words.db");
    let junk: Vec<u8> = (0..100u8).collect();
    let _ = fs::remove_file(config.join("words.db-wal"));
    let _ = fs::remove_file(config.join("words.db-shm"));
    fs::write(&db, &junk).unwrap();
    let app = App::launch(t);
    let s = wait_ready(&app);
    r.check("W-32", s["status"].as_str().is_some_and(|x| x.contains("查词记录数据库打不开,本次的改动不会保存")), format!("状态栏:{}", s["status"]));
    let _ = app.lookup("apple");
    let _ = app.action("vocab_star", json!({"on": true}));
    r.check("W-32", star_on(&app) == Some(true), "星标照常(只在内存里)");
    r.ok("W-32", app.quit(t));
    r.check("W-32", fs::read(&db).ok() == Some(junk), "退出后 words.db 逐字节不变");

    r.finish();
}
