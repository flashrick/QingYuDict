//! 假的 Dropbox(架构文档 12.19)。只监听 127.0.0.1,系统分配端口。
//!
//! 只实现 12.14 用到的接口:OAuth(真的校验 PKCE)、列目录(带游标、分页)、长轮询(真的挂起)、
//! 下载、上传(add / overwrite / update + strict_conflict)、删除、撤销、账户。
//! 另有测试用的规则:某个接口回指定的状态、晚回、提交后断开连接;访问令牌过期;清空文件夹;`Date` 偏移。
//!
//! 只依赖 `tiny_http`、`serde_json`、`sha2`,`sync` 的单元测试和 `app` 的第 2 层检查都用 `#[path]` 引入。

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const APP_KEY: &str = "ip5j0igtijtxtl5";

#[derive(Debug, Clone)]
pub struct File {
    pub data: Vec<u8>,
    pub rev: String,
}

#[derive(Debug, Clone)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub email: String,
    /// 小写路径 → 文件
    pub files: BTreeMap<String, File>,
    /// 每次改动加一(列目录的游标、长轮询)
    pub seq: u64,
}

struct Code {
    challenge: String,
    account: String,
    issued: Instant,
    used: bool,
}

/// 测试用的规则:路径(如 `files/upload`)里含 `path` 的请求按规则处理
#[derive(Debug, Clone, Default)]
pub struct Rule {
    pub path: String,
    /// 0 = 不改回复(只用 `delay_ms` 或 `drop_after_commit`)
    pub status: u16,
    pub body: String,
    pub headers: Vec<(String, String)>,
    /// 生效几次;`None` = 一直
    pub times: Option<u32>,
    pub delay_ms: u64,
    /// 照常处理(上传真的写进去),然后不回复就断开
    pub drop_after_commit: bool,
}

#[derive(Debug, Clone)]
pub struct Logged {
    pub method: String,
    pub path: String,
    pub arg: String,
    pub len: usize,
    pub at: Instant,
}

pub struct State {
    pub accounts: BTreeMap<String, Account>,
    /// 授权页"登录"的账户
    pub login: String,
    codes: BTreeMap<String, Code>,
    /// 刷新令牌 → 账户
    refresh: BTreeMap<String, String>,
    /// 访问令牌 → (账户, 刷新令牌, 过期时刻)
    access: BTreeMap<String, (String, String, Instant)>,
    next: u64,
    pub rules: Vec<Rule>,
    pub log: Vec<Logged>,
    pub access_ttl: Duration,
    pub code_ttl: Duration,
    /// `Date` 头相对真实时间的偏移
    pub date_offset_ms: i64,
    /// 列目录每页几项
    pub page: usize,
}

pub struct Fake {
    pub base: String,
    pub state: Arc<(Mutex<State>, Condvar)>,
    server: Arc<tiny_http::Server>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn b64url(data: &[u8]) -> String {
    const B: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for (i, v) in [n >> 18, n >> 12, n >> 6, n].into_iter().enumerate() {
            if i <= c.len() {
                out.push(B[(v & 63) as usize] as char);
            }
        }
    }
    out
}

fn query(s: &str) -> BTreeMap<String, String> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (unescape(k), unescape(v))
        })
        .collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn http_date(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    format!("{wd}, {d:02} {mon} {y} {:02}:{:02}:{:02} GMT", tod / 3600, tod / 60 % 60, tod % 60)
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
}

fn json_reply(status: u16, v: Value) -> Reply {
    Reply { status, body: v.to_string().into_bytes(), headers: vec![("Content-Type".into(), "application/json".into())] }
}

fn err409(summary: &str) -> Reply {
    json_reply(409, json!({"error_summary": summary, "error": {".tag": summary.split('/').next().unwrap_or("")}}))
}

fn oauth_err(e: &str) -> Reply {
    json_reply(400, json!({"error": e, "error_description": e}))
}

