//! 第 13 阶段(翻译页的 Markdown)的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、**不联网**。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests stage13_ui
//!
//! 四家翻译引擎都由本进程里的假服务器回答(`crates/online/tests/mock`):`ok-…` 的密钥成功,每条译文为
//! `<引擎>:<原条>`(标签和占位符原样带回);`drop-…` 删掉每条的第一个标签;`count-…` 每次少回一条。
//! 报告、状态快照、截图写到 `target/qy-itest/stage13/`。验收标准见 `docs/验收/第13阶段-Markdown翻译.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage13";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";
const TR: u64 = 2000;
const AZURE: u64 = TR;
const GOOGLE: u64 = TR + 1;
const YOUDAO: u64 = TR + 2;
const DEEPL: u64 = TR + 3;
const LONG: &str = "The quick brown fox jumps over the lazy dog.";
/// README 里代码块的内容:不应出现在任何请求里
const CODE: [&str; 3] = ["mkdir -p", "println!", "lantern --version"];

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 13 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn sample(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../online/tests/samples/markdown").join(name);
    std::fs::read_to_string(p).expect("样例").replace("\r\n", "\n")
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

fn use_mock(app: &App, m: &Mock) -> Result<Value, String> {
    let e = m.endpoints();
    let endpoints = json!({
        "bing": e.bing, "azure": e.azure, "google": e.google, "youdao": e.youdao, "deepl": e.deepl, "deepl_free": e.deepl_free,
        "openai": e.openai, "anthropic": e.anthropic, "deepseek": e.deepseek, "gemini": e.gemini,
    });
    app.post("/options", json!({"online": {"endpoints": endpoints, "block_external": true}}))
}

/// 引擎的密钥字段,前缀决定假服务器怎么回
fn fields(id: &str, prefix: &str) -> Value {
    match id {
        "youdao" => json!({"app_id": format!("{prefix}-app"), "secret": format!("{prefix}-app-secret")}),
        _ => json!({"key": format!("{prefix}-{id}-key")}),
    }
}

fn set_key(app: &App, r: &mut Report, id: &str, prefix: &str) {
    r.ok("准备", app.action("translator_set", json!({"id": id, "fields": fields(id, prefix), "enabled": true})));
}

fn set_keys(app: &App, r: &mut Report) {
    for id in ["azure", "google", "youdao", "deepl"] {
        set_key(app, r, id, "ok");
    }
}

fn tr(app: &App, body: Value) -> Result<Value, String> {
    app.action("translate", body)
}

fn tstate(app: &App) -> Value {
    app.state().map(|s| s["translate"].clone()).unwrap_or_default()
}

fn wait_tr(app: &App, secs: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(secs), |s| f(&s["translate"])).map(|s| s["translate"].clone())
}

/// 等翻译完成(之前就是"完成"时,先等它离开再回来:提交后请求在同一次调用里发出,状态马上变成"加载中")
fn wait_done(app: &App) -> Result<Value, String> {
    wait_tr(app, 20, |t| t["state"] == "done" || t["state"] == "failed")
}

/// 设原文并等后台识别算完
fn set_text(app: &App, r: &mut Report, id: &str, text: &str) -> Value {
    r.ok(id, tr(app, json!({"op": "set_text", "text": text})));
    wait_tr(app, 3, |t| t["text"] == text && t["markdown"]["pending"] == false).unwrap_or_else(|_| tstate(app))
}

/// 提交并等这一次的结果(结果文字含 `mark`)
fn submit_wait(app: &App, r: &mut Report, id: &str, mark: &str) -> Value {
    r.ok(id, tr(app, json!({"op": "submit"})));
    wait_tr(app, 20, |t| t["state"] == "failed" || (t["state"] == "done" && t["result"].as_str().is_some_and(|x| x.contains(mark))))
        .unwrap_or_else(|_| tstate(app))
}

fn snap(app: &App, name: &str) {
    if let Ok(s) = app.state() {
        save(&format!("{name}.json"), &serde_json::to_vec_pretty(&s).unwrap_or_default());
    }
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    std::thread::sleep(Duration::from_millis(400));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("截图 {name}:{e}")),
    }
}

fn key(app: &App, keys: &str) -> Result<Value, String> {
    app.action("key", json!({"keys": keys}))
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

fn rect_h(v: &Value) -> Option<f64> {
    v["h"].as_f64()
}

/// 状态里的着色个数 → 与 `highlight_spans` 直接算出的个数比较
fn expected_highlights(text: &str) -> Value {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, s) in online::markdown::highlight_spans(text) {
        *m.entry(s.slug()).or_insert(0) += 1;
    }
    json!(m)
}

/// 受保护的部分逐字节相同(假引擎不调换先后,按顺序比)
fn protected_same(result: &str, original: &str) -> bool {
    online::markdown::protected(result) == online::markdown::protected(original)
}

