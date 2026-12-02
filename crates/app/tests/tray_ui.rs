//! 托盘与图标验收:A-02、A-03(每次 `cargo test` 都跑),W-01 ~ W-14(第 2 层,会启动程序窗口)。
//!
//!   cargo test -p app --test tray_ui -- --ignored --test-threads=1
//!
//! 只向程序的窗口发与真实操作走同一条路的消息(`WM_CLOSE`、托盘回调、菜单命令),不操控鼠标键盘;
//! 测试模式下程序不抢前台,也不弹首次关闭的通知。

mod ui;

use std::path::{Path, PathBuf};
use std::time::Duration;

use platform::probe;
use platform::tray::{ICON_UID, TRAY_CLASS, WM_TRAY_CALLBACK, window_title};
use serde_json::{Value, json};
use ui::{App, Report, Tmp, system};

const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const NIN_SELECT: isize = 0x0400;
const CMD_SHOW: usize = 1;
const CMD_CAPTURE: usize = 2;
const CMD_QUIT: usize = 3;

const APP_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
const TRAY_SIZES: [u32; 6] = [16, 20, 24, 32, 40, 48];

fn icons_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join("icons")
}

/// ICO 文件头里各张图的边长
fn ico_sizes(path: &Path) -> Vec<u32> {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("读 {}: {e}", path.display()));
    assert!(b.len() >= 6 && b[0..4] == [0, 0, 1, 0], "{} 不是 ICO", path.display());
    let n = u16::from_le_bytes([b[4], b[5]]) as usize;
    (0..n)
        .map(|i| {
            let e = &b[6 + i * 16..6 + (i + 1) * 16];
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            assert!(off + size <= b.len(), "{} 第 {i} 张越界", path.display());
            assert_eq!(&b[off..off + 8], b"\x89PNG\r\n\x1a\n", "{} 第 {i} 张不是 PNG", path.display());
            if e[0] == 0 { 256 } else { u32::from(e[0]) }
        })
        .collect()
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v
}

/// A-02:图标文件含规定的尺寸。
#[test]
fn a02_icon_files() {
    assert_eq!(sorted(ico_sizes(&icons_dir().join("qingyu.ico"))), APP_SIZES);
    assert_eq!(sorted(ico_sizes(&icons_dir().join("tray-dark.ico"))), TRAY_SIZES);
    assert_eq!(sorted(ico_sizes(&icons_dir().join("tray-light.ico"))), TRAY_SIZES);
}

/// A-03:构建出的程序里有图标组 1、2、3,版本信息,清单只有一份。
#[test]
fn a03_exe_resources() {
    let exe = ui::exe();
    let res = probe::ExeResources::open(&exe).expect("按数据文件载入 qingyu.exe");
    assert_eq!(res.icon_group_sizes(1).map(sorted), Some(APP_SIZES.to_vec()), "图标组 1");
    assert_eq!(res.icon_group_sizes(2).map(sorted), Some(TRAY_SIZES.to_vec()), "图标组 2");
    assert_eq!(res.icon_group_sizes(3).map(sorted), Some(TRAY_SIZES.to_vec()), "图标组 3");
    assert_eq!(res.manifest_count(), 1, "清单只有 gpui 的那一份");

    // 版本信息用系统的读法(与资源管理器的"详细信息"、任务管理器一致)
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; $v = (Get-Item -LiteralPath '{}').VersionInfo; \
         ConvertTo-Json -Compress @{{d=$v.FileDescription; p=$v.ProductName; f=$v.FileVersion}}",
        exe.display()
    );
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).expect("版本信息");
    assert_eq!(v["d"], "轻语词典");
    assert_eq!(v["p"], "轻语词典");
    assert_eq!(v["f"], env!("CARGO_PKG_VERSION"));
}

// ================ 第 2 层 ================

fn tray_hwnd(s: &Value) -> isize {
    s["tray"]["hwnd"].as_i64().unwrap_or(0) as isize
}

fn main_hwnd(s: &Value) -> isize {
    s["window"]["hwnd"].as_i64().unwrap_or(0) as isize
}

fn visible(s: &Value) -> bool {
    s["window"]["visible"] == json!(true)
}

fn wait(app: &App, what: &str, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(5), f).map_err(|e| format!("{what}:{e}"))
}

