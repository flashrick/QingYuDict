//! 词典标签栏滚动的第 2 层检查:启动程序,通过调试接口操作和检查,不操控桌面。
//!
//!   cargo test -p app --test tabstrip_ui -- --ignored --test-threads=1
//!
//! 报告和截图写到 `target/qy-itest/tabstrip/`。验收标准见 `docs/验收/词典标签栏滚动.md`。
//! 词典都是现场合成的(`mdx/tests/builder`),不用真实词典目录,也不联网。

mod ui;

#[path = "../../mdx/tests/builder/mod.rs"]
mod builder;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use builder::{Comp, Spec};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "tabstrip";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\ncapture_enabled = false\ntheme = 9\n";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "词典标签栏滚动", name)
}

/// 合成 `n` 本词典(都有 `word00` ~ `word39`),写好设置
fn prepare(t: &Path, n: usize) -> Vec<PathBuf> {
    let good = Spec::new("2.0", Comp::Zlib).build();
    let dir = t.join("dicts");
    fs::create_dir_all(&dir).unwrap();
    let mut s = String::from(DEBUG);
    let mut paths = Vec::new();
    for i in 0..n {
        let p = dir.join(format!("合成词典{i:02}.mdx"));
        fs::write(&p, &good).unwrap();
        let _ = write!(s, "\n[[dict]]\npath = '{}'\n", p.display());
        paths.push(p);
    }
    let cfg = t.join("config").join("settings.toml");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(cfg, s).unwrap();
    paths
}

fn start(t: &Path) -> App {
    let app = App::launch(t);
    app.post(
        "/options",
        json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}),
    )
    .expect("设置调试选项");
    for _ in 0..3 {
        if app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000})).is_ok() {
            break;
        }
    }
    let _ = app.idle();
    app
}

/// 主窗口或取词框的 `tab_strip`、标签编号、当前标签
fn strip_of(s: &Value, target: &str) -> (Value, Vec<u64>, Option<u64>) {
    let node = match target.strip_prefix("popup:") {
        None => s["current"].clone(),
        Some(id) => s["popups"]
            .as_array()
            .and_then(|a| a.iter().find(|p| p["id"].as_u64().map(|x| x.to_string()).as_deref() == Some(id)).cloned())
            .unwrap_or_default(),
    };
    let keys = node["tabs"].as_array().map(|a| a.iter().filter_map(|t| t["key"].as_u64()).collect()).unwrap_or_default();
    (node["tab_strip"].clone(), keys, node["active_tab"].as_u64())
}

fn read(app: &App, target: &str) -> (Value, Vec<u64>, Option<u64>) {
    strip_of(&app.state().unwrap_or_default(), target)
}

