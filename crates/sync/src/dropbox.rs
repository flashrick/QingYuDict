//! Dropbox 的 HTTP 客户端(架构文档 12.14、12.17)。
//!
//! 只用设计里列出的接口。访问令牌只在内存里,过期前或回 401 时用刷新令牌换新的。
//! 请求和回复都不记令牌。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::oauth::{self, AuthError, Endpoints};
use crate::remote::{FileMeta, Listing, Mode, Remote, RemoteError, Result};

pub fn net_text(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "超时".into()
    } else if e.is_connect() {
        "连不上服务器".into()
    } else {
        // 不带地址:地址里没有秘密,但提示短一些
        let mut s = e.to_string();
        if let Some(i) = s.find(" for url") {
            s.truncate(i);
        }
        s
    }
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("QingYuDict/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(400))
        .build()
        .expect("建 HTTP 客户端")
}

/// 本次运行各接口的请求次数、时钟偏差(调试状态)
#[derive(Debug, Clone, Default)]
pub struct Counters {
    pub requests: BTreeMap<String, u64>,
    /// Dropbox 的 `Date` 头减本机时间(毫秒)
    pub clock_skew_ms: Option<i64>,
}

pub struct Dropbox {
    http: reqwest::Client,
    ep: Endpoints,
    app_key: String,
    refresh_token: String,
    access: Option<(String, Instant)>,
    pub counters: Arc<Mutex<Counters>>,
    /// 每个请求(长轮询以外)的超时
    pub timeout: Duration,
    /// 本机时间(毫秒),算时钟偏差用
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
}

#[derive(Deserialize)]
struct Account {
    account_id: String,
    #[serde(default)]
    name: Option<AccountName>,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize)]
struct AccountName {
    display_name: String,
}

/// 账户(设置页显示)
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccountInfo {
    pub id: String,
    pub name: String,
    pub email: String,
}

/// RFC 7231 的日期(`Sun, 06 Nov 1994 08:49:37 GMT`)→ 毫秒
fn parse_http_date(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() != 6 {
        return None;
    }
    let day: i64 = p[1].parse().ok()?;
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == p[2])? as i64 + 1;
    let year: i64 = p[3].parse().ok()?;
    let t: Vec<i64> = p[4].split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    if t.len() != 3 {
        return None;
    }
    // Howard Hinnant 的 days_from_civil
    let y = if mon <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mon + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + t[0] * 3600 + t[1] * 60 + t[2]) * 1000)
}

/// 409 的 `error_summary` → 种类
fn conflict_kind(summary: &str) -> RemoteError {
    if summary.contains("insufficient_space") {
        RemoteError::NoSpace
    } else if summary.contains("not_found") {
        RemoteError::NotFound
    } else if summary.contains("conflict") {
        RemoteError::Conflict
    } else {
        RemoteError::Bad(format!("409 {summary}"))
    }
}

impl Dropbox {
    pub fn new(http: reqwest::Client, ep: Endpoints, app_key: &str, refresh_token: &str, now_ms: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Dropbox {
            http,
            ep,
            app_key: app_key.to_string(),
            refresh_token: refresh_token.to_string(),
            access: None,
            counters: Arc::default(),
            timeout: Duration::from_secs(60),
            now_ms,
        }
    }

    /// 刚换到的令牌直接用,不必再刷新一次
    pub fn set_access(&mut self, token: &str, expires_in: u64) {
        self.access = Some((token.to_string(), Instant::now() + Duration::from_secs(expires_in.max(60))));
    }

    fn count(&self, name: &str) {
        if let Ok(mut c) = self.counters.lock() {
            *c.requests.entry(name.to_string()).or_default() += 1;
        }
    }

    async fn token(&mut self, force: bool) -> Result<String> {
        if !force
            && let Some((t, exp)) = &self.access
            && *exp > Instant::now() + Duration::from_secs(300)
        {
            return Ok(t.clone());
        }
        self.count("oauth2/token");
        match oauth::refresh(&self.http, &self.ep, &self.app_key, &self.refresh_token).await {
            Ok(t) => {
                self.set_access(&t.access, t.expires_in);
                Ok(t.access)
            }
            Err(AuthError::InvalidGrant) => Err(RemoteError::Reauth("刷新令牌失效".into())),
            Err(AuthError::Rejected(e)) => Err(RemoteError::Reauth(e)),
            Err(AuthError::Network(e)) => Err(RemoteError::Offline(e)),
            Err(AuthError::Bad(e)) => Err(RemoteError::Bad(e)),
        }
    }

