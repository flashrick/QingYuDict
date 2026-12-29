//! 设置 · 同步(第 11 阶段,架构文档 12.18、12.19):启动同步线程、接收状态、页面、调试接口。
//!
//! 同步引擎在 `sync` crate 里,这里只把它接到程序上:数据库线程([`crate::words_db::Db`])、
//! 凭据管理器、外部链接、界面。授权码不经过这里的任何日志;verifier 只在同步线程里。

use std::sync::{Arc, Mutex};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use sync::engine::{self, Cmd, Config, Handle, Timing};
use sync::oauth::Endpoints;
use sync::round::Tuning;
use sync::status::{State, Status};

use crate::debug::server::ApiError;
use crate::window::MainWindow;
use crate::words_db::{Db, SyncInit};

/// 测试模式下用的环境变量:改本机标识,模拟"复制到另一台电脑"(12.19 的 `fingerprint_salt`)。
/// 本机标识在打开数据库时就要用,调试选项来不及,所以用环境变量
pub const SALT_VAR: &str = "QINGYU_SYNC_FINGERPRINT_SALT";

/// 确认行
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Confirm {
    Disconnect,
    /// 设备编号、名字
    Remove(String, String),
}

pub(crate) struct SyncUi {
    /// 退出时和数据库的关闭共用:先停同步,再关数据库
    pub handle: Arc<Mutex<Option<Handle>>>,
    sender: Option<async_channel::Sender<Cmd>>,
    pub status: Status,
    pub started: bool,
    code: Option<(Entity<InputState>, Subscription)>,
    pub confirm: Option<Confirm>,
    /// 测试模式:假服务器的地址(没有时不连 Dropbox,12.14)
    pub endpoints: Option<Endpoints>,
    pub timing: Timing,
    pub tuning: Tuning,
    /// 已经处理过的授权错误(授权码不对时只清空一次输入框)
    seen_error: Option<String>,
}

impl Default for SyncUi {
    fn default() -> Self {
        SyncUi {
            handle: Arc::default(),
            sender: None,
            status: Status::default(),
            started: false,
            code: None,
            confirm: None,
            endpoints: None,
            timing: Timing { quit_ms: 2_500, ..Timing::default() },
            tuning: Tuning::default(),
            seen_error: None,
        }
    }
}

fn computer_name() -> String {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "这台电脑".into())
}

fn random32() -> [u8; 32] {
    let mut out = [0u8; 32];
    if let Ok(hex) = ::platform::secrets::random_token() {
        for (i, b) in out.iter_mut().enumerate() {
            *b = hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
        }
    }
    out
}

/// 打开数据库时核对本机标识用(12.12)
pub(crate) fn sync_init() -> SyncInit {
    let dirs = settings::dirs();
    let salt = if dirs.is_test() { std::env::var(SALT_VAR).unwrap_or_default() } else { String::new() };
    let user = std::env::var("USERNAME").unwrap_or_default();
    let config = dirs.config.display().to_string();
    let fingerprint = sync::fingerprint(&[&computer_name(), &user, &config, &salt]);
    let spare_device = random32()[..8].iter().map(|b| format!("{b:02x}")).collect();
    SyncInit { fingerprint, spare_device }
}

/// 同步引擎看到的本机
struct AppHost {
    db: Db,
    status: async_channel::Sender<Status>,
    urls: async_channel::Sender<String>,
}

impl sync::round::Host for AppHost {
    fn db<R, F>(&self, f: F) -> Result<R, String>
    where
        R: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    {
        self.db.run_sync(f)
    }
    fn changed(&self, c: sync::store::Changed) {
        self.db.reload(c);
    }
    fn now_ms(&self) -> i64 {
        crate::wordlog::now_ms()
    }
    fn random(&self) -> [u8; 32] {
        random32()
    }
    fn secret_get(&self, name: &str) -> Option<String> {
        ::platform::secrets::get(name).ok().flatten()
    }
    fn secret_set(&self, name: &str, value: &str) -> Result<(), String> {
        ::platform::secrets::set(name, value)
    }
    fn computer_name(&self) -> String {
        computer_name()
    }
    fn open_url(&self, url: &str) {
        let _ = self.urls.try_send(url.to_string());
    }
    fn status(&self, s: Status) {
        let _ = self.status.try_send(s);
    }
}