impl Fake {
    /// 开一个假服务器,带一个账户 `dbid:A`(张三)
    pub fn start() -> Fake {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("开假服务器"));
        let port = server.server_addr().to_ip().expect("ip").port();
        let mut accounts = BTreeMap::new();
        for (id, name, email) in [("dbid:A", "张三", "zhang@example.com"), ("dbid:B", "李四", "li@example.com")] {
            accounts.insert(id.to_string(), Account { id: id.into(), name: name.into(), email: email.into(), files: BTreeMap::new(), seq: 0 });
        }
        let state = Arc::new((
            Mutex::new(State {
                accounts,
                login: "dbid:A".into(),
                codes: BTreeMap::new(),
                refresh: BTreeMap::new(),
                access: BTreeMap::new(),
                next: 1,
                rules: Vec::new(),
                log: Vec::new(),
                access_ttl: Duration::from_secs(14_400),
                code_ttl: Duration::from_secs(300),
                date_offset_ms: 0,
                page: 1000,
            }),
            Condvar::new(),
        ));
        let (s2, st2) = (server.clone(), state.clone());
        std::thread::Builder::new()
            .name("fake-dropbox".into())
            .spawn(move || {
                for req in s2.incoming_requests() {
                    let st = st2.clone();
                    std::thread::spawn(move || serve(&st, req));
                }
            })
            .expect("启动假服务器线程");
        Fake { base: format!("http://127.0.0.1:{port}"), state, server }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.state.0.lock().unwrap();
        let r = f(&mut s);
        self.state.1.notify_all();
        r
    }

    pub fn rule(&self, r: Rule) {
        self.with(|s| s.rules.push(r));
    }

    pub fn clear_rules(&self) {
        self.with(|s| s.rules.clear());
    }

    /// 撤销某账户全部的刷新令牌(相当于在网站上断开了应用)
    pub fn revoke_all(&self, account: &str) {
        self.with(|s| {
            s.refresh.retain(|_, a| a != account);
            s.access.retain(|_, (a, _, _)| a != account);
        });
    }

    /// 让现有的访问令牌全部过期
    pub fn expire_access(&self) {
        self.with(|s| {
            let past = Instant::now() - Duration::from_secs(1);
            for v in s.access.values_mut() {
                v.2 = past;
            }
        });
    }

    /// 清空整个应用文件夹
    pub fn wipe(&self, account: &str) {
        self.with(|s| {
            if let Some(a) = s.accounts.get_mut(account) {
                a.files.clear();
                a.seq += 1;
            }
        });
    }

    pub fn files(&self, account: &str) -> BTreeMap<String, File> {
        self.with(|s| s.accounts.get(account).map(|a| a.files.clone()).unwrap_or_default())
    }

    pub fn count(&self, path: &str) -> usize {
        self.with(|s| s.log.iter().filter(|l| l.path.contains(path)).count())
    }

    /// 相当于用户在浏览器里打开授权地址、登录、点"允许":用 HTTP 请求授权页,读出 `<code id="code">`
    pub fn approve(url: &str) -> Result<String, String> {
        let rest = url.strip_prefix("http://").ok_or("不是 http 地址")?;
        let (host, path) = rest.split_once('/').ok_or("地址不对")?;
        let mut s = std::net::TcpStream::connect(host).map_err(|e| e.to_string())?;
        use std::io::Write;
        write!(s, "GET /{path} HTTP/1.0\r\nHost: {host}\r\n\r\n").map_err(|e| e.to_string())?;
        let mut text = String::new();
        s.read_to_string(&mut text).map_err(|e| e.to_string())?;
        let status = text.split_whitespace().nth(1).unwrap_or("");
        if status != "200" {
            return Err(format!("授权页回 {status}: {}", text.rsplit("\r\n\r\n").next().unwrap_or("")));
        }
        let start = text.find("<code id=\"code\">").ok_or("网页里没有授权码")? + "<code id=\"code\">".len();
        let end = text[start..].find("</code>").ok_or("网页里没有授权码")? + start;
        Ok(text[start..end].to_string())
    }
}

