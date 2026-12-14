//! 开机自启动验收:W-01 ~ W-09(第 2 层,会启动程序窗口)。
//!
//!   tools/sandbox/run-ui-tests.ps1 -Tests autostart_ui
//!
//! `autostart_test_mode`(W-01 ~ W-06、W-09 的一部分)只用测试实例,开关只记在内存里;
//! `autostart_registry`(W-07、W-08)用正常模式、写真实的 Run 键,只能在沙盒里运行。
//! 只向程序的窗口发与真实操作走同一条路的消息(`WM_CLOSE`、托盘回调、菜单命令),不操控鼠标键盘。

mod ui;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use platform::autostart::{APPROVED_KEY, RUN_KEY, VALUE_NAME, format_value, reg};
use platform::probe;
use platform::tray::{ICON_UID, WM_TRAY_CALLBACK};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "autostart";
const WM_CLOSE: u32 = 0x0010;
const WM_COMMAND: u32 = 0x0111;
const NIN_SELECT: isize = 0x0400;
const CMD_QUIT: usize = 3;

fn in_sandbox() -> bool {
    std::env::var("USERNAME").is_ok_and(|u| u.eq_ignore_ascii_case("WDAGUtilityAccount"))
}

fn visible(s: &Value) -> bool {
    s["window"]["visible"] == json!(true)
}

fn hwnd(s: &Value, k: &str) -> isize {
    s[k]["hwnd"].as_i64().unwrap_or(0) as isize
}

fn wait(app: &App, what: &str, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
    app.wait_state(Duration::from_secs(5), f).map_err(|e| format!("{what}:{e}"))
}

fn tray_click(tray: isize) {
    probe::post(tray, WM_TRAY_CALLBACK, 0, NIN_SELECT | ((ICON_UID as isize) << 16));
}

/// 测试实例的设置(没有词典:这里不查词;取词开着,W-02 看隐藏启动时钩子装上了)
fn write_settings(t: &Path) {
    let path = t.join("config").join("settings.toml");
    std::fs::create_dir_all(path.parent().unwrap()).expect("创建配置目录");
    std::fs::write(&path, "theme = 9\ncapture_enabled = true\ndeveloper_mode = true\ndebug_api = true\n").expect("写设置");
}

/// 导出 Run 键和启用标记所在的键(W-05:前后逐字节相同)
fn export_run_keys(dir: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    for (i, k) in [RUN_KEY, APPROVED_KEY].iter().enumerate() {
        let f = dir.join(format!("export-{i}.reg"));
        let _ = std::fs::remove_file(&f);
        let _ = std::process::Command::new("reg").args(["export", &format!(r"HKCU\{k}"), &f.to_string_lossy(), "/y"]).output();
        all.extend(std::fs::read(&f).unwrap_or_default());
    }
    all
}

/// 打开关于页并截图
fn shot_about(app: &App, r: &mut Report, id: &str, name: &str) {
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.action("set_view", json!({"view": "settings/about"}));
    let _ = app.idle();
    match app.screenshot("main") {
        Ok((png, _, _)) => {
            ui::save_in(SUB, &format!("{name}.png"), &png);
            r.note(id, format!("截图 {name}.png"));
        }
        Err(e) => r.fail(id, format!("截图 {name}:{e}")),
    }
}

