//! 第 14 阶段(AI 改句)的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、**不联网**。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests stage14_ui
//!
//! AI 服务和翻译引擎都由本进程里的假服务器回答(`crates/online/tests/mock`):AI 的密钥前缀决定回什么
//! (`ok-` 改句回 `[<风格>] <原文>`,讲解回一段固定 JSON;`bad-`、`quota-`、`rate-`、`reject-`、`busy-`、
//! `empty-`、`quoted-`、`length-`、`hang-` 见假服务器的说明)。剪贴板用内存模式,不发按键。
//! 报告、状态快照、截图写到 `target/qy-itest/stage14/`。验收标准见 `docs/验收/第14阶段-AI改句.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage14";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 14 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn launch(tmp: &Tmp, dicts: &[PathBuf]) -> App {
    let t = tmp.path();
    ui::prebuild(dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), dicts, DEBUG);
    let app = App::launch(t);
    app.post(
        "/options",
        json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}),
    )
    .expect("设置调试选项");
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
    app
}

fn use_mock(app: &App, m: &Mock, timeout_ms: Option<u64>) -> Result<Value, String> {
    let e = m.endpoints();
    let endpoints = json!({
        "bing": e.bing, "azure": e.azure, "google": e.google, "youdao": e.youdao, "deepl": e.deepl, "deepl_free": e.deepl_free,
        "openai": e.openai, "anthropic": e.anthropic, "deepseek": e.deepseek, "gemini": e.gemini,
    });
    let mut online = json!({"endpoints": endpoints, "block_external": true});
    if let Some(ms) = timeout_ms {
        online["timeout_ms"] = json!(ms);
    }
    app.post("/options", json!({ "online": online }))
}

fn ai(app: &App) -> Value {
    app.state().map(|s| s["ai"].clone()).unwrap_or_default()
}

fn wait_ai(app: &App, secs: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(secs), |s| f(&s["ai"])).map(|s| s["ai"].clone())
}

fn popup_of(a: &Value, id: u64) -> Option<Value> {
    a["popups"].as_array()?.iter().find(|p| p["id"] == id).cloned()
}

fn max_id(a: &Value) -> Option<u64> {
    a["popups"].as_array()?.iter().filter_map(|p| p["id"].as_u64()).max()
}

/// 填一家并保存;`use_it` 时再"使用这家"
fn set_ai(app: &App, r: &mut Report, id: &str, provider: &str, key: &str, use_it: bool) {
    r.ok(id, app.action("ai_set", json!({"provider": provider, "key": key, "op": "save"})));
    if use_it {
        r.ok(id, app.action("ai_set", json!({"provider": provider, "op": "use"})));
    }
}

/// 假的选中文字 → 等新弹框出现,返回它的编号
fn trigger(app: &App, r: &mut Report, id: &str, text: Option<&str>) -> Option<u64> {
    // 编号从 0 起:没有弹框时记为 -1
    let before = max_id(&ai(app)).map_or(-1, |m| m as i64);
    let body = match text {
        Some(t) => json!({"text": t, "at": [400, 300]}),
        None => json!({"text": null, "at": [400, 300]}),
    };
    r.ok(id, app.action("ai_trigger", body))?;
    match wait_ai(app, 5, |a| max_id(a).is_some_and(|m| m as i64 > before)) {
        Ok(a) => max_id(&a),
        Err(e) => {
            r.fail(id, format!("等弹框出现:{e}"));
            None
        }
    }
}

/// 等这个弹框结束等待(done 或 failed)
fn settle(app: &App, pid: u64, secs: u64) -> Value {
    wait_ai(app, secs, |a| popup_of(a, pid).is_some_and(|p| p["state"] != "loading"))
        .ok()
        .and_then(|a| popup_of(&a, pid))
        .unwrap_or_else(|| popup_of(&ai(app), pid).unwrap_or_default())
}

/// 等译文也有了结果(为什么改和改句一起回来)
fn settle_extras(app: &App, pid: u64) -> Value {
    let ready = |p: &Value| p["zh"] != "loading" && !p["zh"].is_null();
    wait_ai(app, 10, |a| popup_of(a, pid).is_some_and(|p| ready(&p)))
        .ok()
        .and_then(|a| popup_of(&a, pid))
        .unwrap_or_else(|| popup_of(&ai(app), pid).unwrap_or_default())
}

fn pop(app: &App, pid: u64, op: &str) -> Result<Value, String> {
    app.action("ai_popup_action", json!({"id": pid, "op": op}))
}

fn close(app: &App, pid: u64) {
    let _ = pop(app, pid, "close");
    let _ = wait_ai(app, 3, |a| popup_of(a, pid).is_none());
}

fn snap(app: &App, name: &str) {
    if let Ok(s) = app.state() {
        save(&format!("{name}.json"), &serde_json::to_vec_pretty(&s).unwrap_or_default());
    }
}

fn shot(app: &App, r: &mut Report, id: &str, target: &str, name: &str) {
    std::thread::sleep(Duration::from_millis(400));
    match app.screenshot(target) {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("截图 {name}:{e}")),
    }
}

fn ai_requests(m: &Mock, service: &str) -> usize {
    m.count(service)
}

/// G-02:请求记录里的主机全是 127.0.0.1(或被拦下)
fn g02(app: &App, r: &mut Report) {
    let log = app.get("/online?since=0").unwrap_or_default();
    let entries = log["entries"].as_array().cloned().unwrap_or_default();
    let outside: Vec<String> = entries
        .iter()
        .filter(|e| e["host"] != "127.0.0.1" && e["host"] != "" && e["outcome"] != "blocked")
        .map(|e| format!("{}{}", e["host"], e["path"]))
        .collect();
    r.check("G-02", !entries.is_empty() && outside.is_empty(), format!("请求记录 {} 条,发往别处的:{outside:?}", entries.len()));
}

fn settings_text(tmp: &Tmp) -> String {
    std::fs::read_to_string(tmp.path().join("config").join("settings.toml")).unwrap_or_default()
}

