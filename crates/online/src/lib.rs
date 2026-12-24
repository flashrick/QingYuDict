//! 在线词典:统一接口、各家实现、结果的结构化类型。
//!
//! - 每一家是一个独立的实现([`OnlineDict`]),彼此不共享解析代码;
//!   新增一家只需新增一个实现并在 [`registry`] 里登记。
//! - 所有实现共用一个网络客户端(连接复用)、统一的超时和错误类型。
//! - 网络请求跑在本 crate 自己的 tokio 运行时上(独立线程),
//!   界面层通过通道拿结果,不需要自己是 tokio 环境。
//! - 同一个词的结果在内存里缓存一段时间,前进后退时不重复请求。
//! - 各家的地址集中在 [`Endpoints`] 里。测试时可以换成本机的假服务器,并用
//!   `block_external` 禁止发往其他主机(第 7 阶段 D1)。
//! - 每个发出的请求都记在请求记录里(不含请求头和正文),供调试接口查看。
//!
//! 翻译引擎(Azure、Google、有道智云、DeepL)在 [`translate`] 里,用另一个接口。

pub mod ai;
pub mod article;
mod bing;
pub mod bing_rules;
mod net;
pub mod markdown;
pub mod translate;
pub mod tts;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub use net::{Endpoints, Net, RequestRecord, validate_override};

/// 一条在线词典的词条。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub headword: String,
    pub prons: Vec<Pron>,
    pub senses: Vec<Sense>,
    /// 变形,如 过去分词 → gone
    pub forms: Vec<Form>,
    pub examples: Vec<Example>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pron {
    /// "美"、"英"
    pub label: String,
    /// 音标,不含方括号;网页只给了发音没给音标时为空
    pub ipa: String,
    /// 发音文件的地址
    pub audio: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sense {
    /// 词性,如 `v.`、`int.`、`网络`
    pub pos: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub label: String,
    pub word: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub en: String,
    pub zh: String,
}

/// 统一的错误类型。界面按类型给出不同提示。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("还没有填写密钥")]
    NotConfigured,
    #[error("密钥无效")]
    InvalidKey,
    #[error("额度已用完")]
    QuotaExceeded,
    /// 网络失败;内容是原因("请求超时""连接不上服务器""服务器返回 503"……)
    #[error("网络请求失败: {0}")]
    Network(String),
    #[error("结果解析失败: {0}")]
    Parse(String),
    /// 测试中禁止联网(`block_external`),请求没有发出
    #[error("测试中禁止联网")]
    Blocked,
    /// Markdown 的段落太多,超过 [`MAX_BATCHES`] 批(第 13 阶段 D12)
    #[error("段落太多")]
    TooManySegments,
    /// 服务器拒绝了这个请求(模型名不对、参数不对等);内容是服务器给的说明
    #[error("服务器拒绝了请求: {0}")]
    Rejected(String),
    /// 回复达到长度上限,被截断了(AI 改句)
    #[error("回复不完整")]
    Incomplete,
    /// 回复达到长度上限,而且大部分用在了模型的"思考"(推理)上,正文没写完
    #[error("回复长度被思考过程用完了")]
    Thinking,
}

impl Error {
    /// 错误类别,用在请求记录和调试接口的状态里。
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotConfigured => "not_configured",
            Error::InvalidKey => "invalid_key",
            Error::QuotaExceeded => "quota",
            Error::Network(_) => "network",
            Error::Parse(_) => "parse",
            Error::Blocked => "blocked",
            Error::TooManySegments => "too_many_segments",
            Error::Rejected(_) => "rejected",
            Error::Incomplete => "incomplete",
            Error::Thinking => "thinking",
        }
    }

    /// 一时的失败:值得"重试",结果不缓存、取词框也不记下。
    pub fn is_transient(&self) -> bool {
        matches!(self, Error::Network(_))
    }
}

pub type LookupResult = Result<Option<Entry>, Error>;
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 一家在线词典。输入一个词或词组,输出结构化的词条;`Ok(None)` 表示没有这个词。
pub trait OnlineDict: Send + Sync {
    /// 稳定的标识,用在设置文件和地址里
    fn id(&self) -> &'static str;
    /// 显示名称
    fn name(&self) -> &'static str;
    /// 设置页里的一句说明
    fn note(&self) -> &'static str;
    fn needs_key(&self) -> bool;
    fn lookup<'a>(&'a self, net: &'a Net, word: &'a str) -> BoxFuture<'a, LookupResult>;
}