/// 请求正文(Youdao 是表单,取 q)
fn request_text(q: &mock::Rec) -> String {
    if q.service() == "youdao" { q.form("q").unwrap_or_default() } else { mock::percent_decode(&q.body) }
}

/// 请求里发出的条数
fn request_items(q: &mock::Rec) -> usize {
    let v: Value = serde_json::from_str(&q.body).unwrap_or_default();
    match q.service() {
        "azure" => v.as_array().map_or(0, |a| a.len()),
        "google" => v["q"].as_array().map_or(0, |a| a.len()),
        "deepl" => v["text"].as_array().map_or(0, |a| a.len()),
        _ => q.form("q").map_or(0, |s| s.lines().count()),
    }
}

fn user_dirs() -> Vec<String> {
    let mut out = Vec::new();
    for var in ["APPDATA", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(var) else { continue };
        let mut stack = vec![PathBuf::from(base).join("QingYuDict")];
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

// ---------------- W-01、W-02、W-11、W-13 输入框 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_input() {
    ui::require_dicts();
    let mut r = report("input");
    let dirs0 = user_dirs();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-input");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));

    // ---------- W-01 纯文字不变 ----------
    for (name, text) in [("长句", LONG.to_string()), ("plain_steps", sample("plain_steps.txt")), ("plain_email", sample("plain_email.txt"))] {
        let t = set_text(&app, &mut r, "W-01", &text);
        r.check("W-01", t["markdown"]["input"] == false && t["markdown"]["highlights"] == json!({}), format!("{name}:不是 Markdown,不着色"));
        m.clear();
        let t = submit_wait(&app, &mut r, "W-01", "azure:");
        let reqs = m.requests();
        let body: Value = reqs.first().map(|q| serde_json::from_str(&q.body).unwrap_or_default()).unwrap_or_default();
        let clean = text.trim();
        r.check(
            "W-01",
            reqs.len() == 1
                && reqs[0].service() == "azure"
                && reqs[0].q("textType").is_none()
                && body == json!([{"Text": clean}])
                && t["markdown"]["submitted"] == false
                && t["markdown"]["result_widget"] == "textarea"
                && t["markdown"]["view"].is_null()
                && t["result"] == format!("azure:{clean}"),
            format!("{name}:Azure 一个请求,没有 textType,正文 [{{Text: 原文}}];译文区 {}", t["markdown"]["result_widget"]),
        );
    }
    shot(&app, &mut r, "W-01", "w01-plain.png");

    // ---------- W-02 识别和着色 ----------
    let readme = sample("readme_en.md");
    let t = set_text(&app, &mut r, "W-02", &readme);
    let ev = online::markdown::evidence(&readme);
    let want = expected_highlights(&readme);
    r.check(
        "W-02",
        t["markdown"]["input"] == true
            && t["markdown"]["evidence"] == json!({"strong": ev.strong, "weak": ev.weak})
            && t["markdown"]["highlights"] == want
            && t["text"] == readme,
        format!("README:识别 {},依据 {},着色 {}(应为 {want});文字不变", t["markdown"]["input"], t["markdown"]["evidence"], t["markdown"]["highlights"]),
    );
    shot(&app, &mut r, "W-02", "w02-readme-input.png");
    let t = set_text(&app, &mut r, "W-02", LONG);
    r.check("W-02", t["markdown"]["input"] == false && t["markdown"]["highlights"] == json!({}), "换成普通英文:不着色、没有标签");

    // ---------- W-11 语言识别 ----------
    let zh = sample("readme_zh.md");
    let t = set_text(&app, &mut r, "W-11", &zh);
    let pd = &t["markdown"]["prose_detect"];
    let whole = &t["detect"];
    r.check(
        "W-11",
        t["hint"] == "中文 → 英文" && pd["zh"].as_i64() > pd["en"].as_i64() && whole["en"].as_i64() > whole["zh"].as_i64(),
        format!("提示 {};正文打分 {pd};整段打分 {whole}", t["hint"]),
    );
    m.clear();
    let _ = submit_wait(&app, &mut r, "W-11", "azure:");
    let az = m.requests().into_iter().find(|q| q.service() == "azure");
    r.check("W-11", az.as_ref().is_some_and(|q| q.q("to") == Some("en")), format!("请求的目标语言:{:?}", az.as_ref().and_then(|q| q.q("to"))));

    // ---------- W-13 输入框与第 12 阶段一样 ----------
    let s = app.state().unwrap_or_default();
    r.check(
        "W-13",
        s["translate"]["markdown"]["input_font"] == s["theme"]["ui_font"] && s["translate"]["markdown"]["input_font"].as_str().is_some_and(|f| !f.is_empty()),
        format!("输入框字体 {} 与界面字体 {} 相同", s["translate"]["markdown"]["input_font"], s["theme"]["ui_font"]),
    );
    let lines = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let mut heights = Vec::new();
    for (name, text) in [("空", String::new()), ("1 行", "one".to_string()), ("10 行", lines(10)), ("20 行", lines(20))] {
        let _ = set_text(&app, &mut r, "W-13", &text);
        // 换行后的行数在排版之后才知道,晚一帧
        std::thread::sleep(Duration::from_millis(400));
        let _ = app.action("tab_strip", json!({"op": "frame"}));
        std::thread::sleep(Duration::from_millis(200));
        heights.push((name, rect_h(&tstate(&app)["input_bounds"]).unwrap_or(0.)));
    }
    // 第 12 阶段实测:空的输入框 89.33(证据 第12阶段/layout.json);每多一行加一个行高,10 行封顶
    let h0 = heights[0].1;
    let row = (h0 - 18.) / 4.;
    let ok = (h0 - 89.33).abs() <= 1.
        && (heights[1].1 - h0).abs() <= 1.
        && (heights[2].1 - (h0 + 6. * row)).abs() <= 1.
        && (heights[3].1 - heights[2].1).abs() <= 1.;
    r.check("W-13", ok, format!("高度 {heights:?}(第 12 阶段:空 89.33,10 行 = 空 + 6 行高,20 行同 10 行)"));
    // Enter 换行、Ctrl+Enter 提交
    let _ = set_text(&app, &mut r, "W-13", "# Title");
    r.ok("W-13", tr(&app, json!({"op": "select", "box": "input", "start": 7, "end": 7})));
    r.ok("W-13", key(&app, "enter"));
    r.ok("W-13", app.action("type", json!({"text": "body text"})));
    let t = wait_tr(&app, 3, |t| t["text"] == "# Title\nbody text").unwrap_or_else(|_| tstate(&app));
    r.check("W-13", t["text"] == "# Title\nbody text", format!("Enter 换行:{:?}", t["text"]));
    m.clear();
    r.ok("W-13", key(&app, "ctrl-enter"));
    let t = wait_tr(&app, 10, |t| t["state"] == "done" && t["submitted"] == "# Title\nbody text").unwrap_or_else(|_| tstate(&app));
    r.check("W-13", t["submitted"] == "# Title\nbody text" && t["text"] == "# Title\nbody text" && m.count("azure") == 1, "Ctrl+Enter 提交,不插入换行");
    // 进入翻译页时全选
    r.ok("W-13", app.action("set_view", json!({"view": "lookup"})));
    r.ok("W-13", app.action("set_view", json!({"view": "translate"})));
    let t = wait_tr(&app, 3, |t| t["focused"] == true).unwrap_or_else(|_| tstate(&app));
    let n = t["text"].as_str().map_or(0, |s| s.chars().count());
    r.check("W-13", t["focused"] == true && t["selection"] == json!({"start": 0, "end": n}), format!("进入翻译页:焦点 {},选区 {}", t["focused"], t["selection"]));

    snap(&app, "input-final");
    g02(&app, &mut r);
    let _ = app.quit(tmp.path());
    r.check("G-03", dirs0 == user_dirs(), "%APPDATA%、%LOCALAPPDATA% 下的 QingYuDict 前后一致");
    r.finish();
}

// ---------------- W-03 ~ W-06、W-12 翻译 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_translate() {
    ui::require_dicts();
    let mut r = report("translate");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-translate");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));
    let readme = sample("readme_en.md");
    let tables = sample("tables.md");

    // ---------- W-03 Azure 翻译 README ----------
    let _ = set_text(&app, &mut r, "W-03", &readme);
    m.clear();
    let t = submit_wait(&app, &mut r, "W-03", "azure:");
    let reqs = m.requests();
    let result = t["result"].as_str().unwrap_or("").to_string();
    let segs = t["markdown"]["segments"].as_u64().unwrap_or(0) as usize;
    let no_code = reqs.iter().all(|q| CODE.iter().all(|c| !request_text(q).contains(c)));
    r.check(
        "W-03",
        reqs.len() == 1 && reqs[0].q("textType") == Some("html") && request_items(&reqs[0]) == segs && segs > 0 && no_code,
        format!("1 个请求,textType=html,{} 条 = 段数 {segs};请求里没有代码块的内容:{no_code}", reqs.first().map_or(0, request_items)),
    );
    r.check(
        "W-03",
        t["state"] == "done"
            && protected_same(&result, &readme)
            && result.contains("# azure:")
            && t["markdown"]["view"] == "rendered"
            && t["markdown"]["result_widget"] == "textview",
        format!("组装的 Markdown;受保护部分相同 {};视图 {} {}", protected_same(&result, &readme), t["markdown"]["view"], t["markdown"]["result_widget"]),
    );
    save("w03-result.md", result.as_bytes());
    shot(&app, &mut r, "W-03", "w03-preview.png");

    // ---------- W-12 缓存和"原文已修改" ----------
    m.clear();
    r.ok("W-12", tr(&app, json!({"op": "submit"})));
    std::thread::sleep(Duration::from_millis(500));
    r.check("W-12", m.requests().is_empty(), "再提交同一段:没有新请求");
    r.ok("W-12", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    let _ = wait_tr(&app, 20, |t| t["state"] == "done" && t["result"].as_str().is_some_and(|x| x.contains("google:")));
    r.ok("W-12", tr(&app, json!({"op": "tab", "key": AZURE})));
    std::thread::sleep(Duration::from_millis(300));
    r.check("W-12", m.count("google") == 1 && m.count("azure") == 0, format!("点 Google 发 {} 个,点回 Azure 不重发({})", m.count("google"), m.count("azure")));
    let edited = format!("{readme}x");
    let t = set_text(&app, &mut r, "W-12", &edited);
    r.check("W-12", t["stale"] == "text", format!("改一个字:stale = {}", t["stale"]));
    m.clear();
    r.ok("W-12", tr(&app, json!({"op": "tab", "key": DEEPL})));
    let t = wait_tr(&app, 20, |t| t["state"] == "done" && t["result"].as_str().is_some_and(|x| x.contains("deepl:"))).unwrap_or_else(|_| tstate(&app));
    let dl = m.requests().into_iter().find(|q| q.service() == "deepl");
    r.check(
        "W-12",
        dl.as_ref().is_some_and(|q| !request_text(q).contains("x\"]")) && t["submitted"] == readme.trim(),
        "点 DeepL:翻的是修改前的原文",
    );

    // ---------- W-04 四家各翻 README 和 tables.md ----------
    for (doc, text, counts) in [("readme", &readme, [1usize, 1, 1, 1]), ("tables", &tables, [1, 2, 1, 3])] {
        // 加一行注释,与前面翻过的原文不同(否则用缓存,不发请求)
        let text = &format!("{text}\n<!-- w04 -->\n");
        let _ = set_text(&app, &mut r, "W-04", text);
        for (i, (id, k)) in [("azure", AZURE), ("google", GOOGLE), ("youdao", YOUDAO), ("deepl", DEEPL)].into_iter().enumerate() {
            m.clear();
            r.ok("W-04", tr(&app, json!({"op": "tab", "key": k})));
            r.ok("W-04", tr(&app, json!({"op": "submit"})));
            let t = wait_tr(&app, 30, |t| {
                t["active_tab"] == k && (t["state"] == "failed" || (t["state"] == "done" && t["result"].as_str().is_some_and(|x| x.contains(&format!("{id}:")))))
            })
            .unwrap_or_else(|_| tstate(&app));
            let reqs: Vec<_> = m.requests().into_iter().filter(|q| q.service() == id).collect();
            let result = t["result"].as_str().unwrap_or("");
            let marks = reqs.iter().all(|q| match id {
                "azure" => q.q("textType") == Some("html"),
                "google" => q.body.contains("\"format\":\"html\""),
                "deepl" => q.body.contains("\"tag_handling\":\"html\""),
                _ => true,
            });
            r.check(
                "W-04",
                t["state"] == "done" && reqs.len() == counts[i] && marks && protected_same(result, text),
                format!("{id} {doc}:{} 个请求(应为 {}),标记参数 {marks},受保护部分相同 {}", reqs.len(), counts[i], protected_same(result, text)),
            );
        }
    }

    // ---------- W-05 第一级失败 → 第二级(Google drop-)----------
    set_key(&app, &mut r, "google", "drop");
    let _ = set_text(&app, &mut r, "W-05", &readme);
    m.clear();
    r.ok("W-05", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    r.ok("W-05", tr(&app, json!({"op": "submit"})));
    let t = wait_tr(&app, 30, |t| t["active_tab"] == GOOGLE && (t["state"] == "done" || t["state"] == "failed")).unwrap_or_else(|_| tstate(&app));
    let reqs: Vec<_> = m.requests().into_iter().filter(|q| q.service() == "google").collect();
    let tagged = online::markdown::plan(&readme)
        .segments
        .iter()
        .filter(|s| online::markdown::encode(s, online::markdown::Markup::Html).is_some_and(|e| e.contains('<')))
        .count();
    let split = t["markdown"]["last"]["split"].as_u64().unwrap_or(0) as usize;
    let result = t["result"].as_str().unwrap_or("");
    r.check(
        "W-05",
        t["state"] == "done"
            && reqs.len() == 2
            && reqs[1].body.contains("\"format\":\"text\"")
            && split == tagged
            && protected_same(result, &readme),
        format!("{} 个请求(第二个 format=text);拆开 {split} 段(含标签的段 {tagged});受保护部分相同 {}", reqs.len(), protected_same(result, &readme)),
    );
    shot(&app, &mut r, "W-05", "w05-split-note.png");
    snap(&app, "w05");
    set_key(&app, &mut r, "google", "ok");

    // ---------- W-06 第二级也不对 → 保留原文(DeepL count-)----------
    set_key(&app, &mut r, "deepl", "count");
    let _ = set_text(&app, &mut r, "W-06", &format!("{readme}\n"));
    r.ok("W-06", tr(&app, json!({"op": "tab", "key": DEEPL})));
    r.ok("W-06", tr(&app, json!({"op": "submit"})));
    let t = wait_tr(&app, 30, |t| t["active_tab"] == DEEPL && (t["state"] == "done" || t["state"] == "failed")).unwrap_or_else(|_| tstate(&app));
    let kept = t["markdown"]["last"]["kept"].as_u64().unwrap_or(0);
    let result = t["result"].as_str().unwrap_or("");
    r.check(
        "W-06",
        t["state"] == "done" && kept > 0 && protected_same(result, &readme),
        format!("状态 {};保留原文 {kept} 段;受保护部分相同 {}", t["state"], protected_same(result, &readme)),
    );
    shot(&app, &mut r, "W-06", "w06-kept-note.png");
    snap(&app, "w06");
    set_key(&app, &mut r, "deepl", "ok");

    g02(&app, &mut r);
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-07、W-08 分批 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_batches() {
    ui::require_dicts();
    let mut r = report("batches");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-batches");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));
    let tables = sample("tables.md");

    // ---------- W-07 分批和进度 ----------
    let _ = set_text(&app, &mut r, "W-07", &tables);
    r.ok("W-07", tr(&app, json!({"op": "tab", "key": DEEPL})));
    m.set_service("deepl", Rule::delay(1000));
    m.clear();
    r.ok("W-07", tr(&app, json!({"op": "submit"})));
    let mut seen: Vec<Value> = Vec::new();
    let mut shot_taken = false;
    let start = Instant::now();
    let mut switched = false;
    while start.elapsed() < Duration::from_secs(15) {
        let t = tstate(&app);
        let p = t["markdown"]["progress"].clone();
        if !p.is_null() && seen.last() != Some(&p) {
            seen.push(p.clone());
        }
        if p == json!({"done": 1, "total": 3}) && !shot_taken {
            shot(&app, &mut r, "W-07", "w07-progress.png");
            shot_taken = true;
            // 其间切到查词页再切回
            let _ = app.action("set_view", json!({"view": "lookup"}));
            let _ = app.action("set_view", json!({"view": "translate"}));
            switched = true;
        }
        if t["state"] == "done" || t["state"] == "failed" {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let t = tstate(&app);
    let reqs: Vec<_> = m.requests().into_iter().filter(|q| q.service() == "deepl").collect();
    // 一个接一个:每批晚 1 秒回,后一个到达时前一个已回复
    let sequential = reqs.windows(2).all(|w| w[1].at.duration_since(w[0].at) >= Duration::from_millis(950));
    r.check(
        "W-07",
        reqs.len() == 3 && sequential,
        format!("{} 个请求,一个接一个:{sequential}(间隔 {:?})", reqs.len(), reqs.windows(2).map(|w| w[1].at.duration_since(w[0].at)).collect::<Vec<_>>()),
    );
    let want = [json!({"done": 0, "total": 3}), json!({"done": 1, "total": 3}), json!({"done": 2, "total": 3})];
    r.check("W-07", seen.starts_with(&want[..1]) && want.iter().all(|w| seen.contains(w)), format!("进度依次:{seen:?}"));
    r.check("W-07", t["state"] == "done" && switched && protected_same(t["result"].as_str().unwrap_or(""), &tables), "切页后结果照常到达");
    m.reset_rules();

    // ---------- W-08 批中出错 ----------
    let _ = set_text(&app, &mut r, "W-08", &format!("{tables}\n<!-- w08 -->\n"));
    m.set_service("deepl", Rule::status(503).nth(2));
    m.clear();
    r.ok("W-08", tr(&app, json!({"op": "submit"})));
    let t = wait_tr(&app, 20, |t| t["state"] == "failed" || t["state"] == "done").unwrap_or_else(|_| tstate(&app));
    r.check(
        "W-08",
        t["state"] == "failed" && t["message"] == "连不上 DeepL:服务器返回 503" && t["button"] == "retry" && t["result"].is_null(),
        format!("第二批 503:{} {} {};不显示一半的译文", t["state"], t["message"], t["button"]),
    );
    shot(&app, &mut r, "W-08", "w08-failed.png");
    m.reset_rules();
    m.clear();
    r.ok("W-08", tr(&app, json!({"op": "retry"})));
    let t = wait_tr(&app, 20, |t| t["state"] == "done" || t["state"] == "failed").unwrap_or_else(|_| tstate(&app));
    r.check("W-08", t["state"] == "done" && m.count("deepl") == 3, format!("重试:三批重发({}),{}", m.count("deepl"), t["state"]));

    g02(&app, &mut r);
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-09、W-10 视图、复制、查词 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_views() {
    ui::require_dicts();
    let mut r = report("views");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-views");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));
    let readme = sample("readme_en.md");

    // ---------- W-09 预览 / 源码 / 复制 ----------
    let _ = set_text(&app, &mut r, "W-09", &readme);
    let t = submit_wait(&app, &mut r, "W-09", "azure:");
    let result = t["result"].as_str().unwrap_or("").to_string();
    r.ok("W-09", tr(&app, json!({"op": "view", "mode": "source"})));
    let t = wait_tr(&app, 3, |t| t["markdown"]["result_widget"] == "editor").unwrap_or_else(|_| tstate(&app));
    let rh = &t["markdown"]["result_highlights"];
    r.check(
        "W-09",
        t["markdown"]["view"] == "source" && rh.as_object().is_some_and(|o| !o.is_empty()),
        format!("源码视图 {},着色 {rh}", t["markdown"]["result_widget"]),
    );
    shot(&app, &mut r, "W-09", "w09-source.png");
    r.ok("W-09", tr(&app, json!({"op": "copy"})));
    let c1 = app.state().map(|s| s["clipboard"]["last"].clone()).unwrap_or_default();
    r.ok("W-09", tr(&app, json!({"op": "view", "mode": "rendered"})));
    r.ok("W-09", tr(&app, json!({"op": "copy"})));
    let c2 = app.state().map(|s| s["clipboard"]["last"].clone()).unwrap_or_default();
    // 状态里的剪贴板只给开头一段:按前缀比
    let c1s = c1.as_str().unwrap_or("");
    r.check(
        "W-09",
        c1s.len() > 50 && result.starts_with(c1s) && c2 == c1,
        format!("两种视图下复制的都是 Markdown 源码(剪贴板开头 {} 字与 result 相同)", c1s.chars().count()),
    );
    r.ok("W-09", tr(&app, json!({"op": "view", "mode": "source"})));
    r.ok("W-09", tr(&app, json!({"op": "tab", "key": GOOGLE})));
    let _ = wait_tr(&app, 20, |t| t["state"] == "done" && t["result"].as_str().is_some_and(|x| x.contains("google:")));
    let _ = set_text(&app, &mut r, "W-09", "# Another\n\n- one\n- two");
    let t = submit_wait(&app, &mut r, "W-09", "google:");
    r.check("W-09", t["markdown"]["view"] == "source", format!("换引擎、换原文后视图仍是 {}", t["markdown"]["view"]));
    let bad = tr(&app, json!({"op": "view", "mode": "preview"}));
    r.check("W-09", bad.is_err(), format!("不认识的 mode → 出错:{bad:?}"));

    // ---------- W-10 查词 ----------
    // 源码视图:选中一个英文词(结果是 "# google:Another…",google 在第 3 ~ 8 个字符)
    let start = Instant::now();
    let mut sel = tr(&app, json!({"op": "select", "box": "result", "start": 2, "end": 8}));
    while sel.is_err() && start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(100));
        sel = tr(&app, json!({"op": "select", "box": "result", "start": 2, "end": 8}));
    }
    r.ok("W-10", sel);
    let t = wait_tr(&app, 3, |t| !t["lookup_button"].is_null()).unwrap_or_else(|_| tstate(&app));
    r.check("W-10", t["lookup_button"]["word"] == "google" && t["lookup_button"]["box"] == "result", format!("源码视图选中:{}", t["lookup_button"]));
    r.ok("W-10", tr(&app, json!({"op": "lookup"})));
    let s = app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == "google"))
    });
    r.check("W-10", s.is_ok(), "取词框查 google");
    // 预览视图:Azure 回 ["quick", "brown"]
    r.ok("W-10", tr(&app, json!({"op": "view", "mode": "rendered"})));
    r.ok("W-10", tr(&app, json!({"op": "tab", "key": AZURE})));
    let body = json!([
        {"translations": [{"text": "quick", "to": "zh-Hans"}]},
        {"translations": [{"text": "brown", "to": "zh-Hans"}]},
    ]);
    m.set_service("azure", Rule::body(body.to_string()));
    let _ = set_text(&app, &mut r, "W-10", "# Title\n\nbody");
    let t = submit_wait(&app, &mut r, "W-10", "quick");
    r.check("W-10", t["result"] == "# quick\n\nbrown" && t["markdown"]["result_widget"] == "textview", format!("译文 {:?}", t["result"]));
    let bad = tr(&app, json!({"op": "select", "box": "result", "start": 0, "end": 3}));
    r.check("W-10", bad.as_ref().is_err_and(|e| e.contains("预览视图不能按位置选中")), format!("预览里按位置选 → 400:{bad:?}"));
    r.ok("W-10", tr(&app, json!({"op": "select_all", "box": "result"})));
    let t = wait_tr(&app, 3, |t| !t["lookup_button"].is_null()).unwrap_or_else(|_| tstate(&app));
    r.check("W-10", t["lookup_button"]["word"] == "quick brown", format!("预览全选:{}", t["lookup_button"]));
    shot(&app, &mut r, "W-10", "w10-preview-lookup.png");
    r.ok("W-10", tr(&app, json!({"op": "lookup"})));
    let s = app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == "quick brown"))
    });
    r.check("W-10", s.is_ok(), "取词框查 quick brown");
    m.reset_rules();
    // 结果不是 Markdown 时切视图 → 出错
    let _ = set_text(&app, &mut r, "W-10", LONG);
    let _ = submit_wait(&app, &mut r, "W-10", "azure:");
    let bad = tr(&app, json!({"op": "view", "mode": "source"}));
    r.check("W-10", bad.is_err(), format!("纯文字的译文切视图 → 出错:{bad:?}"));

    snap(&app, "views-final");
    g02(&app, &mut r);
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- W-14 截图 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_screens() {
    ui::require_dicts();
    let mut r = report("screens");
    platform::screen::set_dpi_aware();
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-screens");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    set_key(&app, &mut r, "google", "drop");
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));
    let readme = sample("readme_en.md");
    for n in [1u8, 5, 9, 13, 17, 4, 10] {
        r.ok("W-14", app.action("set_theme", json!({"preset": n})));
        let text = format!("{readme}\n<!-- {n} -->\n");
        let _ = set_text(&app, &mut r, "W-14", &text);
        shot(&app, &mut r, "W-14", &format!("theme{n:02}-input.png"));
        r.ok("W-14", tr(&app, json!({"op": "tab", "key": AZURE})));
        r.ok("W-14", tr(&app, json!({"op": "view", "mode": "rendered"})).or_else(|_| Ok(Value::Null)));
        let _ = submit_wait(&app, &mut r, "W-14", "azure:");
        let _ = tr(&app, json!({"op": "view", "mode": "rendered"}));
        shot(&app, &mut r, "W-14", &format!("theme{n:02}-preview.png"));
        let _ = tr(&app, json!({"op": "view", "mode": "source"}));
        shot(&app, &mut r, "W-14", &format!("theme{n:02}-source.png"));
        let _ = tr(&app, json!({"op": "view", "mode": "rendered"}));
        // 有说明行的结果:Google 用 drop- 密钥
        r.ok("W-14", tr(&app, json!({"op": "tab", "key": GOOGLE})));
        let _ = wait_tr(&app, 20, |t| t["active_tab"] == GOOGLE && t["state"] == "done");
        shot(&app, &mut r, "W-14", &format!("theme{n:02}-note.png"));
    }
    r.ok("W-14", app.action("set_theme", json!({"preset": 9})));
    let s = app.state().unwrap_or_default();
    let hwnd = s["window"]["hwnd"].as_i64().unwrap_or(0) as isize;
    let scale = s["window"]["scale"].as_f64().unwrap_or(1.) as f32;
    let old = platform::screen::window_rect(hwnd);
    let work = platform::screen::monitors().first().map(|m| m.work);
    if let (Some(old), Some(work)) = (old, work) {
        for (name, w, h) in [("min", (800. * scale) as i32, (520. * scale) as i32), ("1600", (1600. * scale) as i32, (900. * scale) as i32)] {
            platform::screen::move_window(hwnd, work.left, work.top, w.min(work.right - work.left), h.min(work.bottom - work.top));
            std::thread::sleep(Duration::from_millis(500));
            r.ok("W-14", tr(&app, json!({"op": "tab", "key": AZURE})));
            let _ = wait_tr(&app, 20, |t| t["state"] == "done");
            shot(&app, &mut r, "W-14", &format!("theme09-{name}-preview.png"));
        }
        platform::screen::move_window(hwnd, old.left, old.top, old.right - old.left, old.bottom - old.top);
    } else {
        r.fail("W-14", "拿不到窗口位置,没截最小和 1600 宽的图");
    }
    let _ = app.quit(tmp.path());
    r.finish();
}

