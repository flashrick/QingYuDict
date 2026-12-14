//! 第 2 层检查的公共部分(架构文档 7.5.8):启动与关闭程序、调用调试接口、记录结果、A-04 的目录比对。

#![allow(dead_code)]

pub mod http;
pub mod mcp;
pub mod snapshot;
pub mod system;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

/// 检查程序生成的报告、状态快照、截图放在这里(验收时复制到 `docs/验收/证据/第4阶段/`)
pub fn out_dir() -> PathBuf {
    out_dir_in("stage4")
}

/// `<target>/qy-itest/<sub>`
pub fn out_dir_in(sub: &str) -> PathBuf {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_qingyu"));
    // <target>/<profile>/qingyu.exe
    let dir = exe.parent().and_then(Path::parent).expect("可执行文件的目录").join("qy-itest").join(sub);
    fs::create_dir_all(&dir).expect("创建输出目录");
    dir
}

pub fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_qingyu"))
}

/// 测试词典目录必须存在:单独运行第 2 层检查时找不到词典是失败,不是跳过(A-02)
pub fn require_dicts() {
    let dir = realdict::dicts_dir();
    assert!(
        dir.is_dir(),
        "找不到测试词典目录 {}(用环境变量 QINGYU_TEST_DICTS 指定);第 2 层检查需要真实词典",
        dir.display()
    );
}

/// 3 本词典,顺序即显示顺序:朗文 5++、牛津 9、21 世纪
pub fn three_dicts() -> Vec<PathBuf> {
    require_dicts();
    [realdict::dicts::LDOCE.to_string(), realdict::find_dict("牛津高阶", ".mdx"), realdict::dicts::C21.to_string()]
        .iter()
        .map(|f| realdict::dict_path(f))
        .collect()
}

/// 在测试进程里先把索引建好(与程序同一份代码),同时得到用来算期望值的词典
pub fn prebuild(dicts: &[PathBuf], index_dir: &Path) -> Vec<Arc<dict_core::LocalDict>> {
    fs::create_dir_all(index_dir).expect("创建索引目录");
    let cache = mdx::BlockCache::new(64 << 20);
    dicts
        .iter()
        .map(|p| {
            Arc::new(
                dict_core::LocalDict::open(p, index_dir, cache.clone(), &mut |_, _, _| {})
                    .unwrap_or_else(|e| panic!("打开 {} 失败: {e}", p.display())),
            )
        })
        .collect()
}

/// 写 `settings.toml`。`extra` 是额外的顶层设置行。
pub fn write_settings(path: &Path, dicts: &[PathBuf], extra: &str) {
    let mut s = String::from("theme = 9\ncapture_enabled = false\n");
    s.push_str(extra);
    for d in dicts {
        let _ = write!(s, "\n[[dict]]\npath = '{}'\n", d.display());
    }
    fs::create_dir_all(path.parent().unwrap()).expect("创建配置目录");
    fs::write(path, s).expect("写设置");
}

/// 启动 `qingyu.exe`。`env` 是要设的环境变量;会改变 WebView2 行为的变量一律去掉。
pub fn spawn(env: &[(&str, &Path)], log: &Path) -> Running {
    spawn_args(env, &[], log)
}

/// 同 [`spawn`],带命令行参数
pub fn spawn_args(env: &[(&str, &Path)], args: &[&std::ffi::OsStr], log: &Path) -> Running {
    let log_file = fs::File::create(log).expect("创建日志文件");
    let mut cmd = Command::new(exe());
    cmd.args(args);
    cmd.env_remove("QINGYU_DATA_DIR")
        .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .stdin(Stdio::null())
        .stdout(log_file.try_clone().expect("日志文件"))
        .stderr(log_file);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().expect("启动 qingyu.exe");
    Running { pid: child.id(), child: Some(child) }
}

/// 运行中的程序。丢弃时(用例中途出错)强制结束整个进程树。
pub struct Running {
    pub pid: u32,
    child: Option<Child>,
}

impl Running {
    /// 进程是否已退出
    pub fn exited(&mut self) -> bool {
        self.child.as_mut().is_none_or(|c| matches!(c.try_wait(), Ok(Some(_))))
    }

    pub fn wait_exit(&mut self, timeout: Duration) -> bool {
        system::wait_for(timeout, || self.exited())
    }

    /// 已退出时的退出码
    pub fn exit_code(&mut self) -> Option<i32> {
        self.child.as_mut().and_then(|c| c.try_wait().ok().flatten()).and_then(|s| s.code())
    }

