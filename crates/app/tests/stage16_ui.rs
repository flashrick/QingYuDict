//! 第 16 阶段(生词阅读)的第 2 层检查:启动程序,通过调试接口检查,不操控桌面、**不联网**。
//!
//!   在沙盒里:powershell -File tools\sandbox\run-ui-tests.ps1 -Tests stage16_ui
//!
//! AI 服务由本进程里的假服务器回答(`crates/online/tests/mock`):写文章时每个目标词一段、各用两次,
//! 外加一段带超纲词 `ubiquitous`;"换简单词"时把它换成 `common`。密钥前缀 `bad-`、`hang-` 见假服务器的说明。
//! 剪贴板用内存模式,不发按键。报告、状态快照、截图写到 `target/qy-itest/stage16/`。
//! 验收标准见 `docs/验收/第16阶段-生词阅读.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::path::PathBuf;
use std::time::Duration;

use mock::{AI_HARD, Mock};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage16";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\n";
/// 放进生词本的 8 个词
const BOOK: [&str; 8] = ["abandon", "glimpse", "serene", "meticulous", "wander", "reluctant", "vivid", "harbor"];

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn options(app: &App) {
    app.post(
        "/options",
        json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}),
    )
    .expect("设置调试选项");
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
}

fn launch(tmp: &Tmp, dicts: &[PathBuf]) -> App {
    let t = tmp.path();
    ui::prebuild(dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), dicts, DEBUG);
    let app = App::launch(t);
    options(&app);
    app
}

/// 重启:不重写设置文件
fn relaunch(tmp: &Tmp) -> App {
    let app = App::launch(tmp.path());
    options(&app);
    app
}

fn use_mock(app: &App, m: &Mock, timeout_ms: u64) -> Result<Value, String> {
    let e = m.endpoints();
    let endpoints = json!({"openai": e.openai, "anthropic": e.anthropic, "deepseek": e.deepseek, "gemini": e.gemini});
    app.post("/options", json!({"online": {"endpoints": endpoints, "block_external": true, "timeout_ms": timeout_ms}}))
}

fn set_ai(app: &App, r: &mut Report, id: &str, key: &str) {
    r.ok(id, app.action("ai_set", json!({"provider": "openai", "key": key, "op": "save"})));
    r.ok(id, app.action("ai_set", json!({"provider": "openai", "op": "use"})));
}

fn page(app: &App) -> Value {
    app.state().map(|s| s["reading"].clone()).unwrap_or_default()
}

fn rd(app: &App, body: Value) -> Result<Value, String> {
    app.action("reading", body)
}

/// 等阅读页结束等待
fn settle(app: &App, secs: u64) -> Value {
    std::thread::sleep(Duration::from_millis(150));
    app.wait_state(Duration::from_secs(secs), |s| s["reading"]["state"] != "loading")
        .map(|s| s["reading"].clone())
        .unwrap_or_else(|_| page(app))
}

fn snap(app: &App, name: &str) {
    if let Ok(s) = app.state() {
        save(&format!("{name}.json"), &serde_json::to_vec_pretty(&s).unwrap_or_default());
    }
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    std::thread::sleep(Duration::from_millis(500));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("截图 {name}:{e}")),
    }
}

fn settings_text(tmp: &Tmp) -> String {
    std::fs::read_to_string(tmp.path().join("config").join("settings.toml")).unwrap_or_default()
}

/// 阅读页的设置单独存在 reading.toml(D30)
fn reading_text(tmp: &Tmp) -> String {
    std::fs::read_to_string(tmp.path().join("config").join("reading.toml")).unwrap_or_default()
}

/// 模拟不认识阅读页的旧版本存设置:settings.toml 里 `[reading…]` 开头的节整个去掉
fn old_version_save(tmp: &Tmp) {
    let path = tmp.path().join("config").join("settings.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut keep = true;
    let out: Vec<&str> = text
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            if t.starts_with('[') {
                keep = !t.trim_start_matches('[').starts_with("reading");
            }
            keep
        })
        .collect();
    std::fs::write(&path, out.join("\n") + "\n").unwrap();
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn off_words(p: &Value) -> Vec<String> {
    p["stats"]["off"].as_array().into_iter().flatten().filter_map(|x| x[0].as_str().map(str::to_string)).collect()
}

