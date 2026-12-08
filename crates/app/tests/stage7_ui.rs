//! 第 7 阶段(online)的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、**不联网**。
//!
//!   cargo test -p app --test stage7_ui -- --ignored --test-threads=1
//!   cargo test --release -p app --test stage7_ui -- --ignored --test-threads=1 stage7_perf
//!
//! Bing 和四家翻译引擎都由本进程里的假服务器回答(`crates/online/tests/mock`),
//! 程序启动后立即用 `options.online` 把地址换成假服务器、禁止发往其他主机。
//! 报告、状态快照、请求记录写到 `target/qy-itest/stage7/`。验收标准见 `docs/验收/第7阶段-online.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use platform::{clipboard, probe, screen};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage7";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";
const BING: u64 = 1000;
const TR: u64 = 2000;
/// 假密钥:W-21 检查它们没有出现在任何地方
const KEYS: &[&str] = &[
    "ok-azure-key", "ok-google-key", "ok-app-secret", "ok-deepl-key", "ok-free-key:fx", "bad-azure-key", "quota-azure-key",
    "down-azure-key", "slow-azure-key", "junk-azure-key",
];
const SENTENCE: &str = "the quick brown fox";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 7 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

// ---------------- 启动和设置 ----------------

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

/// 把各家的地址换成假服务器;`timeout_ms` 为 `None` 时用默认的 8 秒。也清空了在线缓存。
fn use_mock(app: &App, m: &Mock, timeout_ms: Option<u64>) -> Result<Value, String> {
    let e = m.endpoints();
    let endpoints = json!({
        "bing": e.bing, "azure": e.azure, "google": e.google, "youdao": e.youdao, "deepl": e.deepl, "deepl_free": e.deepl_free,
        "openai": e.openai, "anthropic": e.anthropic, "deepseek": e.deepseek, "gemini": e.gemini,
    });
    app.post("/options", json!({"online": {"endpoints": endpoints, "block_external": true, "timeout_ms": timeout_ms}}))
}

fn online_idle(app: &App) -> Result<Value, String> {
    app.post("/wait", json!({"until": "online_idle", "timeout_ms": 20000}))
}

fn online_log(app: &App) -> Vec<Value> {
    app.get("/online?since=0").ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default()
}

fn bing_slot(s: &Value) -> u64 {
    s["dicts"].as_array().and_then(|a| a.iter().find(|d| d["kind"] == "online")).and_then(|d| d["slot"].as_u64()).unwrap_or(0)
}

fn local_keys(s: &Value) -> Vec<u64> {
    s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()).unwrap_or_default()
}

fn tabs(v: &Value) -> Vec<(u64, bool)> {
    v["tabs"].as_array().map(|a| a.iter().map(|t| (t["key"].as_u64().unwrap_or(0), t["loading"] == true)).collect()).unwrap_or_default()
}

fn main_tabs(app: &App) -> Vec<(u64, bool)> {
    app.state().map(|s| tabs(&s["current"])).unwrap_or_default()
}

/// 发起查询,不等在线结果;返回查询编号
fn start_lookup(app: &App, word: &str) -> Result<u64, String> {
    let r = app.action("lookup", json!({"word": word}))?;
    r["query"].as_u64().ok_or_else(|| format!("lookup {word} 没有开始新的查询: {r}"))
}

/// 查词,等本地页面和在线结果都完成
fn lookup_all(app: &App, word: &str) -> Result<u64, String> {
    let q = start_lookup(app, word)?;
    app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000}))?;
    online_idle(app)?;
    Ok(q)
}

// ---------------- 页面检查 ----------------

fn eval_in(app: &App, target: &str, script: &str) -> Result<Value, String> {
    let r = app.post("/eval", json!({"script": script, "target": target, "timeout_ms": 10000}))?;
    if r["ok"] == json!(true) { Ok(r["value"].clone()) } else { Err(format!("脚本出错: {}", r["error"])) }
}

/// B 段和 B 框架里的内容
const BFRAME: &str = r#"
var s = document.querySelector('section[data-dict="1000"]');
if (!s) return null;
var f = s.querySelector('iframe');
var d = f && f.contentDocument;
if (!d || !d.body || d.readyState !== 'complete' || !d.querySelector('.qy-head, .qy-unavailable')) return {hidden: s.hidden, loaded: false};
var q = function (x) { var e = d.querySelector(x); return e ? e.textContent.trim() : null; };
var head = d.querySelector('.qy-head');
var probe = function (prop, v) { var e = d.createElement('span'); e.style[prop] = v; d.body.appendChild(e); var r = getComputedStyle(e)[prop]; e.remove(); return r; };
return {
  hidden: s.hidden, loaded: true, dict: +s.dataset.dict, cls: d.body.className, head: q('.qy-head'),
  prons: Array.from(d.querySelectorAll('.qy-pron')).map(function (p) { return p.textContent.trim(); }),
  audio: (d.querySelector('[data-audio]') || {dataset: {}}).dataset.audio || null,
  pos: q('.qy-pos'), def: q('.qy-def'), examples: d.querySelectorAll('.qy-example').length,
  forms: Array.from(d.querySelectorAll('.qy-form a')).map(function (a) { return a.textContent.trim(); }),
  external: d.querySelectorAll('img[src^="http"], link[href^="http"], script[src^="http"], iframe[src^="http"]').length,
  unavailable: q('.qy-unavailable'), retry: !!d.querySelector('[data-retry]'),
  scripts: d.querySelectorAll('script').length,
  on_attrs: Array.from(d.querySelectorAll('*')).filter(function (e) { return Array.from(e.attributes).some(function (a) { return a.name.indexOf('on') === 0; }); }).length,
  head_size: head ? parseFloat(getComputedStyle(head).fontSize) : null,
  head_font: head ? getComputedStyle(head).fontFamily : null,
  font_head: probe('fontFamily', 'var(--font-head)'),
  body_color: getComputedStyle(d.body).color, paper_text: probe('color', 'var(--paper-text)'),
  pos_color: d.querySelector('.qy-pos') ? getComputedStyle(d.querySelector('.qy-pos')).color : null,
  accent_paper: probe('color', 'var(--accent-paper)'),
  frame_filter: getComputedStyle(f).filter, win: d.documentElement.dataset.qyWindow || null
};"#;

/// 等 B 框架加载完(有词头或出错提示),返回内容
fn bframe(app: &App, target: &str) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let v = eval_in(app, target, BFRAME)?;
        if v["loaded"] == true {
            return Ok(v);
        }
        if start.elapsed() > Duration::from_secs(6) {
            return Err(format!("6 秒内 B 框架没有加载完:{v}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 在 B 框架里执行一段脚本(`d` 是框架的文档)
fn in_bframe(app: &App, target: &str, body: &str) -> Result<Value, String> {
    eval_in(
        app,
        target,
        &format!("var f = document.querySelector('section[data-dict=\"1000\"] iframe'); var d = f && f.contentDocument; if (!d) return null; {body}"),
    )
}

const FRAMES: &str = "return Array.from(document.querySelectorAll('section.qy-dict:not([hidden])')).map(function (s) { return +s.dataset.dict; });";
const BODY_TEXT: &str = "return document.body ? document.body.innerText.trim() : '';";

fn frames(app: &App, target: &str) -> Vec<u64> {
    eval_in(app, target, FRAMES).ok().and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect())).unwrap_or_default()
}

// ---------------- 取词框 ----------------

fn popups(s: &Value) -> Vec<Value> {
    s["popups"].as_array().cloned().unwrap_or_default()
}

fn pstate(app: &App, id: u64) -> Option<Value> {
    app.get("/state?candidates=0").ok().and_then(|s| popups(&s).into_iter().find(|p| p["id"] == json!(id)))
}

fn popup(app: &App, text: &str) -> Result<u64, String> {
    let before: Vec<u64> = app.state().map(|s| popups(&s).iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default();
    app.action("popup", json!({"text": text}))?;
    let s = app.wait_state(Duration::from_secs(10), |s| {
        popups(s).iter().any(|p| p["visible"] == true && !before.contains(&p["id"].as_u64().unwrap_or(0)))
    })?;
    let id = popups(&s).iter().filter_map(|p| p["id"].as_u64()).find(|id| !before.contains(id)).ok_or("没有新的取词框")?;
    app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}))?;
    Ok(id)
}