// ======================================================================
// B-01 ~ B-05、G-05:设置页
// ======================================================================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage14_settings() {
    ui::require_dicts();
    let mut r = report("settings");
    let dirs0 = ui::UserDirs::before();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage14-settings");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, None));

    // ---------- B-01 初始状态 ----------
    let a = ai(&app);
    let providers = a["providers"].as_array().cloned().unwrap_or_default();
    r.check(
        "B-01",
        a["alt_cc"] == true
            && a["alt_cc_hook"] == true
            && a["keys"].is_null()
            && a["registered"] == false
            && a["style"] == "normal"
            && a["active"].is_null()
            && providers.len() == 5
            && providers.iter().all(|p| p["has_key"] == false),
        format!(
            "alt_cc {} 钩子 {} keys {} registered {} style {} active {} 家数 {}",
            a["alt_cc"], a["alt_cc_hook"], a["keys"], a["registered"], a["style"], a["active"], providers.len()
        ),
    );
    r.ok("B-01", app.action("set_view", json!({"view": "settings/ai"})));
    shot(&app, &mut r, "B-01", "main", "b01-settings-empty.png");

    // ---------- Alt+C+C 开关 ----------
    r.ok("B-01", app.action("ai_alt_cc", json!({"on": false})));
    let a = ai(&app);
    let off_file = settings_text(&tmp);
    r.check("B-01", a["alt_cc"] == false && a["alt_cc_hook"] == false && off_file.contains("alt_cc = false"), "关掉 Alt+C+C:钩子停,设置文件写 alt_cc = false");
    // 托盘菜单的"Alt+C+C 改句"跟着设置走(D31)
    let tray_item = |app: &App| {
        app.state().ok().and_then(|s| {
            s["tray"]["menu"].as_array().and_then(|m| m.iter().find(|i| i["label"] == "Alt+C+C 改句").map(|i| i["checked"].clone()))
        })
    };
    let off_item = tray_item(&app);
    r.check("B-01", off_item == Some(json!(false)), format!("关掉后托盘菜单项 checked = {off_item:?}"));
    r.ok("B-01", app.action("ai_alt_cc", json!({"on": true})));
    let a = ai(&app);
    r.check("B-01", a["alt_cc"] == true && a["alt_cc_hook"] == true && !settings_text(&tmp).contains("alt_cc"), "再打开:钩子起来,设置文件里不再写 alt_cc");
    let on_item = tray_item(&app);
    r.check("B-01", on_item == Some(json!(true)), format!("打开后托盘菜单项 checked = {on_item:?}"));

    // ---------- B-02 组合键 ----------
    let set = |keys: &str| app.action("shortcut_set", json!({"action": "ai_correct", "slot": 0, "keys": keys}));
    r.ok("B-02", set("ctrl-alt-j"));
    let a = ai(&app);
    r.check("B-02", a["keys"] == "ctrl-alt-j" && a["registered"] == true, format!("设 ctrl-alt-j:keys {} registered {}", a["keys"], a["registered"]));
    let cap = app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": "ctrl-alt-k"}));
    r.ok("B-02", cap);
    let clash = set("ctrl-alt-k");
    let a = ai(&app);
    r.check("B-02", clash.is_err() && a["keys"] == "ctrl-alt-j", format!("设成取词组合键用着的 ctrl-alt-k:{:?};keys 仍是 {}", clash.err(), a["keys"]));
    r.ok("B-02", set(""));
    let a = ai(&app);
    r.check("B-02", a["keys"].is_null() && a["registered"] == false, "清空后不再注册");
    let _ = app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": ""}));
    r.note("B-02", "被别的程序占用的组合(沙盒里先用 RegisterHotKey 占住)未做,见报告的未验证项");

    // ---------- B-03 保存、测试、settings.toml 里没有密钥 ----------
    set_ai(&app, &mut r, "B-03", "openai", "ok-secret-1", false);
    let a = ai(&app);
    r.check(
        "B-03",
        a["providers"][0]["has_key"] == true && a["providers"][0]["usable"] == true && a["active"] == "openai",
        format!("保存 OpenAI:has_key {} usable {} active {}", a["providers"][0]["has_key"], a["providers"][0]["usable"], a["active"]),
    );
    let file = settings_text(&tmp);
    r.check("B-03", !file.contains("ok-secret-1") && file.contains("provider = \"openai\""), "settings.toml 里没有密钥,只有 provider");
    save("b03-settings.toml", file.as_bytes());
    r.ok("B-03", app.action("ai_set", json!({"provider": "openai", "op": "test"})));
    let a = wait_ai(&app, 10, |a| a["providers"][0]["test"] != "running" && a["providers"][0]["test"] != "idle").unwrap_or_default();
    r.check("B-03", a["providers"][0]["test"] == "passed", format!("测试:{}", a["providers"][0]["test"]));
    let last = m.requests().last().cloned();
    r.check(
        "B-03",
        last.as_ref().is_some_and(|q| q.body.contains("i has went to school yesterday") && q.path == "/openai/chat/completions"),
        "测试发的是 i has went to school yesterday",
    );

    // ---------- B-04 第二家、使用这家、清空退回 ----------
    set_ai(&app, &mut r, "B-04", "deepseek", "ok-ds", false);
    r.check("B-04", ai(&app)["active"] == "openai", "保存 DeepSeek 后仍用 OpenAI");
    r.ok("B-04", app.action("ai_set", json!({"provider": "deepseek", "op": "use"})));
    r.check("B-04", ai(&app)["active"] == "deepseek", "使用这家 → DeepSeek");
    r.ok("B-04", app.action("ai_set", json!({"provider": "deepseek", "key": "", "op": "save"})));
    let a = ai(&app);
    r.check("B-04", a["active"] == "openai" && a["providers"][2]["has_key"] == false, format!("清空 DeepSeek 的密钥 → 退回 {}", a["active"]));

    // ---------- B-05 自定义 ----------
    set_ai(&app, &mut r, "B-05", "custom", "ok-custom", false);
    let a = ai(&app);
    let refuse = app.action("ai_set", json!({"provider": "custom", "op": "use"}));
    r.check("B-05", a["providers"][4]["usable"] == false && refuse.is_err(), "只填密钥:不能用,使用这家被拒");
    let url = format!("{}/custom/", m.base);
    r.ok("B-05", app.action("ai_set", json!({"provider": "custom", "model": "my-model", "base_url": url, "op": "save"})));
    r.ok("B-05", app.action("ai_set", json!({"provider": "custom", "op": "use"})));
    let a = ai(&app);
    r.check("B-05", a["providers"][4]["usable"] == true && a["active"] == "custom", "填了地址和模型:能用、已选用");
    m.clear();
    if let Some(pid) = trigger(&app, &mut r, "B-05", Some("custom check")) {
        let p = settle(&app, pid, 10);
        let q = m.requests().into_iter().find(|q| q.path.ends_with("chat/completions"));
        r.check(
            "B-05",
            p["result"] == "[normal] custom check"
                && q.as_ref().is_some_and(|q| q.path == "/custom/chat/completions" && q.body.contains("\"my-model\"")),
            format!("请求路径 {:?},结果 {}", q.map(|q| q.path), p["result"]),
        );
        close(&app, pid);
    }
    r.ok("B-05", app.action("ai_set", json!({"provider": "openai", "op": "use"})));
    shot(&app, &mut r, "B-05", "main", "b05-settings-filled.png");
    snap(&app, "settings-state");

    g02(&app, &mut r);
    r.ok("收尾", app.quit(tmp.path()));
    dirs0.after(&mut r);
    r.finish();
}

