//! 第 12 阶段(查词与翻译分开)的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、**不联网**。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests stage12_ui
//!
//! 四家翻译引擎都由本进程里的假服务器回答(`crates/online/tests/mock`):`ok-…` 的密钥成功,
//! 译文为 `<引擎>:<原文>`;`bad-…` 密钥无效;`quota-…` 额度用完;`down-…` 503;`junk-…` 返回 HTML。
//! 报告、状态快照、截图写到 `target/qy-itest/stage12/`。验收标准见 `docs/验收/第12阶段-查词与翻译分开.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage12";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";
const TR: u64 = 2000;
const AZURE: u64 = TR;
const GOOGLE: u64 = TR + 1;
const DEEPL: u64 = TR + 3;
const LONG: &str = "The quick brown fox jumps over the lazy dog.";
/// 用户给的例子:夹着"去翻译"的英文句子(第二轮)
const MINE: &str = "I also moved the dropdown arrow after the language name, added unit tests for the \"去翻译\" page and its message, and updated the architecture, feature and design docs.";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 12 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn launch_with(tmp: &Tmp, dicts: &[PathBuf], extra: &str) -> App {
    let t = tmp.path();
    ui::prebuild(dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), dicts, &format!("{DEBUG}{extra}"));
    let app = App::launch(t);
    app.post(
        "/options",
        json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}),
    )
    .expect("设置调试选项");
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
    app
}

fn launch(tmp: &Tmp, dicts: &[PathBuf]) -> App {
    launch_with(tmp, dicts, "")
}

fn use_mock(app: &App, m: &Mock) -> Result<Value, String> {
    let e = m.endpoints();
    let endpoints = json!({
        "bing": e.bing, "azure": e.azure, "google": e.google, "youdao": e.youdao, "deepl": e.deepl, "deepl_free": e.deepl_free,
        "openai": e.openai, "anthropic": e.anthropic, "deepseek": e.deepseek, "gemini": e.gemini,
    });
    app.post("/options", json!({"online": {"endpoints": endpoints, "block_external": true}}))
}

fn set_keys(app: &App, r: &mut Report) {
    for (id, fields) in [
        ("azure", json!({"key": "ok-azure-key"})),
        ("google", json!({"key": "ok-google-key"})),
        ("deepl", json!({"key": "ok-deepl-key"})),
    ] {
        r.ok("准备", app.action("translator_set", json!({"id": id, "fields": fields, "enabled": true})));
    }
}

fn tr(app: &App, body: Value) -> Result<Value, String> {
    app.action("translate", body)
}

fn tstate(app: &App) -> Value {
    app.state().map(|s| s["translate"].clone()).unwrap_or_default()
}

/// 等翻译页的状态满足条件
fn wait_tr(app: &App, secs: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(secs), |s| f(&s["translate"])).map(|s| s["translate"].clone())
}

fn wait_done(app: &App) -> Result<Value, String> {
    wait_tr(app, 10, |t| t["state"] == "done" || t["state"] == "failed")
}

fn snap(app: &App, name: &str) {
    if let Ok(s) = app.state() {
        save(&format!("{name}.json"), &serde_json::to_vec_pretty(&s).unwrap_or_default());
    }
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    // 等下一帧画完
    std::thread::sleep(Duration::from_millis(300));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("截图 {name}:{e}")),
    }
}

/// G-02:只连了本机。各引擎的地址都指向假服务器、外部请求被拦;在线请求记录里每一条的主机都是 127.0.0.1
/// (或被拦下、没有发出)
fn g02(app: &App, m: &Mock, r: &mut Report) {
    let s = app.state().unwrap_or_default();
    let o = &s["online"];
    let local = o["endpoints"].as_object().is_some_and(|e| e.values().all(|v| v.as_str().is_some_and(|u| u.starts_with("http://127.0.0.1"))));
    let log = app.get("/online?since=0").unwrap_or_default();
    let entries = log["entries"].as_array().cloned().unwrap_or_default();
    let outside: Vec<String> = entries
        .iter()
        .filter(|e| e["host"] != "127.0.0.1" && e["host"] != "" && e["outcome"] != "blocked")
        .map(|e| format!("{}{}", e["host"], e["path"]))
        .collect();
    r.check(
        "G-02",
        local && o["block_external"] == true && !entries.is_empty() && outside.is_empty(),
        format!(
            "地址都在 127.0.0.1:{local};拦外部请求:{};记录 {} 条,发往别处的:{outside:?};假服务器收到 {} 个",
            o["block_external"],
            entries.len(),
            m.requests().len()
        ),
    );
}

/// G-03:用户自己的数据目录。沙盒里测试实例用 `QINGYU_DATA_DIR`,这两个目录应当前后一致(一般不存在)
fn user_dirs() -> Vec<String> {
    let mut out = Vec::new();
    for var in ["APPDATA", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(var) else { continue };
        let dir = PathBuf::from(base).join("QingYuDict");
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let meta = e.metadata().ok();
                if meta.as_ref().is_some_and(|m| m.is_dir()) {
                    stack.push(p.clone());
                }
                let (len, modified) = meta.map_or((0, None), |m| (m.len(), m.modified().ok()));
                out.push(format!("{}|{len}|{modified:?}", p.display()));
            }
        }
    }
    out.sort();
    out
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

fn view(app: &App) -> String {
    app.state().map(|s| s["view"].as_str().unwrap_or("").to_string()).unwrap_or_default()
}

fn key(app: &App, keys: &str) -> Result<Value, String> {
    app.action("key", json!({"keys": keys}))
}

fn history_words(app: &App) -> Vec<String> {
    app.get("/state?history=50")
        .ok()
        .and_then(|s| s["search_history"]["items"].as_array().map(|a| a.iter().filter_map(|i| i["word"].as_str().map(str::to_string)).collect()))
        .unwrap_or_default()
}

