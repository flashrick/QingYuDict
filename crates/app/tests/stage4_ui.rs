//! 第 4 阶段第 2 层检查(架构文档 7.5.8):启动程序,通过调试接口检查主窗口(W-01 ~ W-18、A-04)。
//!
//! 会弹出程序窗口,平时的 `cargo test` 里显示为 ignored。验收时单独运行:
//!
//! ```text
//! cargo test -p app --test stage4_ui -- --ignored --test-threads=1
//! ```
//!
//! 报告、状态快照、截图写到 `target/qy-itest/stage4/`。

mod ui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use ui::{App, Report, Tmp, UserDirs, save, system};


const FRAMES_SETTLED: &str = include_str!("ui/js/frames_settled.js");
const FRAMES: &str = include_str!("ui/js/frames.js");
const STYLES: &str = include_str!("ui/js/styles.js");
const READ_VARS: &str = include_str!("ui/js/read_vars.js");
const CLICK_LINK: &str = include_str!("ui/js/click_link.js");
const DBLCLICK: &str = include_str!("ui/js/dblclick.js");
const EXTERNAL: &str = include_str!("ui/js/external.js");

/// 朗文专用的类名(词头):用来检查 `LM5style.css` 是否生效
const LDOCE_CLASS: &str = "HWD";
/// 带图片的朗文词条(W-05)
const IMAGE_WORD: &str = "apple";
/// W-12 用的外部地址(不会真的打开)
const EXTERNAL_URL: &str = "https://example.com/qy-w12";

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

fn js_str(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

fn short(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if t.len() < s.len() { format!("{t}…") } else { t }
}

/// 每步之后读一次控制台:外壳和内置脚本的报错算不通过(W-15),词典自带脚本的单独列出
#[derive(Default)]
struct Console {
    since: u64,
    bad: Vec<String>,
    dict: Vec<String>,
}

impl Console {
    fn step(&mut self, app: &App, r: &mut Report, step: &str) {
        let Some(c) = r.ok("W-15", app.get(&format!("/console?since={}", self.since))) else { return };
        self.since = c["next"].as_u64().unwrap_or(self.since);
        for e in c["entries"].as_array().into_iter().flatten() {
            let line = format!(
                "[{step}] {} {}: {}({}:{})",
                e["category"].as_str().unwrap_or("?"),
                e["kind"].as_str().unwrap_or("?"),
                short(e["message"].as_str().unwrap_or("").lines().next().unwrap_or(""), 160),
                e["source"].as_str().unwrap_or(""),
                e["line"]
            );
            match e["category"].as_str() {
                Some("builtin" | "shell") => self.bad.push(line),
                _ => self.dict.push(line),
            }
        }
    }
}

// ---------------- 图片 ----------------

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

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut wr = e.write_header().expect("PNG 头");
    wr.write_image_data(rgba).expect("PNG 数据");
    wr.finish().expect("PNG 结束");
    out
}

/// 某个区域里不同颜色的个数
fn colors(w: u32, rgba: &[u8], x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut set = HashSet::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            set.insert(u32::from_le_bytes([rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]));
        }
    }
    set.len()
}

// ---------------- 其他 ----------------

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 主题的样式变量(名字, 值),值里的空白压成一个空格
fn theme_vars(n: u8) -> Vec<(String, String)> {
    let css = render::Theme::preset(n).expect("预设主题").css();
    let raw: Vec<(String, String)> = css
        .lines()
        .filter_map(|l| l.trim().strip_prefix("--").and_then(|l| l.split_once(':')))
        .map(|(k, v)| (format!("--{k}"), squash(v.trim().trim_end_matches(';'))))
        .collect();
    // 页面读出的计算值里,引用别的变量的 var(--x) 已被替换(第 8 阶段的例句块变量就是这样写的)
    raw.iter()
        .map(|(k, v)| {
            let mut v = v.clone();
            for (name, value) in &raw {
                v = v.replace(&format!("var({name})"), value);
            }
            (k.clone(), v)
        })
        .collect()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn read_vars(app: &App, names: &[String]) -> Result<Vec<(String, String)>, String> {
    let v = app.eval(&READ_VARS.replace("__NAMES__", &json!(names).to_string()))?;
    Ok(names.iter().map(|n| (n.clone(), squash(v[n].as_str().unwrap_or("")))).collect())
}

fn same_path(json_path: &Value, root: &Path) -> bool {
    json_path.as_str().is_some_and(|p| p.to_lowercase().starts_with(&root.to_string_lossy().to_lowercase()))
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// 可执行文件旁 WebView2 的默认数据目录
fn exe_side_webview() -> PathBuf {
    PathBuf::from(format!("{}.WebView2", ui::exe().display()))
}

// ================ 测试模式:W-01 ~ W-16、W-18 ================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage4_test_mode() {
    let user = UserDirs::before();
    let mut r = Report::new("test-mode");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage4-test");
    let t = tmp.path();
    let lib = ui::prebuild(&dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), &dicts, "developer_mode = true\ndebug_api = true\n");
    let side = exe_side_webview();
    let side_before = (side.exists(), mtime(&side));

    let app = App::launch(t);
    let pid = app.proc.pid;
    checks(&app, &mut r, &lib, &dicts, t, pid);
    let closed = app.quit(t);
    r.ok("关闭", closed);

    // W-18:结束后各类数据都在测试目录里
    for (what, p) in [
        ("设置", t.join("config").join("settings.toml")),
        ("索引", t.join("cache").join("index")),
        ("WebView2 数据", t.join("cache").join("webview").join("EBWebView")),
    ] {
        r.check("W-18", p.exists(), format!("{what}在测试目录里:{}", p.display()));
    }
    r.check(
        "W-18",
        (side.exists(), mtime(&side)) == side_before,
        format!("可执行文件旁的 {} 没有新出现或改动(原来{}存在)", side.display(), if side_before.0 { "" } else { "不" }),
    );
    drop(tmp);
    user.after(&mut r);
    r.finish();
}