// ======================================================================
// B-06 ~ B-15:弹框;标出改动、讲解、译文、本地缓存、按回车应用
// ======================================================================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage14_popup() {
    ui::require_dicts();
    let mut r = report("popup");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage14-popup");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, None));

    // ---------- B-06 没有可用的服务 ----------
    if let Some(pid) = trigger(&app, &mut r, "B-06", Some("I has a apple.")) {
        let p = settle(&app, pid, 5);
        r.check(
            "B-06",
            p["state"] == "failed"
                && p["result"].as_str().is_some_and(|t| t.starts_with("还没有可用的 AI 服务"))
                && p["settings_button"] == true,
            format!("没有服务:{} {}", p["state"], p["result"]),
        );
        shot(&app, &mut r, "B-06", &format!("ai:{pid}"), "b06-no-service.png");
        r.ok("B-06", pop(&app, pid, "open_settings"));
        let s = app.wait_state(Duration::from_secs(3), |s| s["ai"]["popups"] == json!([])).unwrap_or_default();
        r.check("B-06", s["view"] == "settings/ai" && s["ai"]["popups"] == json!([]), format!("去设置 → {},弹框已关", s["view"]));
    }

    // 准备:OpenAI + Azure(译文)
    set_ai(&app, &mut r, "准备", "openai", "ok-1", true);
    r.ok("准备", app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}, "enabled": true})));

    // ---------- B-07 正常一次:结果、标出改动、译文、讲解 ----------
    m.clear();
    let started = Instant::now();
    let pid = trigger(&app, &mut r, "B-07", Some("  I has a apple.\r\n"));
    let ms = started.elapsed().as_millis();
    if let Some(pid) = pid {
        let last = ai(&app)["last"].clone();
        r.check("B-07", last["outcome"] == "popup" && last["chars"] == 14 && last["method"] == "fake", format!("last:{last}"));
        let p = settle(&app, pid, 10);
        r.check("B-07", p["state"] == "done" && p["result"] == "[normal] I has a apple.", format!("结果:{}", p["result"]));
        r.check("B-07", p["marks"].as_str().is_some_and(|s| s.starts_with("[+[normal]]")), format!("标出的改动:{}", p["marks"]));
        let p = settle_extras(&app, pid);
        r.check("B-07", p["zh"] == "azure:[normal] I has a apple.", format!("译文:{}", p["zh"]));
        r.check("B-07", p["changes"] == 1 && p["sections"].is_null(), format!("为什么改:{} 处,没有分析页的几节", p["changes"]));
        let n = ai_requests(&m, "openai");
        r.check("B-07", n == 1 && ai_requests(&m, "azure") == 1, format!("AI 请求 {n} 次(改句和为什么改一起)、翻译 {} 次", ai_requests(&m, "azure")));
        let log = app.get("/online?since=0").unwrap_or_default();
        let names: Vec<String> = log["entries"].as_array().into_iter().flatten().map(|e| format!("{}@{}", e["service"].as_str().unwrap_or(""), e["window"].as_str().unwrap_or(""))).collect();
        r.check("B-07", names.iter().any(|n| n == "ai/openai@ai") && !names.iter().any(|n| n.contains("explain")), format!("请求记录:{names:?}"));
        r.note("T", format!("ai_trigger → 弹框出现 {ms} 毫秒(含调试接口往返)"));
        shot(&app, &mut r, "B-07", &format!("ai:{pid}"), "b07-done.png");
        r.ok("B-07", app.action("ai_popup_action", json!({"id": pid, "op": "hover", "on": true})));
        let p = popup_of(&ai(&app), pid).unwrap_or_default();
        r.check("B-07", p["hover_apply"] == true, "鼠标停在应用上:显示 Enter");
        shot(&app, &mut r, "B-07", &format!("ai:{pid}"), "b07-hover-enter.png");
        let _ = app.action("ai_popup_action", json!({"id": pid, "op": "hover", "on": false}));

        // ---------- B-08 换风格只对本框有效,来回切不重发 ----------
        m.clear();
        r.ok("B-08", app.action("ai_popup_action", json!({"id": pid, "op": "style", "style": "formal"})));
        let p = settle(&app, pid, 10);
        r.check("B-08", p["result"] == "[formal] I has a apple." && p["style"] == "formal", format!("书面:{}", p["result"]));
        let _ = settle_extras(&app, pid);
        let n = m.requests().iter().filter(|q| !q.body.contains("ORIGINAL:") && q.service() == "openai").count();
        r.ok("B-08", app.action("ai_popup_action", json!({"id": pid, "op": "style", "style": "normal"})));
        let p = settle(&app, pid, 5);
        let n2 = m.requests().iter().filter(|q| !q.body.contains("ORIGINAL:") && q.service() == "openai").count();
        r.check("B-08", p["result"] == "[normal] I has a apple." && n == 1 && n2 == 1, format!("换回普通不重发:改句请求 {n} → {n2}"));
        r.check("B-08", ai(&app)["style"] == "normal", "默认风格仍是普通");

        // ---------- B-11 复制 ----------
        let w0 = app.state().map(|s| s["clipboard"]["writes"].as_u64().unwrap_or(0)).unwrap_or(0);
        r.ok("B-11", pop(&app, pid, "copy"));
        r.ok("B-11", app.action("key", json!({"keys": "ctrl-c", "target": format!("ai:{pid}")})));
        let s = app.state().unwrap_or_default();
        let p = popup_of(&s["ai"], pid).unwrap_or_default();
        r.check(
            "B-11",
            s["clipboard"]["last"] == "[normal] I has a apple." && s["clipboard"]["writes"].as_u64() == Some(w0 + 2) && p["copied"] == true,
            format!("剪贴板 {},写了 {} 次;框还开着 {}", s["clipboard"]["last"], s["clipboard"]["writes"].as_u64().unwrap_or(0) - w0, !p.is_null()),
        );

        // ---------- B-12 按回车应用:首尾空白和 CRLF 加回 ----------
        let applied = ai(&app)["applied"].as_u64().unwrap_or(0);
        r.ok("B-12", app.action("key", json!({"keys": "enter", "target": format!("ai:{pid}")})));
        let s = app.wait_state(Duration::from_secs(3), |s| popup_of(&s["ai"], pid).is_none()).unwrap_or_default();
        r.check(
            "B-12",
            s["clipboard"]["last"] == "  [normal] I has a apple.\r\n" && s["ai"]["applied"].as_u64() == Some(applied + 1) && s["ai"]["last_apply"] == "memory",
            format!("应用:剪贴板 {:?},applied +{},框已关", s["clipboard"]["last"], s["ai"]["applied"].as_u64().unwrap_or(0) - applied),
        );
    }

    // ---------- 本地缓存:同一句再按一次 ----------
    m.clear();
    if let Some(pid) = trigger(&app, &mut r, "C-01", Some("  I has a apple.\r\n")) {
        let p = settle(&app, pid, 3);
        let p2 = settle_extras(&app, pid);
        r.check(
            "C-01",
            p["state"] == "done" && p["cached"] == true && p2["changes"] == 1 && p2["zh"] == "azure:[normal] I has a apple." && m.requests().is_empty(),
            format!("缓存命中:cached {},请求 {} 个", p["cached"], m.requests().len()),
        );
        shot(&app, &mut r, "C-01", &format!("ai:{pid}"), "c01-cached.png");
        r.ok("C-01", pop(&app, pid, "retry"));
        let p = settle(&app, pid, 10);
        r.check("C-01", p["cached"] == false && m.requests().iter().any(|q| q.service() == "openai"), "重新生成:重新请求,不再标本地缓存");
        close(&app, pid);
        let a = ai(&app);
        r.check("C-01", a["cache"]["correct"].as_u64().unwrap_or(0) >= 2 && a["cache"]["zh"].as_u64().unwrap_or(0) >= 1, format!("缓存条数:{}", a["cache"]));
        let file = tmp.path().join("cache").join("ai-cache.json");
        let raw = std::fs::read_to_string(&file).unwrap_or_default();
        // 结果"[normal] I has a apple."里含着原文,所以查的是"原文单独作为一个值"
        r.check(
            "C-01",
            raw.contains("[normal] I has a apple.") && !raw.contains("\"I has a apple") && !raw.contains("\"  I has a apple"),
            format!("{} 在测试目录,存了结果,没有单独存原文", file.display()),
        );
    }

    // ---------- B-12 结果没出来时回车不做事 ----------
    m.set_service("openai", Rule::delay(2500).nth(1));
    if let Some(pid) = trigger(&app, &mut r, "B-12", Some("Wait for me please.")) {
        let applied = ai(&app)["applied"].as_u64().unwrap_or(0);
        r.ok("B-12", app.action("key", json!({"keys": "enter", "target": format!("ai:{pid}")})));
        let p = popup_of(&ai(&app), pid).unwrap_or_default();
        r.check("B-12", p["state"] == "loading" && ai(&app)["applied"].as_u64() == Some(applied), "正在修改时回车:框不关、不应用");
        shot(&app, &mut r, "B-18", &format!("ai:{pid}"), "b18-loading.png");
        let _ = settle(&app, pid, 10);
        // ---------- B-13 Esc 关闭 ----------
        r.ok("B-13", app.action("key", json!({"keys": "escape", "target": format!("ai:{pid}")})));
        let a = wait_ai(&app, 3, |a| popup_of(a, pid).is_none());
        r.check("B-13", a.is_ok(), "Esc 关闭");
    }
    m.reset_rules();

    // ---------- B-09 网络失败不缓存,重试 ----------
    m.set_service("openai", Rule { status: Some(503), body: Some("{}".into()), ..Rule::default() }.nth(1));
    if let Some(pid) = trigger(&app, &mut r, "B-09", Some("He go to school.")) {
        let p = settle(&app, pid, 10);
        r.check(
            "B-09",
            p["state"] == "failed" && p["result"] == "连不上 OpenAI:服务器返回 503" && p["retry_button"] == true,
            format!("{} {} 重试 {}", p["state"], p["result"], p["retry_button"]),
        );
        shot(&app, &mut r, "B-18", &format!("ai:{pid}"), "b18-failed.png");
        r.ok("B-09", pop(&app, pid, "retry"));
        let p = settle(&app, pid, 10);
        r.check("B-09", p["state"] == "done" && p["result"] == "[normal] He go to school.", format!("重试后:{}", p["result"]));
        close(&app, pid);
    }
    m.reset_rules();

    // ---------- B-10 出错的文字 ----------
    let cases: [(&str, &str, &str, &str, bool, bool); 6] = [
        ("openai", "bad-1", "Bad one.", "OpenAI 的密钥无效,请检查后重新填写", true, false),
        ("openai", "quota-1", "Quota one.", "OpenAI 的额度或余额已用完", true, false),
        ("openai", "rate-1", "Rate one.", "连不上 OpenAI:请求太频繁,稍后再试", false, true),
        ("openai", "reject-1", "Reject one.", "OpenAI 拒绝了请求:The model `x` does not exist", true, false),
        ("openai", "empty-1", "Empty one.", "OpenAI 返回的内容无法识别", false, true),
        ("anthropic", "busy-1", "Busy one.", "连不上 Claude(Anthropic):服务器繁忙,稍后再试", false, true),
    ];
    for (provider, key, text, want, settings_btn, retry_btn) in cases {
        set_ai(&app, &mut r, "B-10", provider, key, true);
        if let Some(pid) = trigger(&app, &mut r, "B-10", Some(text)) {
            let p = settle(&app, pid, 10);
            r.check(
                "B-10",
                p["state"] == "failed" && p["result"] == want && p["settings_button"] == settings_btn && p["retry_button"] == retry_btn,
                format!("{key}:{} 去设置 {} 重试 {}", p["result"], p["settings_button"], p["retry_button"]),
            );
            close(&app, pid);
        }
    }
    set_ai(&app, &mut r, "B-10", "openai", "quoted-1", true);
    if let Some(pid) = trigger(&app, &mut r, "B-10", Some("Quoted one.")) {
        let p = settle(&app, pid, 10);
        r.check("B-10", p["result"] == "[normal] Quoted one.", format!("外层引号去掉:{}", p["result"]));
        close(&app, pid);
    }

    set_ai(&app, &mut r, "准备", "openai", "ok-1", true);

    // ---------- B-14 取文字的分支 ----------
    if let Some(pid) = trigger(&app, &mut r, "B-14", None) {
        let a = ai(&app);
        let p = popup_of(&a, pid).unwrap_or_default();
        r.check(
            "B-14",
            a["last"]["outcome"] == "ignored" && p["notice_only"] == true && p["result"].as_str().is_some_and(|t| t.starts_with("没有拿到选中的文字")),
            format!("没拿到:{} {}", a["last"], p["result"]),
        );
        let t = Instant::now();
        let gone = wait_ai(&app, 8, |a| popup_of(a, pid).is_none()).is_ok();
        r.check("B-14", gone && t.elapsed() >= Duration::from_secs(2), format!("说明框自动关({} 毫秒)", t.elapsed().as_millis()));
    }
    if let Some(pid) = trigger(&app, &mut r, "B-14", Some("123 ,.")) {
        let a = ai(&app);
        let p = popup_of(&a, pid).unwrap_or_default();
        r.check("B-14", a["last"]["why"] == "no_letter" && p["result"] == "选中的文字里没有字母", format!("没有字母:{}", p["result"]));
        r.check("B-14", wait_ai(&app, 8, |a| popup_of(a, pid).is_none()).is_ok(), "自动关");
    }
    m.clear();
    let long = "a ".repeat(3000);
    if let Some(pid) = trigger(&app, &mut r, "B-14", Some(&long)) {
        let a = ai(&app);
        let p = popup_of(&a, pid).unwrap_or_default();
        r.check(
            "B-14",
            a["last"]["why"] == "too_long" && p["can_apply"] == false && p["result"].as_str().is_some_and(|t| t.contains("5000")) && m.requests().is_empty(),
            format!("超长:{},没有请求", p["result"]),
        );
        std::thread::sleep(Duration::from_secs(5));
        r.check("B-14", popup_of(&ai(&app), pid).is_some(), "超长的说明框不自动关");
        close(&app, pid);
    }
    let n0 = ai(&app)["popups"].as_array().map_or(0, Vec::len);
    r.ok("B-14", app.action("ai_trigger", json!({"text": "Own window.", "own": true})));
    let a = ai(&app);
    r.check("B-14", a["last"]["why"] == "own_window" && a["popups"].as_array().map_or(0, Vec::len) == n0, "在本程序窗口里按:不开框");

    g02(&app, &mut r);
    snap(&app, "popup-state");
    r.ok("收尾", app.quit(tmp.path()));
    r.finish();
}

