//! 第 6 阶段(取词框)的第 2 层检查:启动程序,通过调试接口和系统查询检查,不操控桌面。
//!
//!   cargo test -p app --test stage6_ui -- --ignored --test-threads=1
//!   cargo test --release -p app --test stage6_ui -- --ignored --test-threads=1 stage6_perf
//!
//! 报告、状态快照、截图写到 `target/qy-itest/stage6/`。验收标准见 `docs/验收/第6阶段-取词框.md`。
//! 检查程序可以向测试实例的窗口发消息、调用 `SetWindowPos` 改它的大小、做只读的系统查询;
//! 不发真实的鼠标和按键,不碰剪贴板,不操作其他程序的窗口。
//! 启动后第一件事是 `activate_popups = false`(D8):弹框不抢前台,不打扰正在用电脑的人。

mod ui;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use platform::screen::{self, Rect};
use platform::{clipboard, probe};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage6";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";

/// 当前页面里各词典框架的 `data-dict`,按页面顺序
const FRAMES: &str = "return Array.from(document.querySelectorAll('section.qy-dict')).map(function (s) { return +s.dataset.dict; });";
/// 每一段的词典编号和还原提示
const HINTS: &str = "return Array.from(document.querySelectorAll('section.qy-dict')).map(function (s) { \
     var h = s.querySelector('.qy-hint'); return [+s.dataset.dict, h ? h.innerText.trim() : null]; });";
/// 外壳页面的文字(提示页)
const BODY_TEXT: &str = "return document.body ? document.body.innerText.trim() : '';";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 6 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

// ---------------- 启动 ----------------

/// 写设置、启动、关掉抢前台和打开外部链接,等词典打开。`dicts` 里不存在的路径不预建索引。
fn launch(tmp: &Tmp, dicts: &[PathBuf], extra: &str, prebuild: bool) -> App {
    let t = tmp.path();
    let real: Vec<PathBuf> = dicts.iter().filter(|p| p.exists()).cloned().collect();
    if prebuild && !real.is_empty() {
        ui::prebuild(&real, &t.join("cache").join("index"));
    }
    ui::write_settings(&t.join("config").join("settings.toml"), dicts, &format!("{DEBUG}{extra}"));
    let app = App::launch(t);
    app.post("/options", json!({"activate_popups": false, "open_external": false})).expect("设置调试选项");
    app
}

fn wait_dicts(app: &App) {
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
}

// ---------------- 取词框 ----------------

fn popups(s: &Value) -> Vec<Value> {
    s["popups"].as_array().cloned().unwrap_or_default()
}

fn find(s: &Value, id: u64) -> Option<Value> {
    popups(s).into_iter().find(|p| p["id"] == json!(id))
}

fn ids(app: &App) -> Vec<u64> {
    app.state().map(|s| popups(&s).iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default()
}

fn hwnd(p: &Value) -> isize {
    p["hwnd"].as_i64().unwrap_or(0) as isize
}

fn rect_of(v: &Value) -> Option<Rect> {
    let n = |k: &str| v[k].as_i64().map(|x| x as i32);
    Some(Rect { left: n("x")?, top: n("y")?, right: n("x")? + n("width")?, bottom: n("y")? + n("height")? })
}

/// 等一个新的取词框出现并显示,返回编号
fn wait_new(app: &App, before: &[u64]) -> Result<u64, String> {
    let s = app.wait_state(Duration::from_secs(10), |s| {
        popups(s).iter().any(|p| p["visible"] == true && !before.contains(&p["id"].as_u64().unwrap_or(0)))
    })?;
    popups(&s)
        .iter()
        .filter_map(|p| p["id"].as_u64())
        .find(|id| !before.contains(id))
        .ok_or_else(|| "没有新的取词框".to_string())
}

/// 等这个框的页面加载完、高度不再变,返回它的状态
fn settle(app: &App, id: u64) -> Result<Value, String> {
    app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}))?;
    let start = Instant::now();
    let mut last: Option<Value> = None;
    let mut stable_since = Instant::now();
    loop {
        let s = app.get("/state?candidates=0")?;
        let p = find(&s, id).ok_or_else(|| format!("取词框 {id} 不见了"))?;
        let now = (p["outer"].clone(), p["content_h"].clone());
        if last.as_ref() != Some(&json!([now.0, now.1])) {
            last = Some(json!([now.0, now.1]));
            stable_since = Instant::now();
        } else if stable_since.elapsed() >= Duration::from_millis(500) {
            return Ok(p);
        }
        if start.elapsed() > Duration::from_secs(8) {
            return Ok(p);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `action/popup`:弹框、等加载完,返回(编号, 状态)
fn open(app: &App, text: &str, at: Option<(i32, i32)>) -> Result<(u64, Value), String> {
    let before = ids(app);
    let at = at.map(|(x, y)| json!([x, y]));
    app.action("popup", json!({"text": text, "at": at}))?;
    let id = wait_new(app, &before)?;
    Ok((id, settle(app, id)?))
}

fn pstate(app: &App, id: u64) -> Option<Value> {
    app.get("/state?candidates=0").ok().and_then(|s| find(&s, id))
}

fn eval_in(app: &App, target: &str, script: &str) -> Result<Value, String> {
    let r = app.post("/eval", json!({"script": script, "target": target, "timeout_ms": 10000}))?;
    if r["ok"] == json!(true) { Ok(r["value"].clone()) } else { Err(format!("脚本出错: {}", r["error"])) }
}

fn pev(app: &App, id: u64, script: &str) -> Result<Value, String> {
    eval_in(app, &format!("popup:{id}"), script)
}

fn frames_in(app: &App, target: &str) -> Vec<u64> {
    eval_in(app, target, FRAMES)
        .ok()
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()))
        .unwrap_or_default()
}

fn op(app: &App, id: u64, body: Value) -> Result<Value, String> {
    let mut b = body;
    b["id"] = json!(id);
    app.action("popup_action", b)
}

/// 等这个框的窗口销毁
fn wait_gone(app: &App, id: u64, h: isize, timeout: Duration) -> bool {
    ui::system::wait_for(timeout, || !probe::is_window(h) && pstate(app, id).is_none())
}

fn close(app: &App, id: u64, h: isize) {
    let _ = op(app, id, json!({"op": "close"}));
    wait_gone(app, id, h, Duration::from_secs(3));
}

fn close_all(app: &App) {
    if let Ok(s) = app.state() {
        for p in popups(&s) {
            close(app, p["id"].as_u64().unwrap_or(0), hwnd(&p));
        }
    }
}

/// 等这个框的某个字段满足条件
fn wait_popup(app: &App, id: u64, timeout: Duration, f: impl Fn(&Value) -> bool) -> Option<Value> {
    let start = Instant::now();
    loop {
        if let Some(p) = pstate(app, id)
            && f(&p)
        {
            return Some(p);
        }
        if start.elapsed() > timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn primary_monitor() -> screen::Monitor {
    screen::set_dpi_aware();
    let list = screen::monitors();
    list.iter().copied().find(|m| m.area.left == 0 && m.area.top == 0).or(list.first().copied()).expect("没有显示器")
}

fn inside(r: Rect, w: Rect) -> bool {
    r.left >= w.left && r.top >= w.top && r.right <= w.right && r.bottom <= w.bottom
}

fn contains(r: Rect, (x, y): (i32, i32)) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// 本地词典的编号,按显示顺序
fn local_keys(s: &Value) -> Vec<u64> {
    s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()).unwrap_or_default()
}

fn slot_of(s: &Value, i: usize) -> u64 {
    s["dicts"].as_array().and_then(|a| a.iter().filter(|d| d["kind"] == "local").nth(i)).and_then(|d| d["slot"].as_u64()).unwrap_or(0)
}

fn client_h(p: &Value) -> i64 {
    p["client"]["height"].as_i64().unwrap_or(0)
}

fn png_pixel(png: &[u8], x: u32, y: u32) -> Option<[u8; 3]> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let n = info.color_type.samples();
    let i = ((y * info.width + x) as usize) * n;
    buf.get(i..i + 3).map(|p| [p[0], p[1], p[2]])
}

