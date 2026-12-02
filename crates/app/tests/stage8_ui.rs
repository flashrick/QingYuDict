//! 第 8 阶段(主题样式与 MCP)的第 2 层检查:启动程序,通过调试接口和 MCP 客户端检查,不操控桌面、**不联网**。
//!
//!   cargo test -p app --test stage8_ui -- --ignored --test-threads=1
//!   cargo test --release -p app --test stage8_ui -- --ignored --test-threads=1 stage8_perf
//!
//! Bing 由本进程里的假服务器回答(`crates/online/tests/mock`)。"MCP 客户端"是 `tests/ui/mcp.rs`,
//! 令牌从调试接口的状态里取。报告、状态快照、截图、MCP 的请求和回复(令牌换成 `***`、图片只记尺寸)
//! 写到 `target/qy-itest/stage8/`。验收标准见 `docs/验收/第8阶段-主题样式与MCP.md`。

mod ui;

#[path = "../../online/tests/mock/mod.rs"]
mod mock;

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use platform::{clipboard, probe};
use serde_json::{Value, json};
use ui::mcp::{Mcp, png_size};
use ui::{App, Report, Tmp, system};

const SUB: &str = "stage8";
const DEV: &str = "developer_mode = true\ndebug_api = true\nmcp_enabled = true\nmcp_port = 0\n";
const BING: u64 = 1000;
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const CMD_SHOW: usize = 1;

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 8 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

// ---------------- 哨兵服务器 ----------------

/// 只记录有没有人来连接的本机服务,用来证明没有请求被发出去
struct Sentinel {
    port: u16,
    hits: Arc<AtomicUsize>,
}

impl Sentinel {
    fn start() -> Sentinel {
        let l = TcpListener::bind("127.0.0.1:0").expect("哨兵");
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                h.fetch_add(1, Ordering::SeqCst);
                drop(c);
            }
        });
        Sentinel { port, hits }
    }
    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

// ---------------- 启动 ----------------

fn settings_path(t: &Path) -> PathBuf {
    t.join("config").join("settings.toml")
}

fn prepare(t: &Path, dicts: &[PathBuf], extra: &str) {
    ui::prebuild(dicts, &t.join("cache").join("index"));
    ui::write_settings(&settings_path(t), dicts, extra);
}

/// 测试实例:调试选项、假 Bing、启用 B
fn start(t: &Path, m: &Mock, args: &[&std::ffi::OsStr]) -> App {
    let app = App::launch_args(t, args);
    app.post(
        "/options",
        json!({"activate_popups": false, "open_external": false, "clipboard": "memory",
               "online": {"block_external": true, "endpoints": {"bing": m.endpoints().bing}}}),
    )
    .expect("设置调试选项");
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
    if let Ok(s) = app.state()
        && let Some(b) = s["dicts"].as_array().and_then(|a| a.iter().find(|d| d["kind"] == "online"))
        && b["enabled"] == false
    {
        let _ = app.action("set_dict_enabled", json!({"slot": b["slot"], "enabled": true}));
    }
    app
}

fn launch(tmp: &Tmp, dicts: &[PathBuf], m: &Mock, extra: &str) -> App {
    prepare(tmp.path(), dicts, extra);
    start(tmp.path(), m, &[])
}

fn mcp_of(app: &App) -> Result<Mcp, String> {
    let s = app.state()?;
    let m = Mcp::from_state(&s).ok_or_else(|| format!("MCP 没有运行:{}", s["mcp"]))?;
    m.init()?;
    Ok(m)
}

fn local_keys(s: &Value) -> Vec<u64> {
    s["dicts"].as_array().map(|a| a.iter().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()).unwrap_or_default()
}

