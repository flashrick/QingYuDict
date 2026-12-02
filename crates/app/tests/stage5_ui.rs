//! 第 5 阶段(词典管理与设置)的第 2 层检查:启动程序,通过调试接口操作和检查,不操控桌面。
//!
//!   cargo test -p app --test stage5_ui -- --ignored --test-threads=1
//!
//! 报告、状态快照、截图写到 `target/qy-itest/stage5/`。验收标准见 `docs/验收/第5阶段-词典管理与设置.md`。
//! 真实词典目录只读;坏文件和合成词典都在临时目录里现场生成(D7)。

mod ui;

#[path = "../../mdx/tests/builder/mod.rs"]
mod builder;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use builder::{Comp, Spec};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage5";
const DEBUG: &str = "developer_mode = true\ndebug_api = true\ncapture_enabled = false\n";

fn report(name: &str) -> Report {
    Report::new_in(SUB, "第 5 阶段", name)
}

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

// ---------------- 词典与设置文件 ----------------

/// 第 2 层用的真实词典:朗文 5++(带 MDD)、牛津 9 反查、21 世纪(没有 MDD)、Collins 同义词
struct Dicts {
    l: PathBuf,
    o: PathBuf,
    c: PathBuf,
    k: PathBuf,
}

fn dicts() -> Dicts {
    ui::require_dicts();
    Dicts {
        l: realdict::dict_path(realdict::dicts::LDOCE),
        o: realdict::dict_path(&realdict::find_dict("牛津高阶", ".mdx")),
        c: realdict::dict_path(realdict::dicts::C21),
        k: realdict::dict_path(realdict::dicts::COLLINS),
    }
}

/// `settings.toml` 里的一条词典
#[allow(dead_code)]
enum Entry<'a> {
    Local(&'a Path),
    Off(&'a Path),
    Online(&'a str, bool),
}

fn write_settings(t: &Path, top: &str, entries: &[Entry]) {
    let mut s = String::from(DEBUG);
    s.push_str(top);
    for e in entries {
        match e {
            Entry::Local(p) => {
                let _ = write!(s, "\n[[dict]]\npath = '{}'\n", p.display());
            }
            Entry::Off(p) => {
                let _ = write!(s, "\n[[dict]]\npath = '{}'\nenabled = false\n", p.display());
            }
            Entry::Online(id, on) => {
                let _ = write!(s, "\n[[dict]]\nonline = \"{id}\"\nenabled = {on}\n");
            }
        }
    }
    let path = settings_path(t);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, s).unwrap();
}

fn settings_path(t: &Path) -> PathBuf {
    t.join("config").join("settings.toml")
}

fn read_settings(t: &Path) -> String {
    fs::read_to_string(settings_path(t)).unwrap_or_default()
}

/// 设置文件里词典的顺序:本地词典写路径(小写),在线词典写 `online:<标识>`;另附 `enabled`、`invert_dark`
fn file_dicts(text: &str) -> Vec<(String, bool, bool)> {
    let mut out: Vec<(String, bool, bool)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line == "[[dict]]" {
            out.push((String::new(), true, false));
            continue;
        }
        let Some(last) = out.last_mut() else { continue };
        let value = |l: &str| l.split_once('=').map(|(_, v)| v.trim().trim_matches(['\'', '"']).to_string()).unwrap_or_default();
        if line.starts_with("path") {
            last.0 = value(line).replace("\\\\", "\\").to_lowercase();
        } else if line.starts_with("online") {
            last.0 = format!("online:{}", value(line));
        } else if line.starts_with("enabled") {
            last.1 = value(line) == "true";
        } else if line.starts_with("invert_dark") {
            last.2 = value(line) == "true";
        }
    }
    out
}

/// 状态里词典的顺序,写法同 [`file_dicts`]
fn state_order(s: &Value) -> Vec<String> {
    list(s).iter().map(dict_name).collect()
}

fn dict_name(d: &Value) -> String {
    match d["path"].as_str() {
        Some(p) => p.to_lowercase(),
        None => format!("online:{}", d["name"].as_str().unwrap_or("").to_lowercase().split_whitespace().next().unwrap_or("")),
    }
}

fn list(s: &Value) -> Vec<Value> {
    s["dicts"].as_array().cloned().unwrap_or_default()
}

fn slot_by_path(s: &Value, p: &Path) -> Option<Value> {
    let want = p.display().to_string().to_lowercase();
    list(s).into_iter().find(|d| d["path"].as_str().is_some_and(|x| x.to_lowercase() == want))
}

fn online_slot(s: &Value) -> Option<Value> {
    list(s).into_iter().find(|d| d["kind"] == "online")
}

fn sid(d: &Option<Value>) -> u64 {
    d.as_ref().and_then(|d| d["slot"].as_u64()).unwrap_or(u64::MAX)
}

fn lower(p: &Path) -> String {
    p.display().to_string().to_lowercase()
}

/// 当前页面里各词典框架的 `data-dict`,按页面顺序
const FRAMES: &str = "return Array.from(document.querySelectorAll('section.qy-dict')).map(function (s) { return +s.dataset.dict; });";

fn frames(app: &App) -> Result<Vec<u64>, String> {
    let v = app.eval(FRAMES)?;
    Ok(v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default())
}

/// 启用的、可用的词典编号,按状态里的顺序(只算本地词典)
fn local_keys(s: &Value) -> Vec<u64> {
    list(s).iter().filter(|d| d["kind"] == "local").filter_map(|d| d["key"].as_u64()).collect()
}

/// 查一次 `went`,等页面加载完
fn went(app: &App) -> Result<u64, String> {
    app.lookup("went")
}

fn wait_ready(app: &App, timeout_ms: u64) -> Result<Value, String> {
    // 接口一次最多等 60 秒,更长的分几次等
    let start = Instant::now();
    loop {
        let left = timeout_ms.saturating_sub(start.elapsed().as_millis() as u64).clamp(1000, 60_000);
        match app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": left})) {
            Ok(_) => break,
            Err(e) if e.contains("timeout") && start.elapsed().as_millis() < timeout_ms as u128 => continue,
            Err(e) => return Err(e),
        }
    }
    app.idle()?;
    app.state()
}

/// 说明文字里不含英文系统信息(A-11 的规则):除 MDX、MDD、版本号和编码名外没有英文单词
fn chinese_only(text: &str, allowed: &[&str]) -> bool {
    if text.contains("os error") {
        return false;
    }
    text.split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .all(|w| ["MDX", "MDD", "mdx", "mdd"].contains(&w) || allowed.contains(&w))
}