    fn note_date(&self, headers: &reqwest::header::HeaderMap) {
        if let Some(d) = headers.get(reqwest::header::DATE).and_then(|v| v.to_str().ok()).and_then(parse_http_date)
            && let Ok(mut c) = self.counters.lock()
        {
            c.clock_skew_ms = Some(d - (self.now_ms)());
        }
    }

    /// 发一个请求;401 时刷新一次再发。`build` 每次用新的访问令牌建请求。
    async fn send(
        &mut self,
        name: &str,
        build: impl Fn(&reqwest::Client, &str) -> reqwest::RequestBuilder,
    ) -> Result<(u16, reqwest::header::HeaderMap, Vec<u8>)> {
        let mut force = false;
        for attempt in 0..2 {
            let token = self.token(force).await?;
            self.count(name);
            let r = build(&self.http, &token).timeout(self.timeout).send().await.map_err(|e| RemoteError::Offline(net_text(&e)))?;
            let status = r.status().as_u16();
            let headers = r.headers().clone();
            self.note_date(&headers);
            let body = r.bytes().await.map_err(|e| RemoteError::Offline(net_text(&e)))?.to_vec();
            match status {
                200 => return Ok((status, headers, body)),
                401 => {
                    let text = String::from_utf8_lossy(&body);
                    if text.contains("missing_scope") {
                        return Err(RemoteError::Scope(text.chars().take(200).collect()));
                    }
                    if attempt == 0 {
                        force = true;
                        continue;
                    }
                    return Err(RemoteError::Reauth("刷新后仍然 401".into()));
                }
                403 => return Err(RemoteError::Scope(String::from_utf8_lossy(&body).chars().take(200).collect())),
                409 => {
                    let summary = serde_json::from_slice::<Value>(&body)
                        .ok()
                        .and_then(|v| v.get("error_summary").and_then(|s| s.as_str()).map(str::to_string))
                        .unwrap_or_default();
                    return Err(conflict_kind(&summary));
                }
                429 => {
                    let secs = headers.get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
                    return Err(RemoteError::RateLimited(secs));
                }
                s if s >= 500 => return Err(RemoteError::Server(s)),
                s => return Err(RemoteError::Bad(format!("HTTP {s} {}", String::from_utf8_lossy(&body).chars().take(200).collect::<String>()))),
            }
        }
        unreachable!("最多两次")
    }

    async fn rpc(&mut self, name: &str, body: Value) -> Result<Value> {
        let url = format!("{}/2/{name}", self.ep.api);
        let text = body.to_string();
        let (_, _, data) = self
            .send(name, |h, t| {
                h.post(&url).bearer_auth(t).header("Content-Type", "application/json").body(text.clone())
            })
            .await?;
        if data.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&data).map_err(|e| RemoteError::Bad(e.to_string()))
    }

    pub async fn account(&mut self) -> Result<AccountInfo> {
        let v = self.rpc("users/get_current_account", Value::Null).await?;
        let a: Account = serde_json::from_value(v).map_err(|e| RemoteError::Bad(e.to_string()))?;
        Ok(AccountInfo {
            id: a.account_id,
            name: a.name.map(|n| n.display_name).unwrap_or_default(),
            email: a.email.unwrap_or_default(),
        })
    }

    pub async fn revoke(&mut self) -> Result<()> {
        self.rpc("auth/token/revoke", Value::Null).await.map(|_| ())
    }

    fn entries(v: &Value, out: &mut Vec<FileMeta>) {
        if let Some(list) = v.get("entries").and_then(|e| e.as_array()) {
            for e in list {
                if e.get(".tag").and_then(|t| t.as_str()) == Some("file") {
                    out.push(FileMeta {
                        path: e.get("path_lower").and_then(|p| p.as_str()).unwrap_or_default().to_string(),
                        rev: e.get("rev").and_then(|p| p.as_str()).unwrap_or_default().to_string(),
                        size: e.get("size").and_then(|p| p.as_u64()).unwrap_or(0),
                    });
                }
            }
        }
    }
}

impl Remote for Dropbox {
    async fn list(&mut self) -> Result<Listing> {
        let mut files = Vec::new();
        let mut v = match self.rpc("files/list_folder", json!({"path": "", "recursive": true, "include_deleted": false})).await {
            Ok(v) => v,
            // 应用文件夹还没建(第一次写之前)
            Err(RemoteError::NotFound) => return Ok(Listing::default()),
            Err(e) => return Err(e),
        };
        loop {
            Self::entries(&v, &mut files);
            let cursor = v.get("cursor").and_then(|c| c.as_str()).unwrap_or_default().to_string();
            if v.get("has_more").and_then(|h| h.as_bool()) != Some(true) {
                return Ok(Listing { files, cursor });
            }
            v = self.rpc("files/list_folder/continue", json!({ "cursor": cursor })).await?;
        }
    }

