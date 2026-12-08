//! 第 15 阶段的沙盒用例:扩展弹出的取词框遇到真实的鼠标点击(W-14)。
//!
//! 只能在 Windows 沙盒里运行(会发真实的鼠标点击):
//!   tools/sandbox/run-ui-tests.ps1 -Tests stage15_sandbox
//! 在主机上直接运行时报"只能在沙盒里运行"并失败。
//!
//! 一个 WinForms 小窗口在前台,代替 Chrome;程序的双击、划词取词都关着(默认),
//! 以扩展的身份调 `/api/lookup` 弹框,然后真实地点框里的词条、框的顶栏、框外。

mod ui;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage15";
const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";

fn in_sandbox() -> bool {
    std::env::var("USERNAME").is_ok_and(|u| u.eq_ignore_ascii_case("WDAGUtilityAccount"))
}

/// 在沙盒里运行 PowerShell(先声明 DPI 感知,坐标才是物理像素)
fn ps(script: &str) -> String {
    let pre = "Add-Type -Name D -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware();'; [W.D]::SetProcessDPIAware() | Out-Null; ";
    // 不开控制台窗口:它会短暂地占前台、挡住要点的地方
    use std::os::windows::process::CommandExt as _;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("{pre}{script}")])
        .creation_flags(0x0800_0000)
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

const INPUT_TYPES: &str = "Add-Type -Name M -Namespace W -MemberDefinition '\
[DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y);\
[DllImport(\"user32.dll\")] public static extern void mouse_event(uint f, int dx, int dy, uint d, System.UIntPtr e);\
[DllImport(\"user32.dll\")] public static extern void keybd_event(byte vk, byte scan, uint f, System.UIntPtr e);\
[DllImport(\"user32.dll\")] public static extern System.IntPtr GetForegroundWindow();'; ";

/// 按一下 A 键
fn press_a() {
    ps(&format!("{INPUT_TYPES}[W.M]::keybd_event(0x41,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [W.M]::keybd_event(0x41,0,2,[UIntPtr]::Zero)"));
}

fn move_to(x: i32, y: i32) {
    ps(&format!("{INPUT_TYPES}[W.M]::SetCursorPos({x},{y})"));
}

fn click_at(x: i32, y: i32) {
    ps(&format!(
        "{INPUT_TYPES}[W.M]::SetCursorPos({x},{y}); Start-Sleep -Milliseconds 120; [W.M]::mouse_event(2,0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [W.M]::mouse_event(4,0,0,0,[UIntPtr]::Zero)"
    ));
}

fn foreground() -> i64 {
    ps(&format!("{INPUT_TYPES}[W.M]::GetForegroundWindow().ToInt64()")).parse().unwrap_or(0)
}

/// 代替 Chrome 的前台窗口:写出自己的句柄
const FIXTURE: &str = r#"
Add-Type -Name D -Namespace W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();'
[W.D]::SetProcessDPIAware() | Out-Null
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$out = $args[0]
$f = New-Object System.Windows.Forms.Form
$f.Text = 'qy-browser-standin'
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(40, 40)
$f.Size = New-Object System.Drawing.Size(1300, 900)
$f.Add_Shown({ $f.Activate(); Set-Content -Path $out -Value $f.Handle.ToInt64() })
[System.Windows.Forms.Application]::Run($f)
"#;

struct Fixture {
    hwnd: i64,
    child: std::process::Child,
}

impl Fixture {
    fn start(dir: &Path) -> Fixture {
        let script = dir.join("standin.ps1");
        fs::write(&script, FIXTURE).unwrap();
        let out = dir.join("standin.txt");
        let child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg(&out)
            .spawn()
            .expect("启动代替 Chrome 的窗口");
        let start = Instant::now();
        let mut hwnd = 0;
        while hwnd == 0 && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(200));
            hwnd = fs::read_to_string(&out).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        }
        Fixture { hwnd, child }
    }

    fn focus(&self) {
        let h = self.hwnd;
        ps(&format!(
            "Add-Type -Name F -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetForegroundWindow(System.IntPtr h);'; [W.F]::SetForegroundWindow([System.IntPtr]{h}) | Out-Null"
        ));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn lookup(app: &App, text: &str) -> (u16, Value) {
    let s = app.state().unwrap_or_default();
    let b = &s["browser"];
    let (Some(port), Some(token)) = (b["port"].as_u64(), b["token"].as_str()) else { return (0, Value::Null) };
    let auth = format!("Bearer {token}");
    let h = [("Content-Type", "application/json"), ("Authorization", auth.as_str()), ("Origin", EXT)];
    let body = json!({"text": text}).to_string();
    match ui::http::request_with(&format!("127.0.0.1:{port}"), "POST", "/api/lookup", &h, Some(body.as_bytes()), Duration::from_secs(10)) {
        Ok(r) => (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null)),
        Err(e) => (0, json!({"io": e.to_string()})),
    }
}