// ---------------- 坏文件(D7) ----------------

#[allow(dead_code)]
struct Bad {
    dir: PathBuf,
    missing: PathBuf,
    folder: PathBuf,
    empty: PathBuf,
    garbage: PathBuf,
    v3: PathBuf,
    regcode: PathBuf,
    bad_mdd: PathBuf,
    locked: PathBuf,
    valid: PathBuf,
    note: PathBuf,
}

fn make_bad(t: &Path) -> Bad {
    let dir = t.join("bad");
    fs::create_dir_all(&dir).unwrap();
    let p = |n: &str| dir.join(n);
    let b = Bad {
        missing: p("缺失.mdx"),
        folder: p("文件夹.mdx"),
        empty: p("空.mdx"),
        garbage: p("乱码.mdx"),
        v3: p("v3.mdx"),
        regcode: p("注册码.mdx"),
        bad_mdd: p("坏资源.mdx"),
        locked: p("被占用.mdx"),
        valid: p("合成.MDX"),
        note: p("说明.txt"),
        dir: dir.clone(),
    };
    fs::create_dir_all(&b.folder).unwrap();
    fs::write(&b.empty, b"").unwrap();
    // 固定的伪随机字节,每次一样
    let mut x: u32 = 0x1234_5678;
    let noise: Vec<u8> = (0..4096)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect();
    fs::write(&b.garbage, &noise).unwrap();
    fs::write(&b.v3, Spec::new("3.0", Comp::Zlib).header()).unwrap();
    let mut enc = Spec::new("2.0", Comp::Zlib);
    enc.extra_attrs = "Encrypted=\"1\"";
    fs::write(&b.regcode, enc.build()).unwrap();
    let good = Spec::new("2.0", Comp::Zlib).build();
    fs::write(&b.bad_mdd, &good).unwrap();
    fs::write(p("坏资源.mdd"), &noise).unwrap();
    fs::write(&b.locked, &good).unwrap();
    fs::write(&b.valid, &good).unwrap();
    fs::write(&b.note, "不是词典").unwrap();
    b
}

/// 不共享地打开一个文件(其他程序打开它会得到"另一个程序正在使用此文件")
fn lock_exclusive(p: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new().read(true).share_mode(0).open(p).expect("独占打开文件")
}