fn distinct_colors(png: &[u8]) -> usize {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let Ok(mut reader) = decoder.read_info() else { return 0 };
    let mut buf = vec![0; reader.output_buffer_size()];
    let Ok(info) = reader.next_frame(&mut buf) else { return 0 };
    let bytes = info.color_type.samples();
    let mut set = std::collections::HashSet::new();
    for px in buf[..info.buffer_size()].chunks(bytes).step_by(7) {
        set.insert(px.to_vec());
        if set.len() > 50 {
            break;
        }
    }
    set.len()
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    let n = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
    a.iter().zip(b).all(|(x, y)| (*x as i32 - y as i32).abs() <= tol)
}

fn js(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ui/js").join(name)).expect("读检查脚本")
}

// ---------------- 主检查 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage6_popup() {
    ui::require_dicts();
    let mut r = report("popup");
    let user_dirs = ui::UserDirs::before();
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let seq_before = clipboard::sequence();
    let mon = primary_monitor();
    let work = mon.work;
    let center = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);

    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage6");
    let app = launch(&tmp, &dicts, "", true);
    wait_dicts(&app);
    let s0 = app.state().expect("状态");
    let keys = local_keys(&s0);
    let (lk, ok_, ck) = (keys.first().copied().unwrap_or(0), keys.get(1).copied().unwrap_or(1), keys.get(2).copied().unwrap_or(2));
    let main_hwnd = s0["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
    let pid = s0["pid"].as_u64().unwrap_or(0) as u32;
    r.check("准备", keys.len() == 3, format!("3 本本地词典的编号 {keys:?}"));
    r.check("准备", s0["options"]["activate_popups"] == false, "activate_popups 已关掉(D8)");

    // ---------- W-01 备用框 ----------
    let spare = app.wait_state(Duration::from_secs(3), |s| !s["spare"].is_null());
    match &spare {
        Ok(s) => {
            let sp = &s["spare"];
            let h = sp["hwnd"].as_i64().unwrap_or(0) as isize;
            r.check("W-01", probe::is_window(h) && !screen::is_visible(h), format!("备用框 {sp} 存在、不可见"));
            r.check("W-01", find(s, sp["id"].as_u64().unwrap_or(0)).is_none(), "备用框不在 popups 里");
        }
        Err(e) => r.fail("W-01", format!("启动后 3 秒内没有备用框:{e}")),
    }
    let spare_id = spare.as_ref().ok().and_then(|s| s["spare"]["id"].as_u64());
    let _ = app.wait_state(Duration::from_secs(10), |s| s["spare"]["ready"] == true);

    // ---------- W-02 弹框与查询 ----------
    let main_before = app.state().map(|s| (s["current"]["word"].clone(), s["history"].clone())).unwrap_or_default();
    match open(&app, "went", Some(center)) {
        Ok((id, p)) => {
            r.check("W-01", Some(id) == spare_id && p["from_spare"] == true, format!("用的是备用框 {spare_id:?}:{id},from_spare {}", p["from_spare"]));
            let refill = app.wait_state(Duration::from_millis(1500), |s| s["spare"]["id"].as_u64().is_some_and(|n| Some(n) != spare_id));
            r.check("W-01", refill.is_ok(), "1.5 秒内补建了编号不同的备用框");
            r.check("W-02", p["visible"] == true && p["word"] == "went", format!("word {}", p["word"]));
            let f = frames_in(&app, &format!("popup:{id}"));
            r.check("W-02", f == keys, format!("框架 {f:?},应为 {keys:?}"));
            let names: Vec<Value> = s0["dicts"].as_array().unwrap().iter().filter(|d| d["kind"] == "local").map(|d| d["name"].clone()).collect();
            let tabs: Vec<Value> = p["tabs"].as_array().cloned().unwrap_or_default().iter().map(|t| t["title"].clone()).collect();
            r.check("W-02", tabs == names, format!("标签 {tabs:?}"));
            let main_after = app.state().map(|s| (s["current"]["word"].clone(), s["history"].clone())).unwrap_or_default();
            r.check("W-02", main_after == main_before, "主窗口的 current 和 history 不变");
            save("W-02-state.json", &pretty(&app.state().unwrap_or_default()));
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-02", e),
    }

    // ---------- W-03 还原提示 ----------
    for word in ["studies", "bigger"] {
        let Ok((id, p)) = open(&app, word, Some(center)) else {
            r.fail("W-03", format!("{word}:没有弹出"));
            continue;
        };
        let in_popup = pev(&app, id, HINTS).unwrap_or_default();
        let _ = app.lookup(word);
        let in_main = app.eval(HINTS).unwrap_or_default();
        r.check("W-03", in_popup == in_main && !in_popup.is_null(), format!("{word}:取词框 {in_popup},主窗口 {in_main}"));
        let lemma = if word == "studies" { "study" } else { "big" };
        let want = format!("{word} 是 {lemma} 的变形");
        let has = in_popup.as_array().is_some_and(|a| a.iter().any(|x| x[1] == json!(want)));
        r.check("W-03", has, format!("至少一段有\u{201C}{want}\u{201D}"));
        close(&app, id, hwnd(&p));
    }
    if let Ok((id, p)) = open(&app, "running", Some(center)) {
        let h = pev(&app, id, HINTS).unwrap_or_default();
        let l_hint = h.as_array().and_then(|a| a.iter().find(|x| x[0] == json!(lk))).map(|x| x[1].clone());
        r.check("W-03", l_hint == Some(Value::Null), format!("running:朗文段没有还原提示 {l_hint:?}(G-24)"));
        close(&app, id, hwnd(&p));
    }

    // ---------- W-04 读剪贴板这一段 ----------
    let trigger = |body: Value| -> Result<(u64, Value), String> {
        let before = ids(&app);
        let mut b = body;
        b["at"] = json!([center.0, center.1]);
        app.action("capture_trigger", b)?;
        let id = wait_new(&app, &before)?;
        Ok((id, settle(&app, id)?))
    };
    match trigger(json!({"text": "\u{201C}Running,\u{201D}\r\n"})) {
        Ok((id, p)) => {
            r.check("W-04", p["word"] == "Running", format!("\u{201C}Running,\u{201D}⏎ → {}", p["word"]));
            let f = frames_in(&app, &format!("popup:{id}"));
            r.check("W-04", !f.is_empty(), format!("与查 running 一样有结果:{f:?}"));
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-04", e),
    }
    match trigger(json!({"text": "give\r\nup"})) {
        Ok((id, p)) => {
            r.check("W-04", p["word"] == "give up", format!("give⏎up → {}", p["word"]));
            let f = frames_in(&app, &format!("popup:{id}"));
            r.check("W-04", f.contains(&lk), format!("朗文里有结果:{f:?}"));
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-04", e),
    }
    for (what, body) in [
        ("只有空白", json!({"text": " \r\n\t "})),
        ("序号没变", json!({"text": "running", "changed": false})),
        ("没有文本格式", json!({"text": "running", "has_text": false})),
    ] {
        let s1 = app.state().unwrap_or_default();
        let (n1, i1) = (popups(&s1).len(), s1["capture"]["ignored"].as_u64().unwrap_or(0));
        let mut b = body;
        b["at"] = json!([center.0, center.1]);
        let _ = app.action("capture_trigger", b);
        std::thread::sleep(Duration::from_millis(1000));
        let s2 = app.state().unwrap_or_default();
        let (n2, i2) = (popups(&s2).len(), s2["capture"]["ignored"].as_u64().unwrap_or(0));
        r.check("W-04", n2 == n1 && i2 == i1 + 1, format!("{what}:框数 {n1}→{n2},ignored {i1}→{i2},{}", s2["capture"]["last_trigger"]));
    }
    match trigger(json!({"text": "a".repeat(6000)})) {
        Ok((id, p)) => {
            let n = p["word"].as_str().map(|w| w.chars().count()).unwrap_or(0);
            r.check("W-04", n == 5000 && p["page"] == "translation", format!("6000 字 → {n} 字,{}", p["page"]));
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-04", e),
    }
    r.check("W-04", clipboard::sequence() == seq_before, "系统剪贴板的序号不变");

    // ---------- W-05 位置 ----------
    let pts = [
        ("中央", center),
        ("离右边 20", (work.right - 20, center.1)),
        ("离下边 20", (center.0, work.bottom - 20)),
        ("右下角", (work.right - 5, work.bottom - 5)),
    ];
    for (name, pt) in pts {
        let Ok((id, p)) = open(&app, "went", Some(pt)) else {
            r.fail("W-05", format!("{name}:没有弹出"));
            continue;
        };
        let outer = rect_of(&p["outer"]);
        let frame_h = p["outer"]["height"].as_i64().unwrap_or(0) - client_h(&p);
        let max_h = (((560. * mon.scale).round() as i64) + frame_h).min((work.bottom - work.top) as i64);
        let (below_top, above_bottom) = (pt.1 as i64 + 12, pt.1 as i64 - 12);
        let want_side = if below_top + max_h <= work.bottom as i64 {
            "below"
        } else if above_bottom - max_h >= work.top as i64 {
            "above"
        } else if work.bottom as i64 - below_top >= above_bottom - work.top as i64 {
            // 上下都放不下最高高度:放在空间大的一边,只长到那一边的空间
            "below"
        } else {
            "above"
        };
        r.check(
            "W-05",
            outer.is_some_and(|o| inside(o, work) && !contains(o, pt)) && p["side"] == want_side,
            format!("{name} {pt:?}:外框 {outer:?},在 {}(应为 {want_side}),可用区域 {work:?}", p["side"]),
        );
        r.check("W-05", (p["scale"].as_f64().unwrap_or(0.) - mon.scale as f64).abs() < 0.01, format!("{name}:scale {}", p["scale"]));
        close(&app, id, hwnd(&p));
    }

    // ---------- W-06 高度、W-07 不留空白 ----------
    // 靠近屏幕上边:下方放得下最高高度(屏幕正中时上下都放不下,框只长到那一边的空间,见 W-05)
    let high = (center.0, work.top + 40);
    for word in ["cargo", "qwertyzxcv", "went", "apple"] {
        let Ok((id, p)) = open(&app, word, Some(high)) else {
            r.fail("W-06", format!("{word}:没有弹出"));
            continue;
        };
        let ch = client_h(&p);
        let s = mon.scale as f64;
        match word {
            "cargo" => r.check("W-06", (ch - (560. * s).round() as i64).abs() <= 2, format!("cargo:客户区高 {ch},应为 560 × {s}")),
            "qwertyzxcv" => r.check("W-06", (ch - (240. * s).round() as i64).abs() <= 2, format!("qwertyzxcv:客户区高 {ch},应为 240 × {s}")),
            "went" => {
                let content = p["content_h"].as_f64().unwrap_or(0.);
                let tabs = if p["tabs"].as_array().is_some_and(|a| !a.is_empty()) { 32. } else { 0. };
                let want = ((content + 34. + tabs + 2.).clamp(240., 560.) * s).round() as i64;
                r.check("W-06", (ch - want).abs() <= 2, format!("went:客户区高 {ch},按内容 {content} 应为 {want}(3 本词典时内容很长,到最高)"));
            }
            _ => {}
        }
        if let Some(o) = rect_of(&p["outer"]) {
            r.check("W-06", inside(o, work), format!("{word}:变高后外框 {o:?} 在可用区域内"));
        }
        // W-07(P-01)
        if word != "qwertyzxcv" {
            let h = hwnd(&p);
            let client = probe::client_size(h);
            let bottom = probe::child_rects(h).iter().map(|c| c.3).max();
            let ok = matches!((client, bottom), (Some((_, ch)), Some(b)) if (ch - b).abs() <= 4);
            r.check("W-07", ok, format!("{word}:客户区 {client:?},WebView 下边缘 {bottom:?}"));
        }
        close(&app, id, hwnd(&p));
    }
    // 放在鼠标上方的框:变高前后下边不动
    let low = (center.0, work.bottom - 20);
    if let Ok((id, p)) = open(&app, "cargo", Some(low)) {
        let o = rect_of(&p["outer"]);
        r.check(
            "W-06",
            p["side"] == "above" && o.is_some_and(|o| (o.bottom - (low.1 - 12)).abs() <= 1),
            format!("鼠标在下边:side {},外框 {o:?},下边应为 {}", p["side"], low.1 - 12),
        );
        close(&app, id, hwnd(&p));
    }

    // ---------- W-08 命中测试、W-09 改大小 ----------
    if let Ok((id, p)) = open(&app, "cargo", Some(center)) {
        let h = hwnd(&p);
        if let Some((left, top, right, bottom)) = probe::window_rect(h) {
            let (mx, my) = ((left + right) / 2, (top + bottom) / 2);
            let at = |x, y| probe::hit_test(h, x, y);
            for (name, got, want) in [
                ("左边", at(left + 2, my), 10),
                ("右边", at(right - 3, my), 11),
                ("下边", at(mx, bottom - 3), 15),
                ("左下角", at(left + 2, bottom - 3), 16),
                ("右下角", at(right - 3, bottom - 3), 17),
                ("中间", at(mx, my), 1),
            ] {
                r.check("W-08", got == Some(want), format!("{name}:{got:?}(应为 {want})"));
            }
            // 顶栏:gpui 按最近一次鼠标移动的位置判断是不是拖动区(不看 WM_NCHITTEST 里的坐标),
            // 所以先向框发一条 WM_MOUSEMOVE(与鼠标真的移过去时系统发的相同),再问命中测试
            let bar = &p["bar"];
            let client = screen::client_rect_on_screen(h);
            for (name, want) in [("back", 1), ("forward", 1), ("title", 2), ("pin", 1), ("close", 1)] {
                let got = rect_of(&bar[name]).zip(client).and_then(|(b, c)| {
                    let (x, y) = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
                    let lparam = (((y - c.top) as isize & 0xFFFF) << 16) | ((x - c.left) as isize & 0xFFFF);
                    probe::send(h, 0x0200, 0, lparam);
                    std::thread::sleep(Duration::from_millis(150));
                    at(x, y)
                });
                r.check("W-08", got == Some(want), format!("顶栏 {name} {}:{got:?}(应为 {want})", bar[name]));
            }

            // W-09(P-03):像拖边框一样改大小
            let (w, hh) = (right - left + 120, bottom - top - 100);
            screen::move_window(h, left, top, w, hh);
            let off = wait_popup(&app, id, Duration::from_secs(5), |p| p["auto_height"] == false);
            r.check("W-09", off.is_some(), "改过大小后 auto_height 变为假");
            std::thread::sleep(Duration::from_secs(2));
            let now = probe::window_rect(h).map(|(l, t, rr, b)| (rr - l, b - t));
            r.check("W-09", now == Some((w, hh)), format!("2 秒后大小仍是 {:?}:{now:?}", (w, hh)));
            let client = probe::client_size(h);
            let cb = probe::child_rects(h).iter().map(|c| c.3).max();
            r.check("W-09", matches!((client, cb), (Some((_, ch)), Some(b)) if (ch - b).abs() <= 4), format!("WebView 跟着变:客户区 {client:?},下边缘 {cb:?}"));
            let _ = op(&app, id, json!({"op": "lookup", "word": "apple"}));
            let _ = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] == "apple" && p["page_ready"] == true);
            std::thread::sleep(Duration::from_secs(1));
            let now = probe::window_rect(h).map(|(l, t, rr, b)| (rr - l, b - t));
            r.check("W-09", now == Some((w, hh)), format!("在这个框里查 apple 之后大小不变:{now:?}"));
            // 最小尺寸
            let frame_w = p["outer"]["width"].as_i64().unwrap_or(0) as i32 - p["client"]["width"].as_i64().unwrap_or(0) as i32;
            let frame_h = p["outer"]["height"].as_i64().unwrap_or(0) as i32 - client_h(&p) as i32;
            screen::move_window(h, left, top, 100, 100);
            std::thread::sleep(Duration::from_millis(500));
            let now = probe::window_rect(h).map(|(l, t, rr, b)| (rr - l, b - t));
            let (min_w, min_h) = ((320. * mon.scale).round() as i32 + frame_w, (240. * mon.scale).round() as i32 + frame_h);
            r.check(
                "W-09",
                now.is_some_and(|(w, hh)| w >= min_w - 1 && hh >= min_h - 1),
                format!("改成 100×100 → {now:?},不小于最小尺寸 {min_w}×{min_h}"),
            );
        }
        close(&app, id, h);
        if let Ok((id2, p2)) = open(&app, "went", Some(center)) {
            let w = p2["client"]["width"].as_i64().unwrap_or(0);
            let want = (380. * mon.scale as f64).round() as i64;
            r.check("W-09", p2["auto_height"] == true && (w - want).abs() <= 2, format!("下一个框是默认大小:客户区宽 {w}(应为 {want}),auto_height {}", p2["auto_height"]));
            close(&app, id2, hwnd(&p2));
        }
    }

    // ---------- W-10 框内操作 ----------
    let main_before = app.state().map(|s| (s["current"].clone(), s["history"].clone())).unwrap_or_default();
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let script = js("click_link.js")
            .replace("__DICT__", &lk.to_string())
            .replace("__PATTERN__", "\"^(?:entry|bword)://([^#].*)$\"")
            .replace("__SKIP__", "[\"went\"]");
        match pev(&app, id, &script) {
            Ok(v) if !v.is_null() => {
                let moved = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] != "went" && p["page_ready"] == true);
                let word = moved.as_ref().map(|p| p["word"].clone()).unwrap_or_default();
                let hist = moved.as_ref().map(|p| p["history"].clone()).unwrap_or_default();
                r.check("W-10", hist["items"] == json!(["went", word]) && hist["can_back"] == true, format!("点 {v} → {word},记录 {hist}"));
                let _ = op(&app, id, json!({"op": "back"}));
                let b = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] == "went");
                r.check("W-10", b.is_some(), "后退 → went");
                let _ = op(&app, id, json!({"op": "forward"}));
                let f = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] == word);
                r.check("W-10", f.is_some(), format!("前进 → {word}"));
            }
            other => r.fail("W-10", format!("朗文段里没有找到词条链接:{other:?}")),
        }
        let _ = settle(&app, id);
        let cur = pstate(&app, id).map(|p| p["word"].clone()).unwrap_or_default();
        let dbl = js("dblclick.js").replace("__DICT__", &lk.to_string()).replace("__SKIP__", &json!(["went", cur]).to_string());
        match pev(&app, id, &dbl) {
            Ok(Value::String(w)) => {
                let got = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&w)));
                r.check("W-10", got.is_some(), format!("双击 {w} → 在本框里查"));
            }
            other => r.fail("W-10", format!("双击没有找到词:{other:?}")),
        }
        let _ = op(&app, id, json!({"op": "lookup", "word": "teh"}));
        if wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] == "teh" && p["page_ready"] == true).is_some() {
            let v = pev(&app, id, "var a = document.querySelector('[data-word]'); if (!a) return null; a.click(); return a.dataset.word;");
            match v {
                Ok(Value::String(w)) => {
                    let got = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"] == json!(w));
                    r.check("W-10", got.is_some(), format!("teh 的第一条拼写建议 {w} → 查该词"));
                }
                other => r.fail("W-10", format!("teh 没有拼写建议:{other:?}")),
            }
        } else {
            r.fail("W-10", "查 teh 没有完成");
        }
        let main_after = app.state().map(|s| (s["current"].clone(), s["history"].clone())).unwrap_or_default();
        r.check("W-10", main_after.0["word"] == main_before.0["word"] && main_after.1 == main_before.1, "主窗口的 current 和 history 不变");
        close(&app, id, hwnd(&p));
    }

    // ---------- W-11 标签 ----------
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let _ = op(&app, id, json!({"op": "tab", "key": ok_}));
        let a = wait_popup(&app, id, Duration::from_secs(2), |p| p["active_tab"] == json!(ok_));
        std::thread::sleep(Duration::from_millis(300));
        let top = pev(&app, id, &format!("return document.getElementById('d{ok_}').getBoundingClientRect().top;")).unwrap_or_default();
        r.check("W-11", a.is_some() && top.as_f64().is_some_and(|t| t.abs() <= 48.), format!("点 O 的标签:active_tab {:?},O 段的上边 {top}", a.map(|p| p["active_tab"].clone())));
        // 点标签后 600 毫秒内滚动仍以点的那本为准(shell.js 的 chosen),等它过去
        std::thread::sleep(Duration::from_millis(700));
        let _ = pev(&app, id, &format!("document.getElementById('d{ck}').scrollIntoView(); window.dispatchEvent(new Event('scroll')); return window.scrollY;"));
        let c = wait_popup(&app, id, Duration::from_secs(1), |p| p["active_tab"] == json!(ck));
        r.check("W-11", c.is_some(), format!("滚到 C 段:1 秒内 active_tab 变为 {ck}"));
        let bad = op(&app, id, json!({"op": "tab", "key": 999}));
        r.check("W-11", bad.as_ref().is_err_and(|e| e.contains("409")), format!("没有的标签回 409:{bad:?}"));
        close(&app, id, hwnd(&p));
    }

    // ---------- W-12 固定与点击框外关闭 ----------
    let fg = |h: isize| app.action("foreground", json!({"hwnd": h}));
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let h = hwnd(&p);
        let _ = fg(main_hwnd);
        r.check("W-12", wait_gone(&app, id, h, Duration::from_millis(500)), "未固定的框:前台换成别的窗口,500 毫秒内关闭");
    }
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let h = hwnd(&p);
        let _ = fg(h);
        std::thread::sleep(Duration::from_millis(500));
        r.check("W-12", probe::is_window(h), "前台是它自己:不关");
        let _ = fg(0);
        std::thread::sleep(Duration::from_millis(500));
        r.check("W-12", probe::is_window(h), "前台为 0:不关");
        let _ = op(&app, id, json!({"op": "pin"}));
        let pinned = wait_popup(&app, id, Duration::from_secs(2), |p| p["pinned"] == true);
        r.check("W-12", pinned.is_some() && probe::ex_style(h) & probe::WS_EX_TOPMOST != 0, "固定:pinned 为真,窗口置顶");
        let _ = fg(main_hwnd);
        std::thread::sleep(Duration::from_millis(500));
        r.check("W-12", probe::is_window(h), "固定的框:前台换成别的,不关");
        let _ = op(&app, id, json!({"op": "unpin"}));
        let un = wait_popup(&app, id, Duration::from_secs(2), |p| p["pinned"] == false);
        let _ = fg(main_hwnd);
        r.check("W-12", un.is_some() && wait_gone(&app, id, h, Duration::from_millis(800)), "取消固定后再换前台:关闭");
    }
    if let (Ok((a, pa)), Ok((b, pb))) = (open(&app, "went", Some(center)), open(&app, "go", Some(center))) {
        let _ = op(&app, a, json!({"op": "pin"}));
        let _ = wait_popup(&app, a, Duration::from_secs(2), |p| p["pinned"] == true);
        let _ = fg(hwnd(&pa));
        let b_gone = wait_gone(&app, b, hwnd(&pb), Duration::from_secs(1));
        r.check("W-12", b_gone && probe::is_window(hwnd(&pa)), "A 固定、B 未固定,前台为 A:只关 B");
        close(&app, a, hwnd(&pa));
    }

    // ---------- W-13 关闭 ----------
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let spare_before = app.state().map(|s| s["spare"]["id"].clone()).unwrap_or_default();
        let _ = op(&app, id, json!({"op": "close"}));
        let gone = wait_gone(&app, id, hwnd(&p), Duration::from_secs(2));
        let spare_after = app.state().map(|s| s["spare"]["id"].clone()).unwrap_or_default();
        r.check("W-13", gone && spare_after == spare_before, format!("关闭按钮:窗口不在了,备用框 {spare_before} 不受影响"));
    }
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let _ = app.action("key", json!({"keys": "escape", "target": format!("popup:{id}")}));
        r.check("W-13", wait_gone(&app, id, hwnd(&p), Duration::from_secs(2)), "在框里按 Esc(gpui 区域):关闭");
    }
    for (pin, what) in [(false, "焦点在页面里按 Esc"), (true, "固定的框在页面里按 Esc(待用户决定第 5 条:能关)")] {
        if let Ok((id, p)) = open(&app, "went", Some(center)) {
            if pin {
                let _ = op(&app, id, json!({"op": "pin"}));
                let _ = wait_popup(&app, id, Duration::from_secs(2), |p| p["pinned"] == true);
            }
            let _ = pev(
                &app,
                id,
                "var f = document.querySelector('section.qy-dict iframe'); \
                 f.contentDocument.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true})); return true;",
            );
            r.check("W-13", wait_gone(&app, id, hwnd(&p), Duration::from_secs(2)), format!("{what}:关闭(G-05)"));
        }
    }

    // ---------- W-14 每次另开新框 ----------
    let mut opened = Vec::new();
    for w in ["went", "go", "apple", "cargo", "study"] {
        if let Ok((id, p)) = open(&app, w, Some(center)) {
            opened.push((id, hwnd(&p)));
        }
    }
    let uniq_ids: std::collections::HashSet<u64> = opened.iter().map(|x| x.0).collect();
    let uniq_h: std::collections::HashSet<isize> = opened.iter().map(|x| x.1).collect();
    r.check("W-14", opened.len() == 5 && uniq_ids.len() == 5 && uniq_h.len() == 5, format!("连弹 5 次:{opened:?}"));
    if let Some(&(_, last_h)) = opened.last() {
        // 新框到前台。之后几个框销毁时系统会再报前台变化,而测试时框不抢前台,真正的前台不是新框,
        // 新框也会随之关闭;"前台是框自己时不关它"已由 W-12 检查,这里只看之前的框
        let _ = fg(last_h);
        let others_gone = opened[..opened.len() - 1].iter().all(|(id, h)| wait_gone(&app, *id, *h, Duration::from_secs(2)));
        r.check("W-14", others_gone, "新框到前台后,之前未固定的框关闭(W-12 的路径)");
    }
    close_all(&app);
    if let Ok((a, pa)) = open(&app, "went", Some(center)) {
        let _ = op(&app, a, json!({"op": "pin"}));
        let _ = wait_popup(&app, a, Duration::from_secs(2), |p| p["pinned"] == true);
        if let Ok((b, pb)) = open(&app, "go", Some(center)) {
            let both = pstate(&app, a).is_some_and(|p| p["visible"] == true) && pb["visible"] == true && a != b;
            r.check("W-14", both, "第一个固定后再弹一个,两个都显示");
            close(&app, b, hwnd(&pb));
        }
        close(&app, a, hwnd(&pa));
    }

    // ---------- W-15 停用快捷取词后仍能点击框外关闭 ----------
    let _ = app.action("set_capture", json!({"enabled": false}));
    let s = app.state().unwrap_or_default();
    r.check("W-15", s["capture"]["hook"] == false && s["capture"]["foreground_hook"] == true, format!("capture {}", s["capture"]));
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let _ = op(&app, id, json!({"op": "pin"}));
        let _ = wait_popup(&app, id, Duration::from_secs(2), |p| p["pinned"] == true);
        let _ = op(&app, id, json!({"op": "unpin"}));
        let _ = wait_popup(&app, id, Duration::from_secs(2), |p| p["pinned"] == false);
        let _ = fg(main_hwnd);
        r.check("W-15", wait_gone(&app, id, hwnd(&p), Duration::from_secs(1)), "固定再取消固定,换前台 → 关闭");
    }

    // ---------- W-16 词典变化后跟着重查 ----------
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let target = format!("popup:{id}");
        let q0 = p["query"].clone();
        let hist0 = p["history"].clone();
        let o_slot = slot_of(&s0, 1);
        let _ = app.action("set_dict_enabled", json!({"slot": o_slot, "enabled": false}));
        let moved = wait_popup(&app, id, Duration::from_secs(10), |p| p["query"] != q0 && p["page_ready"] == true);
        let s = app.state().unwrap_or_default();
        let f = frames_in(&app, &target);
        r.check("W-16", moved.is_some() && f == local_keys(&s) && f.len() == 2, format!("停用 O:框架 {f:?},新的编号 {:?}", local_keys(&s)));
        r.check("W-16", moved.is_some_and(|p| p["history"] == hist0), "框的 history 不变");
        let q1 = pstate(&app, id).map(|p| p["query"].clone()).unwrap_or_default();
        let _ = app.action("set_dict_enabled", json!({"slot": o_slot, "enabled": true}));
        let _ = wait_popup(&app, id, Duration::from_secs(10), |p| p["query"] != q1 && p["page_ready"] == true);
        let f = frames_in(&app, &target);
        r.check("W-16", f.len() == 3, format!("重新启用:框架 {f:?}"));
        let q2 = pstate(&app, id).map(|p| p["query"].clone()).unwrap_or_default();
        let _ = app.action("move_dict", json!({"slot": slot_of(&s0, 2), "to": 0}));
        let _ = wait_popup(&app, id, Duration::from_secs(10), |p| p["query"] != q2 && p["page_ready"] == true);
        let s = app.state().unwrap_or_default();
        let f = frames_in(&app, &target);
        // 编号按显示顺序重排,只比编号看不出顺序:比标签的名字
        let names: Vec<Value> = s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local").map(|d| d["name"].clone()).collect()).unwrap_or_default();
        let tabs: Vec<Value> = pstate(&app, id).and_then(|p| p["tabs"].as_array().cloned()).unwrap_or_default().iter().map(|t| t["title"].clone()).collect();
        let c_name = s0["dicts"].as_array().and_then(|a| a.iter().filter(|d| d["kind"] == "local").nth(2)).map(|d| d["name"].clone());
        r.check(
            "W-16",
            f == local_keys(&s) && tabs == names && tabs.first() == c_name.as_ref(),
            format!("move_dict 把 C 移到第一:框架 {f:?},标签 {tabs:?},列表 {names:?}"),
        );
        let _ = app.action("move_dict", json!({"slot": slot_of(&s0, 2), "to": 2}));
        let _ = app.idle();
        close(&app, id, hwnd(&p));
    }
    // 后面的检查用原来的顺序
    let s0 = app.state().unwrap_or(s0);
    let keys = local_keys(&s0);
    let (lk, ok_, ck) = (keys[0], keys[1], keys[2]);

    // ---------- W-19 主题与反色 ----------
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let _ = app.action("set_theme", json!({"preset": 4}));
        let _ = app.idle();
        std::thread::sleep(Duration::from_millis(800));
        let _ = settle(&app, id);
        let var = "return getComputedStyle(document.documentElement).getPropertyValue('--paper-bg').trim();";
        let shell_var = "return getComputedStyle(document.documentElement).getPropertyValue('--shell-bg').trim();";
        let main_bg = app.eval(var).unwrap_or_default();
        let pop_bg = pev(&app, id, var).unwrap_or_default();
        let spare = app.state().ok().and_then(|s| s["spare"]["id"].as_u64());
        let spare_bg = spare.and_then(|sid| pev(&app, sid, var).ok()).unwrap_or_default();
        r.check("W-19", main_bg == pop_bg && main_bg == spare_bg && !main_bg.is_null(), format!("--paper-bg 主窗口 {main_bg},取词框 {pop_bg},备用框 {spare_bg}"));
        let shell_bg = app.eval(shell_var).ok().and_then(|v| v.as_str().and_then(parse_hex));
        let check_bar = |r: &mut Report, id: u64, what: &str| {
            let Some(p) = pstate(&app, id) else { return };
            let (Some(o), Some(t)) = (rect_of(&p["outer"]), rect_of(&p["bar"]["title"])) else { return };
            match app.screenshot(&format!("popup:{id}")) {
                Ok((png, _, _)) => {
                    save(&format!("W-19-{what}.png"), &png);
                    let px = png_pixel(&png, (t.right - 6 - o.left) as u32, ((t.top + t.bottom) / 2 - o.top) as u32);
                    r.check("W-19", matches!((px, shell_bg), (Some(a), Some(b)) if near(a, b, 8)), format!("{what}:顶栏中部的像素 {px:?},主题 04 的外壳底色 {shell_bg:?}"));
                }
                Err(e) => r.fail("W-19", e),
            }
        };
        check_bar(&mut r, id, "已显示的框");
        close(&app, id, hwnd(&p));
        if let Ok((id, p)) = open(&app, "went", Some(center)) {
            r.check("W-19", p["from_spare"] == true, "换主题后弹出的框用的是换主题前建的备用框");
            check_bar(&mut r, id, "备用框弹出");
            // 反色(第 5 阶段 W-17 的取词框部分)
            let _ = app.action("set_dict_invert", json!({"slot": slot_of(&s0, 0), "on": true}));
            let inv = |key: u64| {
                let script = format!(
                    "var f = document.querySelector('section.qy-dict[data-dict=\"{key}\"] iframe'); var d = f && f.contentDocument; \
                     return d && d.documentElement ? getComputedStyle(d.documentElement).filter : null;"
                );
                let start = Instant::now();
                loop {
                    let v = pev(&app, id, &script).unwrap_or_default();
                    if v.as_str().is_some_and(|f| f.contains("invert")) || start.elapsed() > Duration::from_secs(5) {
                        return v;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            };
            let l = inv(lk);
            let script = |key: u64| format!("var f = document.querySelector('section.qy-dict[data-dict=\"{key}\"] iframe'); return getComputedStyle(f.contentDocument.documentElement).filter;");
            let o = pev(&app, id, &script(ok_)).unwrap_or_default();
            let c = pev(&app, id, &script(ck)).unwrap_or_default();
            r.check("W-19", l.as_str().is_some_and(|f| f.contains("invert(1)")) && o == "none" && c == "none", format!("反色:L {l},O {o},C {c}"));
            let _ = app.action("set_dict_invert", json!({"slot": slot_of(&s0, 0), "on": false}));
            close(&app, id, hwnd(&p));
        }
        let _ = app.action("set_theme", json!({"preset": 9}));
        let _ = app.idle();
    }

    // ---------- W-20 外部链接 ----------
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        let url = "https://example.com/qy-w20";
        let script = js("external.js").replace("__DICT__", &lk.to_string()).replace("__URL__", &json!(url).to_string());
        let _ = pev(&app, id, &script);
        let want = json!({"url": url, "window": format!("popup:{id}")});
        let got = app.wait_state(Duration::from_secs(3), |s| s["external_link_windows"].as_array().is_some_and(|a| a.contains(&want)));
        r.check("W-20", got.is_ok(), format!("external_link_windows 里有 {want}"));
        close(&app, id, hwnd(&p));
    }

    // ---------- W-21 截图、W-22 圆角 ----------
    for theme in [9, 4, 17] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        let _ = app.idle();
        if let Ok((id, p)) = open(&app, "went", Some(center)) {
            match app.screenshot(&format!("popup:{id}")) {
                Ok((png, w, h)) => {
                    save(&format!("W-21-theme{theme:02}.png"), &png);
                    let size = (p["outer"]["width"].as_u64().unwrap_or(0) as u32, p["outer"]["height"].as_u64().unwrap_or(0) as u32);
                    r.check("W-21", distinct_colors(&png) > 1 && (w, h) == size, format!("主题 {theme:02}:{w}×{h}(外框 {size:?}),颜色 {}", distinct_colors(&png)));
                }
                Err(e) => r.fail("W-21", e),
            }
            close(&app, id, hwnd(&p));
        }
    }
    let spare = app.state().ok().and_then(|s| s["spare"]["id"].as_u64());
    if let Some(sid) = spare {
        let e = app.screenshot(&format!("popup:{sid}")).err().unwrap_or_default();
        r.check("W-21", e.contains("409"), format!("备用框截图:{e}"));
    }
    let e = app.screenshot("popup:999999").err().unwrap_or_default();
    r.check("W-21", e.contains("404"), format!("不存在的编号:{e}"));
    for (theme, want) in [(1, "square"), (5, "small"), (9, "round"), (17, "round")] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        let _ = app.idle();
        if let Ok((id, p)) = open(&app, "went", Some(center)) {
            r.check("W-22", p["corner"] == want, format!("主题 {theme:02}:corner {}(应为 {want})", p["corner"]));
            close(&app, id, hwnd(&p));
        }
    }
    let _ = app.action("set_theme", json!({"preset": 9}));
    let _ = app.idle();

    // ---------- W-23 选中查询按钮 ----------
    let select = |target: &str, n: usize| -> Option<String> {
        let script = js("select_words.js").replace("__DICT__", &lk.to_string()).replace("__N__", &n.to_string());
        eval_in(&app, target, &script).ok().and_then(|v| v.as_str().map(str::to_string))
    };
    let button_script = format!(
        "var f = document.querySelector('section.qy-dict[data-dict=\"{lk}\"] iframe'); return !!f.contentDocument.querySelector('qy-select');"
    );
    let click_button = format!(
        "var f = document.querySelector('section.qy-dict[data-dict=\"{lk}\"] iframe'); var h = f.contentDocument.querySelector('qy-select'); \
         if (!h) return false; h.shadowRoot.querySelector('button').click(); return true;"
    );
    if let Ok((id, p)) = open(&app, "give", Some(center)) {
        let target = format!("popup:{id}");
        match select(&target, 2) {
            Some(text) => {
                std::thread::sleep(Duration::from_millis(200));
                let shown = eval_in(&app, &target, &button_script).unwrap_or_default();
                r.check("W-23", shown == true, format!("选中 {text:?} 后出现查询按钮"));
                let _ = eval_in(&app, &target, &click_button);
                let got = wait_popup(&app, id, Duration::from_secs(10), |p| p["word"].as_str().is_some_and(|w| w.eq_ignore_ascii_case(&text)));
                let rec = got.as_ref().is_some_and(|p| p["history"]["items"].as_array().is_some_and(|a| a.len() == 2));
                r.check("W-23", got.is_some() && rec, format!("点按钮 → 本框查 {text:?} 并记入记录"));
            }
            None => r.fail("W-23", "朗文段里找不到连续的两个词"),
        }
        let _ = settle(&app, id);
        if let Some(text) = select(&target, 5) {
            std::thread::sleep(Duration::from_millis(200));
            let shown = eval_in(&app, &target, &button_script).unwrap_or_default();
            r.check("W-23", shown == false, format!("选中 5 个词 {text:?}:没有按钮"));
        }
        if select(&target, 1).is_some() {
            std::thread::sleep(Duration::from_millis(200));
            let _ = eval_in(&app, &target, "window.dispatchEvent(new Event('scroll')); return true;");
            let shown = eval_in(&app, &target, &button_script).unwrap_or_default();
            r.check("W-23", shown == false, "滚动后按钮消失");
        }
        close(&app, id, hwnd(&p));
    }
    if app.lookup("give").is_ok() {
        match select("main", 2) {
            Some(text) => {
                std::thread::sleep(Duration::from_millis(200));
                let shown = eval_in(&app, "main", &button_script).unwrap_or_default();
                let _ = eval_in(&app, "main", &click_button);
                let got = app.wait_state(Duration::from_secs(10), |s| s["current"]["word"].as_str().is_some_and(|w| w.eq_ignore_ascii_case(&text)));
                r.check("W-23", shown == true && got.is_ok(), format!("主窗口:选中 {text:?} 出现按钮,点击后查该词"));
            }
            None => r.fail("W-23", "主窗口朗文段里找不到连续的两个词"),
        }
    }

    // ---------- W-24 资源释放、T-06 ----------
    close_all(&app);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["spare"]["ready"] == true);
    std::thread::sleep(Duration::from_secs(1));
    let windows0 = probe::top_level_count(pid);
    let mem0 = app.state().ok().and_then(|s| s["memory"]["private_bytes"].as_u64()).unwrap_or(0);
    let mut handles = Vec::new();
    for i in 0..20 {
        let w = ["went", "go", "apple", "study"][i % 4];
        match open(&app, w, Some(center)) {
            Ok((id, p)) => {
                handles.push(hwnd(&p));
                close(&app, id, hwnd(&p));
            }
            Err(e) => r.fail("W-24", format!("第 {i} 次:{e}")),
        }
    }
    let _ = app.wait_state(Duration::from_secs(5), |s| s["spare"]["ready"] == true && popups(s).is_empty());
    std::thread::sleep(Duration::from_secs(2));
    let s = app.state().unwrap_or_default();
    let windows1 = probe::top_level_count(pid);
    let mem1 = s["memory"]["private_bytes"].as_u64().unwrap_or(0);
    r.check("W-24", popups(&s).is_empty() && handles.iter().all(|h| !probe::is_window(*h)), format!("20 个窗口都已销毁:{}", handles.len()));
    r.check("W-24", windows1 == windows0, format!("顶层窗口数 {windows0} → {windows1}"));
    let grow = mem1 as i64 - mem0 as i64;
    r.check("T-06", grow <= 30 << 20, format!("20 次弹出关闭,主进程专用字节 {mem0} → {mem1}(增长 {:.1} MB,阈值 30 MB)", grow as f64 / 1048576.));

    // ---------- W-25 钩子的装卸 ----------
    let _ = app.action("set_capture", json!({"enabled": true}));
    let s = app.state().unwrap_or_default();
    r.check("W-25", s["capture"]["hook"] == true && s["capture"]["events"].is_u64() && s["capture"]["triggers"].is_u64(), format!("启用:{}", s["capture"]));
    let _ = app.action("set_capture", json!({"enabled": false}));
    let s = app.state().unwrap_or_default();
    r.check("W-25", s["capture"]["hook"] == false && s["capture"]["foreground_hook"] == true, format!("停用:{}", s["capture"]));

    // ---------- W-26 页面报错 ----------
    match app.get("/console?since=0") {
        Ok(c) => {
            let bad: Vec<Value> = c["entries"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|e| e["window"].as_str().is_some_and(|w| w.starts_with("popup:")) && (e["category"] == "builtin" || e["category"] == "shell"))
                .collect();
            save("W-26-console.json", &pretty(&c));
            r.check("W-26", bad.is_empty(), format!("取词框里程序自带脚本的报错 {} 条:{bad:?}", bad.len()));
        }
        Err(e) => r.fail("W-26", e),
    }

    save("final-state.json", &pretty(&app.state().unwrap_or_default()));
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);

    // ---------- A-03、A-04、A-05 ----------
    let after_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let diff = ui::snapshot::diff(&before_dicts, &after_dicts);
    r.check("A-03", diff.is_empty(), format!("词典目录 {} 项前后一致 {diff:?}", before_dicts.files.len()));
    user_dirs.after(&mut r);
    r.check("A-05", clipboard::sequence() == seq_before, format!("系统剪贴板的序号前后相同:{seq_before}"));
    r.finish();
}