/// 生词表里的词,按显示的顺序
fn row_words(p: &Value) -> Vec<String> {
    p["rows"].as_array().into_iter().flatten().filter_map(|x| x["word"].as_str().map(str::to_string)).collect()
}

fn in_sandbox() -> bool {
    std::env::var("USERNAME").is_ok_and(|u| u.eq_ignore_ascii_case("WDAGUtilityAccount"))
}

/// 在沙盒里运行 PowerShell(先声明 DPI 感知,坐标才是物理像素)
fn ps(script: &str) -> String {
    let pre = "Add-Type -Name D -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware();'; [W.D]::SetProcessDPIAware() | Out-Null; ";
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("{pre}{script}")]).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

const INPUT_TYPES: &str = "Add-Type -Name M -Namespace W -MemberDefinition '\
[DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y);\
[DllImport(\"user32.dll\")] public static extern void mouse_event(uint f, int dx, int dy, uint d, System.UIntPtr e);\
[DllImport(\"user32.dll\")] public static extern void keybd_event(byte vk, byte scan, uint f, System.UIntPtr e);'; ";

/// B-17:真的用鼠标点开生词本下拉,截图看菜单里的字(之前是深底深字,什么都看不见)。只在沙盒里做
fn book_menu(app: &App, r: &mut Report) {
    if !in_sandbox() {
        r.note("B-17", "不在沙盒里,不发真实的鼠标点击,跳过");
        return;
    }
    let s = app.state().unwrap_or_default();
    let (b, w) = (&s["reading"]["layout"]["book"], &s["window"]);
    let scale = w["scale"].as_f64().unwrap_or(1.);
    let (Some(cx), Some(cy)) = (w["client"]["x"].as_f64(), w["client"]["y"].as_f64()) else {
        r.fail("B-17", format!("没有窗口位置:{}", w["client"]));
        return;
    };
    let (Some(bx), Some(by), Some(bw), Some(bh)) = (b["x"].as_f64(), b["y"].as_f64(), b["w"].as_f64(), b["h"].as_f64()) else {
        r.fail("B-17", format!("没有生词本按钮的位置:{b}"));
        return;
    };
    let x = (cx + (bx + bw / 2.) * scale) as i32;
    let y = (cy + (by + bh / 2.) * scale) as i32;
    ps(&format!("{INPUT_TYPES}[W.M]::SetCursorPos({x},{y}); Start-Sleep -Milliseconds 150; [W.M]::mouse_event(2,0,0,0,[UIntPtr]::Zero); [W.M]::mouse_event(4,0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 100; [W.M]::SetCursorPos({x},{}); ", y + 400));
    std::thread::sleep(Duration::from_millis(600));
    shot(app, r, "B-17", "b17-book-menu.png");
    // Esc 关掉菜单
    ps(&format!("{INPUT_TYPES}[W.M]::keybd_event(0x1B,0,0,[UIntPtr]::Zero); [W.M]::keybd_event(0x1B,0,2,[UIntPtr]::Zero);"));
    std::thread::sleep(Duration::from_millis(300));
}