/// 预设的在线词典。顺序固定,下标可以当作稳定的编号使用。
pub fn registry() -> Vec<Arc<dyn OnlineDict>> {
    vec![Arc::new(bing::Bing)]
}

/// 默认的总超时。连接超时 5 秒(总超时更短时取总超时)。
pub const TIMEOUT: Duration = Duration::from_secs(8);
const CACHE_TTL: Duration = Duration::from_secs(600);
const CACHE_MAX: usize = 500;

/// 可以在运行中更换的网络设置(调试接口的 `options.online`,只在测试模式下用)。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlineOptions {
    /// 替换后的地址;`None` 为真实地址
    pub endpoints: Option<Endpoints>,
    pub block_external: bool,
    /// 总超时;`None` 为默认的 8 秒
    pub timeout: Option<Duration>,
}

/// 结果缓存:(第几家, 小写的词) → (存入时间, 结果)。只存"有词条"和"没有这个词"。
type Cache = HashMap<(usize, String), (Instant, Option<Entry>)>;

/// 在线查询的入口:持有运行时、网络客户端、各家实现、结果缓存和请求记录。
pub struct Online {
    runtime: tokio::runtime::Runtime,
    net: RwLock<Arc<Net>>,
    options: RwLock<OnlineOptions>,
    log: Arc<net::RequestLog>,
    dicts: Vec<Arc<dyn OnlineDict>>,
    translators: Vec<Arc<dyn translate::Translator>>,
    cache: Arc<Mutex<Cache>>,
    cache_ttl: Duration,
}

impl Online {
    pub fn new() -> Result<Self, Error> {
        Self::with_options(OnlineOptions::default(), CACHE_TTL)
    }

    /// 给测试用:地址换成 `endpoints`,禁止发往其他主机。
    pub fn for_test(endpoints: Endpoints) -> Result<Self, Error> {
        Self::for_test_with(endpoints, None, CACHE_TTL)
    }

    /// 同 [`Online::for_test`],可以指定超时和缓存时长。
    pub fn for_test_with(endpoints: Endpoints, timeout: Option<Duration>, cache_ttl: Duration) -> Result<Self, Error> {
        let options = OnlineOptions { endpoints: Some(endpoints), block_external: true, timeout };
        Self::with_options(options, cache_ttl)
    }

