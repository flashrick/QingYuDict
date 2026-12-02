//! 2026-11-19 实测修复的第 2 层检查:启动程序,通过调试接口操作,截图留给人看。
//!
//!   cargo test -p app --test fix1119_ui -- --ignored --test-threads=1
//!
//! 报告、状态、截图写到 `target/qy-itest/fix1119/`。修复清单见 `docs/验收/修复-2026-11-19实测.md`。
//! 截图本身不判对错(颜色、对齐要人看),能用状态判断的才判。

mod ui;

#[path = "../../mdx/tests/builder/mod.rs"]
mod builder;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use builder::{Comp, Spec};
use serde_json::{Value, json};
use ui::{App, Report, Tmp};

const SUB: &str = "fix1119";

fn save(name: &str, data: &[u8]) {
    ui::save_in(SUB, name, data);
}

fn state(app: &App) -> Value {
    app.get("/state?candidates=50&history=1000&vocab=1000").unwrap_or_default()
}

fn wait_ready(app: &App) -> Value {
    let start = Instant::now();
    loop {
        match app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60_000})) {
            Ok(_) => break,
            Err(e) if e.contains("timeout") && start.elapsed() < Duration::from_secs(300) => continue,
            Err(_) => break,
        }
    }
    let _ = app.idle();
    state(app)
}

fn shot(app: &App, r: &mut Report, id: &str, name: &str) {
    // 等界面画完一帧再截
    let _ = app.idle();
    std::thread::sleep(Duration::from_millis(400));
    match app.screenshot("main") {
        Ok((png, w, h)) => {
            save(name, &png);
            r.note(id, format!("截图 {name}({w}×{h})"));
        }
        Err(e) => r.fail(id, format!("{name}:{e}")),
    }
}

