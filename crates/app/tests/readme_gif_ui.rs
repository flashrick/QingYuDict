//! 给 README 录演示动画的素材:启动程序,通过调试接口操作,一帧一帧截图。
//!
//!   powershell -File tools\sandbox\run-ui-tests.ps1 -Tests readme_gif_ui
//!
//! 帧写到 `build\qy-itest\readme\<场景>\<序号>_<停留毫秒>.png`,再由 `tools\readme-gifs.py` 合成 GIF。
//! 只截程序自己的窗口,不碰真实桌面;放进 Windows 沙盒里运行。
//! 沙盒没有网络,所以只录本地词典的场景。

mod ui;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use ui::{App, Tmp};

const SUB: &str = "readme";

struct Scene {
    dir: PathBuf,
    n: usize,
}

impl Scene {
    fn new(name: &str) -> Scene {
        let dir = ui::out_dir_in(SUB).join(name);
        ui::remove_dir(&dir);
        fs::create_dir_all(&dir).expect("创建场景目录");
        Scene { dir, n: 0 }
    }

    /// 截一帧,`hold_ms` 是这一帧在动画里停留多久
    fn shot(&mut self, app: &App, target: &str, hold_ms: u32) {
        std::thread::sleep(Duration::from_millis(250));
        match app.screenshot(target) {
            Ok((png, _, _)) => {
                self.n += 1;
                fs::write(self.dir.join(format!("{:03}_{hold_ms}.png", self.n)), png).expect("写帧");
            }
            Err(e) => eprintln!("截图失败 {target}: {e}"),
        }
    }
}

fn launch(tmp: &Tmp) -> App {
    let t = tmp.path();
    let dicts = ui::three_dicts();
    ui::prebuild(&dicts, &t.join("cache").join("index"));
    ui::write_settings(&t.join("config").join("settings.toml"), &dicts, "developer_mode = true\ndebug_api = true\n");
    let app = App::launch(t);
    app.post("/options", json!({"activate_popups": false, "open_external": false})).expect("设置调试选项");
    let _ = app.post("/wait", json!({"until": "dicts_ready", "timeout_ms": 60000}));
    app
}

fn online_reachable() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    for _ in 0..3 {
        let ok = "cn.bing.com:443"
            .to_socket_addrs()
            .ok()
            .and_then(|mut a| a.next())
            .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3)).is_ok());
        if ok {
            return true;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    false
}

fn popup_ids(app: &App) -> Vec<u64> {
    app.state()
        .ok()
        .and_then(|s| s["popups"].as_array().cloned())
        .map(|a| a.iter().filter_map(|p| p["id"].as_u64()).collect())
        .unwrap_or_default()
}

#[test]
#[ignore = "第 2 层:启动程序,放进沙盒运行"]
fn readme_frames() {
    let tmp = Tmp::new("readme");
    let app = launch(&tmp);
    let act = |name: &str, body: Value| {
        if let Err(e) = app.action(name, body) {
            eprintln!("{name}: {e}");
        }
    };

    // 1. 查词:边输入边出候选,回车查 went,看到"go 的变形"
    let mut s = Scene::new("lookup");
    act("set_view", json!({"view": "lookup"}));
    app.idle().ok();
    s.shot(&app, "main", 700);
    for prefix in ["w", "we", "wen", "went"] {
        act("set_text", json!({"text": prefix}));
        app.idle().ok();
        s.shot(&app, "main", 450);
    }
    if let Ok(q) = app.lookup("went") {
        let _ = q;
    }
    s.shot(&app, "main", 2200);
    act("key", json!({"keys": "ctrl-d", "target": "main"}));
    s.shot(&app, "main", 1500);
    for w in ["serene", "studies"] {
        let _ = app.lookup(w);
        act("key", json!({"keys": "ctrl-d", "target": "main"}));
        s.shot(&app, "main", 1800);
    }

    // 2. 取词框:弹出、加载、出结果
    let mut s = Scene::new("popup");
    let before = popup_ids(&app);
    act("popup", json!({"text": "serene", "at": [900, 200]}));
    let id = ui::system::wait_for(Duration::from_secs(10), || popup_ids(&app).iter().any(|i| !before.contains(i)))
        .then(|| popup_ids(&app).into_iter().find(|i| !before.contains(i)))
        .flatten();
    if let Some(id) = id {
        let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}));
        std::thread::sleep(Duration::from_millis(800));
        let t = format!("popup:{id}");
        s.shot(&app, &t, 2000);
        let _ = app.action("popup_action", json!({"id": id, "op": "lookup", "word": "went"}));
        let _ = app.post("/wait", json!({"until": "popup_ready", "popup": id, "timeout_ms": 20000}));
        std::thread::sleep(Duration::from_millis(800));
        s.shot(&app, &t, 2200);
        let _ = app.action("popup_action", json!({"id": id, "op": "pin"}));
        s.shot(&app, &t, 1800);
        let _ = app.action("popup_action", json!({"id": id, "op": "close"}));
    }

    // 3. 各个页面一览
    let mut s = Scene::new("tour");
    for v in ["lookup", "vocab", "settings/dicts", "settings/shortcuts", "settings/appearance"] {
        act("set_view", json!({"view": v}));
        app.idle().ok();
        std::thread::sleep(Duration::from_millis(600));
        s.shot(&app, "main", 1600);
    }

    // 4. 换主题
    let mut s = Scene::new("themes");
    act("set_view", json!({"view": "lookup"}));
    let _ = app.lookup("serene");
    for n in [9, 3, 14, 6] {
        act("set_theme", json!({"preset": n}));
        app.idle().ok();
        std::thread::sleep(Duration::from_millis(900));
        s.shot(&app, "main", 1500);
    }

    // 5. 在线词典:只在沙盒开了网络(run-ui-tests.ps1 -Network)时录
    if online_reachable() {
        let _ = app.post("/options", json!({"online": {"block_external": false}}));
        act("enable_all_online", json!({}));
        let mut s = Scene::new("online");
        act("set_view", json!({"view": "lookup"}));
        let _ = app.lookup("serene");
        s.shot(&app, "main", 1200);
        for _ in 0..2 {
            std::thread::sleep(Duration::from_secs(2));
            s.shot(&app, "main", 1000);
        }
        std::thread::sleep(Duration::from_secs(3));
        let keys = app
            .eval("return Array.from(document.querySelectorAll('section.qy-dict')).map(function (s) { return +s.dataset.dict; });")
            .ok()
            .and_then(|v| v.as_array().and_then(|a| a.last().and_then(Value::as_u64)));
        if let Some(k) = keys {
            act("scroll_to_dict", json!({"key": k}));
        }
        std::thread::sleep(Duration::from_millis(800));
        s.shot(&app, "main", 2800);
    }

    let _ = app.quit(tmp.path());
}
