//! 第 15 阶段(Chrome 扩展)的第 2 层检查:启动真实的程序,以浏览器扩展的身份调本机接口,
//! 用调试接口核对程序的状态。不操控桌面、不联网。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests stage15_ui
//!
//! 报告写到 `build/qy-itest/stage15/`。验收标准见 `docs/验收/第15阶段-Chrome扩展.md`(W-01 ~ W-12)。

mod ui;

use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage15";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";

struct Api {
    addr: String,
    token: String,
}

impl Api {
    fn of(app: &App) -> Option<Api> {
        let s = app.state().ok()?;
        let b = &s["browser"];
        Some(Api { addr: format!("127.0.0.1:{}", b["port"].as_u64()?), token: b["token"].as_str()?.to_string() })
    }

    fn raw(&self, method: &str, path: &str, token: Option<&str>, origin: Option<&str>, body: Option<Value>) -> (u16, Value) {
        let auth = token.map(|t| format!("Bearer {t}"));
        let mut h: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
        if let Some(a) = &auth {
            h.push(("Authorization", a));
        }
        if let Some(o) = origin {
            h.push(("Origin", o));
        }
        let body = body.map(|b| b.to_string().into_bytes());
        match ui::http::request_with(&self.addr, method, path, &h, body.as_deref(), Duration::from_secs(10)) {
            Ok(r) => (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null)),
            Err(e) => (0, json!({"io": e.to_string()})),
        }
    }

    fn get(&self, path: &str) -> (u16, Value) {
        self.raw("GET", path, Some(&self.token), Some(EXT), None)
    }

    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.raw("POST", path, Some(&self.token), Some(EXT), Some(body))
    }
}

fn port_open(port: u64) -> bool {
    TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_millis(300)).is_ok()
}

fn visible_popups(app: &App) -> Vec<Value> {
    app.state()
        .ok()
        .and_then(|s| s["popups"].as_array().map(|a| a.iter().filter(|p| p["visible"] == true).cloned().collect()))
        .unwrap_or_default()
}

