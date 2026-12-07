//! 状态与中文提示(架构文档 12.16、12.17;文字见验收文档 D3)。
//!
//! 错误文字都在这里,每种一个函数,单元测试逐字核对。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::dropbox::AccountInfo;
use crate::oauth::AuthError;
use crate::remote::RemoteError;
use crate::store::{Info, MergeReport};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum State {
    /// 没有 App key
    NotConfigured,
    /// `words.db` 打不开
    Unavailable,
    Disconnected,
    /// 等待授权码
    Authorizing,
    /// 连接后发现是另一个账户,等用户选"合并"或"取消"
    AccountChoice,
    Merging,
    Idle,
    Syncing,
    Offline { retry_at_ms: i64 },
    Waiting { retry_at_ms: i64, reason: String },
    Stopped { reason: String },
    NeedsReauth { reason: String },
}

/// 等待授权码时(不含 verifier)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AuthView {
    pub url: String,
    pub exchanging: bool,
    pub error: Option<String>,
    /// 授权码不对时清空输入框;网络出错时保留
    pub clear_input: bool,
}

/// 上一轮同步
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Last {
    pub round: u64,
    pub started_ms: i64,
    pub ms: u64,
    pub ok: bool,
    /// 出错的种类(英文,给检查程序看)
    pub kind: String,
    pub message: String,
    pub detail: String,
    pub uploaded: u64,
    pub applied: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub last_seen_ms: i64,
    pub this: bool,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub configured: bool,
    pub state: State,
    pub auth: Option<AuthView>,
    pub account: Option<AccountInfo>,
    pub device_name: String,
    pub auto: bool,
    /// 已开始的轮数
    pub round: u64,
    pub running: bool,
    pub last: Option<Last>,
    pub next_at_ms: Option<i64>,
    pub merge: Option<MergeReport>,
    /// 一次性的提示(换编号等)
    pub notice: Option<String>,
    pub clock_skew_ms: Option<i64>,
    pub token_stored: bool,
    pub requests: BTreeMap<String, u64>,
    pub devices: Vec<DeviceView>,
    pub info: Info,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            configured: true,
            state: State::Disconnected,
            auth: None,
            account: None,
            device_name: String::new(),
            auto: true,
            round: 0,
            running: false,
            last: None,
            next_at_ms: None,
            merge: None,
            notice: None,
            clock_skew_ms: None,
            token_stored: false,
            requests: BTreeMap::new(),
            devices: Vec::new(),
            info: Info::default(),
        }
    }
}

impl Status {
    /// 标题栏要不要提示(只在需要重新连接和版本较新时)
    pub fn title_warning(&self) -> Option<&'static str> {
        match &self.state {
            State::NeedsReauth { .. } => Some(TITLE_STOPPED),
            State::Stopped { reason } if reason == &newer_version() => Some(TITLE_STOPPED),
            _ => None,
        }
    }
}

pub const TITLE_STOPPED: &str = "Dropbox 同步已停止,请到 设置 · 同步 查看";
pub const NOT_CONFIGURED: &str = "这个版本没有配置 Dropbox 应用,不能同步";
pub const UNAVAILABLE: &str = "查词记录数据库打不开,不能同步";
pub const EMPTY_CODE: &str = "请粘贴 Dropbox 网页上显示的授权码";
pub const SYNCING: &str = "正在同步…";
pub const CONNECTING: &str = "正在连接…";
pub const REMOVED_NOTICE: &str = "这台电脑曾在别的电脑上被移除,已作为新设备重新加入";
pub const COPIED_NOTICE: &str = "这份数据是从别处复制来的,已作为新设备加入同步";
pub const WIPED_NOTICE: &str = "云端的同步数据不见了(可能被删除了),已用本机的数据重新上传";

pub fn newer_version() -> String {
    "其他电脑上的轻语版本较新,请先更新本机的程序".into()
}

pub fn newer_format() -> String {
    "Dropbox 里的同步数据是新版本的轻语写的,请先更新本机的程序".into()
}