fn popup(app: &App, id: &Value) -> Option<Value> {
    app.state().ok()?["popups"].as_array()?.iter().find(|p| &p["id"] == id).cloned()
}

fn close_all(app: &App) {
    let popups = app.state().ok().and_then(|s| s["popups"].as_array().cloned()).unwrap_or_default();
    for p in popups.iter().filter(|p| p["visible"] == true) {
        let _ = app.action("popup_action", json!({"id": p["id"], "op": "close"}));
    }
    std::thread::sleep(Duration::from_millis(400));
}

/// 鼠标放在 (x, y),以扩展的身份查 `word`,等框出来、页面准备好
fn open_popup(app: &App, fx: &Fixture, word: &str, at: (i32, i32)) -> Option<Value> {
    close_all(app);
    fx.focus();
    std::thread::sleep(Duration::from_millis(300));
    move_to(at.0, at.1);
    let (code, v) = lookup(app, word);
    if code != 200 || v["shown"] != true {
        return None;
    }
    app.wait_state(Duration::from_secs(10), |s| {
        s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true && p["word"] == word && p["page_ready"] == true))
    })
    .ok()?;
    std::thread::sleep(Duration::from_millis(400));
    app.state().ok()?["popups"].as_array()?.iter().find(|p| p["visible"] == true && p["word"] == word).cloned()
}

fn summary(p: &Option<Value>) -> String {
    p.as_ref().map_or("框没了(状态里找不到)".into(), |q| {
        format!("visible={} focus={} clicked={} hwnd={}", q["visible"], q["focus_mode"], q["clicked"], q["hwnd"])
    })
}

