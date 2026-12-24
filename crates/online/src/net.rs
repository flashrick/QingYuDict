//! 网络层:各家的地址、共用的客户端、"测试中禁止联网"、请求记录(第 7 阶段 D1、D10)。

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::{Error, OnlineOptions, TIMEOUT, network_error};

/// 各家的根地址。请求的完整地址是"根地址 + 各家自己的路径"。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub bing: String,
    pub azure: String,
    pub google: String,
    pub youdao: String,
    pub deepl: String,
    /// DeepL 免费档(密钥以 `:fx` 结尾)
    pub deepl_free: String,
    /// AI 改句(`ai` 模块):OpenAI、Anthropic、DeepSeek、Gemini(OpenAI 兼容接口)
    pub openai: String,
    pub anthropic: String,
    pub deepseek: String,
    pub gemini: String,
    /// 在线语音(`tts` 模块):Google Cloud 语音。Azure 语音的地址由区域决定,不在这里
    pub google_tts: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            bing: "https://www.bing.com".into(),
            azure: "https://api.cognitive.microsofttranslator.com".into(),
            google: "https://translation.googleapis.com".into(),
            youdao: "https://openapi.youdao.com".into(),
            deepl: "https://api.deepl.com".into(),
            deepl_free: "https://api-free.deepl.com".into(),
            openai: "https://api.openai.com/v1".into(),
            anthropic: "https://api.anthropic.com/v1".into(),
            deepseek: "https://api.deepseek.com".into(),
            gemini: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            google_tts: "https://texttospeech.googleapis.com".into(),
        }
    }
}

impl Endpoints {
    /// 全部指向同一个本机服务,按路径前缀分给各家:`<base>/bing`、`<base>/azure`……
    pub fn local(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            bing: format!("{base}/bing"),
            azure: format!("{base}/azure"),
            google: format!("{base}/google"),
            youdao: format!("{base}/youdao"),
            deepl: format!("{base}/deepl"),
            deepl_free: format!("{base}/deepl-free"),
            openai: format!("{base}/openai"),
            anthropic: format!("{base}/anthropic"),
            deepseek: format!("{base}/deepseek"),
            gemini: format!("{base}/gemini"),
            google_tts: format!("{base}/google-tts"),
        }
    }

    /// 按名字取一家的根地址。
    pub fn get(&self, service: &str) -> Option<&str> {
        Some(match service {
            "bing" => &self.bing,
            "azure" => &self.azure,
            "google" => &self.google,
            "youdao" => &self.youdao,
            "deepl" => &self.deepl,
            "deepl_free" => &self.deepl_free,
            "openai" => &self.openai,
            "anthropic" => &self.anthropic,
            "deepseek" => &self.deepseek,
            "gemini" => &self.gemini,
            "google_tts" => &self.google_tts,
            _ => return None,
        })
    }

    /// 按名字改一家的根地址;名字不认识时返回 `false`。
    pub fn set(&mut self, service: &str, url: &str) -> bool {
        let slot = match service {
            "bing" => &mut self.bing,
            "azure" => &mut self.azure,
            "google" => &mut self.google,
            "youdao" => &mut self.youdao,
            "deepl" => &mut self.deepl,
            "deepl_free" => &mut self.deepl_free,
            "openai" => &mut self.openai,
            "anthropic" => &mut self.anthropic,
            "deepseek" => &mut self.deepseek,
            "gemini" => &mut self.gemini,
            "google_tts" => &mut self.google_tts,
            _ => return false,
        };
        *slot = url.trim_end_matches('/').to_string();
        true
    }

    pub const NAMES: [&'static str; 11] =
        ["bing", "azure", "google", "youdao", "deepl", "deepl_free", "openai", "anthropic", "deepseek", "gemini", "google_tts"];
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

/// 检查调试接口给的替换地址:只在测试模式下可用,只能是本机的 `http` 地址,不带用户名密码。
pub fn validate_override(url: &str, test_mode: bool) -> Result<(), String> {
    if !test_mode {
        return Err("只有测试模式下可以替换在线服务的地址".into());
    }
    let u = reqwest::Url::parse(url).map_err(|e| format!("地址不合法: {e}"))?;
    if u.scheme() != "http" {
        return Err("只能是 http 地址".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("地址里不能带用户名或密码".into());
    }
    match u.host_str() {
        Some(h) if is_loopback(h) => Ok(()),
        _ => Err("只能是本机地址(127.0.0.1、localhost、[::1])".into()),
    }
}

/// 请求记录里的一条。不含请求头和正文(里面可能有密钥)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    pub seq: u64,
    /// 从网络层创建起算的毫秒数
    pub at_ms: u64,
    /// `bing`、`azure`……
    pub service: String,
    pub method: String,
    pub host: String,
    pub path: String,
    /// 查的词(只有在线词典有;翻译的原文不记)
    pub word: Option<String>,
    pub status: Option<u16>,
    /// 从发起到结束的毫秒数;还没结束时为 `None`
    pub ms: Option<u64>,
    /// `pending`、`entry`、`none`、`ok`、`blocked` 或错误类别
    pub outcome: String,
    /// 发起请求的窗口(`main`、`popup:<编号>`、`settings`)
    pub window: String,
}

const LOG_MAX: usize = 500;

#[derive(Debug)]
pub(crate) struct RequestLog {
    started: Instant,
    next: AtomicU64,
    inflight: AtomicUsize,
    records: Mutex<VecDeque<(Instant, RequestRecord)>>,
}

impl Default for RequestLog {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            next: AtomicU64::new(1),
            inflight: AtomicUsize::new(0),
            records: Mutex::default(),
        }
    }
}

