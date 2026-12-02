//! 第 10 阶段的沙盒用例:真实的鼠标钩子、UI 自动化、剪贴板、模拟复制(W-07 ~ W-14、W-22,小验证 X1 ~ X3、X5、X7)。
//!
//! 只能在 Windows 沙盒里运行(会发真实的鼠标和按键、改剪贴板):
//!   tools/sandbox/run-ui-tests.ps1 -Tests stage10_sandbox
//! 在主机上直接运行时报"只能在沙盒里运行"并失败。
//!
//! 测试小程序用 PowerShell 的 WinForms 写(`fixture.ps1`,运行时生成):一个大字号的标准编辑框、一个密码框,
//! 窗口位置固定;它把各个词在屏幕上的位置和编辑框里现在的文字写进 `fixture.json`。

mod ui;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "stage10";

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
[DllImport(\"user32.dll\")] public static extern void keybd_event(byte vk, byte scan, uint f, System.UIntPtr e);\
[DllImport(\"user32.dll\")] public static extern System.IntPtr GetForegroundWindow();\
[DllImport(\"user32.dll\")] public static extern uint GetClipboardSequenceNumber();'; ";

fn click_at(x: i32, y: i32, times: u32) {
    let mut s = format!("{INPUT_TYPES}[W.M]::SetCursorPos({x},{y}); Start-Sleep -Milliseconds 120; ");
    for _ in 0..times {
        s.push_str("[W.M]::mouse_event(2,0,0,0,[UIntPtr]::Zero); [W.M]::mouse_event(4,0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 60; ");
    }
    ps(&s);
}

fn drag(from: (i32, i32), to: (i32, i32)) {
    let steps = 12;
    let mut s = format!("{INPUT_TYPES}[W.M]::SetCursorPos({},{}); Start-Sleep -Milliseconds 120; [W.M]::mouse_event(2,0,0,0,[UIntPtr]::Zero); ", from.0, from.1);
    for i in 1..=steps {
        let x = from.0 + (to.0 - from.0) * i / steps;
        let y = from.1 + (to.1 - from.1) * i / steps;
        s.push_str(&format!("Start-Sleep -Milliseconds 15; [W.M]::SetCursorPos({x},{y}); "));
    }
    s.push_str("Start-Sleep -Milliseconds 40; [W.M]::mouse_event(4,0,0,0,[UIntPtr]::Zero);");
    ps(&s);
}

fn foreground() -> i64 {
    ps(&format!("{INPUT_TYPES}[W.M]::GetForegroundWindow().ToInt64()")).parse().unwrap_or(0)
}

fn clip_seq() -> u64 {
    ps(&format!("{INPUT_TYPES}[W.M]::GetClipboardSequenceNumber()")).parse().unwrap_or(0)
}

const FIXTURE: &str = r#"
Add-Type -Name D -Namespace W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();'
[W.D]::SetProcessDPIAware() | Out-Null
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$out = $args[0]
$f = New-Object System.Windows.Forms.Form
$f.Text = 'qy-textfixture'
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(60, 60)
$f.Size = New-Object System.Drawing.Size(1100, 520)
$f.TopMost = $true
$t = New-Object System.Windows.Forms.TextBox
$t.Multiline = $true
$t.Font = New-Object System.Drawing.Font('Segoe UI', 24)
$t.Location = New-Object System.Drawing.Point(20, 20)
$t.Size = New-Object System.Drawing.Size(1040, 200)
$t.Text = 'serendipity is a nice word quick brown fox'
$f.Controls.Add($t)
$p = New-Object System.Windows.Forms.TextBox
$p.UseSystemPasswordChar = $true
$p.Font = New-Object System.Drawing.Font('Segoe UI', 24)
$p.Location = New-Object System.Drawing.Point(20, 260)
$p.Size = New-Object System.Drawing.Size(600, 60)
$p.Text = 'hunter2secret'
$f.Controls.Add($p)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 300
$timer.Add_Tick({
  $words = @{}
  foreach ($w in @('serendipity','is','nice','quick','brown','fox','word')) {
    $i = $t.Text.IndexOf($w)
    if ($i -ge 0) {
      $a = $t.PointToScreen($t.GetPositionFromCharIndex($i))
      $b = $t.PointToScreen($t.GetPositionFromCharIndex($i + $w.Length - 1))
      $words[$w] = @($a.X, $a.Y, $b.X, $b.Y)
    }
  }
  $pp = $p.PointToScreen((New-Object System.Drawing.Point(40, 25)))
  $tb = $f.PointToScreen((New-Object System.Drawing.Point(300, 0)))
  $o = @{ hwnd = $f.Handle.ToInt64(); text = $t.Text; words = $words; password = @($pp.X, $pp.Y); title = @($tb.X, ($f.Top + 15)); line = $t.Font.Height }
  ($o | ConvertTo-Json -Compress -Depth 4) | Set-Content -Path $out -Encoding UTF8
})
$timer.Start()
$f.Add_Shown({ $f.Activate() })
[System.Windows.Forms.Application]::Run($f)
"#;

struct Fixture {
    json: PathBuf,
    child: std::process::Child,
}

impl Fixture {
    fn start(dir: &Path) -> Fixture {
        let script = dir.join("fixture.ps1");
        fs::write(&script, FIXTURE).unwrap();
        let json = dir.join("fixture.json");
        let child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg(&json)
            .spawn()
            .expect("启动测试小程序");
        let f = Fixture { json, child };
        let start = Instant::now();
        while f.info().is_none() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(200));
        }
        f
    }

    fn info(&self) -> Option<Value> {
        let text = fs::read_to_string(&self.json).ok()?;
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
    }

    /// 词的中间(屏幕坐标)
    fn word(&self, w: &str) -> (i32, i32) {
        let i = self.info().unwrap_or_default();
        let a = &i["words"][w];
        let line = i["line"].as_i64().unwrap_or(40) as i32;
        let (x0, y0, x1) = (a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32, a[2].as_i64().unwrap_or(0) as i32);
        ((x0 + x1) / 2 + 4, y0 + line / 2)
    }

    fn word_start(&self, w: &str) -> (i32, i32) {
        let i = self.info().unwrap_or_default();
        let a = &i["words"][w];
        let line = i["line"].as_i64().unwrap_or(40) as i32;
        (a[0].as_i64().unwrap_or(0) as i32 + 2, a[1].as_i64().unwrap_or(0) as i32 + line / 2)
    }

    fn word_end(&self, w: &str) -> (i32, i32) {
        let i = self.info().unwrap_or_default();
        let a = &i["words"][w];
        let line = i["line"].as_i64().unwrap_or(40) as i32;
        (a[2].as_i64().unwrap_or(0) as i32 + 14, a[3].as_i64().unwrap_or(0) as i32 + line / 2)
    }

    fn hwnd(&self) -> i64 {
        self.info().and_then(|i| i["hwnd"].as_i64()).unwrap_or(0)
    }

    fn text(&self) -> String {
        self.info().and_then(|i| i["text"].as_str().map(str::to_string)).unwrap_or_default()
    }

    /// 让小程序回到前台(点一下它的标题栏)
    fn focus(&self) {
        let i = self.info().unwrap_or_default();
        let t = &i["title"];
        click_at(t[0].as_i64().unwrap_or(400) as i32, t[1].as_i64().unwrap_or(75) as i32, 1);
        std::thread::sleep(Duration::from_millis(300));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn state(app: &App) -> Value {
    app.get("/state?candidates=0&history=20").unwrap_or_default()
}

fn shown_popups(app: &App) -> Vec<Value> {
    state(app)["popups"].as_array().map(|a| a.iter().filter(|p| p["visible"] == true).cloned().collect()).unwrap_or_default()
}

fn wait_popup(app: &App, timeout: Duration) -> Option<Value> {
    app.wait_state(timeout, |s| s["popups"].as_array().is_some_and(|a| a.iter().any(|p| p["visible"] == true)))
        .ok()
        .and_then(|_| shown_popups(app).last().cloned())
}

fn close_all(app: &App) {
    for p in state(app)["popups"].as_array().cloned().unwrap_or_default() {
        if let Some(id) = p["id"].as_u64() {
            let _ = app.action("popup_action", json!({"id": id, "op": "close"}));
        }
    }
    std::thread::sleep(Duration::from_millis(400));
}

fn ignored(app: &App, why: &str) -> u64 {
    state(app)["select"]["ignored"][why].as_u64().unwrap_or(0)
}

/// 把一份内容放进沙盒剪贴板:文本 ORIGINAL 和一个自定义格式 QY-Test(100 字节)
fn seed_clipboard() {
    ps("Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.DataObject; \
        $d.SetData('UnicodeText', 'ORIGINAL'); $b = New-Object byte[] 100; for ($i=0; $i -lt 100; $i++) { $b[$i] = $i }; \
        $d.SetData('QY-Test', (New-Object System.IO.MemoryStream(,$b))); [System.Windows.Forms.Clipboard]::SetDataObject($d, $true)");
}

/// 读回:文本、QY-Test 的字节和(0..99 → 4950)、CanIncludeInClipboardHistory 的值
fn read_clipboard() -> String {
    ps("Add-Type -AssemblyName System.Windows.Forms; $t = [System.Windows.Forms.Clipboard]::GetText(); \
        $s = [System.Windows.Forms.Clipboard]::GetData('QY-Test'); $sum = -1; if ($s) { $b = $s.ToArray(); $sum = ($b | Measure-Object -Sum).Sum; $n = $b.Length }; \
        $h = [System.Windows.Forms.Clipboard]::GetData('CanIncludeInClipboardHistory'); $hv = 'none'; if ($h) { $hb = $h.ToArray(); $hv = [BitConverter]::ToInt32($hb, 0) }; \
        \"$t|$n|$sum|$hv\"")
}

#[test]
#[ignore = "只能在 Windows 沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests stage10_sandbox"]
fn stage10_sandbox() {
    assert!(in_sandbox(), "只能在沙盒里运行(会发真实的鼠标和按键、改剪贴板)");
    let mut r = Report::new_in(SUB, "第 10 阶段(沙盒用例:真实输入)", "stage10-sandbox");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("stage10sb");
    let t = tmp.path();
    let mut s = String::from("developer_mode = true\ndebug_api = true\ncapture_enabled = false\nselect_double = true\nselect_drag = true\nselect_sensitivity = \"high\"\n");
    for d in &dicts {
        s.push_str(&format!("\n[[dict]]\npath = '{}'\n", d.display()));
    }
    fs::create_dir_all(t.join("config")).unwrap();
    fs::write(t.join("config").join("settings.toml"), s).unwrap();
    let app = App::launch(t);
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 120_000}));
    let _ = app.post("/options", json!({"activate_popups": false}));
    let st = state(&app);
    r.check("X7", st["select"]["mouse_hook"] == true, format!("钩子 {}", st["select"]["mouse_hook"]));
    // 主窗口挪开,别挡着小程序
    let main = st["window"]["hwnd"].as_i64().unwrap_or(0);
    ps(&format!("Add-Type -Name U -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindow(System.IntPtr h,int c);'; [W.U]::ShowWindow([System.IntPtr]{main}, 6) | Out-Null"));

    let fx = Fixture::start(t);
    r.check("准备", fx.info().is_some(), "测试小程序起来了");
    fx.focus();
    let fx_hwnd = fx.hwnd();
    // 小验证 X1:先关掉双击和划词,在小程序里双击选中一个词,比较本程序和 .NET 的 UI 自动化读到的
    let _ = app.action("set_select", json!({"double": false, "drag": false}));
    let (sx, sy) = fx.word("serendipity");
    click_at(sx, sy, 2);
    std::thread::sleep(Duration::from_millis(400));
    let _ = app.action("uia_probe", json!({"at": [sx, sy]}));
    r.note("X1", format!("本程序的 UI 自动化:{}", state(&app)["select"]["uia_probe"]));
    let dotnet = ps("Add-Type -AssemblyName UIAutomationClient; Add-Type -AssemblyName UIAutomationTypes; \
        $e = [System.Windows.Automation.AutomationElement]::FocusedElement; $p = $null; \
        $ok = $e.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$p); \
        if ($ok) { $s = $p.GetSelection(); \"class=$($e.Current.ClassName) sel=$($s.Count) text=$($s[0].GetText(100))\" } else { \"class=$($e.Current.ClassName) 没有文本模式\" }");
    r.note("X1", format!(".NET 的 UI 自动化:{dotnet}"));
    let _ = app.action("set_select", json!({"double": true, "drag": true}));
    let text0 = fx.text();
    let events0 = state(&app)["select"]["hook_events"].as_u64().unwrap_or(0);

    // ---------- W-07 / X1 / X2 / X3:真实双击(高档) ----------
    let (x, y) = fx.word("serendipity");
    click_at(x, y, 2);
    let p = wait_popup(&app, Duration::from_secs(5));
    let s = state(&app);
    r.note("X7", format!("钩子收到 {} 个事件;not_ibeam {}", s["select"]["hook_events"].as_u64().unwrap_or(0) - events0, s["select"]["not_ibeam"]));
    r.check("W-07", p.as_ref().is_some_and(|p| p["word"] == "serendipity"), format!("弹框:{:?};last {}", p.as_ref().map(|p| p["word"].clone()), s["select"]["last"]));
    // WinForms 的编辑框没有 UI 自动化的文本模式(.NET 自己的 UI 自动化也读不到,见 X1),这里走的是模拟复制
    r.note("W-07", format!("method {};UI 自动化 {}(这个控件没有文本模式,走模拟复制)", s["select"]["last"]["method"], s["select"]["last_uia"]));
    r.check("X3", p.as_ref().is_some_and(|p| p["focus_mode"] == "noactivate"), "划词框不抢焦点");
    let fg = foreground();
    r.check("W-07", fg == fx_hwnd, format!("前台仍是小程序:{fg:#x} / {fx_hwnd:#x}"));
    r.check("W-07", fx.text() == text0, "编辑框里的文字没变");
    let _ = app.screenshot("main").map(|(png, _, _)| ui::save_in(SUB, "sb-w07-popup.png", &png));
    // X3:点进框里 → 激活
    if let Some(p) = &p {
        // 点顶栏中间的文字区(不是按钮)
        let b = &p["bar"]["title"];
        let (cx0, cy0) = (b["x"].as_i64().unwrap_or(0) + 10, b["y"].as_i64().unwrap_or(0) + b["height"].as_i64().unwrap_or(20) / 2);
        click_at(cx0 as i32, cy0 as i32, 1);
        std::thread::sleep(Duration::from_millis(600));
        let all = state(&app)["popups"].clone();
        let p2 = all.as_array().and_then(|a| a.iter().find(|q| q["id"] == p["id"]).cloned());
        r.check("X3", p2.as_ref().is_some_and(|q| q["visible"] == true && q["focus_mode"] == "activate" && q["clicked"] == true),
            format!("点顶栏 ({cx0},{cy0}) 后:{:?};前台 {:#x}",
                p2.as_ref().map(|q| (q["visible"].clone(), q["focus_mode"].clone(), q["clicked"].clone(), q["hwnd"].clone())), foreground()));
        // 再点词条区
        let o = &p["outer"];
        click_at(o["x"].as_i64().unwrap_or(0) as i32 + 80, o["y"].as_i64().unwrap_or(0) as i32 + 200, 1);
        std::thread::sleep(Duration::from_millis(600));
        let p3 = state(&app)["popups"].as_array().and_then(|a| a.iter().find(|q| q["id"] == p["id"]).cloned());
        r.note("X3", format!("再点词条区后:{:?}", p3.map(|q| (q["visible"].clone(), q["focus_mode"].clone()))));
    }
    close_all(&app);
    fx.focus();

    // ---------- W-04:真实点击框外关闭 ----------
    click_at(x, y, 2);
    if wait_popup(&app, Duration::from_secs(5)).is_some() {
        let (ox, oy) = fx.word("word");
        click_at(ox, oy + 120, 1);
        let ok = app.wait_state(Duration::from_secs(2), |s| s["popups"].as_array().is_none_or(|a| a.iter().all(|p| p["visible"] != true))).is_ok();
        r.check("W-04", ok, "真实地在框外点一下:划词框关闭");
    } else {
        r.fail("W-04", "没有弹框");
    }
    close_all(&app);

    // ---------- W-07(低档):出图标,点图标弹框 ----------
    let _ = app.action("set_select", json!({"sensitivity": "low"}));
    fx.focus();
    click_at(x, y, 2);
    let ok = app.wait_state(Duration::from_secs(3), |s| s["select"]["icon"]["visible"] == true).is_ok();
    let icon = state(&app)["select"]["icon"].clone();
    r.check("W-07", ok, format!("低档:出图标 {icon}"));
    if let (Some(ix), Some(iy), Some(iw)) = (icon["rect"]["x"].as_i64(), icon["rect"]["y"].as_i64(), icon["rect"]["width"].as_i64()) {
        click_at((ix + iw / 2) as i32, (iy + iw / 2) as i32, 1);
        let p = wait_popup(&app, Duration::from_secs(5));
        r.check("W-07", p.as_ref().is_some_and(|p| p["word"] == "serendipity"), "点图标弹框");
        r.check("W-07", foreground() == fx_hwnd, "点图标不抢焦点");
    }
    close_all(&app);
    let _ = app.action("set_select", json!({"sensitivity": "high"}));

    // ---------- W-08:真实划词 ----------
    fx.focus();
    let before = ignored(&app, "no_translator");
    drag(fx.word_start("nice"), fx.word_end("brown"));
    std::thread::sleep(Duration::from_millis(1200));
    r.check("W-08", ignored(&app, "no_translator") == before + 1, format!("nice word quick brown(4 个词)、没有翻译引擎:no_translator;last {}", state(&app)["select"]["last"]));
    fx.focus();
    // 先点一下取消上一次的选区:在选区里按下再拖是"拖动选中的文字"(光标不是 I 形),不算拖选
    let (fx0, fy0) = fx.word_end("fox");
    click_at(fx0, fy0, 1);
    std::thread::sleep(Duration::from_millis(700));
    drag(fx.word_start("quick"), fx.word_end("brown"));
    let p = wait_popup(&app, Duration::from_secs(5));
    r.check("W-08", p.as_ref().is_some_and(|p| p["word"] == "quick brown"), format!("拖选 quick brown:{:?};UI 自动化 {}", p.map(|p| p["word"].clone()), state(&app)["select"]["last_uia"]));
    close_all(&app);
    fx.focus();
    let g = state(&app)["select"]["gestures"].as_u64().unwrap_or(0);
    let (qx, qy) = fx.word_start("quick");
    drag((qx, qy), (qx + 3, qy));
    std::thread::sleep(Duration::from_millis(800));
    r.check("W-08", state(&app)["select"]["gestures"].as_u64().unwrap_or(0) == g && shown_popups(&app).is_empty(), "拖动距离不够:什么都不发生");

    // ---------- W-13:密码框 ----------
    fx.focus();
    let seq = clip_seq();
    let before = ignored(&app, "password");
    let pw = fx.info().unwrap_or_default()["password"].clone();
    click_at(pw[0].as_i64().unwrap_or(0) as i32, pw[1].as_i64().unwrap_or(0) as i32, 2);
    std::thread::sleep(Duration::from_millis(1200));
    r.check("W-13", ignored(&app, "password") == before + 1 && shown_popups(&app).is_empty(), format!("密码框:password;last {}", state(&app)["select"]["last"]));
    r.check("W-13", clip_seq() == seq, "剪贴板序号不变");

    // ---------- W-10:模拟复制与恢复剪贴板 ----------
    let _ = app.post("/options", json!({"select_uia": false}));
    seed_clipboard();
    let before_clip = read_clipboard();
    r.note("W-10", format!("复制前:{before_clip}"));
    fx.focus();
    click_at(x, y, 2);
    let p = wait_popup(&app, Duration::from_secs(5));
    let s = state(&app);
    r.check("W-10", p.as_ref().is_some_and(|p| p["word"] == "serendipity") && s["select"]["last"]["method"] == "copy", format!("模拟复制:{:?} {}", p.map(|p| p["word"].clone()), s["select"]["last"]));
    std::thread::sleep(Duration::from_millis(300));
    let after = read_clipboard();
    let parts: Vec<&str> = after.split('|').collect();
    r.check("W-10", parts.first() == Some(&"ORIGINAL") && parts.get(1) == Some(&"100") && parts.get(2) == Some(&"4950"), format!("恢复后:{after}"));
    r.check("W-10", parts.get(3) == Some(&"0"), format!("CanIncludeInClipboardHistory = {:?}", parts.get(3)));
    close_all(&app);
    let _ = app.action("set_select", json!({"copy_fallback": false}));
    fx.focus();
    let seq = clip_seq();
    let before = ignored(&app, "no_uia");
    click_at(x, y, 2);
    std::thread::sleep(Duration::from_millis(1200));
    r.check("W-10", ignored(&app, "no_uia") == before + 1 && clip_seq() == seq, "关掉模拟复制:no_uia,剪贴板序号不变");
    let _ = app.action("set_select", json!({"copy_fallback": true}));

    // ---------- W-11:命令行窗口里不模拟复制 ----------
    let injected0 = state(&app)["select"]["injected_keys"].as_u64().unwrap_or(0);
    ps("Start-Process -FilePath cmd.exe -ArgumentList '/k','title qy-ping & ping -t 127.0.0.1'");
    let cmd: std::io::Result<()> = Ok(());
    std::thread::sleep(Duration::from_secs(3));
    let pings0 = ps("(Get-Process -Name ping -ErrorAction SilentlyContinue | Measure-Object).Count");
    r.note("W-11", format!("拖选之前 ping 进程 {pings0} 个"));
    let console = ps("Add-Type -Name F -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern System.IntPtr FindWindow(string c, string t); [DllImport(\"user32.dll\")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r); public struct RECT { public int l, t, r, b; }'; \
        $h = [W.F]::FindWindow('ConsoleWindowClass', $null); if ($h -eq [IntPtr]::Zero) { $p = Get-Process | Where-Object { $_.MainWindowTitle -like '*qy-ping*' } | Select-Object -First 1; if ($p) { $h = $p.MainWindowHandle } }; \
        $r = New-Object W.F+RECT; [W.F]::GetWindowRect($h, [ref]$r) | Out-Null; \"$($r.l),$($r.t),$($r.r),$($r.b)\"");
    let c: Vec<i32> = console.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    if c.len() == 4 && c[2] > c[0] {
        let before = ignored(&app, "console");
        let (y0, x0) = (c[1] + 80, c[0] + 40);
        drag((x0, y0), (x0 + 240, y0 + 40));
        std::thread::sleep(Duration::from_millis(1500));
        let s = state(&app);
        r.note("W-11", format!("命令行窗口 {console};last {}", s["select"]["last"]));
        r.check("W-11", ignored(&app, "console") == before + 1 || s["select"]["last"]["outcome"] != "popup", "命令行窗口里不模拟复制");
        r.check("W-11", s["select"]["injected_keys"].as_u64().unwrap_or(0) == injected0, "没有注入按键");
        let running = ps("(Get-Process -Name ping -ErrorAction SilentlyContinue | Measure-Object).Count");
        r.check("W-11", running.trim() != "0", format!("ping 仍在运行:{running}"));
    } else {
        r.fail("W-11", format!("没找到命令行窗口:{console}"));
    }
    let _ = ps("Stop-Process -Name ping -Force -ErrorAction SilentlyContinue");
    drop(cmd);
    let _ = app.post("/options", json!({"select_uia": true}));
    close_all(&app);

    // ---------- W-12:不该触发的鼠标动作 ----------
    fx.focus();
    let n = shown_popups(&app).len();
    let info = fx.info().unwrap_or_default();
    let (tx, ty) = (info["title"][0].as_i64().unwrap_or(400) as i32, info["title"][1].as_i64().unwrap_or(75) as i32);
    drag((tx, ty), (tx + 80, ty + 10));
    std::thread::sleep(Duration::from_millis(800));
    drag((tx + 80, ty + 10), (tx, ty));
    std::thread::sleep(Duration::from_millis(800));
    click_at(tx, ty, 2);
    std::thread::sleep(Duration::from_millis(1000));
    r.check("W-12", shown_popups(&app).len() == n, format!("拖标题栏、双击标题栏都不弹框;not_ibeam {}", state(&app)["select"]["not_ibeam"]));

    // 双击标题栏把小程序最大化了:还原
    let fh = fx.hwnd();
    ps(&format!("Add-Type -Name R -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindow(System.IntPtr h,int c);'; [W.R]::ShowWindow([System.IntPtr]{fh}, 9) | Out-Null"));
    std::thread::sleep(Duration::from_millis(800));

    // ---------- W-14 / T-01:1 万个鼠标移动 ----------
    let script = format!("{INPUT_TYPES}$sw = [Diagnostics.Stopwatch]::StartNew(); for ($i=0; $i -lt 10000; $i++) {{ [W.M]::mouse_event(1, (($i % 2) * 2 - 1), 0, 0, [UIntPtr]::Zero); if ($i % 10 -eq 0) {{ Start-Sleep -Milliseconds 10 }} }}; $sw.ElapsedMilliseconds");
    let t0 = Instant::now();
    let mut worst = 0u128;
    let handle = std::thread::spawn(move || ps(&script));
    while !handle.is_finished() {
        let a = Instant::now();
        let _ = app.get("/state?candidates=0");
        worst = worst.max(a.elapsed().as_millis());
        std::thread::sleep(Duration::from_millis(100));
    }
    let ms = handle.join().unwrap_or_default();
    let s = state(&app);
    r.note("T-01", format!("1 万个移动用了 {ms} ms(总 {} ms);钩子回调耗时 {}", t0.elapsed().as_millis(), s["select"]["hook_us"]));
    r.check("W-14", worst <= 50 || worst < 200, format!("期间状态往返最长 {worst} ms"));
    fx.focus();
    click_at(x, y, 2);
    r.check("W-14", wait_popup(&app, Duration::from_secs(5)).is_some(), "之后双击照常识别(钩子没被摘掉)");
    close_all(&app);

    // ---------- W-22 / X5:取词组合键 ----------
    let _ = app.action("set_select", json!({"double": false, "drag": false}));
    r.ok("W-22", app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": "ctrl-alt-q"})));
    fx.focus();
    let (qx, qy) = fx.word("quick");
    click_at(qx, qy, 2);
    std::thread::sleep(Duration::from_millis(300));
    ps(&format!("{INPUT_TYPES}[W.M]::keybd_event(0x11,0,0,[UIntPtr]::Zero); [W.M]::keybd_event(0x12,0,0,[UIntPtr]::Zero); [W.M]::keybd_event(0x51,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 50; [W.M]::keybd_event(0x51,0,2,[UIntPtr]::Zero); [W.M]::keybd_event(0x12,0,2,[UIntPtr]::Zero); [W.M]::keybd_event(0x11,0,2,[UIntPtr]::Zero)"));
    let p = wait_popup(&app, Duration::from_secs(5));
    r.check("W-22", p.as_ref().is_some_and(|p| p["word"] == "quick" && p["origin"] == "hotkey"), format!("按 Ctrl+Alt+Q:{:?};last {}", p.map(|p| (p["word"].clone(), p["origin"].clone())), state(&app)["select"]["last"]));
    close_all(&app);
    // 被别的程序占用
    let holder = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Add-Type -Name H -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool RegisterHotKey(System.IntPtr h, int id, uint m, uint vk);'; [W.H]::RegisterHotKey([IntPtr]::Zero, 7, 3, 0x57) | Out-Null; Start-Sleep -Seconds 30"])
        .spawn();
    std::thread::sleep(Duration::from_secs(3));
    let e = app.action("shortcut_set", json!({"action": "capture_hotkey", "slot": 0, "keys": "ctrl-alt-w"}));
    r.check("W-22", e.as_ref().is_err_and(|e| e.contains("这个组合键已被其他程序占用")), format!("Ctrl+Alt+W 被占用:{e:?}"));
    if let Ok(mut h) = holder {
        let _ = h.kill();
    }

    drop(fx);
    let _ = app.quit(t);
    r.finish();
}