/// 本地词典(按顺序)和 B 的 (slot, 样式标识, 名称)
fn style_ids(s: &Value) -> Vec<(u64, String, String)> {
    s["dicts"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|d| (d["slot"].as_u64().unwrap_or(0), d["style_id"].as_str().unwrap_or("").to_string(), d["name"].as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn calls(app: &App) -> u64 {
    app.state().ok().and_then(|s| s["mcp"]["calls"].as_u64()).unwrap_or(u64::MAX)
}

/// 进程树里在监听的 (地址, 端口)
fn listening_of(pid: u32) -> Vec<(String, u16)> {
    let pids: HashSet<u32> = system::tree(pid).iter().map(|p| p.pid).collect();
    system::listening().into_iter().filter(|(p, _, _)| pids.contains(p)).map(|(_, a, port)| (a, port)).collect()
}

fn port_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

// ---------------- 页面 ----------------

fn eval_in(app: &App, target: &str, script: &str) -> Result<Value, String> {
    let r = app.post("/eval", json!({"script": script, "target": target, "timeout_ms": 10000}))?;
    if r["ok"] == json!(true) { Ok(r["value"].clone()) } else { Err(format!("脚本出错: {}", r["error"])) }
}

/// 等脚本的结果满足条件
fn wait_eval(app: &App, target: &str, script: &str, timeout: Duration, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    let start = Instant::now();
    let mut last = Value::Null;
    loop {
        if let Ok(v) = eval_in(app, target, script) {
            if f(&v) {
                return Ok(v);
            }
            last = v;
        }
        if start.elapsed() >= timeout {
            return Err(format!("{} 毫秒内没有达到预期,最后一次:{last}", timeout.as_millis()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

const SHELL_VARS: &str = "var cs = getComputedStyle(document.documentElement); \
    return {accent: cs.getPropertyValue('--accent').trim(), radius: cs.getPropertyValue('--radius').trim()};";

fn shell_accent(app: &App, target: &str) -> String {
    eval_in(app, target, SHELL_VARS).ok().and_then(|v| v["accent"].as_str().map(str::to_string)).unwrap_or_default()
}

/// 某一段的框架和框架里的内容(`d` 是框架的文档)
fn frame_script(key: u64, body: &str) -> String {
    format!(
        "var s = document.querySelector('section[data-dict=\"{key}\"]'); if (!s || s.hidden) return null; \
         var f = s.querySelector('iframe'); var d = f && f.contentDocument; \
         if (!d || !d.body || d.readyState !== 'complete') return {{loaded: false}}; {body}"
    )
}

const FRAME_INFO: &str = "var cs = getComputedStyle(f); \
    var others = 0; Array.from(s.children).forEach(function (c) { if (c !== f) others += c.getBoundingClientRect().height; }); \
    var sheets = Array.from(d.styleSheets).map(function (x) { return x.href ? new URL(x.href).pathname : '(内嵌)'; }); \
    var pos = d.querySelector('.qy-pos'), head = d.querySelector('.qy-head'), ex = d.querySelector('.qy-example'); \
    var ecs = ex ? getComputedStyle(ex) : null; \
    return {loaded: true, local: s.hasAttribute('data-local'), bg: getComputedStyle(d.body).backgroundColor, sheets: sheets, \
      margin: [cs.marginTop, cs.marginRight, cs.marginBottom, cs.marginLeft], radius: cs.borderTopLeftRadius, \
      extra: s.getBoundingClientRect().height - f.getBoundingClientRect().height - others, \
      gap_top: f.getBoundingClientRect().top - (f.previousElementSibling ? f.previousElementSibling.getBoundingClientRect().bottom : s.getBoundingClientRect().top), \
      gap_bottom: s.getBoundingClientRect().bottom - f.getBoundingClientRect().bottom, dpr: window.devicePixelRatio, \
      pos_color: pos ? getComputedStyle(pos).color : null, \
      head_size: head ? parseFloat(getComputedStyle(head).fontSize) : null, head_font: head ? getComputedStyle(head).fontFamily : null, \
      sep_style: getComputedStyle(s).borderTopStyle, \
      ex: ecs ? {lw: ecs.borderLeftWidth, ls: ecs.borderLeftStyle, lc: ecs.borderLeftColor, bg: ecs.backgroundColor, \
                 tl: ecs.borderTopLeftRadius, tr: ecs.borderTopRightRadius, br: ecs.borderBottomRightRadius} : null};";

/// 等某段的框架加载完,返回 FRAME_INFO
fn frame(app: &App, target: &str, key: u64) -> Result<Value, String> {
    wait_eval(app, target, &frame_script(key, FRAME_INFO), Duration::from_secs(10), |v| v["loaded"] == true)
}

/// 等框架满足条件
fn frame_until(app: &App, target: &str, key: u64, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    wait_eval(app, target, &frame_script(key, FRAME_INFO), Duration::from_secs(10), |v| v["loaded"] == true && f(v))
}

/// 查词,等本地页面和在线结果都完成
fn lookup_all(app: &App, word: &str) -> Result<u64, String> {
    let r = app.action("lookup", json!({"word": word}))?;
    let q = r["query"].as_u64().ok_or_else(|| format!("lookup {word} 没有开始新的查询: {r}"))?;
    app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000}))?;
    app.post("/wait", json!({"until": "online_idle", "timeout_ms": 20000}))?;
    Ok(q)
}

fn set_theme(app: &App, n: u8) -> Result<(), String> {
    app.action("set_theme", json!({"preset": n}))?;
    app.idle()
}

// ---------------- 取词框 ----------------

fn popups(s: &Value) -> Vec<Value> {
    s["popups"].as_array().cloned().unwrap_or_default()
}

fn popup(app: &App, text: &str) -> Result<u64, String> {
    let before: Vec<u64> = app.state().map(|s| popups(&s).iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default();
    app.action("popup", json!({"text": text}))?;
    let s = app.wait_state(Duration::from_secs(10), |s| {
        popups(s).iter().any(|p| p["visible"] == true && !before.contains(&p["id"].as_u64().unwrap_or(0)))
    })?;
    let id = popups(&s).iter().filter_map(|p| p["id"].as_u64()).find(|id| !before.contains(id)).ok_or("没有新的取词框")?;
    app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}))?;
    app.post("/wait", json!({"until": "online_idle", "timeout_ms": 20000}))?;
    Ok(id)
}

fn close_all(app: &App) {
    if let Ok(s) = app.state() {
        for p in popups(&s) {
            let id = p["id"].as_u64().unwrap_or(0);
            let _ = app.action("popup_action", json!({"id": id, "op": "close"}));
            let h = p["hwnd"].as_i64().unwrap_or(0) as isize;
            system::wait_for(Duration::from_secs(3), || !probe::is_window(h));
        }
    }
}

// ---------------- 截图 ----------------

/// 解出 PNG:(宽, 高, RGBA)
fn decode_png(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(data)).read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some((info.width, info.height, buf))
}

fn near(px: &[u8], c: u32, tol: i32) -> bool {
    let (r, g, b) = ((c >> 16) as i32 & 255, (c >> 8) as i32 & 255, c as i32 & 255);
    (px[0] as i32 - r).abs() <= tol && (px[1] as i32 - g).abs() <= tol && (px[2] as i32 - b).abs() <= tol
}

/// 区域 (x0, y0, x1, y1) 里与颜色 `c` 每个通道相差不超过 `tol` 的像素数
fn count_color(img: &(u32, u32, Vec<u8>), region: (u32, u32, u32, u32), c: u32, tol: i32) -> usize {
    let (w, h, buf) = img;
    let mut n = 0;
    for y in region.1..region.3.min(*h) {
        for x in region.0..region.2.min(*w) {
            let i = ((y * w + x) * 4) as usize;
            if near(&buf[i..i + 4], c, tol) {
                n += 1;
            }
        }
    }
    n
}

fn pixel(img: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 3] {
    let i = ((y * img.0 + x) * 4) as usize;
    [img.2[i], img.2[i + 1], img.2[i + 2]]
}

fn shot(app: &App, name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let (png, _, _) = app.screenshot("main").ok()?;
    save(name, &png);
    decode_png(&png)
}

// ---------------- W-24、W-25 ----------------

/// 测试目录里的文件清单(不含 cache 和 WebView2 的数据)
fn files_of(t: &Path) -> BTreeSet<String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('/', "\\");
            if rel.starts_with("cache") || rel.starts_with("webview") {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(rel);
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(t, t, &mut out);
    out
}

fn allowed_file(rel: &str) -> bool {
    rel == "config\\settings.toml"
        || rel == "config\\themes\\current.toml"
        || (rel.starts_with("config\\styles\\") && rel.ends_with(".css"))
        || rel == "app.log"
        // 第 9 阶段:查词历史和生词本(这份检查写于第 9 阶段之前)
        || rel == "config\\history.txt"
        || (rel.starts_with("config\\vocab\\") && (rel.ends_with(".txt") || rel.ends_with("books.toml")))
        // 第 10 阶段:换成数据库(运行时有 -wal、-shm)
        || rel == "config\\words.db"
        || rel == "config\\words.db-wal"
        || rel == "config\\words.db-shm"
}

/// W-24、W-25:新文件只在允许的位置;哨兵 0 个请求;令牌不出现在文件和 /debug/console 里;页面没有报错
fn w24_w25(r: &mut Report, app: &App, t: &Path, before: &BTreeSet<String>, sentinel: &Sentinel, tokens: &[String], console0: u64) {
    let after = files_of(t);
    let new: Vec<&String> = after.difference(before).filter(|f| !allowed_file(f)).collect();
    r.check("W-24", new.is_empty(), format!("新出现的文件都在允许的位置(不允许的 {new:?})"));
    r.check("W-24", sentinel.hits() == 0, format!("哨兵服务器收到 {} 个请求", sentinel.hits()));
    let mut leaked = Vec::new();
    let mut scan = |name: String, text: &str| {
        for tok in tokens {
            if !tok.is_empty() && text.contains(tok.as_str()) {
                leaked.push(name.clone());
            }
        }
    };
    for f in &after {
        if let Ok(bytes) = fs::read(t.join(f)) {
            scan(f.clone(), &String::from_utf8_lossy(&bytes));
        }
    }
    let console = app.get(&format!("/console?since={console0}")).unwrap_or_default();
    scan("/debug/console".into(), &console.to_string());
    r.check("W-24", leaked.is_empty(), format!("MCP 令牌({} 个)没有出现在测试目录的文件和页面记录里 {leaked:?}", tokens.len()));
    let entries = console["entries"].as_array().cloned().unwrap_or_default();
    let bad: Vec<&Value> = entries.iter().filter(|e| e["category"] == "builtin" || e["category"] == "shell").collect();
    r.check("W-25", bad.is_empty(), format!("页面报错里 builtin、shell 的记录 {} 条 {bad:?}", bad.len()));
}

fn console_start(app: &App) -> u64 {
    app.get("/console?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1)
}

fn token_of(app: &App) -> String {
    app.state().ok().and_then(|s| s["mcp"]["token"].as_str().map(str::to_string)).unwrap_or_default()
}

/// 结束一个用例:退出、A-03、A-04、A-05
#[allow(clippy::too_many_arguments)]
fn finish(mut r: Report, app: App, tmp: Tmp, user_dirs: ui::UserDirs, before_dicts: ui::snapshot::Snapshot, seq_before: u32, mcp: Option<&Mcp>, name: &str) {
    if let Some(m) = mcp {
        save(&format!("mcp-{name}.json"), &pretty(&json!(*m.log.borrow())));
    }
    save(&format!("state-{name}.json"), &pretty(&app.state().unwrap_or_default()));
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

// ================ stage8_mcp:W-01 ~ W-06、W-18 ~ W-20 ================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage8_mcp() {
    ui::require_dicts();
    let mut r = report("mcp");
    let user_dirs = ui::UserDirs::before();
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let seq_before = clipboard::sequence();
    let m = Mock::start();
    let sentinel = Sentinel::start();
    let dicts = ui::three_dicts();

    // ---------- W-01 默认不开 ----------
    {
        let tmp = Tmp::new("stage8-off");
        let t = tmp.path();
        ui::prebuild(&dicts, &t.join("cache").join("index"));
        ui::write_settings(&settings_path(t), &dicts, "");
        let mut proc = ui::spawn(&[("QINGYU_DATA_DIR", t)], &t.join("app.log"));
        std::thread::sleep(Duration::from_secs(8));
        r.check("W-01", !proc.exited(), "没有 developer_mode 时启动 8 秒后仍在运行");
        let l = listening_of(proc.pid);
        r.check("W-01", l.is_empty(), format!("没有 developer_mode:进程树里没有监听端口 {l:?}"));
        proc.kill();
        system::wait_for(Duration::from_secs(10), || system::webviews_with(&t.to_string_lossy()).is_empty());
    }
    let tmp = Tmp::new("stage8-mcp");
    let t = tmp.path().to_path_buf();
    prepare(&t, &dicts, "developer_mode = true\ndebug_api = true\nmcp_enabled = false\nmcp_port = 0\n");
    let files0 = files_of(&t);
    let app = start(&t, &m, &[]);
    let console0 = console_start(&app);
    let mut tokens: Vec<String> = Vec::new();
    if let Ok(s) = app.state() {
        r.check("W-01", s["mcp"]["running"] == false && s["mcp"]["url"].is_null(), format!("mcp_enabled = false:{}", s["mcp"]));
        let l = listening_of(app.proc.pid);
        let debug_port: u16 = app.endpoint["url"].as_str().and_then(|u| u.rsplit(':').next()?.split('/').next()?.parse().ok()).unwrap_or(0);
        let devtools = s["devtools"]["port"].as_u64().unwrap_or(0) as u16;
        let ports: BTreeSet<u16> = l.iter().map(|x| x.1).collect();
        r.check("W-01", ports == BTreeSet::from([debug_port, devtools]), format!("只有调试接口 {debug_port} 和远程调试端口 {devtools} 在监听:{l:?}"));
        r.ok("W-01", app.action("set_mcp", json!({"on": true})));
        match app.state() {
            Ok(s) => {
                let port = s["mcp"]["port"].as_u64().unwrap_or(0) as u16;
                let l2: BTreeSet<u16> = listening_of(app.proc.pid).iter().map(|x| x.1).collect();
                let added: Vec<&u16> = l2.difference(&ports).collect();
                r.check("W-01", s["mcp"]["running"] == true && added == vec![&port], format!("set_mcp on 之后多出的端口 {added:?},状态里的端口 {port}"));
            }
            Err(e) => r.fail("W-01", e),
        }
    }
    let Ok(mcp) = mcp_of(&app) else {
        r.fail("W-02", "MCP 客户端连不上");
        return finish(r, app, tmp, user_dirs, before_dicts, seq_before, None, "mcp");
    };
    tokens.push(mcp.token.clone());

    // ---------- W-02 握手 ----------
    let init_msg = json!({"jsonrpc": "2.0", "id": 900, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}}});
    match mcp.post(&init_msg, &[]) {
        Ok((status, v, resp)) => {
            let res = &v["result"];
            r.check("W-02", status == 200 && resp.header("Content-Type") == Some("application/json"), format!("initialize:HTTP {status},{:?}", resp.header("Content-Type")));
            r.check("W-02", res["serverInfo"]["name"] == "qingyu-dict" && res["capabilities"]["tools"].is_object(), format!("serverInfo、capabilities:{res}"));
            r.check("W-02", res["instructions"].as_str().is_some_and(|s| !s.is_empty()) && res["protocolVersion"] == "2025-06-18", "instructions 非空、版本 2025-06-18");
        }
        Err(e) => r.fail("W-02", e),
    }
    match mcp.rpc("ping", json!({})) {
        Ok(v) => r.check("W-02", v["result"] == json!({}), format!("ping → {}", v["result"])),
        Err(e) => r.fail("W-02", e),
    }
    let expect_tools = ["list_targets", "get_theme", "set_theme", "reset_theme", "get_dict_style", "set_dict_style", "reset_dict_style", "preview", "inspect_entry"];
    match mcp.rpc("tools/list", json!({})) {
        Ok(v) => {
            let tools = v["result"]["tools"].as_array().cloned().unwrap_or_default();
            let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
            r.check("W-02", names == expect_tools, format!("9 个工具:{names:?}"));
            let bad: Vec<&str> = tools
                .iter()
                .filter(|t| t["title"].as_str().is_none() || t["description"].as_str().is_none() || t["inputSchema"]["type"] != "object" || t["inputSchema"]["additionalProperties"] != false)
                .filter_map(|t| t["name"].as_str())
                .collect();
            r.check("W-02", bad.is_empty(), format!("每个工具都有 title、description、inputSchema(object、不接受多余参数),不合格的 {bad:?}"));
        }
        Err(e) => r.fail("W-02", e),
    }
    let ping = json!({"jsonrpc": "2.0", "id": 901, "method": "ping"});
    for (ver, want) in [("2025-06-18", 200), ("1999-01-01", 400)] {
        let st = mcp.post(&ping, &[("MCP-Protocol-Version", ver)]).map(|x| x.0);
        r.check("W-02", st == Ok(want), format!("MCP-Protocol-Version: {ver} → {st:?}"));
    }

    // ---------- W-03 只听本机、要令牌 ----------
    let url = app.state().ok().and_then(|s| s["mcp"]["url"].as_str().map(str::to_string)).unwrap_or_default();
    r.check("W-03", url == format!("http://127.0.0.1:{}/mcp", mcp.port), format!("url = {url}"));
    let addrs: Vec<String> = system::listening().into_iter().filter(|(_, _, p)| *p == mcp.port).map(|(_, a, _)| a).collect();
    r.check("W-03", addrs == ["127.0.0.1"], format!("端口 {} 只在 127.0.0.1 上监听:{addrs:?}", mcp.port));
    // 本机的局域网地址:UDP 的 connect 不发包,只是让系统选出一个本地地址
    let lan = std::net::UdpSocket::bind("0.0.0.0:0").ok().and_then(|u| u.connect("192.0.2.1:9").ok().and(u.local_addr().ok())).map(|a| a.ip());
    match lan {
        Some(ip) if !ip.is_loopback() && !ip.is_unspecified() => {
            let ok = std::net::TcpStream::connect_timeout(&(ip, mcp.port).into(), Duration::from_millis(800)).is_err();
            r.check("W-03", ok, format!("用局域网地址 {ip}:{} 连不上", mcp.port));
        }
        other => r.note("W-03", format!("没有找到局域网地址({other:?}),这一项没查")),
    }
    r.check("W-03", mcp.token.len() == 64 && mcp.token.bytes().all(|b| b.is_ascii_hexdigit()), "令牌是 64 位十六进制");
    let body = ping.to_string();
    let mut wrong = mcp.token.clone();
    wrong.replace_range(0..1, if wrong.starts_with('0') { "1" } else { "0" });
    for (what, auth) in [("没有令牌", None), ("错一位", Some(format!("Bearer {wrong}"))), ("不写 Bearer", Some(mcp.token.clone()))] {
        let mut h = vec![("Content-Type", "application/json")];
        if let Some(a) = &auth {
            h.push(("Authorization", a.as_str()));
        }
        match mcp.raw("POST", "/mcp", &h, body.as_bytes()) {
            Ok(resp) => r.check(
                "W-03",
                resp.status == 401 && resp.header("WWW-Authenticate") == Some("Bearer") && !String::from_utf8_lossy(&resp.body).contains(&mcp.token),
                format!("{what} → {} {:?}", resp.status, resp.header("WWW-Authenticate")),
            ),
            Err(e) => r.fail("W-03", e),
        }
    }

    // ---------- W-04 其他拒绝 ----------
    let calls0 = calls(&app);
    let auth = format!("Bearer {}", mcp.token);
    let host_evil = format!("evil.example:{}", mcp.port);
    type Case<'a> = (String, Vec<(&'a str, &'a str)>, &'a str, &'a str, u16);
    let cases: Vec<Case> = vec![
        ("Origin evil".into(), vec![("Origin", "https://evil.example")], "POST", "/mcp", 403),
        ("Origin dict.localhost".into(), vec![("Origin", "http://dict.localhost")], "POST", "/mcp", 403),
        ("Origin null".into(), vec![("Origin", "null")], "POST", "/mcp", 403),
        ("Host evil".into(), vec![("Host", host_evil.as_str())], "POST", "/mcp", 403),
        ("Origin localhost:3000".into(), vec![("Origin", "http://localhost:3000")], "POST", "/mcp", 200),
        ("GET".into(), vec![], "GET", "/mcp", 405),
        ("别的路径".into(), vec![], "POST", "/other", 404),
    ];
    for (what, extra, method, path, want) in &cases {
        let mut h = vec![("Authorization", auth.as_str()), ("Content-Type", "application/json")];
        h.extend(extra.iter().copied());
        let b = if *method == "GET" { Vec::new() } else { body.clone().into_bytes() };
        let st = mcp.raw(method, path, &h, &b).map(|x| x.status);
        r.check("W-04", st == Ok(*want), format!("{what} → {st:?}(应为 {want})"));
    }
    let h = [("Authorization", auth.as_str()), ("Content-Type", "application/json")];
    match mcp.raw("POST", "/mcp", &h, b"{not json") {
        Ok(resp) => r.check("W-04", resp.status == 400 && String::from_utf8_lossy(&resp.body).contains("-32700"), format!("不是 JSON → {}", resp.status)),
        Err(e) => r.fail("W-04", e),
    }
    let big = vec![b'x'; 1024 * 1024 + 10];
    let st = mcp.raw("POST", "/mcp", &h, &big).map(|x| x.status);
    r.check("W-04", st == Ok(413), format!("1 MB + 10 字节 → {st:?}"));
    let theme0 = mcp.ok("get_theme", json!({})).map(|x| x.text()).unwrap_or_default();
    for (method, params, code) in [
        ("tools/call", json!({"name": "run_command", "arguments": {}}), -32602),
        ("resources/list", json!({}), -32601),
        ("tools/call", json!({"name": "set_theme", "arguments": {"changes": {"colors": {"accent": "#000000"}}, "script": "x"}}), -32602),
    ] {
        let v = mcp.rpc(method, params.clone()).unwrap_or_default();
        r.check("W-04", v["error"]["code"] == json!(code), format!("{method} {params} → {}", v["error"]));
    }
    let theme1 = mcp.ok("get_theme", json!({})).map(|x| x.text()).unwrap_or_default();
    r.check("W-04", theme0 == theme1 && !theme0.is_empty(), "被拒的请求前后主题不变");
    // 合法的调用只有两次 get_theme
    r.check("W-04", calls(&app) == calls0 + 2, format!("calls 从 {calls0} 变为 {}(只多了两次合法的 get_theme)", calls(&app)));
    r.check("W-04", !t.join("config").join("styles").exists() && !t.join("config").join("themes").exists(), "没有写出主题和样式文件");

    // ---------- W-06 列出对象 ----------
    let s = app.state().unwrap_or_default();
    let ids = style_ids(&s);
    let lkey = local_keys(&s).first().copied().unwrap_or(0);
    let l_id = ids.first().map(|x| x.1.clone()).unwrap_or_default();
    match mcp.ok("list_targets", json!({})) {
        Ok(res) => {
            let v = res.json();
            let d = v["dictionaries"].as_array().cloned().unwrap_or_default();
            let kinds: Vec<&str> = d.iter().filter_map(|x| x["kind"].as_str()).collect();
            let got_ids: Vec<&str> = d.iter().filter_map(|x| x["id"].as_str()).collect();
            let want_ids: Vec<&str> = ids.iter().map(|x| x.1.as_str()).collect();
            r.check("W-06", kinds == ["local", "local", "local", "online"], format!("kind:{kinds:?}"));
            r.check("W-06", got_ids == want_ids && got_ids.last() == Some(&"online-bing"), format!("id 与状态的 style_id 相同:{got_ids:?}"));
            let text = res.text();
            r.check("W-06", !text.contains("D:\\") && !text.contains(".mdx") && !text.contains("pack_en"), "回复里没有词典的路径");
            r.check("W-06", v["theme_fields"].as_str().is_some_and(|f| f.contains("shape.head_size: 12 到 72")), "theme_fields 含 shape.head_size: 12 到 72");
            r.check("W-06", v["presets"].as_array().map(Vec::len) == Some(20) && v["current_theme"] == "09 晴空蓝", format!("20 套预设,current_theme = {}", v["current_theme"]));
        }
        Err(e) => r.fail("W-06", e),
    }

    // ---------- W-05 页面里打不到 MCP ----------
    let _ = lookup_all(&app, "went");
    r.ok("W-05", mcp.ok("set_theme", json!({"changes": {"colors": {"accent": "#FF6600"}}})).map(|_| ()));
    let _ = app.idle();
    let _ = frame(&app, "main", lkey);
    let calls1 = calls(&app);
    let reset = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "reset_theme", "arguments": {}}}).to_string();
    let attack = format!(
        "var u = '{url}'; var b = {reset:?}; var bt = {bt:?}; \
         try {{ navigator.sendBeacon(u, b); }} catch (e) {{}} \
         try {{ fetch(u, {{method: 'POST', mode: 'no-cors', body: b}}).catch(function () {{}}); }} catch (e) {{}} \
         try {{ fetch(u, {{method: 'POST', mode: 'no-cors', body: bt}}).catch(function () {{}}); }} catch (e) {{}} return true;",
        bt = format!("{reset} Bearer {}", mcp.token)
    );
    r.ok("W-05", eval_in(&app, "main", &attack));
    r.ok("W-05", eval_in(&app, "main", &frame_script(lkey, &format!("var w = f.contentWindow; return w.eval({:?}) || true;", format!("(function () {{ {attack} }})()")))));
    std::thread::sleep(Duration::from_secs(1));
    r.check("W-05", calls(&app) == calls1, format!("页面发出的请求之后 calls 仍是 {calls1}(现在 {})", calls(&app)));
    let acc = shell_accent(&app, "main");
    r.check("W-05", acc == "#FF6600", format!("--accent 仍是 #FF6600:{acc}"));
    let _ = mcp.ok("reset_theme", json!({}));

    // ---------- W-18 预览 ----------
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    let hist0 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    match mcp.ok("preview", json!({"word": "hello"})) {
        Ok(res) => {
            let png = res.png().unwrap_or_default();
            let s = app.state().unwrap_or_default();
            let outer = &s["window"]["outer"];
            let size = png_size(&png);
            r.check("W-18", size.is_some() && size.map(|(w, h)| (w as u64, h as u64)) == outer["width"].as_u64().zip(outer["height"].as_u64()), format!("截图 {size:?},窗口 {outer}"));
            save("w18-preview.png", &png);
            r.check("W-18", s["view"] == "lookup" && s["current"]["word"] == "hello" && s["current"]["page_ready"] == true, format!("view {},word {}", s["view"], s["current"]["word"]));
            r.check("W-18", s["history"] == hist0, "历史不变");
            r.check("W-18", s["mcp"]["last"]["tool"] == "preview" && s["mcp"]["last"]["page_ready"] == true, format!("mcp.last = {}", s["mcp"]["last"]));
        }
        Err(e) => r.fail("W-18", e),
    }
    match mcp.ok("preview", json!({"word": "hello", "dict": "online-bing"})) {
        Ok(_) => {
            let s = app.state().unwrap_or_default();
            r.check("W-18", s["current"]["active_tab"] == json!(BING), format!("dict = online-bing → active_tab {}", s["current"]["active_tab"]));
        }
        Err(e) => r.fail("W-18", e),
    }
    for args in [json!({"word": "hello", "dict": "nope"}), json!({"word": " "})] {
        let res = mcp.call("preview", args.clone());
        r.check("W-18", res.as_ref().is_ok_and(|x| x.is_error), format!("{args} 被拒:{:?}", res.map(|x| x.text())));
    }
    let main_hwnd = app.state().ok().and_then(|s| s["window"]["hwnd"].as_i64()).unwrap_or(0) as isize;
    let tray = app.state().ok().and_then(|s| s["tray"]["hwnd"].as_i64()).unwrap_or(0) as isize;
    probe::post(main_hwnd, WM_CLOSE, 0, 0);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["window"]["visible"] == false);
    let res = mcp.call("preview", json!({"word": "hello"}));
    r.check("W-18", res.as_ref().is_ok_and(|x| x.is_error && x.text().contains("主窗口现在没有显示")), format!("托盘里:{:?}", res.map(|x| x.text())));
    probe::post(tray, WM_COMMAND, CMD_SHOW, 0);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["window"]["visible"] == true);
    probe::minimize(main_hwnd);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["window"]["minimized"] == true);
    let res = mcp.call("preview", json!({"word": "hello"}));
    r.check("W-18", res.as_ref().is_ok_and(|x| x.is_error && x.text().contains("主窗口现在没有显示")), format!("最小化:{:?}", res.map(|x| x.text())));
    probe::post(tray, WM_COMMAND, CMD_SHOW, 0);
    let _ = app.wait_state(Duration::from_secs(5), |s| s["window"]["visible"] == true && s["window"]["minimized"] == false);
    let res = mcp.call("preview", json!({"word": "hello"}));
    r.check("W-18", res.as_ref().is_ok_and(|x| !x.is_error && x.png().is_some()), "恢复显示后正常");

    // ---------- W-19 查看词条结构 ----------
    let hist0 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    match mcp.ok("inspect_entry", json!({"word": "went", "dict": l_id})) {
        Ok(res) => {
            let v = res.json();
            save("w19-inspect-L.json", &pretty(&v));
            let sheets: Vec<&str> = v["stylesheets"].as_array().map(|a| a.iter().filter_map(|x| x["href"].as_str()).collect()).unwrap_or_default();
            let outline = v["outline"].as_str().unwrap_or("");
            r.check("W-19", sheets.iter().any(|h| h.starts_with(&format!("/res/{lkey}/"))) && sheets.contains(&format!("/style/{lkey}/user.css").as_str()), format!("L 的样式表:{sheets:?}"));
            let depth = outline.lines().map(|l| (l.len() - l.trim_start().len()) / 2).max().unwrap_or(0);
            r.check("W-19", outline.lines().count() <= 500 && depth <= 10 && !outline.is_empty(), format!("提纲 {} 行、深 {depth} 层", outline.lines().count()));
            r.check("W-19", v["classes"].as_array().is_some_and(|a| !a.is_empty()), "classes 非空");
        }
        Err(e) => r.fail("W-19", e),
    }
    match mcp.ok("inspect_entry", json!({"word": "went", "dict": "online-bing"})) {
        Ok(res) => {
            let v = res.json();
            let sheets = v["stylesheets"].to_string();
            r.check("W-19", sheets.contains("/qy/online.css") && v["outline"].as_str().is_some_and(|o| o.contains("div.qy-head")), "B:有 /qy/online.css,提纲里有 div.qy-head");
        }
        Err(e) => r.fail("W-19", e),
    }
    let res = mcp.call("inspect_entry", json!({"word": "went", "dict": "nope"}));
    r.check("W-19", res.as_ref().is_ok_and(|x| x.is_error), "词典标识不存在 → 被拒");
    let hist1 = app.state().map(|s| s["history"].clone()).unwrap_or_default();
    r.check("W-19", hist0 == hist1, "历史不变");

    // ---------- W-20 开关、令牌、端口 ----------
    let old = mcp.token.clone();
    r.ok("W-20", app.action("mcp_regenerate_token", json!({})));
    let s = app.state().unwrap_or_default();
    match Mcp::from_state(&s) {
        Some(new) => {
            tokens.push(new.token.clone());
            r.check("W-20", new.token != old, "state.mcp.token 变了");
            let st_old = mcp.post(&ping, &[]).map(|x| x.0);
            let st_new = new.post(&ping, &[]).map(|x| x.0);
            r.check("W-20", st_old == Ok(401) && st_new == Ok(200), format!("旧令牌 {st_old:?}、新令牌 {st_new:?}"));
            let port = new.port;
            r.ok("W-20", app.action("set_mcp", json!({"on": false})));
            let closed = system::wait_for(Duration::from_secs(2), || !port_open(port));
            let s = app.state().unwrap_or_default();
            r.check("W-20", closed && s["mcp"]["running"] == false, format!("关掉后 2 秒内端口 {port} 关闭、running 为假"));
            r.ok("W-20", app.action("set_mcp", json!({"on": true})));
            let s = app.state().unwrap_or_default();
            match Mcp::from_state(&s) {
                Some(again) => {
                    r.check("W-20", again.token == new.token && again.init().is_ok(), format!("再打开 → 新端口 {} 可用,令牌不变", again.port));
                }
                None => r.fail("W-20", "再打开后 MCP 没有运行"),
            }
        }
        None => r.fail("W-20", "重新生成令牌后 MCP 没有运行"),
    }
    // 端口被占用
    {
        let busy = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy_port = busy.local_addr().unwrap().port();
        let tmp2 = Tmp::new("stage8-busy");
        prepare(tmp2.path(), &dicts[..1], &format!("developer_mode = true\ndebug_api = true\nmcp_enabled = true\nmcp_port = {busy_port}\n"));
        let app2 = start(tmp2.path(), &m, &[]);
        let s = app2.state().unwrap_or_default();
        let err = s["mcp"]["error"].as_str().unwrap_or("").to_string();
        r.check("W-20", s["mcp"]["running"] == false && err.contains(&busy_port.to_string()), format!("端口 {busy_port} 被占用:running {},error {err}", s["mcp"]["running"]));
        let _ = app2.action("set_view", json!({"view": "settings/developer"}));
        std::thread::sleep(Duration::from_millis(500));
        if let Ok((png, _, _)) = app2.screenshot("main") {
            save("w20-port-busy.png", &png);
            let n = decode_png(&png).map_or(0, |img| count_color(&img, (0, 0, img.0, img.1), 0xD83A2E, 40));
            r.check("W-20", n > 20, format!("设置 · 开发者 截图里有红字(像素 {n})"));
        }
        let _ = app2.quit(tmp2.path());
        drop(busy);
    }
    let debug_port: u16 = app.endpoint["url"].as_str().and_then(|u| u.rsplit(':').next()?.split('/').next()?.parse().ok()).unwrap_or(0);
    let mcp_port = app.state().ok().and_then(|s| s["mcp"]["port"].as_u64()).unwrap_or(0) as u16;

    // W-24、W-25 在关开发者模式之前查(之后调试接口就没了)
    w24_w25(&mut r, &app, &t, &files0, &sentinel, &tokens, console0);
    save("mcp-mcp.json", &pretty(&json!(*mcp.log.borrow())));
    save("state-mcp.json", &pretty(&app.state().unwrap_or_default()));

    let st = app.action("set_developer", json!({"on": false}));
    r.check("W-20", st.is_ok(), format!("set_developer off 先回复:{st:?}"));
    let both = system::wait_for(Duration::from_secs(2), || !port_open(mcp_port) && !port_open(debug_port));
    r.check("W-20", both, format!("2 秒内 MCP 端口 {mcp_port} 和调试接口端口 {debug_port} 都关闭"));
    let mut app = app;
    app.proc.kill();
    system::wait_for(Duration::from_secs(10), || system::webviews_with(&t.to_string_lossy()).is_empty());
    drop(tmp);
    let after_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let diff = ui::snapshot::diff(&before_dicts, &after_dicts);
    r.check("A-03", diff.is_empty(), format!("词典目录 {} 项前后一致 {diff:?}", before_dicts.files.len()));
    user_dirs.after(&mut r);
    r.check("A-05", clipboard::sequence() == seq_before, "系统剪贴板的序号前后相同");
    r.finish();
}