#[test]
#[ignore = "第 2 层:会启动程序窗口"]
fn autostart_test_mode() {
    let mut r = Report::new_in(SUB, "开机自启动 ", "test-mode");
    let logs = Tmp::new("autostart-logs");

    // 对照:同一台机器上不带 --autostart 启动时主窗口的位置和大小
    let normal = Tmp::new("autostart-normal");
    write_settings(normal.path());
    let app_n = App::launch(normal.path());
    let content_n = app_n.state().map(|s| s["window"]["content"].clone()).unwrap_or(Value::Null);
    let _ = app_n.quit(normal.path());
    r.note("W-03", format!("正常启动时 window.content = {content_n}"));

    let reg_before = export_run_keys(logs.path());

    // W-01:隐藏启动
    let tmp = Tmp::new("autostart-a");
    let t = tmp.path();
    write_settings(t);
    let fg_before = platform::screen::foreground_window();
    let started = std::time::Instant::now();
    let app = App::launch_args(t, &[OsStr::new("--autostart")]);
    let Some(s0) = r.ok("W-01", app.state()) else {
        r.finish();
        return;
    };
    r.check("W-01", started.elapsed() < Duration::from_secs(15), format!("调试接口 {:?} 内可用", started.elapsed()));
    ui::save_in(SUB, "state-autostart.json", &serde_json::to_vec_pretty(&s0).unwrap());
    let (main, tray) = (hwnd(&s0, "window"), hwnd(&s0, "tray"));
    r.check("W-01", s0["autostart"]["launched"] == json!(true), format!("autostart.launched = {}", s0["autostart"]["launched"]));
    r.check("W-01", !visible(&s0), "主窗口不可见");
    // window.active 是 gpui 的 GetActiveWindow() == 主窗口,即"本线程内的活动窗口"(隐藏窗口里的 WebView
    // 设焦点时也会变真),不是系统的前台窗口;是否抢焦点看下面的前台窗口(验收文档 W-01 的修订)
    r.note("W-01", format!("window.active = {}(本线程内的活动窗口,不作判断)", s0["window"]["active"]));
    r.check("W-01", s0["tray"]["present"] == json!(true), "托盘图标在");
    r.check("W-01", s0["tray"]["hint"]["count"] == json!(0), format!("tray.hint = {}", s0["tray"]["hint"]));
    let fg_after = platform::screen::foreground_window();
    r.check("W-01", fg_before == fg_after, format!("前台窗口不变:{fg_before:#x} / {fg_after:#x}"));
    r.check("W-01", fg_after != main, format!("前台窗口 {fg_after:#x} 不是主窗口 {main:#x}"));
    let shot = app.screenshot("main");
    r.check("W-01", matches!(&shot, Err(e) if e.contains("409")), format!("隐藏时截主窗口回 409:{:?}", shot.err()));

    // W-02:隐藏时取词照常
    r.check("W-02", s0["capture"]["enabled"] == json!(true), format!("capture.enabled = {}", s0["capture"]["enabled"]));
    r.note("W-02", format!("capture = {}", s0["capture"]));
    match app.action("popup", json!({"text": "apple"})) {
        Ok(_) => {
            let shown = app.wait_state(Duration::from_secs(10), |s| {
                s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == json!(true)))
            });
            r.check("W-02", shown.is_ok(), format!("隐藏时 popup 弹出了取词框:{:?}", shown.as_ref().err()));
            let _ = app.action("pin_popup", json!({}));
        }
        Err(e) => r.fail("W-02", e),
    }

    // W-03:第一次显示
    tray_click(tray);
    match wait(&app, "托盘左键后主窗口显示", visible) {
        Ok(s) => {
            let c = &s["window"]["content"];
            r.check("W-03", *c == content_n, format!("window.content {c} 与正常启动时 {content_n} 相同"));
            let (w, h) = (c["width"].as_f64().unwrap_or(0.), c["height"].as_f64().unwrap_or(0.));
            r.check("W-03", (w - 1100.).abs() < 1. && (h - 720.).abs() < 1., format!("内容区 {w}×{h}"));
            let _ = app.action("set_view", json!({"view": "lookup"}));
            let ready = app.wait_state(Duration::from_secs(10), |s| s["current"]["page_ready"] == json!(true));
            r.check("W-03", ready.is_ok(), format!("主窗口页面 page_ready:{:?}", ready.err()));
            match app.screenshot("main") {
                Ok((png, w, h)) => {
                    ui::save_in(SUB, "w03-first-show.png", &png);
                    r.check("W-03", w > 0 && h > 0, format!("截图 {w}×{h}(w03-first-show.png)"));
                }
                Err(e) => r.fail("W-03", e),
            }
        }
        Err(e) => r.fail("W-03", e),
    }
    probe::post(main, WM_CLOSE, 0, 0);
    match wait(&app, "关闭后隐藏", |s| !visible(s)) {
        Ok(s) => r.check("W-03", s["tray"]["hint"]["count"] == json!(1), format!("第一次真正关闭后 hint = {}", s["tray"]["hint"])),
        Err(e) => r.fail("W-03", e),
    }

    // W-04:已在运行时又以 --autostart 启动
    let act0 = app.state().map(|s| s["instance"]["activations"].clone()).unwrap_or(Value::Null);
    let mut second = ui::spawn_args(&[("QINGYU_DATA_DIR", t)], &[OsStr::new("--autostart")], &logs.path().join("second.log"));
    let ended = second.wait_exit(Duration::from_secs(5));
    let code = second.exit_code();
    r.check("W-04", ended && code == Some(0), format!("第二个进程 5 秒内结束,退出码 {code:?}"));
    std::thread::sleep(Duration::from_millis(500));
    if let Ok(s) = app.state() {
        r.check("W-04", !visible(&s), "第一个实例的主窗口仍不可见");
        r.check("W-04", s["instance"]["activations"] == act0, format!("instance.activations 不变:{} / {act0}", s["instance"]["activations"]));
    }
    let mut third = ui::spawn(&[("QINGYU_DATA_DIR", t)], &logs.path().join("third.log"));
    let _ = third.wait_exit(Duration::from_secs(5));
    r.check("W-04", wait(&app, "不带参数再启动", visible).is_ok(), "不带参数再启动一次:主窗口照旧显示");

    // W-05:测试模式只记在内存里
    match app.action("autostart_set", json!({"on": true})).and_then(|_| app.state()) {
        Ok(s) => {
            let a = &s["autostart"];
            r.check("W-05", a["state"] == json!("On") && a["store"] == json!("memory"), format!("打开后 autostart = {a}"));
            let rv = a["run_value"].as_str().unwrap_or("");
            r.check("W-05", rv.starts_with('"') && rv.ends_with("\" --autostart"), format!("run_value = {rv}"));
        }
        Err(e) => r.fail("W-05", e),
    }
    shot_about(&app, &mut r, "W-09", "w09-on-test-mode");
    match app.action("autostart_set", json!({"on": false})).and_then(|_| app.state()) {
        Ok(s) => r.check("W-05", s["autostart"]["state"] == json!("Off"), format!("关闭后 autostart = {}", s["autostart"])),
        Err(e) => r.fail("W-05", e),
    }
    shot_about(&app, &mut r, "W-09", "w09-off-test-mode");
    let reg_after = export_run_keys(logs.path());
    r.check("W-05", !reg_before.is_empty() && reg_before == reg_after, format!("Run 键和启用标记导出前后逐字节相同({} 字节)", reg_before.len()));
    let _ = app.quit(t);

    // W-06:写入失败
    let tmp_f = Tmp::new("autostart-fail");
    write_settings(tmp_f.path());
    let ep = tmp_f.path().join("cache").join("debug-endpoint.json");
    let app_f = App::launch_env(
        &[("QINGYU_DATA_DIR", tmp_f.path()), ("QINGYU_AUTOSTART_TEST_FAIL", Path::new("1"))],
        &[],
        &ep,
        &tmp_f.path().join("app.log"),
    );
    match app_f.action("autostart_set", json!({"on": true})).and_then(|_| app_f.state()) {
        Ok(s) => {
            let a = &s["autostart"];
            r.check("W-06", a["state"] == json!("Off"), format!("写入失败后 state = {}", a["state"]));
            r.check("W-06", a["error"].as_str().is_some_and(|e| !e.is_empty()), format!("error = {}", a["error"]));
        }
        Err(e) => r.fail("W-06", e),
    }
    shot_about(&app_f, &mut r, "W-06", "w06-error");
    let _ = app_f.quit(tmp_f.path());

    drop((tmp, tmp_f, normal, logs));
    r.finish();
}