fn checks(app: &App, r: &mut Report, lib: &[Arc<dict_core::LocalDict>], dicts: &[PathBuf], t: &Path, pid: u32) {
    let mut con = Console::default();
    r.ok("启动", app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000})));
    r.ok("启动", app.idle());

    // ---------- W-01 启动 ----------
    let mut keys: Vec<u64> = Vec::new();
    if let Some(s) = r.ok("W-01", app.state()) {
        save("state-start.json", &pretty(&s));
        let locals: Vec<&Value> =
            s["dicts"].as_array().into_iter().flatten().filter(|d| d["kind"] == "local").collect();
        r.check("W-01", locals.len() == 3, format!("本地词典 {} 本", locals.len()));
        for (d, expect) in locals.iter().zip(dicts) {
            let path_ok = d["path"].as_str().map(PathBuf::from).as_deref() == Some(expect.as_path());
            r.check(
                "W-01",
                d["state"] == "ready" && path_ok,
                format!("{} 号 {}:{}", d["key"], d["name"].as_str().unwrap_or(""), d["state"]),
            );
            keys.push(d["key"].as_u64().unwrap_or(u64::MAX));
        }
        r.check("W-01", s["current"]["query"] == 0, format!("当前页面编号 {}", s["current"]["query"]));
        // W-18:测试模式的数据目录
        for k in ["config", "cache", "index", "webview"] {
            r.check("W-18", same_path(&s["data_dirs"][k], t), format!("data_dirs.{k} = {}", s["data_dirs"][k]));
        }
        r.check("W-18", s["test_mode"] == true, "状态里 test_mode 为真");
    }
    if let Some(v) = r.ok("W-01", app.eval("return [location.pathname, document.body.innerText]")) {
        r.check("W-01", v[0] == "/page/0", format!("外壳地址 {}", v[0]));
        r.check("W-01", v[1].as_str().is_some_and(|s| s.contains("输入单词开始查询")), "提示页显示\"输入单词开始查询\"");
    }
    con.step(app, r, "W-01");
    if keys.len() != 3 {
        r.fail("W-01", "词典不是 3 本,后面的检查无法进行");
        return;
    }
    let (ldoce, oxford) = (keys[0], keys[1]);

    // ---------- W-02 候选词 ----------
    r.ok("W-02", app.action("set_text", json!({"text": "appl"})));
    r.ok("W-02", app.idle());
    let expected = dict_core::Library::new(lib.to_vec()).suggest("appl", 30);
    if let Some(s) = r.ok("W-02", app.state()) {
        let got: Vec<String> = s["candidates"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(30)
            .map(|v| v.as_str().unwrap_or("").to_string())
            .collect();
        r.check("W-02", !got.is_empty(), format!("候选词 {} 个", s["candidates"]["count"]));
        r.check("W-02", got == expected, format!("前 30 条与 Library::suggest(\"appl\", 30) 相同(前 5 条 {:?})", &got[..got.len().min(5)]));
    }
    con.step(app, r, "W-02");

    // ---------- W-03 查词 ----------
    let went = r.ok("W-03", app.lookup("went"));
    r.ok("W-03", app.post("/wait", json!({"until": "js", "script": FRAMES_SETTLED, "timeout_ms": 20000})));
    if let Some(v) = r.ok("W-03", app.eval(FRAMES)) {
        let list = v.as_array().cloned().unwrap_or_default();
        let order: Vec<u64> = list.iter().filter_map(|f| f["dict"].as_u64()).collect();
        r.check("W-03", order == keys, format!("框架顺序 {order:?},词典顺序 {keys:?}"));
        for f in &list {
            let (h, client, scroll) =
                (f["height"].as_f64().unwrap_or(0.), f["client"].as_f64().unwrap_or(0.), f["scroll"].as_f64().unwrap_or(0.));
            r.check(
                "W-03",
                f["frame"] == true && f["text"].as_u64().unwrap_or(0) > 0,
                format!("{} 号框架有内容({} 个字符)", f["dict"], f["text"]),
            );
            r.check(
                "W-03",
                (h - scroll).abs() <= 2. && scroll <= client + 2.,
                format!("{} 号框架高 {h:.0},内容高 {scroll:.0},可视高 {client:.0}", f["dict"]),
            );
        }
    }
    con.step(app, r, "W-03");

    // ---------- W-04 资源、W-06 样式隔离 ----------
    let script =
        STYLES.replace("__LDOCE__", &ldoce.to_string()).replace("__OTHER__", &oxford.to_string()).replace("__CLASS__", LDOCE_CLASS);
    if let Some(v) = r.ok("W-04", app.eval(&script)) {
        save("w04-w06-styles.json", &pretty(&v));
        let ld = v["frames"][ldoce.to_string()].as_array().cloned().unwrap_or_default();
        let lm5 = ld.iter().filter(|s| s["href"].as_str().is_some_and(|h| h.ends_with("/LM5style.css"))).collect::<Vec<_>>();
        let rules = lm5.iter().filter_map(|s| s["rules"].as_i64()).max().unwrap_or(-1);
        r.check("W-04", rules > 0, format!("朗文框架里 LM5style.css 的规则数 {rules}"));
        r.check("W-04", v["found"] == true, format!("朗文框架里有 .{LDOCE_CLASS} 元素"));
        let differs = v["styled"].is_object() && v["styled"] != v["control"];
        r.check(
            "W-04",
            differs,
            format!(".{LDOCE_CLASS} 的计算样式与牛津框架里的同名元素不同:朗文 {},对照 {}", v["styled"], v["control"]),
        );

        // W-06:每个框架只有自己词典的资源样式
        for (k, sheets) in v["frames"].as_object().into_iter().flatten() {
            let res: Vec<&str> = sheets
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["href"].as_str())
                .filter(|h| h.starts_with("/res/"))
                .collect();
            let foreign: Vec<&&str> = res.iter().filter(|h| !h.starts_with(&format!("/res/{k}/"))).collect();
            r.check("W-06", foreign.is_empty(), format!("{k} 号框架的资源样式表 {} 个,来自别的词典的 {foreign:?}", res.len()));
        }
        let ld_res = ld.iter().filter(|s| s["href"].as_str().is_some_and(|h| h.starts_with(&format!("/res/{ldoce}/")))).count();
        r.check("W-06", ld_res > 0, format!("朗文的资源样式表只在朗文框架里({ld_res} 个)"));
        let shell_res: Vec<&Value> =
            v["shell"].as_array().into_iter().flatten().filter(|s| s["href"].as_str().is_some_and(|h| h.starts_with("/res/"))).collect();
        r.check("W-06", shell_res.is_empty(), "外壳页面没有词典的样式表");
        r.check("W-06", v["accent"].as_str().is_some_and(|s| !s.is_empty()), format!("外壳的主题变量 --accent = {}", v["accent"]));
    }
    con.step(app, r, "W-04/W-06");

    // ---------- W-09 词形还原提示 ----------
    let hints = "return Array.prototype.map.call(document.querySelectorAll('section.qy-dict'), function (s) { \
                 var h = s.querySelector(':scope > .qy-hint'); return { dict: +s.dataset.dict, hint: h ? h.innerText : null }; });";
    if let Some(v) = r.ok("W-09", app.eval(hints)) {
        for s in v.as_array().into_iter().flatten() {
            let k = s["dict"].as_u64().unwrap_or(u64::MAX);
            let hint = s["hint"].as_str();
            r.note("W-09", format!("{k} 号:{}", hint.unwrap_or("没有提示")));
            if k == oxford {
                r.check("W-09", hint.is_some_and(|h| h.contains("went") && h.contains("go")), "牛津那一段显示\"went 是 go 的变形\"");
            } else if k == ldoce {
                r.check("W-09", hint.is_none(), "朗文(直接查到)那一段没有提示");
            }
        }
    }
    con.step(app, r, "W-09");

    // ---------- W-13 发音 ----------
    let mark = app.get("/requests?since=0").ok().and_then(|v| v["next"].as_u64()).unwrap_or(0);
    let script = CLICK_LINK
        .replace("__DICT__", &ldoce.to_string())
        .replace("__PATTERN__", &js_str("^sound://(.+)$"))
        .replace("__SKIP__", "[]");
    if let Some(v) = r.ok("W-13", app.eval(&script)) {
        if let Some(target) = v["target"].as_str() {
            let target = target.trim_start_matches(['/', '\\']).replace('\\', "/").to_lowercase();
            r.note("W-13", format!("点击了 {}", v["href"]));
            let mut hit = None;
            system::wait_for(Duration::from_secs(5), || {
                if let Ok(q) = app.get(&format!("/requests?since={mark}")) {
                    hit = q["entries"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|e| e["path"].as_str().is_some_and(|p| percent_decode(p).to_lowercase().ends_with(&target)))
                        .cloned();
                }
                hit.is_some()
            });
            match hit {
                Some(e) => r.check(
                    "W-13",
                    e["status"] == 200 && e["mime"].as_str().is_some_and(|m| m.starts_with("audio/")),
                    format!("请求 {} 回复 {} {},{} 字节", e["path"], e["status"], e["mime"], e["bytes"]),
                ),
                None => r.fail("W-13", format!("5 秒内没有对 {target} 的请求")),
            }
        } else {
            r.fail("W-13", "朗文框架里没有 sound:// 链接");
        }
    }
    con.step(app, r, "W-13");

    // ---------- W-12 外部链接 ----------
    r.ok("W-12", app.post("/options", json!({"open_external": false})));
    let script = EXTERNAL.replace("__DICT__", &ldoce.to_string()).replace("__URL__", &js_str(EXTERNAL_URL));
    r.note("W-12", "抽查的朗文、牛津、21 世纪词条里没有 http 链接,所以在朗文框架里临时放一个链接再点击");
    if let Some(before) = r.ok("W-12", app.eval(&script)) {
        std::thread::sleep(Duration::from_millis(400));
        let after_script = format!(
            "var f = document.querySelector('section.qy-dict[data-dict=\"{ldoce}\"] iframe'); \
             return [location.href, f.contentWindow.location.href];"
        );
        if let Some(after) = r.ok("W-12", app.eval(&after_script)) {
            r.check("W-12", before == after, format!("外壳和框架的地址没变:{after}"));
        }
        if let Some(s) = r.ok("W-12", app.state()) {
            let links = &s["external_links"];
            r.check(
                "W-12",
                links.as_array().is_some_and(|l| l.iter().any(|u| u == EXTERNAL_URL)),
                format!("external_links 里有 {EXTERNAL_URL}:{links}"),
            );
            r.check("W-12", s["options"]["open_external"] == false, "测试时只记录,不打开浏览器");
        }
    }
    con.step(app, r, "W-12");

    // ---------- W-07 词条跳转 ----------
    let hist = |s: &Value| s["history"]["items"].as_array().map_or(0, Vec::len);
    let before = r.ok("W-07", app.state());
    let script = CLICK_LINK
        .replace("__DICT__", &ldoce.to_string())
        .replace("__PATTERN__", &js_str("^(?:entry|bword)://([^#].*)$"))
        .replace("__SKIP__", "[\"went\"]");
    if let (Some(before), Some(v)) = (before, r.ok("W-07", app.eval(&script))) {
        if let Some(target) = v["target"].as_str().map(str::to_string) {
            r.note("W-07", format!("点击了 {}", v["href"]));
            let t2 = target.clone();
            if let Some(s) = r.ok("W-07", app.wait_state(Duration::from_secs(5), move |s| s["current"]["word"] == t2.as_str())) {
                r.check("W-07", true, format!("当前词变成 {target}"));
                r.check("W-07", hist(&s) == hist(&before) + 1, format!("历史记录 {} → {} 条", hist(&before), hist(&s)));
            }
            r.ok("W-07", app.idle());
            r.ok("W-07", app.action("back", json!({})));
            if r.ok("W-07", app.wait_state(Duration::from_secs(5), |s| s["current"]["word"] == "went")).is_some() {
                r.check("W-07", true, "后退回到 went");
            }
            r.ok("W-07", app.idle());
        } else {
            r.fail("W-07", "朗文框架里没有词条跳转链接");
        }
    }
    con.step(app, r, "W-07");

    // ---------- W-08 双击取词 ----------
    r.ok("W-08", app.post("/wait", json!({"until": "js", "script": FRAMES_SETTLED, "timeout_ms": 20000})));
    let script = DBLCLICK.replace("__DICT__", &ldoce.to_string()).replace("__SKIP__", "[\"went\"]");
    if let Some(v) = r.ok("W-08", app.eval(&script)) {
        if let Some(word) = v.as_str().map(str::to_string) {
            let w2 = word.to_lowercase();
            let got = app.wait_state(Duration::from_secs(5), move |s| {
                s["current"]["word"].as_str().is_some_and(|c| c.to_lowercase() == w2)
            });
            r.check("W-08", got.is_ok(), format!("脚本选中 {word} 并派发双击后,当前词变成 {word}"));
            r.ok("W-08", app.idle());
        } else {
            r.fail("W-08", "朗文框架里找不到可选的单词");
        }
    }
    con.step(app, r, "W-08");

    // ---------- W-05 图片 ----------
    r.ok("W-05", app.lookup(IMAGE_WORD));
    let script = format!(
        "var s = document.querySelector('section.qy-dict[data-dict=\"{ldoce}\"] iframe'); \
         var d = s && s.contentDocument; if (!d) return null; \
         return Array.prototype.map.call(d.images, function (i) {{ var src = i.getAttribute('src') || ''; \
         return {{ src: src.slice(0, 40), complete: i.complete, natural: i.naturalWidth }}; }});"
    );
    r.ok("W-05", app.post("/wait", json!({"until": "js", "script": FRAMES_SETTLED, "timeout_ms": 20000})));
    if let Some(v) = r.ok("W-05", app.eval(&script)) {
        let imgs = v.as_array().cloned().unwrap_or_default();
        r.check("W-05", !imgs.is_empty(), format!("朗文的 {IMAGE_WORD} 词条里有 {} 张图片", imgs.len()));
        for i in &imgs {
            r.check("W-05", i["natural"].as_u64().unwrap_or(0) > 0, format!("图片 {}… 自然宽度 {}", i["src"].as_str().unwrap_or(""), i["natural"]));
        }
    }
    con.step(app, r, "W-05");

    // ---------- W-10 查不到 ----------
    r.ok("W-10", app.lookup("recieve"));
    let click = "var a = document.querySelector('[data-word=\"receive\"]'); \
                 var all = Array.prototype.map.call(document.querySelectorAll('[data-word]'), function (e) { return e.dataset.word; }); \
                 if (a) a.click(); return { found: !!a, words: all };";
    if let Some(v) = r.ok("W-10", app.eval(click)) {
        r.check("W-10", v["found"] == true, format!("拼写建议 {}", v["words"]));
        if v["found"] == true {
            match app.wait_state(Duration::from_secs(5), |s| s["current"]["word"] == "receive") {
                Ok(_) => {
                    r.ok("W-10", app.idle());
                    if let Some(s) = r.ok("W-10", app.state()) {
                        let tabs = s["current"]["tabs"].as_array().map_or(0, Vec::len);
                        r.check("W-10", tabs > 0, format!("点击后当前词是 receive,显示 {tabs} 本词典的词条"));
                    }
                }
                Err(e) => r.fail("W-10", format!("点击 receive 后当前词没有变:{e}")),
            }
        }
    }
    con.step(app, r, "W-10");

    // ---------- W-11 历史 ----------
    for w in ["apple", "banana", "cherry"] {
        r.ok("W-11", app.lookup(w));
    }
    let shot_title = |r: &mut Report, name: &str| {
        let Some((png, w, h)) = r.ok("W-11", app.screenshot("main")) else { return };
        let s = app.state().ok();
        let scale = s.as_ref().and_then(|s| s["window"]["scale"].as_f64()).unwrap_or(1.);
        let bar = ((48. * scale) as u32).min(h);
        if let Some((_, _, rgba)) = decode_png(&png) {
            save(&format!("w11-{name}.png"), &encode_png(w, bar, &rgba[..(w * bar * 4) as usize]));
        }
    };
    if let Some(s) = r.ok("W-11", app.state()) {
        r.check(
            "W-11",
            s["current"]["word"] == "cherry" && s["history"]["can_back"] == true && s["history"]["can_forward"] == false,
            format!("查完 3 个词:当前 {},可后退 {},可前进 {}", s["current"]["word"], s["history"]["can_back"], s["history"]["can_forward"]),
        );
    }
    shot_title(r, "0-cherry");
    for (i, (action, word, back, fwd)) in
        [("back", "banana", true, true), ("back", "apple", true, true), ("forward", "banana", true, true)].iter().enumerate()
    {
        r.ok("W-11", app.action(action, json!({})));
        let w = word.to_string();
        if let Some(s) = r.ok("W-11", app.wait_state(Duration::from_secs(5), move |s| s["current"]["word"] == w.as_str())) {
            r.ok("W-11", app.idle());
            let h = &s["history"];
            r.check(
                "W-11",
                h["can_back"] == *back && h["can_forward"] == *fwd,
                format!("{action} → {word}:可后退 {},可前进 {}(历史位置 {})", h["can_back"], h["can_forward"], h["index"]),
            );
        }
        shot_title(r, &format!("{}-{action}-{word}", i + 1));
    }
    r.note("W-11", "按钮状态读的是绘制标题栏按钮时用的同一个函数(Nav::can_go);标题栏截图 w11-*.png 作为旁证");
    con.step(app, r, "W-11");

    // ---------- W-14 主题 ----------
    let names: Vec<String> = theme_vars(9).into_iter().map(|(k, _)| k).collect();
    if let Some(now) = r.ok("W-14", read_vars(app, &names)) {
        r.check("W-14", now == theme_vars(9), "换主题前,外壳的变量与 9 号主题一致");
    }
    r.ok("W-14", app.action("set_theme", json!({"preset": 11})));
    if r.ok("W-14", app.wait_state(Duration::from_secs(5), |s| s["theme"]["number"] == 11)).is_some() {
        r.ok("W-14", app.idle());
        if let Some(now) = r.ok("W-14", read_vars(app, &names)) {
            let expect = theme_vars(11);
            let wrong: Vec<String> = now
                .iter()
                .zip(&expect)
                .filter(|(a, b)| a != b)
                .map(|(a, b)| format!("{}: 页面 {} / 应为 {}", a.0, a.1, b.1))
                .collect();
            r.check("W-14", wrong.is_empty(), format!("换成 11 号后 {} 个变量与 Theme::preset(11) 一致 {wrong:?}", expect.len()));
            r.check("W-14", now != theme_vars(9), "变量确实变了");
        }
    }
    if let Some(s) = r.ok("W-14", app.state()) {
        r.check("W-14", s["pid"] == pid, format!("进程号没变({pid})"));
    }
    con.step(app, r, "W-14");

    // ---------- W-16 状态与截图 ----------
    if let Some(s) = r.ok("W-16", app.state()) {
        save("state-final.json", &pretty(&s));
        for p in [
            "/window/outer/width",
            "/window/content/width",
            "/window/scale",
            "/search/text",
            "/candidates/items",
            "/current/word",
            "/history/index",
            "/dicts/0/state",
            "/timings",
            "/memory",
        ] {
            r.check("W-16", s.pointer(p).is_some_and(|v| !v.is_null()), format!("状态里有 {p}"));
        }
        let (ow, oh) = (s["window"]["outer"]["width"].as_u64().unwrap_or(0), s["window"]["outer"]["height"].as_u64().unwrap_or(0));
        let scale = s["window"]["scale"].as_f64().unwrap_or(1.);
        let (cw, ch) = (s["window"]["content"]["width"].as_f64().unwrap_or(0.), s["window"]["content"]["height"].as_f64().unwrap_or(0.));
        if let Some((png, w, h)) = r.ok("W-16", app.screenshot("main")) {
            save("w16-main.png", &png);
            r.check("W-16", (u64::from(w), u64::from(h)) == (ow, oh), format!("截图 {w}×{h},window.outer {ow}×{oh}"));
            if let Some((_, _, rgba)) = decode_png(&png) {
                let all = colors(w, &rgba, 0, 0, w, h);
                r.check("W-16", all > 16, format!("整张截图 {all} 种颜色"));
                // 词条区:侧栏(约 240 + 边距)右边、词典标签下面,去掉看不见的缩放边框
                let border = ((f64::from(w) - cw * scale) / 2.).max(0.);
                let x0 = (border + 300. * scale) as u32;
                let x1 = ((border + cw * scale - 30. * scale) as u32).min(w);
                let y0 = (140. * scale) as u32;
                let y1 = ((ch * scale - 30. * scale) as u32).min(h);
                if x0 < x1 && y0 < y1 {
                    let region = colors(w, &rgba, x0, y0, x1, y1);
                    r.check("W-16", region > 1, format!("词条区({x0},{y0})-({x1},{y1})有 {region} 种颜色"));
                } else {
                    r.fail("W-16", "算不出词条区的位置");
                }
            } else {
                r.fail("W-16", "截图不是 8 位 RGBA 的 PNG");
            }
        }
        r.note("W-16", "window.outer 含看不见的缩放边框(150% 时左、右、下各 11 像素,截图里是黑色),所以颜色检查只看词条区");
    }
    con.step(app, r, "W-16");

    // ---------- W-04 资源请求 ----------
    if let Some(q) = r.ok("W-04", app.get("/requests?since=0")) {
        let entries = q["entries"].as_array().cloned().unwrap_or_default();
        save("requests.json", &pretty(&q));
        let res: Vec<&Value> = entries.iter().filter(|e| e["path"].as_str().is_some_and(|p| p.starts_with("/res/"))).collect();
        let mut missing: Vec<String> = res
            .iter()
            .filter(|e| e["status"] != 200)
            .filter_map(|e| e["path"].as_str().map(str::to_string))
            .collect();
        missing.sort();
        missing.dedup();
        r.note(
            "W-04",
            format!("/res/ 请求 {} 个,其中非 200 的 {} 个(去重后 {} 个)", res.len(), res.iter().filter(|e| e["status"] != 200).count(), missing.len()),
        );
        for p in &missing {
            // /res/<词典>/<路径>:到 MDD 里核对确实没有
            let mut parts = p["/res/".len()..].splitn(2, '/');
            let key = parts.next().and_then(|k| k.parse::<u64>().ok());
            let rest = percent_decode(parts.next().unwrap_or(""));
            let pos = key.and_then(|k| keys.iter().position(|x| *x == k));
            match pos.map(|i| lib[i].resource(&rest)) {
                Some(Ok(None)) => r.note("W-04", format!("例外(MDD 里没有):{p}")),
                Some(Ok(Some(_))) => r.fail("W-04", format!("{p} 在 MDD 里有,却没有返回 200")),
                Some(Err(e)) => r.fail("W-04", format!("{p}:读 MDD 出错 {e}")),
                None => r.fail("W-04", format!("{p}:不认识的词典编号")),
            }
        }
    }

    // ---------- W-15 控制台 ----------
    r.check("W-15", con.bad.is_empty(), format!("外壳和内置脚本的报错 {} 条", con.bad.len()));
    for b in &con.bad {
        r.note("W-15", format!("✗ {b}"));
    }
    r.note("W-15", format!("词典自带脚本的报错 {} 条(不算不通过)", con.dict.len()));
    for d in con.dict.iter().take(30) {
        r.note("W-15", d.clone());
    }
    if let Some(went) = went {
        r.note("W-03", format!("went 的查询编号 {went}"));
    }
}