// ---------------- 主检查 ----------------

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage5_dict_management() {
    let users = ui::UserDirs::before();
    let mut r = report("dict-management");
    let d = dicts();
    let tmp = Tmp::new("stage5-main");
    let t = tmp.path();
    let index = t.join("cache").join("index");
    let bad = make_bad(t);
    let before_dicts = ui::snapshot::take(&realdict::dicts_dir());

    // 朗文的索引不预建(W-02 看建索引的进度),牛津、21 世纪预建
    ui::prebuild(&[d.o.clone(), d.c.clone()], &index);
    let prebuilt: usize = fs::read_dir(&index).map(|r| r.count()).unwrap_or(0);
    write_settings(
        t,
        "theme = 9\n",
        &[Entry::Local(&d.l), Entry::Local(&d.o), Entry::Local(&d.c), Entry::Local(&bad.missing), Entry::Local(&bad.v3)],
    );
    let app = App::launch(t);
    let started = Instant::now();
    let s = match wait_ready(&app, 120_000) {
        Ok(s) => s,
        Err(e) => {
            r.fail("W-01", format!("等词典打开:{e}"));
            r.finish();
            return;
        }
    };
    r.note("W-01", format!("启动到全部打开 {:.1} 秒", started.elapsed().as_secs_f64()));
    save("state-start.json", &pretty(&s));

    // ---------- W-01 启动 ----------
    let order = state_order(&s);
    let want = [lower(&d.l), lower(&d.o), lower(&d.c), lower(&bad.missing), lower(&bad.v3)];
    r.check("W-01", order.len() == 6 && order[..5] == want, format!("状态里的顺序与设置一致,Bing 在最后:{order:?}"));
    let bing = online_slot(&s);
    r.check(
        "W-01",
        bing.as_ref().is_some_and(|b| b["enabled"] == false) && list(&s).last().is_some_and(|x| x["kind"] == "online"),
        format!("配置里没有的 Bing 排在最后、未启用:{bing:?}"),
    );
    let st = |p: &Path, k: &str| slot_by_path(&s, p).map(|x| x[k].clone()).unwrap_or(Value::Null);
    r.check(
        "W-01",
        st(&d.l, "state") == "ready" && st(&d.o, "state") == "ready" && st(&d.c, "state") == "ready",
        "L、O、C 为 ready",
    );
    r.check("W-01", st(&d.l, "has_mdd") == true && st(&d.c, "has_mdd") == false, "L 带 MDD、C 不带");
    r.check("W-01", st(&bad.missing, "state") == "failed" && st(&bad.v3, "state") == "failed", "不存在的、3.0 版的为 failed");
    r.check("W-01", s["status"] == "2 本词典打不开,详见设置", format!("标题栏状态:{}", s["status"]));
    r.check("W-01", s["settings"]["persist"] == true, "settings.persist 为真");

    // ---------- W-02 并行打开与进度 ----------
    let lp = st(&d.l, "progress_updates").as_u64().unwrap_or(0);
    r.check("W-02", lp >= 20, format!("L 的进度上报 {lp} 次(不少于 20)"));
    r.check(
        "W-02",
        st(&d.o, "progress_updates") == 0 && st(&d.c, "progress_updates") == 0,
        format!("O、C 直接用已有索引,不上报进度:{} {}", st(&d.o, "progress_updates"), st(&d.c, "progress_updates")),
    );
    let (lr, or, cr) = (st(&d.l, "ready_ms").as_f64(), st(&d.o, "ready_ms").as_f64(), st(&d.c, "ready_ms").as_f64());
    r.check(
        "W-02",
        matches!((lr, or, cr), (Some(l), Some(o), Some(c)) if o < l && c < l),
        format!("O、C 早于 L 打开完成(排在前面的 L 建索引时,后面的不用等):L {lr:?},O {or:?},C {cr:?}"),
    );
    let now: usize = fs::read_dir(&index).map(|r| r.count()).unwrap_or(0);
    r.check("W-02", now > prebuilt, format!("L 的索引写在 {}:{prebuilt} → {now} 个文件", index.display()));

    // ---------- W-03 说明文字与开关 ----------
    for x in list(&s) {
        let name = dict_name(&x);
        let desc = x["description"].as_str().unwrap_or("");
        let ok = match x["state"].as_str() {
            Some("ready") if x["kind"] == "online" => desc.contains("开启后,查的词会发送给这个网站"),
            Some("ready") => desc.contains("词条") && (x["has_mdd"] == true) == desc.contains("含资源文件"),
            Some("failed") => desc == x["error"].as_str().unwrap_or("-"),
            _ => false,
        };
        r.check("W-03", ok, format!("{name}:{desc}"));
        let can = x["can_enable"] == true;
        r.check("W-03", can == (x["state"] == "ready"), format!("{name} can_enable = {can}"));
    }
    let missing = slot_by_path(&s, &bad.missing);
    let e = app.action("set_dict_enabled", json!({"slot": sid(&missing), "enabled": true}));
    r.check("W-03", e.as_ref().is_err_and(|e| e.contains("HTTP 409")), format!("打不开的词典不能启用:{e:?}"));

    // ---------- W-14 共用缓存 ----------
    for w in ["went", "apple", "studies", "take", "run", "give", "house", "good", "make", "set"] {
        let _ = app.lookup(w);
    }
    for w in ["light", "play", "book", "water", "hand", "turn", "point", "line", "work", "time"] {
        let _ = app.lookup(w);
    }
    if let Some(s) = r.ok("W-14", app.state()) {
        let (limit, used) = (s["block_cache"]["limit_bytes"].as_u64(), s["block_cache"]["used_bytes"].as_u64().unwrap_or(0));
        r.check("W-14", limit == Some(268_435_456), format!("上限 {limit:?}(256 MB)"));
        r.check("W-14", used > 0 && used <= 268_435_456, format!("连续查 20 个词后用了 {used} 字节"));
    }

    // ---------- W-04 打不开的原因 ----------
    let lock = lock_exclusive(&bad.locked);
    let cases: [(&Path, &str); 8] = [
        (&bad.missing, "not_found"),
        (&bad.folder, "is_directory"),
        (&bad.empty, "bad_format"),
        (&bad.garbage, "bad_format"),
        (&bad.v3, "unsupported_version"),
        (&bad.regcode, "needs_regcode"),
        (&bad.bad_mdd, "bad_format"),
        (&bad.locked, "in_use"),
    ];
    let to_add: Vec<String> =
        cases.iter().map(|(p, _)| p.display().to_string()).filter(|p| p != &bad.missing.display().to_string() && p != &bad.v3.display().to_string()).collect();
    match app.action("add_dicts", json!({"paths": to_add})) {
        Ok(v) => r.check("W-04", v["added"] == 6, format!("加入 6 个坏文件:{v}")),
        Err(e) => r.fail("W-04", e),
    }
    if let Some(s) = r.ok("W-04", wait_ready(&app, 30_000)) {
        save("state-bad-files.json", &pretty(&s));
        for (p, kind) in cases {
            let x = slot_by_path(&s, p);
            let got = x.as_ref().map(|x| (x["error_kind"].clone(), x["description"].clone(), x["error_detail"].clone()));
            let ok = got.as_ref().is_some_and(|(k, desc, _)| {
                let desc = desc.as_str().unwrap_or("");
                k == kind && chinese_only(desc, &[]) && (p != bad.bad_mdd || desc.starts_with("资源文件 坏资源.mdd:"))
            });
            r.check("W-04", ok, format!("{}:{got:?}(应为 {kind})", p.file_name().unwrap().to_string_lossy()));
        }
        // 去掉这些坏文件
        for (p, _) in cases {
            if p != bad.missing && p != bad.v3 {
                let _ = app.action("remove_dict", json!({"slot": sid(&slot_by_path(&s, p))}));
            }
        }
    }
    drop(lock);
    let _ = app.idle();

    // ---------- W-05 启用 / 停用 ----------
    if let Some(_q) = r.ok("W-05", went(&app)) {
        let s0 = app.state().unwrap_or_default();
        let o = slot_by_path(&s0, &d.o);
        r.ok("W-05", app.action("set_dict_enabled", json!({"slot": sid(&o), "enabled": false})));
        let _ = app.idle();
        let s = app.state().unwrap_or_default();
        let o = slot_by_path(&s, &d.o);
        r.check("W-05", o.as_ref().is_some_and(|o| o["enabled"] == false && o["key"].is_null()), "O 停用后 enabled 假、key 为 null");
        let keys = local_keys(&s);
        r.check("W-05", keys == [0, 1], format!("L、C 重新编号:{keys:?}"));
        let f = file_dicts(&read_settings(t));
        r.check("W-05", f.iter().any(|x| x.0 == lower(&d.o) && !x.1), "settings.toml 里 O 的 enabled = false");
        let fr = frames(&app).unwrap_or_default();
        r.check("W-05", fr == keys, format!("自动重查,页面有 {} 个框架 {fr:?},与状态里的编号 {keys:?} 一致", fr.len()));
        r.ok("W-05", app.action("set_dict_enabled", json!({"slot": sid(&o), "enabled": true})));
        let _ = app.idle();
        let fr = frames(&app).unwrap_or_default();
        r.check("W-05", fr == [0, 1, 2], format!("再启用:3 个框架 {fr:?}"));
    }

    // ---------- W-06 调整顺序 ----------
    let s = app.state().unwrap_or_default();
    let saves0 = s["settings"]["saves"].as_u64().unwrap_or(0);
    let c = slot_by_path(&s, &d.c);
    let bing = online_slot(&s);
    r.ok("W-06", app.action("move_dict", json!({"slot": sid(&c), "to": 0})));
    let _ = app.idle();
    let check_order = |r: &mut Report, when: &str| {
        let s = app.state().unwrap_or_default();
        let order = state_order(&s);
        let file: Vec<String> = file_dicts(&read_settings(t)).into_iter().map(|x| x.0).collect();
        r.check("W-06", order == file, format!("{when}:状态 {order:?} 与 settings.toml {file:?} 一致"));
        let fr = frames(&app).unwrap_or_default();
        let keys = local_keys(&s);
        r.check("W-06", fr == keys, format!("{when}:页面框架 {fr:?} 与状态 {keys:?} 一致"));
        order
    };
    let order = check_order(&mut r, "C 移到第 0 位");
    r.check("W-06", order.first() == Some(&lower(&d.c)), "C 在最前");
    // Bing 移到 L 后面:L 现在在第 1 位
    r.ok("W-06", app.action("move_dict", json!({"slot": sid(&bing), "to": 2})));
    let _ = app.idle();
    let order = check_order(&mut r, "Bing 移到 L 后面");
    r.check("W-06", order.get(2).is_some_and(|x| x.starts_with("online:")), format!("Bing 在第 2 位:{order:?}"));
    r.check("W-06", read_settings(t).contains("online = \"bing\""), "Bing 写成 online = \"bing\"、没有 path");
    let s = app.state().unwrap_or_default();
    let saves1 = s["settings"]["saves"].as_u64().unwrap_or(0);
    r.check("W-06", saves1 == saves0 + 2, format!("两次移动保存两次:{saves0} → {saves1}"));
    r.ok("W-06", app.action("move_dict", json!({"slot": sid(&bing), "to": 2})));
    let saves2 = app.state().unwrap_or_default()["settings"]["saves"].as_u64().unwrap_or(0);
    r.check("W-06", saves2 == saves1, format!("移到原位置不保存:{saves1} → {saves2}"));
    let n = list(&s).len();
    let e = app.action("move_dict", json!({"slot": sid(&bing), "to": n}));
    r.check("W-06", e.as_ref().is_err_and(|e| e.contains("HTTP 400")), format!("to 越界回 400:{e:?}"));
    // 恢复成 L、O、C、…… 的顺序,后面的检查好写
    let c = slot_by_path(&s, &d.c);
    let _ = app.action("move_dict", json!({"slot": sid(&c), "to": 2}));
    let _ = app.idle();

    // ---------- W-07 移除 ----------
    let s = app.state().unwrap_or_default();
    let o = slot_by_path(&s, &d.o);
    r.ok("W-07", app.action("remove_dict", json!({"slot": sid(&o)})));
    let _ = app.idle();
    let s = app.state().unwrap_or_default();
    r.check("W-07", slot_by_path(&s, &d.o).is_none(), "状态里没有 O");
    r.check("W-07", !file_dicts(&read_settings(t)).iter().any(|x| x.0 == lower(&d.o)), "settings.toml 里没有 O");
    r.check("W-07", d.o.is_file(), "词典文件还在");
    let index_files = fs::read_dir(&index).map(|r| r.count()).unwrap_or(0);
    r.check("W-07", index_files >= now, format!("索引不删:{index_files} 个文件"));
    let e = app.action("remove_dict", json!({"slot": sid(&online_slot(&s))}));
    r.check("W-07", e.as_ref().is_err_and(|e| e.contains("HTTP 409")), format!("移除 Bing 回 409:{e:?}"));
    // 加入 K 后立刻移除:打开完成后不会重新出现
    let _ = app.action("add_dicts", json!({"paths": [d.k.display().to_string()]}));
    let s = app.state().unwrap_or_default();
    let k = slot_by_path(&s, &d.k);
    r.check("W-07", k.as_ref().is_some_and(|k| k["state"] == "loading"), format!("K 正在打开:{:?}", k.as_ref().map(|k| &k["state"])));
    r.ok("W-07", app.action("remove_dict", json!({"slot": sid(&k)})));
    std::thread::sleep(Duration::from_secs(3));
    let s = wait_ready(&app, 30_000).unwrap_or_default();
    r.check("W-07", slot_by_path(&s, &d.k).is_none(), "K 打开完成后没有重新出现");
    r.check("W-07", !s["status"].as_str().unwrap_or("").contains("出错"), format!("没有报错:{}", s["status"]));

    // ---------- W-08 添加 ----------
    let paths = [&d.k, &d.k, &d.c, &bad.note, &bad.valid].map(|p| p.display().to_string());
    match app.action("add_dicts", json!({"paths": paths})) {
        Ok(v) => {
            r.check("W-08", v["added"] == 2 && v["skipped"] == 3, format!("添加 2、跳过 3:{v}"));
            let s = app.state().unwrap_or_default();
            r.check(
                "W-08",
                s["status"].as_str().is_some_and(|x| x.starts_with("添加了 2 本词典;跳过了 3 个:")),
                format!("状态栏:{}", s["status"]),
            );
        }
        Err(e) => r.fail("W-08", e),
    }
    if let Some(s) = r.ok("W-08", wait_ready(&app, 60_000)) {
        let order = state_order(&s);
        let n = order.len();
        // 第 9 阶段 F-04 修订:新槽位插在已有本地词典之后、在线词典之前
        let at = order.iter().position(|x| *x == lower(&d.k));
        let ok = at.is_some_and(|i| {
            i + 1 < n
                && order[i + 1] == lower(&bad.valid)
                && order[i + 2..].iter().all(|x| x.starts_with("online:"))
        });
        r.check("W-08", ok, format!("新槽位排在已有本地词典之后、在线词典之前:{order:?}"));
        for p in [&d.k, &bad.valid] {
            let x = slot_by_path(&s, p);
            r.check("W-08", x.as_ref().is_some_and(|x| x["enabled"] == true && x["state"] == "ready"), format!("{} 已启用、ready", p.display()));
        }
        let file: Vec<String> = file_dicts(&read_settings(t)).into_iter().map(|x| x.0).collect();
        r.check("W-08", file == order, format!("settings.toml 随之更新:{file:?}"));
    }

    // ---------- W-15 外观 ----------
    r.ok("W-15", app.action("set_view", json!({"view": "settings/appearance"})));
    std::thread::sleep(Duration::from_millis(500));
    if let Some((png, _, _)) = r.ok("W-15", app.screenshot("main")) {
        save("settings-appearance.png", &png);
    }
    let mut dark = Vec::new();
    for n in 1..=20u8 {
        let _ = app.action("set_theme", json!({"preset": n}));
        if app.state().unwrap_or_default()["theme"]["dark"] == true {
            dark.push(n);
        }
    }
    r.check("W-15", dark == [4, 8, 10], format!("深色的主题:{dark:?}"));
    let _ = app.action("set_theme", json!({"preset": 4}));
    r.check("W-15", read_settings(t).contains("theme = 4"), "settings.toml 里 theme = 4");
    r.ok("W-15", app.action("set_view", json!({"view": "lookup"})));

    // ---------- W-16 快捷取词的设置 ----------
    r.ok("W-16", app.action("set_capture", json!({"interval_ms": 700})));
    let s = app.state().unwrap_or_default();
    r.check("W-16", s["capture"]["interval_ms"] == 700 && read_settings(t).contains("capture_interval_ms = 700"), "间隔 700:状态和文件");
    r.ok("W-16", app.action("set_capture", json!({"enabled": true})));
    let s = app.state().unwrap_or_default();
    let menu_checked = |s: &Value| {
        s["tray"]["menu"].as_array().and_then(|m| m.iter().find(|i| i["label"].as_str().is_some_and(|l| l.contains("Ctrl+C+C")))).map(|i| i["checked"].clone())
    };
    r.check(
        "W-16",
        s["capture"]["enabled"] == true && s["capture"]["hook"] == true && menu_checked(&s) == Some(json!(true)),
        format!("打开:capture {} 托盘菜单勾选 {:?}", s["capture"], menu_checked(&s)),
    );
    r.ok("W-16", app.action("set_capture", json!({"enabled": false})));
    let s = app.state().unwrap_or_default();
    r.check(
        "W-16",
        s["capture"]["enabled"] == false
            && s["capture"]["hook"] == false
            && menu_checked(&s) == Some(json!(false))
            && read_settings(t).contains("capture_enabled = false"),
        format!("关闭:capture {} 托盘菜单勾选 {:?}", s["capture"], menu_checked(&s)),
    );
    let e = app.action("set_capture", json!({"interval_ms": 50}));
    r.check("W-16", e.as_ref().is_err_and(|e| e.contains("HTTP 400")), format!("间隔 50 回 400:{e:?}"));

    // ---------- W-17 反色 ----------
    invert_checks(&app, &mut r, &d, t);

    // ---------- W-19 设置页截图 ----------
    for theme in [9u8, 4, 17] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        for tab in ["dicts", "translate", "appearance", "capture", "developer"] {
            let _ = app.action("set_view", json!({"view": format!("settings/{tab}")}));
            std::thread::sleep(Duration::from_millis(400));
            match app.screenshot("main") {
                Ok((png, w, h)) => {
                    let colors = distinct_colors(&png);
                    r.check("W-19", colors > 1, format!("主题 {theme:02} 设置 · {tab}:{w}×{h},{colors} 种颜色"));
                    save(&format!("settings-{theme:02}-{tab}.png"), &png);
                }
                Err(e) => r.fail("W-19", e),
            }
        }
    }
    let _ = app.action("set_theme", json!({"preset": 4}));
    let _ = app.action("set_view", json!({"view": "lookup"}));

    // ---------- W-13 原子保存 ----------
    let s = app.state().unwrap_or_default();
    let c = slot_by_path(&s, &d.c);
    let mut bad_reads = Vec::new();
    for i in 0..30 {
        let on = i % 2 == 1;
        let _ = app.action("set_dict_enabled", json!({"slot": sid(&c), "enabled": on}));
        let text = read_settings(t);
        let f = file_dicts(&text);
        let in_file = f.iter().find(|x| x.0 == lower(&d.c)).map(|x| x.1);
        if !text.contains("[[dict]]") || in_file != Some(on) {
            bad_reads.push(i);
        }
    }
    let _ = app.idle();
    r.check("W-13", bad_reads.is_empty(), format!("连续 30 次启用 / 停用,每次读到的文件都完整且与状态一致(不一致的:{bad_reads:?})"));
    r.check("W-13", !t.join("config").join("settings.toml.tmp").exists(), "结束后没有 .tmp");
    // 把 settings.toml 换成同名文件夹
    let saved = read_settings(t);
    let sp = settings_path(t);
    let _ = fs::remove_file(&sp);
    fs::create_dir_all(&sp).unwrap();
    let _ = app.action("set_dict_enabled", json!({"slot": sid(&c), "enabled": false}));
    let s = app.state().unwrap_or_default();
    r.check(
        "W-13",
        s["status"].as_str().is_some_and(|x| x.starts_with("设置没有保存:")) && !s["settings"]["last_save_error"].is_null(),
        format!("状态栏 {},last_save_error {}", s["status"], s["settings"]["last_save_error"]),
    );
    r.check("W-13", app.lookup("apple").is_ok(), "程序照常工作");
    let _ = fs::remove_dir_all(&sp);
    fs::write(&sp, saved).unwrap();
    let _ = app.action("set_dict_enabled", json!({"slot": sid(&c), "enabled": true}));
    let s = app.state().unwrap_or_default();
    r.check("W-13", s["settings"]["last_save_error"].is_null(), "换回文件后保存成功,错误清掉");

    // ---------- W-09 重启后保持 ----------
    let s = app.state().unwrap_or_default();
    let l = slot_by_path(&s, &d.l);
    let _ = app.action("set_dict_invert", json!({"slot": sid(&l), "on": true}));
    let _ = app.action("set_capture", json!({"interval_ms": 400}));
    let before = app.state().unwrap_or_default();
    let summary = |s: &Value| {
        json!({
            "order": state_order(s),
            "enabled": list(s).iter().map(|d| d["enabled"].clone()).collect::<Vec<_>>(),
            "invert": list(s).iter().map(|d| d["invert_dark"].clone()).collect::<Vec<_>>(),
            "theme": s["theme"]["number"],
            "capture": [s["capture"]["enabled"].clone(), s["capture"]["interval_ms"].clone()],
        })
    };
    let want = summary(&before);
    r.ok("W-09", app.quit(t));
    let app = App::launch(t);
    match wait_ready(&app, 60_000) {
        Ok(s) => {
            let got = summary(&s);
            r.check("W-09", got == want, format!("退出前 {want}\n  重启后 {got}"));
            r.check("W-09", !t.join("config").join("settings.toml.tmp").exists(), "目录里没有 settings.toml.tmp");
            save("state-restart.json", &pretty(&s));
        }
        Err(e) => r.fail("W-09", e),
    }
    let _ = app.quit(t);

    // ---------- A-03 ----------
    let after_dicts = ui::snapshot::take(&realdict::dicts_dir());
    let diff = ui::snapshot::diff(&before_dicts, &after_dicts);
    r.check("A-03", diff.is_empty(), format!("词典目录 {} 项前后一致 {diff:?}", before_dicts.files.len()));
    drop(tmp);
    users.after(&mut r);
    r.finish();
}