    fn with_options(options: OnlineOptions, cache_ttl: Duration) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("qy-online")
            .enable_all()
            .build()
            .map_err(|e| Error::Network(format!("启动网络线程失败: {e}")))?;
        let log = Arc::new(net::RequestLog::default());
        let net = Net::new(&options, log.clone())?;
        Ok(Self {
            runtime,
            net: RwLock::new(Arc::new(net)),
            options: RwLock::new(options),
            log,
            dicts: registry(),
            translators: translate::registry(),
            cache: Arc::default(),
            cache_ttl,
        })
    }

    /// 换一套网络设置:重建客户端并清空缓存。
    pub fn set_options(&self, options: OnlineOptions) -> Result<(), Error> {
        let net = Net::new(&options, self.log.clone())?;
        *self.net.write().unwrap() = Arc::new(net);
        *self.options.write().unwrap() = options;
        self.cache.lock().unwrap().clear();
        Ok(())
    }

    pub fn options(&self) -> OnlineOptions {
        self.options.read().unwrap().clone()
    }

    fn net(&self) -> Arc<Net> {
        self.net.read().unwrap().clone()
    }

    pub fn dicts(&self) -> &[Arc<dyn OnlineDict>] {
        &self.dicts
    }

    pub fn translators(&self) -> &[Arc<dyn translate::Translator>] {
        &self.translators
    }

    /// 请求记录里序号大于 `since` 的各条(只保留最近 500 条)。
    pub fn requests_since(&self, since: u64) -> Vec<RequestRecord> {
        self.log.since(since)
    }

    /// 发出去还没有回来的请求个数。
    pub fn inflight(&self) -> usize {
        self.log.inflight()
    }

    /// 一共发起过多少个请求(含被禁止的)。
    pub fn request_count(&self) -> u64 {
        self.log.count()
    }

    pub fn cache_entries(&self) -> usize {
        self.cache.lock().unwrap().len()
    }

    /// 在网络线程上用第 `index` 个翻译引擎翻译,结果通过返回的通道送回(只送一次)。
    /// 目标语言按原文自动判断。译文不缓存在这里(取词框自己记着本框翻过的内容)。
    /// `origin` 是发起请求的窗口,只用于请求记录。
    pub fn translate(
        &self,
        index: usize,
        creds: translate::Credentials,
        text: &str,
        origin: &str,
    ) -> async_channel::Receiver<translate::TranslateResult> {
        self.translate_dir(index, creds, text, origin, None)
    }

    /// 同 [`Self::translate`],但可以指定方向(主窗口翻译页,第 12 阶段 D8);`None` 时自动判断。
    pub fn translate_dir(
        &self,
        index: usize,
        creds: translate::Credentials,
        text: &str,
        origin: &str,
        dir: Option<translate::Direction>,
    ) -> async_channel::Receiver<translate::TranslateResult> {
        let (tx, rx) = async_channel::bounded(1);
        let Some(engine) = self.translators.get(index).cloned() else {
            let _ = tx.try_send(Err(Error::Parse("没有这个翻译引擎".into())));
            return rx;
        };
        let call = self.log.begin(engine.id(), None, origin);
        let net = self.net().for_call(call);
        let (log, text) = (self.log.clone(), text.trim().to_string());
        self.runtime.spawn(async move {
            let dir = dir.unwrap_or_else(|| translate::Direction::auto(&text));
            let result = engine.translate(&net, &creds, &text, dir).await;
            log.finish(call, result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()));
            let _ = tx.send(result).await;
        });
        rx
    }

    /// 按 Markdown 翻译(第 13 阶段技术要点 3):在网络线程上分段、分批、一批接一批地发、
    /// 解码、退路、组装。通道里先是若干个进度,最后一个是结果。
    /// `dir` 为 `None` 时按正文([`markdown::prose`])自动判断。
    pub fn translate_markdown(
        &self,
        index: usize,
        creds: translate::Credentials,
        text: &str,
        origin: &str,
        dir: Option<translate::Direction>,
    ) -> async_channel::Receiver<MdEvent> {
        let (tx, rx) = async_channel::unbounded();
        let Some(engine) = self.translators.get(index).cloned() else {
            let _ = tx.try_send(MdEvent::Done(Err(Error::Parse("没有这个翻译引擎".into()))));
            return rx;
        };
        let call = self.log.begin(engine.id(), None, origin);
        let net = self.net().for_call(call);
        let (log, text) = (self.log.clone(), text.trim().to_string());
        self.runtime.spawn(async move {
            let dir = dir.unwrap_or_else(|| translate::Direction::auto(&markdown::prose(&text)));
            let progress = |done, total| {
                let _ = tx.try_send(MdEvent::Progress { done, total });
            };
            let result = md_translate(engine.as_ref(), &net, &creds, &text, dir, progress).await;
            log.finish(call, result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()));
            let _ = tx.send(MdEvent::Done(result)).await;
        });
        rx
    }

    /// AI 改句(`ai` 模块):在网络线程上请求一次,结果通过返回的通道送回(只送一次)。
    /// `origin` 是发起请求的窗口,只用于请求记录。
    pub fn ai_correct(
        &self,
        config: ai::AiConfig,
        text: &str,
        style: ai::Style,
        origin: &str,
    ) -> async_channel::Receiver<ai::CorrectResult> {
        let (tx, rx) = async_channel::bounded(1);
        let call = self
            .log
            .begin(&format!("ai/{}", config.provider), None, origin);
        let net = self.net().for_call(call);
        let (log, text) = (self.log.clone(), text.trim().to_string());
        self.runtime.spawn(async move {
            let result = ai::correct(&net, &config, &text, style).await;
            log.finish(
                call,
                result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()),
            );
            let _ = tx.send(result).await;
        });
        rx
    }

    /// AI 改句并讲解(弹框 `Quick`、分析页 `Full`),一次请求。请求记录名:弹框 `ai/<服务>`,
    /// 分析页 `ai/<服务>/analyze`。
    pub fn ai_lesson(
        &self,
        config: ai::AiConfig,
        text: &str,
        style: ai::Style,
        depth: ai::Depth,
        origin: &str,
    ) -> async_channel::Receiver<ai::LessonResult> {
        let (tx, rx) = async_channel::bounded(1);
        let name = match depth {
            ai::Depth::Quick => format!("ai/{}", config.provider),
            ai::Depth::Full => format!("ai/{}/analyze", config.provider),
        };
        let call = self.log.begin(&name, None, origin);
        let net = self.net().for_call(call);
        let (log, text) = (self.log.clone(), text.trim().to_string());
        self.runtime.spawn(async move {
            let result = ai::lesson(&net, &config, &text, style, depth).await;
            log.finish(
                call,
                result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()),
            );
            let _ = tx.send(result).await;
        });
        rx
    }

    /// 阅读页(第 16 阶段):写一篇文章(`hard` 为空)或把 `hard` 里的词换简单(`base` 是原来的文章)。
    /// 请求记录名 `ai/<服务>/article`、`ai/<服务>/simplify`。
    pub fn ai_article(
        &self,
        config: ai::AiConfig,
        req: article::Request,
        base: Option<(article::Article, Vec<String>)>,
        origin: &str,
    ) -> async_channel::Receiver<article::ArticleResult> {
        let (tx, rx) = async_channel::bounded(1);
        let what = if base.is_some() { "simplify" } else { "article" };
        let call = self.log.begin(&format!("ai/{}/{what}", config.provider), None, origin);
        let net = self.net().for_call(call);
        let log = self.log.clone();
        self.runtime.spawn(async move {
            let result = match &base {
                None => article::write(&net, &config, &req).await,
                Some((a, hard)) => article::simplify(&net, &config, &req, a, hard).await,
            };
            log.finish(call, result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()));
            let _ = tx.send(result).await;
        });
        rx
    }

    /// 在线语音(`tts` 模块):合成一段,送回音频文件的内容(只送一次)。请求记录名 `tts/<服务>`。
    pub fn tts(&self, config: tts::TtsConfig, text: &str, origin: &str) -> async_channel::Receiver<tts::TtsResult> {
        let (tx, rx) = async_channel::bounded(1);
        let call = self.log.begin(&format!("tts/{}", config.provider), None, origin);
        let net = self.net().for_call(call);
        let (log, text) = (self.log.clone(), text.trim().to_string());
        self.runtime.spawn(async move {
            let result = tts::synthesize(&net, &config, &text).await;
            log.finish(call, result.as_ref().map(|_| "ok").unwrap_or_else(|e| e.kind()));
            let _ = tx.send(result).await;
        });
        rx
    }

    /// 按标识找到某一家的编号。
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.dicts.iter().position(|d| d.id() == id)
    }

    /// 在网络线程上查询第 `index` 家,结果通过返回的通道送回(只送一次)。
    /// 可以在任何执行器上等待这个通道。`origin` 是发起请求的窗口,只用于请求记录。
    pub fn lookup(&self, index: usize, word: &str, origin: &str) -> async_channel::Receiver<LookupResult> {
        let (tx, rx) = async_channel::bounded(1);
        let word = word.trim().to_string();
        let key = (index, word.to_lowercase());
        if let Some((at, cached)) = self.cache.lock().unwrap().get(&key)
            && at.elapsed() < self.cache_ttl
        {
            let _ = tx.try_send(Ok(cached.clone()));
            return rx;
        }
        let Some(dict) = self.dicts.get(index).cloned() else {
            let _ = tx.try_send(Err(Error::Parse("没有这个在线词典".into())));
            return rx;
        };
        let call = self.log.begin(dict.id(), Some(&word), origin);
        let net = self.net().for_call(call);
        let (log, cache, ttl) = (self.log.clone(), self.cache.clone(), self.cache_ttl);
        self.runtime.spawn(async move {
            let result = dict.lookup(&net, &word).await;
            let outcome = match &result {
                Ok(Some(_)) => "entry",
                Ok(None) => "none",
                Err(e) => e.kind(),
            };
            log.finish(call, outcome);
            // 只缓存"有词条"和"没有这个词";出错一律不缓存,下次再试
            if let Ok(found) = &result {
                cache_put(&mut cache.lock().unwrap(), key, found.clone(), ttl);
            }
            let _ = tx.send(result).await;
        });
        rx
    }
}

