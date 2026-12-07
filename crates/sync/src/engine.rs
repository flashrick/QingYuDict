//! 同步线程(架构文档 12.4、12.13、12.15 ~ 12.17):连接、断开、何时做一轮、退避、状态。
//!
//! 一个 `current_thread` 的 tokio 运行时。界面发 [`Cmd`],引擎每次变化把整份 [`Status`] 交给
//! [`Host::status`]。读写数据库都经 [`Host::db`](在数据库线程上)。
//! PKCE 的 verifier 只在这里的内存里,不进状态、不写盘。

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::{Instant, sleep_until};

use crate::dropbox::{self, AccountInfo, Dropbox};
use crate::oauth::{self, AuthError, Endpoints};
use crate::remote::RemoteError;
use crate::round::{self, Host, Report, RoundError, Tuning};
use crate::status::{self, AuthView, DeviceView, Last, State, Status};
use crate::store::{self, Link};

/// 凭据管理器里的名字(app 再加 `QingYuDict/` 前缀)
pub const SECRET: &str = "sync/dropbox/refresh_token";

/// 断开太久就丢掉同步状态(12.13)
const PAUSE_LIMIT_MS: i64 = 180 * 86_400_000;
const PENDING_LIMIT: u64 = 200_000;

/// 何时同步(12.15)。测试模式下可以改小(调试选项 `sync.timing`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timing {
    pub startup_ms: u64,
    pub debounce_ms: u64,
    pub min_interval_ms: u64,
    pub max_delay_ms: u64,
    pub fallback_ms: u64,
    pub longpoll_s: u64,
    /// 长轮询说有变化后等多久
    pub changes_ms: u64,
    pub backoff_ms: Vec<u64>,
    /// 空间满时多久重试
    pub no_space_ms: u64,
    /// 退出时最多再等多久推一次
    pub quit_ms: u64,
    /// 每个请求(长轮询以外)的超时
    pub request_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            startup_ms: 3_000,
            debounce_ms: 5_000,
            min_interval_ms: 30_000,
            max_delay_ms: 60_000,
            fallback_ms: 15 * 60_000,
            longpoll_s: 300,
            changes_ms: 2_000,
            backoff_ms: vec![30_000, 60_000, 120_000, 300_000, 600_000, 1_800_000],
            no_space_ms: 3_600_000,
            quit_ms: 3_000,
            request_ms: 60_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// 空 = 这个版本没有配置 Dropbox 应用
    pub app_key: String,
    pub endpoints: Endpoints,
    pub timing: Timing,
    pub tuning: Tuning,
}

/// 等结果的一方收到当时的状态
pub type Reply = async_channel::Sender<Status>;

pub enum Cmd {
    /// "连接 Dropbox"(或"重新连接")
    Connect,
    /// "重新打开授权页":新的 verifier
    Reopen,
    /// 粘贴的授权码 +"连接";换令牌结束后回复
    Code(String, Option<Reply>),
    /// 等待授权码或换账户确认时的"取消"
    Cancel,
    /// 换账户的确认行:合并(真)或取消
    AccountChoice(bool),
    Disconnect,
    /// 立即同步;回复里的 `round` 是这一轮的编号
    SyncNow(Option<Reply>),
    SetAuto(bool),
    RemoveDevice(String),
    /// 数据库线程记下了本机的操作
    LocalChanged,
    /// 测试模式改参数
    Configure(Timing, Tuning),
    /// 测试模式换服务器(只影响之后建的客户端)
    SetEndpoints(Endpoints),
    /// 只回复当前状态
    Ping(Reply),
    Quit,
}

pub struct Handle {
    tx: async_channel::Sender<Cmd>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.try_send(c);
    }

    pub fn sender(&self) -> async_channel::Sender<Cmd> {
        self.tx.clone()
    }

    /// 退出:有待上传的最多再推 `quit_ms`,然后结束线程
    pub fn quit(mut self) {
        let _ = self.tx.try_send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.tx.try_send(Cmd::Quit);
        }
    }
}

/// 启动同步线程 `qy-sync`
pub fn start<H: Host>(host: Arc<H>, config: Config) -> Handle {
    let (tx, rx) = async_channel::unbounded();
    let thread = std::thread::Builder::new()
        .name("qy-sync".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("建 tokio 运行时");
            rt.block_on(Engine::new(host, config).main(rx));
        })
        .expect("启动同步线程");
    Handle { tx, thread: Some(thread) }
}

type LongPoll = Pin<Box<dyn Future<Output = crate::remote::Result<(bool, Option<u64>)>>>>;

/// 等一件事时被打断
enum Stop {
    Cancel,
    Quit,
}

struct Engine<H: Host> {
    host: Arc<H>,
    cfg: Config,
    http: reqwest::Client,
    st: Status,
    verifier: Option<String>,
    dbx: Option<Dropbox>,
    /// 换账户确认时:新账户的客户端和刷新令牌
    choice: Option<(Dropbox, String, AccountInfo)>,
    /// 等一件事时收到的命令
    buf: VecDeque<Cmd>,
    quitting: bool,
    /// 启动时就有的提示(复制来的数据):保留到第一轮成功之后
    carry_notice: Option<String>,
    // 何时做一轮
    startup_at: Option<Instant>,
    first_change: Option<Instant>,
    last_change: Option<Instant>,
    last_end: Option<Instant>,
    changes_at: Option<Instant>,
    retry_at: Option<Instant>,
    /// 429 给出的时间:立即同步也要等
    rate_until: Option<Instant>,
    backoff: usize,
    longpoll: Option<LongPoll>,
    longpoll_at: Option<Instant>,
    cursor: String,
}