/// 截图里不同颜色的个数(粗略:每隔 7 个像素取一个)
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

/// 读某个词典框架的 `filter`(html 的和第一张图片的)。`target` 为 `main` 或 `popup:<编号>`
fn invert_script(key: u64) -> String {
    format!(
        "var f = document.querySelector('section.qy-dict[data-dict=\"{key}\"] iframe'); \
         var d = f && f.contentDocument; if (!d || !d.documentElement) return null; \
         var img = d.querySelector('img'); \
         return [getComputedStyle(d.documentElement).filter, img ? getComputedStyle(img).filter : null];"
    )
}

fn eval_in(app: &App, target: &str, script: &str) -> Result<Value, String> {
    let r = app.post("/eval", json!({"script": script, "target": target, "timeout_ms": 10000}))?;
    if r["ok"] == json!(true) { Ok(r["value"].clone()) } else { Err(format!("脚本出错: {}", r["error"])) }
}

/// 等到某个框架的 html 滤镜含(或不含)`invert`
fn wait_filter(app: &App, target: &str, key: u64, inverted: bool, timeout: Duration) -> Value {
    let start = Instant::now();
    let mut last = Value::Null;
    while start.elapsed() < timeout {
        if let Ok(v) = eval_in(app, target, &invert_script(key)) {
            last = v.clone();
            // 页面正在重新载入时框架还没有内容(null),接着等
            let has = v[0].as_str().map(|f| f.contains("invert"));
            if has == Some(inverted) {
                return v;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    last
}

fn invert_checks(app: &App, r: &mut Report, d: &Dicts, t: &Path) {
    let _ = app.action("set_theme", json!({"preset": 4}));
    let s = app.state().unwrap_or_default();
    let l = slot_by_path(&s, &d.l);
    r.ok("W-17", app.action("set_dict_invert", json!({"slot": sid(&l), "on": true})));
    let s = app.state().unwrap_or_default();
    let l = slot_by_path(&s, &d.l);
    r.check("W-17", l.as_ref().is_some_and(|l| l["invert_dark"] == true), "状态里 L 的 invert_dark 为真");
    let f = file_dicts(&read_settings(t));
    r.check("W-17", f.iter().any(|x| x.0 == lower(&d.l) && x.2), "settings.toml 里 L 那一条 invert_dark = true");
    let Some(lkey) = l.as_ref().and_then(|l| l["key"].as_u64()) else {
        r.fail("W-17", "L 没有编号");
        return;
    };
    if r.ok("W-17", app.lookup("apple")).is_none() {
        return;
    }
    let v = wait_filter(app, "main", lkey, true, Duration::from_secs(10));
    let html_ok = v[0].as_str().is_some_and(|f| f.contains("invert(1)"));
    let img_ok = v[1].is_null() || v[1].as_str().is_some_and(|f| f.contains("invert(1)"));
    r.check("W-17", html_ok && img_ok, format!("主题 04:L 框架 html 和图片的 filter {v}"));
    if v[1].is_null() {
        r.note("W-17", "apple 的朗文词条里没有图片,图片的再反转由 M-07 看");
    }
    for x in list(&s).iter().filter(|x| x["kind"] == "local" && x["key"].as_u64().is_some_and(|k| k != lkey)) {
        let k = x["key"].as_u64().unwrap();
        let v = eval_in(app, "main", &invert_script(k)).unwrap_or_default();
        r.check("W-17", v.is_null() || v[0] == "none", format!("{} 没开反色:filter {v}", dict_name(x)));
    }
    let _ = app.action("set_theme", json!({"preset": 9}));
    let v = wait_filter(app, "main", lkey, false, Duration::from_secs(10));
    r.check("W-17", v[0] == "none", format!("换到主题 09:L 的 filter {v}"));
    let _ = app.action("set_theme", json!({"preset": 4}));
    let v = wait_filter(app, "main", lkey, true, Duration::from_secs(10));
    r.check("W-17", v[0].as_str().is_some_and(|f| f.contains("invert")), format!("换回 04:又反色 {v}"));

    // 取词框里同样
    match app.action("popup", json!({"text": "went"})) {
        Ok(_) => {
            let shown = app.wait_state(Duration::from_secs(10), |s| {
                s["popups"].as_array().and_then(|a| a.last()).is_some_and(|p| p["visible"] == true && p["word"] == "went")
            });
            match shown {
                Ok(s) => {
                    let id = s["popups"].as_array().unwrap().last().unwrap()["id"].as_u64().unwrap();
                    let target = format!("popup:{id}");
                    let v = wait_filter(app, &target, lkey, true, Duration::from_secs(10));
                    r.check("W-17", v[0].as_str().is_some_and(|f| f.contains("invert")), format!("取词框里 L 的 filter {v}"));
                }
                Err(e) => r.fail("W-17", format!("取词框没有显示:{e}")),
            }
        }
        Err(e) => r.fail("W-17", e),
    }
    let e = app.action("set_dict_invert", json!({"slot": sid(&online_slot(&s)), "on": true}));
    r.check("W-17", e.as_ref().is_err_and(|e| e.contains("HTTP 409")), format!("Bing 不能反色:{e:?}"));
}

// ---------------- 单独启动的几种情况 ----------------

/// W-10 坏的设置文件、W-11 无效值、W-12 命令行模式、W-18 没有可用词典的提示、W-04 的索引写不进去
#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage5_startup_cases() {
    let users = ui::UserDirs::before();
    let mut r = report("startup-cases");
    let d = dicts();

    // ---------- W-10 坏的设置文件 ----------
    // 设置文件读不出来时用默认设置启动,而调试接口只由设置文件打开(架构文档 7.5.1,只有这一个开关),
    // 所以这次启动没有调试接口:程序部分只能从外面看(照常运行、文件逐字节不变),
    // 状态栏的提示和"改动后不写回"由人工测试 M-11 确认,判定逻辑由 A-07 覆盖。
    {
        let tmp = Tmp::new("stage5-badfile");
        let t = tmp.path();
        write_settings(t, "theme = [
", &[]);
        let bytes = fs::read(settings_path(t)).unwrap();
        let mut p = ui::spawn(&[("QINGYU_DATA_DIR", t)], &t.join("app.log"));
        std::thread::sleep(Duration::from_secs(6));
        r.check("W-10", !p.exited(), "坏的设置文件:程序照常启动,没有退出");
        r.check("W-10", fs::read(settings_path(t)).unwrap() == bytes, "运行中 settings.toml 逐字节不变");
        r.check("W-10", !t.join("cache").join("debug-endpoint.json").exists(), "调试接口没有打开(默认设置里是关的)");
        r.note("W-10", "状态栏的提示、改动后不写回:见 M-11");
        p.kill();
        r.check("W-10", fs::read(settings_path(t)).unwrap() == bytes, "退出后 settings.toml 逐字节不变");
    }

    // ---------- W-11 无效值 ----------
    {
        let tmp = Tmp::new("stage5-invalid");
        let t = tmp.path();
        ui::prebuild(std::slice::from_ref(&d.c), &t.join("cache").join("index"));
        let upper = PathBuf::from(d.c.display().to_string().to_uppercase());
        write_settings(t, "theme = 25\ncapture_interval_ms = 50\n", &[Entry::Local(&d.c), Entry::Local(&upper)]);
        let bytes = fs::read(settings_path(t)).unwrap();
        let app = App::launch(t);
        if let Some(s) = r.ok("W-11", wait_ready(&app, 30_000)) {
            r.check("W-11", s["theme"]["number"] == 9, format!("主题 {}", s["theme"]["number"]));
            r.check("W-11", s["capture"]["interval_ms"] == 300, format!("间隔 {}", s["capture"]["interval_ms"]));
            let locals = list(&s).iter().filter(|x| x["kind"] == "local").count();
            r.check("W-11", locals == 1, format!("C 只有一个槽位({locals})"));
            r.check(
                "W-11",
                s["status"].as_str().is_some_and(|x| x.contains("设置里有 3 处无效的值,已改正")),
                format!("状态栏:{}", s["status"]),
            );
            r.check("W-11", fs::read(settings_path(t)).unwrap() == bytes, "下一次改动之前文件不重写");
            let _ = app.action("set_capture", json!({"enabled": false}));
            let text = read_settings(t);
            r.check(
                "W-11",
                text.contains("theme = 9") && text.contains("capture_interval_ms = 300") && file_dicts(&text).len() == 2,
                "改动之后文件里是改正后的值(C 一条、Bing 一条)",
            );
        }
        let _ = app.quit(t);
    }

    // ---------- W-12 命令行模式 ----------
    {
        let tmp = Tmp::new("stage5-cmdline");
        let t = tmp.path();
        ui::prebuild(std::slice::from_ref(&d.c), &t.join("cache").join("index"));
        write_settings(t, "theme = 9\n", &[Entry::Local(&d.l), Entry::Local(&d.o), Entry::Local(&d.c)]);
        let bytes = fs::read(settings_path(t)).unwrap();
        let app = App::launch_args(t, &[d.c.as_os_str()]);
        if let Some(s) = r.ok("W-12", wait_ready(&app, 30_000)) {
            let order = state_order(&s);
            r.check("W-12", order.len() == 2 && order[0] == lower(&d.c) && order[1].starts_with("online:"), format!("只有 C 和 Bing:{order:?}"));
            r.check("W-12", s["settings"]["persist"] == false, "persist 假");
            let c = slot_by_path(&s, &d.c);
            let _ = app.action("set_dict_enabled", json!({"slot": sid(&c), "enabled": false}));
            let _ = app.action("move_dict", json!({"slot": sid(&c), "to": 1}));
            let _ = app.action("add_dicts", json!({"paths": [d.k.display().to_string()]}));
            let _ = wait_ready(&app, 30_000);
            r.check("W-12", fs::read(settings_path(t)).unwrap() == bytes, "停用、移动、添加之后 settings.toml 逐字节不变");
        }
        let _ = app.quit(t);

        // 原本没有 settings.toml:也不会生成(调试接口靠命令行之外的办法打不开,所以只看文件)
        let tmp2 = Tmp::new("stage5-cmdline-nofile");
        let t2 = tmp2.path();
        let mut p = ui::spawn_args(&[("QINGYU_DATA_DIR", t2)], &[d.c.as_os_str()], &t2.join("app.log"));
        std::thread::sleep(Duration::from_secs(5));
        r.check("W-12", !settings_path(t2).exists(), "测试目录里原本没有 settings.toml 时也不会生成");
        p.kill();
    }

    // ---------- W-18 没有可用词典时的提示 ----------
    {
        let tmp = Tmp::new("stage5-welcome");
        let t = tmp.path();
        ui::prebuild(std::slice::from_ref(&d.c), &t.join("cache").join("index"));
        write_settings(t, "theme = 9\n", &[]);
        let app = App::launch(t);
        let _ = wait_ready(&app, 30_000);
        let body = "return document.body ? document.body.innerText.trim() : null;";
        let button = "var b = document.querySelector('[data-settings]'); return b ? [b.textContent, b.dataset.settings] : null;";
        let text = wait_text(&app, body, "还没有词典");
        r.check("W-18", text.contains("还没有词典"), format!("没有词典:{text}"));
        let b = app.eval(button).unwrap_or_default();
        r.check("W-18", b == json!(["添加词典", "dicts"]), format!("按钮 {b}"));
        let _ = app.eval("document.querySelector('[data-settings]').click(); return true;");
        let s = app.wait_state(Duration::from_secs(5), |s| s["view"] == "settings/dicts");
        r.check("W-18", s.is_ok(), format!("点击按钮进入 设置 · 词典:{:?}", s.map(|s| s["view"].clone())));
        let _ = app.action("set_view", json!({"view": "lookup"}));

        let _ = app.action("add_dicts", json!({"paths": [d.c.display().to_string()]}));
        let s = wait_ready(&app, 30_000).unwrap_or_default();
        let c = slot_by_path(&s, &d.c);
        let _ = app.action("set_dict_enabled", json!({"slot": sid(&c), "enabled": false}));
        let text = wait_text(&app, body, "没有启用的词典");
        let b = app.eval(button).unwrap_or_default();
        r.check("W-18", text.contains("没有启用的词典") && b == json!(["去设置", "dicts"]), format!("全部停用:{text} {b}"));

        let _ = app.action("remove_dict", json!({"slot": sid(&c)}));
        let _ = app.action("add_dicts", json!({"paths": [t.join("不存在.mdx").display().to_string()]}));
        let _ = wait_ready(&app, 30_000);
        let text = wait_text(&app, body, "词典都打不开");
        let b = app.eval(button).unwrap_or_default();
        r.check("W-18", text.contains("词典都打不开") && b == json!(["去设置", "dicts"]), format!("只有打不开的:{text} {b}"));
        if let Ok((png, _, _)) = app.screenshot("main") {
            save("welcome-all-failed.png", &png);
        }
        let _ = app.quit(t);
    }

    // ---------- W-04 最后一行:索引写不进去 ----------
    {
        let tmp = Tmp::new("stage5-index-write");
        let t = tmp.path();
        fs::create_dir_all(t.join("cache")).unwrap();
        fs::write(t.join("cache").join("index"), b"occupied").unwrap();
        write_settings(t, "theme = 9\n", &[Entry::Local(&d.c)]);
        let app = App::launch(t);
        if let Some(s) = r.ok("W-04", wait_ready(&app, 30_000)) {
            let c = slot_by_path(&s, &d.c);
            let kind = c.as_ref().map(|c| c["error_kind"].clone());
            r.check(
                "W-04",
                kind == Some(json!("index_write")),
                format!("缓存目录里 index 被同名文件占着:{kind:?} {:?}", c.as_ref().map(|c| c["error_detail"].clone())),
            );
        }
        let _ = app.quit(t);
    }

    users.after(&mut r);
    r.finish();
}

fn wait_text(app: &App, script: &str, want: &str) -> String {
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(v) = app.eval(script) {
            last = v.as_str().unwrap_or("").to_string();
            if last.contains(want) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    last
}

// ---------------- 性能(T 组) ----------------

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

/// 发一个会让当前词重查的操作,量到新页面加载完的毫秒数
fn timed_requery(app: &App, name: &str, body: Value) -> Result<f64, String> {
    let start = Instant::now();
    let r = app.action(name, body)?;
    let q = r["query"].as_u64().ok_or_else(|| format!("{name} 没有重查当前词:{r}"))?;
    app.post("/wait", json!({"until": "page_ready", "query": q, "timeout_ms": 20000}))?;
    Ok(start.elapsed().as_secs_f64() * 1000.)
}

/// 用发布构建跑:cargo test --release -p app --test stage5_ui -- --ignored --test-threads=1 stage5_perf
#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn stage5_perf() {
    let mut r = report("perf");
    let d = dicts();
    r.note("T", if cfg!(debug_assertions) { "调试构建(阈值按发布构建定,这里的数字只作参考)" } else { "发布构建" });

    // ---------- T-01 启用 / 停用 / 移动 ----------
    {
        let tmp = Tmp::new("stage5-perf-t01");
        let t = tmp.path();
        ui::prebuild(&[d.l.clone(), d.o.clone(), d.c.clone()], &t.join("cache").join("index"));

        write_settings(t, "theme = 9\n", &[Entry::Local(&d.l), Entry::Local(&d.o), Entry::Local(&d.c)]);
        let app = App::launch(t);
        let _ = wait_ready(&app, 60_000);
        let _ = went(&app);
        let s = app.state().unwrap_or_default();
        let o = sid(&slot_by_path(&s, &d.o));
        let c = sid(&slot_by_path(&s, &d.c));
        let (mut toggle, mut moves) = (Vec::new(), Vec::new());
        for i in 0..10 {
            if let Some(ms) = r.ok("T-01", timed_requery(&app, "set_dict_enabled", json!({"slot": o, "enabled": i % 2 == 1}))) {
                toggle.push(ms);
            }
            let _ = app.idle();
            if let Some(ms) = r.ok("T-01", timed_requery(&app, "move_dict", json!({"slot": c, "to": if i % 2 == 0 { 0 } else { 2 }}))) {
                moves.push(ms);
            }
            let _ = app.idle();
        }
        let (mt, mm) = (median(toggle.clone()), median(moves.clone()));
        r.note("T-01", format!("启用 / 停用:{toggle:.0?},中位数 {mt:.0?} 毫秒"));
        r.note("T-01", format!("移动:{moves:.0?},中位数 {mm:.0?} 毫秒"));
        r.check("T-01", mt.is_some_and(|m| m <= 500.) && mm.is_some_and(|m| m <= 500.), "中位数 ≤ 500 毫秒(估计阈值)");

        let _ = app.quit(t);
    }

    // ---------- T-02、T-04 朗文没有索引:建索引到可用;建索引期间界面不卡 ----------
    {
        let tmp = Tmp::new("stage5-perf-t02");
        let t = tmp.path();
        ui::prebuild(std::slice::from_ref(&d.c), &t.join("cache").join("index"));
        write_settings(t, "theme = 9\n", &[Entry::Local(&d.c)]);
        let app = App::launch(t);
        let _ = wait_ready(&app, 60_000);
        let _ = app.action("add_dicts", json!({"paths": [d.l.display().to_string()]}));
        let mut rtts = Vec::new();
        let start = Instant::now();
        let last = loop {
            let t0 = Instant::now();
            let s = app.get("/state?candidates=0").unwrap_or_default();
            rtts.push(t0.elapsed().as_secs_f64() * 1000.);
            let x = slot_by_path(&s, &d.l).unwrap_or_default();
            if x["state"] != "loading" || start.elapsed() > Duration::from_secs(60) {
                break x;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let took = match (last["started_ms"].as_f64(), last["ready_ms"].as_f64()) {
            (Some(a), Some(b)) => Some(b - a),
            _ => None,
        };
        r.note("T-02", format!("朗文 5++(MDX 190 MB + MDD 1.3 GB)从添加到可用:{took:.0?} 毫秒,状态 {}", last["state"]));
        r.check("T-02", last["state"] == "ready" && took.is_some_and(|ms| ms <= 3000.), "≤ 3 秒(估计阈值)");
        // 最后一次是建完之后取的,不算
        rtts.pop();
        let max = rtts.iter().cloned().fold(0., f64::max);
        r.note("T-04", format!("建索引期间取了 {} 次状态,最长往返 {max:.0} 毫秒,中位数 {:.0?}", rtts.len(), median(rtts.clone())));
        r.check("T-04", rtts.len() >= 5 && max <= 100., "至少 5 个样本,最长往返 ≤ 100 毫秒(估计阈值)");
        let _ = app.quit(t);
    }

    // ---------- T-03 7 本词典同时启动 ----------
    {
        let tmp = Tmp::new("stage5-perf-t03");
        let t = tmp.path();
        let files: Vec<PathBuf> =
            realdict::all_dict_files().into_iter().filter(|f| f.to_lowercase().ends_with(".mdx")).take(7).map(|f| realdict::dict_path(&f)).collect();
        ui::prebuild(&files, &t.join("cache").join("index"));
        let entries: Vec<Entry> = files.iter().map(|p| Entry::Local(p)).collect();
        write_settings(t, "theme = 9\n", &entries);
        let app = App::launch(t);
        match wait_ready(&app, 60_000) {
            Ok(s) => {
                let last = list(&s).iter().filter_map(|x| x["ready_ms"].as_f64()).fold(0., f64::max);
                let welcome = s["timings"]["startup"]["welcome_ready_ms"].as_f64();
                r.note("T-03", format!("{} 本:最后一本打开完成 {last:.0} 毫秒(距进程创建),提示页显示 {welcome:.0?} 毫秒", files.len()));
                r.check("T-03", last <= 2000. && welcome.is_some_and(|w| w <= 2000.), "≤ 2 秒(估计阈值)");
                save("perf-state-t03.json", &pretty(&s));
            }
            Err(e) => r.fail("T-03", e),
        }
        let _ = app.quit(t);
    }
    r.finish();
}