/// 测试目录的快照,去掉第一个实例正常写的东西(WebView2 数据、它自己的日志)
fn snapshot_static(t: &Path) -> ui::snapshot::Snapshot {
    let mut s = ui::snapshot::take(t);
    s.files.retain(|k, _| !k.starts_with(r"cache\webview") && k != "app.log");
    s
}

fn settings_text(t: &Path) -> String {
    std::fs::read_to_string(t.join("config").join("settings.toml")).unwrap_or_default()
}

/// 启动一个测试实例(一本小词典,开着调试接口)
fn launch(t: &Path) -> App {
    let dict = realdict::dict_path(realdict::dicts::UTRW);
    ui::prebuild(std::slice::from_ref(&dict), &t.join("cache").join("index"));
    ui::write_settings(
        &t.join("config").join("settings.toml"),
        std::slice::from_ref(&dict),
        "developer_mode = true\ndebug_api = true\n",
    );
    let app = App::launch(t);
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 20000}));
    app
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn tray_test_mode() {
    ui::require_dicts();
    let mine = std::process::id();
    let user_pids = |all: &[system::Proc]| -> Vec<u32> {
        let mut v: Vec<u32> = all
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case("qingyu.exe") && p.pid != mine && !p.cmdline.contains("qingyu-tests"))
            .map(|p| p.pid)
            .collect();
        v.sort_unstable();
        v
    };
    let user_before = user_pids(&system::processes());

    let mut r = Report::new_in("tray", "托盘与图标 ", "test-mode");
    let tmp = Tmp::new("tray-a");
    let t = tmp.path();
    let mut app = launch(t);
    let pid = app.proc.pid;
    let Some(s0) = r.ok("W-14", app.state()) else {
        r.finish();
        return;
    };
    ui::save_in("tray", "state-start.json", &serde_json::to_vec_pretty(&s0).unwrap());
    let (main, tray) = (main_hwnd(&s0), tray_hwnd(&s0));
    let key = s0["instance"]["key"].as_str().unwrap_or("").to_string();

    // W-01
    r.check("W-01", s0["tray"]["present"] == json!(true), format!("tray.present 为真({})", s0["tray"]));
    let found = probe::find_window(TRAY_CLASS, &window_title(&key));
    r.check("W-01", found == Some(tray) && tray != 0, format!("按类名和标题找到的托盘窗口 {found:?} 与状态里的 {tray} 相同"));
    r.check("W-01", probe::icon_registered(tray, ICON_UID), "Shell_NotifyIconGetRect 成功(资源管理器登记了图标)");
    let tip = s0["tray"]["tooltip"].as_str().unwrap_or("");
    r.check("W-01", tip.starts_with("轻语词典(测试模式)"), format!("提示文字 {tip:?}"));
    r.check("W-01", ["dark", "light"].contains(&s0["tray"]["icon"].as_str().unwrap_or("")), format!("图标 {}", s0["tray"]["icon"]));

    // W-02
    let (big, small) = probe::class_icons(main);
    let (bs, ss) = (probe::icon_size(big), probe::icon_size(small));
    r.check("W-02", big != 0, format!("主窗口的窗口类有大图标,尺寸 {bs:?}"));
    r.note("W-02", format!("小图标句柄 {small:#x},尺寸 {ss:?}(为 0 时系统从大图标的资源里挑小尺寸,见 X3)"));

    // W-14
    for k in ["visible", "hwnd"] {
        r.check("W-14", !s0["window"][k].is_null(), format!("window.{k} = {}", s0["window"][k]));
    }
    r.check("W-14", visible(&s0), "启动后主窗口可见");
    for k in ["present", "hwnd", "uid", "tooltip", "icon", "added", "menu", "hint"] {
        r.check("W-14", !s0["tray"][k].is_null(), format!("tray.{k} = {}", s0["tray"][k]));
    }
    for k in ["key", "activations", "last_args"] {
        r.check("W-14", !s0["instance"][k].is_null(), format!("instance.{k} = {}", s0["instance"][k]));
    }
    let outer0 = s0["window"]["outer"].clone();

    // W-03
    probe::post(main, WM_CLOSE, 0, 0);
    match wait(&app, "关闭后主窗口隐藏", |s| !visible(s)) {
        Ok(s) => {
            r.check("W-03", !app.proc.exited(), format!("进程 {pid} 仍在运行"));
            r.check("W-03", !s["window"].is_null(), "window 不是 null");
            r.check("W-03", s["tray"]["present"] == json!(true), "托盘图标仍在");
            let shot = app.screenshot("main");
            r.check("W-03", matches!(&shot, Err(e) if e.contains("409")), format!("隐藏时截主窗口回 409:{:?}", shot.err()));
            // W-05
            r.check("W-05", s["tray"]["hint"] == json!({"count": 1, "displayed": false}), format!("hint = {}", s["tray"]["hint"]));
            r.check("W-05", settings_text(t).contains("tray_hint_shown = true"), "设置文件里 tray_hint_shown = true");
        }
        Err(e) => r.fail("W-03", e),
    }

    // W-04:隐藏时取词照常
    match app.action("popup", json!({"text": "apple"})) {
        Ok(_) => {
            let shown = wait(&app, "取词框显示", |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == json!(true))));
            r.check("W-04", shown.is_ok(), format!("主窗口隐藏时 popup 弹出了取词框:{:?}", shown.as_ref().err()));
            let _ = app.action("pin_popup", json!({}));
        }
        Err(e) => r.fail("W-04", e),
    }

    // W-06:托盘左键
    probe::post(tray, WM_TRAY_CALLBACK, 0, NIN_SELECT | ((ICON_UID as isize) << 16));
    match wait(&app, "托盘左键后主窗口显示", visible) {
        Ok(s) => {
            r.check("W-06", s["window"]["minimized"] == json!(false), "不是最小化");
            r.check("W-06", s["window"]["outer"] == outer0, format!("位置和大小与隐藏前相同:{} / {}", s["window"]["outer"], outer0));
        }
        Err(e) => r.fail("W-06", e),
    }
    probe::minimize(main);
    let _ = wait(&app, "最小化", |s| s["window"]["minimized"] == json!(true));
    probe::post(tray, WM_TRAY_CALLBACK, 0, NIN_SELECT | ((ICON_UID as isize) << 16));
    let restored = wait(&app, "最小化后托盘左键恢复", |s| visible(s) && s["window"]["minimized"] == json!(false));
    r.check("W-06", restored.is_ok(), format!("最小化后再单击托盘图标,窗口恢复:{:?}", restored.err()));
    // 第二次关闭不再提示
    probe::post(main, WM_CLOSE, 0, 0);
    if let Ok(s) = wait(&app, "第二次关闭", |s| !visible(s)) {
        r.check("W-05", s["tray"]["hint"]["count"] == json!(1), "第二次关闭后 hint.count 仍为 1");
    }

    // W-07:菜单命令
    probe::post(tray, WM_COMMAND, CMD_SHOW, 0);
    r.check("W-07", wait(&app, "显示主窗口", visible).is_ok(), "\"显示主窗口\"命令显示了主窗口");
    probe::post(tray, WM_COMMAND, CMD_CAPTURE, 0);
    match wait(&app, "取词打开", |s| s["tray"]["menu"][1]["checked"] == json!(true)) {
        Ok(s) => {
            r.check("W-07", s["tray"]["tooltip"] == json!("轻语词典(测试模式)"), format!("提示文字 {}", s["tray"]["tooltip"]));
            r.check("W-07", settings_text(t).contains("capture_enabled = true"), "设置文件里 capture_enabled = true");
        }
        Err(e) => r.fail("W-07", e),
    }
    probe::post(tray, WM_COMMAND, CMD_CAPTURE, 0);
    match wait(&app, "取词关闭", |s| s["tray"]["menu"][1]["checked"] == json!(false)) {
        Ok(s) => {
            r.check("W-07", s["tray"]["tooltip"] == json!("轻语词典(测试模式) · 取词已关闭"), format!("提示文字 {}", s["tray"]["tooltip"]));
            r.check("W-07", settings_text(t).contains("capture_enabled = false"), "设置文件里 capture_enabled = false");
        }
        Err(e) => r.fail("W-07", e),
    }

    // 第 5 阶段回归时 W-07 / W-10 起偶发失败(程序已经没了),临时目录随后被删、日志找不到;
    // 先把程序的日志留一份,下次再出现时能看到它最后做了什么
    let _ = std::fs::copy(t.join("app.log"), ui::out_dir_in("tray").join("app-a-before-w10.log"));
    // W-10:同一数据目录再启动一次(主窗口先隐藏)
    probe::post(main, WM_CLOSE, 0, 0);
    let _ = wait(&app, "隐藏", |s| !visible(s));
    let other = Tmp::new("tray-logs");
    let before = snapshot_static(t);
    let mut second = ui::spawn(&[("QINGYU_DATA_DIR", t)], &other.path().join("second.log"));
    let ended = second.wait_exit(Duration::from_secs(5));
    let code = second.exit_code();
    r.check("W-10", ended && code == Some(0), format!("第二个进程 5 秒内结束,退出码 {code:?}"));
    match wait(&app, "再次启动后主窗口显示", |s| visible(s) && s["instance"]["activations"] == json!(1)) {
        Ok(s) => r.check("W-10", s["instance"]["last_args"] == json!([]), format!("last_args = {}", s["instance"]["last_args"])),
        Err(e) => r.fail("W-10", e),
    }
    let after = snapshot_static(t);
    let d = ui::snapshot::diff(&before, &after);
    r.check("W-10", d.is_empty(), format!("第二个进程没有在测试目录里写文件:{d:?}"));
    let same_dir = system::processes()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case("qingyu.exe") && p.pid != pid && p.cmdline.contains(&*t.to_string_lossy()))
        .count();
    r.note("W-10", format!("另有 {same_dir} 个命令行里带测试目录的 qingyu.exe(环境变量不在命令行里,只能看进程号)"));
    r.check("W-10", second.exited(), "第二个进程已退出");
    r.note("W-10", std::fs::read_to_string(other.path().join("second.log")).unwrap_or_default());

    // W-11:带词典路径再启动
    let arg = realdict::dict_path(realdict::dicts::C21);
    let mut third = ui::spawn_args(&[("QINGYU_DATA_DIR", t)], &[arg.as_os_str()], &other.path().join("third.log"));
    let ended = third.wait_exit(Duration::from_secs(5));
    let code = third.exit_code();
    r.check("W-11", ended && code == Some(0), format!("带路径的第二个进程 5 秒内结束,退出码 {code:?}"));
    match wait(&app, "带路径再次启动", |s| s["instance"]["activations"] == json!(2)) {
        Ok(s) => {
            r.check("W-11", s["instance"]["last_args"] == json!([arg.display().to_string()]), format!("last_args = {}", s["instance"]["last_args"]));
            r.check("W-11", s["status"].as_str().unwrap_or("").contains("已在运行"), format!("状态文字 {}", s["status"]));
            r.check("W-11", s["dicts"].as_array().map(Vec::len) == s0["dicts"].as_array().map(Vec::len), "词典列表不变");
        }
        Err(e) => r.fail("W-11", e),
    }

    // W-12:另一个测试目录的实例、一个正常模式的实例同时运行
    let tmp_b = Tmp::new("tray-b");
    let app_b = launch(tmp_b.path());
    let normal = Tmp::new("tray-normal");
    let (appdata, local) = (normal.path().join("APPDATA"), normal.path().join("LOCALAPPDATA"));
    ui::write_settings(&appdata.join("QingYuDict").join("settings.toml"), &[], "developer_mode = false\n");
    let mut proc_n = ui::spawn(&[("APPDATA", &appdata), ("LOCALAPPDATA", &local)], &other.path().join("normal.log"));
    let key_n = platform::instance::instance_key(&appdata.join("QingYuDict"));
    let tray_n = platform::instance::find_tray(&key_n, Duration::from_secs(20));
    match (app_b.state(), tray_n) {
        (Ok(sb), Some(tn)) => {
            let tb = tray_hwnd(&sb);
            r.check("W-12", tb != 0 && tb != tray && tn != tray && tn != tb, format!("三个托盘窗口互不相同:{tray} {tb} {tn}"));
            r.check("W-12", probe::icon_registered(tb, ICON_UID) && probe::icon_registered(tn, ICON_UID), "三个实例各有托盘图标");
            r.check("W-12", sb["instance"]["activations"] == json!(0), "另一个测试实例没有被激活");
            r.check("W-12", sb["instance"]["key"] != json!(key), "实例标识不同");
        }
        (b, n) => r.fail("W-12", format!("另一个测试实例 {:?},正常模式实例的托盘 {n:?}", b.err())),
    }
    if let Ok(s) = app.state() {
        r.check("W-12", s["instance"]["activations"] == json!(2), "第一个实例没有被另外两个激活");
    }
    // 窗口标题(任务栏按钮的文字、Alt+Tab、任务管理器显示的都是它;用户实测 2026-11-14 发现是空的)
    // 托盘在主窗口的构造里就建好了,标题稍后才设:等一下
    system::wait_for(Duration::from_secs(5), || probe::window_titles(proc_n.pid).iter().any(|t| t == "轻语词典"));
    let titles_n = probe::window_titles(proc_n.pid);
    r.check("W-12", titles_n.iter().any(|t| t == "轻语词典"), format!("正常模式实例的主窗口标题为\"轻语词典\":{titles_n:?}"));
    let titles_a = probe::window_titles(pid);
    r.check("W-12", titles_a.iter().any(|t| t == "轻语词典(测试模式)"), format!("测试实例的主窗口标题:{titles_a:?}"));
    // 正常模式实例没有调试接口:用托盘的"退出"收尾
    if let Some(tn) = tray_n {
        probe::post(tn, WM_COMMAND, CMD_QUIT, 0);
    }
    let n_ended = proc_n.wait_exit(Duration::from_secs(10));
    r.check("W-12", n_ended, "正常模式实例收到托盘\"退出\"后结束");
    proc_n.kill();

    // W-13:资源管理器重启
    let added = app.state().ok().and_then(|s| s["tray"]["added"].as_u64()).unwrap_or(0);
    probe::post(tray, probe::taskbar_created(), 0, 0);
    let re = wait(&app, "TaskbarCreated", |s| s["tray"]["added"].as_u64() == Some(added + 1));
    r.check("W-13", re.is_ok(), format!("收到 TaskbarCreated 后 added 从 {added} 加 1:{:?}", re.err()));
    r.check("W-13", probe::icon_registered(tray, ICON_UID), "图标仍已登记");

    // W-09:调试接口退出,另一个测试实例在主窗口隐藏时
    let sb = app_b.state().ok();
    if let Some(sb) = &sb {
        let (mb, tb) = (main_hwnd(sb), tray_hwnd(sb));
        probe::post(mb, WM_CLOSE, 0, 0);
        let _ = wait(&app_b, "隐藏", |s| !visible(s));
        let closed = app_b.quit(tmp_b.path());
        r.check("W-09", closed.is_ok(), format!("主窗口隐藏时 /debug/quit:{:?}", closed.err()));
        r.check("W-09", !probe::icon_registered(tb, ICON_UID), "托盘图标已删除");
    } else {
        r.fail("W-09", "另一个测试实例的状态读不到");
    }

    // W-08:托盘"退出"(主窗口隐藏、一个取词框已固定)
    probe::post(main, WM_CLOSE, 0, 0);
    let _ = wait(&app, "隐藏", |s| !visible(s));
    let endpoint = t.join("cache").join("debug-endpoint.json");
    probe::post(tray, WM_COMMAND, CMD_QUIT, 0);
    let ended = app.proc.wait_exit(Duration::from_secs(5));
    let code = app.proc.exit_code();
    r.check("W-08", ended && code == Some(0), format!("5 秒内进程结束,退出码 {code:?}"));
    let needle = t.to_string_lossy().to_string();
    let gone = system::wait_for(Duration::from_secs(10), || system::webviews_with(&needle).is_empty());
    r.check("W-08", gone, "10 秒内用测试目录的 WebView2 进程全部结束");
    r.check("W-08", probe::find_window(TRAY_CLASS, &window_title(&key)).is_none(), "托盘窗口已不存在");
    r.check("W-08", !probe::icon_registered(tray, ICON_UID), "Shell_NotifyIconGetRect 失败(图标已删除)");
    r.check("W-08", !endpoint.exists(), "debug-endpoint.json 已删除");
    app.proc.kill();

    // W-09:主窗口显示时 /debug/quit
    let tmp_c = Tmp::new("tray-c");
    let app_c = launch(tmp_c.path());
    let tc = app_c.state().map(|s| tray_hwnd(&s)).unwrap_or(0);
    let closed = app_c.quit(tmp_c.path());
    r.check("W-09", closed.is_ok(), format!("主窗口显示时 /debug/quit:{:?}", closed.err()));
    r.check("W-09", !probe::icon_registered(tc, ICON_UID), "托盘图标已删除");

    let user_after = user_pids(&system::processes());
    r.check("W-12", user_before == user_after, format!("用户自己的 qingyu.exe 前后不变:{user_before:?} / {user_after:?}"));
    drop((tmp, tmp_b, tmp_c, normal, other));
    r.finish();
}
