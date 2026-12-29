//! 收藏的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、不联网。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests favorites_ui
//!
//! 报告、截图写到 `target/qy-itest/favorites/`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::time::Duration;

use mock::Mock;
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "favorites";
const EN: &str = "The quick brown fox jumps over the lazy dog.";
const EN2: &str = "Every cloud has a silver lining, but it is sometimes difficult to get it to the mint before the rain begins to fall again.";
const ZH: &str = "今天天气很好我们一起去公园散步然后再去图书馆看书吧好不好";

fn popup_state(app: &App, id: u64) -> Value {
    app.state()
        .ok()
        .and_then(|s| s["popups"].as_array().and_then(|a| a.iter().find(|p| p["id"] == json!(id)).cloned()))
        .unwrap_or_default()
}

fn popup_wait(app: &App, id: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(20), |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["id"] == json!(id) && f(p))))
}

/// 打开取词框并固定。没固定的框会因前台变化关闭(D4),还没来得及固定就关了的,重开一次。
fn popup(app: &App, text: &str) -> Result<u64, String> {
    let mut last = String::new();
    for _ in 0..4 {
        match open_pinned(app, text) {
            Ok(id) => return Ok(id),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn open_pinned(app: &App, text: &str) -> Result<u64, String> {
    let visible = |s: &Value| -> Vec<u64> {
        s["popups"].as_array().into_iter().flatten().filter(|p| p["visible"] == true).filter_map(|p| p["id"].as_u64()).collect()
    };
    let before = app.state().map(|s| visible(&s)).unwrap_or_default();
    app.action("popup", json!({"text": text}))?;
    let s = app.wait_state(Duration::from_secs(10), |s| visible(s).iter().any(|id| !before.contains(id)))?;
    let id = visible(&s).into_iter().find(|id| !before.contains(id)).ok_or("没有新的取词框")?;
    app.action("popup_action", json!({"id": id, "op": "pin"}))?;
    Ok(id)
}

fn shot(app: &App, r: &mut Report, target: &str, name: &str) {
    std::thread::sleep(Duration::from_millis(300));
    match app.screenshot(target) {
        Ok((png, w, h)) => {
            ui::save_in(SUB, name, &png);
            r.note("截图", format!("{name}({w}×{h})"));
        }
        Err(e) => r.fail("截图", format!("{name}:{e}")),
    }
}

fn setup(app: &App, r: &mut Report, m: &Mock) {
    let e = m.endpoints();
    r.ok(
        "准备",
        app.post(
            "/options",
            json!({"activate_popups": false, "open_external": false, "clipboard": "memory",
                   "online": {"block_external": true, "endpoints": {"azure": e.azure, "google": e.google, "openai": e.openai}}}),
        ),
    );
    for id in ["azure", "google"] {
        r.ok("准备", app.action("translator_set", json!({"id": id, "fields": {"key": format!("ok-{id}-key")}, "enabled": true})));
    }
    r.ok("准备", app.action("ai_set", json!({"provider": "openai", "key": "ok-1", "op": "save"})));
    r.ok("准备", app.action("ai_set", json!({"provider": "openai", "op": "use"})));
    r.ok("准备", app.wait_state(Duration::from_secs(20), |s| s["favorites"]["loaded"] == true));
}

/// 跳到分析页,放进这段文字,分析完成
fn analyzed(app: &App, r: &mut Report, what: &str, text: &str) {
    let done = |s: &Value| s["view"] == "analyze" && s["analyze"]["input"] == text && s["analyze"]["state"] == "done";
    let s = app.wait_state(Duration::from_secs(10), done).or_else(|_| app.state()).unwrap_or_default();
    let a = &s["analyze"];
    r.check(
        "分析",
        done(&s) && a["result"] == format!("[normal] {text}") && s["rail"]["active"] == "analyze",
        format!("{what}:view {},{} → {} {}", s["view"], a["input"], a["state"], a["result"]),
    );
}

fn in_sandbox() -> bool {
    std::env::var("USERNAME").is_ok_and(|u| u.eq_ignore_ascii_case("WDAGUtilityAccount"))
}

/// 在主窗口里真的点一下鼠标(坐标是窗口里的逻辑像素)
fn mouse_click(app: &App, x: f64, y: f64, right: bool) {
    let w = app.state().unwrap_or_default()["window"].clone();
    let scale = w["scale"].as_f64().unwrap_or(1.);
    let at = |o: &Value, v: f64| (o.as_f64().unwrap_or(0.) + v * scale) as i32;
    let (px, py) = (at(&w["client"]["x"], x), at(&w["client"]["y"], y));
    mouse_at(px, py, right);
}

/// 真的点一下鼠标(屏幕上的物理像素)。只在沙盒里调用
fn mouse_at(px: i32, py: i32, right: bool) {
    let (down, up) = if right { (8, 16) } else { (2, 4) };
    let script = format!(
        "Add-Type -Name M -Namespace W -MemberDefinition '\
[DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware();\
[DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y);\
[DllImport(\"user32.dll\")] public static extern void mouse_event(uint f, int dx, int dy, uint d, System.UIntPtr e);'; \
[W.M]::SetProcessDPIAware() | Out-Null; [W.M]::SetCursorPos({px},{py}); Start-Sleep -Milliseconds 200; \
[W.M]::mouse_event({down},0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [W.M]::mouse_event({up},0,0,0,[UIntPtr]::Zero)"
    );
    let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output();
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn favorite_sentences() {
    let mut r = Report::new_in(SUB, "收藏句子", "favorites");
    let m = Mock::start();
    let tmp = Tmp::new("favorites");
    ui::write_settings(&tmp.path().join("config").join("settings.toml"), &[], "developer_mode = true\ndebug_api = true\n");
    let app = App::launch(tmp.path());
    setup(&app, &mut r, &m);
    let tr = |body: Value| app.action("translate", body);
    let wait = |f: &dyn Fn(&Value) -> bool| app.wait_state(Duration::from_secs(20), |s| f(&s["translate"])).map(|s| s["translate"].clone());
    let fav = || app.state().unwrap_or_default()["favorites"].clone();
    let texts = |f: &Value| -> Vec<String> { f["items"].as_array().into_iter().flatten().map(|i| i["text"].as_str().unwrap_or("").to_string()).collect() };

    // ---------- 收藏页:空的 ----------
    r.ok("收藏页", app.action("rail", json!({"item": "favorites"})));
    let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "favorites").unwrap_or_default();
    r.check(
        "收藏页",
        s["rail"]["active"] == "favorites" && s["webview_visible"] == false && s["titlebar"]["back_enabled"] == false && s["favorites"]["total"] == 0,
        format!("点模式栏的收藏:view {},rail {},{} 句", s["view"], s["rail"]["active"], s["favorites"]["total"]),
    );
    shot(&app, &mut r, "main", "empty.png");

    // ---------- 翻译页 ----------
    r.ok("翻译页", app.action("set_view", json!({"view": "translate"})));
    r.ok("翻译页", tr(json!({"op": "set_text", "text": "apple"})));
    r.ok("翻译页", tr(json!({"op": "submit"})));
    let t = r.ok("翻译页", wait(&|t| t["state"] == "done")).unwrap_or_default();
    r.check("翻译页", t["star"].is_null() && tr(json!({"op": "star", "on": true})).is_err(), format!("单个词没有星标 {}", t["star"]));
    m.set_service("azure", mock::Rule::delay(1500));
    r.ok("翻译页", tr(json!({"op": "set_text", "text": EN})));
    r.ok("翻译页", tr(json!({"op": "submit"})));
    let t = wait(&|t| t["submitted"] == EN).unwrap_or_default();
    r.check("翻译页", t["star"] == json!({"on": false, "enabled": false}), format!("译文没到,星标不能点 {}", t["star"]));
    r.check("翻译页", tr(json!({"op": "star", "on": true})).is_err(), "译文没到,收藏失败");
    m.reset_rules();
    let t = r.ok("翻译页", wait(&|t| t["state"] == "done" && t["submitted"] == EN)).unwrap_or_default();
    r.check("翻译页", t["star"] == json!({"on": false, "enabled": true}), format!("译文到了,星标能点 {}", t["star"]));
    shot(&app, &mut r, "main", "translate-off.png");
    r.ok("翻译页", tr(json!({"op": "star", "on": true})));
    r.check("翻译页", app.state().unwrap_or_default()["translate"]["star"]["on"] == true, "收藏后星标亮");
    shot(&app, &mut r, "main", "translate-on.png");
    r.ok("翻译页", app.action("key", json!({"keys": "ctrl-d", "target": "main"})));
    r.ok("翻译页", app.wait_state(Duration::from_secs(5), |s| s["translate"]["star"]["on"] == false && s["favorites"]["total"] == 0));
    r.ok("翻译页", app.action("key", json!({"keys": "ctrl-d", "target": "main"})));
    let f = r.ok("翻译页", app.wait_state(Duration::from_secs(5), |s| s["favorites"]["total"] == 1)).unwrap_or_default()["favorites"].clone();
    r.check("翻译页", f["items"][0]["text"] == EN && f["items"][0]["translation"] == format!("azure:{EN}"), format!("Ctrl+D 取消再收藏:{}", f["items"]));

    // ---------- 小窗口 ----------
    if let Some(id) = r.ok("小窗口", popup(&app, EN)) {
        r.ok("小窗口", popup_wait(&app, id, |p| p["sentence"] == json!({"on": true, "enabled": true})));
        r.check("小窗口", popup_state(&app, id)["sentence"]["on"] == true, "翻译页收藏过的句子,小窗口里星标是亮的");
        r.ok("小窗口", tr(json!({"op": "star", "on": false})));
        let ok = popup_wait(&app, id, |p| p["sentence"]["on"] == false).is_ok();
        r.check("小窗口", ok, "翻译页取消后,打开着的小窗口跟着变");
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    m.set_service("azure", mock::Rule::delay(1500));
    if let Some(id) = r.ok("小窗口", popup(&app, EN2)) {
        let p = popup_wait(&app, id, |p| p["sentence"].is_object()).map(|_| popup_state(&app, id)).unwrap_or_default();
        r.check("小窗口", p["translations"]["2000"] == "ok" || p["sentence"]["enabled"] == false, format!("译文没到,星标不能点 {} {}", p["sentence"], p["translations"]));
        m.reset_rules();
        r.ok("小窗口", popup_wait(&app, id, |p| p["translations"]["2000"] == "ok" && p["sentence"] == json!({"on": false, "enabled": true})));
        shot(&app, &mut r, &format!("popup:{id}"), "popup-off.png");
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "star", "on": true})));
        r.ok("小窗口", popup_wait(&app, id, |p| p["sentence"]["on"] == true));
        shot(&app, &mut r, &format!("popup:{id}"), "popup-on.png");
        let f = fav();
        r.check("小窗口", texts(&f) == [EN2] && f["items"][0]["translation"] == format!("azure:{EN2}"), format!("收藏了原文和译文 {}", f["items"]));
        r.ok("小窗口", app.action("key", json!({"keys": "ctrl-d", "target": format!("popup:{id}")})));
        r.ok("小窗口", app.wait_state(Duration::from_secs(5), |s| s["favorites"]["total"] == 0));
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "star", "on": true})));
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    m.reset_rules();
    r.ok("小窗口", tr(json!({"op": "star", "on": true})));
    if let Some(id) = r.ok("小窗口", popup(&app, ZH)) {
        r.ok("小窗口", popup_wait(&app, id, |p| p["sentence"]["enabled"] == true));
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "star", "on": true})));
        r.ok("小窗口", app.wait_state(Duration::from_secs(5), |s| s["favorites"]["total"] == 3));
        r.ok("小窗口", app.action("popup_action", json!({"id": id, "op": "close"})));
    }

    // ---------- 收藏页:句子和译文 ----------
    r.ok("收藏页", app.action("rail", json!({"item": "favorites"})));
    let f = fav();
    r.check("收藏页", texts(&f) == [ZH, EN, EN2] && f["rows"] == 3, format!("新的在前 {:?},{} 行", texts(&f), f["rows"]));
    r.check("收藏页", f["items"].as_array().is_some_and(|a| a.iter().all(|i| i["open"] == false)), "一开始都收起");
    shot(&app, &mut r, "main", "list.png");
    r.ok("收藏页", app.action("favorites", json!({"op": "toggle", "index": 2})));
    r.check("收藏页", fav()["items"][2]["open"] == true, "点一句,显示译文");
    shot(&app, &mut r, "main", "open.png");
    r.ok("收藏页", app.action("favorites", json!({"op": "copy", "index": 2})));
    let s = app.state().unwrap_or_default();
    r.check("收藏页", s["clipboard"]["last"] == format!("azure:{EN2}"), format!("复制译文 {}", s["clipboard"]));
    r.ok("收藏页", app.action("favorites", json!({"op": "toggle", "index": 2})));
    r.check("收藏页", fav()["items"][2]["open"] == false, "再点收起");
    r.ok("收藏页", app.action("favorites", json!({"op": "toggle", "index": 2})));
    r.ok("收藏页", app.action("favorites", json!({"op": "remove", "index": 0})));
    let f = fav();
    r.check("收藏页", texts(&f) == [EN, EN2] && f["rows"] == 2 && f["items"][1]["open"] == true, format!("取消收藏第一句,其余不变 {}", f["items"]));
    r.check("收藏页", app.action("favorites", json!({"op": "remove", "index": 5})).is_err(), "没有的行报错");

    // ---------- 生词本 ----------
    r.ok("生词本", app.action("set_view", json!({"view": "vocab"})));
    let s = app.state().unwrap_or_default();
    r.check("生词本", s["rail"]["visible"] == true && s["rail"]["active"] == "favorites" && s["vocab_page"]["loading"] == false, format!("在收藏栏目里 {}", s["rail"]["active"]));
    shot(&app, &mut r, "main", "vocab.png");
    r.ok("生词本", app.action("set_view", json!({"view": "settings/words"})));
    r.check("生词本", app.state().unwrap_or_default()["main_mode"] == "vocab", "设置页的返回箭头会回到生词本");
    r.ok("生词本", app.action("rail", json!({"item": "lookup"})));
    r.ok("生词本", app.wait_state(Duration::from_secs(3), |s| s["view"] == "lookup"));

    // ---------- 分析:从翻译页、收藏的句子跳过去 ----------
    r.ok("分析", app.action("set_view", json!({"view": "translate"})));
    r.ok("分析", tr(json!({"op": "set_text", "text": "apple"})));
    r.ok("分析", tr(json!({"op": "submit"})));
    r.check("分析", tr(json!({"op": "analyze"})).is_err(), "单个词没有分析按钮");
    m.set_service("azure", mock::Rule::delay(1500));
    r.ok("分析", tr(json!({"op": "set_text", "text": EN})));
    r.ok("分析", tr(json!({"op": "submit"})));
    shot(&app, &mut r, "main", "translate-analyze.png");
    r.ok("分析", tr(json!({"op": "analyze"})));
    analyzed(&app, &mut r, "翻译页的分析,不用等译文", EN);
    shot(&app, &mut r, "main", "analyze-from-translate.png");
    m.reset_rules();
    // 小窗口:译文没到也能点;词没有
    r.ok("分析", app.action("rail", json!({"item": "lookup"})));
    m.set_service("azure", mock::Rule::delay(1500));
    if let Some(id) = r.ok("分析", popup(&app, ZH)) {
        r.ok("分析", popup_wait(&app, id, |p| p["sentence"].is_object()));
        r.ok("分析", app.action("popup_action", json!({"id": id, "op": "analyze"})));
        analyzed(&app, &mut r, "小窗口,不用等译文", ZH);
        r.ok("分析", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    m.reset_rules();
    if let Some(id) = r.ok("分析", popup(&app, "apple")) {
        let p = popup_state(&app, id);
        // 取词框里的操作放到下一轮做,错误不会带回来:看分析页有没有变
        r.ok("分析", app.action("popup_action", json!({"id": id, "op": "analyze"})));
        std::thread::sleep(Duration::from_millis(800));
        let input = app.state().unwrap_or_default()["analyze"]["input"].clone();
        r.check("分析", p["bar"]["close"].is_object() && p["bar"]["analyze"].is_null() && input == ZH, format!("单个词的小窗口没有分析按钮,分析页不变:{input}"));
        r.ok("分析", app.action("popup_action", json!({"id": id, "op": "close"})));
    }
    // 收藏的句子
    r.ok("分析", app.action("rail", json!({"item": "favorites"})));
    r.ok("分析", app.action("favorites", json!({"op": "analyze", "index": 1})));
    analyzed(&app, &mut r, "收藏的句子", EN2);
    if in_sandbox() {
        // 真的右键点第一句,再点菜单里的"分析"
        r.ok("分析", app.action("rail", json!({"item": "favorites"})));
        std::thread::sleep(Duration::from_millis(500));
        mouse_click(&app, 500., 92., true);
        shot(&app, &mut r, "main", "sentence-menu.png");
        let f = app.state().unwrap_or_default();
        r.check("分析", f["view"] == "favorites" && f["favorites"]["items"][0]["open"] == false, "右键不会点开译文");
        mouse_click(&app, 530., 110., false);
        analyzed(&app, &mut r, "右键菜单的分析", EN);
        // 取词框顶栏的"分析":真的点
        r.ok("分析", app.action("rail", json!({"item": "lookup"})));
        if let Some(id) = r.ok("分析", popup(&app, EN2)) {
            r.ok("分析", popup_wait(&app, id, |p| p["translations"]["2000"] == "ok" && p["bar"]["analyze"].is_object()));
            shot(&app, &mut r, &format!("popup:{id}"), "popup-analyze.png");
            let b = popup_state(&app, id)["bar"]["analyze"].clone();
            let mid = |o: &str, len: &str| (b[o].as_f64().unwrap_or(0.) + b[len].as_f64().unwrap_or(0.) / 2.) as i32;
            mouse_at(mid("x", "width"), mid("y", "height"), false);
            analyzed(&app, &mut r, "取词框的分析按钮", EN2);
            r.check("分析", popup_state(&app, id)["visible"] == true, "固定的取词框还开着");
            r.ok("分析", app.action("popup_action", json!({"id": id, "op": "close"})));
        }
    } else {
        r.note("分析", "不在沙盒里,不发真实的鼠标点击,跳过右键菜单");
    }

    // ---------- 重启后还在 ----------
    r.ok("重启", app.quit(tmp.path()));
    let app = App::launch(tmp.path());
    setup(&app, &mut r, &m);
    let f = app.state().unwrap_or_default()["favorites"].clone();
    r.check("重启", texts(&f) == [EN, EN2] && f["rows"] == 2 && f["items"][1]["translation"] == format!("azure:{EN2}"), format!("重启后还在 {}", f["items"]));
    let _ = app.quit(tmp.path());
    r.finish();
}