impl<H: Host> Engine<H> {
    fn new(host: Arc<H>, cfg: Config) -> Self {
        Engine {
            host,
            http: dropbox::client(),
            st: Status { configured: !cfg.app_key.is_empty(), ..Status::default() },
            cfg,
            verifier: None,
            dbx: None,
            choice: None,
            buf: VecDeque::new(),
            quitting: false,
            carry_notice: None,
            startup_at: None,
            first_change: None,
            last_change: None,
            last_end: None,
            changes_at: None,
            retry_at: None,
            rate_until: None,
            backoff: 0,
            longpoll: None,
            longpoll_at: None,
            cursor: String::new(),
        }
    }

    fn now_ms(&self) -> i64 {
        self.host.now_ms()
    }

    fn ms_at(&self, t: Instant) -> i64 {
        let now = Instant::now();
        if t >= now { self.now_ms() + (t - now).as_millis() as i64 } else { self.now_ms() - (now - t).as_millis() as i64 }
    }

    fn after(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    fn client(&self, refresh: &str) -> Dropbox {
        let h = self.host.clone();
        let mut d = Dropbox::new(self.http.clone(), self.cfg.endpoints.clone(), &self.cfg.app_key, refresh, Arc::new(move || h.now_ms()));
        d.timeout = Duration::from_millis(self.cfg.timing.request_ms);
        d
    }

    fn connected(&self) -> bool {
        self.dbx.is_some() && matches!(self.st.state, State::Idle | State::Offline { .. } | State::Waiting { .. } | State::Stopped { .. })
    }

    fn publish(&mut self) {
        self.st.token_stored = self.host.secret_get(SECRET).is_some();
        self.st.running = matches!(self.st.state, State::Syncing | State::Merging);
        self.st.next_at_ms = self.next_due().map(|t| self.ms_at(t));
        if let Some(d) = &self.dbx
            && let Ok(c) = d.counters.lock()
        {
            self.st.requests = c.requests.clone();
            self.st.clock_skew_ms = c.clock_skew_ms;
        }
        self.host.status(self.st.clone());
    }

    fn refresh_info(&mut self) {
        if let Ok(i) = self.host.db(store::info) {
            self.st.info = i;
        }
    }

    fn load(&mut self) {
        self.st.device_name = self.host.computer_name();
        if !self.st.configured {
            self.st.state = State::NotConfigured;
            return;
        }
        let r = self.host.db(|c| {
            let name = store::meta_get(c, "sync_account_name")?;
            let email = store::meta_get(c, "sync_account_email")?;
            let notice = store::take_notice(c)?;
            Ok((store::link(c)?, store::info(c)?, name, email, notice))
        });
        let Ok((link, info, name, email, notice)) = r else {
            self.st.state = State::Unavailable;
            return;
        };
        if let Some(id) = &info.account {
            self.st.account = Some(AccountInfo { id: id.clone(), name: name.unwrap_or_default(), email: email.unwrap_or_default() });
        }
        self.st.info = info;
        if notice.as_deref() == Some("copied") {
            self.st.notice = Some(status::COPIED_NOTICE.into());
            self.carry_notice = self.st.notice.clone();
        }
        if link != Link::Connected {
            self.st.state = State::Disconnected;
            return;
        }
        match self.host.secret_get(SECRET) {
            Some(t) => {
                self.dbx = Some(self.client(&t));
                self.st.state = State::Idle;
                self.startup_at = Some(Self::after(self.cfg.timing.startup_ms));
            }
            None => {
                self.st.state = State::NeedsReauth { reason: status::remote_error(&RemoteError::Reauth(String::new()), 0) };
            }
        }
    }

    // ------------------------------------------------------------ 何时做一轮

    fn next_due(&self) -> Option<Instant> {
        if !self.connected() || !self.st.auto || self.quitting {
            return None;
        }
        let t = &self.cfg.timing;
        let floor = |x: Instant| match self.rate_until {
            Some(r) if r > x => r,
            _ => x,
        };
        match &self.st.state {
            State::Offline { .. } | State::Waiting { .. } => return self.retry_at.map(floor),
            State::Stopped { reason } if reason == &status::newer_version() || reason == &status::newer_format() => return None,
            State::Stopped { .. } => return self.retry_at.map(floor),
            _ => {}
        }
        let mut c: Vec<Instant> = Vec::new();
        c.extend(self.startup_at);
        c.extend(self.changes_at);
        if let (Some(first), Some(last)) = (self.first_change, self.last_change) {
            let gap = self.last_end.map(|e| e + Duration::from_millis(t.min_interval_ms));
            let debounced = last + Duration::from_millis(t.debounce_ms);
            let capped = first + Duration::from_millis(t.max_delay_ms);
            let mut at = debounced.min(capped);
            if let Some(g) = gap
                && g > at
            {
                at = g;
            }
            c.push(at);
        }
        if let Some(e) = self.last_end {
            c.push(e + Duration::from_millis(t.fallback_ms));
        }
        c.into_iter().min().map(floor)
    }

    fn start_longpoll(&mut self) {
        self.longpoll = None;
        if !self.st.auto || self.cursor.is_empty() || self.cfg.timing.longpoll_s == 0 {
            return;
        }
        let Some(d) = &self.dbx else { return };
        self.longpoll = Some(Box::pin(dropbox::longpoll(
            self.http.clone(),
            self.cfg.endpoints.notify.clone(),
            self.cursor.clone(),
            self.cfg.timing.longpoll_s,
            d.counters.clone(),
        )));
    }

    // ------------------------------------------------------------ 主循环

    async fn main(mut self, rx: async_channel::Receiver<Cmd>) {
        self.load();
        self.publish();
        loop {
            while let Some(c) = self.buf.pop_front() {
                self.handle(c, &rx).await;
            }
            if self.quitting {
                break;
            }
            let due = self.next_due();
            let lp_at = self.longpoll_at;
            tokio::select! {
                c = rx.recv() => match c {
                    Ok(c) => self.handle(c, &rx).await,
                    Err(_) => self.handle(Cmd::Quit, &rx).await,
                },
                r = async { self.longpoll.as_mut().expect("有长轮询").await }, if self.longpoll.is_some() => {
                    self.longpoll = None;
                    match r {
                        Ok((true, _)) => self.changes_at = Some(Self::after(self.cfg.timing.changes_ms)),
                        Ok((false, backoff)) => self.longpoll_at = Some(Self::after(backoff.unwrap_or(0) * 1000)),
                        // 长轮询出错:靠兜底
                        Err(_) => {}
                    }
                    self.publish();
                }
                _ = sleep_until(lp_at.unwrap_or_else(Instant::now)), if lp_at.is_some() && self.longpoll.is_none() => {
                    self.longpoll_at = None;
                    self.start_longpoll();
                }
                _ = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    self.round(rx.clone()).await;
                }
            }
        }
        // 退出:有待上传的最多再推一次
        if self.connected() && (self.st.info.pending > 0 || self.first_change.is_some()) {
            let grace = Duration::from_millis(self.cfg.timing.quit_ms);
            let _ = tokio::time::timeout(grace, self.run_round()).await;
        }
    }