impl RequestLog {
    pub(crate) fn begin(&self, service: &str, word: Option<&str>, window: &str) -> u64 {
        let seq = self.next.fetch_add(1, Ordering::Relaxed);
        self.inflight.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let rec = RequestRecord {
            seq,
            at_ms: now.duration_since(self.started).as_millis() as u64,
            service: service.to_string(),
            method: String::new(),
            host: String::new(),
            path: String::new(),
            word: word.map(str::to_string),
            status: None,
            ms: None,
            outcome: "pending".into(),
            window: window.to_string(),
        };
        let mut r = self.records.lock().unwrap();
        if r.len() >= LOG_MAX {
            r.pop_front();
        }
        r.push_back((now, rec));
        seq
    }

    fn update(&self, seq: u64, f: impl FnOnce(&mut RequestRecord)) {
        if let Some((_, rec)) = self.records.lock().unwrap().iter_mut().rev().find(|(_, r)| r.seq == seq) {
            f(rec);
        }
    }

    pub(crate) fn finish(&self, seq: u64, outcome: &str) {
        self.inflight.fetch_sub(1, Ordering::Relaxed);
        let mut r = self.records.lock().unwrap();
        if let Some((at, rec)) = r.iter_mut().rev().find(|(_, r)| r.seq == seq) {
            rec.ms = Some(at.elapsed().as_millis() as u64);
            rec.outcome = outcome.to_string();
        }
    }

    pub(crate) fn since(&self, since: u64) -> Vec<RequestRecord> {
        self.records.lock().unwrap().iter().filter(|(_, r)| r.seq > since).map(|(_, r)| r.clone()).collect()
    }

    pub(crate) fn inflight(&self) -> usize {
        self.inflight.load(Ordering::Relaxed)
    }

    pub(crate) fn count(&self) -> u64 {
        self.next.load(Ordering::Relaxed) - 1
    }
}

/// 发请求用的东西:客户端、各家的地址、是否禁止联网,以及这次请求在记录里的序号。
#[derive(Debug, Clone)]
pub struct Net {
    client: reqwest::Client,
    endpoints: Endpoints,
    block_external: bool,
    /// 调试接口指定的总超时(测试模式);`None` 为默认
    timeout: Option<Duration>,
    log: std::sync::Arc<RequestLog>,
    call: u64,
}