// ================ 正常模式:W-17、W-18 ================

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage4_normal_mode() {
    let user = UserDirs::before();
    let mut r = Report::new("normal-mode");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage4-normal");
    let t = tmp.path();
    let (appdata, local) = (t.join("APPDATA"), t.join("LOCALAPPDATA"));
    let data = local.join("QingYuDict");
    ui::prebuild(&dicts, &data.join("index"));
    ui::write_settings(&appdata.join("QingYuDict").join("settings.toml"), &dicts, "developer_mode = false\n");

    // 不设 QINGYU_DATA_DIR,走正常模式的代码;APPDATA、LOCALAPPDATA 指到测试目录,不碰用户的目录
    let mut proc = ui::spawn(&[("APPDATA", &appdata), ("LOCALAPPDATA", &local)], &t.join("app.log"));
    std::thread::sleep(Duration::from_secs(8));
    r.check("W-17", !proc.exited(), "程序启动 8 秒后仍在运行");

    let tree = system::tree(proc.pid);
    let webviews: Vec<&system::Proc> = tree.iter().filter(|p| p.name.eq_ignore_ascii_case("msedgewebview2.exe")).collect();
    r.check("W-17", !webviews.is_empty(), format!("进程树里有 {} 个进程,其中 WebView2 进程 {} 个", tree.len(), webviews.len()));
    let pids: HashSet<u32> = tree.iter().map(|p| p.pid).collect();
    let listening: Vec<String> = system::listening()
        .into_iter()
        .filter(|(pid, _, _)| pids.contains(pid))
        .map(|(pid, addr, port)| format!("{pid} {addr}:{port}"))
        .collect();
    r.check("W-17", listening.is_empty(), format!("qingyu.exe 及其子进程监听的端口:{listening:?}"));
    let debug_args: Vec<u32> = webviews.iter().filter(|p| p.cmdline.contains("--remote-debugging-port")).map(|p| p.pid).collect();
    r.check("W-17", debug_args.is_empty(), format!("WebView2 的命令行里没有 --remote-debugging-port(有的进程 {debug_args:?})"));
    let endpoint = data.join("debug-endpoint.json");
    r.check("W-17", !endpoint.exists(), format!("没有生成 {}", endpoint.display()));

    let wv = data.join("webview").join("EBWebView");
    r.check("W-18", wv.exists(), format!("正常模式的 WebView2 数据目录在 %LOCALAPPDATA%\\QingYuDict\\webview:{}", wv.display()));
    let wrong: Vec<String> = webviews
        .iter()
        .filter(|p| !p.cmdline.to_lowercase().contains(&data.to_string_lossy().to_lowercase()))
        .map(|p| p.pid.to_string())
        .collect();
    r.check("W-18", wrong.is_empty(), format!("WebView2 进程的命令行都指向这个数据目录(不是的 {wrong:?})"));

    // 正常模式没有调试接口。结束进程会在托盘里留下一个要鼠标划过才消失的图标,所以用托盘的"退出"收尾
    let key = platform::instance::instance_key(&appdata.join("QingYuDict"));
    if let Some(tray) = platform::instance::find_tray(&key, Duration::from_secs(5)) {
        platform::probe::post(tray, 0x0111 /* WM_COMMAND */, 3 /* 退出 */, 0);
        proc.wait_exit(Duration::from_secs(10));
    }
    proc.kill();
    let needle = t.to_string_lossy().to_string();
    system::wait_for(Duration::from_secs(10), || system::webviews_with(&needle).is_empty());
    drop(tmp);
    user.after(&mut r);
    r.finish();
}