    /// 等 `fut`,其间收到的命令先存着;"取消"(`cancel` 为真时)或"退出"打断它
    async fn guarded<T>(fut: impl Future<Output = T>, rx: &async_channel::Receiver<Cmd>, buf: &mut VecDeque<Cmd>, cancel: bool, grace: Duration) -> Result<T, Stop> {
        tokio::pin!(fut);
        let mut deadline: Option<Instant> = None;
        loop {
            tokio::select! {
                r = &mut fut => return Ok(r),
                c = rx.recv(), if deadline.is_none() => match c {
                    Ok(Cmd::Cancel) if cancel => return Err(Stop::Cancel),
                    Ok(Cmd::Quit) | Err(_) => {
                        buf.push_back(Cmd::Quit);
                        deadline = Some(Instant::now() + grace);
                    }
                    Ok(c) => buf.push_back(c),
                },
                _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => return Err(Stop::Quit),
            }
        }
    }

    async fn handle(&mut self, c: Cmd, rx: &async_channel::Receiver<Cmd>) {
        match c {
            Cmd::Connect | Cmd::Reopen => self.authorize(),
            Cmd::Code(code, reply) => {
                self.code(&code, rx).await;
                if let Some(r) = reply {
                    let _ = r.try_send(self.st.clone());
                }
            }
            Cmd::Cancel => {
                if matches!(self.st.state, State::Authorizing) {
                    self.verifier = None;
                    self.st.auth = None;
                    self.st.state = State::Disconnected;
                } else if matches!(self.st.state, State::AccountChoice) {
                    self.account_choice(false, rx).await;
                }
            }
            Cmd::AccountChoice(merge) => self.account_choice(merge, rx).await,
            Cmd::Disconnect => self.disconnect(rx).await,
            Cmd::SyncNow(reply) => {
                let runnable = self.connected();
                let limited = self.rate_until.filter(|r| *r > Instant::now());
                if let (true, Some(r)) = (runnable, limited) {
                    let secs = (r - Instant::now()).as_secs().max(1);
                    self.st.notice = Some(status::remote_error(&RemoteError::RateLimited(Some(secs)), self.st.info.pending));
                    if let Some(reply) = reply {
                        let _ = reply.try_send(self.st.clone());
                    }
                } else if runnable {
                    if let Some(reply) = reply {
                        let mut s = self.st.clone();
                        s.round += 1;
                        let _ = reply.try_send(s);
                    }
                    self.round(rx.clone()).await;
                    return;
                } else if let Some(reply) = reply {
                    let _ = reply.try_send(self.st.clone());
                }
            }
            Cmd::SetAuto(on) => {
                self.st.auto = on;
                if on {
                    self.start_longpoll();
                } else {
                    self.longpoll = None;
                }
            }
            Cmd::RemoveDevice(dev) => self.remove_device(&dev, rx).await,
            Cmd::LocalChanged => {
                let now = Instant::now();
                self.last_change = Some(now);
                self.first_change.get_or_insert(now);
                self.st.info.pending += 1;
            }
            Cmd::Configure(t, u) => {
                self.cfg.timing = t;
                self.cfg.tuning = u;
            }
            Cmd::SetEndpoints(ep) => self.cfg.endpoints = ep,
            Cmd::Ping(r) => {
                let _ = r.try_send(self.st.clone());
                return;
            }
            Cmd::Quit => {
                self.quitting = true;
                return;
            }
        }
        self.publish();
    }

    // ------------------------------------------------------------ 连接

    fn authorize(&mut self) {
        if !self.st.configured || matches!(self.st.state, State::Unavailable | State::Syncing | State::Merging) {
            return;
        }
        if self.connected() {
            return;
        }
        let (verifier, challenge) = oauth::pkce(&self.host.random());
        let url = oauth::authorize_url(&self.cfg.endpoints, &self.cfg.app_key, &challenge);
        self.verifier = Some(verifier);
        self.host.open_url(&url);
        self.st.auth = Some(AuthView { url, exchanging: false, error: None, clear_input: false });
        self.st.notice = None;
        self.st.state = State::Authorizing;
    }

    fn auth_error(&mut self, text: String, clear: bool) {
        if let Some(a) = &mut self.st.auth {
            a.exchanging = false;
            a.error = Some(text);
            a.clear_input = clear;
        }
    }