fn cache_put(c: &mut Cache, key: (usize, String), value: Option<Entry>, ttl: Duration) {
    if c.len() >= CACHE_MAX && !c.contains_key(&key) {
        // 先清过期的;还是满的就清掉较早存入的一半
        c.retain(|_, (at, _)| at.elapsed() < ttl);
        if c.len() >= CACHE_MAX {
            let mut ages: Vec<Instant> = c.values().map(|(at, _)| *at).collect();
            ages.sort();
            let cut = ages[ages.len() / 2];
            c.retain(|_, (at, _)| *at > cut);
        }
    }
    c.insert(key, (Instant::now(), value));
}

pub(crate) fn network_error(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Network("请求超时".into())
    } else if e.is_connect() {
        Error::Network("连接不上服务器".into())
    } else {
        Error::Network(e.without_url().to_string())
    }
}

/// 非 2xx 的状态码对应的网络错误。429 单独说明。
pub(crate) fn status_error(status: u16) -> Error {
    if status == 429 {
        Error::Network("请求太频繁,稍后再试".into())
    } else {
        Error::Network(format!("服务器返回 {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(w: &str) -> Option<Entry> {
        Some(Entry { headword: w.into(), prons: vec![], senses: vec![], forms: vec![], examples: vec![] })
    }

    #[test]
    fn cache_when_full() {
        let ttl = Duration::from_millis(50);
        let mut c = Cache::new();
        for i in 0..CACHE_MAX - 10 {
            cache_put(&mut c, (0, format!("old{i}")), entry("x"), ttl);
        }
        std::thread::sleep(Duration::from_millis(80));
        for i in 0..10 {
            cache_put(&mut c, (0, format!("new{i}")), None, ttl);
        }
        assert_eq!(c.len(), CACHE_MAX);
        // 满了:先清过期的,新的都还在
        cache_put(&mut c, (0, "one-more".into()), entry("y"), ttl);
        assert_eq!(c.len(), 11);
        assert!(c.contains_key(&(0, "new9".into())));
        // 都没过期时清掉较早的一半,不会全清
        let mut c = Cache::new();
        for i in 0..CACHE_MAX {
            cache_put(&mut c, (0, format!("w{i}")), None, Duration::from_secs(60));
        }
        cache_put(&mut c, (0, "last".into()), None, Duration::from_secs(60));
        assert!(c.len() > 1 && c.len() <= CACHE_MAX / 2 + 1, "{}", c.len());
        assert!(c.contains_key(&(0, "last".into())));
    }

    #[test]
    fn error_kinds() {
        assert!(Error::Network("x".into()).is_transient());
        assert!(!Error::InvalidKey.is_transient());
        assert!(!Error::Blocked.is_transient());
        assert_eq!(Error::Blocked.kind(), "blocked");
        assert_eq!(Error::QuotaExceeded.kind(), "quota");
        assert_eq!(status_error(429), Error::Network("请求太频繁,稍后再试".into()));
        assert_eq!(status_error(503), Error::Network("服务器返回 503".into()));
    }
}

// ================================================================ Markdown 翻译(第 13 阶段)

/// 一次 Markdown 翻译最多发几批(D12)
pub const MAX_BATCHES: usize = 10;

/// Markdown 翻译的进度和结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdEvent {
    /// 已回来的批数 / 总批数(第二级退路的批数在需要时加进总数)
    Progress { done: usize, total: usize },
    Done(Result<MdTranslated, Error>),
}

/// Markdown 翻译的结果和分段统计
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MdTranslated {
    /// 组装好的 Markdown
    pub markdown: String,
    /// 发给引擎的段数
    pub segments: usize,
    /// 请求数(批数,含第二级)
    pub requests: usize,
    /// 第一级的批数
    pub batches: usize,
    /// 走了第二级(拆开翻译)的段数
    pub split: usize,
    /// 有小段保留了原文的段数
    pub kept: usize,
}

/// 分段、分批、退路、组装(技术要点 3.3 ~ 3.6)
pub async fn md_translate(
    engine: &dyn translate::Translator,
    net: &Net,
    creds: &translate::Credentials,
    text: &str,
    dir: translate::Direction,
    progress: impl Fn(usize, usize),
) -> Result<MdTranslated, Error> {
    use markdown::{Markup, Out};
    let plan = markdown::plan(text);
    let markup = engine.markup();
    let limits = engine.limits();
    let to_zh = dir.target == translate::Target::Chinese;
    let encoded: Vec<Option<String>> = plan.segments.iter().map(|s| markdown::encode(s, markup)).collect();
    let first: Vec<usize> = (0..plan.segments.len()).filter(|&i| encoded[i].is_some()).collect();
    let lens: Vec<usize> = first.iter().map(|&i| encoded[i].as_deref().unwrap_or("").chars().count()).collect();
    let bs = translate::batches(&lens, limits);
    if bs.len() > MAX_BATCHES {
        return Err(Error::TooManySegments);
    }
    let mut total = bs.len();
    let mut done = 0;
    let mut requests = 0;
    progress(done, total);
    let mut outs: Vec<Option<Vec<Out>>> = vec![None; plan.segments.len()];
    let mut failed: Vec<usize> = (0..plan.segments.len()).filter(|&i| encoded[i].is_none()).collect();
    for b in &bs {
        let idx = &first[b.clone()];
        let texts: Vec<String> = idx.iter().map(|&i| encoded[i].clone().unwrap_or_default()).collect();
        let got = engine.translate_many(net, creds, &texts, dir, markup).await?;
        requests += 1;
        done += 1;
        progress(done, total);
        if got.len() != texts.len() {
            failed.extend(idx);
            continue;
        }
        for (&i, t) in idx.iter().zip(&got) {
            match markdown::decode(&plan.segments[i], t, markup, to_zh) {
                Ok(o) => outs[i] = Some(o),
                Err(_) => failed.push(i),
            }
        }
    }
    failed.sort_unstable();
    // 第二级:拆开、只发纯文字
    let split = failed.len();
    let pieces: Vec<(usize, usize, String)> = failed
        .iter()
        .flat_map(|&i| markdown::pieces(&plan.segments[i]).into_iter().map(move |(k, t)| (i, k, t)))
        .collect();
    let lens2: Vec<usize> = pieces.iter().map(|p| p.2.chars().count()).collect();
    let bs2 = translate::batches(&lens2, limits);
    total += bs2.len();
    let mut translated: Vec<Option<String>> = vec![None; pieces.len()];
    for b in &bs2 {
        let texts: Vec<String> = pieces[b.clone()].iter().map(|p| p.2.clone()).collect();
        let got = engine.translate_many(net, creds, &texts, dir, Markup::Plain).await?;
        requests += 1;
        done += 1;
        progress(done, total);
        // 第三级:条数不对时这一批都保留原文;空的那条保留原文
        if got.len() == texts.len() {
            for (k, t) in b.clone().zip(got) {
                if !t.trim().is_empty() {
                    translated[k] = Some(t);
                }
            }
        }
    }
    let mut kept = 0;
    for &i in &failed {
        let mine: Vec<(usize, Option<String>)> =
            pieces.iter().zip(&translated).filter(|(p, _)| p.0 == i).map(|(p, t)| (p.1, t.clone())).collect();
        if mine.iter().any(|(_, t)| t.is_none()) {
            kept += 1;
        }
        let done_pieces: Vec<(usize, String)> = mine.into_iter().filter_map(|(k, t)| t.map(|t| (k, t))).collect();
        outs[i] = Some(markdown::with_pieces(&plan.segments[i], &done_pieces, to_zh));
    }
    let outs: Vec<Vec<Out>> =
        outs.into_iter().zip(&plan.segments).map(|(o, s)| o.unwrap_or_else(|| markdown::original(s))).collect();
    let markdown = markdown::assemble(&plan, &outs);
    if !markdown::check_protected(&plan, &markdown) {
        return Err(Error::Parse("返回的内容无法识别".into()));
    }
    Ok(MdTranslated { markdown, segments: plan.segments.len(), requests, batches: bs.len(), split, kept })
}