// ================ 性能:T-03 ~ T-07 ================
//
// 要在发布构建上测才有意义:
//   cargo test --release -p app --test stage4_ui -- --ignored --test-threads=1 stage4_perf
// 调试构建上只记录数字,不按阈值判定。

/// (编号, 说明, 阈值, 单位)
const PERF: &[(&str, &str, f64, &str)] = &[
    ("T-03", "3 本词典,查询到 3 个框架都加载完(went,10 次的中位数)", 500., "ms"),
    ("T-04", "5 本词典,同上", 800., "ms"),
    ("T-05", "搜索框内容变化到候选词列表更新(10 次的中位数)", 5., "ms"),
    ("T-06", "冷启动到 3 本词典可用、提示页显示(索引已存在)", 2000., "ms"),
    ("T-07", "连续查 20 个词后主进程的专用字节数", 400., "MB"),
];

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2. })
}

fn judge(r: &mut Report, id: &str, value: Option<f64>, extra: String) {
    let (_, what, limit, unit) = PERF.iter().find(|p| p.0 == id).copied().expect("性能项");
    let Some(v) = value else {
        r.fail(id, format!("{what}:没有测到"));
        return;
    };
    let text = format!("{what}:{v:.1} {unit}(阈值 {limit} {unit}){extra}");
    if cfg!(debug_assertions) {
        r.note(id, format!("{text}。调试构建,只记录不判定"));
    } else {
        r.check(id, v <= limit, text);
    }
}