    async fn code(&mut self, raw: &str, rx: &async_channel::Receiver<Cmd>) {
        if !matches!(self.st.state, State::Authorizing) {
            return;
        }
        let Some(verifier) = self.verifier.clone() else { return };
        let Some(code) = oauth::clean_code(raw) else {
            self.auth_error(status::EMPTY_CODE.into(), false);
            return;
        };
        if let Some(a) = &mut self.st.auth {
            a.exchanging = true;
            a.error = None;
            a.clear_input = false;
        }
        self.publish();

        let http = self.http.clone();
        let ep = self.cfg.endpoints.clone();
        let key = self.cfg.app_key.clone();
        let work = async move {
            let t = oauth::exchange(&http, &ep, &key, &code, &verifier).await?;
            Ok::<_, AuthError>(t)
        };
        let tokens = match Self::guarded(work, rx, &mut self.buf, true, Duration::ZERO).await {
            Err(Stop::Cancel) => {
                self.verifier = None;
                self.st.auth = None;
                self.st.state = State::Disconnected;
                return;
            }
            Err(Stop::Quit) => return,
            Ok(Err(AuthError::InvalidGrant)) => return self.auth_error(status::auth_error(&AuthError::InvalidGrant), true),
            Ok(Err(e @ AuthError::Rejected(_))) => {
                self.verifier = None;
                self.st.auth = None;
                self.st.state = State::Disconnected;
                self.st.notice = Some(status::auth_error(&e));
                return;
            }
            Ok(Err(e)) => return self.auth_error(status::auth_error(&e), false),
            Ok(Ok(t)) => t,
        };
        let Some(refresh) = tokens.refresh.clone() else {
            return self.auth_error(status::auth_error(&AuthError::Bad("没有刷新令牌".into())), false);
        };
        let mut d = self.client(&refresh);
        d.set_access(&tokens.access, tokens.expires_in);
        let acct = match Self::guarded(d.account(), rx, &mut self.buf, true, Duration::ZERO).await {
            Err(Stop::Cancel) => {
                self.verifier = None;
                self.st.auth = None;
                self.st.state = State::Disconnected;
                return;
            }
            Err(Stop::Quit) => return,
            Ok(Err(e)) => {
                let t = match e {
                    RemoteError::Offline(r) => status::auth_error(&AuthError::Network(r)),
                    e => status::remote_error(&e, 0),
                };
                return self.auth_error(t, false);
            }
            Ok(Ok(a)) => a,
        };
        // 换到了:授权码用过了,verifier 也就没用了
        self.verifier = None;
        self.st.auth = None;
        let now = self.now_ms();
        let known = self.host.db(move |c| {
            let link = store::link(c)?;
            let acct = store::account(c)?;
            let paused = store::meta_get(c, "sync_paused_ms")?.and_then(|v| v.parse::<i64>().ok());
            let pending = store::pending_count(c)?;
            // 断开太久或攒了太多:丢掉同步状态,按首次连接合并
            if link == Link::Paused && (paused.is_some_and(|p| now - p > PAUSE_LIMIT_MS) || pending > PENDING_LIMIT) {
                store::reset(c)?;
                return Ok(None);
            }
            Ok(acct)
        });
        let known = match known {
            Ok(k) => k,
            Err(e) => {
                self.st.state = State::Unavailable;
                self.st.notice = Some(status::db_error(&e));
                return;
            }
        };
        match known {
            Some(old) if old != acct.id => {
                self.choice = Some((d, refresh, acct));
                self.st.state = State::AccountChoice;
            }
            _ => self.accept(d, &refresh, acct, rx).await,
        }
    }

    /// 存下令牌和账户,开始同步(首次合并或继续)
    async fn accept(&mut self, d: Dropbox, refresh: &str, acct: AccountInfo, rx: &async_channel::Receiver<Cmd>) {
        if let Err(e) = self.host.secret_set(SECRET, refresh) {
            self.st.state = State::Disconnected;
            self.st.notice = Some(format!("无法保存 Dropbox 的授权:{e}"));
            return;
        }
        let (name, email) = (acct.name.clone(), acct.email.clone());
        let r = self.host.db(move |c| {
            store::meta_set(c, "sync_account_name", &name)?;
            store::meta_set(c, "sync_account_email", &email)?;
            // 同一个账户、断开过:直接继续
            if store::link(c)? == Link::Paused && store::account(c)?.is_some() {
                store::set_link(c, Link::Connected)?;
            }
            Ok(())
        });
        if let Err(e) = r {
            self.st.notice = Some(status::db_error(&e));
        }
        self.st.account = Some(acct);
        self.dbx = Some(d);
        self.st.state = State::Idle;
        self.backoff = 0;
        self.retry_at = None;
        self.round(rx.clone()).await;
    }

    async fn account_choice(&mut self, merge: bool, rx: &async_channel::Receiver<Cmd>) {
        if !matches!(self.st.state, State::AccountChoice) {
            return;
        }
        let Some((mut d, refresh, acct)) = self.choice.take() else { return };
        if merge {
            // 另一个账户:按首次连接合并,原来那个账户里的数据不动
            if let Err(e) = self.host.db(store::reset) {
                self.st.state = State::Disconnected;
                self.st.notice = Some(status::db_error(&e));
                return;
            }
            self.accept(d, &refresh, acct, rx).await;
        } else {
            let _ = Self::guarded(tokio::time::timeout(Duration::from_secs(10), d.revoke()), rx, &mut self.buf, false, Duration::ZERO).await;
            self.st.state = State::Disconnected;
        }
    }