    async fn download(&mut self, path: &str) -> Result<Option<(Vec<u8>, String)>> {
        let url = format!("{}/2/files/download", self.ep.content);
        let arg = json!({ "path": path }).to_string();
        match self.send("files/download", |h, t| h.post(&url).bearer_auth(t).header("Dropbox-API-Arg", arg.clone())).await {
            Ok((_, headers, body)) => {
                let rev = headers
                    .get("dropbox-api-result")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .and_then(|v| v.get("rev").and_then(|r| r.as_str()).map(str::to_string))
                    .unwrap_or_default();
                Ok(Some((body, rev)))
            }
            Err(RemoteError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn upload(&mut self, path: &str, data: &[u8], mode: Mode) -> Result<String> {
        let url = format!("{}/2/files/upload", self.ep.content);
        let mode = match mode {
            Mode::Add => json!("add"),
            Mode::Overwrite => json!("overwrite"),
            Mode::Update(rev) => json!({".tag": "update", "update": rev}),
        };
        let arg = json!({"path": path, "mode": mode, "autorename": false, "mute": true, "strict_conflict": true}).to_string();
        let data = data.to_vec();
        let (_, _, body) = self
            .send("files/upload", |h, t| {
                h.post(&url)
                    .bearer_auth(t)
                    .header("Dropbox-API-Arg", arg.clone())
                    .header("Content-Type", "application/octet-stream")
                    .body(data.clone())
            })
            .await?;
        serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|v| v.get("rev").and_then(|r| r.as_str()).map(str::to_string))
            .ok_or_else(|| RemoteError::Bad("上传的回复里没有 rev".into()))
    }

    async fn delete(&mut self, path: &str) -> Result<()> {
        match self.rpc("files/delete_v2", json!({ "path": path })).await {
            Ok(_) | Err(RemoteError::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn longpoll(&mut self, cursor: &str, timeout_s: u64) -> Result<(bool, Option<u64>)> {
        longpoll(self.http.clone(), self.ep.notify.clone(), cursor.to_string(), timeout_s, self.counters.clone()).await
    }
}

/// 长轮询(不带令牌)。参数都是自己的,引擎可以一边等它一边用 [`Dropbox`] 做别的
pub async fn longpoll(
    http: reqwest::Client,
    notify: String,
    cursor: String,
    timeout_s: u64,
    counters: Arc<Mutex<Counters>>,
) -> Result<(bool, Option<u64>)> {
    if let Ok(mut c) = counters.lock() {
        *c.requests.entry("files/list_folder/longpoll".into()).or_default() += 1;
    }
    let r = http
        .post(format!("{notify}/2/files/list_folder/longpoll"))
        .header("Content-Type", "application/json")
        .body(json!({"cursor": cursor, "timeout": timeout_s}).to_string())
        .timeout(Duration::from_secs(timeout_s + 90))
        .send()
        .await
        .map_err(|e| RemoteError::Offline(net_text(&e)))?;
    let status = r.status().as_u16();
    let body = r.text().await.map_err(|e| RemoteError::Offline(net_text(&e)))?;
    match status {
        200 => {
            let v: Value = serde_json::from_str(&body).map_err(|e| RemoteError::Bad(e.to_string()))?;
            Ok((v.get("changes").and_then(|c| c.as_bool()).unwrap_or(false), v.get("backoff").and_then(|b| b.as_u64())))
        }
        // 游标失效:当作有变化,重新列
        409 => Ok((true, None)),
        429 => Err(RemoteError::RateLimited(None)),
        s if s >= 500 => Err(RemoteError::Server(s)),
        s => Err(RemoteError::Bad(format!("HTTP {s}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_date() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777_000));
        assert_eq!(parse_http_date("garbage"), None);
    }

    #[test]
    fn conflicts() {
        assert_eq!(conflict_kind("path/conflict/file/.."), RemoteError::Conflict);
        assert_eq!(conflict_kind("path/not_found/.."), RemoteError::NotFound);
        assert_eq!(conflict_kind("path_lookup/not_found/"), RemoteError::NotFound);
        assert_eq!(conflict_kind("path/insufficient_space/.."), RemoteError::NoSpace);
    }
}