/// 启动一次:索引先建好,等词典可用、空闲
fn launch_with(files: &[PathBuf], tag: &str) -> (Tmp, App) {
    let tmp = Tmp::new(tag);
    ui::prebuild(files, &tmp.path().join("cache").join("index"));
    ui::write_settings(&tmp.path().join("config").join("settings.toml"), files, "developer_mode = true\ndebug_api = true\n");
    let app = App::launch(tmp.path());
    app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000})).expect("等词典可用");
    app.idle().expect("等空闲");
    (tmp, app)
}

/// 预热查一次,再连续查 `n` 次,返回每次从发起到页面 `ready` 的毫秒数
fn repeat_lookup(app: &App, word: &str, n: usize) -> Result<(Vec<f64>, Vec<f64>), String> {
    app.lookup(word)?;
    let mut ids = Vec::new();
    for _ in 0..n {
        // 中间查一次别的词,让每次都是一次新的查询
        app.lookup("go")?;
        ids.push(app.lookup(word)?);
    }
    let s = app.state()?;
    let mut ready = Vec::new();
    let mut result = Vec::new();
    for q in s["timings"]["queries"].as_array().into_iter().flatten() {
        if q["query"].as_u64().is_some_and(|id| ids.contains(&id)) {
            let start = q["started_ms"].as_f64().unwrap_or(f64::NAN);
            if let Some(t) = q["ready_ms"].as_f64() {
                ready.push(t - start);
            }
            if let Some(t) = q["result_ms"].as_f64() {
                result.push(t - start);
            }
        }
    }
    Ok((ready, result))
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage4_perf() {
    let user = UserDirs::before();
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    let mut r = Report::new(&format!("perf-{build}"));
    r.note("构建", format!("{build} 构建"));

    // ---------- 3 本词典:T-06、T-03、T-05、T-07 ----------
    let (tmp, app) = launch_with(&ui::three_dicts(), "stage4-perf3");
    if let Some(s) = r.ok("T-06", app.state()) {
        let st = &s["timings"]["startup"];
        judge(
            &mut r,
            "T-06",
            st["welcome_ready_ms"].as_f64(),
            format!(
                ";进程创建到 main {} ms,窗口 {} ms,词典可用 {} ms",
                st["main_ms"], st["window_ms"], st["dicts_ready_ms"]
            ),
        );
    }
    if let Some((ready, result)) = r.ok("T-03", repeat_lookup(&app, "went", 10)) {
        judge(
            &mut r,
            "T-03",
            median(ready.clone()),
            format!(";其中查询加生成页面的中位数 {:.1} ms;各次 {:?}", median(result).unwrap_or(f64::NAN), ready.iter().map(|v| v.round()).collect::<Vec<_>>()),
        );
    }
    let prefixes = ["appl", "bana", "comp", "dict", "elep", "fami", "gove", "hous", "info", "jour"];
    for p in prefixes {
        r.ok("T-05", app.action("set_text", json!({"text": p})));
        r.ok("T-05", app.idle());
    }
    if let Some(s) = r.ok("T-05", app.state()) {
        let times: Vec<f64> = s["timings"]["suggests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["text"].as_str().is_some_and(|t| prefixes.contains(&t)))
            .filter_map(|e| Some(e["updated_ms"].as_f64()? - e["started_ms"].as_f64()?))
            .collect();
        judge(&mut r, "T-05", median(times.clone()), format!(";各次 {:?}", times.iter().map(|v| (v * 10.).round() / 10.).collect::<Vec<_>>()));
    }
    let words = [
        "apple", "banana", "computer", "dictionary", "elephant", "family", "government", "house", "information", "journey",
        "knowledge", "language", "mountain", "network", "ocean", "people", "question", "river", "science", "teacher",
    ];
    for w in words {
        r.ok("T-07", app.lookup(w));
    }
    if let Some(s) = r.ok("T-07", app.state()) {
        save(&format!("perf-{build}-timings.json"), &pretty(&s["timings"]));
        let mb = |v: &Value| v.as_f64().map(|b| b / (1024. * 1024.));
        judge(
            &mut r,
            "T-07",
            mb(&s["memory"]["private_bytes"]),
            format!(";工作集 {:.1} MB", mb(&s["memory"]["working_set"]).unwrap_or(f64::NAN)),
        );
    }
    r.ok("关闭", app.quit(tmp.path()));
    drop(tmp);

    // ---------- 5 本词典:T-04 ----------
    ui::require_dicts();
    let five: Vec<PathBuf> = realdict::five_dicts().iter().map(|f| realdict::dict_path(f)).collect();
    let (tmp, app) = launch_with(&five, "stage4-perf5");
    if let Some((ready, result)) = r.ok("T-04", repeat_lookup(&app, "went", 10)) {
        judge(
            &mut r,
            "T-04",
            median(ready.clone()),
            format!(";其中查询加生成页面的中位数 {:.1} ms;各次 {:?}", median(result).unwrap_or(f64::NAN), ready.iter().map(|v| v.round()).collect::<Vec<_>>()),
        );
    }
    if let Some(s) = r.ok("T-04", app.state()) {
        let n = s["current"]["tabs"].as_array().map_or(0, Vec::len);
        r.note("T-04", format!("went 在 {n} 本词典里有结果"));
    }
    r.ok("关闭", app.quit(tmp.path()));
    drop(tmp);

    user.after(&mut r);
    r.finish();
}

// ================ 人工测试步骤的自动部分(M-01、M-02、M-04、M-05、M-06) ================
//
// 用户在用电脑时也能跑:测试窗口一出现就放到所有窗口的最下面,不抢焦点,不发真实的鼠标和按键。
// 截图含词条正文,只写到 target/qy-itest/stage4/,不放进证据目录。

/// 等框架都加载完、高度调整好
fn settle(app: &App) -> Result<(), String> {
    app.post("/wait", json!({"until": "js", "script": FRAMES_SETTLED, "timeout_ms": 20000}))?;
    app.idle()
}

const FRAME_REPORT: &str = r#"
return Array.prototype.map.call(document.querySelectorAll('section.qy-dict'), function (s) {
  var f = s.querySelector('iframe'), d = f && f.contentDocument;
  if (!d) return { dict: +s.dataset.dict, h: -1 };
  var e = d.documentElement, imgs = Array.prototype.slice.call(d.images);
  return { dict: +s.dataset.dict, h: Math.round(f.getBoundingClientRect().height), sh: e.scrollHeight,
           w: Math.round(f.getBoundingClientRect().width), sw: e.scrollWidth, cw: e.clientWidth, imgs: imgs.length,
           broken: imgs.filter(function (i) { return i.complete && i.naturalWidth === 0; }).length };
});
"#;

/// 每个框架:高度与内容一致、没有横向滚动条、图片都加载出来了
fn check_frames(r: &mut Report, id: &str, app: &App, when: &str) {
    let Some(v) = r.ok(id, app.eval(FRAME_REPORT)) else { return };
    for f in v.as_array().into_iter().flatten() {
        let n = |k: &str| f[k].as_i64().unwrap_or(-9);
        let (h, sh, sw, cw) = (n("h"), n("sh"), n("sw"), n("cw"));
        r.check(
            id,
            (h - sh).abs() <= 2 && sw <= cw + 2 && f["broken"] == 0,
            format!(
                "{when}:{} 号框架 宽 {} 高 {h},内容高 {sh}、内容宽 {sw}(可视宽 {cw}),图片 {} 张、坏的 {}",
                f["dict"], f["w"], f["imgs"], f["broken"]
            ),
        );
    }
}

fn shot(r: &mut Report, id: &str, app: &App, name: &str) {
    if let Some((png, w, h)) = r.ok(id, app.screenshot("main")) {
        std::fs::write(ui::out_dir().join(format!("{name}.png")), &png).expect("写截图");
        r.note(id, format!("截图 {name}.png({w}×{h},只在本机)"));
    }
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage4_manual_auto() {
    platform::screen::set_dpi_aware();
    let user = UserDirs::before();
    let mut r = Report::new("manual-auto");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage4-manual");
    let t = tmp.path();
    let lib = ui::prebuild(&dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), &dicts, "developer_mode = true\ndebug_api = true\n");
    let app = App::launch(t);
    let state = app.state().expect("状态");
    let hwnd = state["window"]["hwnd"].as_i64().expect("窗口句柄") as isize;
    // 不打扰用户:放到所有窗口的最下面
    platform::screen::send_to_back(hwnd);
    r.ok("启动", app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000})));
    r.ok("启动", app.idle());
    manual_checks(&app, &mut r, &lib, hwnd);
    r.ok("关闭", app.quit(t));
    drop(tmp);
    user.after(&mut r);
    r.finish();
}