#[test]
#[ignore = "沙盒用例:会发真实的鼠标点击"]
fn stage15_sandbox() {
    assert!(in_sandbox(), "只能在沙盒里运行(会发真实的鼠标点击)");
    ui::require_dicts();
    let mut r = Report::new_in(SUB, "第 15 阶段(沙盒用例:真实点击)", "stage15-sandbox");
    let tmp = Tmp::new("stage15sb");
    let t = tmp.path();
    let dicts = ui::three_dicts();
    ui::prebuild(&dicts, &t.join("cache").join("index"));
    ui::write_settings(
        &t.join("config").join("settings.toml"),
        &dicts,
        "developer_mode = true\ndebug_api = true\nbrowser_enabled = true\nbrowser_port = 0\n",
    );
    // 程序起不来时也留下它的日志(沙盒关掉后临时目录就没了)
    let log = t.join("app.log");
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(5));
            if let Ok(b) = fs::read(&log) {
                ui::save_in(SUB, "sb-app.log", &b);
            }
        }
    });
    let app = App::launch(t);
    let _ = app.post("/options", json!({"activate_popups": false, "open_external": false, "clipboard": "memory", "online": {"block_external": true}}));
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 120_000}));
    let st = app.state().unwrap_or_default();
    r.check("准备", st["browser"]["running"] == true && st["select"]["double"] == false && st["select"]["drag"] == false,
        format!("接口 {};双击 {} 划词 {}", st["browser"]["running"], st["select"]["double"], st["select"]["drag"]));
    // 主窗口最小化,别挡着
    let main = st["window"]["hwnd"].as_i64().unwrap_or(0);
    ps(&format!("Add-Type -Name U -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindow(System.IntPtr h,int c);'; [W.U]::ShowWindow([System.IntPtr]{main}, 6) | Out-Null"));
    let fx = Fixture::start(t);
    r.check("准备", fx.hwnd != 0, format!("代替 Chrome 的窗口 {:#x}", fx.hwnd));

    // W-14a 直接点框里的词条区(WebView)
    let p = open_popup(&app, &fx, "study", (500, 300));
    r.check("W-14", p.as_ref().is_some_and(|p| p["focus_mode"] == "noactivate"), format!("弹框:{};前台 {:#x}", summary(&p), foreground()));
    r.note("W-14", format!("钩子 {}", app.state().map(|s| s["select"]["mouse_hook"].clone()).unwrap_or_default()));
    if let Some(p) = &p {
        let o = &p["outer"];
        let (x, y) = (o["x"].as_i64().unwrap_or(0) as i32 + 120, o["y"].as_i64().unwrap_or(0) as i32 + 200);
        click_at(x, y);
        std::thread::sleep(Duration::from_millis(1000));
        let after = popup(&app, &p["id"]);
        r.check("W-14", after.as_ref().is_some_and(|q| q["visible"] == true && q["clicked"] == true && q["focus_mode"] == "activate"),
            format!("点词条区 ({x},{y}) 后:{};前台 {:#x};框 {:?}", summary(&after), foreground(), o));
        // 点进去之后按键(比如复制、在框里打字)不关框
        press_a();
        std::thread::sleep(Duration::from_millis(600));
        let after = popup(&app, &p["id"]);
        r.check("W-14", after.as_ref().is_some_and(|q| q["visible"] == true), format!("点进去后按键:{}", summary(&after)));
        // 再点框外(代替 Chrome 的窗口):关掉
        click_at(1250, 850);
        let closed = app.wait_state(Duration::from_secs(3), |s| {
            s["popups"].as_array().is_some_and(|a| !a.iter().any(|q| q["id"] == p["id"] && q["visible"] == true))
        });
        r.check("W-14", closed.is_ok(), format!("点过的框,再点框外关掉:{};前台 {:#x}", closed.is_ok(), foreground()));
    }

    // W-14b 点框的顶栏文字
    let p = open_popup(&app, &fx, "library", (520, 320));
    if let Some(p) = &p {
        let b = &p["bar"]["title"];
        let (x, y) = (b["x"].as_i64().unwrap_or(0) as i32 + 10, b["y"].as_i64().unwrap_or(0) as i32 + b["height"].as_i64().unwrap_or(20) as i32 / 2);
        click_at(x, y);
        std::thread::sleep(Duration::from_millis(1000));
        let after = popup(&app, &p["id"]);
        r.check("W-14", after.as_ref().is_some_and(|q| q["visible"] == true), format!("点顶栏 ({x},{y}) 后:{};前台 {:#x}", summary(&after), foreground()));
        // 点过之后再点词条区
        let o = &p["outer"];
        click_at(o["x"].as_i64().unwrap_or(0) as i32 + 120, o["y"].as_i64().unwrap_or(0) as i32 + 220);
        std::thread::sleep(Duration::from_millis(800));
        let after = popup(&app, &p["id"]);
        r.check("W-14", after.as_ref().is_some_and(|q| q["visible"] == true), format!("再点词条区:{}", summary(&after)));
    } else {
        r.fail("W-14", "第二个框没有弹出来");
    }

    // W-14c 点框外:关掉,钩子卸掉
    let p = open_popup(&app, &fx, "garden", (500, 300));
    if let Some(p) = &p {
        let o = &p["outer"];
        let right = o["x"].as_i64().unwrap_or(0) + o["width"].as_i64().unwrap_or(0);
        let (x, y) = ((right + 150).min(1250) as i32, 800);
        click_at(x, y);
        let closed = app.wait_state(Duration::from_secs(3), |s| {
            s["popups"].as_array().is_some_and(|a| !a.iter().any(|q| q["id"] == p["id"] && q["visible"] == true))
        });
        r.check("W-14", closed.is_ok(), format!("点框外 ({x},{y}) 后关掉:{}", closed.is_ok()));
        let released = app.wait_state(Duration::from_secs(3), |s| s["select"]["mouse_hook"] == false);
        r.check("W-14", released.is_ok(), "框关后钩子卸掉");
    } else {
        r.fail("W-14", "第三个框没有弹出来");
    }
    if let Ok((png, _, _)) = app.screenshot("main") {
        ui::save_in(SUB, "sb-w14-end.png", &png);
    }
    r.finish();
}