fn serve(st: &Arc<(Mutex<State>, Condvar)>, mut req: tiny_http::Request) {
    let url = req.url().to_string();
    let (path, q) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let path = path.to_string();
    let q = q.to_string();
    let method = req.method().to_string();
    let header = |name: &'static str| req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string());
    let arg = header("Dropbox-API-Arg").unwrap_or_default();
    let auth = header("Authorization").unwrap_or_default();
    let mut body = Vec::new();
    let _ = req.as_reader().read_to_end(&mut body);

    // 规则
    let rule = {
        let mut s = st.0.lock().unwrap();
        s.log.push(Logged { method: method.clone(), path: path.clone(), arg: arg.clone(), len: body.len(), at: Instant::now() });
        // 长轮询的路径里也有 list_folder:没指明时不算它,否则规则可能被它先用掉
        let i = s.rules.iter().position(|r| path.contains(&r.path) && (r.path.contains("longpoll") || !path.contains("longpoll")));
        let r = i.map(|i| s.rules[i].clone());
        if let Some(i) = i
            && let Some(t) = &mut s.rules[i].times
        {
            *t -= 1;
            if *t == 0 {
                s.rules.remove(i);
            }
        }
        r
    };
    if let Some(r) = &rule
        && r.delay_ms > 0
    {
        std::thread::sleep(Duration::from_millis(r.delay_ms));
    }
    let reply = match &rule {
        Some(r) if r.status != 0 => Reply {
            status: r.status,
            body: r.body.clone().into_bytes(),
            headers: [("Content-Type".to_string(), "application/json".to_string())].into_iter().chain(r.headers.clone()).collect(),
        },
        _ => handle(st, &method, &path, &q, &arg, &auth, &body),
    };
    if rule.as_ref().is_some_and(|r| r.drop_after_commit) {
        // 已经处理了,回复只写一点就不动了(客户端等到超时 = 连接断了;tiny_http 不能主动断开)
        let resp = tiny_http::Response::new(tiny_http::StatusCode(200), Vec::new(), std::io::Cursor::new(b"{".to_vec()), Some(4096), None);
        let _ = req.respond(resp);
        return;
    }
    let offset = st.0.lock().unwrap().date_offset_ms;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64 + offset;
    let mut resp = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
    resp.add_header(tiny_http::Header::from_bytes("Date", http_date(now)).unwrap());
    for (k, v) in reply.headers {
        resp.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
    }
    let _ = req.respond(resp);
}