impl Net {
    pub(crate) fn new(options: &OnlineOptions, log: std::sync::Arc<RequestLog>) -> Result<Self, Error> {
        let timeout = options.timeout.unwrap_or(TIMEOUT);
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(5)))
            // 通用的客户端标识,不带任何用户信息
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) dictionary-client");
        if options.endpoints.is_some() {
            // 本机的假服务器不经过系统代理
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|e| Error::Network(e.to_string()))?;
        Ok(Self {
            client,
            endpoints: options.endpoints.clone().unwrap_or_default(),
            block_external: options.block_external,
            timeout: options.timeout,
            log,
            call: 0,
        })
    }

    pub(crate) fn for_call(&self, call: u64) -> Self {
        Self { call, ..self.clone() }
    }

    /// 单个请求的超时:调试接口指定了总超时时用它,否则用 `default`(大模型比翻译慢,AI 改句要放宽)
    pub fn request_timeout(&self, default: Duration) -> Duration {
        self.timeout.unwrap_or(default)
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// 某一家的完整地址:根地址 + `path`。
    pub fn url(&self, service: &str, path: &str) -> String {
        format!("{}{path}", self.endpoints.get(service).unwrap_or_default())
    }

    /// 发出请求,读回状态码和正文。禁止联网时不发往本机以外的主机。
    pub async fn send(&self, builder: reqwest::RequestBuilder) -> Result<(u16, String), Error> {
        let (status, response) = self.execute(builder).await?;
        Ok((status, response.text().await.map_err(network_error)?))
    }

    /// 同 [`Net::send`],正文是二进制(音频)
    pub async fn send_bytes(&self, builder: reqwest::RequestBuilder) -> Result<(u16, Vec<u8>), Error> {
        let (status, response) = self.execute(builder).await?;
        Ok((status, response.bytes().await.map_err(network_error)?.to_vec()))
    }

    async fn execute(&self, builder: reqwest::RequestBuilder) -> Result<(u16, reqwest::Response), Error> {
        let request = builder.build().map_err(network_error)?;
        let url = request.url();
        let host = url.host_str().unwrap_or_default().to_string();
        let (method, path) = (request.method().to_string(), url.path().to_string());
        let blocked = self.block_external && !is_loopback(&host);
        self.log.update(self.call, |r| {
            r.method = method;
            r.host = host;
            r.path = path;
        });
        if blocked {
            return Err(Error::Blocked);
        }
        let response = self.client.execute(request).await.map_err(network_error)?;
        let status = response.status().as_u16();
        self.log.update(self.call, |r| r.status = Some(status));
        Ok((status, response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides() {
        for ok in ["http://127.0.0.1:8080", "http://localhost:1/bing", "http://[::1]:9000"] {
            assert_eq!(validate_override(ok, true), Ok(()), "{ok}");
            assert!(validate_override(ok, false).is_err(), "{ok} 非测试模式");
        }
        for bad in [
            "https://127.0.0.1:8080",
            "http://example.com:80",
            "http://10.0.0.1:80",
            "file:///C:/x",
            "http://u:p@127.0.0.1:80",
            "http://u@localhost:80",
            "127.0.0.1:80",
        ] {
            assert!(validate_override(bad, true).is_err(), "{bad}");
        }
    }

    #[test]
    fn stage14_a12_ai_endpoints() {
        assert_eq!(Endpoints::NAMES.len(), 11);
        let mut e = Endpoints::local("http://127.0.0.1:5");
        for (n, path) in [("openai", "/openai"), ("anthropic", "/anthropic"), ("deepseek", "/deepseek"), ("gemini", "/gemini")] {
            assert_eq!(e.get(n), Some(format!("http://127.0.0.1:5{path}").as_str()));
            assert!(e.set(n, "http://localhost:9/x/"));
            assert_eq!(e.get(n), Some("http://localhost:9/x"));
        }
        let d = Endpoints::default();
        assert_eq!(d.openai, "https://api.openai.com/v1");
        assert_eq!(d.anthropic, "https://api.anthropic.com/v1");
    }

    #[test]
    fn endpoints() {
        let d = Endpoints::default();
        assert_eq!(d.bing, "https://www.bing.com");
        let mut e = Endpoints::local("http://127.0.0.1:5/");
        assert_eq!(e.deepl_free, "http://127.0.0.1:5/deepl-free");
        assert!(e.set("google", "http://localhost:7/g/"));
        assert_eq!(e.get("google"), Some("http://localhost:7/g"));
        assert!(!e.set("cambridge", "x"));
        for n in Endpoints::NAMES {
            assert!(d.get(n).unwrap().starts_with("https://"));
        }
    }

    #[test]
    fn log_keeps_last_500() {
        let log = RequestLog::default();
        for i in 0..510 {
            let s = log.begin("bing", Some(&format!("w{i}")), "main");
            log.finish(s, "entry");
        }
        let all = log.since(0);
        assert_eq!(all.len(), 500);
        assert_eq!(all[0].seq, 11);
        assert_eq!(log.inflight(), 0);
        assert_eq!(log.count(), 510);
        assert_eq!(log.since(505).len(), 5);
    }
}