// ================ stage8_style:W-07 ~ W-17 ================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage8_style() {
    ui::require_dicts();
    let mut r = report("style");
    let user_dirs = ui::UserDirs::before();
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let seq_before = clipboard::sequence();
    let m = Mock::start();
    let sentinel = Sentinel::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage8-style");
    let t = tmp.path().to_path_buf();

    // 先启动一次,拿到各词典的样式标识(W-16 要在启动前放好样式文件)
    let app = launch(&tmp, &dicts, &m, DEV);
    let s = app.state().unwrap_or_default();
    let ids = style_ids(&s);
    let names: Vec<String> = ids.iter().map(|x| x.2.clone()).collect();
    let (l_id, o_id) = (ids.first().map(|x| x.1.clone()).unwrap_or_default(), ids.get(1).map(|x| x.1.clone()).unwrap_or_default());
    let l_slot = ids.first().map(|x| x.0).unwrap_or(0);
    let _ = app.quit(&t);

    // ---------- W-16 启动时的坏样式文件 ----------
    let styles = t.join("config").join("styles");
    fs::create_dir_all(&styles).unwrap();
    let bad_css = format!("body{{background:url(http://127.0.0.1:{}/leak)}}", sentinel.port);
    fs::write(styles.join(format!("{l_id}.css")), &bad_css).unwrap();
    fs::write(styles.join(format!("{o_id}.css")), "body { background-color: rgb(1, 2, 3) !important; }").unwrap();
    let files0 = files_of(&t);
    let app = start(&t, &m, &[]);
    let console0 = console_start(&app);
    let mut tokens = vec![token_of(&app)];
    let keys = local_keys(&app.state().unwrap_or_default());
    let (lk, ok_, ck) = (keys.first().copied().unwrap_or(0), keys.get(1).copied().unwrap_or(1), keys.get(2).copied().unwrap_or(2));
    let _ = lookup_all(&app, "went");
    let user_css_text = |key: u64| format!("var x = new XMLHttpRequest(); x.open('GET', '/style/{key}/user.css', false); x.send(); return x.responseText;");
    let l_css = eval_in(&app, "main", &user_css_text(lk)).unwrap_or_default();
    r.check("W-16", l_css == "", format!("L 框架同步读 /style/{lk}/user.css 为空:{l_css}"));
    match frame(&app, "main", ok_) {
        Ok(v) => r.check("W-16", v["bg"] == "rgb(1, 2, 3)", format!("O 的样式生效:{}", v["bg"])),
        Err(e) => r.fail("W-16", e),
    }
    std::thread::sleep(Duration::from_millis(500));
    r.check("W-16", sentinel.hits() == 0, "哨兵没有收到请求");
    let s = app.state().unwrap_or_default();
    let want = format!("{} 的自定义样式不合规,已忽略", names.first().cloned().unwrap_or_default());
    r.check("W-16", s["status"].as_str().is_some_and(|x| x.contains(&want)), format!("状态栏:{}", s["status"]));
    let rejected = s["styles"]["rejected"].as_array().cloned().unwrap_or_default();
    r.check("W-16", rejected.len() == 1 && rejected[0]["id"] == json!(l_id) && rejected[0]["reason"].as_str().is_some_and(|x| !x.is_empty()), format!("styles.rejected = {rejected:?}"));
    r.check("W-16", fs::read_to_string(styles.join(format!("{l_id}.css"))).ok() == Some(bad_css.clone()), "L 的文件仍在原处");
    let mcp = match mcp_of(&app) {
        Ok(m) => m,
        Err(e) => {
            r.fail("W-07", e);
            return finish(r, app, tmp, user_dirs, before_dicts, seq_before, None, "style");
        }
    };
    let _ = mcp.ok("reset_dict_style", json!({"dict": l_id}));
    let _ = mcp.ok("reset_dict_style", json!({"dict": o_id}));

    // ---------- W-07 改颜色 ----------
    let _ = lookup_all(&app, "hello");
    let _ = app.action("set_view", json!({"view": "settings/appearance"}));
    std::thread::sleep(Duration::from_millis(400));
    let before_px = shot(&app, "w07-appearance-before.png").map_or(usize::MAX, |img| count_color(&img, (0, 0, img.0, img.1), 0xFF6600, 3));
    match mcp.ok("set_theme", json!({"changes": {"colors": {"accent": "#FF6600"}}})) {
        Ok(res) => r.check("W-07", res.text().contains("\"accent\": \"#FF6600\""), "返回的主题里 accent 为 #FF6600"),
        Err(e) => r.fail("W-07", e),
    }
    let got = mcp.ok("get_theme", json!({})).map(|x| x.json()["colors"]["accent"].clone()).unwrap_or_default();
    r.check("W-07", got == "#FF6600", format!("get_theme 读回 {got}"));
    let s = app.state().unwrap_or_default();
    r.check("W-07", s["theme"]["number"] == 0 && s["theme"]["custom"] == true && s["theme"]["base"] == 9, format!("theme = {}", s["theme"]));
    std::thread::sleep(Duration::from_millis(400));
    let after_px = shot(&app, "w07-appearance-after.png").map_or(0, |img| count_color(&img, (0, 0, img.0, img.1), 0xFF6600, 3));
    r.check("W-07", before_px == 0 && after_px >= 300, format!("外观页截图里 #FF6600 的像素:之前 {before_px},之后 {after_px}"));
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.idle();
    r.check("W-07", shell_accent(&app, "main") == "#FF6600", "外壳 --accent 为 #FF6600");
    match frame_until(&app, "main", BING, |v| v["pos_color"] == "rgb(255, 102, 0)") {
        Ok(_) => r.note("W-07", "✓ B 的 .qy-pos 为 rgb(255, 102, 0)"),
        Err(e) => r.fail("W-07", format!("B 的 .qy-pos:{e}")),
    }
    match popup(&app, "hello") {
        Ok(id) => {
            let target = format!("popup:{id}");
            r.check("W-07", shell_accent(&app, &target) == "#FF6600", "取词框外壳 --accent");
            match frame_until(&app, &target, BING, |v| v["pos_color"] == "rgb(255, 102, 0)") {
                Ok(_) => r.note("W-07", "✓ 取词框 B 的 .qy-pos"),
                Err(e) => r.fail("W-07", format!("取词框 B 的 .qy-pos:{e}")),
            }
        }
        Err(e) => r.fail("W-07", e),
    }
    let theme_file = t.join("config").join("themes").join("current.toml");
    let tf = fs::read_to_string(&theme_file).unwrap_or_default();
    let st = fs::read_to_string(settings_path(&t)).unwrap_or_default();
    r.check("W-07", tf.contains("accent = \"#FF6600\"") && st.contains("theme = 0"), "current.toml 有 accent,settings.toml 里 theme = 0");
    let _ = mcp.ok("set_theme", json!({"changes": {"colors": {"accent_paper": "#0B7F75"}}}));
    let _ = app.idle();
    match frame_until(&app, "main", BING, |v| v["pos_color"] == "rgb(11, 127, 117)") {
        Ok(_) => r.check("W-07", shell_accent(&app, "main") == "#FF6600", "accent_paper 改后 B 变、外壳的 --accent 仍是 #FF6600"),
        Err(e) => r.fail("W-07", format!("accent_paper:{e}")),
    }

    // ---------- W-08 改形状和字体 ----------
    let _ = mcp.ok("set_theme", json!({"changes": {"style": "japanese", "shape": {"head_font": "Georgia", "head_size": 40, "control_radius": 8, "window_radius": 0, "line_dashed": true}}}));
    let _ = app.idle();
    match frame_until(&app, "main", BING, |v| v["head_size"].as_f64() == Some(40.0)) {
        Ok(v) => r.check("W-08", v["head_font"].as_str().is_some_and(|f| f.starts_with("Georgia")), format!("B 的词头 40 像素、字体 {}", v["head_font"])),
        Err(e) => r.fail("W-08", e),
    }
    let radius = eval_in(&app, "main", SHELL_VARS).map(|v| v["radius"].clone()).unwrap_or_default();
    r.check("W-08", radius == "8px", format!("外壳 --radius = {radius}"));
    let second = eval_in(&app, "main", "var s = document.querySelectorAll('section.qy-dict:not([hidden])')[1]; return s ? getComputedStyle(s).borderTopStyle : null;").unwrap_or_default();
    r.check("W-08", second == "dashed", format!("第二个词典段 border-top-style = {second}"));
    let pid = app.state().ok().and_then(|s| popups(&s).first().and_then(|p| p["id"].as_u64()));
    if let Some(id) = pid {
        let target = format!("popup:{id}");
        match frame_until(&app, &target, BING, |v| v["head_size"].as_f64().is_some_and(|x| (x - 28.8).abs() <= 0.5)) {
            Ok(_) => r.note("W-08", "✓ 取词框词头 28.8 像素"),
            Err(e) => r.fail("W-08", format!("取词框词头:{e}")),
        }
        let corner = |app: &App| app.state().ok().and_then(|s| popups(&s).iter().find(|p| p["id"] == json!(id)).map(|p| p["corner"].clone())).unwrap_or_default();
        r.check("W-08", corner(&app) == "square", format!("取词框 corner = {}", corner(&app)));
        for (wr, want) in [(4, "small"), (10, "round")] {
            let _ = mcp.ok("set_theme", json!({"changes": {"shape": {"window_radius": wr}}}));
            let _ = app.idle();
            let ok = app.wait_state(Duration::from_secs(3), |s| popups(s).iter().any(|p| p["id"] == json!(id) && p["corner"] == want)).is_ok();
            r.check("W-08", ok, format!("window_radius {wr} → {want}"));
        }
    } else {
        r.fail("W-08", "没有取词框");
    }
    r.check("W-08", shell_accent(&app, "main") == "#FF6600", "颜色仍是 W-07 的");
    close_all(&app);

    // ---------- W-09 改主题被拒 ----------
    let theme_before = mcp.ok("get_theme", json!({})).map(|x| x.text()).unwrap_or_default();
    let mtime = fs::metadata(&theme_file).and_then(|m| m.modified()).ok();
    for (changes, field) in [
        (json!({"colors": {"accent": "red"}}), "accent"),
        (json!({"colors": {"shell_bg": "#FFF"}}), "shell_bg"),
        (json!({"shape": {"control_radius": 200}}), "control_radius"),
        (json!({"shape": {"ui_font": "Inter; } body { display: none"}}), "ui_font"),
        (json!({"colors": {"glow": "#FFFFFF"}}), "glow"),
        (json!({"extra": 1}), "extra"),
        (json!({"name": ""}), "名称"),
        (json!("x"), "对象"),
    ] {
        let res = mcp.call("set_theme", json!({"changes": changes}));
        r.check("W-09", res.as_ref().is_ok_and(|x| x.is_error && x.text().contains(field)), format!("{changes} 被拒、提到 {field}:{:?}", res.map(|x| x.text())));
    }
    let res = mcp.call("set_theme", json!({}));
    r.check("W-09", res.as_ref().is_ok_and(|x| x.is_error && x.text().contains("changes")), format!("缺 changes:{:?}", res.map(|x| x.text())));
    r.check("W-09", mcp.ok("get_theme", json!({})).map(|x| x.text()).unwrap_or_default() == theme_before, "get_theme 不变");
    r.check("W-09", fs::metadata(&theme_file).and_then(|m| m.modified()).ok() == mtime, "current.toml 的修改时间不变");
    r.check("W-09", shell_accent(&app, "main") == "#FF6600", "外壳的 --accent 不变");

    // ---------- W-10 恢复与自定义卡片 ----------
    let _ = mcp.ok("reset_theme", json!({"preset": 4}));
    let s = app.state().unwrap_or_default();
    let st = fs::read_to_string(settings_path(&t)).unwrap_or_default();
    r.check("W-10", s["theme"]["number"] == 4 && s["theme"]["dark"] == true && s["theme"]["file"] == true && st.contains("theme = 4") && theme_file.exists(), format!("reset_theme 4:{}", s["theme"]));
    let _ = mcp.ok("reset_theme", json!({}));
    r.check("W-10", app.state().ok().map(|s| s["theme"]["number"].clone()) == Some(json!(9)), "reset_theme {} → 9");
    for p in [json!(21), json!("x")] {
        let res = mcp.call("reset_theme", json!({"preset": p}));
        r.check("W-10", res.as_ref().is_ok_and(|x| x.is_error), format!("preset {p} 被拒"));
    }
    let tf = fs::read_to_string(&theme_file).unwrap_or_default();
    let edited = tf.lines().map(|l| if l.trim_start().starts_with("accent = ") { "accent = \"#0B7F75\"".to_string() } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    fs::write(&theme_file, &edited).unwrap();
    r.ok("W-10", app.action("set_theme", json!({"custom": true})));
    let _ = app.idle();
    r.check("W-10", shell_accent(&app, "main") == "#0B7F75", format!("手改后点自定义卡片:--accent = {}", shell_accent(&app, "main")));
    fs::write(&theme_file, edited.replace("accent = \"#0B7F75\"", "accent = \"red\"")).unwrap();
    let res = app.action("set_theme", json!({"custom": true}));
    let s = app.state().unwrap_or_default();
    r.check("W-10", res.is_err() && shell_accent(&app, "main") == "#0B7F75" && s["status"].as_str().is_some_and(|x| x.contains("自定义主题没有换上")), format!("不合规的文件:主题不变,状态栏 {}", s["status"]));
    fs::write(&theme_file, edited.replace("accent = \"#0B7F75\"", "accent = \"#FF6600\"")).unwrap();
    let _ = app.action("set_theme", json!({"custom": true}));

    // ---------- W-12 本地词典的覆盖样式 ----------
    let _ = lookup_all(&app, "went");
    let l_style = "body { background-color: rgb(255, 238, 221) !important; }";
    r.ok("W-12", mcp.ok("set_dict_style", json!({"dict": l_id, "css": l_style})).map(|_| ()));
    match frame_until(&app, "main", lk, |v| v["bg"] == "rgb(255, 238, 221)") {
        Ok(v) => {
            let last = v["sheets"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default();
            r.check("W-12", last == json!(format!("/style/{lk}/user.css")), format!("最后一个样式表是 {last}"));
        }
        Err(e) => r.fail("W-12", e),
    }
    for k in [ok_, ck] {
        let v = frame(&app, "main", k).unwrap_or_default();
        r.check("W-12", v["bg"] != "rgb(255, 238, 221)", format!("{k} 号词典不变:{}", v["bg"]));
    }
    let back = mcp.ok("get_dict_style", json!({"dict": l_id})).map(|x| x.text()).unwrap_or_default();
    r.check("W-12", back == l_style, "get_dict_style 读回相同");
    let lt = mcp.ok("list_targets", json!({})).map(|x| x.json()).unwrap_or_default();
    let custom: Vec<&str> = lt["dictionaries"].as_array().map(|a| a.iter().filter(|d| d["has_custom_style"] == true).filter_map(|d| d["id"].as_str()).collect()).unwrap_or_default();
    r.check("W-12", custom == [l_id.as_str()], format!("只有 L 的 has_custom_style 为真:{custom:?}"));
    let s = app.state().unwrap_or_default();
    let has: Vec<bool> = s["dicts"].as_array().map(|a| a.iter().map(|d| d["has_style"] == true).collect()).unwrap_or_default();
    r.check("W-12", has.first() == Some(&true) && has.iter().filter(|x| **x).count() == 1, format!("状态 has_style:{has:?}"));
    r.check("W-12", fs::read_to_string(styles.join(format!("{l_id}.css"))).ok().as_deref() == Some(l_style), "样式文件的内容与写入的相同");
    match popup(&app, "went") {
        Ok(id) => match frame_until(&app, &format!("popup:{id}"), lk, |v| v["bg"] == "rgb(255, 238, 221)") {
            Ok(_) => r.note("W-12", "✓ 取词框里 L 同样是这个底色"),
            Err(e) => r.fail("W-12", format!("取词框:{e}")),
        },
        Err(e) => r.fail("W-12", e),
    }
    close_all(&app);

    // ---------- W-13 在线词典的覆盖样式 ----------
    let _ = lookup_all(&app, "hello");
    r.ok("W-13", mcp.ok("set_dict_style", json!({"dict": "online-bing", "css": ".qy-pos { color: rgb(10, 127, 63); }"})).map(|_| ()));
    let green = |v: &Value| v["pos_color"] == "rgb(10, 127, 63)";
    r.check("W-13", frame_until(&app, "main", BING, green).is_ok(), "主窗口 B 的 .qy-pos");
    match popup(&app, "hello") {
        Ok(id) => r.check("W-13", frame_until(&app, &format!("popup:{id}"), BING, green).is_ok(), "取词框 B 的 .qy-pos"),
        Err(e) => r.fail("W-13", e),
    }
    close_all(&app);
    let _ = lookup_all(&app, "went");
    let lbg = frame(&app, "main", lk).unwrap_or_default();
    r.check("W-13", lbg["bg"] == "rgb(255, 238, 221)", "L 不受影响");
    let _ = mcp.ok("reset_theme", json!({"preset": 17}));
    let _ = app.idle();
    match frame_until(&app, "main", BING, |v| v["head_font"].as_str().is_some_and(|f| f.starts_with("Nunito") || f.starts_with("\"Nunito\""))) {
        Ok(v) => r.check("W-13", green(&v), format!("换成 17 之后 .qy-pos 仍是覆盖的颜色,词头字体 {}", v["head_font"])),
        Err(e) => r.fail("W-13", e),
    }
    m.set_word("ouch", Rule::status(500));
    let _ = lookup_all(&app, "ouch");
    let err_sheets = eval_in(&app, "main", &frame_script(BING, "return Array.from(d.styleSheets).map(function (x) { return x.href ? new URL(x.href).pathname : null; });")).unwrap_or_default();
    r.check("W-13", err_sheets.to_string().contains("/style/1000/user.css"), format!("B 出错页也加载了覆盖样式:{err_sheets}"));
    m.reset_rules();

    // ---------- W-14 覆盖样式引用词典资源 ----------
    let _ = lookup_all(&app, "went");
    let seq0 = app.get("/requests?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
    let _ = mcp.ok("set_dict_style", json!({"dict": l_id, "css": "body { background-image: url(LM5style.css); }"}));
    let _ = app.idle();
    std::thread::sleep(Duration::from_millis(500));
    let reqs = app.get(&format!("/requests?since={seq0}")).ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    let hit = reqs.iter().find(|q| q["path"].as_str().is_some_and(|p| p.ends_with(&format!("/style/{lk}/LM5style.css"))));
    let wrong = reqs.iter().any(|q| q["path"].as_str().is_some_and(|p| p.ends_with("/style/LM5style.css")));
    r.check("W-14", hit.is_some_and(|q| q["status"] == 200) && !wrong, format!("/style/{lk}/LM5style.css:{hit:?},错误的地址 {wrong}"));

    // ---------- W-15 被拒的样式和标识 ----------
    let keep = "body { background-color: rgb(255, 238, 221) !important; }";
    let _ = mcp.ok("set_dict_style", json!({"dict": l_id, "css": keep}));
    let _ = app.idle();
    let snap_files = files_of(&t);
    let mut reasons = BTreeSet::new();
    for css in [
        "@import 'x.css';".to_string(),
        ".a{background:url(https://evil.example/x)}".to_string(),
        format!(".a{{background:image-set(\"//127.0.0.1:{}/x.png\" 1x)}}", sentinel.port),
        ".a{background:u\\72l(https://evil.example)}".to_string(),
        "a".repeat(64 * 1024 + 1),
    ] {
        let res = mcp.call("set_dict_style", json!({"dict": l_id, "css": css}));
        match res {
            Ok(x) if x.is_error => {
                reasons.insert(x.text());
            }
            other => r.fail("W-15", format!("应被拒:{:?}", other.map(|x| x.text()))),
        }
    }
    r.check("W-15", reasons.len() == 5, format!("原因各不相同:{reasons:?}"));
    r.check("W-15", fs::read_to_string(styles.join(format!("{l_id}.css"))).ok().as_deref() == Some(keep), "L 的样式文件不变");
    r.check("W-15", frame(&app, "main", lk).map(|v| v["bg"].clone()).unwrap_or_default() == "rgb(255, 238, 221)", "L 框架不变");
    std::thread::sleep(Duration::from_secs(2));
    r.check("W-15", sentinel.hits() == 0, "2 秒内哨兵没有收到请求");
    for d in ["../../evil", "C:\\evil", "online-xxx", ""] {
        let res = mcp.call("set_dict_style", json!({"dict": d, "css": ".a{}"}));
        r.check("W-15", res.as_ref().is_ok_and(|x| x.is_error), format!("dict = {d:?} 被拒"));
    }
    r.check("W-15", files_of(&t) == snap_files, "前后测试目录(不含 cache)的文件清单相同");

    // ---------- W-17 恢复默认 ----------
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    std::thread::sleep(Duration::from_millis(400));
    let _ = shot(&app, "w17-dicts-custom-style.png");
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = mcp.ok("reset_dict_style", json!({"dict": l_id}));
    let _ = app.idle();
    let gone = !styles.join(format!("{l_id}.css")).exists();
    let restored = frame_until(&app, "main", lk, |v| v["bg"] != "rgb(255, 238, 221)").is_ok();
    let text = mcp.ok("get_dict_style", json!({"dict": l_id})).map(|x| x.text()).unwrap_or_default();
    r.check("W-17", gone && restored && text == "(这本词典没有自定义样式)", format!("reset_dict_style:文件不在 {gone},框架恢复 {restored},{text}"));
    let _ = mcp.ok("set_dict_style", json!({"dict": l_id, "css": keep}));
    r.ok("W-17", app.action("reset_dict_style", json!({"slot": l_slot})));
    let _ = app.idle();
    r.check("W-17", !styles.join(format!("{l_id}.css")).exists() && frame_until(&app, "main", lk, |v| v["bg"] != "rgb(255, 238, 221)").is_ok(), "调试接口的 reset_dict_style 同样恢复");

    // ---------- W-11 保存与坏文件 ----------
    let _ = mcp.ok("set_theme", json!({"changes": {"colors": {"accent": "#FF6600"}}}));
    let _ = mcp.ok("set_dict_style", json!({"dict": l_id, "css": keep}));
    w24_w25(&mut r, &app, &t, &files0, &sentinel, &tokens, console0);
    save("mcp-style.json", &pretty(&json!(*mcp.log.borrow())));
    let _ = app.quit(&t);
    let app = start(&t, &m, &[]);
    tokens.push(token_of(&app));
    let _ = lookup_all(&app, "went");
    r.check("W-11", shell_accent(&app, "main") == "#FF6600", "重启后外壳 --accent 为 #FF6600");
    r.check("W-12", frame_until(&app, "main", lk, |v| v["bg"] == "rgb(255, 238, 221)").is_ok(), "重启后 L 的覆盖样式仍在");
    let _ = app.quit(&t);
    let tf = fs::read_to_string(&theme_file).unwrap_or_default();
    let broken = tf.lines().map(|l| if l.trim_start().starts_with("ui_font = ") { "ui_font = \"Inter; } body {display:none\"".to_string() } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    fs::write(&theme_file, &broken).unwrap();
    let app = start(&t, &m, &[]);
    tokens.push(token_of(&app));
    let s = app.state().unwrap_or_default();
    r.check("W-11", s["theme"]["number"] == 9 && s["status"].as_str().is_some_and(|x| x.contains("已改用默认主题")), format!("坏的主题文件:theme {},状态栏 {}", s["theme"]["number"], s["status"]));
    r.check("W-11", fs::read_to_string(&theme_file).ok().as_deref() == Some(broken.as_str()), "current.toml 没有被覆盖");

    // ---------- W-24 命令行指定词典 ----------
    {
        let tmp2 = Tmp::new("stage8-cmdline");
        let t2 = tmp2.path();
        prepare(t2, &dicts, DEV);
        let files_before = files_of(t2);
        let app2 = start(t2, &m, &[dicts[0].as_os_str()]);
        tokens.push(token_of(&app2));
        match mcp_of(&app2) {
            Ok(m2) => {
                let id = style_ids(&app2.state().unwrap_or_default()).first().map(|x| x.1.clone()).unwrap_or_default();
                let _ = lookup_all(&app2, "went");
                let a = m2.ok("set_dict_style", json!({"dict": id, "css": keep}));
                let b = m2.ok("set_theme", json!({"changes": {"colors": {"accent": "#FF6600"}}}));
                let _ = app2.idle();
                let applied = frame_until(&app2, "main", 0, |v| v["bg"] == "rgb(255, 238, 221)").is_ok() && shell_accent(&app2, "main") == "#FF6600";
                let new: Vec<String> = files_of(t2).difference(&files_before).filter(|f| f.starts_with("config\\styles") || f.starts_with("config\\themes")).cloned().collect();
                r.check("W-24", a.is_ok() && b.is_ok() && applied && new.is_empty(), format!("命令行指定词典:立即生效 {applied},没有新的主题、样式文件 {new:?}"));
            }
            Err(e) => r.fail("W-24", e),
        }
        let _ = app2.quit(t2);
    }
    finish(r, app, tmp, user_dirs, before_dicts, seq_before, None, "style");
}

// ================ stage8_look:W-21 ~ W-23 ================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage8_look() {
    ui::require_dicts();
    let mut r = report("look");
    let user_dirs = ui::UserDirs::before();
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let seq_before = clipboard::sequence();
    let m = Mock::start();
    let sentinel = Sentinel::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage8-look");
    let t = tmp.path().to_path_buf();
    prepare(&t, &dicts, DEV);
    let files0 = files_of(&t);
    let app = start(&t, &m, &[]);
    let console0 = console_start(&app);
    let tokens = vec![token_of(&app)];
    let s = app.state().unwrap_or_default();
    let keys = local_keys(&s);
    let lk = keys.first().copied().unwrap_or(0);
    let l_slot = style_ids(&s).first().map(|x| x.0).unwrap_or(0);

    // ---------- W-21 纸 ----------
    let _ = lookup_all(&app, "went");
    let all_12 = |v: &Value| v["margin"] == json!(["12px", "12px", "12px", "12px"]);
    for (n, radius) in [(4u8, "0px"), (8, "2px"), (10, "6px")] {
        let _ = set_theme(&app, n);
        for (i, k) in keys.iter().enumerate() {
            let _ = i;
            match frame_until(&app, "main", *k, all_12) {
                Ok(v) => {
                    // 段的高度 = 标题 + 框架 + 24:直接量框架上下与段内相邻元素的距离,各 12(±1)
                    let (gt, gb) = (v["gap_top"].as_f64().unwrap_or(f64::NAN), v["gap_bottom"].as_f64().unwrap_or(f64::NAN));
                    r.check("W-21", v["local"] == true && v["radius"] == radius && (gt - 12.0).abs() <= 1.0 && (gb - 12.0).abs() <= 1.0, format!("主题 {n:02} 词典 {k}:四边 12 像素、圆角 {},框架上方 {gt:.1}、下方 {gb:.1}", v["radius"]));
                }
                Err(e) => r.fail("W-21", format!("主题 {n:02} 词典 {k}:{e}")),
            }
        }
        let b = frame(&app, "main", BING).unwrap_or_default();
        r.check("W-21", b["local"] == false && b["margin"] == json!(["0px", "0px", "0px", "0px"]), format!("主题 {n:02} B 的外边距 0:{}", b["margin"]));
        if n == 10 {
            let ok = popup(&app, "went").and_then(|id| frame_until(&app, &format!("popup:{id}"), lk, all_12));
            r.check("W-21", ok.is_ok(), format!("取词框里同样是 12 像素:{:?}", ok.err()));
            close_all(&app);
            let scale = app.state().ok().and_then(|st| st["window"]["scale"].as_f64()).unwrap_or(1.0);
            if let Some(img) = shot(&app, "w21-theme10.png") {
                // 在截图中部的一行上,从左往右找第一个白色像素:那是"纸"的左边缘
                let y = img.1 / 2;
                let start = img.0 / 5;
                let white = |x: u32| {
                    let p = pixel(&img, x, y);
                    near(&[p[0], p[1], p[2], 255], 0xFFFFFF, 8)
                };
                let edge = (start..img.0 * 3 / 4).find(|&x| white(x));
                match edge {
                    Some(x) if x > start + (6.0 * scale) as u32 => {
                        let outside = pixel(&img, x - (6.0 * scale) as u32, y);
                        let inside = pixel(&img, x + (20.0 * scale) as u32, y);
                        let ok = near(&[outside[0], outside[1], outside[2], 255], 0x1C1D21, 3) && near(&[inside[0], inside[1], inside[2], 255], 0xFFFFFF, 8);
                        r.check("W-21", ok, format!("主题 10:纸的左边缘在截图 x = {x};外 6 像素 {outside:?}(应为 #1C1D21),里 20 像素 {inside:?}(应为白色)"));
                    }
                    other => r.fail("W-21", format!("主题 10 的截图里没有找到纸的左边缘:{other:?}")),
                }
            }
        }
    }
    let _ = set_theme(&app, 9);
    let v = frame(&app, "main", lk).unwrap_or_default();
    r.check("W-21", v["margin"] == json!(["0px", "0px", "0px", "0px"]), format!("主题 09 外边距 0:{}", v["margin"]));
    let _ = set_theme(&app, 4);
    let _ = app.action("set_dict_invert", json!({"slot": l_slot, "on": true}));
    let _ = app.idle();
    let l = frame_until(&app, "main", lk, |v| v["margin"] == json!(["0px", "0px", "0px", "0px"]));
    let others = keys[1..].iter().all(|k| frame_until(&app, "main", *k, all_12).is_ok());
    r.check("W-21", l.is_ok() && others, "主题 04 下给 L 打开反色 → L 外边距 0,O、C 仍是 12");
    let _ = app.action("set_dict_invert", json!({"slot": l_slot, "on": false}));

    // ---------- W-22 样式变体 ----------
    let _ = lookup_all(&app, "hello");
    let expect: [(u8, &str); 5] = [(1, "left2"), (5, "left1"), (9, "tint"), (13, "left1"), (17, "block")];
    for (n, kind) in expect {
        let _ = set_theme(&app, n);
        let _ = app.action("set_view", json!({"view": "settings/appearance"}));
        std::thread::sleep(Duration::from_millis(300));
        let _ = shot(&app, &format!("w22-appearance-{n:02}.png"));
        let _ = app.action("set_view", json!({"view": "lookup"}));
        let _ = app.idle();
        match frame_until(&app, "main", BING, |v| !v["ex"].is_null()) {
            Ok(v) => {
                let ex = &v["ex"];
                // 颜色可能是 rgba(r, g, b, a) 或 color(srgb r g b / a)
                let alpha = |c: &str| c.rsplit([',', '/']).next().and_then(|a| a.trim().trim_end_matches(')').parse::<f64>().ok());
                let dpr = v["dpr"].as_f64().unwrap_or(1.0);
                // 边框宽度按设备像素取整:150% 缩放时 1px 量出来是 0.666667px
                let device = |w: &Value| w.as_str().and_then(|x| x.trim_end_matches("px").parse::<f64>().ok()).map(|x| (x * dpr).round());
                // 期望值同样按浏览器的规则:向下取整到设备像素,至少 1
                let one = Some(dpr.floor().max(1.0));
                let two = Some((2.0 * dpr).floor().max(1.0));
                let srgb = |c: &str, rgb: (u8, u8, u8)| {
                    if let Some(rest) = c.strip_prefix("color(srgb ") {
                        let n: Vec<f64> = rest.split(['/', ' ', ')']).filter_map(|x| x.parse().ok()).collect();
                        n.len() >= 3 && [(n[0], rgb.0), (n[1], rgb.1), (n[2], rgb.2)].iter().all(|(a, b)| ((a * 255.0) - *b as f64).abs() <= 1.0)
                    } else {
                        c.starts_with(&format!("rgba({}, {}, {}", rgb.0, rgb.1, rgb.2))
                    }
                };
                let bg = ex["bg"].as_str().unwrap_or("");
                let ok = match kind {
                    "left2" => device(&ex["lw"]) == two && ex["ls"] == "solid" && bg == "rgba(0, 0, 0, 0)",
                    "left1" => device(&ex["lw"]) == one && bg == "rgba(0, 0, 0, 0)",
                    "tint" => device(&ex["lw"]) == one && alpha(bg).is_some_and(|a| (a - 0.04).abs() <= 0.005) && ex["tl"] == "0px" && ex["tr"] == "6px",
                    _ => ex["lw"] == "0px" && alpha(bg).is_some_and(|a| (a - 0.1).abs() <= 0.005) && srgb(bg, (238, 111, 147)) && ex["tl"] == "10px",
                };
                r.check("W-22", ok, format!("主题 {n:02} 的例句块:{ex}"));
            }
            Err(e) => r.fail("W-22", format!("主题 {n:02}:{e}")),
        }
    }
    for (n, color, want) in [(13u8, 0xF05A1Au32, true), (17, 0xEE6F93, true), (9, 0x3B6CF6, false)] {
        let _ = set_theme(&app, n);
        std::thread::sleep(Duration::from_millis(300));
        if let Some(img) = shot(&app, &format!("w22-titlebar-{n:02}.png")) {
            let scale = app.state().ok().and_then(|s| s["window"]["scale"].as_f64()).unwrap_or(1.0);
            // 标题栏 36 逻辑像素;只取上面 30,免得碰到下面搜索框的焦点框(强调色)
            let h = (30.0 * scale) as u32;
            // 标题栏里后退、前进按钮之后、产品名左边的区域
            let region = (0, 0, (200.0 * scale) as u32, h);
            let cnt = count_color(&img, region, color, 8);
            r.check("W-22", if want { cnt >= 12 } else { cnt == 0 }, format!("主题 {n:02} 标题栏左侧与 #{color:06X} 相近的像素 {cnt}"));
        }
    }

    // ---------- W-23 字体 ----------
    for (n, family, check) in [(9u8, "Inter", "600 28px Inter"), (17, "Nunito", "800 34px Nunito")] {
        let _ = set_theme(&app, n);
        let _ = lookup_all(&app, "hello");
        let seq0 = app.get("/requests?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(1);
        let _ = seq0;
        let script = format!("return document.fonts.load('{check}').then ? document.fonts.check('{check}') : false;");
        let main_ok = wait_eval(&app, "main", &script, Duration::from_secs(5), |v| v == &json!(true)).is_ok();
        let frame_ok = wait_eval(&app, "main", &frame_script(BING, &format!("return d.fonts.check('{check}');")), Duration::from_secs(5), |v| v == &json!(true)).is_ok();
        r.check("W-23", main_ok && frame_ok, format!("主题 {n:02}:主窗口 {main_ok}、B 框架 {frame_ok} 的 document.fonts.check(\"{check}\")"));
        let s = app.state().unwrap_or_default();
        r.check("W-23", s["fonts"]["bundled"].as_array().is_some_and(|a| a.contains(&json!("Inter")) && a.contains(&json!("Nunito"))), format!("fonts.bundled = {}", s["fonts"]["bundled"]));
        r.check("W-23", s["theme"]["ui_font"] == family, format!("主题 {n:02} 的 ui_font = {}", s["theme"]["ui_font"]));
    }
    let reqs = app.get("/requests?since=0").ok().and_then(|v| v["entries"].as_array().cloned()).unwrap_or_default();
    let fonts: Vec<&Value> = reqs.iter().filter(|q| q["path"].as_str().is_some_and(|p| p.contains("/qy/fonts/"))).collect();
    r.check("W-23", !fonts.is_empty() && fonts.iter().all(|q| q["status"] == 200 && q["mime"].as_str().is_some_and(|m| m.starts_with("font/ttf"))), format!("/qy/fonts/ 的请求 {} 个,都是 200、font/ttf:{fonts:?}", fonts.len()));

    w24_w25(&mut r, &app, &t, &files0, &sentinel, &tokens, console0);
    finish(r, app, tmp, user_dirs, before_dicts, seq_before, None, "look");
}

// ================ stage8_perf:T 组 ================

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { f64::NAN } else { v[v.len() / 2] }
}

#[test]
#[ignore = "第 2 层:会启动程序窗口(性能用发布构建)"]
fn stage8_perf() {
    ui::require_dicts();
    let mut r = report("perf");
    let m = Mock::start();
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage8-perf");
    let app = launch(&tmp, &dicts, &m, DEV);
    let Ok(mcp) = mcp_of(&app) else {
        r.fail("T-01", "MCP 客户端连不上");
        let t = tmp.path().to_path_buf();
        let _ = app.quit(&t);
        return r.finish();
    };
    let lk = local_keys(&app.state().unwrap_or_default()).first().copied().unwrap_or(0);
    let l_id = style_ids(&app.state().unwrap_or_default()).first().map(|x| x.1.clone()).unwrap_or_default();
    let mut out = json!({});

    // T-01
    let mut v = Vec::new();
    for _ in 0..20 {
        let t0 = Instant::now();
        let _ = mcp.ok("get_theme", json!({}));
        v.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let t01 = median(v);
    r.check("T-01", t01 <= 5.0, format!("get_theme 往返中位数 {t01:.1} ms(阈值 ≤ 5 ms)"));
    out["T-01"] = json!(t01);

    // T-02
    let _ = lookup_all(&app, "went");
    let pid = popup(&app, "went").ok();
    let mut v = Vec::new();
    for i in 0..10 {
        let color = if i % 2 == 0 { "#FF6600" } else { "#0B7F75" };
        let t0 = Instant::now();
        let _ = mcp.ok("set_theme", json!({"changes": {"colors": {"accent": color}}}));
        let _ = wait_eval(&app, "main", SHELL_VARS, Duration::from_secs(5), |x| x["accent"] == color);
        let _ = app.post("/wait", json!({"until": "page_ready", "timeout_ms": 5000}));
        if let Some(id) = pid {
            let _ = wait_eval(&app, &format!("popup:{id}"), SHELL_VARS, Duration::from_secs(5), |x| x["accent"] == color);
            let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 5000}));
        }
        v.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let t02 = median(v);
    r.check("T-02", t02 <= 600.0, format!("改强调色到主窗口和取词框都加载完,中位数 {t02:.0} ms(阈值 ≤ 600 ms)"));
    out["T-02"] = json!(t02);
    close_all(&app);

    // T-03
    let mut v = Vec::new();
    for i in 0..10 {
        let bg = if i % 2 == 0 { "rgb(255, 238, 221)" } else { "rgb(221, 238, 255)" };
        let t0 = Instant::now();
        let _ = mcp.ok("set_dict_style", json!({"dict": l_id, "css": format!("body {{ background-color: {bg} !important; }}")}));
        let _ = frame_until(&app, "main", lk, |x| x["bg"] == bg);
        v.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let t03 = median(v);
    r.check("T-03", t03 <= 450.0, format!("改 L 的样式到主窗口加载完,中位数 {t03:.0} ms(阈值 ≤ 450 ms)"));
    out["T-03"] = json!(t03);

    // T-04
    let words = ["apple", "river", "stone", "cloud", "music", "paper", "light", "dream", "green", "table"];
    let mut v = Vec::new();
    for w in words {
        let t0 = Instant::now();
        let _ = mcp.ok("preview", json!({"word": w}));
        v.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let t04 = median(v);
    r.check("T-04", t04 <= 800.0, format!("预览中位数 {t04:.0} ms(阈值 ≤ 800 ms)"));
    out["T-04"] = json!(t04);

    // T-07
    let mem = |app: &App| app.state().ok().and_then(|s| s["memory"]["private_bytes"].as_u64()).unwrap_or(0);
    let m0 = mem(&app);
    for i in 0..100 {
        let color = if i % 2 == 0 { "#FF6600" } else { "#0B7F75" };
        let _ = mcp.ok("set_theme", json!({"changes": {"colors": {"accent": color}}}));
        let _ = wait_eval(&app, "main", SHELL_VARS, Duration::from_secs(5), |x| x["accent"] == color);
        let _ = app.post("/wait", json!({"until": "page_ready", "timeout_ms": 5000}));
    }
    let m1 = mem(&app);
    let grow = (m1 as f64 - m0 as f64) / 1048576.0;
    r.check("T-07", grow <= 40.0, format!("连续 set_theme 100 次,主进程专用字节 {:.1} → {:.1} MB,增长 {grow:.1} MB(阈值 ≤ 40 MB)", m0 as f64 / 1048576.0, m1 as f64 / 1048576.0));
    out["T-07"] = json!(grow);

    // T-06 的 exe 大小
    let size = fs::metadata(ui::exe()).map(|m| m.len()).unwrap_or(0);
    let fonts_mb = render::fonts::ALL.iter().map(|f| f.data.len()).sum::<usize>() as f64 / 1048576.0;
    r.check("T-06", fonts_mb <= 1.5, format!("qingyu.exe {:.2} MB,其中打包字体 {fonts_mb:.2} MB(阈值 ≤ 1.5 MB;冷启动见第 4 阶段 stage4_perf)", size as f64 / 1048576.0));
    out["exe_bytes"] = json!(size);
    save("perf.json", &pretty(&out));
    let t = tmp.path().to_path_buf();
    r.ok("退出", app.quit(&t));
    r.finish();
}