fn handle(st: &Arc<(Mutex<State>, Condvar)>, method: &str, path: &str, q: &str, arg: &str, auth: &str, body: &[u8]) -> Reply {
    match (method, path) {
        ("GET", "/oauth2/authorize") => return authorize(st, q),
        ("POST", "/oauth2/token") => return token(st, &String::from_utf8_lossy(body)),
        ("POST", "/2/files/list_folder/longpoll") => return longpoll(st, body),
        _ => {}
    }
    let mut s = st.0.lock().unwrap();
    // 访问令牌
    let token = auth.strip_prefix("Bearer ").unwrap_or("");
    let acct = match s.access.get(token) {
        Some((a, _, exp)) if *exp > Instant::now() => a.clone(),
        Some(_) => return json_reply(401, json!({"error_summary": "expired_access_token/", "error": {".tag": "expired_access_token"}})),
        None => return json_reply(401, json!({"error_summary": "invalid_access_token/", "error": {".tag": "invalid_access_token"}})),
    };
    let rpc: Value = if arg.is_empty() { serde_json::from_slice(body).unwrap_or(Value::Null) } else { serde_json::from_str(arg).unwrap_or(Value::Null) };
    let p = rpc.get("path").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let page = s.page;
    let r = match path {
        "/2/users/get_current_account" => {
            let a = &s.accounts[&acct];
            json_reply(200, json!({"account_id": a.id, "name": {"display_name": a.name}, "email": a.email}))
        }
        "/2/auth/token/revoke" => {
            if let Some((_, rt, _)) = s.access.get(token).cloned() {
                s.refresh.remove(&rt);
                s.access.retain(|_, v| v.1 != rt);
            }
            json_reply(200, Value::Null)
        }
        "/2/files/list_folder" => {
            if !p.is_empty() {
                return json_reply(400, json!({"error_summary": "这里只列根目录"}));
            }
            list_page(&s.accounts[&acct], 0, page)
        }
        "/2/files/list_folder/continue" => {
            let c = rpc.get("cursor").and_then(|v| v.as_str()).unwrap_or("");
            let parts: Vec<&str> = c.split('|').collect();
            match (parts.first(), parts.get(2).and_then(|v| v.parse::<usize>().ok())) {
                (Some(a), Some(off)) if *a == acct => list_page(&s.accounts[&acct], off, page),
                _ => err409("reset/"),
            }
        }
        "/2/files/download" => match s.accounts[&acct].files.get(&p) {
            Some(f) => Reply {
                status: 200,
                body: f.data.clone(),
                headers: vec![
                    ("Content-Type".into(), "application/octet-stream".into()),
                    ("Dropbox-API-Result".into(), json!({"path_lower": p, "rev": f.rev, "size": f.data.len()}).to_string()),
                ],
            },
            None => err409("path/not_found/"),
        },
        "/2/files/upload" => {
            let mode = rpc.get("mode").cloned().unwrap_or(json!("add"));
            let strict = rpc.get("strict_conflict").and_then(|v| v.as_bool()).unwrap_or(false);
            if !strict {
                return json_reply(400, json!({"error_summary": "本程序应该总带 strict_conflict"}));
            }
            let n = s.next;
            s.next += 1;
            let a = s.accounts.get_mut(&acct).unwrap();
            let cur = a.files.get(&p).cloned();
            let ok = match (&mode, &cur) {
                (Value::String(m), None) if m == "add" || m == "overwrite" => true,
                (Value::String(m), Some(_)) if m == "overwrite" => true,
                (Value::String(_), Some(_)) => false,
                (m, Some(f)) => m.get("update").and_then(|v| v.as_str()) == Some(f.rev.as_str()),
                (m, None) => m.get(".tag").and_then(|v| v.as_str()) != Some("update"),
            };
            if !ok {
                return err409("path/conflict/file/");
            }
            let rev = format!("{n:09x}");
            a.files.insert(p.clone(), File { data: body.to_vec(), rev: rev.clone() });
            a.seq += 1;
            json_reply(200, json!({"path_lower": p, "rev": rev, "size": body.len(), "name": p.rsplit('/').next()}))
        }
        "/2/files/delete_v2" => {
            let a = s.accounts.get_mut(&acct).unwrap();
            if a.files.remove(&p).is_some() {
                a.seq += 1;
                json_reply(200, json!({"metadata": {".tag": "file", "path_lower": p}}))
            } else {
                err409("path_lookup/not_found/")
            }
        }
        _ => json_reply(400, json!({"error_summary": format!("不认识 {path}")})),
    };
    st.1.notify_all();
    r
}

fn list_page(a: &Account, off: usize, page: usize) -> Reply {
    let all: Vec<(&String, &File)> = a.files.iter().collect();
    let end = (off + page).min(all.len());
    let entries: Vec<Value> = all[off..end]
        .iter()
        .map(|(p, f)| json!({".tag": "file", "path_lower": p, "path_display": p, "rev": f.rev, "size": f.data.len(), "name": p.rsplit('/').next()}))
        .collect();
    json_reply(200, json!({"entries": entries, "cursor": format!("{}|{}|{}", a.id, a.seq, end), "has_more": end < all.len()}))
}