fn danger() -> Hsla {
    crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E))
}

fn when_text(at_ms: i64) -> String {
    let now = crate::wordlog::now_ms();
    let off = ::platform::time::utc_offset_ms();
    let t = crate::vocab_page::time_text(at_ms, now, off);
    if t.contains(':') { format!("今天 {t}") } else { t }
}

impl MainWindow {
    fn sync_send(&self, c: Cmd) {
        if let Some(s) = &self.sync_ui.sender {
            let _ = s.try_send(c);
        }
    }

    /// 数据库读完之后启动同步线程(12.4)
    pub(crate) fn start_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self.words_db.clone() else { return };
        if self.sync_ui.started {
            return;
        }
        self.sync_ui.started = true;
        let (stx, srx) = async_channel::unbounded::<Status>();
        let (utx, urx) = async_channel::unbounded::<String>();
        let host = Arc::new(AppHost { db: db.clone(), status: stx, urls: utx });
        let test = settings::dirs().is_test();
        let endpoints = match (&self.sync_ui.endpoints, test) {
            (Some(e), _) => e.clone(),
            // 测试模式下没有替换时不连 Dropbox(连接会被拒绝,见 sync_connect)
            (None, true) => Endpoints::single("http://127.0.0.1:9"),
            (None, false) => Endpoints::dropbox(),
        };
        let cfg = Config {
            app_key: sync::DROPBOX_APP_KEY.into(),
            endpoints,
            timing: self.sync_ui.timing.clone(),
            tuning: self.sync_ui.tuning.clone(),
        };
        let handle = engine::start(host, cfg);
        let sender = handle.sender();
        let s2 = sender.clone();
        db.set_sync_hook(Some(Arc::new(move || {
            let _ = s2.try_send(Cmd::LocalChanged);
        })));
        self.sync_ui.sender = Some(sender);
        *self.sync_ui.handle.lock().unwrap() = Some(handle);

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(mut s) = srx.recv().await {
                // 只要最新的一份
                while let Ok(n) = srx.try_recv() {
                    s = n;
                }
                if this.update_in(cx, |this, window, cx| this.sync_status(s, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |_, cx| {
            while let Ok(url) = urx.recv().await {
                cx.update(|cx| {
                    if crate::debug::log::external_link(&url, "settings") {
                        cx.open_url(&url);
                    }
                });
            }
        })
        .detach();
    }

    fn sync_status(&mut self, s: Status, window: &mut Window, cx: &mut Context<Self>) {
        let warn_before = self.sync_ui.status.title_warning();
        if s.state == State::Authorizing {
            if self.sync_ui.code.is_none() {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("粘贴授权码"));
                let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
                    if let InputEvent::PressEnter { .. } = e {
                        this.sync_submit_code(cx);
                    }
                });
                input.update(cx, |st, cx| st.focus(window, cx));
                self.sync_ui.code = Some((input, sub));
            }
            if let Some(a) = &s.auth {
                if a.error.is_some() && a.error != self.sync_ui.seen_error && a.clear_input
                    && let Some((input, _)) = &self.sync_ui.code
                {
                    input.update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                self.sync_ui.seen_error = a.error.clone();
            }
        } else {
            self.sync_ui.code = None;
            self.sync_ui.seen_error = None;
        }
        let device_gone = match &self.sync_ui.confirm {
            Some(Confirm::Remove(id, _)) => !s.devices.iter().any(|d| d.id == *id && !d.removed),
            Some(Confirm::Disconnect) => s.account.is_none() || matches!(s.state, State::Disconnected),
            None => false,
        };
        if device_gone {
            self.sync_ui.confirm = None;
        }
        self.sync_ui.status = s;
        if warn_before != self.sync_ui.status.title_warning() {
            self.refresh_status(cx);
        }
        cx.notify();
    }

    /// 标题栏的提示(只在需要重新连接和版本较新时,12.18)
    pub(crate) fn sync_notice(&self) -> Option<String> {
        self.sync_ui.status.title_warning().map(str::to_string)
    }

    // ---------------- 操作(界面和调试接口共用) ----------------

    fn sync_ready(&self) -> Result<(), String> {
        let s = &self.sync_ui.status;
        if !self.sync_ui.started {
            return Err(sync::status::UNAVAILABLE.into());
        }
        match s.state {
            State::NotConfigured => Err(sync::status::NOT_CONFIGURED.into()),
            State::Unavailable => Err(sync::status::UNAVAILABLE.into()),
            _ => Ok(()),
        }
    }

    pub(crate) fn sync_connect(&mut self, step: &str, code: Option<String>, cx: &mut Context<Self>) -> Result<(), String> {
        self.sync_ready()?;
        let authorizing = self.sync_ui.status.state == State::Authorizing;
        match step {
            "start" => {
                if settings::dirs().is_test() && self.sync_ui.endpoints.is_none() {
                    return Err("测试模式下没有设置 sync.endpoints,不连接 Dropbox".into());
                }
                let s = &self.sync_ui.status.state;
                if !matches!(s, State::Disconnected | State::NeedsReauth { .. }) {
                    return Err("现在不能连接".into());
                }
                self.sync_send(Cmd::Connect);
            }
            "reopen" | "code" | "cancel" if !authorizing => {
                if step == "cancel" && self.sync_ui.status.state == State::AccountChoice {
                    self.sync_send(Cmd::Cancel);
                    return Ok(());
                }
                return Err("不在等待授权码".into());
            }
            "reopen" => {
                // 下一次收到状态时建一个新的空输入框
                self.sync_ui.code = None;
                self.sync_send(Cmd::Reopen);
            }
            "code" => self.sync_send(Cmd::Code(code.unwrap_or_default(), None)),
            "cancel" => self.sync_send(Cmd::Cancel),
            other => return Err(format!("step 应为 start、reopen、code 或 cancel,而不是 {other}")),
        }
        cx.notify();
        Ok(())
    }

    fn sync_submit_code(&mut self, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.sync_ui.code else { return };
        let code = input.read(cx).value().to_string();
        let _ = self.sync_connect("code", Some(code), cx);
    }

    pub(crate) fn sync_disconnect(&mut self, step: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.sync_ready()?;
        let connected = self.sync_ui.status.account.is_some() && !matches!(self.sync_ui.status.state, State::Disconnected | State::Authorizing | State::AccountChoice);
        match step {
            "ask" if connected => self.sync_ui.confirm = Some(Confirm::Disconnect),
            "confirm" if self.sync_ui.confirm == Some(Confirm::Disconnect) => {
                self.sync_ui.confirm = None;
                self.sync_send(Cmd::Disconnect);
            }
            "cancel" => {
                if self.sync_ui.confirm == Some(Confirm::Disconnect) {
                    self.sync_ui.confirm = None;
                }
            }
            "ask" => return Err("没有连接".into()),
            "confirm" => return Err("没有在确认断开".into()),
            other => return Err(format!("step 应为 ask、confirm 或 cancel,而不是 {other}")),
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn sync_account_choice(&mut self, merge: bool, cx: &mut Context<Self>) -> Result<(), String> {
        if self.sync_ui.status.state != State::AccountChoice {
            return Err("没有在确认换账户".into());
        }
        self.sync_send(Cmd::AccountChoice(merge));
        cx.notify();
        Ok(())
    }

    /// 立即同步;返回将要开始的这一轮的编号
    pub(crate) fn sync_now(&mut self, cx: &mut Context<Self>) -> Result<u64, String> {
        self.sync_ready()?;
        let s = &self.sync_ui.status;
        if s.account.is_none() || matches!(s.state, State::Disconnected | State::Authorizing | State::AccountChoice | State::NeedsReauth { .. }) {
            return Err("没有连接".into());
        }
        if s.running {
            return Err("正在同步".into());
        }
        self.sync_send(Cmd::SyncNow(None));
        cx.notify();
        Ok(s.round + 1)
    }

    pub(crate) fn sync_set_auto(&mut self, on: bool, cx: &mut Context<Self>) -> Result<(), String> {
        self.sync_ready()?;
        self.sync_ui.status.auto = on;
        self.sync_send(Cmd::SetAuto(on));
        cx.notify();
        Ok(())
    }

    pub(crate) fn sync_remove_device(&mut self, device: &str, step: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.sync_ready()?;
        let d = self.sync_ui.status.devices.iter().find(|d| d.id == device).cloned().ok_or_else(|| format!("没有设备 {device}"))?;
        if d.this {
            return Err("不能移除本机".into());
        }
        match step {
            "ask" if !d.removed => self.sync_ui.confirm = Some(Confirm::Remove(d.id.clone(), d.name.clone())),
            "ask" => return Err("已经移除了".into()),
            "confirm" if matches!(&self.sync_ui.confirm, Some(Confirm::Remove(id, _)) if *id == d.id) => {
                self.sync_ui.confirm = None;
                self.sync_send(Cmd::RemoveDevice(d.id));
            }
            "confirm" => return Err("没有在确认移除这台设备".into()),
            "cancel" => self.sync_ui.confirm = None,
            other => return Err(format!("step 应为 ask、confirm 或 cancel,而不是 {other}")),
        }
        cx.notify();
        Ok(())
    }

    // ---------------- 调试接口 ----------------

    /// `sync_*` 操作(12.19)
    pub(crate) fn sync_debug_action(&mut self, name: &str, v: &Value, cx: &mut Context<Self>) -> Result<Value, ApiError> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        let need = |k: &str| s(k).ok_or_else(|| ApiError::bad_request(format!("要带参数 {k}")));
        let bool_arg = |k: &str| v.get(k).and_then(|x| x.as_bool()).ok_or_else(|| ApiError::bad_request(format!("{k} 应为 true 或 false")));
        let st = ApiError::invalid_state;
        match name {
            "sync_connect" => {
                let step = need("step")?;
                let code = if step == "code" { Some(need("code")?) } else { None };
                self.sync_connect(&step, code, cx).map_err(st)?;
            }
            "sync_disconnect" => self.sync_disconnect(&need("step")?, cx).map_err(st)?,
            "sync_account_choice" => self.sync_account_choice(bool_arg("merge")?, cx).map_err(st)?,
            "sync_now" => {
                let round = self.sync_now(cx).map_err(st)?;
                return Ok(json!({"ok": true, "round": round}));
            }
            "sync_set_auto" => self.sync_set_auto(bool_arg("on")?, cx).map_err(st)?,
            "sync_remove_device" => self.sync_remove_device(&need("device")?, &need("step")?, cx).map_err(st)?,
            other => return Err(ApiError::bad_request(format!("不认识的操作 {other}"))),
        }
        Ok(json!({"ok": true}))
    }

    /// `options` 的 `sync`(只在测试模式下可用)
    pub(crate) fn sync_configure(&mut self, v: &Value) -> Result<Value, ApiError> {
        if !settings::dirs().is_test() {
            return Err(ApiError::invalid_state("sync 选项只在测试模式下可用"));
        }
        if let Some(e) = v.get("endpoints").and_then(|e| e.as_str()) {
            let ok = ["http://127.0.0.1:", "http://localhost:"].iter().any(|p| e.starts_with(p));
            if !ok {
                return Err(ApiError::bad_request("sync.endpoints 只能是本机的 http 地址"));
            }
            let ep = Endpoints::single(e);
            self.sync_ui.endpoints = Some(ep.clone());
            self.sync_send(Cmd::SetEndpoints(ep));
        }
        let u = |o: &Value, k: &str| o.get(k).and_then(|x| x.as_u64());
        if let Some(t) = v.get("timing") {
            let tm = &mut self.sync_ui.timing;
            for (k, f) in [
                ("startup_ms", &mut tm.startup_ms),
                ("debounce_ms", &mut tm.debounce_ms),
                ("min_interval_ms", &mut tm.min_interval_ms),
                ("max_delay_ms", &mut tm.max_delay_ms),
                ("fallback_ms", &mut tm.fallback_ms),
                ("longpoll_s", &mut tm.longpoll_s),
                ("changes_ms", &mut tm.changes_ms),
                ("request_ms", &mut tm.request_ms),
            ] {
                if let Some(x) = u(t, k) {
                    *f = x;
                }
            }
            if let Some(list) = t.get("backoff_ms").and_then(|b| b.as_array()) {
                tm.backoff_ms = list.iter().filter_map(|x| x.as_u64()).collect();
            }
        }
        if let Some(x) = u(v, "snapshot_ops") {
            self.sync_ui.tuning.snapshot_ops = x;
        }
        if let Some(x) = u(v, "chunk_bytes") {
            self.sync_ui.tuning.chunk_bytes = x as usize;
        }
        if let Some(x) = u(v, "sealed_bytes") {
            self.sync_ui.tuning.sealed_bytes = x as usize;
        }
        self.sync_send(Cmd::Configure(self.sync_ui.timing.clone(), self.sync_ui.tuning.clone()));
        Ok(json!({
            "endpoints": self.sync_ui.endpoints.as_ref().map(|e| e.api.clone()),
            "snapshot_ops": self.sync_ui.tuning.snapshot_ops,
            "chunk_bytes": self.sync_ui.tuning.chunk_bytes,
        }))
    }

    /// 调试状态的 `sync`(不含任何令牌、verifier)
    pub(crate) fn sync_debug(&self) -> Value {
        let s = &self.sync_ui.status;
        let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
        v["started"] = json!(self.sync_ui.started);
        v["pending"] = json!(s.info.pending);
        v["device"] = json!({"id": s.info.device, "name": s.device_name});
        v["confirm"] = match &self.sync_ui.confirm {
            Some(Confirm::Disconnect) => json!("disconnect"),
            Some(Confirm::Remove(id, _)) => json!(format!("remove:{id}")),
            None => Value::Null,
        };
        v["title_warning"] = json!(s.title_warning());
        v
    }

    /// `wait` 的 `sync_idle`:没有正在进行的一轮,也没有很快(20 秒内)要触发的
    pub(crate) fn sync_idle(&self) -> bool {
        let s = &self.sync_ui.status;
        let soon = s.next_at_ms.is_some_and(|t| t < crate::wordlog::now_ms() + 20_000);
        self.sync_ui.started && !s.running && !s.auth.as_ref().is_some_and(|a| a.exchanging) && !soon
    }

    /// `wait` 的 `sync_round`:这一轮已经结束
    pub(crate) fn sync_round_done(&self, round: u64) -> bool {
        let s = &self.sync_ui.status;
        s.last.as_ref().is_some_and(|l| l.round >= round) && !s.running
    }

    // ---------------- 页面 ----------------

    /// "生词本与历史"页顶部的一行
    pub(crate) fn render_sync_hint(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.sync_ui.status;
        let text = if s.account.is_some() && !matches!(s.state, State::Disconnected | State::Authorizing) {
            match s.last.as_ref().filter(|l| l.ok) {
                Some(l) => format!("已开启 Dropbox 同步 · 上次同步 {}", when_text(l.started_ms)),
                None => "已开启 Dropbox 同步".to_string(),
            }
        } else {
            "可以在几台电脑之间同步生词本、收藏的句子和历史".to_string()
        };
        h_flex()
            .gap_2()
            .text_sm()
            .text_color(look.paper_muted)
            .child(text)
            .child(
                div()
                    .id("sync-settings-link")
                    .text_color(look.accent)
                    .cursor_pointer()
                    .child("同步设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_view(crate::window::View::Settings(crate::settings_page::SettingsTab::Sync), window, cx)
                    })),
            )
    }

    pub(crate) fn render_sync_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.sync_ui.status;
        let muted = look.paper_muted;
        let intro = div().text_sm().text_color(muted).child(
            "在几台电脑之间同步生词本、收藏的句子、查词历史和查询次数。数据存在你自己的 Dropbox 里(/应用/QingYuDict),轻语没有自己的服务器,也看不到你 Dropbox 里的其他文件。不要手动修改那个文件夹里的文件。",
        );
        let not_synced = div()
            .text_xs()
            .text_color(muted)
            .child("不同步:设置、词典、主题、快捷键、翻译引擎的密钥,以及每台电脑当前选中的生词本。");
        let notice = s.notice.clone().map(|n| div().text_sm().text_color(muted).child(n));
        let mut page = v_flex().gap_3();

        let blocked = match (&s.state, self.sync_ui.started) {
            (State::NotConfigured, _) => Some(sync::status::NOT_CONFIGURED),
            (State::Unavailable, _) | (_, false) => Some(sync::status::UNAVAILABLE),
            _ => None,
        };
        if let Some(why) = blocked {
            return page
                .child(intro)
                .child(div().text_sm().text_color(danger()).child(why))
                .child(h_flex().child(Button::new("sync-connect").primary().label("连接 Dropbox").disabled(true)));
        }

        match &s.state {
            State::Disconnected => {
                page = page
                    .child(intro)
                    .when_some(notice, |el, n| el.child(n))
                    .child(h_flex().child(Button::new("sync-connect").primary().label("连接 Dropbox").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Err(e) = this.sync_connect("start", None, cx) {
                                this.sync_ui.status.notice = Some(e);
                                cx.notify();
                            }
                        },
                    ))))
                    .child(not_synced);
            }
            State::Authorizing => {
                let auth = s.auth.clone().unwrap_or_default();
                let mut code_row = h_flex().gap_2().items_center().child(div().text_sm().child("授权码"));
                if let Some((input, _)) = &self.sync_ui.code {
                    code_row = code_row.child(div().flex_1().child(Input::new(input).small().disabled(auth.exchanging)));
                }
                code_row = code_row.child(
                    Button::new("sync-code-ok")
                        .small()
                        .primary()
                        .label(if auth.exchanging { sync::status::CONNECTING } else { "连接" })
                        .disabled(auth.exchanging)
                        .on_click(cx.listener(|this, _, _, cx| this.sync_submit_code(cx))),
                );
                let url = auth.url.clone();
                page = page
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("连接 Dropbox"))
                    .child(div().text_sm().child("1. 浏览器里已打开 Dropbox 的授权页。登录后点\"允许\",页面上会显示一串授权码。"))
                    .child(div().text_sm().child("2. 复制这串授权码,粘贴到下面,点\"连接\"。"))
                    .child(code_row)
                    .when_some(auth.error.clone(), |el, e| el.child(div().text_sm().text_color(danger()).child(e)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .child(div().text_color(muted).child("浏览器没有打开?"))
                            .child(
                                div().id("sync-reopen").text_color(look.accent).cursor_pointer().child("重新打开授权页").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let _ = this.sync_connect("reopen", None, cx);
                                    },
                                )),
                            )
                            .child(Button::new("sync-copy-link").small().ghost().label("复制授权链接").on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }))
                            .child(div().flex_1())
                            .child(Button::new("sync-cancel").small().ghost().label("取消").on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.sync_connect("cancel", None, cx);
                            }))),
                    );
            }
            State::AccountChoice => {
                page = page.child(
                    h_flex()
                        .px_3()
                        .py_2()
                        .gap_3()
                        .items_center()
                        .bg(look.accent_soft)
                        .rounded(look.radius)
                        .child(div().flex_1().text_sm().child("这是另一个 Dropbox 账户。本机的数据会合并进这个账户;原来那个账户里的数据不受影响。"))
                        .child(Button::new("sync-acct-merge").small().primary().label("合并").on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.sync_account_choice(true, cx);
                        })))
                        .child(Button::new("sync-acct-cancel").small().ghost().label("取消").on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.sync_account_choice(false, cx);
                        }))),
                );
            }
            _ => page = self.render_sync_connected(page, cx),
        }
        page
    }

    fn render_sync_connected(&self, page: Div, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let s = &self.sync_ui.status;
        let muted = look.paper_muted;
        let row = |label: &'static str| {
            h_flex().gap_3().items_center().flex_wrap().child(div().w(px(96.)).flex_shrink_0().text_sm().text_color(muted).child(label))
        };
        let acct = s.account.as_ref().map(|a| format!("{} · {}", a.name, a.email)).unwrap_or_default();
        let reauth = matches!(s.state, State::NeedsReauth { .. });
        let mut account = row("Dropbox 账户").child(div().flex_1().text_sm().child(acct));
        account = if reauth {
            account.child(Button::new("sync-reconnect").small().primary().label("重新连接").on_click(cx.listener(|this, _, _, cx| {
                if let Err(e) = this.sync_connect("start", None, cx) {
                    this.sync_ui.status.notice = Some(e);
                    cx.notify();
                }
            })))
        } else {
            account.child(Button::new("sync-disconnect").small().ghost().label("断开连接").on_click(cx.listener(|this, _, _, cx| {
                let _ = this.sync_disconnect("ask", cx);
            })))
        };

        // 上次同步
        let (text, bad): (String, bool) = match &s.state {
            State::Syncing => (sync::status::SYNCING.into(), false),
            State::Merging => ("正在合并本机和云端的数据…".into(), false),
            State::Offline { retry_at_ms } | State::Waiting { retry_at_ms, .. } => {
                let reason = match &s.state {
                    State::Waiting { reason, .. } => reason.clone(),
                    _ => s.last.as_ref().map(|l| l.message.clone()).unwrap_or_default(),
                };
                (format!("{reason}(下一次自动重试 {})", when_text(*retry_at_ms)), false)
            }
            State::Stopped { reason } | State::NeedsReauth { reason } => (reason.clone(), true),
            _ => match (&s.merge, &s.last) {
                (Some(m), _) => (sync::status::merged(m), false),
                (None, Some(l)) => (format!("{} · {}", when_text(l.started_ms), l.message), !l.ok),
                (None, None) => ("还没有同步过".into(), false),
            },
        };
        let last = row("上次同步")
            .child(div().flex_1().text_sm().text_color(if bad { danger() } else { muted }).child(text))
            .child(
                Button::new("sync-now")
                    .small()
                    .label("立即同步")
                    .disabled(s.running || reauth)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Err(e) = this.sync_now(cx) {
                            this.sync_ui.status.notice = Some(e);
                            cx.notify();
                        }
                    })),
            );
        let auto = row("自动同步")
            .child(
                Switch::new("sync-auto")
                    .checked(s.auto)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        let _ = this.sync_set_auto(*v, cx);
                    })),
            )
            .child(div().text_sm().text_color(muted).child("启动时、改动后几秒、其他电脑有改动时"));

        let mut devices = v_flex().gap_1();
        for (i, d) in s.devices.iter().enumerate() {
            let id = d.id.clone();
            let mut r = h_flex()
                .gap_3()
                .items_center()
                .text_sm()
                .child(div().flex_1().child(if d.this { format!("{}(本机)", d.name) } else if d.removed { format!("{}(已移除)", d.name) } else { d.name.clone() }))
                .child(div().text_color(muted).child(format!("最近同步 {}", when_text(d.last_seen_ms))));
            if !d.this && !d.removed {
                r = r.child(Button::new(("sync-remove", i)).small().ghost().label("移除").on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.sync_remove_device(&id, "ask", cx);
                })));
            }
            devices = devices.child(r);
            if let Some(Confirm::Remove(cid, name)) = &self.sync_ui.confirm
                && *cid == d.id
            {
                let (a, b) = (cid.clone(), cid.clone());
                devices = devices.child(crate::sidebar::confirm_row(
                    look,
                    format!("移除「{name}」?它已经同步的改动会保留;那台电脑以后再同步时会作为新设备重新加入。要阻止一台丢失的电脑访问,请在 Dropbox 网站的\"已连接的应用\"里撤销轻语的授权。"),
                    "移除",
                    ("sync-remove-yes", i),
                    ("sync-remove-no", i),
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.sync_remove_device(&a, "confirm", cx);
                    }),
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.sync_remove_device(&b, "cancel", cx);
                    }),
                ));
            }
        }

        page.child(account)
            .when(self.sync_ui.confirm == Some(Confirm::Disconnect), |el| {
                el.child(crate::sidebar::confirm_row(
                    look,
                    "断开后这台电脑不再同步。Dropbox 里的数据不会删除;以后重新连接同一个账户时,断开期间的改动会补上。".into(),
                    "断开",
                    ("sync-disc-yes", 0),
                    ("sync-disc-no", 0),
                    cx.listener(|this, _, _, cx| {
                        let _ = this.sync_disconnect("confirm", cx);
                    }),
                    cx.listener(|this, _, _, cx| {
                        let _ = this.sync_disconnect("cancel", cx);
                    }),
                ))
            })
            .child(last)
            .when_some(s.clock_skew_ms.and_then(sync::status::clock_skew), |el, t| el.child(div().text_xs().text_color(muted).child(t)))
            .when_some(s.notice.clone(), |el, n| el.child(div().text_sm().text_color(muted).child(n)))
            .child(auto)
            .child(crate::theme_ui::rule(look))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("连接过的电脑"))
            .child(devices)
    }
}