    /// 强制结束
    pub fn kill(&mut self) {
        if !self.exited() {
            system::kill_tree(self.pid);
            self.wait_exit(Duration::from_secs(10));
        }
        self.child = None;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.child.is_some() && !self.exited() {
            system::kill_tree(self.pid);
        }
    }
}

/// 开着调试接口的程序
pub struct App {
    pub proc: Running,
    addr: String,
    token: String,
    pub endpoint: Value,
}

impl App {
    /// 测试模式启动:`QINGYU_DATA_DIR=<tmp>`,读 `<tmp>\cache\debug-endpoint.json`
    pub fn launch(tmp: &Path) -> App {
        Self::launch_args(tmp, &[])
    }

    /// 同 [`App::launch`],带命令行参数(如词典路径)
    pub fn launch_args(tmp: &Path, args: &[&std::ffi::OsStr]) -> App {
        let ep_file = tmp.join("cache").join("debug-endpoint.json");
        Self::launch_env(&[("QINGYU_DATA_DIR", tmp)], args, &ep_file, &tmp.join("app.log"))
    }

    /// 任意环境变量启动(如正常模式下改 `APPDATA` / `LOCALAPPDATA`),等 `ep_file` 出现
    pub fn launch_env(env: &[(&str, &Path)], args: &[&std::ffi::OsStr], ep_file: &Path, log: &Path) -> App {
        let mut proc = spawn_args(env, args, log);
        let mut endpoint = Value::Null;
        let found = system::wait_for(Duration::from_secs(30), || {
            if let Ok(text) = fs::read_to_string(ep_file)
                && let Ok(v) = serde_json::from_str::<Value>(&text)
                && v["pid"].as_u64() == Some(u64::from(proc.pid))
            {
                endpoint = v;
                return true;
            }
            false
        });
        if !found {
            proc.kill();
            panic!("30 秒内没有出现 {}(看 {})", ep_file.display(), log.display());
        }
        let url = endpoint["url"].as_str().expect("endpoint 里的 url").to_string();
        let addr = url.trim_start_matches("http://").split('/').next().unwrap_or("").to_string();
        let token = endpoint["token"].as_str().expect("endpoint 里的 token").to_string();
        App { proc, addr, token, endpoint }
    }

    /// 调用接口。`path` 是 `/debug` 之后的部分。2xx 以外返回 `Err("HTTP 状态 正文")`。
    pub fn call(&self, method: &str, path: &str, body: Option<Value>, timeout: Duration) -> Result<Value, String> {
        let body = body.map(|b| b.to_string().into_bytes());
        let r = http::request(&self.addr, method, &format!("/debug{path}"), Some(&self.token), body.as_deref(), timeout)
            .map_err(|e| format!("{method} {path}: {e}"))?;
        let text = String::from_utf8_lossy(&r.body).to_string();
        if !(200..300).contains(&r.status) {
            return Err(format!("{method} {path}: HTTP {} {text}", r.status));
        }
        serde_json::from_str(&text).map_err(|e| format!("{method} {path}: 回复不是 JSON({e}): {text}"))
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        self.call("GET", path, None, Duration::from_secs(15))
    }