fn settings(t: &Path, dicts: &[PathBuf], theme: u8) {
    let mut s = format!("developer_mode = true\ndebug_api = true\ncapture_enabled = false\ntheme = {theme}\n");
    for d in dicts {
        s.push_str(&format!("\n[[dict]]\npath = '{}'\n", d.display()));
    }
    let p = t.join("config").join("settings.toml");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
    // R-05:300 条历史,侧栏列表要有滚动条
    let mut h = String::from("# QingYuDict history 1
");
    for i in 0..300 {
        h.push_str(&format!("{}	seed{i:03}
", 1_700_000_000_000i64 + i * 1000));
    }
    fs::write(t.join("config").join("history.txt"), h).unwrap();
}

/// 在沙盒里运行 PowerShell。先声明按 DPI 感知运行:否则在 150% 缩放下,
/// 鼠标位置、窗口大小、截屏用的都是缩小过的坐标
fn ps(script: &str) -> std::io::Result<std::process::Output> {
    let dpi = "Add-Type -Name D -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware();';                [W.D]::SetProcessDPIAware() | Out-Null; ";
    std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("{dpi}{script}")]).output()
}

/// 在词条区(第一个内嵌框架)里派发 Ctrl+<key>,和用户在词条区按键时页面收到的一样
fn ctrl_in_entry(app: &App, key: &str) -> Result<Value, String> {
    app.eval(&format!(
        "(function(){{var f=document.querySelector('iframe');if(!f)return 'no-iframe';\
         var d=f.contentWindow.document;var e=new KeyboardEvent('keydown',{{key:'{key}',ctrlKey:true,bubbles:true,cancelable:true}});\
         d.dispatchEvent(e);return e.defaultPrevented?'prevented':'not-prevented';}})()"
    ))
}

#[test]
#[ignore = "启动程序窗口;在沙盒里运行:tools/sandbox/run-ui-tests.ps1 -Tests fix1119_ui"]
fn fix1119() {
    let mut r = Report::new_in(SUB, "2026-11-19 实测修复", "fix1119");
    let dicts = ui::three_dicts();
    let tmp = Tmp::new("fix1119");
    let t = tmp.path();
    settings(t, &dicts, 4);
    let app = App::launch(t);
    let s = wait_ready(&app);
    let ready = s["dicts"].as_array().map_or(0, |a| a.iter().filter(|d| d["state"] == "ready").count());
    r.check("准备", ready >= 3, format!("{ready} 本词典就绪"));
    let _ = app.action("enable_all_online", json!({}));
    let _ = wait_ready(&app);

    // ---------- B-01:04、17 的说明文字 ----------
    for theme in [4u64, 17] {
        let _ = app.action("set_theme", json!({"preset": theme}));
        let _ = app.action("set_view", json!({"view": "settings/translate"}));
        shot(&app, &mut r, "B-01", &format!("b01-theme{theme:02}-translate.png"));
        let _ = app.action("set_view", json!({"view": "settings/dicts"}));
        shot(&app, &mut r, "B-01", &format!("b01-theme{theme:02}-dicts.png"));
    }
    let _ = app.action("set_theme", json!({"preset": 9}));

    // ---------- B-02、B-07:添加提示、Bing 行的开关对齐 ----------
    let junk = t.join("readme.txt");
    fs::write(&junk, b"x").unwrap();
    let add = app.action(
        "add_dicts",
        json!({"paths": [junk.display().to_string(), dicts[0].display().to_string()]}),
    );
    r.check("B-02", add.as_ref().is_ok_and(|v| v["added"] == 0 && v["skipped"] == 2), format!("加一个 txt 和一个已有的:{add:?}"));
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    let st = state(&app);
    r.note("B-02", format!("标题栏:{}", st["status"]));
    shot(&app, &mut r, "B-02/B-07", "b02-b07-dicts-notice.png");

    // ---------- A-05:移除前确认 ----------
    let first = st["dicts"][0]["slot"].as_u64().unwrap_or(0);
    let ask = app.action("ask_remove_dict", json!({"slot": first}));
    r.ok("A-05", ask);
    let after = state(&app);
    r.check("A-05", after["dicts"].as_array().map_or(0, Vec::len) == st["dicts"].as_array().map_or(0, Vec::len), "点 × 后还没移除");
    shot(&app, &mut r, "A-05", "a05-remove-confirm.png");

    // ---------- B-06、A-06、A-07:侧栏和星标 ----------
    let _ = app.action("set_view", json!({"view": "lookup"}));
    for w in ["Reuters was first to report earlier on Wednesday that the deal", "tabulator", "nice", "abandon"] {
        if let Ok(q) = app.lookup(w) {
            let _ = app.wait_page(q);
        }
    }
    let _ = app.action("vocab_star", json!({"on": true}));
    if let Ok(q) = app.lookup("international") {
        let _ = app.wait_page(q);
    }
    let _ = app.action("vocab_star", json!({"on": true}));
    if let Ok(q) = app.lookup("go") {
        let _ = app.wait_page(q);
    }
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    let _ = app.action("select", json!({"list": "history", "index": 0, "mode": "browse"}));
    shot(&app, &mut r, "B-06/A-06/A-07", "b06-history-selected.png");
    let n = state(&app)["search_history"]["count"].as_u64().unwrap_or(0);
    r.check("R-05", n > 300, format!("历史 {n} 条;截图 b06-history-selected.png 右边应有滚动条"));
    let _ = app.action("set_sidebar", json!({"view": "vocab"}));
    let _ = app.action("select", json!({"list": "vocab", "index": 1, "mode": "browse"}));
    shot(&app, &mut r, "B-06", "b06-vocab-selected.png");

    // ---------- B-04:焦点在词条区时 Ctrl+D、Ctrl+1/2/3 ----------
    if let Ok(q) = app.lookup("hello") {
        let _ = app.wait_page(q);
    }
    let before = state(&app)["vocab"]["star"].clone();
    let res = ctrl_in_entry(&app, "d");
    let ok = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"] != before["on"]).is_ok();
    r.check("B-04", ok, format!("词条区里按 Ctrl+D:{res:?},星标 {} → {}", before["on"], state(&app)["vocab"]["star"]["on"]));
    shot(&app, &mut r, "A-07", "a07-star-on.png");
    let res = ctrl_in_entry(&app, "2");
    let ok = app.wait_state(Duration::from_secs(5), |s| s["sidebar"]["view"] == "history").is_ok();
    r.check("B-04", ok, format!("词条区里按 Ctrl+2 切到历史:{res:?}"));
    let res = ctrl_in_entry(&app, "1");
    let ok = app.wait_state(Duration::from_secs(5), |s| s["sidebar"]["view"] == "candidates").is_ok();
    r.check("B-04", ok, format!("词条区里按 Ctrl+1 切到候选:{res:?}"));
    let _ = ctrl_in_entry(&app, "d");
    let _ = app.wait_state(Duration::from_secs(5), |s| s["vocab"]["star"]["on"] == false);
    shot(&app, &mut r, "A-07", "a07-star-off.png");

    // ---------- B-05:星标上鼠标停留的提示 ----------
    // 沙盒里的桌面,不是用户的桌面:把真实的鼠标移到星标上,截整个屏幕(提示若被词条区的原生窗口挡住,这里看得出来)
    let _ = app.action("set_sidebar", json!({"view": "history"}));
    // 沙盒的屏幕比窗口窄:先把窗口挪到左上角、缩小,星标才在屏幕里
    let hwnd = state(&app)["window"]["hwnd"].as_i64().unwrap_or(0);
    let _ = ps(&format!(
                "Add-Type -Name U -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool MoveWindow(System.IntPtr h,int x,int y,int w,int ht,bool r);';\
                 [W.U]::MoveWindow([System.IntPtr]{hwnd}, 40, 40, 1400, 1000, $true) | Out-Null"
    ));
    std::thread::sleep(Duration::from_millis(800));
    let _ = app.idle();
    // 窗口窄了,标签放不下,右端出现 ⌄
    shot(&app, &mut r, "A-07", "a07-narrow-toggle.png");
    let st = state(&app);
    let w = &st["window"];
    let (Some(cx0), Some(cy0), Some(scale)) = (w["client"]["x"].as_f64(), w["client"]["y"].as_f64(), w["scale"].as_f64()) else {
        r.fail("B-05", format!("没有窗口位置:{w}"));
        r.finish();
        return;
    };
    let b = &w["star_bounds"];
    if let (Some(x), Some(y), Some(bw), Some(bh)) = (b["x"].as_f64(), b["y"].as_f64(), b["width"].as_f64(), b["height"].as_f64()) {
        let px = (cx0 + (x + bw / 2.) * scale).round() as i64;
        let py = (cy0 + (y + bh / 2.) * scale).round() as i64;
        r.note("B-05", format!("星标 {bw}×{bh}(逻辑像素),屏幕位置 ({px}, {py}),缩放 {scale}"));
        let _ = app.action("foreground", json!({"hwnd": w["hwnd"]}));
        let out = t.join("b05-hover.png");
        let script = format!(
            "Add-Type -AssemblyName System.Drawing; Add-Type -AssemblyName System.Windows.Forms;\
             Add-Type -Name U -Namespace W -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x,int y);';\
             [W.U]::SetCursorPos({}, {}) | Out-Null; Start-Sleep -Milliseconds 150; [W.U]::SetCursorPos({px}, {py}) | Out-Null;\
             Start-Sleep -Milliseconds 1800;\
             $s=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $bmp=New-Object System.Drawing.Bitmap $s.Width,$s.Height;\
             $g=[System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($s.Location,[System.Drawing.Point]::Empty,$s.Size);\
             $bmp.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png)",
            px - 40,
            py + 40,
            out.display()
        );
        let ran = ps(&script);
        match fs::read(&out) {
            Ok(png) => {
                save("b05-hover-screen.png", &png);
                r.note("B-05", "截图 b05-hover-screen.png(整个屏幕,鼠标停在星标上 1.8 秒)");
            }
            Err(e) => r.fail("B-05", format!("没有截到屏幕:{e};{ran:?}")),
        }
    } else {
        r.fail("B-05", format!("没有星标的位置:{b}"));
    }

    // ---------- A-03:选文件框只列 .mdx ----------
    // 看类型下拉框的默认值,以及框能正常打开、关掉
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    let _ = app.idle();
    let opened = app.action("open_add_dialog", json!({}));
    r.ok("A-03", opened);
    std::thread::sleep(Duration::from_millis(2500));
    let out = t.join("a03-dialog.png");
    let script = format!(
        "Add-Type -AssemblyName System.Drawing; Add-Type -AssemblyName System.Windows.Forms;\
         $s=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $bmp=New-Object System.Drawing.Bitmap $s.Width,$s.Height;\
         $g=[System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($s.Location,[System.Drawing.Point]::Empty,$s.Size);\
         $bmp.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png);\
         [System.Windows.Forms.SendKeys]::SendWait('{{ESC}}')",
        out.display()
    );
    let ran = ps(&script);
    match fs::read(&out) {
        Ok(png) => {
            save("a03-dialog-screen.png", &png);
            r.note("A-03", "截图 a03-dialog-screen.png(整个屏幕,选文件框打开时)");
        }
        Err(e) => r.fail("A-03", format!("没有截到屏幕:{e};{ran:?}")),
    }
    let back = app.wait_state(Duration::from_secs(10), |s| s["view"] == "settings/dicts");
    r.check("A-03", back.is_ok(), "按 Esc 关掉选文件框后程序照常响应");

    // ---------- A-04:拖动手柄的抓手光标(沙盒里的真实鼠标) ----------
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    let _ = app.idle();
    std::thread::sleep(Duration::from_millis(500));
    let st = state(&app);
    let w = &st["window"];
    let g = &w["grip_bounds"];
    if let (Some(cx0), Some(cy0), Some(scale), Some(x), Some(y), Some(gw), Some(gh)) = (
        w["client"]["x"].as_f64(),
        w["client"]["y"].as_f64(),
        w["scale"].as_f64(),
        g["x"].as_f64(),
        g["y"].as_f64(),
        g["width"].as_f64(),
        g["height"].as_f64(),
    ) {
        let gx = (cx0 + (x + gw / 2.) * scale).round() as i64;
        let gy = (cy0 + (y + gh / 2.) * scale).round() as i64;
        let _ = app.action("foreground", json!({"hwnd": w["hwnd"]}));
        let out = t.join("a04.txt");
        let script = format!(
            "Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class M {{
  [StructLayout(LayoutKind.Sequential)] public struct CI {{ public int cb; public int flags; public IntPtr h; public int x; public int y; }}
  [DllImport(\"user32.dll\")] static extern bool GetCursorInfo(ref CI c);
  [DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y);
  [DllImport(\"user32.dll\")] public static extern void mouse_event(int f, int x, int y, int d, IntPtr e);
  [DllImport(\"user32.dll\")] static extern IntPtr LoadCursor(IntPtr i, int n);
  public static long Cur() {{ var c = new CI(); c.cb = Marshal.SizeOf(c); GetCursorInfo(ref c); return c.h.ToInt64(); }}
  public static long Arrow() {{ return LoadCursor(IntPtr.Zero, 32512).ToInt64(); }}
}}
'@;
             $o=@(); $o+='arrow=' + [M]::Arrow();
             [M]::SetCursorPos({gx}, {}) | Out-Null; Start-Sleep -Milliseconds 300;
             [M]::SetCursorPos({gx}, {gy}) | Out-Null; Start-Sleep -Milliseconds 600; $o+='hover=' + [M]::Cur();
             [M]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 200;
             for($i=1;$i -le 12;$i++){{ [M]::SetCursorPos({gx}, {gy} + $i*6) | Out-Null; Start-Sleep -Milliseconds 40 }}
             Start-Sleep -Milliseconds 500; $o+='drag=' + [M]::Cur();
             for($i=11;$i -ge 0;$i--){{ [M]::SetCursorPos({gx}, {gy} + $i*6) | Out-Null; Start-Sleep -Milliseconds 40 }}
             [M]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 300;
             [M]::SetCursorPos({gx} + 400, {gy}) | Out-Null; Start-Sleep -Milliseconds 600; $o+='away=' + [M]::Cur();
             $o | Set-Content -Path '{}'",
            gy - 80,
            out.display()
        );
        let ran = ps(&script);
        let text = fs::read_to_string(&out).unwrap_or_default();
        let val = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).and_then(|v| v.trim().parse::<i64>().ok());
        let (arrow, hover, drag, away) = (val("arrow"), val("hover"), val("drag"), val("away"));
        r.note("A-04", format!("手柄在屏幕 ({gx}, {gy});系统光标句柄:箭头 {arrow:?},停在手柄上 {hover:?},拖动中 {drag:?},移开后 {away:?}"));
        if arrow.is_none() {
            r.fail("A-04", format!("没有读到光标:{ran:?}"));
        }
        r.check("A-04", hover.is_some() && hover != arrow, "停在手柄上:不是箭头(张开的手)");
        r.check("A-04", drag.is_some() && drag != arrow && drag != hover, "拖动中:不是箭头,也和张开的手不同(握紧的手)");
        r.check("A-04", away.is_some() && away == arrow, "放开、移开后:回到箭头");
        let order_kept = state(&app)["dicts"][0]["slot"] == st["dicts"][0]["slot"];
        r.check("A-04", order_kept, "拖回原处放下:顺序没变");
    } else {
        r.fail("A-04", format!("没有手柄的位置:{}", w["grip_bounds"]));
    }

    // ---------- B-03:复制一份的文件夹 ----------
    let good = Spec::new("2.0", Comp::Zlib).build();
    for dir in ["copy-a", "copy-b"] {
        fs::create_dir_all(t.join(dir)).unwrap();
        fs::write(t.join(dir).join("syn.mdx"), &good).unwrap();
    }
    for dir in ["copy-a", "copy-b"] {
        let _ = app.action("add_dict_folder", json!({"path": t.join(dir).display().to_string()}));
        let _ = app.wait_state(Duration::from_secs(30), |s| s["folder_scan"]["running"] == false);
        let _ = wait_ready(&app);
    }
    let st = state(&app);
    let last = &st["folder_scan"]["last"];
    r.check("B-03", last["added"] == 0 && last["same_content"] == 1, format!("第二个文件夹:{last}"));
    let syn = st["dicts"].as_array().map_or(0, |a| a.iter().filter(|d| d["path"].as_str().is_some_and(|p| p.ends_with("syn.mdx"))).count());
    r.check("B-03", syn == 1, format!("列表里 syn.mdx {syn} 本"));
    let _ = app.action("set_view", json!({"view": "settings/dicts"}));
    shot(&app, &mut r, "B-03", "b03-folder-copy-notice.png");
    save("state-final.json", &serde_json::to_vec_pretty(&st).unwrap_or_default());

    r.ok("退出", app.quit(t));
    r.finish();
}