fn ids(s: &Value) -> Vec<u64> {
    s["popups"].as_array().map(|a| a.iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn visible(st: &Value) -> Vec<u64> {
    st["visible"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

/// 派发之前先等标签栏再画完一帧:鼠标事件的命中测试用的是上一帧的排版,
/// 刚滚动或拖动过、新的一帧还没画出来时,点下去会落在旧的位置上
fn op(app: &App, target: &str, body: Value) -> Result<Value, String> {
    next_frame(app, target);
    let mut b = body;
    b["target"] = json!(target);
    app.action("tab_strip", b)
}

fn next_frame(app: &App, target: &str) {
    let (st, _, _) = read(app, target);
    let before = st["frames"].as_u64().unwrap_or(0);
    let _ = app.action("tab_strip", json!({"op": "frame", "target": target}));
    let t = target.to_string();
    let _ = app.wait_state(Duration::from_secs(5), |s| strip_of(s, &t).0["frames"].as_u64().unwrap_or(0) > before);
}

/// 等标签栏满足条件(要等一帧画完)
fn wait_strip(app: &App, target: &str, f: impl Fn(&Value, &[u64], Option<u64>) -> bool) -> (Value, Vec<u64>, Option<u64>) {
    let t = target.to_string();
    let s = app
        .wait_state(Duration::from_secs(5), |s| {
            let (st, keys, active) = strip_of(s, &t);
            f(&st, &keys, active)
        })
        .unwrap_or_default();
    if s.is_null() { read(app, target) } else { strip_of(&s, target) }
}

/// W-01 ~ W-03、W-05:主窗口和取词框共用
fn common(app: &App, r: &mut Report, target: &str, tag: &str) {
    let (st, keys, _) = wait_strip(app, target, |st, keys, _| keys.len() == 30 && st["overflow"] == true);
    r.check("W-01", keys.len() == 30, format!("{tag}:30 个标签(实际 {})", keys.len()));
    let max = f(&st["max_offset"]);
    r.check(
        "W-01",
        st["overflow"] == true
            && max > 200.
            && f(&st["offset"]) == 0.
            && st["fade_left"] == false
            && st["fade_right"] == true
            && st["list_button"] == true,
        format!("{tag}:放不下时的初始状态 {st}"),
    );

    // W-02 滚轮
    let before = f(&st["offset"]);
    let res = op(app, target, json!({"op": "wheel", "lines": -3}));
    r.ok("W-02", res);
    let (st, _, _) = wait_strip(app, target, |st, _, _| f(&st["offset"]) > before);
    r.check("W-02", f(&st["offset"]) > before, format!("{tag}:往下滚 3 行后 offset {} → {}", before, st["offset"]));
    for _ in 0..50 {
        let _ = op(app, target, json!({"op": "wheel", "lines": -3}));
    }
    let (st, _, _) = wait_strip(app, target, |st, _, _| (f(&st["offset"]) - f(&st["max_offset"])).abs() < 0.5);
    r.check(
        "W-02",
        (f(&st["offset"]) - f(&st["max_offset"])).abs() < 0.5 && st["fade_right"] == false && st["fade_left"] == true,
        format!("{tag}:滚到最右边停住:{st}"),
    );
    for _ in 0..60 {
        let _ = op(app, target, json!({"op": "wheel", "lines": 3}));
    }
    let (st, _, _) = wait_strip(app, target, |st, _, _| f(&st["offset"]) == 0.);
    r.check("W-02", f(&st["offset"]) == 0. && st["fade_left"] == false, format!("{tag}:滚回最左边:{st}"));

    // W-03 拖动
    let (_, _, active0) = read(app, target);
    let res = op(app, target, json!({"op": "drag", "dx": -200}));
    r.ok("W-03", res);
    let (st, _, active1) = wait_strip(app, target, |st, _, _| f(&st["offset"]) > 1.);
    let off = f(&st["offset"]);
    r.check("W-03", (off - 200.).abs() <= 1., format!("{tag}:拖动 -200 后 offset {off}"));
    r.check("W-03", active1 == active0, format!("{tag}:拖动之后当前标签不变({active0:?} → {active1:?})"));
    // 小于阈值:算点击
    let vis = visible(&st);
    if let Some(&want) = vis.iter().find(|&&k| Some(k) != active1) {
        let (_, keys, _) = read(app, target);
        let from = keys.iter().position(|&k| k == want).unwrap_or(0);
        let res = op(app, target, json!({"op": "drag", "dx": -3, "from": from}));
        r.ok("W-03", res);
        let (_, _, a) = wait_strip(app, target, |_, _, a| a == Some(want));
        r.check("W-03", a == Some(want), format!("{tag}:移动 3 像素算点击,当前标签 {a:?}(应为 {want})"));
    } else {
        r.fail("W-03", format!("{tag}:没有可以点的可见标签:{st}"));
    }

    // W-05 展开面板
    let res = op(app, target, json!({"op": "toggle_list"}));
    r.ok("W-05", res);
    let (st, keys, _) = wait_strip(app, target, |st, _, _| st["list_open"] == true);
    r.check("W-05", st["list_open"] == true, format!("{tag}:点 ⌄ 后面板展开"));
    if let Ok((png, _, _)) = app.screenshot(target) {
        ui::save_in(SUB, &format!("{tag}-list-open.png"), &png);
    }
    let want = keys.get(20).copied().unwrap_or(0);
    let res = op(app, target, json!({"op": "pick", "key": want}));
    r.ok("W-05", res);
    let (st, _, a) = wait_strip(app, target, |st, _, a| st["list_open"] == false && a == Some(want) && visible(st).contains(&want));
    r.check(
        "W-05",
        st["list_open"] == false && a == Some(want) && visible(&st).contains(&want),
        format!("{tag}:点面板里的第 21 个标签后面板收起,当前标签 {a:?}(应为 {want}),可见 {:?}", visible(&st)),
    );
    let res = op(app, target, json!({"op": "pick", "key": want}));
    r.check("W-05", res.is_err(), format!("{tag}:面板收起时 pick 被拒绝:{res:?}"));
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn tabstrip_many() {
    let mut r = report("many");
    let tmp = Tmp::new("tabstrip-many");
    let t = tmp.path();
    prepare(t, 30);
    let app = start(t);

    match app.lookup("word05") {
        Ok(q) => {
            let _ = app.wait_page(q);
        }
        Err(e) => r.fail("W-01", format!("查 word05:{e}")),
    }
    let _ = app.idle();
    if let Ok((png, _, _)) = app.screenshot("main") {
        ui::save_in(SUB, "main-30-tabs.png", &png);
    }
    common(&app, &mut r, "main", "主窗口");

    // W-04 跟随
    let (_, keys, _) = read(&app, "main");
    if let Some(&k15) = keys.get(15) {
        // 上一步点过标签:页面在 600 毫秒内以点的那本为准(shell.js 的 chosen),等它过去
        std::thread::sleep(Duration::from_millis(800));
        // 页面自己滚到第 16 本:页面发来的消息与真实滚动相同
        let _ = app.eval(&format!("document.getElementById('d{k15}').scrollIntoView({{block: 'start'}}); return true;"));
        let (st, _, a) = wait_strip(&app, "main", |st, _, a| a == Some(k15) && visible(st).contains(&k15));
        r.check(
            "W-04",
            a == Some(k15) && visible(&st).contains(&k15),
            format!("页面滚到第 16 本后,当前标签 {a:?},可见 {:?}", visible(&st)),
        );
    }
    if let Some(&last) = keys.last() {
        let _ = app.action("scroll_to_dict", json!({"key": last}));
        let (st, _, _) = wait_strip(&app, "main", |st, _, _| visible(st).contains(&last));
        r.check("W-04", visible(&st).contains(&last), format!("scroll_to_dict 最后一本({last})后它可见:{:?}", visible(&st)));
    }
    match app.lookup("word06") {
        Ok(q) => {
            let _ = app.wait_page(q);
        }
        Err(e) => r.fail("W-04", format!("查 word06:{e}")),
    }
    let (st, keys, a) = wait_strip(&app, "main", |st, keys, _| keys.first().is_some_and(|k| visible(st).contains(k)));
    r.check(
        "W-04",
        keys.first().is_some_and(|k| visible(&st).contains(k)) && a == keys.first().copied(),
        format!("查新词后回到最左边:offset {},当前标签 {a:?}", st["offset"]),
    );

    // W-07 取词框
    let before: Vec<u64> = ids(&app.state().unwrap_or_default());
    match app.action("popup", json!({"text": "word05"})) {
        Ok(_) => {
            let s = app
                .wait_state(Duration::from_secs(10), |s| ids(s).iter().any(|i| !before.contains(i)))
                .unwrap_or_default();
            match ids(&s).into_iter().find(|i| !before.contains(i)) {
                Some(id) => {
                    let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}));
                    // 钉住:检查期间桌面上的点击不会把框关掉
                    let _ = app.action("popup_action", json!({"id": id, "op": "pin"}));
                    common(&app, &mut r, &format!("popup:{id}"), "取词框");
                }
                None => r.fail("W-07", "弹框后状态里没有新的取词框"),
            }
        }
        Err(e) => r.fail("W-07", format!("popup word05:{e}")),
    }

    let _ = app.quit(t);
    r.finish();
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn tabstrip_few() {
    let mut r = report("few");
    let tmp = Tmp::new("tabstrip-few");
    let t = tmp.path();
    prepare(t, 2);
    let app = start(t);
    if let Ok(q) = app.lookup("word05") {
        let _ = app.wait_page(q);
    }
    let _ = app.idle();
    let (st, keys, _) = wait_strip(&app, "main", |_, keys, _| keys.len() == 2);
    r.check(
        "W-06",
        keys.len() == 2 && st["overflow"] == false && st["list_button"] == false && st["fade_left"] == false && st["fade_right"] == false,
        format!("2 本词典时放得下:{st}"),
    );
    let _ = op(&app, "main", json!({"op": "wheel", "lines": -3}));
    let _ = app.idle();
    let (st, _, _) = read(&app, "main");
    r.check("W-06", f(&st["offset"]) == 0., format!("滚轮不起作用:offset {}", st["offset"]));
    let _ = app.quit(t);
    r.finish();
}