// ---------------- 没有可用词典、翻译 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage6_no_dicts() {
    ui::require_dicts();
    let mut r = report("no-dicts");
    let center = {
        let w = primary_monitor().work;
        ((w.left + w.right) / 2, (w.top + w.bottom) / 2)
    };

    // 没有词典
    let tmp = Tmp::new("stage6-none");
    let app = launch(&tmp, &[], "", false);
    wait_dicts(&app);
    match open(&app, "running", Some(center)) {
        Ok((id, p)) => {
            let text = pev(&app, id, BODY_TEXT).unwrap_or_default();
            let button = pev(&app, id, "var b = document.querySelector('.qy-welcome-button'); return b ? b.innerText.trim() : null;").unwrap_or_default();
            r.check("W-17", p["page"] == "notice" && text.as_str().is_some_and(|t| t.contains("还没有词典")) && button == "添加词典", format!("没有词典:{text} / {button}"));
            let _ = pev(&app, id, "document.querySelector('.qy-welcome-button').click(); return true;");
            let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "settings/dicts");
            r.check("W-17", s.as_ref().is_ok_and(|s| s["window"]["visible"] == true), "点按钮 → 主窗口进入 设置 · 词典,窗口可见");
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-17", e),
    }
    // W-18:超过 3 个词(不联网)
    let _ = app.action("set_view", json!({"view": "lookup"}));
    match open(&app, "the quick brown fox", Some(center)) {
        Ok((id, p)) => {
            let text = pev(&app, id, BODY_TEXT).unwrap_or_default();
            let t = text.as_str().unwrap_or("");
            r.check(
                "W-18",
                p["page"] == "translation" && t.contains("the quick brown fox") && t.contains("还没有可用的翻译引擎") && t.contains("去设置"),
                format!("翻译状态:{t}"),
            );
            r.check("W-18", p["tabs"].as_array().is_some_and(|a| a.is_empty()), "没有标签栏");
            let _ = pev(&app, id, "document.querySelector('[data-settings]').click(); return true;");
            let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "settings/translate");
            r.check("W-18", s.is_ok(), "点\u{201C}去设置\u{201D}→ settings/translate");
            let s = app.state().unwrap_or_default();
            // 第 7 阶段 D10 起 online_pending 是在途的个数
            r.check("W-18", s["busy"]["online_pending"] == 0 || s["busy"]["online_pending"] == false, "没有在线请求在等");
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-18", e),
    }
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);

    // 只有一个不存在的路径
    let tmp = Tmp::new("stage6-missing");
    let missing = tmp.path().join("不存在.mdx");
    let app = launch(&tmp, std::slice::from_ref(&missing), "", false);
    wait_dicts(&app);
    match open(&app, "running", Some(center)) {
        Ok((id, p)) => {
            let text = pev(&app, id, BODY_TEXT).unwrap_or_default();
            let t = text.as_str().unwrap_or("");
            r.check("W-17", t.contains("词典都打不开") && t.contains("去设置"), format!("只有一个不存在的路径:{t}"));
            close(&app, id, hwnd(&p));
        }
        Err(e) => r.fail("W-17", e),
    }
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);

    // 词典正在打开(不预建索引,朗文要建好几秒)
    let tmp = Tmp::new("stage6-loading");
    let l = vec![realdict::dict_path(realdict::dicts::LDOCE)];
    let app = launch(&tmp, &l, "", false);
    let s = app.state().unwrap_or_default();
    if s["dicts"].as_array().is_some_and(|a| a.iter().any(|d| d["state"] == "loading")) {
        match open(&app, "running", Some(center)) {
            Ok((id, p)) => {
                let text = pev(&app, id, BODY_TEXT).unwrap_or_default();
                r.check("W-17", p["page"] == "notice" && text == "正在加载词典…", format!("词典正在打开:{text}"));
                wait_dicts(&app);
                std::thread::sleep(Duration::from_secs(1));
                let after = pstate(&app, id).unwrap_or_default();
                r.check("W-17", after["page"] == "notice" && after["query"] == p["query"], "打开完成后不自动重查");
                close(&app, id, hwnd(&p));
                if let Ok((id2, p2)) = open(&app, "running", Some(center)) {
                    r.check("W-17", p2["page"] == "result", format!("下一次弹框正常:{}", p2["page"]));
                    close(&app, id2, hwnd(&p2));
                }
            }
            Err(e) => r.fail("W-17", e),
        }
    } else {
        r.note("W-17", "启动后朗文已经打开完了,没能在打开中弹框(这一项没有验证)");
    }
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);
    r.finish();
}