    pub fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        // wait 和 eval 自己带超时,这里多等一些
        let ms = body["timeout_ms"].as_u64().unwrap_or(10_000) + 5_000;
        self.call("POST", path, Some(body), Duration::from_millis(ms.max(15_000)))
    }

    pub fn state(&self) -> Result<Value, String> {
        self.get("/state?candidates=200")
    }

    pub fn action(&self, name: &str, body: Value) -> Result<Value, String> {
        self.post(&format!("/action/{name}"), body)
    }

    /// 查词并等页面加载完,返回查询编号
    pub fn lookup(&self, word: &str) -> Result<u64, String> {
        let r = self.action("lookup", json!({"word": word}))?;
        let q = r["query"].as_u64().ok_or_else(|| format!("lookup {word} 没有开始新的查询: {r}"))?;
        self.wait_page(q)?;
        Ok(q)
    }

    pub fn wait_page(&self, query: u64) -> Result<(), String> {
        self.post("/wait", json!({"until": "page_ready", "query": query, "timeout_ms": 20000}))?;
        self.idle()
    }

    pub fn idle(&self) -> Result<(), String> {
        self.post("/wait", json!({"until": "idle", "timeout_ms": 20000})).map(|_| ())
    }

    /// 等到状态满足条件(用于页面发消息之后:消息到达前接口可能还是空闲的)
    pub fn wait_state(&self, timeout: Duration, f: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let start = Instant::now();
        loop {
            let s = self.get("/state?candidates=0")?;
            if f(&s) {
                return Ok(s);
            }
            if start.elapsed() >= timeout {
                return Err(format!("{} 毫秒内状态没有达到预期", timeout.as_millis()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// 在主窗口页面里执行脚本(函数体),返回脚本的值;脚本出错时返回 `Err`
    pub fn eval(&self, script: &str) -> Result<Value, String> {
        let r = self.post("/eval", json!({"script": script, "timeout_ms": 10000}))?;
        if r["ok"] == json!(true) { Ok(r["value"].clone()) } else { Err(format!("脚本出错: {}", r["error"])) }
    }

    /// 截图:(PNG, 宽, 高)
    pub fn screenshot(&self, target: &str) -> Result<(Vec<u8>, u32, u32), String> {
        let r = http::request(
            &self.addr,
            "GET",
            &format!("/debug/screenshot?target={target}"),
            Some(&self.token),
            None,
            Duration::from_secs(20),
        )
        .map_err(|e| format!("截图: {e}"))?;
        if r.status != 200 {
            return Err(format!("截图: HTTP {} {}", r.status, String::from_utf8_lossy(&r.body)));
        }
        let dim = |h: &str| r.header(h).and_then(|v| v.parse().ok()).ok_or_else(|| format!("截图缺少 {h}"));
        Ok((r.body.clone(), dim("X-Width")?, dim("X-Height")?))
    }

    /// 正常关闭:`quit`,等进程退出,再等用 `tmp` 的 WebView2 进程退出
    pub fn quit(mut self, tmp: &Path) -> Result<(), String> {
        let _ = self.post("/quit", json!({}));
        if !self.proc.wait_exit(Duration::from_secs(10)) {
            self.proc.kill();
            return Err("quit 之后 10 秒内进程没有退出,已强制结束".into());
        }
        self.proc.kill(); // 已退出:只是放掉 Child
        let needle = tmp.to_string_lossy().to_string();
        if !system::wait_for(Duration::from_secs(10), || system::webviews_with(&needle).is_empty()) {
            return Err("进程退出后 10 秒内还有 WebView2 进程在用测试目录".into());
        }
        Ok(())
    }
}

/// 删除目录;文件被占用时重试几次
pub fn remove_dir(path: &Path) {
    for _ in 0..20 {
        if fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("没能删除 {}", path.display());
}

/// 测试用的临时目录,离开作用域时删除。
/// 默认在系统临时目录下;设了 `QY_TEST_TMP` 就放在那个目录下,
/// 设了 `QY_KEEP_TMP=1` 就不删(排查失败时看程序日志用)。
pub struct Tmp(PathBuf);

impl Tmp {
    pub fn new(tag: &str) -> Tmp {
        let base = std::env::var_os("QY_TEST_TMP").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let p = base.join("qingyu-tests").join(format!("{}-{tag}", std::process::id()));
        remove_dir(&p);
        fs::create_dir_all(&p).expect("创建临时目录");
        Tmp(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        if std::env::var_os("QY_KEEP_TMP").is_some_and(|v| v == "1") {
            eprintln!("保留临时目录 {}", self.0.display());
            return;
        }
        remove_dir(&self.0);
    }
}

// ---------------- 结果记录 ----------------

pub struct Item {
    pub id: String,
    pub failures: Vec<String>,
    pub notes: Vec<String>,
}

/// 每条检查的结果先记下来,最后统一断言(一条不通过不影响后面的检查)
pub struct Report {
    name: String,
    /// 报告放在 `qy-itest/<sub>` 下,标题用 `title`
    sub: String,
    title: String,
    items: Vec<Item>,
    started: SystemTime,
}

impl Report {
    pub fn new(name: &str) -> Report {
        Report::new_in("stage4", "第 4 阶段", name)
    }

    pub fn new_in(sub: &str, title: &str, name: &str) -> Report {
        Report {
            name: name.to_string(),
            sub: sub.to_string(),
            title: title.to_string(),
            items: Vec::new(),
            started: SystemTime::now(),
        }
    }

    fn item(&mut self, id: &str) -> &mut Item {
        if let Some(i) = self.items.iter().position(|i| i.id == id) {
            return &mut self.items[i];
        }
        self.items.push(Item { id: id.to_string(), failures: Vec::new(), notes: Vec::new() });
        self.items.last_mut().unwrap()
    }

    /// 条件不成立时记一条不通过
    pub fn check(&mut self, id: &str, ok: bool, what: impl Into<String>) {
        let what = what.into();
        let item = self.item(id);
        if ok {
            item.notes.push(format!("✓ {what}"));
        } else {
            item.failures.push(what);
        }
    }

    pub fn fail(&mut self, id: &str, what: impl Into<String>) {
        self.item(id).failures.push(what.into());
    }

    pub fn note(&mut self, id: &str, what: impl Into<String>) {
        self.item(id).notes.push(what.into());
    }

    /// `Err` 时记为不通过并返回 `None`
    pub fn ok<T>(&mut self, id: &str, r: Result<T, String>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.fail(id, e);
                None
            }
        }
    }

    /// 写报告(`report-<名称>.md`),有不通过的就让用例失败
    pub fn finish(self) {
        let mut md = format!("# {}第 2 层检查:{}\n\n", self.title, self.name);
        let secs = self.started.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.);
        let _ = writeln!(md, "用时 {secs:.1} 秒。\n");
        let _ = writeln!(md, "| 编号 | 结果 |\n|---|---|");
        for i in &self.items {
            let _ = writeln!(md, "| {} | {} |", i.id, if i.failures.is_empty() { "通过" } else { "**不通过**" });
        }
        for i in &self.items {
            let _ = writeln!(md, "\n## {}\n", i.id);
            for f in &i.failures {
                let _ = writeln!(md, "- ✗ {f}");
            }
            for n in &i.notes {
                let _ = writeln!(md, "- {n}");
            }
        }
        let path = out_dir_in(&self.sub).join(format!("report-{}.md", self.name));
        fs::write(&path, &md).expect("写报告");
        eprintln!("{md}\n报告: {}", path.display());
        let failed: Vec<&str> = self.items.iter().filter(|i| !i.failures.is_empty()).map(|i| i.id.as_str()).collect();
        assert!(failed.is_empty(), "不通过: {failed:?}(详见 {})", path.display());
    }
}

/// 写一个证据文件(状态快照、截图等)
pub fn save(name: &str, data: &[u8]) {
    fs::write(out_dir().join(name), data).expect("写证据文件");
}

/// 写到 `qy-itest/<sub>` 下
pub fn save_in(sub: &str, name: &str, data: &[u8]) {
    fs::write(out_dir_in(sub).join(name), data).expect("写证据文件");
}

// ---------------- A-04 ----------------

/// 用户自己的数据目录和可执行文件旁的 WebView2 目录,检查前后各记一次
pub struct UserDirs {
    before: Vec<snapshot::Snapshot>,
    /// 凭据管理器里 `QingYuDict/` 开头的凭据(名字, 修改时间)
    creds: Result<Vec<(String, u64)>, String>,
}

fn user_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(v) = std::env::var_os(var) {
            roots.push(PathBuf::from(v).join("QingYuDict"));
        }
    }
    // 可执行文件旁 WebView2 的默认数据目录
    roots.push(PathBuf::from(format!("{}.WebView2", exe().display())));
    roots
}

impl UserDirs {
    /// 用户自己的 `qingyu.exe` 在运行时会正常地改这些目录,干扰比对:先让用户关掉
    pub fn before() -> UserDirs {
        let mine = std::process::id();
        let running: Vec<u32> = system::processes()
            .into_iter()
            .filter(|p| p.name.eq_ignore_ascii_case("qingyu.exe") && p.pid != mine)
            .map(|p| p.pid)
            .collect();
        assert!(running.is_empty(), "请先关掉正在运行的 qingyu.exe(进程号 {running:?}),它会改动用户数据目录,干扰 A-04 的比对");
        UserDirs {
            before: user_roots().iter().map(|r| snapshot::take(r)).collect(),
            creds: platform::secrets::list_stored(),
        }
    }

    pub fn after(self, r: &mut Report) {
        let creds = platform::secrets::list_stored();
        r.check(
            "A-04",
            self.creds.is_ok() && creds == self.creds,
            format!(
                "凭据管理器里 QingYuDict/ 开头的凭据前后一致({} 条:{:?})",
                self.creds.as_ref().map_or(0, Vec::len),
                self.creds.as_ref().map(|c| c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>())
            ),
        );
        for b in &self.before {
            let a = snapshot::take(&b.root);
            let d = snapshot::diff(b, &a);
            r.check(
                "A-04",
                d.is_empty(),
                format!(
                    "{}({} 项)前后一致{}",
                    b.root.display(),
                    b.files.len(),
                    if d.is_empty() { String::new() } else { format!(":{}", d.iter().take(10).cloned().collect::<Vec<_>>().join(";")) }
                ),
            );
        }
    }
}