fn hist_len(s: &Value) -> usize {
    s["history"]["items"].as_array().map_or(0, Vec::len)
}

fn manual_checks(app: &App, r: &mut Report, lib: &[Arc<dict_core::LocalDict>], hwnd: isize) {
    let keys: Vec<u64> = app
        .state()
        .map(|s| {
            s["dicts"].as_array().into_iter().flatten().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()
        })
        .unwrap_or_default();

    // ---------- M-01 词条的显示效果 ----------
    for w in ["went", "apple", "hello", "run"] {
        r.ok("M-01", app.lookup(w));
        r.ok("M-01", settle(app));
        check_frames(r, "M-01", app, w);
        shot(r, "M-01", app, &format!("m01-{w}"));
    }
    r.ok("M-01", app.lookup("went"));
    r.ok("M-01", settle(app));
    for k in &keys {
        r.ok("M-01", app.action("scroll_to_dict", json!({"key": k})));
        std::thread::sleep(Duration::from_millis(400));
        shot(r, "M-01", app, &format!("m01-went-dict{k}"));
    }

    // ---------- M-02 搜索框和键盘(派发的按键,不是真实键盘) ----------
    r.ok("M-02", app.action("set_text", json!({"text": ""})));
    r.ok("M-02", app.action("focus_search", json!({})));
    r.ok("M-02", app.action("type", json!({"text": "appl"})));
    r.ok("M-02", app.idle());
    let expected = dict_core::Library::new(lib.to_vec()).suggest("appl", 50);
    let mut before = 0;
    if let Some(s) = r.ok("M-02", app.get("/state?candidates=50")) {
        let first = s["candidates"]["items"][0].as_str().unwrap_or("");
        r.check(
            "M-02",
            s["search"]["text"] == "appl" && Some(first) == expected.first().map(String::as_str),
            format!("逐字输入 appl:搜索框 {},第一个候选词 {first}", s["search"]["text"]),
        );
        before = hist_len(&s);
    }
    for _ in 0..3 {
        r.ok("M-02", app.action("key", json!({"keys": "down"})));
    }
    r.ok("M-02", app.action("key", json!({"keys": "up"})));
    r.ok("M-02", app.idle());
    let mut picked = String::new();
    if let Some(s) = r.ok("M-02", app.get("/state?candidates=50")) {
        let sel = s["candidates"]["selected"].as_u64();
        let word = sel.and_then(|i| s["candidates"]["items"][i as usize].as_str()).unwrap_or("").to_string();
        r.check(
            "M-02",
            // 联想结果到了就选中第一项(第 0 项),所以 ↓↓↓↑ 停在第 2 项
            sel == Some(2) && s["current"]["word"] == word.as_str() && hist_len(&s) == before,
            format!("↓↓↓↑ 后选中第 {sel:?} 项 {word},右边显示 {},历史没变({} 条)", s["current"]["word"], hist_len(&s)),
        );
        picked = word;
    }
    r.ok("M-02", app.action("key", json!({"keys": "enter"})));
    r.ok("M-02", app.idle());
    let mut entered = String::new();
    if let Some(s) = r.ok("M-02", app.state()) {
        entered = s["current"]["word"].as_str().unwrap_or("").to_string();
        r.check(
            "M-02",
            hist_len(&s) == before + 1 && entered == picked,
            format!("方向键选中 {picked} 后回车,查的是 {entered},记入历史({} 条)", hist_len(&s)),
        );
    }
    for w in ["banana", "cherry"] {
        r.ok("M-02", app.action("key", json!({"keys": "ctrl-k"})));
        r.ok("M-02", app.action("type", json!({"text": w})));
        if let Some(s) = r.ok("M-02", app.state()) {
            r.check("M-02", s["search"]["text"] == w, format!("Ctrl+K 全选后输入 {w},搜索框是 {}", s["search"]["text"]));
        }
        r.ok("M-02", app.action("key", json!({"keys": "enter"})));
        let w2 = w.to_string();
        r.ok("M-02", app.wait_state(Duration::from_secs(5), move |s| s["current"]["word"] == w2.as_str()));
        r.ok("M-02", app.idle());
    }
    let steps = [
        ("alt-left", "banana".to_string(), true),
        ("alt-left", entered.clone(), true),
        ("alt-right", "banana".to_string(), true),
        ("alt-right", "cherry".to_string(), false),
    ];
    for (keys, word, fwd) in steps {
        r.ok("M-02", app.action("key", json!({"keys": keys})));
        let w2 = word.clone();
        if let Some(s) = r.ok("M-02", app.wait_state(Duration::from_secs(5), move |s| s["current"]["word"] == w2.as_str())) {
            let h = &s["history"];
            r.check(
                "M-02",
                h["can_back"] == true && h["can_forward"] == fwd,
                format!("{keys} → {word}:后退按钮{},前进按钮{}", on(&h["can_back"]), on(&h["can_forward"])),
            );
        }
        r.ok("M-02", app.idle());
    }
    r.note("M-02", "按键是程序内派发的(与真实按键走同一条按键绑定),不是真实键盘;输入的手感机器测不了");

    // ---------- M-04 窗口大小、换显示器 ----------
    r.ok("M-04", app.lookup("went"));
    r.ok("M-04", settle(app));
    if let Some(o) = platform::screen::window_rect(hwnd) {
        let m = platform::screen::monitor_at(o.left + 50, o.top + 50);
        let (ww, wh) = (m.work.right - m.work.left, m.work.bottom - m.work.top);
        for (name, w, h) in [("narrow", 900, 700), ("wide", (ww - 40).min(2400), (wh - 40).min(1400))] {
            platform::screen::move_window(hwnd, m.work.left + 20, m.work.top + 20, w, h);
            platform::screen::send_to_back(hwnd);
            std::thread::sleep(Duration::from_millis(600));
            r.ok("M-04", settle(app));
            check_frames(r, "M-04", app, &format!("窗口 {w}×{h}"));
            shot(r, "M-04", app, &format!("m04-{name}"));
        }
        let mons = platform::screen::monitors();
        r.note(
            "M-04",
            format!(
                "显示器 {} 块:{}",
                mons.len(),
                mons.iter()
                    .map(|x| format!("{}×{} 缩放 {}", x.area.right - x.area.left, x.area.bottom - x.area.top, x.scale))
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        );
        if let Some(other) = mons.iter().find(|x| x.area != m.area) {
            platform::screen::move_window(hwnd, other.work.left + 40, other.work.top + 40, 1000, 700);
            platform::screen::send_to_back(hwnd);
            std::thread::sleep(Duration::from_millis(1000));
            r.ok("M-04", settle(app));
            if let Some(s) = r.ok("M-04", app.state()) {
                let scale = s["window"]["scale"].as_f64().unwrap_or(0.);
                r.check(
                    "M-04",
                    (scale - f64::from(other.scale)).abs() < 0.01,
                    format!("挪到另一块显示器后窗口的缩放 {scale},显示器 {}", other.scale),
                );
            }
            check_frames(r, "M-04", app, "另一块显示器");
            shot(r, "M-04", app, "m04-other-monitor");
        } else {
            r.note("M-04", "只有一块显示器,换显示器没有测");
        }
        platform::screen::move_window(hwnd, o.left, o.top, o.right - o.left, o.bottom - o.top);
        platform::screen::send_to_back(hwnd);
        r.note("M-04", "最大化没有测:系统的最大化会激活窗口,会打扰正在用电脑的人");
    }

    // ---------- M-05 发音(静音播放,确认音频能解码、能播) ----------
    r.ok("M-05", app.lookup("went"));
    r.ok("M-05", settle(app));
    let start = M05_START.replace("__DICT__", &keys.first().copied().unwrap_or(0).to_string());
    if let Some(url) = r.ok("M-05", app.eval(&start)) {
        let w = app.post(
            "/wait",
            json!({"until": "js", "script": "return !!(window.__m05 && (window.__m05.played || window.__m05.error));", "timeout_ms": 10000}),
        );
        let res = app.eval("return window.__m05;").unwrap_or(Value::Null);
        r.check("M-05", w.is_ok() && res["played"].as_f64().unwrap_or(0.) > 0., format!("静音播放 {url}:{res}"));
        r.note("M-05", "能不能听到声音、点外部链接是否打开浏览器,机器测不了(会出声、会打开浏览器)");
    }

    // ---------- M-06 词典标签跟着滚动切换 ----------
    for k in &keys {
        // 像用户滚动一样:滚外壳页面,让这本词典的开头到顶上
        let script = format!(
            "var s = document.getElementById('d{k}'); window.scrollTo(0, s.getBoundingClientRect().top + window.scrollY + 5); return Math.round(window.scrollY);"
        );
        r.ok("M-06", app.eval(&script));
        let k2 = *k;
        let got = app.wait_state(Duration::from_secs(3), move |s| s["current"]["active_tab"] == k2);
        r.check("M-06", got.is_ok(), format!("滚到 {k} 号词典的内容时,标签切到 {k} 号"));
    }
    for k in keys.iter().rev() {
        r.ok("M-06", app.action("scroll_to_dict", json!({"key": k})));
        // 等过点标签后的保护时间(600 毫秒),看标签会不会跳回别的词典
        std::thread::sleep(Duration::from_millis(900));
        let script = format!(
            "var e = document.documentElement; return [Math.round(document.getElementById('d{k}').getBoundingClientRect().top), \
             window.innerHeight + window.scrollY >= e.scrollHeight - 2];"
        );
        if let (Some(v), Some(s)) = (r.ok("M-06", app.eval(&script)), r.ok("M-06", app.state())) {
            let (top, bottom) = (v[0].as_i64().unwrap_or(9999), v[1] == true);
            r.check(
                "M-06",
                (top.abs() <= 40 || bottom) && s["current"]["active_tab"] == *k,
                format!(
                    "点 {k} 号标签后,这本词典的开头离顶上 {top} 像素{},标签是 {} 号",
                    if bottom { "(已滚到底)" } else { "" },
                    s["current"]["active_tab"]
                ),
            );
        }
    }
}

fn on(v: &Value) -> &'static str {
    if v == true { "可用" } else { "灰" }
}

/// M-05:在朗文框架里静音播放第一个发音,结果放在 `window.__m05`
const M05_START: &str = r#"
var f = document.querySelector('section.qy-dict[data-dict="__DICT__"] iframe'), d = f.contentDocument;
var a = d.querySelector('a[href^="sound://"]');
if (!a) return null;
var path = a.getAttribute('href').replace(/^sound:\/\//, '').replace(/^[\\\/]+/, '');
var url = new URL(path, d.baseURI).href;
var au = new f.contentWindow.Audio(url);
au.muted = true;
window.__m05 = { url: url };
au.addEventListener('timeupdate', function () { if (au.currentTime > 0.05) window.__m05.played = au.currentTime; });
au.play().then(function () { window.__m05.started = true; }, function (e) { window.__m05.error = String(e); });
return url;
"#;