    async fn disconnect(&mut self, rx: &async_channel::Receiver<Cmd>) {
        if let Some(mut d) = self.dbx.take() {
            // 撤销失败不要紧
            let _ = Self::guarded(tokio::time::timeout(Duration::from_secs(10), d.revoke()), rx, &mut self.buf, false, Duration::ZERO).await;
        }
        let _ = self.host.secret_set(SECRET, "");
        let _ = self.host.db(|c| {
            if store::link(c)? == Link::Connected {
                store::set_link(c, Link::Paused)?;
            }
            Ok(())
        });
        self.longpoll = None;
        self.longpoll_at = None;
        self.startup_at = None;
        self.retry_at = None;
        self.changes_at = None;
        self.st.state = State::Disconnected;
        self.st.merge = None;
        self.st.devices.clear();
        self.refresh_info();
    }

    async fn remove_device(&mut self, dev: &str, rx: &async_channel::Receiver<Cmd>) {
        let me = self.st.info.device.clone();
        if dev == me || !self.connected() {
            return;
        }
        let now = self.now_ms();
        let Some(d) = self.dbx.as_mut() else { return };
        match Self::guarded(round::remove_device(d, dev, &me, now), rx, &mut self.buf, false, Duration::ZERO).await {
            Ok(Ok(())) => {
                if let Some(v) = self.st.devices.iter_mut().find(|v| v.id == dev) {
                    v.removed = true;
                }
            }
            Ok(Err(e)) => self.st.notice = Some(status::remote_error(&e, self.st.info.pending)),
            Err(_) => {}
        }
    }

    // ------------------------------------------------------------ 一轮

    async fn round(&mut self, rx: async_channel::Receiver<Cmd>) {
        if self.dbx.is_none() {
            return;
        }
        let grace = Duration::from_millis(self.cfg.timing.quit_ms);
        let mut buf = std::mem::take(&mut self.buf);
        let r = Self::guarded(self.run_round(), &rx, &mut buf, false, grace).await;
        buf.extend(std::mem::take(&mut self.buf));
        self.buf = buf;
        if r.is_err() {
            // 退出时没推完:下次启动再推
            self.st.running = false;
        }
        self.publish();
    }

    async fn run_round(&mut self) {
        let merging = !matches!(self.host.db(store::link), Ok(Link::Connected));
        self.st.round += 1;
        self.st.state = if merging { State::Merging } else { State::Syncing };
        self.st.notice = self.carry_notice.clone();
        self.st.merge = None;
        self.startup_at = None;
        self.changes_at = None;
        self.first_change = None;
        self.last_change = None;
        self.longpoll = None;
        self.publish();

        let started = Instant::now();
        let started_ms = self.now_ms();
        let acct = self.st.account.as_ref().map(|a| a.id.clone()).unwrap_or_default();
        let Some(d) = self.dbx.as_mut() else { return };
        let res = round::run(&*self.host, d, &self.cfg.tuning, &acct).await;
        self.last_end = Some(Instant::now());
        self.refresh_info();
        let mut last = Last {
            round: self.st.round,
            started_ms,
            ms: started.elapsed().as_millis() as u64,
            ..Last::default()
        };
        match res {
            Ok(rep) => self.round_ok(rep, &mut last),
            Err(e) => self.round_err(e, &mut last),
        }
        self.st.last = Some(last);
    }

    fn round_ok(&mut self, rep: Report, last: &mut Last) {
        last.ok = true;
        last.uploaded = rep.uploaded;
        last.applied = rep.applied;
        last.skipped = rep.skipped;
        last.message = match &rep.merged {
            Some(m) => status::merged(m),
            None => status::success(rep.uploaded, rep.applied),
        };
        if rep.skipped > 0 {
            last.message = format!("{};{}", last.message, status::skipped(rep.skipped));
        }
        self.st.merge = rep.merged.clone();
        self.st.notice = rep.notice.map(str::to_string).or(self.carry_notice.take());
        let me = self.st.info.device.clone();
        self.st.devices = rep
            .devices
            .iter()
            .map(|d| DeviceView { id: d.device.clone(), name: d.name.clone(), last_seen_ms: d.last_seen_ms, this: d.device == me, removed: d.removed.is_some() })
            .collect();
        self.backoff = 0;
        self.retry_at = None;
        self.rate_until = None;
        self.cursor = rep.cursor;
        if rep.newer_version {
            last.kind = "newer_version".into();
            self.st.state = State::Stopped { reason: status::newer_version() };
        } else {
            self.st.state = State::Idle;
        }
        self.start_longpoll();
    }

    fn next_backoff(&mut self) -> u64 {
        let list = &self.cfg.timing.backoff_ms;
        let ms = list.get(self.backoff).or(list.last()).copied().unwrap_or(30_000);
        self.backoff += 1;
        ms
    }

    fn round_err(&mut self, e: RoundError, last: &mut Last) {
        let pending = self.st.info.pending;
        last.ok = false;
        match e {
            RoundError::NewerFormat => {
                last.kind = "newer_format".into();
                last.message = status::newer_format();
                self.st.state = State::Stopped { reason: last.message.clone() };
            }
            RoundError::Db(reason) => {
                last.kind = "db".into();
                last.message = status::db_error(&reason);
                last.detail = reason;
                let ms = self.next_backoff();
                self.wait(ms, last.message.clone());
            }
            RoundError::Remote(e) => {
                last.kind = kind_of(&e).into();
                last.message = status::remote_error(&e, pending);
                last.detail = e.detail();
                match e {
                    RemoteError::Offline(_) => {
                        let ms = self.next_backoff();
                        self.retry_at = Some(Self::after(ms));
                        self.st.state = State::Offline { retry_at_ms: self.now_ms() + ms as i64 };
                    }
                    RemoteError::Reauth(_) | RemoteError::Scope(_) => {
                        self.dbx = None;
                        self.retry_at = None;
                        self.st.state = State::NeedsReauth { reason: last.message.clone() };
                    }
                    RemoteError::RateLimited(secs) => {
                        let ms = match secs {
                            Some(s) => s * 1000,
                            None => self.next_backoff(),
                        };
                        self.rate_until = Some(Self::after(ms));
                        self.wait(ms, last.message.clone());
                    }
                    RemoteError::NoSpace => {
                        let ms = self.cfg.timing.no_space_ms;
                        self.retry_at = Some(Self::after(ms));
                        self.st.state = State::Stopped { reason: last.message.clone() };
                    }
                    _ => {
                        let ms = self.next_backoff();
                        self.wait(ms, last.message.clone());
                    }
                }
            }
        }
    }