fn close_popups(app: &App) {
    let _ = app.action("select_input", json!({"kind": "key"}));
    let _ = app.action("key", json!({"keys": "escape", "target": "main"}));
    for p in visible_popups(app) {
        let _ = app.action("popup_action", json!({"id": p["id"], "op": "close"}));
    }
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage15_browser_api() {
    ui::require_dicts();
    let mut r = Report::new_in(SUB, "第 15 阶段", "stage15_browser_api");
    let tmp = Tmp::new("stage15");
    let t = tmp.path();
    let dicts = ui::three_dicts();
    ui::prebuild(&dicts, &t.join("cache").join("index"));
    ui::write_settings(
        &t.join("config").join("settings.toml"),
        &dicts,
        "developer_mode = true\ndebug_api = true\nbrowser_enabled = false\nbrowser_port = 0\n",
    );
    let app = App::launch(t);
    let _ = app.post("/options", json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}));
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
    let _ = app.wait_state(Duration::from_secs(20), |s| s["vocab"]["loaded"] == true || s["words_db"]["loaded"] == true);

    // W-01 关着时不监听;打开后监听
    let s = app.state().unwrap_or_default();
    r.check("W-01", s["browser"]["running"] == false && s["browser"]["port"].is_null(), format!("关着:{}", s["browser"]));
    r.ok("W-01", app.action("set_browser", json!({"on": true})));
    let Some(api) = Api::of(&app) else {
        r.fail("W-01", format!("打开后没有端口或连接码:{:?}", app.state().map(|s| s["browser"].clone())));
        r.finish();
        return;
    };
    let port: u64 = api.addr.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0);
    r.check("W-01", port_open(port) && api.token.len() == 64, format!("打开后监听 {} ,连接码 {} 位", api.addr, api.token.len()));

    // W-02 状态
    let (code, st) = api.get("/api/status");
    r.check(
        "W-02",
        code == 200 && st["app"] == "QingYuDict" && st["version"] == env!("CARGO_PKG_VERSION") && st["current"]["name"] == "默认生词本"
            && st["books"][0]["count"].is_u64(),
        format!("{code} {st}"),
    );
    let rev0 = st["rev"].as_u64().unwrap_or(0);

    // W-03 加入 studies → study(真实词典的词形还原)
    let (code, add) = api.post("/api/vocab/add", json!({"word": "studies"}));
    r.check("W-03", code == 200 && add["word"] == "study" && add["added"] == true && add["book"]["name"] == "默认生词本", format!("{code} {add}"));
    let (code, v) = api.post("/api/vocab", json!({"book": "all"}));
    let has = |v: &Value, w: &str| v["words"].as_array().is_some_and(|a| a.iter().any(|x| x == w));
    r.check("W-03", code == 200 && has(&v, "study") && v["rev"].as_u64() > Some(rev0), format!("词表 {v}"));
    let books = app.state().map(|s| s["vocab"]["books"].clone()).unwrap_or_default();
    r.check("W-03", books[0]["count"] == 1, format!("程序里的生词本:{books}"));
    let (_, again) = api.post("/api/vocab/add", json!({"word": "study"}));
    r.check("W-03", again["added"] == false, format!("再加一次:{again}"));
    // 词组也能加(exact,不还原)
    let (code, ph) = api.post("/api/vocab/add", json!({"word": "give up", "exact": true}));
    r.check("W-03", code == 200 && ph["word"] == "give up", format!("词组:{code} {ph}"));

    // W-04 匹配
    let (code, m) = api.post("/api/match", json!({"book": "all", "tokens": ["studies", "Studied", "gave", "library", "study"]}));
    r.check(
        "W-04",
        code == 200 && m["bases"]["studies"] == json!(["study"]) && m["bases"]["Studied"] == json!(["study"]) && m["bases"]["gave"] == json!(["give"])
            && m["bases"].get("library").is_none() && m["bases"].get("study").is_none(),
        format!("{code} {m}"),
    );

    // W-05 一个词的信息
    let (code, w) = api.post("/api/word", json!({"word": "study"}));
    r.check("W-05", code == 200 && w["books"][0]["name"] == "默认生词本" && w["count"].is_u64(), format!("{code} {w}"));

    // W-06 查词:弹出取词框,来源 browser,不抢焦点
    close_popups(&app);
    let (code, look) = api.post("/api/lookup", json!({"text": "study"}));
    let shown = app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == "study" && p["page_ready"] == true))
    });
    let popup = visible_popups(&app).into_iter().find(|p| p["word"] == "study").unwrap_or_default();
    r.check(
        "W-06",
        code == 200 && look["shown"] == true && shown.is_ok() && popup["origin"] == "browser" && popup["focus_mode"] == "noactivate"
            && popup["tabs"].as_array().is_some_and(|t| !t.is_empty()),
        format!("{code} {look};框:origin={} focus={} tabs={}", popup["origin"], popup["focus_mode"], popup["tabs"]),
    );
    if let Ok((png, _, _)) = app.screenshot(&format!("popup:{}", popup["id"])) {
        ui::save_in(SUB, "w06-popup.png", &png);
    }
    // 不含字母的不弹
    let (_, none) = api.post("/api/lookup", json!({"text": "  12345 "}));
    r.check("W-06", none["shown"] == false && none["reason"] == "no_letter", format!("{none}"));

    // W-13 双击、划词都关着时,扩展弹的框开着就临时装上鼠标钩子(点框外能关),框都关了再卸掉
    let held = app.state().map(|s| s["select"]["mouse_hook"].clone()).unwrap_or_default();
    close_popups(&app);
    let released = app.wait_state(Duration::from_secs(3), |s| s["select"]["mouse_hook"] == false);
    r.check("W-13", held == true && released.is_ok(), format!("框开着 mouse_hook={held};框关后卸掉:{}", released.is_ok()));

    // W-07 去重:程序自己的双击取词刚弹过同样的词,1.5 秒内扩展再来不弹
    close_popups(&app);
    let _ = app.action("set_select", json!({"double": true, "sensitivity": "high"}));
    let before = visible_popups(&app).len();
    let _ = app.action("selection_trigger", json!({"kind": "double", "at": [400, 300], "text": "mouse", "exe": "chrome.exe", "class": "Chrome_WidgetWin_1"}));
    let gesture = app.wait_state(Duration::from_secs(5), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == "mouse" && p["origin"] == "double"))
    });
    let started = Instant::now();
    let (_, dup) = api.post("/api/lookup", json!({"text": "Mouse"}));
    let within = started.elapsed() < Duration::from_millis(1500);
    let count = visible_popups(&app).iter().filter(|p| p["word"].as_str().is_some_and(|w| w.eq_ignore_ascii_case("mouse"))).count();
    let deduped = app.state().map(|s| s["capture"]["deduped"].clone()).unwrap_or_default();
    r.check(
        "W-07",
        gesture.is_ok() && within && dup["shown"] == false && dup["reason"] == "duplicate" && count == 1,
        format!("双击来源先弹(之前 {before} 个框),扩展 {dup},mouse 的框 {count} 个,deduped={deduped}"),
    );
    std::thread::sleep(Duration::from_millis(1600));
    let (_, later) = api.post("/api/lookup", json!({"text": "mouse"}));
    r.check("W-07", later["shown"] == true, format!("过了 1.5 秒再查:{later}"));
    let _ = app.action("set_select", json!({"double": false, "sensitivity": "low"}));
    close_popups(&app);

    // W-08 移出
    let rev1 = api.get("/api/status").1["rev"].as_u64().unwrap_or(0);
    let (code, rm) = api.post("/api/vocab/remove", json!({"word": "study"}));
    let (_, v) = api.post("/api/vocab", json!({}));
    let rev2 = v["rev"].as_u64().unwrap_or(0);
    r.check("W-08", code == 200 && rm["removed"] == 1 && !has(&v, "study") && rev2 > rev1, format!("{code} {rm};rev {rev1} → {rev2};{v}"));

    // W-09 在程序里改(主窗口的星标)后版本号变大
    let _ = app.lookup("ephemeral").and_then(|q| app.wait_page(q));
    let rev3 = api.get("/api/status").1["rev"].as_u64().unwrap_or(0);
    r.ok("W-09", app.action("vocab_star", json!({"on": true})));
    let (_, st) = api.get("/api/status");
    let (_, v) = api.post("/api/vocab", json!({}));
    r.check("W-09", st["rev"].as_u64() > Some(rev3) && has(&v, "ephemeral"), format!("rev {rev3} → {};{v}", st["rev"]));

    // W-15 挂着的 wait:程序里取消星标、改取词设置,马上回(D14、D20)
    let (_, st) = api.get("/api/status");
    r.check("W-15", st["select"]["double"] == false && st["select_rev"].is_u64(), format!("status 里的取词设置:{} rev {}", st["select"], st["select_rev"]));
    let (rev, srev) = (st["rev"].clone(), st["select_rev"].clone());
    let (_, same) = api.post("/api/wait", json!({"rev": rev, "select_rev": srev, "timeout_ms": 300}));
    r.check("W-15", same["changed"] == false, format!("没变化时到点回:{same}"));
    let waiter = |body: Value| {
        let a = Api { addr: api.addr.clone(), token: api.token.clone() };
        std::thread::spawn(move || {
            let t = Instant::now();
            let v = a.post("/api/wait", body);
            (v, t.elapsed())
        })
    };
    let w = waiter(json!({"rev": rev, "select_rev": srev, "timeout_ms": 10000}));
    std::thread::sleep(Duration::from_millis(500));
    // 等着的时候别的请求不受影响
    let t0 = Instant::now();
    let (code, _) = api.get("/api/status");
    r.check("W-15", code == 200 && t0.elapsed() < Duration::from_secs(1), format!("wait 挂着时 status 用了 {:?}", t0.elapsed()));
    let starred = Instant::now();
    r.ok("W-15", app.action("vocab_star", json!({"on": false})));
    let ((code, v), took) = w.join().unwrap_or(((0, Value::Null), Duration::ZERO));
    let after = starred.elapsed();
    r.check("W-15", code == 200 && v["changed"] == true && v["rev"].as_u64() > rev.as_u64() && took >= Duration::from_millis(400) && after < Duration::from_secs(1),
        format!("取消星标后 {after:?} 回:{code} {v}"));
    let w = waiter(json!({"rev": v["rev"], "select_rev": srev, "timeout_ms": 10000}));
    std::thread::sleep(Duration::from_millis(300));
    let set = Instant::now();
    let _ = app.action("set_select", json!({"double": true}));
    let ((code, v), _) = w.join().unwrap_or(((0, Value::Null), Duration::ZERO));
    r.check("W-15", code == 200 && v["changed"] == true && v["select"]["double"] == true && v["select_rev"].as_u64() > srev.as_u64() && set.elapsed() < Duration::from_secs(1),
        format!("打开双击取词后 {:?} 回:{code} {v}", set.elapsed()));
    let _ = app.action("set_select", json!({"double": false}));

    // W-10 连接码、来源
    let (c1, _) = api.raw("GET", "/api/status", None, Some(EXT), None);
    let (c2, _) = api.raw("GET", "/api/status", Some(&"0".repeat(64)), Some(EXT), None);
    let (c3, _) = api.raw("GET", "/api/status", Some(&api.token), Some("https://example.com"), None);
    let (c4, _) = api.raw("POST", "/api/lookup", Some(&api.token), Some("https://example.com"), Some(json!({"text": "study"})));
    r.check("W-10", (c1, c2, c3, c4) == (401, 401, 403, 403), format!("无连接码 {c1}、错的 {c2}、网页来源 {c3} / {c4}"));

    // W-11 换连接码
    r.ok("W-11", app.action("browser_regenerate_token", json!({})));
    let new = Api::of(&app);
    match new {
        Some(n) => {
            let (old_code, _) = api.get("/api/status");
            let (new_code, _) = n.get("/api/status");
            r.check("W-11", n.addr == api.addr && n.token != api.token && old_code == 401 && new_code == 200, format!("端口 {} → {},旧的 {old_code},新的 {new_code}", api.addr, n.addr));
        }
        None => r.fail("W-11", "换了之后读不到连接码"),
    }

    // W-12 关掉后端口释放
    r.ok("W-12", app.action("set_browser", json!({"on": false})));
    let closed = (0..20).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        !port_open(port)
    });
    r.check("W-12", closed, format!("关掉后 2 秒内端口 {port} 释放"));

    if let Ok(s) = app.state() {
        ui::save_in(SUB, "state.json", serde_json::to_string_pretty(&s["browser"]).unwrap_or_default().as_bytes());
    }
    r.ok("quit", app.quit(t));
    r.finish();
}