fn authorize(st: &Arc<(Mutex<State>, Condvar)>, q: &str) -> Reply {
    let q = query(q);
    let bad = |m: &str| Reply { status: 400, body: m.as_bytes().to_vec(), headers: vec![] };
    if q.get("client_id").map(String::as_str) != Some(APP_KEY) {
        return bad("client_id 不对");
    }
    if q.contains_key("redirect_uri") {
        return bad("本程序不应该带 redirect_uri");
    }
    if q.get("response_type").map(String::as_str) != Some("code")
        || q.get("code_challenge_method").map(String::as_str) != Some("S256")
        || q.get("token_access_type").map(String::as_str) != Some("offline")
    {
        return bad("参数不对");
    }
    let Some(challenge) = q.get("code_challenge").cloned() else { return bad("没有 code_challenge") };
    let mut s = st.0.lock().unwrap();
    let code = format!("code-{:06}-{}", s.next, &challenge[..8.min(challenge.len())]);
    s.next += 1;
    let account = s.login.clone();
    s.codes.insert(code.clone(), Code { challenge, account, issued: Instant::now(), used: false });
    let html = format!("<html><body><p>请把下面的授权码复制回应用:</p><code id=\"code\">{code}</code></body></html>");
    Reply { status: 200, body: html.into_bytes(), headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())] }
}

fn token(st: &Arc<(Mutex<State>, Condvar)>, body: &str) -> Reply {
    let f = query(body);
    if f.get("client_id").map(String::as_str) != Some(APP_KEY) {
        return oauth_err("invalid_client");
    }
    if f.contains_key("redirect_uri") || f.contains_key("client_secret") {
        return oauth_err("invalid_request");
    }
    let mut s = st.0.lock().unwrap();
    let ttl = s.access_ttl;
    let n = s.next;
    s.next += 1;
    match f.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let (Some(code), Some(verifier)) = (f.get("code"), f.get("code_verifier")) else { return oauth_err("invalid_request") };
            let code_ttl = s.code_ttl;
            let Some(c) = s.codes.get_mut(code) else { return oauth_err("invalid_grant") };
            if c.used || c.issued.elapsed() > code_ttl || b64url(&Sha256::digest(verifier.as_bytes())) != c.challenge {
                return oauth_err("invalid_grant");
            }
            c.used = true;
            let account = c.account.clone();
            let (rt, at) = (format!("rt-{n}"), format!("at-{n}"));
            s.refresh.insert(rt.clone(), account.clone());
            s.access.insert(at.clone(), (account.clone(), rt.clone(), Instant::now() + ttl));
            json_reply(
                200,
                json!({"access_token": at, "token_type": "bearer", "expires_in": ttl.as_secs(), "refresh_token": rt, "account_id": account, "uid": "1"}),
            )
        }
        Some("refresh_token") => {
            let Some(rt) = f.get("refresh_token") else { return oauth_err("invalid_request") };
            let Some(account) = s.refresh.get(rt).cloned() else { return oauth_err("invalid_grant") };
            let at = format!("at-{n}");
            s.access.insert(at.clone(), (account, rt.clone(), Instant::now() + ttl));
            json_reply(200, json!({"access_token": at, "token_type": "bearer", "expires_in": ttl.as_secs()}))
        }
        _ => oauth_err("unsupported_grant_type"),
    }
}

fn longpoll(st: &Arc<(Mutex<State>, Condvar)>, body: &[u8]) -> Reply {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let cursor = v.get("cursor").and_then(|c| c.as_str()).unwrap_or("").to_string();
    let timeout = v.get("timeout").and_then(|t| t.as_u64()).unwrap_or(30);
    let parts: Vec<&str> = cursor.split('|').collect();
    let (Some(acct), Some(seq)) = (parts.first().map(|s| s.to_string()), parts.get(1).and_then(|v| v.parse::<u64>().ok())) else {
        return err409("reset/");
    };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut s = st.0.lock().unwrap();
    loop {
        match s.accounts.get(&acct) {
            Some(a) if a.seq != seq => return json_reply(200, json!({"changes": true})),
            None => return err409("reset/"),
            _ => {}
        }
        let now = Instant::now();
        if now >= deadline {
            return json_reply(200, json!({"changes": false}));
        }
        s = st.1.wait_timeout(s, deadline - now).unwrap().0;
    }
}