fn pop_op(app: &App, id: u64, body: Value) -> Result<Value, String> {
    let mut b = body;
    b["id"] = json!(id);
    app.action("popup_action", b)
}

fn close_all(app: &App) {
    if let Ok(s) = app.state() {
        for p in popups(&s) {
            let id = p["id"].as_u64().unwrap_or(0);
            let _ = pop_op(app, id, json!({"op": "close"}));
            let h = p["hwnd"].as_i64().unwrap_or(0) as isize;
            ui::system::wait_for(Duration::from_secs(3), || !probe::is_window(h));
        }
    }
}

/// 等取词框的页面满足条件(页面文字里含 `needle`),返回页面文字
fn wait_popup_text(app: &App, id: u64, needle: &str) -> Result<String, String> {
    let start = Instant::now();
    loop {
        let t = eval_in(app, &format!("popup:{id}"), BODY_TEXT).unwrap_or_default();
        let t = t.as_str().unwrap_or("").to_string();
        if t.contains(needle) {
            return Ok(t);
        }
        if start.elapsed() > Duration::from_secs(8) {
            return Err(format!("8 秒内取词框 {id} 的页面没有出现「{needle}」:{t}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn popup_has(app: &App, id: u64, selector: &str) -> bool {
    eval_in(app, &format!("popup:{id}"), &format!("return !!document.querySelector('{selector}');")).ok() == Some(json!(true))
}

fn click_in_popup(app: &App, id: u64, selector: &str) -> Result<Value, String> {
    eval_in(app, &format!("popup:{id}"), &format!("var e = document.querySelector('{selector}'); if (!e) return false; e.click(); return true;"))
}

fn translator(s: &Value, id: &str) -> Value {
    s["translators"].as_array().and_then(|a| a.iter().find(|t| t["id"] == id).cloned()).unwrap_or(Value::Null)
}

fn read_settings(app_dir: &std::path::Path) -> String {
    std::fs::read_to_string(app_dir.join("config").join("settings.toml")).unwrap_or_default()
}

/// 设置文件里 `[[translator]]` 的 (标识, 启用) 顺序
fn settings_translators(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut in_tr = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("[[") || line.starts_with('[') {
            in_tr = line == "[[translator]]";
            if in_tr {
                out.push((String::new(), false));
            }
            continue;
        }
        if !in_tr {
            continue;
        }
        let value = || line.split_once('=').map(|(_, v)| v.trim().trim_matches('"').to_string()).unwrap_or_default();
        if line.starts_with("id") {
            out.last_mut().unwrap().0 = value();
        } else if line.starts_with("enabled") {
            out.last_mut().unwrap().1 = value() == "true";
        }
    }
    out
}

fn tab_titles(p: &Value) -> Vec<String> {
    p["tabs"].as_array().map(|a| a.iter().map(|t| t["title"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

/// 一本用来测转义的"网页":每个字段里都塞了标签(实体形式,解析后变成文字)
const NASTY_PAGE: &str = r#"<html><body><div class="qdef"><div class="hd_area"><div class="hd_div" id="headword"><h1><strong>&lt;script&gt;alert(1)&lt;/script&gt;nasty</strong></h1></div>
<div class="hd_tf_lh"><div class="hd_p1_1"><div class="hd_prUS">美 [&lt;img src=x onerror=alert(1)&gt;]</div><div class="hd_tf"><a id="bigaud_us" data-mp3link="javascript:alert(1)"></a></div></div></div></div>
<ul><li><span class="pos">&lt;b onclick=alert(1)&gt;v.</span><span class="def">&lt;img src=x onerror=alert(2)&gt;释义</span></li></ul>
<div class="hd_if"><span>过去式:</span><a>&lt;script&gt;alert(3)&lt;/script&gt;</a></div></div>
<div id="sentenceSeg"><div class="se_li"><div class="sen_en">&lt;script&gt;alert(4)&lt;/script&gt; example</div><div class="sen_cn">&lt;img src=x onerror=alert(5)&gt;</div></div></div></body></html>"#;

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage7_online() {
    ui::require_dicts();
    let mut r = report("online");
    let user_dirs = ui::UserDirs::before();
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let seq_before = clipboard::sequence();
    let m = Mock::start();

    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage7-online");
    let app = launch(&tmp, &dicts);
    let s0 = app.state().expect("状态");
    let keys = local_keys(&s0);
    let bslot = bing_slot(&s0);
    let console0 = app.get("/console?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
    r.check("准备", keys.len() == 3, format!("3 本本地词典 {keys:?}"));
    r.check("准备", s0["clipboard"]["mode"] == "memory" && s0["online"]["block_external"] == true, "clipboard = memory,block_external");

    // ---------- W-01 默认不联网 ----------
    let b = s0["dicts"].as_array().and_then(|a| a.iter().find(|d| d["kind"] == "online")).cloned().unwrap_or_default();
    r.check("W-01", b["enabled"] == false, format!("Bing 默认未启用:{b}"));
    let _ = app.lookup("hello");
    r.check("W-01", !main_tabs(&app).iter().any(|(k, _)| *k == BING), "主窗口查 hello,标签里没有 B");
    for text in ["hello", SENTENCE] {
        if let Ok(id) = popup(&app, text) {
            let p = pstate(&app, id).unwrap_or_default();
            r.check("W-01", !tabs(&p).iter().any(|(k, _)| *k == BING), format!("弹框 {text},没有 B"));
        }
    }
    close_all(&app);
    r.check("W-01", online_log(&app).is_empty(), "在线请求记录为空");
    r.ok("W-01", app.action("set_dict_enabled", json!({"slot": bslot, "enabled": true})));
    let _ = lookup_all(&app, "hello");
    let log = online_log(&app);
    r.check(
        "W-01",
        log.len() == 1 && log[0]["host"] == "www.bing.com" && log[0]["outcome"] == "blocked",
        format!("不设端点:一条 www.bing.com、blocked:{log:?}"),
    );
    match bframe(&app, "main") {
        Ok(v) => r.check(
            "W-01",
            v["unavailable"].as_str().is_some_and(|t| t.contains("该词典暂时不可用") && t.contains("测试中禁止联网")) && v["retry"] == false,
            format!("B 段:{}", v["unavailable"]),
        ),
        Err(e) => r.fail("W-01", e),
    }
    r.check("W-01", m.requests().is_empty(), "假服务器没有收到请求");

    // ---------- W-02 Bing 查词 ----------
    r.ok("W-02", use_mock(&app, &m, None));
    m.set_word("hello", Rule::delay(800));
    match start_lookup(&app, "hello") {
        Ok(q) => {
            let _ = app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000}));
            let t = main_tabs(&app);
            r.check("W-02", t.last() == Some(&(BING, true)) && t.len() == 4, format!("先显示 L、O、C,B 在末尾、加载中:{t:?}"));
            r.ok("W-02", online_idle(&app));
            let t = main_tabs(&app);
            r.check("W-02", t.last() == Some(&(BING, false)), format!("等在线结束后 B 不再加载中:{t:?}"));
        }
        Err(e) => r.fail("W-02", e),
    }
    m.reset_rules();
    match bframe(&app, "main") {
        Ok(v) => {
            r.check("W-02", v["hidden"] == false && v["dict"] == 1000 && v["cls"] == "qy-online", format!("B 段显示、data-dict 1000:{v}"));
            r.check("W-02", v["head"] == "hello", format!("词头 {}", v["head"]));
            r.check("W-02", v["prons"].as_array().map(Vec::len) == Some(2), format!("两个音标 {}", v["prons"]));
            r.check(
                "W-02",
                v["audio"].as_str().is_some_and(|a| a.starts_with("https://www.bing.com/dict/mediamp3?blob=")),
                format!("发音 {}", v["audio"]),
            );
            r.check("W-02", v["pos"] == "int." && v["def"] == "你好；喂；您好；哈喽", format!("第一条 {} {}", v["pos"], v["def"]));
            r.check("W-02", v["examples"] == 5, format!("例句 {}", v["examples"]));
            r.check("W-02", v["external"] == 0, "B 框架里没有带 http(s) 地址的 img、link、script、iframe");
            save("W-02-bframe.json", &pretty(&v));
        }
        Err(e) => r.fail("W-02", e),
    }
    let reqs = m.requests();
    r.check(
        "W-02",
        reqs.len() == 1
            && reqs[0].path == "/bing/dict/search"
            && reqs[0].q("q") == Some("hello")
            && reqs[0].q("mkt") == Some("zh-CN")
            && reqs[0].q("setlang") == Some("zh-CN"),
        format!("假服务器只收到 1 个请求:{:?}", reqs.iter().map(|x| (&x.path, &x.query)).collect::<Vec<_>>()),
    );
    let w02_frames = frames(&app, "main");

    // ---------- W-03 顺序、变形、词组 ----------
    r.ok("W-03", app.action("move_dict", json!({"slot": bslot, "to": 0})));
    let _ = lookup_all(&app, "went");
    let t: Vec<u64> = main_tabs(&app).iter().map(|x| x.0).collect();
    let f = frames(&app, "main");
    let want: Vec<u64> = std::iter::once(BING).chain(keys.iter().copied()).collect();
    r.check("W-03", t == want && f == want, format!("B 在最前:标签 {t:?},页面 {f:?}"));
    match bframe(&app, "main") {
        Ok(v) => r.check("W-03", v["forms"] == json!(["goes", "gone", "going"]), format!("变形 {}", v["forms"])),
        Err(e) => r.fail("W-03", e),
    }
    let _ = in_bframe(&app, "main", "var a = Array.from(d.querySelectorAll('.qy-form a')).find(function (x) { return x.textContent.trim() === 'gone'; }); if (a) a.click(); return !!a;");
    match app.wait_state(Duration::from_secs(5), |s| s["current"]["word"] == "gone") {
        Ok(s) => r.check(
            "W-03",
            s["history"]["items"].as_array().is_some_and(|a| a.iter().any(|x| x == "gone")),
            "点 gone → 主窗口查 gone、记入历史",
        ),
        Err(e) => r.fail("W-03", format!("点 gone 之后:{e}")),
    }
    let _ = online_idle(&app);
    let n = s0["dicts"].as_array().map_or(4, Vec::len);
    r.ok("W-03", app.action("move_dict", json!({"slot": bslot, "to": n - 1})));
    let _ = lookup_all(&app, "give up");
    let t: Vec<u64> = main_tabs(&app).iter().map(|x| x.0).collect();
    r.check("W-03", t.last() == Some(&BING) && t.len() >= 2, format!("移回最后:{t:?}"));
    match bframe(&app, "main") {
        Ok(v) => r.check("W-03", v["head"] == "give up", format!("give up 的词头 {}", v["head"])),
        Err(e) => r.fail("W-03", e),
    }

    // ---------- W-04 只有 B 有结果 ----------
    m.set_word("hangry", Rule::delay(800));
    match start_lookup(&app, "hangry") {
        Ok(q) => {
            let _ = app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000}));
            let waiting = app.eval("var w = document.getElementById('qy-wait'); return w ? w.innerText.trim() : null;").unwrap_or_default();
            r.check("W-04", waiting.as_str().is_some_and(|t| t.contains("正在查询在线词典")), format!("先显示:{waiting}"));
            let _ = online_idle(&app);
            let _ = bframe(&app, "main");
            let waiting = app.eval("return !!document.getElementById('qy-wait');").unwrap_or_default();
            let t: Vec<u64> = main_tabs(&app).iter().map(|x| x.0).collect();
            r.check("W-04", waiting == false && t == [BING] && frames(&app, "main") == [BING], format!("B 到了之后只有 B:{t:?}"));
        }
        Err(e) => r.fail("W-04", e),
    }
    m.reset_rules();

    // ---------- W-05 都没有 ----------
    let seq = app.get("/debug/requests?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(0);
    let q5 = lookup_all(&app, "xyzzyq");
    // B 回复"没有"之后,页面要重新加载成"没有找到":等它加载完再读(沙盒里慢,直接读会读到旧页面)
    let _ = app.post(
        "/wait",
        json!({"until": "js", "script": "return document.body.innerText.indexOf('没有找到') >= 0;", "timeout_ms": 10000}),
    );
    let t = main_tabs(&app);
    let text = app.eval(BODY_TEXT).unwrap_or_default();
    let ok5 = t.is_empty() && text.as_str().is_some_and(|x| x.contains("没有找到") && x.contains("xyzzyq"));
    // 失败时附上排查线索:这次查询之后主窗口请求过哪些页面、页面现在的地址和加载时间
    let clue = if ok5 {
        String::new()
    } else {
        let pages: Vec<String> = app
            .get(&format!("/debug/requests?since={seq}"))
            .ok()
            .and_then(|v| v["entries"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter(|e| e["window"] == "main" && e["path"].as_str().is_some_and(|p| p.starts_with("/page/")))
            .map(|e| format!("{}@{}ms→{}", e["path"].as_str().unwrap_or(""), e["at_ms"], e["status"]))
            .collect();
        let doc = app
            .eval("return [location.href, document.readyState, Math.round(Date.now() - performance.timeOrigin) + 'ms 前加载'].join(' ');")
            .unwrap_or_default();
        format!(";查询 {q5:?};页面请求 {pages:?};当前页面 {doc}")
    };
    r.check(
        "W-05",
        ok5,
        format!("标签 {t:?},页面:{}{clue}", text.as_str().unwrap_or("").chars().take(60).collect::<String>()),
    );

    // ---------- W-06 出错只影响自己 ----------
    let closed_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let qdef2 = std::fs::read_to_string(mock::samples_dir().join("bing_hello.html")).unwrap().replace("class=\"qdef\"", "class=\"qdef2\"");
    let cases: Vec<(&str, Rule, &str, bool)> = vec![
        ("500", Rule::status(500), "网络请求失败:服务器返回 500", true),
        ("不回复", Rule::hang(), "网络请求失败:请求超时", true),
        ("改版", Rule::body(qdef2), "网页结构可能变了,需要更新程序", false),
        ("429", Rule::status(429), "网络请求失败:请求太频繁,稍后再试", true),
        ("关着的端口", Rule::default(), "网络请求失败:连接不上服务器", true),
    ];
    for (name, rule, detail, retry) in cases {
        // 关着的端口:Windows 上被拒绝要 2 秒左右(会重试),用默认的超时
        let timeout = if name == "关着的端口" { None } else { Some(1500) };
        let _ = use_mock(&app, &m, timeout);
        if name == "关着的端口" {
            let _ = app.post("/options", json!({"online": {"endpoints": {"bing": format!("http://127.0.0.1:{closed_port}/bing")}}}));
        } else {
            m.set_word("hello", rule);
        }
        let before = m.count("bing");
        let _ = lookup_all(&app, "hello");
        let v = bframe(&app, "main").unwrap_or_default();
        let t = main_tabs(&app);
        r.check(
            "W-06",
            v["unavailable"].as_str().is_some_and(|x| x.contains("该词典暂时不可用") && x.contains(detail)) && v["retry"] == json!(retry),
            format!("{name}:{},重试 {}", v["unavailable"], v["retry"]),
        );
        r.check("W-06", t.last() == Some(&(BING, false)), format!("{name}:B 的标签还在、不再加载中 {t:?}"));
        r.check("W-06", frames(&app, "main") == w02_frames, format!("{name}:其他词典的框架与 W-02 相同"));
        if retry {
            m.reset_rules();
            if name == "关着的端口" {
                let _ = use_mock(&app, &m, Some(1500));
            }
            let mid = m.count("bing");
            let _ = in_bframe(&app, "main", "var b = d.querySelector('[data-retry]'); if (b) b.click(); return !!b;");
            let _ = app.wait_state(Duration::from_secs(3), |s| tabs(&s["current"]).last() == Some(&(BING, false)) && m.count("bing") > mid);
            let _ = online_idle(&app);
            std::thread::sleep(Duration::from_millis(300));
            let v = bframe(&app, "main").unwrap_or_default();
            r.check(
                "W-06",
                m.count("bing") == mid + 1 && v["head"] == "hello",
                format!("{name}:点重试 → 再发 1 个请求({mid} → {}),换成词条 {}", m.count("bing"), v["head"]),
            );
        }
        let _ = before;
        m.reset_rules();
    }
    let _ = use_mock(&app, &m, None);

    // ---------- W-07 晚到的结果丢弃 ----------
    m.set_word("hello", Rule::delay(1500));
    let _ = start_lookup(&app, "hello");
    std::thread::sleep(Duration::from_millis(100));
    let _ = start_lookup(&app, "went");
    std::thread::sleep(Duration::from_secs(2));
    let _ = online_idle(&app);
    let cur = app.state().map(|s| s["current"]["word"].clone()).unwrap_or_default();
    let v = bframe(&app, "main").unwrap_or_default();
    r.check("W-07", cur == "went" && v["head"] == "went", format!("2 秒后仍是 went:current {cur},B 词头 {}", v["head"]));
    m.reset_rules();

    // ---------- W-08 浏览时推迟 ----------
    let _ = use_mock(&app, &m, None);
    let _ = app.action("focus_search", json!({}));
    let _ = app.action("set_text", json!({"text": "hel"}));
    let _ = app.idle();
    let c0 = m.count("bing");
    let _ = app.action("key", json!({"keys": "down down down down down"}));
    std::thread::sleep(Duration::from_secs(1));
    let _ = online_idle(&app);
    let cur = app.state().map(|s| s["current"]["word"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let reqs = m.requests();
    let new: Vec<String> = reqs[c0..].iter().filter(|x| x.service() == "bing").filter_map(|x| x.q("q").map(str::to_string)).collect();
    r.check("W-08", new.len() == 1 && new[0] == cur, format!("连按 5 次:只发了 {new:?},当前 {cur}"));
    let c1 = m.count("bing");
    let _ = app.action("submit", json!({}));
    let _ = app.idle();
    let _ = online_idle(&app);
    r.check("W-08", m.count("bing") == c1, "接着 submit 不再发请求(缓存)");

    // ---------- W-09 缓存 ----------
    let _ = use_mock(&app, &m, None);
    let c0 = m.requests().len();
    let _ = lookup_all(&app, "went");
    let _ = lookup_all(&app, "hello");
    let _ = lookup_all(&app, "hello");
    let _ = app.action("back", json!({}));
    let _ = app.idle();
    let _ = app.action("forward", json!({}));
    let _ = app.idle();
    let _ = online_idle(&app);
    if let Ok(id) = popup(&app, "hello") {
        let _ = online_idle(&app);
        let _ = id;
    }
    close_all(&app);
    let hello_reqs = m.requests()[c0..].iter().filter(|x| x.q("q") == Some("hello")).count();
    r.check("W-09", hello_reqs == 1, format!("查 hello 两次、后退前进、弹框 hello:hello 只发了 {hello_reqs} 个"));
    m.set_word("study", Rule::status(500));
    let c0 = m.count("bing");
    let _ = lookup_all(&app, "study");
    m.reset_rules();
    let _ = lookup_all(&app, "hello");
    let _ = lookup_all(&app, "study");
    r.check("W-09", m.count("bing") == c0 + 2, format!("回 500 之后再查同一个词会再发:{}", m.count("bing") - c0));

    // ---------- W-10 取词框、0.72 倍 ----------
    m.set_word("hello", Rule::delay(800));
    let _ = use_mock(&app, &m, None);
    let before: Vec<u64> = app.state().map(|s| popups(&s).iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default();
    let _ = app.action("popup", json!({"text": "hello"}));
    let pid = app
        .wait_state(Duration::from_secs(10), |s| popups(s).iter().any(|p| !before.contains(&p["id"].as_u64().unwrap_or(0))))
        .ok()
        .and_then(|s| popups(&s).iter().filter_map(|p| p["id"].as_u64()).find(|id| !before.contains(id)));
    if let Some(id) = pid {
        let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}));
        let p = pstate(&app, id).unwrap_or_default();
        let t = tabs(&p);
        let want: Vec<(u64, bool)> = keys.iter().map(|k| (*k, false)).chain(std::iter::once((BING, true))).collect();
        r.check("W-10", t == want, format!("标签 L、O、C、B(B 先加载中):{t:?}"));
        let h0 = p["content_h"].as_f64().unwrap_or(0.0);
        let _ = online_idle(&app);
        let target = format!("popup:{id}");
        let v = bframe(&app, &target).unwrap_or_default();
        r.check("W-10", v["win"] == "popup", format!("取词框里 data-qy-window = {}", v["win"]));
        std::thread::sleep(Duration::from_millis(600));
        let p = pstate(&app, id).unwrap_or_default();
        let h1 = p["content_h"].as_f64().unwrap_or(0.0);
        r.check("W-10", h1 > h0, format!("B 到了之后 content_h 变大:{h0} → {h1}"));
        let outer = &p["outer"];
        let work = &p["work"];
        let inside = outer["y"].as_i64().unwrap_or(0) >= work["y"].as_i64().unwrap_or(0)
            && outer["y"].as_i64().unwrap_or(0) + outer["height"].as_i64().unwrap_or(0)
                <= work["y"].as_i64().unwrap_or(0) + work["height"].as_i64().unwrap_or(0);
        r.check("W-10", inside, format!("外框仍在可用区域内:{outer} / {work}"));
        let _ = lookup_all(&app, "hello");
        for preset in [1, 5, 9, 13, 17] {
            let _ = app.action("set_theme", json!({"preset": preset}));
            std::thread::sleep(Duration::from_millis(400));
            let main = bframe(&app, "main").unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            let pop = bframe(&app, &target).unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            r.check(
                "W-10",
                main > 0.0 && (pop - main * 0.72).abs() <= 0.5,
                format!("主题 {preset:02}:主窗口 {main},取词框 {pop}(应为 {:.2})", main * 0.72),
            );
        }
        // 把框拖宽到 600 逻辑像素:仍是 0.72 倍
        let scale = p["scale"].as_f64().unwrap_or(1.0);
        let h = p["hwnd"].as_i64().unwrap_or(0) as isize;
        if let Some(rc) = screen::window_rect(h) {
            screen::move_window(h, rc.left, rc.top, (600.0 * scale) as i32, rc.bottom - rc.top);
            std::thread::sleep(Duration::from_millis(500));
            let main = bframe(&app, "main").unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            let pop = bframe(&app, &target).unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            r.check("W-10", (pop - main * 0.72).abs() <= 0.5, format!("拖宽到 600 后:取词框 {pop},主窗口 {main}"));
        }
        // 主窗口缩到 800 宽:仍是 1 倍
        let s = app.state().unwrap_or_default();
        let mh = s["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
        let mscale = s["window"]["scale"].as_f64().unwrap_or(1.0);
        if let Some(rc) = screen::window_rect(mh) {
            let base = bframe(&app, "main").unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            screen::move_window(mh, rc.left, rc.top, (800.0 * mscale) as i32, rc.bottom - rc.top);
            std::thread::sleep(Duration::from_millis(600));
            let narrow = bframe(&app, "main").unwrap_or_default()["head_size"].as_f64().unwrap_or(0.0);
            r.check("W-10", (narrow - base).abs() < 0.01, format!("主窗口 800 宽:{narrow}(原来 {base})"));
            screen::move_window(mh, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
        }
    } else {
        r.fail("W-10", "没有弹出");
    }
    m.reset_rules();

    // ---------- W-11 主题 ----------
    for preset in [9, 4, 17] {
        let _ = app.action("set_theme", json!({"preset": preset}));
        std::thread::sleep(Duration::from_millis(400));
        match bframe(&app, "main") {
            Ok(v) => {
                r.check(
                    "W-11",
                    v["body_color"] == v["paper_text"] && v["pos_color"] == v["accent_paper"] && v["head_font"] == v["font_head"],
                    format!("主题 {preset:02}:正文 {} / {},词性 {} / {},词头字体 {}", v["body_color"], v["paper_text"], v["pos_color"], v["accent_paper"], v["head_font"]),
                );
                if preset == 4 {
                    r.check("W-11", v["frame_filter"] == "none", format!("主题 04 下 B 框架不反色:filter {}", v["frame_filter"]));
                }
            }
            Err(e) => r.fail("W-11", e),
        }
    }
    let _ = app.action("set_theme", json!({"preset": 1}));

    // ---------- W-12 在线词条里的操作 ----------
    let _ = lookup_all(&app, "hello");
    let _ = bframe(&app, "main");
    let dbl = "var en = d.querySelector('.qy-en'); if (!en) return null; var t = en.firstChild; var m = /[A-Za-z]{4,}/.exec(t.textContent); if (!m) return null; \
               var rg = d.createRange(); rg.setStart(t, m.index); rg.setEnd(t, m.index + m[0].length); var sel = d.getSelection(); sel.removeAllRanges(); sel.addRange(rg); \
               en.dispatchEvent(new MouseEvent('dblclick', {bubbles: true, detail: 2})); return m[0];";
    match in_bframe(&app, "main", dbl) {
        Ok(Value::String(w)) => {
            let ok = app.wait_state(Duration::from_secs(5), |s| s["current"]["word"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(&w)));
            r.check("W-12", ok.is_ok(), format!("主窗口 B 框架里双击 {w} → 查这个词"));
        }
        other => r.fail("W-12", format!("没能在例句里选词:{other:?}")),
    }
    let _ = online_idle(&app);
    if let Ok(id) = popup(&app, "hello") {
        let _ = online_idle(&app);
        let target = format!("popup:{id}");
        let _ = bframe(&app, &target);
        match in_bframe(&app, &target, dbl) {
            Ok(Value::String(w)) => {
                let ok = (0..100).any(|_| {
                    std::thread::sleep(Duration::from_millis(50));
                    pstate(&app, id).is_some_and(|p| p["word"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(&w)))
                });
                r.check("W-12", ok, format!("取词框 B 框架里双击 {w} → 在本框查"));
            }
            other => r.fail("W-12", format!("取词框里没能选词:{other:?}")),
        }
        let _ = online_idle(&app);
        let _ = pop_op(&app, id, json!({"op": "lookup", "word": "give up"}));
        let _ = online_idle(&app);
        let _ = bframe(&app, &target);
        let sel = "var h = d.querySelector('.qy-head'); var rg = d.createRange(); rg.selectNodeContents(h); var s = d.getSelection(); s.removeAllRanges(); s.addRange(rg); \
                   h.dispatchEvent(new MouseEvent('mouseup', {bubbles: true, detail: 1})); return s.toString();";
        let _ = in_bframe(&app, &target, sel);
        std::thread::sleep(Duration::from_millis(300));
        let shown = in_bframe(&app, &target, "return !!d.querySelector('qy-select');");
        r.check("W-12", shown == Ok(json!(true)), format!("选中 give up 后出现查询按钮:{shown:?}"));
        let h = pstate(&app, id).map(|p| p["hwnd"].as_i64().unwrap_or(0) as isize).unwrap_or(0);
        let _ = in_bframe(&app, &target, "d.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true})); return true;");
        let gone = ui::system::wait_for(Duration::from_secs(3), || pstate(&app, id).is_none() && !probe::is_window(h));
        r.check("W-12", gone, "焦点在取词框的 B 框架里时发 Esc → 框关闭");
    }
    close_all(&app);

    // ---------- W-13 不可信内容 ----------
    let console_before = app.get("/console?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
    let links_before = app.state().map(|s| s["external_links"].as_array().map_or(0, Vec::len)).unwrap_or(0);
    m.set_word("nasty", Rule::body(NASTY_PAGE));
    let _ = lookup_all(&app, "nasty");
    std::thread::sleep(Duration::from_millis(300));
    match bframe(&app, "main") {
        Ok(v) => {
            r.check("W-13", v["scripts"] == 1 && v["on_attrs"] == 0, format!("B 框架里 script {} 个、带 on* 属性的元素 {} 个", v["scripts"], v["on_attrs"]));
            r.check("W-13", v["head"].as_str().is_some_and(|h| h.contains("<script>")), format!("词头原样含 <script> 字样:{}", v["head"]));
        }
        Err(e) => r.fail("W-13", e),
    }
    let console = app.get(&format!("/console?since={console_before}")).ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    r.check("W-13", console.is_empty(), format!("页面报错没有新记录:{console:?}"));
    let links_after = app.state().map(|s| s["external_links"].as_array().map_or(0, Vec::len)).unwrap_or(0);
    r.check("W-13", links_after == links_before, "外部链接记录没有新增");
    m.reset_rules();

    // ---------- W-23 主窗口不把整句发给在线词典 ----------
    let c0 = m.count("bing");
    let _ = app.action("set_text", json!({"text": "the quick brown fox jumps"}));
    let _ = app.action("submit", json!({}));
    let _ = app.idle();
    std::thread::sleep(Duration::from_millis(500));
    let t = main_tabs(&app);
    let text = app.eval(BODY_TEXT).unwrap_or_default();
    r.check(
        "W-23",
        m.count("bing") == c0 && !t.iter().any(|(k, _)| *k == BING) && text.as_str().is_some_and(|x| x.contains("没有找到")),
        format!("整句:假服务器没收到请求({}),标签 {t:?}", m.count("bing") - c0),
    );

    // ---------- W-24 页面报错 ----------
    let console = app.get(&format!("/console?since={console0}")).ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    let bad: Vec<&Value> = console.iter().filter(|e| e["category"] == "builtin" || e["category"] == "shell").collect();
    r.check("W-24", bad.is_empty(), format!("builtin / shell 类的页面报错 {} 条:{bad:?}", bad.len()));
    save("online-console.json", &pretty(&json!(console)));

    // ---------- A-06 ----------
    let log = online_log(&app);
    let outside: Vec<&Value> = log.iter().filter(|x| x["host"] != "127.0.0.1" && x["outcome"] != "blocked").collect();
    r.check("A-06", outside.is_empty(), format!("在线请求记录 {} 条,发往本机以外的 {outside:?}", log.len()));
    save("online-requests.json", &pretty(&json!(log)));
    save("mock-requests.txt", m.redacted(KEYS).as_bytes());
    save("online-final-state.json", &pretty(&app.state().unwrap_or_default()));

    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    drop(tmp);
    let after_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let diff = ui::snapshot::diff(&before_dicts, &after_dicts);
    r.check("A-03", diff.is_empty(), format!("词典目录 {} 项前后一致 {diff:?}", before_dicts.files.len()));
    user_dirs.after(&mut r);
    r.check("A-05", clipboard::sequence() == seq_before, "系统剪贴板的序号前后相同");
    r.finish();
}

// ---------------- 翻译 ----------------

fn set_keys(app: &App, r: &mut Report) {
    for (id, fields) in [
        ("azure", json!({"key": "ok-azure-key"})),
        ("google", json!({"key": "ok-google-key"})),
        ("youdao", json!({"app_id": "ok-app", "secret": "ok-app-secret"})),
        ("deepl", json!({"key": "ok-deepl-key"})),
    ] {
        r.ok("W-14", app.action("translator_set", json!({"id": id, "fields": fields, "enabled": true})));
    }
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage7_translate() {
    ui::require_dicts();
    let mut r = report("translate");
    let user_dirs = ui::UserDirs::before();
    let seq_before = clipboard::sequence();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage7-translate");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, None));
    let console0 = app.get("/console?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
    let s0 = app.state().unwrap_or_default();
    r.ok("准备", app.action("set_dict_enabled", json!({"slot": bing_slot(&s0), "enabled": true})));

    // ---------- W-19 没有可用的引擎 ----------
    if let Ok(id) = popup(&app, SENTENCE) {
        let t = wait_popup_text(&app, id, "还没有可用的翻译引擎");
        r.check("W-19", t.is_ok() && popup_has(&app, id, "[data-settings]"), format!("没有引擎:{t:?}"));
    }
    close_all(&app);

    // ---------- W-14 翻译 ----------
    set_keys(&app, &mut r);
    let s = app.state().unwrap_or_default();
    let order: Vec<Value> = s["translators"].as_array().map(|a| a.iter().map(|t| t["id"].clone()).collect()).unwrap_or_default();
    r.check("W-14", order == ["azure", "google", "youdao", "deepl"], format!("顺序 {order:?}"));
    m.clear();
    match popup(&app, SENTENCE) {
        Ok(id) => {
            let p = pstate(&app, id).unwrap_or_default();
            let keys: Vec<u64> = tabs(&p).iter().map(|x| x.0).collect();
            r.check("W-14", p["page"] == "translation" && keys == [TR, TR + 1, TR + 2, TR + 3] && p["active_tab"] == TR, format!("翻译状态、四个引擎、Azure 在前:{keys:?} {}", p["active_tab"]));
            let t = wait_popup_text(&app, id, &format!("azure:{SENTENCE}"));
            let src = eval_in(&app, &format!("popup:{id}"), "return document.querySelector('.qy-source').textContent;").unwrap_or_default();
            r.check("W-14", t.is_ok() && src == SENTENCE, format!("原文 {src},译文 {t:?}"));
            for (k, svc) in [(TR + 1, "google"), (TR + 2, "youdao"), (TR + 3, "deepl")] {
                let c = m.count(svc);
                let _ = pop_op(&app, id, json!({"op": "tab", "key": k}));
                let t = wait_popup_text(&app, id, &format!("{svc}:{SENTENCE}"));
                r.check("W-14", t.is_ok() && m.count(svc) == c + 1, format!("切到 {svc}:各收到一个请求、译文是这一家的"));
            }
            let c = m.count("azure");
            let _ = pop_op(&app, id, json!({"op": "tab", "key": TR}));
            let _ = wait_popup_text(&app, id, &format!("azure:{SENTENCE}"));
            r.check("W-14", m.count("azure") == c, "切回 Azure 不再发请求");
            let reqs = m.requests();
            let az = reqs.iter().find(|x| x.service() == "azure");
            r.check(
                "W-14",
                az.is_some_and(|x| x.path == "/azure/translate" && x.q("to") == Some("zh-Hans") && x.header("Ocp-Apim-Subscription-Key") == Some("ok-azure-key")),
                "Azure 的请求满足 A-09",
            );
            let yd = reqs.iter().find(|x| x.service() == "youdao");
            r.check("W-14", yd.is_some_and(|x| x.form("signType").as_deref() == Some("v3") && !x.body.contains("ok-app-secret")), "有道的请求满足 A-09");

            // ---------- W-18 复制译文 ----------
            let w0 = app.state().map(|s| s["clipboard"]["writes"].as_u64().unwrap_or(0)).unwrap_or(0);
            let _ = click_in_popup(&app, id, "[data-copy]");
            let s = app.wait_state(Duration::from_secs(3), |s| s["clipboard"]["writes"].as_u64().unwrap_or(0) == w0 + 1);
            let label = eval_in(&app, &format!("popup:{id}"), "return document.querySelector('[data-copy]').textContent;").unwrap_or_default();
            r.check(
                "W-18",
                s.as_ref().is_ok_and(|s| s["clipboard"]["last"] == format!("azure:{SENTENCE}")) && label == "已复制",
                format!("clipboard {:?},按钮 {label}", s.map(|s| s["clipboard"].clone())),
            );
            r.check("W-18", clipboard::sequence() == seq_before, "系统剪贴板的序号不变");
        }
        Err(e) => r.fail("W-14", e),
    }
    close_all(&app);
    // DeepL 免费档
    let _ = app.action("translator_set", json!({"id": "deepl", "fields": {"key": "ok-free-key:fx"}}));
    if let Ok(id) = popup(&app, SENTENCE) {
        let _ = pop_op(&app, id, json!({"op": "tab", "key": TR + 3}));
        let t = wait_popup_text(&app, id, &format!("deepl-free:{SENTENCE}"));
        r.check("W-14", t.is_ok(), "DeepL 用 :fx 结尾的密钥时请求到 /deepl-free");
    }
    close_all(&app);

    // ---------- W-15 方向 ----------
    let zh = "今天天气很好我们一起去公园散步然后再去图书馆看书吧好不好";
    m.clear();
    if let Ok(id) = popup(&app, zh) {
        for k in [TR, TR + 1, TR + 2, TR + 3] {
            let _ = pop_op(&app, id, json!({"op": "tab", "key": k}));
            let _ = online_idle(&app);
        }
        let reqs = m.requests();
        let target = |svc: &str| -> Option<String> {
            let x = reqs.iter().find(|x| x.service() == svc)?;
            match svc {
                "azure" => x.q("to").map(str::to_string),
                "google" => serde_json::from_str::<Value>(&x.body).ok()?["target"].as_str().map(str::to_string),
                "youdao" => x.form("to"),
                _ => serde_json::from_str::<Value>(&x.body).ok()?["target_lang"].as_str().map(str::to_string),
            }
        };
        let got = [target("azure"), target("google"), target("youdao"), target("deepl-free")];
        r.check(
            "W-15",
            got == [Some("en".into()), Some("en".into()), Some("en".into()), Some("EN-US".into())],
            format!("中文句子的目标语言 {got:?}"),
        );
    }
    close_all(&app);

    // ---------- W-16 都查不到时翻译 ----------
    if let Ok(id) = popup(&app, "xyzzyq") {
        let _ = online_idle(&app);
        let ok = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            pstate(&app, id).is_some_and(|p| p["page"] == "translation")
        });
        let t = wait_popup_text(&app, id, "azure:xyzzyq");
        r.check("W-16", ok && t.is_ok(), format!("B 回没有之后翻译 xyzzyq:{t:?}"));
    }
    close_all(&app);

    // ---------- W-17 翻译出错 ----------
    let name = "微软翻译(Azure)";
    let cases = [
        ("bad-azure-key", format!("{name} 的密钥无效,请检查后重新填写"), "[data-settings]"),
        ("quota-azure-key", format!("{name} 的额度已用完。可以在上方换一个引擎"), ""),
        ("down-azure-key", format!("连不上 {name}:服务器返回 503"), "[data-retry]"),
        ("slow-azure-key", format!("连不上 {name}:请求超时"), "[data-retry]"),
        ("junk-azure-key", format!("{name} 返回的内容无法识别"), ""),
    ];
    let _ = use_mock(&app, &m, Some(1500));
    for (key, text, button) in &cases {
        let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": key}}));
        let Ok(id) = popup(&app, SENTENCE) else { continue };
        let t = wait_popup_text(&app, id, text);
        let has_button = |sel: &str| popup_has(&app, id, sel);
        let buttons_ok = if button.is_empty() { !has_button(".qy-button") } else { has_button(button) };
        r.check("W-17", t.is_ok() && buttons_ok, format!("{key}:{t:?},按钮 {button}"));
        // 切到 Google 再切回:网络失败的重新请求,其余的不
        let c = m.count("azure");
        let _ = pop_op(&app, id, json!({"op": "tab", "key": TR + 1}));
        let _ = online_idle(&app);
        let _ = pop_op(&app, id, json!({"op": "tab", "key": TR}));
        std::thread::sleep(Duration::from_millis(300));
        let _ = online_idle(&app);
        let transient = matches!(*key, "down-azure-key" | "slow-azure-key");
        let again = m.count("azure") - c;
        r.check("W-17", again == usize::from(transient), format!("{key}:切走再切回,重新请求 {again} 次"));
        let _ = wait_popup_text(&app, id, text);
        if *key == "down-azure-key" {
            // 重试:再发一次;改为正常的密钥后显示译文
            let c = m.count("azure");
            let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}}));
            let _ = click_in_popup(&app, id, "[data-retry]");
            let t = wait_popup_text(&app, id, &format!("azure:{SENTENCE}"));
            r.check("W-17", t.is_ok() && m.count("azure") == c + 1, "点重试 → 再发一次,显示译文");
            let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": key}}));
        }
        if *key == "bad-azure-key" {
            let _ = click_in_popup(&app, id, "[data-settings]");
            let v = app.wait_state(Duration::from_secs(3), |s| s["view"] == "settings/translate");
            r.check("W-17", v.is_ok(), "去设置 → 主窗口 view 为 settings/translate");
            let _ = app.action("set_view", json!({"view": "lookup"}));
        }
        let p = pstate(&app, id).unwrap_or_default();
        save(&format!("W-17-{key}.json"), &pretty(&p["translations"]));
        close_all(&app);
    }
    let _ = use_mock(&app, &m, None);
    let _ = app.action("translator_set", json!({"id": "azure", "fields": {"key": "ok-azure-key"}}));

    // ---------- W-20 设置 · 翻译引擎 ----------
    let s = app.state().unwrap_or_default();
    let az = translator(&s, "azure");
    r.check(
        "W-20",
        s["translators"].as_array().map(Vec::len) == Some(4)
            && az["enabled"] == true
            && az["configured"] == true
            && az["fields"][0]["filled"] == true
            && az["fields"][1]["filled"] == false,
        format!("四家,Azure 已启用、已填密钥、区域没填:{az}"),
    );
    let _ = app.action("translator_set", json!({"id": "google", "fields": {"key": ""}}));
    let g = translator(&app.state().unwrap_or_default(), "google");
    r.check("W-20", g["enabled"] == false && g["configured"] == false, format!("清空 Google 的密钥后自动停用:{g}"));
    let _ = app.action("translator_set", json!({"id": "google", "enabled": true}));
    let g = translator(&app.state().unwrap_or_default(), "google");
    r.check("W-20", g["enabled"] == false && g["can_enable"] == false, "没填密钥时启用无效");
    let _ = app.action("translator_set", json!({"id": "google", "fields": {"key": "ok-google-key"}, "enabled": true}));
    r.ok("W-20", app.action("translator_move", json!({"id": "deepl", "to": 0})));
    let st = settings_translators(&read_settings(tmp.path()));
    r.check(
        "W-20",
        st.iter().map(|x| x.0.as_str()).collect::<Vec<_>>() == ["deepl", "azure", "google", "youdao"] && st.iter().all(|x| x.1),
        format!("settings.toml 的 [[translator]]:{st:?}"),
    );
    if let Ok(id) = popup(&app, SENTENCE) {
        let titles = tab_titles(&pstate(&app, id).unwrap_or_default());
        r.check("W-20", titles.first().is_some_and(|t| t == "DeepL"), format!("取词框的引擎标签跟着变:{titles:?}"));
    }
    close_all(&app);
    let e = app.action("translator_move", json!({"id": "deepl", "to": 9}));
    r.check("W-20", e.as_ref().is_err_and(|e| e.contains("HTTP 400")), format!("越界 → 400:{e:?}"));
    let e = app.action("translator_move", json!({"id": "nope", "to": 0}));
    r.check("W-20", e.as_ref().is_err_and(|e| e.contains("HTTP 404")), format!("没有这个引擎 → 404:{e:?}"));
    let _ = app.action("translator_test", json!({"id": "azure"}));
    let s = app.wait_state(Duration::from_secs(5), |s| translator(s, "azure")["test"]["state"] == "passed");
    r.check(
        "W-20",
        s.as_ref().is_ok_and(|s| translator(s, "azure")["test"]["message"] == "可以使用:hello → azure:hello"),
        format!("测试正常的密钥:{:?}", s.map(|s| translator(&s, "azure")["test"].clone())),
    );
    let _ = app.action("translator_test", json!({"id": "azure", "fields": {"key": "bad-azure-key"}}));
    let s = app.wait_state(Duration::from_secs(5), |s| translator(s, "azure")["test"]["state"] == "failed");
    r.check(
        "W-20",
        s.as_ref().is_ok_and(|s| translator(s, "azure")["test"]["message"] == format!("不能使用:{name} 的密钥无效,请检查后重新填写")),
        format!("测试无效的密钥:{:?}", s.map(|s| translator(&s, "azure")["test"].clone())),
    );
    let _ = app.action("translator_open_key_page", json!({"id": "azure"}));
    let links = app.state().map(|s| s["external_links"].clone()).unwrap_or_default();
    r.check(
        "W-20",
        links.as_array().is_some_and(|a| a.iter().any(|u| u.as_str().is_some_and(|u| u.starts_with("https://azure.microsoft.com/")))),
        format!("申请密钥只记录、不打开:{links}"),
    );

    // ---------- W-19 停用后 ----------
    for id in ["azure", "google", "youdao", "deepl"] {
        let _ = app.action("translator_set", json!({"id": id, "enabled": false}));
    }
    if let Ok(id) = popup(&app, SENTENCE) {
        let t = wait_popup_text(&app, id, "还没有可用的翻译引擎");
        r.check("W-19", t.is_ok(), "密钥还在、只是停用时同样是\"还没有可用的翻译引擎\"");
    }
    close_all(&app);
    // W-16 的后半:没有引擎时 xyzzyq 是"没有找到"
    if let Ok(id) = popup(&app, "xyzzyq") {
        let _ = online_idle(&app);
        let t = wait_popup_text(&app, id, "没有找到");
        r.check("W-16", t.is_ok(), format!("四家都停用后 xyzzyq:{t:?}"));
    }
    close_all(&app);

    // ---------- W-22 请求在途时关框 ----------
    set_keys(&app, &mut r);
    let _ = use_mock(&app, &m, None);
    m.set_word("hello", Rule::delay(2000));
    m.set_service("azure", Rule::delay(2000));
    let c_before = app.get("/console?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
    let ids: Vec<u64> = ["hello", SENTENCE].iter().filter_map(|t| popup(&app, t).ok()).collect();
    for id in &ids {
        let _ = pop_op(&app, *id, json!({"op": "close"}));
    }
    std::thread::sleep(Duration::from_secs(3));
    let s = app.state().unwrap_or_default();
    let idle = online_idle(&app);
    let console = app.get(&format!("/console?since={c_before}")).ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    r.check(
        "W-22",
        ids.len() == 2 && popups(&s).is_empty() && s["pid"].is_u64() && idle.is_ok() && console.is_empty(),
        format!("关框 3 秒后:popups {},等在线结束 {idle:?},新报错 {}", popups(&s).len(), console.len()),
    );
    m.reset_rules();

    // ---------- W-21 密钥不外泄 ----------
    let mut leaks = Vec::new();
    let mut texts: Vec<(String, String)> = vec![
        ("state".into(), app.state().map(|v| v.to_string()).unwrap_or_default()),
        ("online".into(), app.get("/online?since=0").map(|v| v.to_string()).unwrap_or_default()),
        ("console".into(), app.get("/console?since=0").map(|v| v.to_string()).unwrap_or_default()),
    ];
    let w24 = app.get(&format!("/console?since={console0}")).ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    save("translate-final-state.json", &pretty(&app.state().unwrap_or_default()));
    save("translate-online-requests.json", &pretty(&app.get("/online?since=0").unwrap_or_default()));
    save("translate-mock-requests.txt", m.redacted(KEYS).as_bytes());
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    for entry in walk(&t) {
        if let Ok(bytes) = std::fs::read(&entry) {
            texts.push((entry.display().to_string(), String::from_utf8_lossy(&bytes).to_string()));
        }
    }
    for (where_, text) in &texts {
        for k in KEYS {
            if text.contains(k) {
                leaks.push(format!("{k} 出现在 {where_}"));
            }
        }
    }
    r.check("W-21", leaks.is_empty(), format!("测试目录(含 app.log 即标准输出和标准错误)、状态、请求记录、页面报错里没有假密钥:{leaks:?}"));

    // ---------- W-24 ----------
    let bad: Vec<&Value> = w24.iter().filter(|e| e["category"] == "builtin" || e["category"] == "shell").collect();
    r.check("W-24", bad.is_empty(), format!("builtin / shell 类的页面报错 {} 条:{bad:?}", bad.len()));

    drop(tmp);
    user_dirs.after(&mut r);
    r.check("A-05", clipboard::sequence() == seq_before, "系统剪贴板的序号前后相同");
    r.finish();
}

/// 目录下的所有文件(WebView2 的数据目录除外:里面是浏览器自己的缓存)
fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "webview" || n == "index") {
                continue;
            }
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

// ---------------- 性能 ----------------

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { f64::NAN } else { v[v.len() / 2] }
}

const WORDS: &[&str] = &["went", "gone", "study", "bigger", "house", "water", "light", "take", "give", "make", "run", "open"];

#[test]
#[ignore = "性能;用发布构建单独跑"]
fn stage7_perf() {
    ui::require_dicts();
    let mut r = report("perf");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage7-perf");
    let app = launch(&tmp, &dicts);
    let _ = use_mock(&app, &m, None);
    let bslot = bing_slot(&app.state().unwrap_or_default());
    for w in WORDS {
        let _ = lookup_all(&app, w);
    }

    // T-01:本地结果不被在线拖慢
    let page_ms = |word: &str| -> Option<f64> {
        let t = Instant::now();
        let q = start_lookup(&app, word).ok()?;
        app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000})).ok()?;
        Some(t.elapsed().as_secs_f64() * 1000.0)
    };
    // 启用 / 停用交替进行,免得先后顺序带来偏差;每个词先各查一次热身
    m.set_service("bing", Rule::delay(3000));
    let (mut off, mut on) = (Vec::new(), Vec::new());
    for round in 0..2 {
        for w in &WORDS[..10] {
            for enabled in [false, true] {
                let _ = app.action("set_dict_enabled", json!({"slot": bslot, "enabled": enabled}));
                let _ = app.idle();
                let _ = use_mock(&app, &m, None); // 清缓存:每次都真的在等 Bing
                let ms = page_ms(w);
                let _ = online_idle(&app);
                if round == 1 {
                    if enabled { on.extend(ms) } else { off.extend(ms) }
                }
            }
        }
    }
    let (a, b) = (median(off.clone()), median(on.clone()));
    r.note("T-01", format!("主窗口:停用 B {a:.1} ms,启用 B 且晚 3 秒回 {b:.1} ms,差 {:.1} ms", b - a));
    r.note("T-01", format!("停用 {off:.0?};启用 {on:.0?}"));
    let _ = app.action("set_dict_enabled", json!({"slot": bslot, "enabled": true}));

    // T-02:取词框
    let popup_ms = |word: &str| -> Option<f64> {
        let t = Instant::now();
        let id = popup(&app, word).ok()?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        close_all(&app);
        let _ = id;
        Some(ms)
    };
    let mut on = Vec::new();
    for w in &WORDS[..10] {
        let _ = use_mock(&app, &m, None);
        on.extend(popup_ms(w));
        let _ = online_idle(&app);
    }
    let _ = app.action("set_dict_enabled", json!({"slot": bslot, "enabled": false}));
    let mut off = Vec::new();
    for w in &WORDS[..10] {
        off.extend(popup_ms(w));
    }
    let (a, b) = (median(off), median(on));
    r.note("T-02", format!("取词框:停用 B {a:.1} ms,启用 B 且晚 3 秒回 {b:.1} ms,差 {:.1} ms", b - a));
    m.reset_rules();

    // T-03:在线结果的显示
    let _ = app.action("set_dict_enabled", json!({"slot": bslot, "enabled": true}));
    let hello = std::fs::read_to_string(mock::samples_dir().join("bing_hello.html")).unwrap();
    let mut t3 = Vec::new();
    for i in 0..10 {
        let w = format!("perfword{i}");
        m.set_word(&w, Rule::body(hello.clone()));
        let t = Instant::now();
        if start_lookup(&app, &w).is_ok() && bframe(&app, "main").is_ok() {
            t3.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let _ = online_idle(&app);
    }
    r.note("T-03", format!("从发起查询到 B 框架加载完,中位数 {:.1} ms({t3:?})", median(t3.clone())));

    // T-05:默认超时
    let _ = use_mock(&app, &m, None);
    m.set_word("timeoutword", Rule::hang());
    let t = Instant::now();
    let _ = start_lookup(&app, "timeoutword");
    let _ = app.post("/wait", json!({"until": "online_idle", "timeout_ms": 20000}));
    r.note("T-05", format!("假服务器不回复:{:.2} s 后显示不可用", t.elapsed().as_secs_f64()));
    m.reset_rules();

    // T-06:翻译
    set_keys(&app, &mut r);
    let mut t6 = Vec::new();
    for i in 0..10 {
        let text = format!("{SENTENCE} number {i}");
        let t = Instant::now();
        if let Ok(id) = popup(&app, &text)
            && wait_popup_text(&app, id, "azure:").is_ok()
        {
            t6.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        close_all(&app);
    }
    r.note("T-06", format!("框显示到译文出现,中位数 {:.1} ms", median(t6)));

    // T-07:内存
    let mem = |app: &App| app.state().ok().and_then(|s| s["memory"]["private_bytes"].as_u64()).unwrap_or(0);
    let before = mem(&app);
    for i in 0..200 {
        let w = format!("memword{i}");
        m.set_word(&w, Rule::body(hello.clone()));
        let _ = lookup_all(&app, &w);
    }
    let after = mem(&app);
    r.note("T-07", format!("连续查 200 个词:专用字节 {:.1} MB → {:.1} MB,增长 {:.1} MB", before as f64 / 1048576.0, after as f64 / 1048576.0, (after as f64 - before as f64) / 1048576.0));

    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    r.finish();
}