// ======================================================================
// B-15 超时和截断;B-18 三套主题的截图
// ======================================================================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage14_timeout_and_looks() {
    ui::require_dicts();
    let mut r = report("timeout-looks");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage14-looks");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, Some(1000)));

    // ---------- B-15 ----------
    set_ai(&app, &mut r, "B-15", "openai", "hang-1", true);
    let t = Instant::now();
    if let Some(pid) = trigger(&app, &mut r, "B-15", Some("Hang on.")) {
        let p = settle(&app, pid, 10);
        let ms = t.elapsed().as_millis();
        r.check(
            "B-15",
            p["state"] == "failed" && p["result"] == "连不上 OpenAI:请求超时" && p["retry_button"] == true && ms < 4000,
            format!("{} {} 毫秒", p["result"], ms),
        );
        close(&app, pid);
    }
    set_ai(&app, &mut r, "B-15", "openai", "length-1", true);
    if let Some(pid) = trigger(&app, &mut r, "B-15", Some("Cut me.")) {
        let p = settle(&app, pid, 10);
        r.check(
            "B-15",
            p["result"] == "OpenAI 的回复不完整(达到了长度上限)" && p["retry_button"] == true,
            format!("{}", p["result"]),
        );
        close(&app, pid);
    }

    // ---------- B-18 主题 ----------
    set_ai(&app, &mut r, "B-18", "openai", "ok-1", true);
    r.ok("B-18", app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}, "enabled": true})));
    for theme in [1u64, 9, 13] {
        r.ok("B-18", app.action("set_theme", json!({"preset": theme})));
        if let Some(pid) = trigger(&app, &mut r, "B-18", Some("I has went to school yesterday and buyed a apple.")) {
            let _ = settle(&app, pid, 10);
            let _ = settle_extras(&app, pid);
            shot(&app, &mut r, "B-18", &format!("ai:{pid}"), &format!("b18-theme{theme:02}.png"));
            close(&app, pid);
        }
        r.ok("B-18", app.action("set_view", json!({"view": "settings/ai"})));
        shot(&app, &mut r, "B-18", "main", &format!("b18-settings-theme{theme:02}.png"));
    }
    g02(&app, &mut r);
    r.ok("收尾", app.quit(tmp.path()));
    r.finish();
}