    fn wait(&mut self, ms: u64, reason: String) {
        self.retry_at = Some(Self::after(ms));
        self.st.state = State::Waiting { retry_at_ms: self.now_ms() + ms as i64, reason };
    }
}

/// 出错的种类(英文,调试状态的 `last.kind`)
fn kind_of(e: &RemoteError) -> &'static str {
    match e {
        RemoteError::Offline(_) => "offline",
        RemoteError::Reauth(_) => "reauth",
        RemoteError::Scope(_) => "scope",
        RemoteError::RateLimited(_) => "rate_limited",
        RemoteError::Server(_) => "server",
        RemoteError::Conflict => "conflict",
        RemoteError::NotFound => "not_found",
        RemoteError::NoSpace => "no_space",
        RemoteError::Bad(_) => "bad",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_dropbox::{APP_KEY, Fake, Rule};
    use crate::round::testhost::MemHost;
    use crate::store::Local;

    fn timing() -> Timing {
        Timing {
            startup_ms: 50,
            debounce_ms: 100,
            min_interval_ms: 150,
            max_delay_ms: 400,
            fallback_ms: 60_000,
            longpoll_s: 2,
            changes_ms: 50,
            backoff_ms: vec![150, 300],
            no_space_ms: 60_000,
            quit_ms: 2_000,
            request_ms: 1_000,
        }
    }

    struct Pc {
        host: Arc<MemHost>,
        h: Option<Handle>,
    }

    impl Pc {
        fn new(fake: &Fake, seed: u64, name: &str) -> Pc {
            let host = Arc::new(MemHost::new(seed, name));
            let h = start(host.clone(), Config { app_key: APP_KEY.into(), endpoints: Endpoints::single(&fake.base), timing: timing(), tuning: Tuning::default() });
            Pc { host, h: Some(h) }
        }
        fn send(&self, c: Cmd) {
            self.h.as_ref().unwrap().send(c);
        }
        fn last(&self) -> Status {
            self.host.statuses.lock().unwrap().last().cloned().unwrap_or_default()
        }
        fn wait(&self, what: &str, f: impl Fn(&Status) -> bool) -> Status {
            let end = std::time::Instant::now() + Duration::from_secs(15);
            loop {
                let s = self.last();
                if f(&s) {
                    return s;
                }
                assert!(std::time::Instant::now() < end, "等不到 {what}:{s:#?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        /// 已开始的一轮结束、空闲
        fn idle_after(&self, round: u64) -> Status {
            self.wait("空闲", |s| s.round > round && !s.running && s.last.as_ref().is_some_and(|l| l.round > round))
        }
        fn connect(&self, fake: &Fake) -> Status {
            let r = self.last().round;
            self.send(Cmd::Connect);
            let s = self.wait("等待授权码", |s| s.state == State::Authorizing);
            let code = Fake::approve(&s.auth.unwrap().url).unwrap();
            assert!(fake.count("/oauth2/authorize") > 0);
            self.send(Cmd::Code(format!("  {code}\r\n"), None));
            self.idle_after(r)
        }
        fn local(&self, l: Local) {
            self.host.local(l);
            self.send(Cmd::LocalChanged);
        }
        fn sync_now(&self) -> Status {
            let r = self.last().round;
            self.send(Cmd::SyncNow(None));
            self.idle_after(r)
        }
        fn words(&self) -> Vec<String> {
            let c = self.host.conn.lock().unwrap();
            let mut q = c
                .prepare("SELECT vocab.word FROM vocab JOIN books ON books.id = vocab.book WHERE books.deleted_st IS NULL AND vocab.st NOT LIKE '-%' ORDER BY 1")
                .unwrap();
            q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        }
        fn link(&self) -> Link {
            store::link(&self.host.conn.lock().unwrap()).unwrap()
        }
        fn quit(&mut self) {
            self.h.take().unwrap().quit();
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            if let Some(h) = self.h.take() {
                h.quit();
            }
        }
    }

    fn add(w: &str) -> Local {
        Local::VocabAdd { book: 1, word: w.into(), at_ms: 1 }
    }

    #[test]
    fn connect_disconnect_resume() {
        let fake = Fake::start();
        let a = Pc::new(&fake, 1, "A");
        a.host.local(add("apple"));
        let s = a.connect(&fake);
        assert_eq!(s.state, State::Idle, "{s:#?}");
        assert!(s.last.as_ref().unwrap().ok);
        assert_eq!(s.merge.as_ref().unwrap().local_words, 1);
        assert_eq!(s.account.as_ref().unwrap().email, "zhang@example.com");
        assert!(s.auth.is_none() && s.token_stored);
        assert_eq!(a.host.opened.lock().unwrap().len(), 1);
        assert!(a.host.opened.lock().unwrap()[0].contains("code_challenge="));
        assert!(!a.host.opened.lock().unwrap()[0].contains("redirect_uri"));
        assert!(fake.files("dbid:A").keys().any(|k| k.starts_with("/log/")));

        // 断开:撤销、删凭据、paused;改动照常记成操作
        a.send(Cmd::Disconnect);
        let s = a.wait("未连接", |s| s.state == State::Disconnected);
        assert!(!s.token_stored);
        assert_eq!(fake.count("token/revoke"), 1);
        assert_eq!(a.link(), Link::Paused);
        a.host.local(add("banana"));

        // 同一个账户重新连接:直接继续,不再首次合并
        let s = a.connect(&fake);
        assert_eq!(s.state, State::Idle, "{s:#?}");
        assert!(s.merge.is_none(), "{s:#?}");
        assert_eq!(s.last.as_ref().unwrap().uploaded, 1);
        assert_eq!(a.link(), Link::Connected);
    }

    #[test]
    fn bad_codes() {
        let fake = Fake::start();
        let a = Pc::new(&fake, 2, "A");
        a.send(Cmd::Connect);
        let s = a.wait("等待授权码", |s| s.state == State::Authorizing);
        let old = Fake::approve(&s.auth.unwrap().url).unwrap();

        a.send(Cmd::Code(" \r\n".into(), None));
        a.wait("空授权码", |s| s.auth.as_ref().is_some_and(|x| x.error.as_deref() == Some(status::EMPTY_CODE)));
        assert_eq!(fake.count("/oauth2/token"), 0);

        a.send(Cmd::Code("nonsense".into(), None));
        let s = a.wait("授权码不对", |s| s.auth.as_ref().is_some_and(|x| x.error.is_some() && x.error.as_deref() != Some(status::EMPTY_CODE)));
        let auth = s.auth.unwrap();
        assert_eq!(auth.error.unwrap(), status::auth_error(&AuthError::InvalidGrant));
        assert!(auth.clear_input && !auth.exchanging);

        // 重新打开授权页:新的 verifier,旧的码对应旧的 challenge,换不到
        a.send(Cmd::Reopen);
        let s = a.wait("新的授权页", |s| s.auth.as_ref().is_some_and(|x| x.error.is_none()));
        a.send(Cmd::Code(old.clone(), None));
        a.wait("旧码", |s| s.auth.as_ref().is_some_and(|x| x.error.is_some()));
        // 新的码可以
        let code = Fake::approve(&s.auth.unwrap().url).unwrap();
        a.send(Cmd::Code(code.clone(), None));
        a.wait("连上", |s| s.state == State::Idle && s.round >= 1 && !s.running);

        // 取消
        let b = Pc::new(&fake, 3, "B");
        b.send(Cmd::Connect);
        b.wait("等待授权码", |s| s.state == State::Authorizing);
        b.send(Cmd::Cancel);
        b.wait("取消", |s| s.state == State::Disconnected && s.auth.is_none());
        // 用过的码再换:invalid_grant
        b.send(Cmd::Connect);
        b.wait("等待授权码", |s| s.state == State::Authorizing);
        b.send(Cmd::Code(code, None));
        b.wait("用过的码", |s| s.auth.as_ref().is_some_and(|x| x.error.is_some()));
    }

    #[test]
    fn two_computers_by_longpoll() {
        let fake = Fake::start();
        let a = Pc::new(&fake, 4, "A");
        let b = Pc::new(&fake, 5, "B");
        a.host.local(add("from-a"));
        b.host.local(add("from-b"));
        a.connect(&fake);
        let s = b.connect(&fake);
        assert_eq!(s.merge.as_ref().unwrap().merged_words, 2);
        assert_eq!(b.words(), ["from-a", "from-b"]);
        // A 不用点:B 的改动经长轮询到达
        a.wait("A 收到", |_| a.words().len() == 2);
        // 改动后几秒自动上传,B 经长轮询收到
        a.local(add("later"));
        b.wait("B 收到", |_| b.words().contains(&"later".to_string()));
        b.local(Local::VocabRemove { book: 1, keys: vec!["from-a".into()] });
        a.wait("A 删掉", |_| !a.words().contains(&"from-a".to_string()));
        assert_eq!(a.words(), b.words());
        let s = a.last();
        assert_eq!(s.devices.len(), 2, "{s:#?}");
        assert!(s.requests.get("files/list_folder/longpoll").copied().unwrap_or(0) > 0);
    }

    #[test]
    fn errors_and_backoff() {
        let fake = Fake::start();
        let a = Pc::new(&fake, 6, "A");
        a.connect(&fake);

        // 503:等待,退避后自动重试成功
        fake.rule(Rule { path: "list_folder".into(), status: 503, body: "{}".into(), times: Some(1), ..Rule::default() });
        let r = a.last().round;
        a.send(Cmd::SyncNow(None));
        let s = a.wait("等待", |s| matches!(s.state, State::Waiting { .. }));
        assert!(s.last.as_ref().unwrap().message.contains("HTTP 503"), "{s:#?}");
        a.wait("自动重试", |s| s.round >= r + 2 && s.state == State::Idle);

        // 提交了再断开:结果不明的上传,重试时比对内容,不换编号
        let dev = a.last().info.device.clone();
        fake.rule(Rule { path: "files/upload".into(), drop_after_commit: true, times: Some(1), ..Rule::default() });
        a.local(add("unsure"));
        a.wait("离线或等待", |s| matches!(s.state, State::Offline { .. } | State::Waiting { .. }));
        let s = a.wait("重试成功", |s| s.state == State::Idle && s.info.pending == 0);
        assert_eq!(s.info.device, dev, "{s:#?}");
        assert!(s.notice.is_none(), "{s:#?}");

        // 429:按 Retry-After 等;其间立即同步只提示
        fake.rule(Rule {
            path: "list_folder".into(),
            status: 429,
            body: r#"{"error_summary":"too_many_requests/"}"#.into(),
            headers: vec![("Retry-After".into(), "2".into())],
            times: Some(1),
            ..Rule::default()
        });
        a.send(Cmd::SyncNow(None));
        let s = a.wait("429", |s| matches!(s.state, State::Waiting { .. }));
        assert!(s.last.as_ref().unwrap().message.contains("2 秒后"), "{s:#?}");
        let round = s.round;
        a.send(Cmd::SyncNow(None));
        let s = a.wait("提示", |s| s.notice.as_deref().is_some_and(|n| n.contains("秒后自动重试")));
        assert_eq!(s.round, round);
        a.wait("2 秒后重试", |s| s.state == State::Idle && s.round > round);

        // 访问令牌过期:刷新后照常
        let before = fake.count("/oauth2/token");
        fake.expire_access();
        let s = a.sync_now();
        assert_eq!(s.state, State::Idle, "{s:#?}");
        assert!(fake.count("/oauth2/token") > before);

        // 刷新令牌被撤销:需要重新连接
        fake.revoke_all("dbid:A");
        fake.expire_access();
        a.send(Cmd::SyncNow(None));
        let s = a.wait("需要重新连接", |s| matches!(s.state, State::NeedsReauth { .. }));
        assert!(s.title_warning().is_some());
        assert_eq!(s.next_at_ms, None);
        // 重新连接
        let s = a.connect(&fake);
        assert_eq!(s.state, State::Idle, "{s:#?}");
        assert!(s.merge.is_none());
    }

    #[test]
    fn other_account_and_newer_format() {
        let fake = Fake::start();
        let a = Pc::new(&fake, 7, "A");
        a.host.local(add("mine"));
        a.connect(&fake);
        a.send(Cmd::Disconnect);
        a.wait("未连接", |s| s.state == State::Disconnected);

        // 换了账户:先确认;取消则撤销、回到未连接
        fake.with(|s| s.login = "dbid:B".into());
        a.send(Cmd::Connect);
        let s = a.wait("等待授权码", |s| s.state == State::Authorizing);
        a.send(Cmd::Code(Fake::approve(&s.auth.unwrap().url).unwrap(), None));
        a.wait("确认", |s| s.state == State::AccountChoice);
        a.send(Cmd::AccountChoice(false));
        a.wait("取消", |s| s.state == State::Disconnected);
        assert_eq!(fake.count("token/revoke"), 2);

        a.send(Cmd::Connect);
        let s = a.wait("等待授权码", |s| s.state == State::Authorizing);
        let r = s.round;
        a.send(Cmd::Code(Fake::approve(&s.auth.unwrap().url).unwrap(), None));
        a.wait("确认", |s| s.state == State::AccountChoice);
        a.send(Cmd::AccountChoice(true));
        let s = a.idle_after(r);
        assert_eq!(s.account.as_ref().unwrap().id, "dbid:B");
        assert_eq!(s.merge.as_ref().unwrap().merged_words, 1);
        assert!(fake.files("dbid:B").keys().any(|k| k.starts_with("/log/")));

        // format.json 比程序新:停止,不自动重试
        fake.with(|s| {
            let f = s.accounts.get_mut("dbid:B").unwrap();
            f.files.get_mut("/format.json").unwrap().data = br#"{"format":99,"created_ms":0}"#.to_vec();
            f.seq += 1;
        });
        let s = a.wait("停止", |s| matches!(&s.state, State::Stopped { reason } if *reason == status::newer_format()));
        assert_eq!(s.next_at_ms, None);
    }

    #[test]
    fn quit_pushes_pending() {
        let fake = Fake::start();
        let mut a = Pc::new(&fake, 8, "A");
        a.connect(&fake);
        a.local(add("last-minute"));
        a.quit();
        let found = fake.files("dbid:A").iter().any(|(k, f)| k.starts_with("/log/") && String::from_utf8_lossy(&f.data).contains("last-minute"));
        assert!(found);
    }

    #[test]
    fn startup_states() {
        let fake = Fake::start();
        let mut a = Pc::new(&fake, 9, "A");
        a.connect(&fake);
        a.quit();
        // 重启:凭据还在 → 3 秒(这里 50 毫秒)后一轮
        let host = a.host.clone();
        host.statuses.lock().unwrap().clear();
        let h = start(host.clone(), Config { app_key: APP_KEY.into(), endpoints: Endpoints::single(&fake.base), timing: timing(), tuning: Tuning::default() });
        let b = Pc { host: host.clone(), h: Some(h) };
        let r = b.last().round;
        b.wait("启动后的一轮", |s| s.state == State::Idle && s.last.as_ref().is_some_and(|l| l.round > r && l.ok));
        drop(b);
        host.statuses.lock().unwrap().clear();
        // 凭据没了 → 需要重新连接
        host.secret_set(SECRET, "").unwrap();
        let c = Pc { host: host.clone(), h: Some(start(host.clone(), Config { app_key: APP_KEY.into(), endpoints: Endpoints::single(&fake.base), timing: timing(), tuning: Tuning::default() })) };
        c.wait("需要重新连接", |s| matches!(s.state, State::NeedsReauth { .. }));
        drop(c);
        host.statuses.lock().unwrap().clear();
        // 没有 App key
        let d = Pc { host: host.clone(), h: Some(start(host, Config { app_key: String::new(), endpoints: Endpoints::single(&fake.base), timing: timing(), tuning: Tuning::default() })) };
        d.wait("没有配置", |s| s.state == State::NotConfigured && !s.configured);
    }
}