// ---------------- 正常模式(只在沙盒里) ----------------

struct Normal {
    root: Tmp,
}

impl Normal {
    fn new() -> Self {
        let root = Tmp::new("autostart-normal-mode");
        let appdata = root.path().join("APPDATA");
        ui::write_settings(&appdata.join("QingYuDict").join("settings.toml"), &[], "developer_mode = true\ndebug_api = true\n");
        Normal { root }
    }

    fn launch(&self, exe_note: &str) -> App {
        let (appdata, local) = (self.root.path().join("APPDATA"), self.root.path().join("LOCALAPPDATA"));
        let ep = local.join("QingYuDict").join("debug-endpoint.json");
        let _ = std::fs::remove_file(&ep);
        App::launch_env(&[("APPDATA", &appdata), ("LOCALAPPDATA", &local)], &[], &ep, &self.root.path().join(format!("{exe_note}.log")))
    }
}

/// 正常模式的实例用托盘"退出"收尾
fn quit_normal(mut app: App) {
    if let Ok(s) = app.state() {
        probe::post(hwnd(&s, "tray"), WM_COMMAND, CMD_QUIT, 0);
    }
    if !app.proc.wait_exit(Duration::from_secs(10)) {
        app.proc.kill();
    }
}

fn run_value() -> Option<String> {
    reg::get_string(RUN_KEY, VALUE_NAME).unwrap_or(None)
}

fn approved() -> Option<Vec<u8>> {
    reg::get_binary(APPROVED_KEY, VALUE_NAME).unwrap_or(None)
}