// ======================================================================
// P-01 ~ P-08:主窗口的"分析"页
// ======================================================================

fn page(app: &App) -> Value {
    app.state().map(|s| s["analyze"].clone()).unwrap_or_default()
}

fn an(app: &App, body: Value) -> Result<Value, String> {
    app.action("analyze", body)
}

/// 等分析页结束等待(done 或 failed)
fn settle_page(app: &App, secs: u64) -> Value {
    app.wait_state(Duration::from_secs(secs), |s| s["analyze"]["state"] != "loading")
        .map(|s| s["analyze"].clone())
        .unwrap_or_else(|_| page(app))
}

/// 等分析页的六节都有了(一次请求一起回来,结果出来就齐了)
fn settle_page_extras(app: &App) -> Value {
    let ready = |p: &Value| p["state"] != "loading" && !p["markdown"].is_null();
    app.wait_state(Duration::from_secs(10), |s| ready(&s["analyze"]))
        .map(|s| s["analyze"].clone())
        .unwrap_or_else(|_| page(app))
}

fn correct_requests(m: &Mock) -> usize {
    m.requests().iter().filter(|q| q.service() == "openai").count()
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage14_analyze_page() {
    ui::require_dicts();
    let mut r = report("analyze");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage14-analyze");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, None));

    // ---------- P-01 模式栏第三项,进入分析页 ----------
    let s = app.state().unwrap_or_default();
    let items: Vec<String> = s["rail"]["items"].as_array().into_iter().flatten().map(|i| i["item"].as_str().unwrap_or("").to_string()).collect();
    r.check("P-01", items == ["lookup", "translate", "analyze", "reading", "favorites"], format!("模式栏:{items:?}"));
    r.ok("P-01", app.action("rail", json!({"item": "analyze"})));
    let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "analyze").unwrap_or_default();
    r.check(
        "P-01",
        s["view"] == "analyze" && s["main_mode"] == "analyze" && s["rail"]["active"] == "analyze" && s["webview_visible"] == false,
        format!("view {},main_mode {},rail {}", s["view"], s["main_mode"], s["rail"]["active"]),
    );
    r.check("P-01", s["titlebar"]["back_enabled"] == false && s["titlebar"]["forward_enabled"] == false, "后退、前进不可用");
    r.check("P-01", s["analyze"]["state"] == "idle" && s["analyze"]["style"] == "normal", format!("初始:{} {}", s["analyze"]["state"], s["analyze"]["style"]));
    shot(&app, &mut r, "P-01", "main", "p01-idle.png");

    // ---------- P-02 没有可用的服务;没有字母 ----------
    r.ok("P-02", an(&app, json!({"op": "set_text", "text": "123 ,."})));
    let p = page(&app);
    r.check("P-02", p["note"] == "没有字母,不能分析", format!("没有字母:{}", p["note"]));
    r.ok("P-02", an(&app, json!({"op": "submit"})));
    r.check("P-02", page(&app)["state"] == "idle", "没有字母时不分析");
    r.ok("P-02", an(&app, json!({"op": "set_text", "text": "I has a apple."})));
    r.ok("P-02", an(&app, json!({"op": "submit"})));
    let p = settle_page(&app, 5);
    r.check(
        "P-02",
        p["state"] == "failed" && p["result"].as_str().is_some_and(|t| t.starts_with("还没有可用的 AI 服务")) && p["settings_button"] == true,
        format!("没有服务:{} {}", p["state"], p["result"]),
    );
    r.ok("P-02", an(&app, json!({"op": "open_settings"})));
    let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "settings/ai").unwrap_or_default();
    r.check("P-02", s["view"] == "settings/ai", format!("去设置 → {}", s["view"]));

    // 准备:OpenAI + Azure(译文);再回到分析页
    set_ai(&app, &mut r, "准备", "openai", "ok-1", true);
    r.ok("准备", app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}, "enabled": true})));
    r.ok("P-02", app.action("set_view", json!({"view": "analyze"})));
    let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "analyze").unwrap_or_default();
    r.check("P-02", s["view"] == "analyze", format!("返回:{}", s["view"]));

    // ---------- P-03 分析一次(Ctrl+Enter) ----------
    m.clear();
    r.ok("P-03", an(&app, json!({"op": "set_text", "text": "  I has a apple.\n"})));
    r.ok("P-03", app.action("key", json!({"keys": "ctrl-enter"})));
    let p = settle_page(&app, 10);
    r.check("P-03", p["state"] == "done" && p["result"] == "[normal] I has a apple." && p["chars"] == 14, format!("结果:{} {}", p["result"], p["chars"]));
    r.check("P-03", p["marks"].as_str().is_some_and(|s| s.starts_with("[+[normal]]")), format!("标出的改动:{}", p["marks"]));
    let p = settle_page_extras(&app);
    r.check("P-03", p["zh"] == "中文:[normal] I has a apple." && ai_requests(&m, "azure") == 0, format!("中文意思由 AI 给出:{}", p["zh"]));
    r.check("P-03", p["changes"] == 1 && p["sections"]["chunks"] == 1 && p["sections"]["expressions"] == 1 && p["sections"]["spoken"] == true, format!("六节:{}", p["sections"]));
    let md = p["markdown"].as_str().unwrap_or("");
    let heads: Vec<&str> = md.lines().filter(|l| l.starts_with("### ")).collect();
    r.check("P-03", heads.len() == 6 && heads[0] == "### ① 改好的句子" && heads[5] == "### ⑥ 值得学的表达", format!("固定六节:{heads:?}"));
    let log = app.get("/online?since=0").unwrap_or_default();
    r.check("P-03", log["entries"].as_array().into_iter().flatten().any(|e| e["service"] == "ai/openai/analyze"), "一次请求,记录名 ai/openai/analyze");
    // 可以选中:全选后出现"查询"
    r.ok("P-03", an(&app, json!({"op": "select_all"})));
    let p2 = page(&app);
    r.check("P-03", p2["selected"].as_str().is_some_and(|t| t.contains("改好的句子")), "结果可以全选");
    r.check("P-03", p["input"] == "  I has a apple.\n", "输入框里的文字不变");
    shot(&app, &mut r, "P-03", "main", "p03-done.png");

    // ---------- P-04 原文没改再按不重发;换风格;改了原文提示重新分析 ----------
    m.clear();
    r.ok("P-04", an(&app, json!({"op": "submit"})));
    std::thread::sleep(Duration::from_millis(300));
    r.check("P-04", m.requests().is_empty(), format!("原文没改再按:请求 {} 个", m.requests().len()));
    r.ok("P-04", an(&app, json!({"op": "style", "style": "formal"})));
    let p = settle_page(&app, 10);
    r.check("P-04", p["result"] == "[formal] I has a apple." && correct_requests(&m) == 1, format!("书面:{}", p["result"]));
    let _ = settle_page_extras(&app);
    r.check("P-04", app.state().map(|s| s["ai"]["style"].clone()).unwrap_or_default() == "normal", "默认风格仍是普通");
    r.ok("P-04", an(&app, json!({"op": "style", "style": "normal"})));
    r.ok("P-04", an(&app, json!({"op": "set_text", "text": "She go to school."})));
    let p = page(&app);
    r.check("P-04", p["stale"] == true && p["result"] == "[normal] I has a apple.", "改了原文:还显示上次的结果,提示重新分析");
    shot(&app, &mut r, "P-04", "main", "p04-stale.png");
    r.ok("P-04", an(&app, json!({"op": "submit"})));
    let p = settle_page(&app, 10);
    r.check("P-04", p["result"] == "[normal] She go to school." && p["stale"] == false, format!("重新分析:{}", p["result"]));
    let _ = settle_page_extras(&app);

    // ---------- P-05 本地缓存;与 Alt+C+C 的弹框改得一样(弹框内容少,各自一次请求) ----------
    m.clear();
    r.ok("P-05", an(&app, json!({"op": "set_text", "text": "I has a apple."})));
    r.ok("P-05", an(&app, json!({"op": "submit"})));
    let pg = settle_page_extras(&app);
    r.check("P-05", pg["cached"] == true && m.requests().is_empty(), format!("分析页命中缓存:cached {},请求 {} 个", pg["cached"], m.requests().len()));
    if let Some(pid) = trigger(&app, &mut r, "P-05", Some("I has a apple.")) {
        let pp = settle(&app, pid, 5);
        let keys = ["state", "result", "marks", "changes", "style", "chars"];
        let diff: Vec<&str> = keys.iter().copied().filter(|k| pg[*k] != pp[*k]).collect();
        r.check("P-05", diff.is_empty(), format!("弹框与分析页不同的字段:{diff:?}"));
        r.check("P-05", pp["sections"].is_null() && ai_requests(&m, "openai") == 1, "弹框只要改句和为什么改:另发一次请求");
        close(&app, pid);
    }

    // ---------- P-06 出错与重试、讲解失败 ----------
    m.set_service("openai", Rule { status: Some(503), body: Some("{}".into()), ..Rule::default() }.nth(1));
    r.ok("P-06", an(&app, json!({"op": "set_text", "text": "He go to work."})));
    r.ok("P-06", an(&app, json!({"op": "submit"})));
    let p = settle_page(&app, 10);
    r.check("P-06", p["state"] == "failed" && p["retry_button"] == true && p["result"] == "连不上 OpenAI:服务器返回 503", format!("失败:{}", p["result"]));
    shot(&app, &mut r, "P-06", "main", "p06-failed.png");
    m.reset_rules();
    r.ok("P-06", an(&app, json!({"op": "retry"})));
    let p = settle_page(&app, 10);
    r.check("P-06", p["state"] == "done" && p["result"] == "[normal] He go to work.", format!("重试:{}", p["result"]));
    let _ = settle_page_extras(&app);

    // ---------- P-07 复制、清空 ----------
    r.ok("P-07", an(&app, json!({"op": "copy"})));
    let s = app.state().unwrap_or_default();
    r.check("P-07", s["clipboard"]["last"] == "[normal] He go to work." && s["analyze"]["copied"] == true, format!("复制:{}", s["clipboard"]["last"]));
    r.ok("P-07", an(&app, json!({"op": "clear"})));
    let p = page(&app);
    r.check("P-07", p["state"] == "idle" && p["input"] == "", format!("清空:{} {:?}", p["state"], p["input"]));
    r.check("P-07", an(&app, json!({"op": "copy"})).is_err(), "清空后不能复制");

    // ---------- P-08 观感:三套主题 ----------
    r.ok("P-08", an(&app, json!({"op": "set_text", "text": "I has a apple."})));
    r.ok("P-08", an(&app, json!({"op": "submit"})));
    let _ = settle_page_extras(&app);
    for theme in [1u64, 9, 13] {
        r.ok("P-08", app.action("set_theme", json!({"preset": theme})));
        shot(&app, &mut r, "P-08", "main", &format!("p08-theme{theme:02}.png"));
    }
    // 切回查词页、再回来:结果还在
    r.ok("P-08", app.action("rail", json!({"item": "lookup"})));
    r.ok("P-08", app.action("rail", json!({"item": "analyze"})));
    let p = page(&app);
    r.check("P-08", p["state"] == "done" && p["result"] == "[normal] I has a apple.", "切走再回来,结果还在");

    snap(&app, "analyze-state");
    g02(&app, &mut r);
    r.ok("收尾", app.quit(tmp.path()));
    r.finish();
}