// ---------------- W-01 ~ W-05、W-14、W-16、W-17 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_switch_and_keep() {
    ui::require_dicts();
    let mut r = report("switch");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-switch");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);

    // ---------- W-01 切换 ----------
    let s = app.state().unwrap_or_default();
    r.check("W-01", s["view"] == "lookup" && s["main_mode"] == "lookup", format!("启动后 {}", s["view"]));
    r.ok("W-01", app.lookup("apple").and_then(|q| app.wait_page(q)));
    r.ok("W-01", app.lookup("run").and_then(|q| app.wait_page(q)));
    let before = app.state().unwrap_or_default();
    let back0 = before["titlebar"]["back_enabled"].clone();
    // 记下页面:切回来时它还在说明没有重新加载(W-02)
    let _ = app.eval("window.__qy12 = 42; return true;");
    let ready0 = before["current"]["query"].clone();
    r.ok("W-01", key(&app, "ctrl-t"));
    let s = app.state().unwrap_or_default();
    r.check(
        "W-01",
        s["view"] == "translate"
            && s["main_mode"] == "translate"
            && s["webview_visible"] == false
            && s["rail"]["active"] == "translate"
            && s["rail"]["visible"] == true
            && s["titlebar"]["back_enabled"] == false
            && s["titlebar"]["forward_enabled"] == false,
        format!("Ctrl+T → 翻译页:{} {} {}", s["view"], s["webview_visible"], s["titlebar"]),
    );
    // W-16 焦点和全选
    let t = &s["translate"];
    r.check("W-16", t["focused"] == true, format!("进入翻译页时输入框有焦点:{}", t["focused"]));
    shot(&app, &mut r, "W-18", "w01-translate-empty.png");
    r.ok("W-01", key(&app, "ctrl-t"));
    let s = app.state().unwrap_or_default();
    r.check(
        "W-01",
        s["view"] == "lookup" && s["webview_visible"] == true && s["titlebar"]["back_enabled"] == back0,
        format!("再按 → 查词页,后退按钮恢复:{} {}", s["view"], s["titlebar"]),
    );
    r.ok("W-01", app.action("set_view", json!({"view": "translate"})));
    r.check("W-01", view(&app) == "translate", "set_view translate");
    // 第二轮:模式栏的两项
    r.ok("W-01", app.action("rail", json!({"item": "lookup"})));
    let s = app.state().unwrap_or_default();
    r.check("W-01", s["view"] == "lookup" && s["rail"]["active"] == "lookup", format!("点模式栏的查词:{} {}", s["view"], s["rail"]["active"]));
    r.ok("W-01", app.action("rail", json!({"item": "translate"})));
    let s = app.state().unwrap_or_default();
    r.check("W-01", s["view"] == "translate" && s["rail"]["active"] == "translate", format!("点模式栏的翻译:{}", s["view"]));
    r.check("W-01", s["titlebar"].get("mode").is_none(), format!("标题栏里没有切换:{}", s["titlebar"]));

    // ---------- W-03 翻译页保留、W-05 不记录 ----------
    let hist0 = history_words(&app);
    let nav0 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    r.ok("W-03", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-03", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    r.ok("W-03", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    let t = wait_tr(&app, 10, |t| t["result"] == format!("google:{LONG}"));
    r.check("W-03", t.is_ok(), format!("Google 的译文:{t:?}"));
    let reqs0 = tstate(&app)["requests"].clone();
    r.ok("W-03", key(&app, "ctrl-t"));
    // W-02 查词页保留
    let s = app.state().unwrap_or_default();
    let marker = app.eval("return window.__qy12 || null;").unwrap_or_default();
    r.check(
        "W-02",
        s["current"]["query"] == ready0 && s["current"]["word"] == "run" && marker == json!(42),
        format!("切回查词页没有重新加载:query {} 标记 {marker}", s["current"]["query"]),
    );
    r.ok("W-03", app.lookup("went").and_then(|q| app.wait_page(q)));
    r.ok("W-03", key(&app, "ctrl-t"));
    let t = tstate(&app);
    r.check(
        "W-03",
        t["text"] == LONG && t["active_tab"] == GOOGLE && t["results"].as_object().is_some_and(|o| o.len() == 2) && t["requests"] == reqs0,
        format!("回到翻译页:原文、选中的引擎、两个译文都在,没有新的请求:{t}"),
    );
    let hist1 = history_words(&app);
    let expect: Vec<String> = std::iter::once("went".to_string()).chain(hist0.iter().filter(|w| *w != "went").cloned()).collect();
    r.check("W-05", hist1 == expect, format!("查词历史只多了 went:{hist1:?}"));
    let nav1 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    r.check(
        "W-05",
        nav1["items"].as_array().map(|a| a.len()) == nav0["items"].as_array().map(|a| a.len() + 1),
        format!("后退前进只多了 went:{nav0} → {nav1}"),
    );

    // ---------- W-14 翻译页上的其他快捷键 ----------
    r.ok("W-14", key(&app, "ctrl-2"));
    let s = app.state().unwrap_or_default();
    r.check("W-14", s["view"] == "lookup" && s["sidebar"]["view"] == "history", format!("Ctrl+2:{} {}", s["view"], s["sidebar"]["view"]));
    r.ok("W-14", key(&app, "ctrl-t"));
    r.ok("W-14", key(&app, "ctrl-4"));
    r.check("W-14", view(&app) == "vocab", "Ctrl+4 → 生词本页");
    r.ok("W-14", app.action("set_view", json!({"view": "lookup"})));
    r.ok("W-14", app.action("set_view", json!({"view": "translate"})));
    r.ok("W-14", app.action("set_view", json!({"view": "vocab"})));
    // 返回箭头:回到进入之前的那一页(在生词本页按 Ctrl+T 也进入翻译页)
    r.ok("W-14", key(&app, "ctrl-t"));
    r.check("W-14", view(&app) == "translate", "生词本页里 Ctrl+T → 翻译页");
    let h0 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    let words0 = history_words(&app);
    r.ok("W-14", key(&app, "alt-left"));
    r.ok("W-14", key(&app, "ctrl-d"));
    let s = app.state().unwrap_or_default();
    r.check(
        "W-14",
        s["view"] == "translate" && s["history"] == h0 && history_words(&app) == words0,
        "Alt+← 和 Ctrl+D 在翻译页上没有作用",
    );
    r.ok("W-14", key(&app, "ctrl-k"));
    r.check("W-14", view(&app) == "lookup", "Ctrl+K → 查词页");

    // ---------- W-17 MCP 预览 ----------
    r.ok("W-17", key(&app, "ctrl-t"));
    let pv = app.post("/mcp_preview", json!({"word": "apple"}));
    if pv.is_err() {
        r.note("W-17", "调试接口没有 /mcp_preview;MCP 预览改由人工检查");
    } else {
        let s = app.state().unwrap_or_default();
        r.check("W-17", s["view"] == "lookup", format!("预览切到查词页:{}", s["view"]));
        r.ok("W-17", key(&app, "ctrl-t"));
        r.check("W-17", tstate(&app)["text"] == LONG, "翻译页的内容还在");
    }
    snap(&app, "switch-final");
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-04、W-04b、W-06 ~ W-10、W-12、W-13 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_translate_flow() {
    ui::require_dicts();
    let mut r = report("flow");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-flow");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));

    // ---------- W-07 没有引擎 ----------
    r.ok("W-07", app.action("set_view", json!({"view": "translate"})));
    r.ok("W-07", tr(&app, json!({"op": "set_text", "text": LONG})));
    let t = tstate(&app);
    r.check(
        "W-07",
        t["state"] == "no_engine" && t["can_translate"] == false && t["tabs"].as_array().is_some_and(|a| a.is_empty()),
        format!("没有引擎:{}", t["state"]),
    );
    shot(&app, &mut r, "W-18", "w07-no-engine.png");
    r.ok("W-07", key(&app, "ctrl-enter"));
    r.check("W-07", m.requests().is_empty(), "Ctrl+Enter 不发请求");
    set_keys(&app, &mut r);
    let t = tstate(&app);
    r.check("W-07", t["state"] == "idle" && t["text"] == LONG && t["tabs"].as_array().map(|a| a.len()) == Some(3), format!("填了密钥:{}", t["state"]));

    // ---------- W-04 翻译流程 ----------
    m.clear();
    r.ok("W-04", tr(&app, json!({"op": "submit"})));
    let t = wait_done(&app).unwrap_or_default();
    let reqs = m.requests();
    let az = reqs.iter().find(|x| x.service() == "azure");
    r.check(
        "W-04",
        t["state"] == "done"
            && t["result"] == format!("azure:{LONG}")
            && az.is_some_and(|x| x.q("to") == Some("zh-Hans") && x.q("from").is_none())
            && reqs.len() == 1,
        format!("Azure 翻译,to=zh-Hans,不带 from:{} {:?}", t["state"], az.map(|x| &x.query)),
    );
    let log = app.get("/online?since=0").ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    r.check("W-04", log.iter().any(|e| e["window"] == "main:translate"), "请求记录的来源是 main:translate");
    shot(&app, &mut r, "W-18", "w04-done.png");
    r.ok("W-04", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    let _ = wait_tr(&app, 10, |t| t["result"] == format!("google:{LONG}"));
    let g = m.count("google");
    r.ok("W-04", tr(&app, json!({"op": "tab", "key": AZURE})));
    let a = m.count("azure");
    r.check("W-04", g == 1 && a == 1 && tstate(&app)["result"] == format!("azure:{LONG}"), "点 Google 发一个请求;点回 Azure 不再发");
    r.ok("W-04", tr(&app, json!({"op": "copy"})));
    let s = app.state().unwrap_or_default();
    r.check("W-04", s["clipboard"]["last"] == format!("azure:{LONG}"), format!("复制译文:{}", s["clipboard"]));
    m.clear();
    let zh = "你好,世界。今天天气很好。";
    r.ok("W-04", tr(&app, json!({"op": "set_text", "text": zh})));
    let t = tstate(&app);
    r.check("W-04", t["hint"] == "中文 → 英文", format!("方向提示 {}", t["hint"]));
    r.ok("W-04", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    let az = m.requests().into_iter().find(|x| x.service() == "azure");
    r.check("W-04", az.as_ref().is_some_and(|x| x.q("to") == Some("en") && x.q("from").is_none()), "中文原文译成英文");

    // ---------- W-04b 语言选择 ----------
    let t = tstate(&app);
    r.check("W-04b", t["source"] == "auto" && t["target"] == "auto", "默认两边都是自动识别");
    r.ok("W-04b", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "source", "lang": "en"})));
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "target", "lang": "zh"})));
    m.clear();
    r.ok("W-04b", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    let az = m.requests().into_iter().find(|x| x.service() == "azure");
    r.check("W-04b", az.as_ref().is_some_and(|x| x.q("from") == Some("en") && x.q("to") == Some("zh-Hans")), "from=en&to=zh-Hans");
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "target", "lang": "en"})));
    let t = tstate(&app);
    r.check("W-04b", t["source"] == "auto" && t["target"] == "en" && t["stale"] == "lang", format!("选成相同:原文回到自动识别,语言已修改:{} {} {}", t["source"], t["target"], t["stale"]));
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "target", "lang": "auto"})));
    m.clear();
    r.ok("W-04b", tr(&app, json!({"op": "set_text", "text": "Tokyo 东京 is the capital of Japan"})));
    r.ok("W-04b", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    let az = m.requests().into_iter().find(|x| x.service() == "azure");
    // 第二轮:打分识别,夹着汉字的英文句子仍按英文译成中文
    r.check("W-04b", az.as_ref().is_some_and(|x| x.q("to") == Some("zh-Hans")), "Tokyo 东京 is the capital of Japan → 译成中文");
    let t = tstate(&app);
    r.check("W-04b", t["hint"] == "英文 → 中文" && t["detect"] == json!({"zh": 20, "en": 90}), format!("提示 {} 分数 {}", t["hint"], t["detect"]));
    for (text, to) in [(MINE, "zh-Hans"), ("我昨天用 Visual Studio Code 写了一个 Rust 程序", "en")] {
        m.clear();
        r.ok("W-04b", tr(&app, json!({"op": "set_text", "text": text})));
        r.ok("W-04b", tr(&app, json!({"op": "submit"})));
        let _ = wait_done(&app);
        let az = m.requests().into_iter().find(|x| x.service() == "azure");
        r.check("W-04b", az.as_ref().is_some_and(|x| x.q("to") == Some(to)), format!("{text} → to={to}"));
    }
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "source", "lang": "zh"})));
    r.ok("W-04b", key(&app, "ctrl-t"));
    r.ok("W-04b", key(&app, "ctrl-t"));
    r.check("W-04b", tstate(&app)["source"] == "zh", "切页后选择不变");
    r.ok("W-04b", tr(&app, json!({"op": "lang", "side": "source", "lang": "auto"})));

    // ---------- W-08 字数 ----------
    let five = "a".repeat(5000);
    r.ok("W-08", tr(&app, json!({"op": "set_text", "text": five})));
    let t = tstate(&app);
    r.check("W-08", t["can_translate"] == true && t["over_limit"] == false, "5000 字可以翻译");
    let over = "a".repeat(5001);
    r.ok("W-08", tr(&app, json!({"op": "set_text", "text": over})));
    let t = tstate(&app);
    r.check(
        "W-08",
        t["can_translate"] == false && t["over_limit"] == true && t["button_enabled"] == false
            && t["button_note"] == "超过 5000 字,请分段翻译" && t["count_text"] == "5001 / 5000",
        format!("5001 字不能翻译:{} {}", t["button_note"], t["count_text"]),
    );
    shot(&app, &mut r, "W-18", "w08-over-limit.png");
    let n = m.requests().len();
    r.ok("W-08", key(&app, "ctrl-enter"));
    r.check("W-08", m.requests().len() == n, "超过字数时 Ctrl+Enter 不发请求");
    r.ok("W-08", tr(&app, json!({"op": "set_text", "text": "  \n  "})));
    let t = tstate(&app);
    r.check("W-08", t["can_translate"] == false && t["button_note"] == "", "只有空白时按钮不可用,没有提示文字");

    // ---------- W-09 按键 ----------
    r.ok("W-09", tr(&app, json!({"op": "clear"})));
    r.ok("W-09", tr(&app, json!({"op": "set_text", "text": "第一段"})));
    let n = m.requests().len();
    r.ok("W-09", key(&app, "enter"));
    let t = tstate(&app);
    r.check("W-09", t["text"].as_str().is_some_and(|s| s.contains('\n')) && m.requests().len() == n, format!("回车换行、不发请求:{:?}", t["text"]));
    r.ok("W-09", tr(&app, json!({"op": "set_text", "text": "第一段\n\n第二段"})));
    m.clear();
    r.ok("W-09", key(&app, "ctrl-enter"));
    let _ = wait_done(&app);
    let body = m.requests().into_iter().find(|x| x.service() == "azure").map(|x| x.body).unwrap_or_default();
    let sent: Value = serde_json::from_str(&body).unwrap_or_default();
    r.check("W-09", sent[0]["Text"] == "第一段\n\n第二段", format!("Ctrl+Enter 翻译,换行保留:{body}"));
    let t = tstate(&app);
    r.check("W-09", !t["text"].as_str().unwrap_or("").ends_with('\n') || t["text"] == "第一段\n\n第二段", "Ctrl+Enter 没有插入换行");

    // ---------- W-10 原文已修改 ----------
    r.ok("W-10", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-10", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    r.ok("W-10", tr(&app, json!({"op": "set_text", "text": format!("{LONG} again")})));
    let t = tstate(&app);
    r.check("W-10", t["stale"] == "text" && t["state"] == "done", "原文已修改,译文仍显示");
    m.clear();
    r.ok("W-10", tr(&app, json!({"op": "tab", "key": DEEPL})));
    let _ = wait_done(&app);
    let dl = m.requests().into_iter().find(|x| x.service() == "deepl").map(|x| x.body).unwrap_or_default();
    r.check("W-10", dl.contains(LONG) && !dl.contains("again"), "点 DeepL 翻的是修改前的原文");
    r.ok("W-10", key(&app, "ctrl-enter"));
    let _ = wait_done(&app);
    r.check("W-10", tstate(&app)["stale"].is_null(), "重新翻译后不再提示");

    // ---------- W-06 出错 ----------
    r.ok("W-06", tr(&app, json!({"op": "tab", "key": AZURE})));
    for (k, needle, button) in [
        ("bad-azure-key", "的密钥无效,请检查后重新填写", Some("settings")),
        ("quota-azure-key", "的额度已用完。可以在上方换一个引擎", None),
        ("down-azure-key", "服务器返回 503", Some("retry")),
        ("junk-azure-key", "返回的内容无法识别", None),
    ] {
        let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": k}}));
        r.ok("W-06", tr(&app, json!({"op": "set_text", "text": format!("{LONG} {k}")})));
        r.ok("W-06", tr(&app, json!({"op": "submit"})));
        let t = wait_done(&app).unwrap_or_default();
        r.check(
            "W-06",
            t["state"] == "failed" && t["message"].as_str().is_some_and(|m| m.contains(needle)) && t["button"].as_str() == button,
            format!("{k}:{} {:?}", t["message"], t["button"]),
        );
        shot(&app, &mut r, "W-06", &format!("w06-{k}.png"));
    }
    let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "bad-azure-key"}}));
    r.ok("W-06", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    r.ok("W-06", tr(&app, json!({"op": "open_settings"})));
    r.check("W-06", view(&app) == "settings/translate", "去设置 → 设置 · 翻译引擎");
    let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}}));
    // 返回箭头 = 回到 main_mode
    let s = app.state().unwrap_or_default();
    r.check("W-06", s["main_mode"] == "translate", "返回时回到翻译页");
    r.ok("W-06", app.action("set_view", json!({"view": "translate"})));
    r.check("W-06", tstate(&app)["text"].as_str().is_some_and(|t| t.starts_with(LONG)), "内容还在");

    // ---------- W-12 引擎变了 ----------
    r.ok("W-12", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-12", tr(&app, json!({"op": "tab", "key": AZURE})));
    r.ok("W-12", tr(&app, json!({"op": "submit"})));
    let _ = wait_done(&app);
    let n = m.requests().len();
    r.ok("W-12", app.action("translator_set", json!({"id": "azure", "enabled": false})));
    let t = tstate(&app);
    r.check(
        "W-12",
        t["active_tab"] == GOOGLE && t["state"] == "idle" && t["results"].as_object().is_some_and(|o| o.is_empty()) && m.requests().len() == n,
        format!("停用 Azure:选中 Google、结果清空、不自动翻译:{} {}", t["active_tab"], t["state"]),
    );
    r.ok("W-12", app.action("translator_set", json!({"id": "azure", "enabled": true})));

    // ---------- W-13 慢的回复 ----------
    m.set_service("google", Rule::delay(3000));
    r.ok("W-13", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    r.ok("W-13", tr(&app, json!({"op": "set_text", "text": "slow one"})));
    let g_before = m.count("google");
    r.ok("W-13", tr(&app, json!({"op": "submit"})));
    let t = tstate(&app);
    let loading = t["tabs"].as_array().and_then(|a| a.iter().find(|x| x["key"] == GOOGLE)).map(|x| x["loading"].clone());
    r.check("W-13", t["state"] == "loading" && loading == Some(json!(true)), format!("正在翻译:{} {loading:?}", t["state"]));
    r.check("W-13", t["button_loading"] == true && t["button_enabled"] == false, "按钮加载中");
    // 先等第一个请求到达假服务器再记数:"加载中"的状态比请求到达早,
    // 否则这个请求会被算成 Ctrl+Enter 发的(第 14 阶段回归时偶发)
    let t0 = Instant::now();
    while m.count("google") == g_before && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let g0 = m.count("google");
    r.ok("W-13", key(&app, "ctrl-enter"));
    std::thread::sleep(Duration::from_millis(300));
    r.check("W-13", m.count("google") == g0, "加载中按 Ctrl+Enter 不发新请求");
    shot(&app, &mut r, "W-18", "w13-loading.png");
    r.ok("W-13", key(&app, "ctrl-t"));
    r.ok("W-13", key(&app, "ctrl-t"));
    let t = wait_tr(&app, 8, |t| t["state"] == "done");
    r.check(
        "W-13",
        t.as_ref().is_ok_and(|t| t["result"] == "google:slow one" && t["button_loading"] == false),
        "切走再切回,结果照常显示,按钮恢复",
    );
    r.ok("W-13", tr(&app, json!({"op": "set_text", "text": "first"})));
    r.ok("W-13", tr(&app, json!({"op": "submit"})));
    r.ok("W-13", tr(&app, json!({"op": "set_text", "text": "second"})));
    r.ok("W-13", tr(&app, json!({"op": "submit"})));
    std::thread::sleep(Duration::from_secs(7));
    let t = tstate(&app);
    r.check("W-13", t["result"] == "google:second", format!("先提交的结果丢弃:{}", t["result"]));
    m.reset_rules();

    g02(&app, &m, &mut r);
    snap(&app, "flow-final");
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-11、W-05b ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_go_translate() {
    ui::require_dicts();
    let mut r = report("go-translate");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-go");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    let phrase = "the quick brown fox jumps";
    r.ok("W-11", app.lookup(phrase).and_then(|q| app.wait_page(q)));
    let page = app.eval("return {translate: !!document.querySelector('[data-translate]'), sugg: document.querySelectorAll('[data-word]').length, text: document.body.innerText};").unwrap_or_default();
    r.check("W-11", page["translate"] == true && page["sugg"] == 0, format!("没有找到页有去翻译、没有拼写建议:{page}"));
    let h0 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    let q0 = app.state().map(|s| s["current"]["query"].clone()).unwrap_or_default();
    m.clear();
    r.ok("W-11", app.eval("document.querySelector('[data-translate]').click(); return true;"));
    let s = app.wait_state(Duration::from_secs(5), |s| s["view"] == "translate");
    r.check("W-11", s.is_ok(), "点去翻译 → 翻译页");
    let t = wait_done(&app).unwrap_or_default();
    r.check("W-11", t["text"] == phrase && m.count("azure") == 1, format!("输入框是这段文字,立即翻译:{}", t["text"]));
    let s = app.state().unwrap_or_default();
    r.check("W-11", s["current"]["query"] == q0, "查词页仍是这次的没有找到页");
    r.check("W-05b", s["history"] == h0, "去翻译不进后退 / 前进");
    r.ok("W-11", key(&app, "ctrl-t"));
    r.ok("W-11", app.lookup("apple pie zzz").and_then(|q| app.wait_page(q)));
    let has = app.eval("return !!document.querySelector('[data-translate]');").unwrap_or_default();
    r.check("W-11", has == false, "三个词以内查不到时没有去翻译");
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-15 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_shortcut() {
    ui::require_dicts();
    let mut r = report("shortcut");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-shortcut");
    let app = launch(&tmp, &dicts);
    r.ok("W-15", app.action("shortcut_set", json!({"action": "toggle_translate", "slot": 0, "keys": "ctrl-shift-t"})));
    r.ok("W-15", key(&app, "ctrl-t"));
    r.check("W-15", view(&app) == "lookup", "Ctrl+T 不再有作用");
    r.ok("W-15", key(&app, "ctrl-shift-t"));
    r.check("W-15", view(&app) == "translate", "Ctrl+Shift+T 切换");
    let text = std::fs::read_to_string(tmp.path().join("config").join("settings.toml")).unwrap_or_default();
    r.check("W-15", text.contains("toggle_translate = [\"ctrl-shift-t\"]"), "写进设置文件");
    let e = app.action("shortcut_set", json!({"action": "toggle_translate", "slot": 0, "keys": "ctrl-1"}));
    r.check("W-15", e.as_ref().is_err_and(|e| e.contains("409") || e.contains("show_candidates")), format!("Ctrl+1 冲突:{e:?}"));
    let _ = app.quit(tmp.path());
    // 重启后仍是 Ctrl+Shift+T
    let app = App::launch(tmp.path());
    let s = app.state().unwrap_or_default();
    let tt = s["shortcuts"].to_string();
    r.check("W-15", tt.contains("ctrl-shift-t") || tt.contains("Ctrl+Shift+T"), "重启后仍是 Ctrl+Shift+T");
    let _ = app.quit(tmp.path());

    // A-11 的设置文件:toggle_star 用了 Ctrl+T
    let tmp2 = Tmp::new("stage12-shortcut-old");
    let app = launch_with(&tmp2, &dicts, "\n[shortcuts]\ntoggle_star = [\"ctrl-t\"]\n");
    r.ok("W-15", key(&app, "ctrl-t"));
    let s = app.state().unwrap_or_default();
    r.check("W-15", s["view"] == "lookup" && !s["status"].as_str().unwrap_or("").contains("快捷键设置有误"), format!("Ctrl+T 仍是星标,不提示有误:{}", s["status"]));
    let _ = app.quit(tmp2.path());
    r.finish();
}

// ---------------- W-19 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_select_lookup() {
    ui::require_dicts();
    let mut r = report("select-lookup");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-select");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("W-19", app.action("set_view", json!({"view": "translate"})));
    r.ok("W-19", tr(&app, json!({"op": "set_text", "text": LONG})));
    // "The quick" 里的 quick:第 4 ~ 9 个字符
    r.ok("W-19", tr(&app, json!({"op": "select", "box": "input", "start": 4, "end": 9})));
    // 文字刚换过时按钮在下一帧出现
    let t = wait_tr(&app, 5, |t| t["lookup_button"]["word"] == "quick").unwrap_or_else(|_| tstate(&app));
    r.check("W-19", t["lookup_button"]["word"] == "quick", format!("原文框选中 quick → 查询按钮:{}", t["lookup_button"]));
    shot(&app, &mut r, "W-19", "w19-lookup-button.png");
    let hist0 = history_words(&app);
    let before: Vec<u64> = app.state().map(|s| s["popups"].as_array().map(|a| a.iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default()).unwrap_or_default();
    r.ok("W-19", tr(&app, json!({"op": "lookup"})));
    let s = app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && !before.contains(&p["id"].as_u64().unwrap_or(0))))
    });
    let p = s.as_ref().ok().and_then(|s| s["popups"].as_array()?.iter().find(|p| !before.contains(&p["id"].as_u64().unwrap_or(0))).cloned()).unwrap_or_default();
    r.check("W-19", p["word"] == "quick" && p["origin"] == "translate", format!("取词框:{} {}", p["word"], p["origin"]));
    let s = app.state().unwrap_or_default();
    r.check("W-19", s["view"] == "translate" && s["translate"]["text"] == LONG, "主窗口仍是翻译页,内容不变");
    let start = Instant::now();
    let mut hist1 = history_words(&app);
    while hist1.first().map(String::as_str) != Some("quick") && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(200));
        hist1 = history_words(&app);
    }
    r.check("W-19", hist1.first().map(String::as_str) == Some("quick") && hist1.len() >= hist0.len(), format!("查词历史最前面是 quick:{hist1:?}"));
    // 译文框:中文原文,假服务器回英文译文
    r.ok("W-19", tr(&app, json!({"op": "set_text", "text": "你好世界"})));
    r.ok("W-19", tr(&app, json!({"op": "submit"})));
    // 等这次的译文出来(翻译页之前就是"完成"状态,只等 done 会抢在新译文之前)
    let _ = wait_tr(&app, 10, |t| t["result"].as_str().is_some_and(|r| r.contains("你好世界")));
    // 译文是 "azure:你好世界":选中 azure。译文框的文字在下一帧才换,选区失败就稍等再试
    let start = Instant::now();
    let mut sel = tr(&app, json!({"op": "select", "box": "result", "start": 0, "end": 5}));
    while sel.is_err() && start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(100));
        sel = tr(&app, json!({"op": "select", "box": "result", "start": 0, "end": 5}));
    }
    r.ok("W-19", sel);
    let t = tstate(&app);
    r.check("W-19", t["lookup_button"]["word"] == "azure" && t["lookup_button"]["box"] == "result", format!("译文框选中英文词:{}", t["lookup_button"]));
    // 不能查的
    r.ok("W-19", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-19", tr(&app, json!({"op": "select", "box": "input", "start": 4, "end": 25})));
    r.check("W-19", tstate(&app)["lookup_button"].is_null(), "选中四个词没有按钮");
    r.ok("W-19", tr(&app, json!({"op": "set_text", "text": "中文 一段"})));
    r.ok("W-19", tr(&app, json!({"op": "select", "box": "input", "start": 0, "end": 2})));
    r.check("W-19", tstate(&app)["lookup_button"].is_null(), "选中中文没有按钮");
    r.ok("W-19", tr(&app, json!({"op": "set_text", "text": LONG})));
    r.ok("W-19", tr(&app, json!({"op": "select", "box": "input", "start": 4, "end": 9})));
    r.ok("W-19", app.action("type", json!({"text": "x"})));
    r.check("W-19", tstate(&app)["lookup_button"].is_null(), "打字后按钮消失");
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-18 截图 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_screens() {
    ui::require_dicts();
    let mut r = report("screens");
    // 移动窗口用物理像素:本进程要按 DPI 感知运行,否则系统会再缩放一次(同 stage4_ui)
    platform::screen::set_dpi_aware();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-screens");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    for n in [1u8, 5, 9, 13, 17, 4, 10] {
        r.ok("W-18", app.action("set_theme", json!({"preset": n})));
        r.ok("W-18", app.action("set_view", json!({"view": "lookup"})));
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-lookup.png"));
        r.ok("W-18", app.action("set_view", json!({"view": "translate"})));
        r.ok("W-18", tr(&app, json!({"op": "clear"})));
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-idle.png"));
        r.ok("W-18", tr(&app, json!({"op": "set_text", "text": LONG})));
        r.ok("W-18", tr(&app, json!({"op": "submit"})));
        let _ = wait_done(&app);
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-done.png"));
        // 正在翻译(按钮加载中)
        m.set_service("azure", Rule::delay(2500));
        r.ok("W-18", tr(&app, json!({"op": "tab", "key": AZURE})));
        r.ok("W-18", tr(&app, json!({"op": "set_text", "text": format!("slow {n}")})));
        r.ok("W-18", tr(&app, json!({"op": "submit"})));
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-loading.png"));
        let _ = wait_done(&app);
        m.reset_rules();
        // 出错
        let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "bad-azure-key"}}));
        r.ok("W-18", tr(&app, json!({"op": "set_text", "text": format!("bad {n}")})));
        r.ok("W-18", tr(&app, json!({"op": "submit"})));
        let _ = wait_done(&app);
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-failed.png"));
        let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}}));
        // 超过字数
        r.ok("W-18", tr(&app, json!({"op": "set_text", "text": "a".repeat(5001)})));
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-over.png"));
        // 没有引擎
        for id in ["azure", "google", "deepl"] {
            let _ = app.action("translator_set", json!({"id": id, "enabled": false}));
        }
        r.ok("W-18", tr(&app, json!({"op": "set_text", "text": LONG})));
        shot(&app, &mut r, "W-18", &format!("theme{n:02}-no-engine.png"));
        set_keys(&app, &mut r);
    }
    // 09:最小窗口 800 × 520、铺满工作区(代替最大化)
    r.ok("W-18", app.action("set_theme", json!({"preset": 9})));
    let s = app.state().unwrap_or_default();
    let hwnd = s["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
    let scale = s["window"]["scale"].as_f64().unwrap_or(1.) as f32;
    let old = platform::screen::window_rect(hwnd);
    let work = platform::screen::monitors().first().map(|m| m.work);
    if let (Some(old), Some(work)) = (old, work) {
        for (name, w, h) in [("min", (800. * scale) as i32, (520. * scale) as i32), ("max", work.right - work.left, work.bottom - work.top)] {
            platform::screen::move_window(hwnd, work.left, work.top, w, h);
            std::thread::sleep(Duration::from_millis(500));
            r.ok("W-18", app.action("set_view", json!({"view": "lookup"})));
            shot(&app, &mut r, "W-18", &format!("theme09-{name}-lookup.png"));
            r.ok("W-18", app.action("set_view", json!({"view": "translate"})));
            r.ok("W-18", tr(&app, json!({"op": "set_text", "text": LONG})));
            r.ok("W-18", tr(&app, json!({"op": "submit"})));
            let _ = wait_done(&app);
            shot(&app, &mut r, "W-18", &format!("theme09-{name}-translate.png"));
        }
        platform::screen::move_window(hwnd, old.left, old.top, old.right - old.left, old.bottom - old.top);
    } else {
        r.fail("W-18", "拿不到窗口位置,没截最小和铺满的图");
    }
    snap(&app, "screens-final");
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- T-01 ~ T-04、G-02、G-03 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_perf() {
    ui::require_dicts();
    let mut r = report("perf");
    let dirs0 = user_dirs();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-perf");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.lookup("apple").and_then(|q| app.wait_page(q)));
    let q0 = app.state().map(|s| s["current"]["query"].clone()).unwrap_or_default();

    // ---------- 对照:沙盒里画一帧本身要多久(软件渲染)----------
    // 侧栏切换(第 9 阶段 T-06)是同样的量法:状态改变到下一帧画完
    let mut base = Vec::new();
    for i in 0..20 {
        let before = app.state().map(|s| s["timings"]["sidebar"]["switch_ms"].clone()).unwrap_or_default();
        let _ = key(&app, if i % 2 == 0 { "ctrl-2" } else { "ctrl-1" });
        if let Ok(s) = app.wait_state(Duration::from_secs(3), |s| s["timings"]["sidebar"]["switch_ms"] != before)
            && let Some(x) = s["timings"]["sidebar"]["switch_ms"].as_f64()
        {
            base.push(x);
        }
    }
    let base_switch = median(base.clone());
    r.note("T-01", format!("对照:{} 次侧栏切换的中位数 {base_switch:?} 毫秒", base.len()));

    // ---------- T-01 切换到下一帧画完(20 次)----------
    let mut ms = Vec::new();
    for _ in 0..20 {
        let before = tstate(&app)["timing"]["switch_ms"].clone();
        r.ok("T-01", key(&app, "ctrl-t"));
        // 下一帧画完才有新值;两次的值恰好相同的概率可以不计
        if let Ok(t) = wait_tr(&app, 3, |t| t["timing"]["switch_ms"] != before && !t["timing"]["switch_ms"].is_null())
            && let Some(x) = t["timing"]["switch_ms"].as_f64()
        {
            ms.push(x);
        }
    }
    let n = ms.len();
    let med = median(ms.clone());
    let max = ms.iter().cloned().fold(0., f64::max);
    // 沙盒是软件渲染,一帧本身就超过 16 毫秒:这里只记数字,阈值由用户按发布构建的实测确认
    r.check("T-01", n == 20, format!("{n} 次切换的中位数 {med:?} 毫秒,最长 {max:.2} 毫秒(估计阈值 ≤ 16,见报告)"));

    // ---------- T-03 切回查词页时词条区重新加载的次数 ----------
    let s = app.state().unwrap_or_default();
    r.check("T-03", s["view"] == "lookup" && s["current"]["query"] == q0, format!("20 次切换后查询编号仍是 {q0}(没有重新加载)"));

    // ---------- T-04 内存:空翻译页 → 5000 字原文 + 全部引擎的译文 ----------
    r.ok("T-04", key(&app, "ctrl-t"));
    std::thread::sleep(Duration::from_secs(2));

    // ---------- T-02 对照:短文字时打一个字 ----------
    let type_n = |app: &App, r: &mut Report| -> Vec<f64> {
        let mut ms = Vec::new();
        for _ in 0..20 {
            let before = tstate(app)["timing"]["type_ms"].clone();
            r.ok("T-02", app.action("type", json!({"text": "a"})));
            if let Ok(t) = wait_tr(app, 3, |t| t["timing"]["type_ms"] != before && !t["timing"]["type_ms"].is_null())
                && let Some(x) = t["timing"]["type_ms"].as_f64()
            {
                ms.push(x);
            }
        }
        ms
    };
    r.ok("T-02", tr(&app, json!({"op": "set_text", "text": "hello"})));
    let short = type_n(&app, &mut r);
    r.note("T-02", format!("对照:原文只有几个字时打字 {} 次的中位数 {:?} 毫秒", short.len(), median(short.clone())));

    // ---------- T-02 5000 字时打一个字(20 次)----------
    let big: String = "word ".repeat(1000);
    let big = big[..4999].to_string();
    r.ok("T-02", tr(&app, json!({"op": "set_text", "text": big})));
    let ms = type_n(&app, &mut r);
    let n = ms.len();
    let med = median(ms.clone());
    let max = ms.iter().cloned().fold(0., f64::max);
    r.check("T-02", n >= 18, format!("{n} 次打字的中位数 {med:?} 毫秒,最长 {max:.2} 毫秒(估计阈值 ≤ 16,见报告)"));

    // 专用字节:取三次读数的中位数
    let mem = |app: &App| {
        let v: Vec<f64> = (0..3)
            .filter_map(|_| {
                std::thread::sleep(Duration::from_millis(500));
                app.state().ok().and_then(|s| s["memory"]["private_bytes"].as_u64()).map(|b| b as f64 / 1048576.)
            })
            .collect();
        median(v)
    };
    // 5000 字原文,提交后把每个引擎都点一遍
    let fill = |app: &App, r: &mut Report, text: String| -> (usize, Value) {
        r.ok("T-04", tr(app, json!({"op": "set_text", "text": text})));
        r.ok("T-04", tr(app, json!({"op": "submit"})));
        let _ = wait_done(app);
        let keys: Vec<u64> = tstate(app)["tabs"].as_array().map(|a| a.iter().filter_map(|t| t["key"].as_u64()).collect()).unwrap_or_default();
        for k in &keys {
            r.ok("T-04", tr(app, json!({"op": "tab", "key": k})));
            let _ = wait_done(app);
        }
        (keys.len(), tstate(app)["results"].clone())
    };
    // 先整套做一遍再清空,让字形、排版这些一次性的缓存先建好;之后量的是内容本身占的
    let _ = fill(&app, &mut r, "warm ".repeat(1000));
    r.ok("T-04", tr(&app, json!({"op": "clear"})));
    std::thread::sleep(Duration::from_secs(2));
    let m0 = mem(&app);
    let (n, results) = fill(&app, &mut r, "word ".repeat(1000));
    std::thread::sleep(Duration::from_secs(2));
    let m1 = mem(&app);
    let diff = m0.zip(m1).map(|(a, b)| b - a);
    r.check(
        "T-04",
        diff.is_some_and(|d| d <= 5.),
        format!("预热并清空后 {m0:.1?} MB;{n} 个引擎的译文({results})后 {m1:.1?} MB,多了 {diff:.2?} MB(阈值 ≤ 5)"),
    );

    g02(&app, &m, &mut r);
    let _ = app.quit(tmp.path());
    let dirs1 = user_dirs();
    r.check("G-03", dirs0 == dirs1, format!("%APPDATA%、%LOCALAPPDATA% 下的 QingYuDict 前后一致({} 项)", dirs1.len()));
    r.finish();
}

// ---------------- W-20 排版、W-21 取词框的方向 ----------------

/// 状态里的位置 `{x, y, w, h}`
fn rect(v: &Value) -> Option<(f64, f64, f64, f64)> {
    Some((v["x"].as_f64()?, v["y"].as_f64()?, v["w"].as_f64()?, v["h"].as_f64()?))
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage12_layout() {
    ui::require_dicts();
    let mut r = report("layout");
    // 移动窗口用物理像素:本进程要按 DPI 感知运行,否则系统会再缩放一次(同 stage4_ui)
    platform::screen::set_dpi_aware();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage12-layout");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);

    // ---------- W-20 模式栏(第 16 阶段起四项:查词、翻译、分析、阅读) ----------
    for page in ["lookup", "translate", "analyze", "reading"] {
        r.ok("W-20", app.action("set_view", json!({"view": page})));
        let _ = app.action("tab_strip", json!({"op": "frame"}));
        std::thread::sleep(Duration::from_millis(300));
        let s = app.state().unwrap_or_default();
        let items: Vec<_> = s["rail"]["items"].as_array().cloned().unwrap_or_default().iter().map(|i| rect(&i["bounds"])).collect();
        let ok = s["rail"]["visible"] == true
            && items.len() == 4
            && items.iter().all(|b| b.is_some_and(|(_, _, w, h)| (w - 48.).abs() < 1. && (h - 52.).abs() < 1.))
            // 第一项顶边离标题栏底 8:标题栏实际约 32.7 高(组件库的 TitleBar),加风格的分隔线 0 ~ 2
            && items[0].is_some_and(|(_, y, _, _)| (38. ..=46.).contains(&y))
            && items.windows(2).all(|w| w[0].zip(w[1]).is_some_and(|(a, b)| b.1 > a.1 + a.3));
        r.check("W-20", ok, format!("{page}:模式栏 {:?}", items));
    }
    for page in ["vocab", "settings/dicts"] {
        r.ok("W-20", app.action("set_view", json!({"view": page})));
        let s = app.state().unwrap_or_default();
        r.check("W-20", s["rail"]["visible"] == false, format!("{page}:没有模式栏"));
    }

    // ---------- W-20 翻译页 ----------
    r.ok("W-20", app.action("set_view", json!({"view": "translate"})));
    r.ok("W-20", tr(&app, json!({"op": "set_text", "text": LONG})));
    std::thread::sleep(Duration::from_millis(300));
    let t = tstate(&app);
    let (lang, input, submit, clear) = (rect(&t["lang_row_bounds"]), rect(&t["input_bounds"]), rect(&t["submit_bounds"]), rect(&t["clear_bounds"]));
    let ok = match (lang, input, submit, clear) {
        (Some(l), Some(i), Some(b), Some(c)) => {
            l.1 + l.3 <= i.1 + 1.
                && b.3 >= 36. - 0.5
                && b.2 >= 120. - 0.5
                && ((b.0 + b.2 / 2.) - (i.0 + i.2 / 2.)).abs() <= 1.
                && ((b.1 - (i.1 + i.3)) - 8.).abs() <= 1.
                && (i.0 + i.2) - (c.0 + c.2) <= 12.
                && (i.0 + i.2) - (c.0 + c.2) >= -1.
        }
        _ => false,
    };
    r.check("W-20", ok, format!("语言行 {lang:?} 输入框 {input:?} 翻译按钮 {submit:?} 清空 {clear:?}"));
    // 打 10 行:输入框变高,按钮跟着下移
    r.ok("W-20", tr(&app, json!({"op": "set_text", "text": "line\n".repeat(10)})));
    std::thread::sleep(Duration::from_millis(300));
    let t = tstate(&app);
    let (input2, submit2) = (rect(&t["input_bounds"]), rect(&t["submit_bounds"]));
    r.check(
        "W-20",
        input.zip(input2).is_some_and(|(a, b)| b.3 > a.3) && submit.zip(submit2).is_some_and(|(a, b)| b.1 > a.1),
        format!("10 行:输入框 {input2:?} 按钮 {submit2:?}"),
    );
    // 窗口大小变了,按钮仍在输入框正中
    let s = app.state().unwrap_or_default();
    let hwnd = s["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
    let scale = s["window"]["scale"].as_f64().unwrap_or(1.) as f32;
    let old = platform::screen::window_rect(hwnd);
    let work = platform::screen::monitors().first().map(|m| m.work);
    if let (Some(old), Some(work)) = (old, work) {
        for (name, w, h) in [("800 × 520", (800. * scale) as i32, (520. * scale) as i32), ("铺满", work.right - work.left, work.bottom - work.top)] {
            platform::screen::move_window(hwnd, work.left, work.top, w, h);
            std::thread::sleep(Duration::from_millis(600));
            let t = tstate(&app);
            let (i, b, c) = (rect(&t["input_bounds"]), rect(&t["submit_bounds"]), rect(&t["clear_bounds"]));
            let ok = i.zip(b).is_some_and(|(i, b)| ((b.0 + b.2 / 2.) - (i.0 + i.2 / 2.)).abs() <= 1.)
                && i.zip(c).is_some_and(|(i, c)| (i.0 + i.2) - (c.0 + c.2) <= 12. && (i.0 + i.2) - (c.0 + c.2) >= -1.);
            r.check("W-20", ok, format!("{name}:按钮 {b:?} 清空 {c:?} 输入框 {i:?}"));
        }
        platform::screen::move_window(hwnd, old.left, old.top, old.right - old.left, old.bottom - old.top);
    } else {
        r.fail("W-20", "拿不到窗口位置");
    }

    // ---------- W-21 取词框的翻译方向 ----------
    for (text, to) in [
        (MINE, "zh-Hans"),
        ("我们用 React Native、TypeScript 和 GraphQL 构建了 cross-platform 的 mobile app。", "en"),
    ] {
        m.clear();
        r.ok("W-21", app.action("popup", json!({"text": text})));
        let start = Instant::now();
        let mut az = None;
        while az.is_none() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(200));
            az = m.requests().into_iter().find(|x| x.service() == "azure");
        }
        r.check("W-21", az.as_ref().is_some_and(|x| x.q("to") == Some(to)), format!("取词框:{text} → to={:?}", az.as_ref().and_then(|x| x.q("to").map(str::to_string))));
    }

    snap(&app, "layout-final");
    let _ = app.quit(tmp.path());
    r.finish();
}