fn article_requests(m: &Mock) -> Vec<String> {
    m.requests().into_iter().filter(|q| q.service() == "openai").map(|q| q.body).collect()
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage16_reading_page() {
    ui::require_dicts();
    let mut r = Report::new_in(SUB, "第 16 阶段", "reading");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage16-reading");
    let app = launch(&tmp, &dicts);
    r.ok("准备", use_mock(&app, &m, 20000));

    // ---------- B-01 模式栏第四项 ----------
    let s = app.state().unwrap_or_default();
    let items: Vec<String> = s["rail"]["items"].as_array().into_iter().flatten().map(|i| i["item"].as_str().unwrap_or("").to_string()).collect();
    r.check("B-01", items == ["lookup", "translate", "analyze", "reading", "favorites"], format!("模式栏:{items:?}"));
    r.ok("B-01", app.action("rail", json!({"item": "reading"})));
    let s = app.wait_state(Duration::from_secs(3), |s| s["view"] == "reading").unwrap_or_default();
    r.check(
        "B-01",
        s["view"] == "reading" && s["main_mode"] == "reading" && s["rail"]["active"] == "reading" && s["webview_visible"] == false,
        format!("view {},main_mode {},rail {}", s["view"], s["main_mode"], s["rail"]["active"]),
    );
    r.check("B-01", s["titlebar"]["back_enabled"] == false && s["titlebar"]["forward_enabled"] == false, "后退、前进不可用");

    // ---------- B-02 没测过 ----------
    let p = &s["reading"];
    r.check("B-02", p["phase"] == "intro" && p["vocab"].is_null(), format!("phase {},vocab {}", p["phase"], p["vocab"]));
    let e = rd(&app, json!({"op": "generate"}));
    r.check("B-02", e.as_ref().is_err_and(|e| e.contains("先测词汇量")), format!("没测过就生成:{e:?}"));
    shot(&app, &mut r, "B-11", "b11-intro.png");

    // ---------- B-03 测试流程 ----------
    r.ok("B-03", rd(&app, json!({"op": "start_test"})));
    let p = page(&app);
    let words = strs(&p["quiz"]["words"]);
    r.check(
        "B-03",
        p["phase"] == "testing" && p["quiz"]["page"] == 0 && p["quiz"]["pages"] == 7 && (14..=18).contains(&words.len()),
        format!("第 1 页 {} 个词,共 {} 页", words.len(), p["quiz"]["pages"]),
    );
    // 第 1 页的真词全勾上(只勾一个、或连假词也勾,会因为"认识的不到 15%"提前结束)
    let real: Vec<&String> = words.iter().filter(|w| !reading::quiz::FAKES.contains(&w.as_str())).collect();
    for w in &real {
        r.ok("B-03", rd(&app, json!({"op": "toggle", "word": w})));
    }
    let t = page(&app)["quiz"]["ticked"].clone();
    let n = t.as_array().map_or(0, |a| a.iter().filter(|x| *x == true).count());
    r.check("B-03", real.len() + 2 == words.len() && n == real.len(), format!("勾上 {n} 个真词,假词 {} 个", words.len() - real.len()));
    shot(&app, &mut r, "B-11", "b11-quiz.png");
    r.ok("B-03", rd(&app, json!({"op": "next"})));
    r.check("B-03", page(&app)["quiz"]["page"] == 1, "下一页");
    r.ok("B-03", rd(&app, json!({"op": "prev"})));
    r.check("B-03", page(&app)["quiz"]["page"] == 0, "上一页");
    r.ok("B-03", rd(&app, json!({"op": "answer_until", "rank": 4000})));
    let p = page(&app);
    let size = p["estimate"]["size"].as_u64().unwrap_or(0);
    r.check("B-03", p["phase"] == "result" && (3000..=5000).contains(&size), format!("结果:{} {size}", p["phase"]));
    r.check("B-03", p["vocab"]["size"] == size && p["vocab"]["cefr"].is_string(), format!("记下:{}", p["vocab"]));
    let (st, rt) = (settings_text(&tmp), reading_text(&tmp));
    r.check(
        "B-03",
        rt.contains("[vocab]") && rt.contains(&format!("size = {size}")) && !st.contains("reading"),
        "写进 reading.toml,不在 settings.toml 里",
    );
    shot(&app, &mut r, "B-11", "b11-result.png");
    r.ok("B-03", rd(&app, json!({"op": "continue"})));
    r.check("B-03", page(&app)["phase"] == "setup", "进入设置页");

    // ---------- B-05 选词 ----------
    let _ = app.action("set_view", json!({"view": "lookup"}));
    for w in BOOK {
        match app.lookup(w) {
            Ok(q) => {
                let _ = app.wait_page(q);
                r.ok("B-05", app.action("vocab_star", json!({"on": true})));
            }
            Err(e) => r.fail("B-05", format!("查 {w}:{e}")),
        }
    }
    r.ok("B-05", app.action("set_view", json!({"view": "reading"})));
    let p = page(&app);
    r.check(
        "B-05",
        p["book_words"] == 8 && p["plan"]["recommended"] == 3 && p["sort"]["key"] == "rank" && p["sort"]["desc"] == false,
        format!("生词本 {} 个词,推荐 {},排序 {}", p["book_words"], p["plan"]["recommended"], p["sort"]),
    );
    // B-14 默认按词频排名:常用的在前
    let rows = row_words(&p);
    let mut ranked: Vec<(u32, &str)> = BOOK.iter().map(|w| (reading::words::word_rank(w).unwrap_or(u32::MAX), *w)).collect();
    ranked.sort();
    let by_rank: Vec<String> = ranked.iter().map(|(_, w)| w.to_string()).collect();
    r.check("B-14", rows == by_rank, format!("按排名:{rows:?}"));
    r.check("B-14", p["rows"].as_array().is_some_and(|a| a.iter().all(|x| x["used"] == 0 && x["rank"].is_u64())), "还没用过;都有排名");
    shot(&app, &mut r, "B-11", "b11-setup.png");
    book_menu(&app, &mut r);
    r.ok("B-05", rd(&app, json!({"op": "auto_pick"})));
    let picked = strs(&page(&app)["picked"]);
    r.check("B-05", picked == by_rank[..3], format!("按推荐数选:{picked:?}(表里前 3 个)"));

    // ---------- B-13 像文件管理器那样点选 ----------
    let click = |index: usize, ctrl: bool, shift: bool| rd(&app, json!({"op": "click", "index": index, "ctrl": ctrl, "shift": shift}));
    let sel = |app: &App| strs(&page(app)["picked"]);
    r.ok("B-13", click(0, false, false));
    r.check("B-13", sel(&app) == rows[..1], format!("单击:{:?}", sel(&app)));
    r.ok("B-13", click(2, true, false));
    r.check("B-13", sel(&app) == [rows[0].clone(), rows[2].clone()], format!("Ctrl+单击 加选:{:?}", sel(&app)));
    r.ok("B-13", click(0, true, false));
    r.check("B-13", sel(&app) == rows[2..3], format!("Ctrl+单击 取消:{:?}", sel(&app)));
    r.ok("B-13", click(5, false, true));
    r.check("B-13", sel(&app) == rows[0..=5], format!("Shift+单击 从第 1 行连到第 6 行:{:?}", sel(&app)));
    r.ok("B-13", click(7, true, true));
    r.check("B-13", sel(&app).len() == 8, format!("Ctrl+Shift 加上连选:{} 个", sel(&app).len()));
    r.ok("B-13", click(3, false, false));
    r.check("B-13", sel(&app) == rows[3..4] && page(&app)["anchor"] == rows[3].as_str(), format!("再单击只剩一个:{:?}", sel(&app)));
    r.ok("B-13", click(5, true, true));
    shot(&app, &mut r, "B-13", "b13-selected.png");
    let e = click(8, false, false);
    r.check("B-13", e.is_err(), format!("超出行数:{e:?}"));

    // ---------- B-14 排序 ----------
    r.ok("B-14", rd(&app, json!({"op": "sort", "key": "word"})));
    let mut alpha = by_rank.clone();
    alpha.sort();
    r.check("B-14", row_words(&page(&app)) == alpha, "按字母");
    r.ok("B-14", rd(&app, json!({"op": "sort", "key": "word"})));
    let mut rev = alpha.clone();
    rev.reverse();
    let p = page(&app);
    r.check("B-14", row_words(&p) == rev && p["sort"]["desc"] == true, "再点一次:倒过来");
    r.ok("B-14", rd(&app, json!({"op": "sort", "key": "added"})));
    let mut newest: Vec<String> = BOOK.iter().map(|w| w.to_string()).collect();
    newest.reverse();
    r.check("B-14", row_words(&page(&app)) == newest, "加入时间:新的在前");
    r.ok("B-14", rd(&app, json!({"op": "sort", "key": "rank", "desc": false})));
    r.check("B-14", row_words(&page(&app)) == by_rank && !reading_text(&tmp).contains("sort ="), "回到默认的排名排序(默认值不写进设置)");

    // 选词上限
    r.ok("B-05", rd(&app, json!({"op": "clear_picks"})));
    for i in 0..30 {
        let _ = rd(&app, json!({"op": "pick", "word": format!("word{i}"), "on": true}));
    }
    let e = rd(&app, json!({"op": "pick", "word": "word30", "on": true}));
    r.check("B-05", e.as_ref().is_err_and(|e| e.contains("最多选 30")), format!("第 31 个:{e:?}"));
    let p = page(&app);
    r.check("B-05", p["plan"]["too_many"].is_object(), format!("选太多时提示:{}", p["plan"]["too_many"]));
    r.ok("B-05", rd(&app, json!({"op": "clear_picks"})));
    r.ok("B-05", rd(&app, json!({"op": "auto_pick"})));
    let e = rd(&app, json!({"op": "goto", "page": "read"}));
    r.check("B-16", e.as_ref().is_err_and(|e| e.contains("还没有文章")), format!("没有文章时去不了阅读页:{e:?}"));

    // ---------- B-09 出错 ----------
    r.ok("B-09", rd(&app, json!({"op": "generate"})));
    let p = settle(&app, 5);
    r.check("B-16", p["phase"] == "read", format!("点了生成就到阅读页:{}", p["phase"]));
    r.check(
        "B-09",
        p["state"] == "failed" && p["message"].as_str().is_some_and(|t| t.starts_with("还没有可用的 AI 服务")) && p["settings_button"] == true,
        format!("没有服务:{} {}", p["state"], p["message"]),
    );
    set_ai(&app, &mut r, "B-09", "bad-1");
    r.ok("B-09", app.action("set_view", json!({"view": "reading"})));
    r.ok("B-09", rd(&app, json!({"op": "generate"})));
    let p = settle(&app, 10);
    r.check(
        "B-09",
        p["state"] == "failed" && p["message"].as_str().is_some_and(|t| t.contains("密钥无效")) && p["settings_button"] == true,
        format!("密钥无效:{} {}", p["state"], p["message"]),
    );
    shot(&app, &mut r, "B-09", "b09-bad-key.png");
    set_ai(&app, &mut r, "B-09", "hang-1");
    r.ok("B-09", use_mock(&app, &m, 1500));
    r.ok("B-09", app.action("set_view", json!({"view": "reading"})));
    r.ok("B-09", rd(&app, json!({"op": "generate"})));
    r.check("B-09", page(&app)["state"] == "loading" && page(&app)["busy"] == "generate", "生成中");
    let p = settle(&app, 15);
    r.check(
        "B-09",
        p["state"] == "failed" && p["message"].as_str().is_some_and(|t| t.contains("连不上")) && p["retry_button"] == true,
        format!("超时:{} {} 重试 {}", p["state"], p["message"], p["retry_button"]),
    );
    r.check("B-09", p["history"].as_array().is_some_and(Vec::is_empty), "出错不进历史");

    // ---------- B-06 生成(重试) ----------
    set_ai(&app, &mut r, "B-06", "ok-1");
    r.ok("B-06", use_mock(&app, &m, 20000));
    r.ok("B-06", app.action("set_view", json!({"view": "reading"})));
    m.clear();
    r.ok("B-06", rd(&app, json!({"op": "retry"})));
    let p = settle(&app, 15);
    r.check("B-06", p["state"] == "idle" && p["article"].is_object(), format!("生成:{} {}", p["state"], p["message"]));
    let bodies = article_requests(&m);
    let body = bodies.first().cloned().unwrap_or_default();
    r.check(
        "B-06",
        bodies.len() == 1 && picked.iter().all(|w| body.contains(w.as_str())) && body.contains("about 300 words") && body.contains(&format!("the {size} most common")),
        format!("请求 {} 个;正文含目标词、字数、词汇量", bodies.len()),
    );
    r.check("B-06", p["article"]["title"] == "A Story of 300 Words" && p["article"]["targets"] == json!(picked), format!("文章:{}", p["article"]["title"]));
    let used = p["stats"]["targets_used"].as_u64().unwrap_or(0);
    let pct = p["stats"]["unknown_pct"].as_f64().unwrap_or(-1.);
    r.check("B-06", p["stats"]["total"].as_u64().unwrap_or(0) > 0 && used == 3 && pct > 0., format!("统计:{}", p["stats"]));
    let md = p["markdown"].as_str().unwrap_or("");
    r.check("B-06", picked.iter().all(|w| md.contains(w.as_str())) && md.contains(AI_HARD), "文章显示出来,有目标词和超纲词");
    let log = app.get("/online?since=0").unwrap_or_default();
    r.check("B-06", log["entries"].as_array().into_iter().flatten().any(|e| e["service"] == "ai/openai/article"), "请求记录名 ai/openai/article");
    snap(&app, "b06-article");
    shot(&app, &mut r, "B-11", "b11-article.png");
    // B-15 用过的次数
    let used_of = |p: &Value, w: &str| p["rows"].as_array().into_iter().flatten().find(|x| x["word"] == w).map_or(-1, |x| x["used"].as_i64().unwrap_or(-1));
    r.check("B-15", picked.iter().all(|w| used_of(&p, w) == 1) && used_of(&p, "vivid") == 0, format!("写完一篇:选的词各用过 1 次 {:?}", picked.iter().map(|w| used_of(&p, w)).collect::<Vec<_>>()));
    // B-16 阅读页左边是文章列表
    r.check("B-16", p["phase"] == "read" && p["history"].as_array().map_or(0, Vec::len) == 1, format!("阅读页:{} 历史 {}", p["phase"], p["history"]));

    // ---------- B-08 换简单词 ----------
    r.check("B-08", off_words(&p).contains(&AI_HARD.to_string()), format!("超纲词:{:?}", off_words(&p)));
    let first_id = p["article"]["id"].as_i64().unwrap_or(0);
    m.clear();
    r.ok("B-08", rd(&app, json!({"op": "simplify"})));
    let p = settle(&app, 15);
    let body = article_requests(&m).first().cloned().unwrap_or_default();
    r.check("B-08", body.contains(AI_HARD) && body.contains("target_words"), "换简单词的请求带上超纲词和目标词");
    r.check("B-08", p["state"] == "idle" && off_words(&p).is_empty() && p["stats"]["targets_used"] == 3, format!("换完:{} 超纲 {:?}", p["state"], off_words(&p)));
    r.check(
        "B-08",
        p["article"]["id"] == first_id && p["history"].as_array().map_or(0, Vec::len) == 1 && !p["markdown"].as_str().unwrap_or("").contains(AI_HARD),
        "历史里那篇也换了,不多一条",
    );
    let e = rd(&app, json!({"op": "simplify"}));
    r.check("B-08", e.as_ref().is_err_and(|e| e.contains("没有超纲词")), format!("没有超纲词时:{e:?}"));

    // ---------- B-10 查询 ----------
    r.ok("B-10", rd(&app, json!({"op": "select_all"})));
    let p = page(&app);
    r.check("B-10", p["selected"].as_str().is_some_and(|t| t.len() > 50) && p["lookup"].is_null(), "全选:能选中,不出查询按钮");
    let target = picked.first().cloned().unwrap_or_default();
    r.ok("B-10", rd(&app, json!({"op": "select_word", "word": format!(" {target} ")})));
    let p = page(&app);
    r.check("B-10", p["lookup"]["word"] == target.as_str(), format!("选中一个词:{}", p["lookup"]));
    shot(&app, &mut r, "B-10", "b10-lookup-button.png");
    r.ok("B-10", rd(&app, json!({"op": "lookup"})));
    let s = app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == target.as_str()))
    });
    r.check("B-10", s.is_ok(), format!("取词框查 {target}"));
    r.ok("B-10", rd(&app, json!({"op": "copy"})));
    r.check("B-10", page(&app)["copied"] == true, "复制全文");

    // ---------- B-12 设置;B-07 第二篇 ----------
    r.ok("B-12", rd(&app, json!({"op": "percent", "value": 3})));
    r.ok("B-12", rd(&app, json!({"op": "length", "value": 500})));
    r.ok("B-12", rd(&app, json!({"op": "genre", "genre": "xianxia"})));
    r.ok("B-12", rd(&app, json!({"op": "with_zh", "on": true})));
    r.ok("B-12", rd(&app, json!({"op": "topic", "text": "一个少年在山里修炼"})));
    let e = rd(&app, json!({"op": "percent", "value": 4}));
    r.check("B-12", e.is_err(), format!("不在列表里的百分比:{e:?}"));
    let p = page(&app);
    r.check(
        "B-12",
        p["percent"] == 3 && p["length"] == 500 && p["genre"] == "xianxia" && p["with_zh"] == true,
        format!("{} {} {} {}", p["percent"], p["length"], p["genre"], p["with_zh"]),
    );
    r.ok("B-16", rd(&app, json!({"op": "goto", "page": "setup"})));
    r.check("B-16", page(&app)["phase"] == "setup", "回到设置页");
    r.ok("B-07", rd(&app, json!({"op": "auto_pick"})));
    let picked2 = strs(&page(&app)["picked"]);
    m.clear();
    r.ok("B-07", rd(&app, json!({"op": "generate"})));
    let p = settle(&app, 15);
    r.check("B-15", picked.iter().all(|w| used_of(&p, w) == 2) && picked2.len() > 3, format!("第二篇用了 {} 个词;前 3 个用过 2 次", picked2.len()));
    r.ok("B-15", rd(&app, json!({"op": "sort", "key": "used", "desc": true})));
    let p2 = page(&app);
    let top: Vec<String> = row_words(&p2).into_iter().take(3).collect();
    r.check("B-15", top.iter().all(|w| picked.contains(w)), format!("按用过排(多的在前):{top:?}"));
    let body = article_requests(&m).first().cloned().unwrap_or_default();
    r.check("B-07", body.contains("about 500 words") && body.contains("一个少年在山里修炼") && body.contains("\\\"zh\\\""), "请求带上字数、题材、中文");
    r.check(
        "B-07",
        p["state"] == "idle" && p["history"].as_array().map_or(0, Vec::len) == 2 && p["article"]["genre"] == "xianxia" && p["article"]["zh"].as_u64().unwrap_or(0) > 0,
        format!("第二篇:{} 历史 {}", p["article"]["title"], p["history"]),
    );
    let second_title = p["article"]["title"].clone();

    // ---------- B-11 主题;B-04 退出测试 ----------
    for theme in [1u64, 9, 13] {
        r.ok("B-11", app.action("set_theme", json!({"preset": theme})));
        r.ok("B-11", rd(&app, json!({"op": "goto", "page": "read"})));
        shot(&app, &mut r, "B-11", &format!("b11-article-theme{theme:02}.png"));
        r.ok("B-11", rd(&app, json!({"op": "goto", "page": "setup"})));
        shot(&app, &mut r, "B-11", &format!("b11-setup-theme{theme:02}.png"));
        r.ok("B-11", rd(&app, json!({"op": "retest"})));
        shot(&app, &mut r, "B-11", &format!("b11-quiz-theme{theme:02}.png"));
        r.ok("B-04", rd(&app, json!({"op": "exit_test"})));
    }
    r.ok("B-11", app.action("set_theme", json!({"preset": 9})));
    let p = page(&app);
    r.check("B-04", p["phase"] == "setup" && p["vocab"]["size"] == size, format!("退出测试:{} 词汇量 {}", p["phase"], p["vocab"]["size"]));
    snap(&app, "reading-before-restart");
    r.ok("重启", app.quit(tmp.path()));
    // 重启前像旧版本那样重写一次 settings.toml(B-18):词汇量和阅读页的设置不能丢
    r.check("B-18", !settings_text(&tmp).contains("reading") && reading_text(&tmp).contains("[vocab]"), "阅读页的设置只在 reading.toml");
    old_version_save(&tmp);

    // ---------- 重启:B-07 历史、B-12 设置 ----------
    let app = relaunch(&tmp);
    r.ok("重启", use_mock(&app, &m, 20000));
    r.ok("B-07", app.action("rail", json!({"item": "reading"})));
    let p = page(&app);
    r.check("B-12", p["percent"] == 3 && p["length"] == 500 && p["genre"] == "xianxia" && p["with_zh"] == true, "重启后设置还在");
    r.check("B-12", p["phase"] == "setup" && p["vocab"]["size"] == size, format!("重启后词汇量:{} {}", p["phase"], p["vocab"]["size"]));
    r.check("B-15", p["sort"]["key"] == "used" && p["sort"]["desc"] == true && picked.iter().all(|w| used_of(&p, w) == 2), format!("重启后排序、用过的次数还在:{}", p["sort"]));
    let hist = p["history"].as_array().cloned().unwrap_or_default();
    r.check("B-07", hist.len() == 2 && hist[0]["title"] == second_title, format!("重启后历史:{}", p["history"]));
    r.ok("B-07", rd(&app, json!({"op": "open", "id": first_id})));
    let p = page(&app);
    r.check("B-07", p["article"]["id"] == first_id && p["article"]["title"] == "A Story of 300 Words" && off_words(&p).is_empty(), "打开第 1 篇(换过简单词的版本)");
    r.check("B-16", p["phase"] == "read", "打开文章就到阅读页");
    snap(&app, "reading-after-restart");

    let log = app.get("/online?since=0").unwrap_or_default();
    let outside: Vec<String> = log["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["host"] != "127.0.0.1" && e["host"] != "" && e["outcome"] != "blocked")
        .map(|e| format!("{}{}", e["host"], e["path"]))
        .collect();
    r.check("不联网", outside.is_empty(), format!("发往别处的:{outside:?}"));
    r.ok("收尾", app.quit(tmp.path()));
    r.finish();
}