// ---------------- T-01 ~ T-04 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage13_perf() {
    ui::require_dicts();
    let mut r = report("perf");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage13-perf");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m));
    set_keys(&app, &mut r);
    r.ok("准备", app.action("set_view", json!({"view": "translate"})));

    // 5000 字左右的 Markdown:README 重复;同样字数的纯文字
    let readme = sample("readme_en.md");
    // 重复到 5000 字以上,再截到 5000 字(截在一行的末尾)
    let mut md = String::new();
    while md.chars().count() < 5000 {
        md.push_str(&readme);
        md.push('\n');
    }
    let mut md: String = md.chars().take(5000).collect();
    if let Some(i) = md.rfind('\n') {
        md.truncate(i);
    }
    let plain: String = "word ".repeat(1000).chars().take(md.chars().count()).collect();
    r.note("T-01", format!("Markdown 原文 {} 字,纯文字 {} 字", md.chars().count(), plain.chars().count()));

    // ---------- T-01 打一个字到下一帧画完 ----------
    let type_n = |app: &App, r: &mut Report| -> Vec<f64> {
        let mut ms = Vec::new();
        for _ in 0..20 {
            let before = tstate(app)["timing"]["type_ms"].clone();
            r.ok("T-01", app.action("type", json!({"text": "a"})));
            if let Ok(t) = wait_tr(app, 3, |t| t["timing"]["type_ms"] != before && !t["timing"]["type_ms"].is_null())
                && let Some(x) = t["timing"]["type_ms"].as_f64()
            {
                ms.push(x);
            }
        }
        ms
    };
    let _ = set_text(&app, &mut r, "T-01", &plain);
    let p = median(type_n(&app, &mut r));
    let _ = set_text(&app, &mut r, "T-01", &md);
    let q = median(type_n(&app, &mut r));
    r.check(
        "T-01",
        p.zip(q).is_some_and(|(p, q)| q - p <= 5.),
        format!("纯文字打字中位数 {p:.2?} 毫秒,Markdown {q:.2?} 毫秒(阈值:多不超过 5)"),
    );

    // ---------- T-02 着色重新计算(本进程里用同样的函数量,调试/发布按本测试的构建)----------
    let mut ms = Vec::new();
    for _ in 0..20 {
        let t0 = Instant::now();
        let _ = online::markdown::evidence(&md);
        let _ = online::markdown::highlight_spans(&md);
        let _ = online::markdown::prose(&md);
        ms.push(t0.elapsed().as_secs_f64() * 1000.);
    }
    let med = median(ms);
    r.check("T-02", med.is_some_and(|x| x <= 15.), format!("识别 + 着色 + 正文 20 次中位数 {med:.2?} 毫秒(阈值 ≤ 15,发布构建)"));

    // ---------- T-03 提交到出结果(Markdown 与同样字数的纯文字)----------
    let time_submit = |app: &App, r: &mut Report, text: &str| -> Option<f64> {
        let _ = set_text(app, r, "T-03", text);
        let t0 = Instant::now();
        r.ok("T-03", tr(app, json!({"op": "submit"})));
        wait_tr(app, 20, |t| t["state"] == "done" && t["submitted"] == text.trim()).ok()?;
        // 再等一帧画完
        let _ = app.action("tab_strip", json!({"op": "frame"}));
        Some(t0.elapsed().as_secs_f64() * 1000.)
    };
    let mut pm = Vec::new();
    let mut mm = Vec::new();
    for i in 0..5 {
        pm.extend(time_submit(&app, &mut r, &format!("{plain} {i}")));
        mm.extend(time_submit(&app, &mut r, &format!("{md}\n<!-- {i} -->")));
    }
    let (pm, mm) = (median(pm), median(mm));
    r.check(
        "T-03",
        pm.zip(mm).is_some_and(|(p, q)| q - p <= 50.),
        format!("提交到结果画完:纯文字 {pm:.1?} 毫秒,Markdown {mm:.1?} 毫秒(阈值:多不超过 50;含请求往返,见报告)"),
    );

    // ---------- T-04 内存 ----------
    let mem = |app: &App| {
        let v: Vec<f64> = (0..3)
            .filter_map(|_| {
                std::thread::sleep(Duration::from_millis(500));
                app.state().ok().and_then(|s| s["memory"]["private_bytes"].as_u64()).map(|b| b as f64 / 1048576.)
            })
            .collect();
        median(v)
    };
    let fill = |app: &App, r: &mut Report, text: &str| {
        let _ = set_text(app, r, "T-04", text);
        r.ok("T-04", tr(app, json!({"op": "submit"})));
        let _ = wait_done(app);
        for k in [AZURE, GOOGLE, YOUDAO, DEEPL] {
            r.ok("T-04", tr(app, json!({"op": "tab", "key": k})));
            let _ = wait_tr(app, 20, |t| t["active_tab"] == k && (t["state"] == "done" || t["state"] == "failed"));
            for v in ["source", "rendered"] {
                let _ = tr(app, json!({"op": "view", "mode": v}));
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    };
    fill(&app, &mut r, &format!("{md}\n<!-- warm -->"));
    r.ok("T-04", tr(&app, json!({"op": "clear"})));
    std::thread::sleep(Duration::from_secs(2));
    let m0 = mem(&app);
    fill(&app, &mut r, &md);
    std::thread::sleep(Duration::from_secs(2));
    let m1 = mem(&app);
    let diff = m0.zip(m1).map(|(a, b)| b - a);
    r.check("T-04", diff.is_some_and(|d| d <= 8.), format!("空翻译页 {m0:.1?} MB;四个引擎的 Markdown 译文后 {m1:.1?} MB,多 {diff:.2?} MB(阈值 ≤ 8)"));

    g02(&app, &mut r);
    let _ = app.quit(tmp.path());
    r.finish();
}