// ======================================================================
// H-01 ~ H-08:分析页的历史(docs/验收/分析历史.md)
// ======================================================================

/// 历史里各条的原文,最新的在前
fn hist(p: &Value) -> Vec<String> {
    p["history"].as_array().into_iter().flatten().map(|h| h["text"].as_str().unwrap_or("").to_string()).collect()
}

fn analyze(app: &App, r: &mut Report, id: &str, text: &str) -> Value {
    r.ok(id, an(app, json!({"op": "set_text", "text": text})));
    r.ok(id, an(app, json!({"op": "submit"})));
    settle_page_extras(app)
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage14_analyze_history() {
    const A: &str = "I has a apple.";
    const B: &str = "She go to school.";
    ui::require_dicts();
    let mut r = report("analyze-history");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage14-analyze-history");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, None));
    set_ai(&app, &mut r, "准备", "openai", "ok-1", true);
    r.ok("准备", app.action("rail", json!({"item": "analyze"})));

    // ---------- H-01 空的;分析后记下;同一段只占一条 ----------
    let p = page(&app);
    r.check("H-01", hist(&p).is_empty() && an(&app, json!({"op": "history_clear", "step": "ask"})).is_err(), "一开始是空的,不能清空");
    shot(&app, &mut r, "H-01", "main", "h01-empty.png");
    let p = analyze(&app, &mut r, "H-01", A);
    r.check("H-01", hist(&p) == [A] && p["history"][0]["current"] == true, format!("分析后:{}", p["history"]));
    r.ok("H-01", an(&app, json!({"op": "style", "style": "formal"})));
    let p = settle_page_extras(&app);
    r.check("H-01", hist(&p) == [A] && p["history"][0]["styles"] == json!(["normal", "formal"]), format!("换风格还是一条:{}", p["history"]));
    r.ok("H-01", an(&app, json!({"op": "style", "style": "normal"})));
    let p = analyze(&app, &mut r, "H-01", B);
    r.check("H-01", hist(&p) == [B, A], format!("新的在前:{:?}", hist(&p)));

    // ---------- H-02 点开:原文和结果都回来,不请求,位置不变 ----------
    r.ok("H-02", an(&app, json!({"op": "style", "style": "formal"})));
    let _ = settle_page_extras(&app);
    m.clear();
    r.ok("H-02", an(&app, json!({"op": "history_open", "index": 1})));
    let p = settle_page_extras(&app);
    r.check(
        "H-02",
        p["input"] == A && p["result"] == format!("[normal] {A}") && p["style"] == "normal" && p["stale"] == false && p["zh"] == format!("中文:[normal] {A}"),
        format!("点开:{} → {} {}", p["input"], p["result"], p["style"]),
    );
    r.check("H-02", hist(&p) == [B, A] && p["history"][1]["current"] == true && p["history"][0]["current"] == false, "位置不变,标出现在这条");
    r.ok("H-02", an(&app, json!({"op": "style", "style": "formal"})));
    let p = settle_page_extras(&app);
    r.check("H-02", p["result"] == format!("[formal] {A}") && p["history"][1]["style"] == "formal", format!("另一风格:{}", p["result"]));
    r.ok("H-02", an(&app, json!({"op": "submit"})));
    std::thread::sleep(Duration::from_millis(300));
    r.check("H-02", m.requests().is_empty(), format!("都没有请求:{} 个", m.requests().len()));
    shot(&app, &mut r, "H-02", "main", "h02-open.png");

    // ---------- H-03 再分析旧的(本地缓存里有):移到最前 ----------
    let _ = analyze(&app, &mut r, "H-03", B);
    let p = analyze(&app, &mut r, "H-03", A);
    r.check("H-03", hist(&p) == [A, B] && m.requests().is_empty(), format!("{:?},请求 {} 个", hist(&p), m.requests().len()));

    // ---------- H-04 等结果时又分析了另一段:两段都记下;出错的不记;弹框的不记 ----------
    r.ok("H-04", an(&app, json!({"op": "set_text", "text": "First one."})));
    r.ok("H-04", an(&app, json!({"op": "submit"})));
    r.ok("H-04", an(&app, json!({"op": "set_text", "text": "Second one."})));
    r.ok("H-04", an(&app, json!({"op": "submit"})));
    let p = app.wait_state(Duration::from_secs(10), |s| hist(&s["analyze"]).len() == 4).map(|s| s["analyze"].clone()).unwrap_or_else(|_| page(&app));
    let h = hist(&p);
    r.check("H-04", h.len() == 4 && h.contains(&"First one.".into()) && h.contains(&"Second one.".into()), format!("两段都在:{h:?}"));
    m.set_service("openai", Rule { status: Some(503), body: Some("{}".into()), ..Rule::default() }.nth(1));
    let p = analyze(&app, &mut r, "H-04", "He go to work.");
    let p = if p["state"] == "loading" { settle_page(&app, 10) } else { p };
    m.reset_rules();
    r.check("H-04", hist(&p).len() == 4, format!("出错的不记:{} {:?}", p["state"], hist(&p)));
    if let Some(pid) = trigger(&app, &mut r, "H-04", Some("They is here.")) {
        let _ = settle(&app, pid, 10);
        r.check("H-04", hist(&page(&app)).len() == 4, "弹框改的句子不记");
        close(&app, pid);
    }

    // ---------- H-05 删除一条:显示着的结果不动,换风格也不会又加回来 ----------
    r.ok("H-05", an(&app, json!({"op": "history_open", "index": 2})));
    let p = page(&app);
    let shown = p["input"].as_str().unwrap_or("").to_string();
    r.ok("H-05", an(&app, json!({"op": "history_remove", "index": 2})));
    r.ok("H-05", an(&app, json!({"op": "style", "style": "normal"})));
    let p = settle_page_extras(&app);
    r.check("H-05", shown == A && !hist(&p).contains(&shown) && hist(&p).len() == 3 && p["state"] == "done", format!("删掉 {shown}:{:?}", hist(&p)));
    r.check("H-05", an(&app, json!({"op": "history_remove", "index": 9})).is_err(), "没有的条目回错误");

    // ---------- H-06 最小的窗口:操作行放得下 ----------
    let long = "This are a much longer sentence, and it do not fit in one line of the history list.\nSecond line here.";
    let _ = analyze(&app, &mut r, "H-06", long);
    let s = app.state().unwrap_or_default();
    let hwnd = s["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
    match (platform::screen::window_rect(hwnd), platform::screen::monitors().first().map(|m| m.work)) {
        (Some(old), Some(work)) => {
            // 不乘缩放比例:本进程的坐标是虚拟化过的;给小了也会停在程序的最小大小(800 × 520)
            platform::screen::move_window(hwnd, work.left, work.top, 800, 520);
            std::thread::sleep(Duration::from_millis(600));
            shot(&app, &mut r, "H-06", "main", "h06-min.png");
            platform::screen::move_window(hwnd, old.left, old.top, old.right - old.left, old.bottom - old.top);
            std::thread::sleep(Duration::from_millis(600));
        }
        _ => r.fail("H-06", "拿不到窗口位置"),
    }
    for theme in [9u64, 13, 1] {
        r.ok("H-06", app.action("set_theme", json!({"preset": theme})));
        shot(&app, &mut r, "H-06", "main", &format!("h06-theme{theme:02}.png"));
    }

    // ---------- H-07 重启后还在,点开不请求 ----------
    let before = hist(&page(&app));
    // 请求记录只在内存里,重启前核对
    g02(&app, &mut r);
    r.ok("H-07", app.quit(tmp.path()));
    let app = App::launch(tmp.path());
    r.ok("H-07", app.post("/options", json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}})));
    r.ok("H-07", use_mock(&app, &m, None));
    m.clear();
    r.ok("H-07", app.action("rail", json!({"item": "analyze"})));
    r.ok("H-07", an(&app, json!({"op": "history_open", "index": 0})));
    let p = settle_page_extras(&app);
    r.check(
        "H-07",
        before.len() == 4 && hist(&p) == before && p["input"] == long && p["state"] == "done" && m.requests().is_empty(),
        format!("{} 条;点开 {},请求 {} 个", hist(&p).len(), p["state"], m.requests().len()),
    );

    // ---------- H-08 清空:先确认;文件里也没有了 ----------
    r.check("H-08", an(&app, json!({"op": "history_clear", "step": "confirm"})).is_err(), "没确认不能清空");
    r.ok("H-08", an(&app, json!({"op": "history_clear", "step": "ask"})));
    shot(&app, &mut r, "H-08", "main", "h08-confirm.png");
    r.ok("H-08", an(&app, json!({"op": "history_clear", "step": "cancel"})));
    r.check("H-08", hist(&page(&app)).len() == 4, "取消后还在");
    r.ok("H-08", an(&app, json!({"op": "history_clear", "step": "ask"})));
    r.ok("H-08", an(&app, json!({"op": "history_clear", "step": "confirm"})));
    let file = std::fs::read_to_string(tmp.path().join("cache").join("analyze").join("history.json")).unwrap_or_default();
    r.check("H-08", hist(&page(&app)).is_empty() && file.contains("\"version\":1") && !file.contains("sentence"), format!("清空后文件:{file}"));

    r.ok("收尾", app.quit(tmp.path()));
    r.finish();
}