/// 换令牌失败时输入框下面的文字(12.13 第 6 步)
pub fn auth_error(e: &AuthError) -> String {
    match e {
        AuthError::InvalidGrant => "授权码不对或已过期,请点\"重新打开授权页\"再授权一次".into(),
        AuthError::Network(r) => format!("连不上 Dropbox:{r}。请检查网络后再点\"连接\""),
        AuthError::Rejected(r) => format!("Dropbox 拒绝了这个应用的授权请求({r})"),
        AuthError::Bad(_) => "Dropbox 返回的内容无法识别".into(),
    }
}

/// 一轮同步出错时设置页的文字(12.17)
pub fn remote_error(e: &RemoteError, pending: u64) -> String {
    match e {
        RemoteError::Offline(_) => format!("没有网络,改动先存在本机,连上后自动同步(待上传 {pending} 条)"),
        RemoteError::Reauth(_) => "Dropbox 的授权已失效(可能在网站上撤销了),请重新连接".into(),
        RemoteError::Scope(_) => "授权的权限不够,请断开后重新连接".into(),
        RemoteError::RateLimited(s) => format!("Dropbox 要求稍后再试,{} 秒后自动重试", s.unwrap_or(30)),
        RemoteError::Server(code) => format!("Dropbox 暂时出错(HTTP {code}),稍后自动重试"),
        RemoteError::NoSpace => "Dropbox 空间已满,本机的改动暂时传不上去".into(),
        RemoteError::Conflict | RemoteError::NotFound => "同步时文件有变化,稍后自动重试".into(),
        RemoteError::Bad(_) => "Dropbox 返回的内容无法识别".into(),
    }
}

pub fn db_error(reason: &str) -> String {
    format!("本机的查词记录数据库写入失败:{reason}")
}

pub fn skipped(n: u64) -> String {
    format!("有 {n} 条记录读不出来,已跳过")
}

pub fn clock_skew(ms: i64) -> Option<String> {
    let min = ms.abs() / 60_000;
    (ms.abs() > 10 * 60_000).then(|| format!("这台电脑的时钟与网络时间相差约 {min} 分钟,同步的先后可能不准"))
}

/// 千分位(1,234)
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn merged(m: &MergeReport) -> String {
    format!(
        "已合并:本机 {} 个生词、云端 {} 个,合并后 {} 个;查词历史合并后 {} 条",
        thousands(m.local_words),
        thousands(m.cloud_words),
        thousands(m.merged_words),
        thousands(m.merged_history)
    )
}

pub fn success(uploaded: u64, applied: u64) -> String {
    format!("成功,上传 {uploaded} 条、收到 {applied} 条")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        assert_eq!(thousands(1234), "1,234");
        assert_eq!(thousands(12), "12");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(
            merged(&MergeReport { local_words: 1234, cloud_words: 2345, merged_words: 3001, merged_history: 5678 }),
            "已合并:本机 1,234 个生词、云端 2,345 个,合并后 3,001 个;查词历史合并后 5,678 条"
        );
        assert_eq!(success(3, 12), "成功,上传 3 条、收到 12 条");
        assert_eq!(remote_error(&RemoteError::Offline("x".into()), 4), "没有网络,改动先存在本机,连上后自动同步(待上传 4 条)");
        assert_eq!(remote_error(&RemoteError::Server(503), 0), "Dropbox 暂时出错(HTTP 503),稍后自动重试");
        assert_eq!(remote_error(&RemoteError::RateLimited(Some(20)), 0), "Dropbox 要求稍后再试,20 秒后自动重试");
        assert_eq!(auth_error(&AuthError::InvalidGrant), "授权码不对或已过期,请点\"重新打开授权页\"再授权一次");
        assert_eq!(clock_skew(5 * 60_000), None);
        assert_eq!(clock_skew(-12 * 60_000).as_deref(), Some("这台电脑的时钟与网络时间相差约 12 分钟,同步的先后可能不准"));
    }
}