fn clean() {
    let _ = reg::delete_value(RUN_KEY, VALUE_NAME);
    let _ = reg::delete_value(APPROVED_KEY, VALUE_NAME);
}

fn autostart_of(app: &App) -> Value {
    // 进入关于页时重新读注册表
    let _ = app.action("set_view", json!({"view": "lookup"}));
    let _ = app.action("set_view", json!({"view": "settings/about"}));
    app.state().map(|s| s["autostart"].clone()).unwrap_or(Value::Null)
}

#[test]
#[ignore = "第 2 层:正常模式、写真实的 Run 键,只能在沙盒里运行"]
fn autostart_registry() {
    assert!(in_sandbox(), "只能在沙盒里运行(写真实的 Run 键)");
    let mut r = Report::new_in(SUB, "开机自启动 ", "registry");
    clean();
    let n = Normal::new();

    // W-07:打开、被系统禁用、重新打开、关闭
    let app = n.launch("w07");
    let a = autostart_of(&app);
    r.check("W-07", a["state"] == json!("Off") && a["store"] == json!("registry"), format!("开始时 autostart = {a}"));
    let _ = app.action("autostart_set", json!({"on": true}));
    let a = autostart_of(&app);
    let rv = run_value();
    let mine = a["run_value"].as_str().map(String::from);
    r.check("W-07", a["state"] == json!("On"), format!("打开后 autostart = {a}"));
    r.check("W-07", rv.is_some() && rv == mine, format!("reg 里的 Run 值 {rv:?} 与状态里的 {mine:?} 相同"));
    let exe_seen = rv.as_deref().and_then(platform::autostart::parse_value);
    if let Some(p) = &exe_seen {
        r.check("W-07", rv.as_deref() == Some(format_value(p).as_str()), format!("Run 值的拼写与 format_value 相同:{rv:?}"));
    }
    r.check("W-07", approved().is_none(), "没有启用标记");
    let mut disabled = vec![3u8];
    disabled.extend([0u8; 11]);
    let _ = reg::set_binary(APPROVED_KEY, VALUE_NAME, &disabled);
    let a = autostart_of(&app);
    r.check("W-07", a["state"] == json!("DisabledBySystem"), format!("写启用标记 03 后 autostart = {a}"));
    shot_about(&app, &mut r, "W-09", "w09-disabled-by-system");
    let _ = app.action("autostart_set", json!({"on": true}));
    let a = autostart_of(&app);
    r.check("W-07", a["state"] == json!("On") && approved().is_none() && run_value() == mine, format!("重新打开后 autostart = {a},启用标记 {:?}", approved()));
    let _ = app.action("autostart_set", json!({"on": false}));
    let a = autostart_of(&app);
    r.check("W-07", a["state"] == json!("Off") && run_value().is_none() && approved().is_none(), format!("关闭后 autostart = {a}"));
    quit_normal(app);

    // W-08:路径修正
    let gone = r#""C:\gone\qingyu.exe" --autostart"#;
    let _ = reg::set_string(RUN_KEY, VALUE_NAME, gone);
    let app = n.launch("w08-a");
    let rv = run_value();
    r.check("W-08", rv.is_some() && rv == mine, format!("旧路径不存在:启动后 Run 值改为当前 exe:{rv:?}"));
    quit_normal(app);

    let copy_dir = n.root.path().join("copy");
    let _ = std::fs::create_dir_all(&copy_dir);
    let copy: PathBuf = copy_dir.join("qingyu.exe");
    let _ = std::fs::copy(ui::exe(), &copy);
    let other = format_value(&copy);
    let _ = reg::set_string(RUN_KEY, VALUE_NAME, &other);
    let app = n.launch("w08-b");
    let a = autostart_of(&app);
    r.check("W-08", run_value().as_deref() == Some(other.as_str()), format!("另一份存在的程序:Run 值不改:{:?}", run_value()));
    r.check("W-08", a["state"] == json!("OtherCopy"), format!("autostart = {a}"));
    shot_about(&app, &mut r, "W-09", "w09-other-copy");
    quit_normal(app);

    let _ = reg::set_string(RUN_KEY, VALUE_NAME, gone);
    let _ = reg::set_binary(APPROVED_KEY, VALUE_NAME, &disabled);
    let app = n.launch("w08-c");
    r.check("W-08", run_value().as_deref() == Some(gone), format!("路径不存在但已被系统禁用:Run 值不改:{:?}", run_value()));
    quit_normal(app);

    clean();
    r.check("W-07", run_value().is_none() && approved().is_none(), "收尾:两个值都已删除");
    r.finish();
}