// ---------------- 性能 ----------------

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(v[v.len() / 2])
}

#[test]
#[ignore = "第 2 层:会启动程序窗口;用发布构建运行"]
fn stage6_perf() {
    ui::require_dicts();
    let mut r = report("perf");
    let w = primary_monitor().work;
    let center = ((w.left + w.right) / 2, (w.top + w.bottom) / 2);
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage6-perf");
    let app = launch(&tmp, &dicts, "", true);
    wait_dicts(&app);
    let _ = app.idle();
    // 热缓存:先查一次
    if let Ok((id, p)) = open(&app, "went", Some(center)) {
        close(&app, id, hwnd(&p));
    }

    let (mut shown, mut ready, mut refill) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..10 {
        let _ = app.wait_state(Duration::from_secs(5), |s| s["spare"]["ready"] == true);
        let spare_id = app.state().ok().and_then(|s| s["spare"]["id"].as_u64());
        let before = ids(&app);
        let t0 = Instant::now();
        let _ = app.action("capture_trigger", json!({"text": "went", "at": [center.0, center.1]}));
        let Ok(id) = wait_new(&app, &before) else { continue };
        let Ok(p) = settle(&app, id) else { continue };
        if let (Some(t), Some(s), Some(rd)) = (p["trigger_ms"].as_f64(), p["shown_ms"].as_f64(), p["ready_ms"].as_f64()) {
            shown.push(s - t);
            ready.push(rd - t);
        }
        // T-04:用掉备用框到新的备用框建好(页面加载完)
        if app
            .wait_state(Duration::from_secs(5), |s| s["spare"]["ready"] == true && s["spare"]["id"].as_u64() != spare_id)
            .is_ok()
        {
            refill.push(t0.elapsed().as_secs_f64() * 1000.);
        }
        close(&app, id, hwnd(&p));
    }
    let m1 = median(shown.clone());
    r.check("T-01", m1.is_some_and(|m| m <= 50.), format!("备用框就绪时触发到显示:中位数 {m1:?} ms,各次 {shown:?}(阈值 50)"));
    let m2 = median(ready.clone());
    r.check("T-02", m2.is_some_and(|m| m <= 500.), format!("触发到页面加载完:中位数 {m2:?} ms,各次 {ready:?}(阈值 500)"));
    let m4 = median(refill.clone());
    r.check("T-04", m4.is_some_and(|m| m <= 1500.), format!("用掉备用框到新的备用框建好:中位数 {m4:?} ms(检查程序计时,含接口往返),各次 {refill:?}(阈值 1500)"));

    // T-03:没有备用框(连弹两次,第二个现场创建)
    let mut fresh = Vec::new();
    for _ in 0..3 {
        let _ = app.wait_state(Duration::from_secs(5), |s| s["spare"]["ready"] == true);
        let before = ids(&app);
        let _ = app.action("capture_trigger", json!({"text": "went", "at": [center.0, center.1]}));
        let _ = app.action("capture_trigger", json!({"text": "go", "at": [center.0, center.1]}));
        let s = app.wait_state(Duration::from_secs(10), |s| {
            popups(s).iter().filter(|p| !before.contains(&p["id"].as_u64().unwrap_or(0)) && p["shown_ms"].is_f64()).count() >= 2
        });
        if let Ok(s) = s {
            for p in popups(&s).iter().filter(|p| !before.contains(&p["id"].as_u64().unwrap_or(0))) {
                if p["from_spare"] == false
                    && let (Some(t), Some(sh)) = (p["trigger_ms"].as_f64(), p["shown_ms"].as_f64())
                {
                    fresh.push(sh - t);
                }
            }
        }
        close_all(&app);
    }
    let m3 = median(fresh.clone());
    r.check("T-03", m3.is_some_and(|m| m <= 800.), format!("现场创建到显示:中位数 {m3:?} ms,各次 {fresh:?}(阈值 800)"));

    // T-05:前台变化到框销毁
    let mut gone = Vec::new();
    let main_hwnd = app.state().ok().and_then(|s| s["window"]["hwnd"].as_i64()).unwrap_or(0);
    for _ in 0..5 {
        if let Ok((_, p)) = open(&app, "went", Some(center)) {
            let h = hwnd(&p);
            let t0 = Instant::now();
            let _ = app.action("foreground", json!({"hwnd": main_hwnd}));
            // 自己每 5 毫秒查一次(ui::system::wait_for 每 250 毫秒才查一次,量不准)
            while probe::is_window(h) && t0.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !probe::is_window(h) {
                gone.push(t0.elapsed().as_secs_f64() * 1000.);
            }
        }
    }
    let m5 = median(gone.clone());
    r.check("T-05", m5.is_some_and(|m| m <= 150.), format!("前台变化到窗口销毁:中位数 {m5:?} ms(检查程序计时),各次 {gone:?}(阈值 150)"));
    r.note("构建", if cfg!(debug_assertions) { "调试构建(阈值按发布构建定,调试构建的数字只作参考)" } else { "发布构建" });

    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);
    r.finish();
}
