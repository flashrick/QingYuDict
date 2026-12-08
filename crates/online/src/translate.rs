//! 翻译引擎:统一接口和四家官方接口的实现。全部需要用户自己的密钥。
//!
//! 每一家分成两部分:发请求(需要网络和密钥),以及把"状态码 + 响应正文"
//! 变成译文或错误的纯函数 `parse_*`。后者按各家官方文档里的响应格式写,有单元测试;
//! 发请求的部分没有密钥无法实测,见架构文档 5.2 的说明。

use std::collections::HashMap;

use serde_json::{Value, json};

pub use crate::markdown::Markup;
use crate::{BoxFuture, Error, Net, status_error};

/// 翻译的目标语言。方向按原文自动判断([`detect`]):原文是中文就译成英文,否则译成中文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Chinese,
    English,
}

impl Target {
    /// 另一种语言
    pub fn other(self) -> Self {
        match self {
            Target::Chinese => Target::English,
            Target::English => Target::Chinese,
        }
    }
}

fn is_cjk(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3400}'..='\u{4dbf}').contains(&c)
}

/// 含有一个汉字(选中查词时"不含汉字"的判断用它,不用 [`detect`])
pub fn has_cjk(text: &str) -> bool {
    text.chars().any(is_cjk)
}

/// 语言识别的分数,单位 0.1 分:引号、括号外的一项记 10,里面的记 1(第 12 阶段技术要点 2b)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LangScore {
    pub zh: u32,
    pub en: u32,
}

impl LangScore {
    /// 中文分大于英文分是中文;否则(含相等、都是 0)是英文
    pub fn lang(self) -> Target {
        if self.zh > self.en { Target::Chinese } else { Target::English }
    }
}

/// 原文的语言(第 12 阶段 D8a):打分,见 [`score`]。翻译页和取词框都用它。
pub fn detect(text: &str) -> Target {
    score(text).lang()
}

/// 全角的中文标点 ,。!?;:、
fn is_zh_punct(c: char) -> bool {
    matches!(c, '\u{ff0c}' | '\u{3002}' | '\u{ff01}' | '\u{ff1f}' | '\u{ff1b}' | '\u{ff1a}' | '\u{3001}')
}

/// 拉丁扩展字母(U+00C0–U+024F,除去 × ÷)
fn is_latin_ext(c: char) -> bool {
    ('\u{c0}'..='\u{24f}').contains(&c) && c != '\u{d7}' && c != '\u{f7}'
}

fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic() || is_latin_ext(c)
}

/// 词的开头:ASCII 字母、数字或拉丁扩展字母
fn word_start(c: char) -> bool {
    c.is_ascii_alphanumeric() || is_latin_ext(c)
}

/// 词里可以有的其他字符
fn word_more(c: char) -> bool {
    word_start(c) || "_.:/\\@#$%&=+*<>~^|-'\u{2019}".contains(c)
}

/// 成对的引号、括号:开 → 关
fn closer(c: char) -> Option<char> {
    Some(match c {
        '\u{201c}' => '\u{201d}',
        '\u{2018}' => '\u{2019}',
        '「' => '」',
        '『' => '』',
        '《' => '》',
        '〈' => '〉',
        '(' => ')',
        '\u{ff08}' => '\u{ff09}',
        '[' => ']',
        '【' => '】',
        _ => return None,
    })
}

/// 英文里常见的虚词(78 个,小写)
const FUNCTION_WORDS: [&str; 78] = [
    "a", "about", "also", "am", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does",
    "for", "from", "had", "has", "have", "he", "her", "here", "him", "his", "how", "i", "if", "in", "into", "is", "it", "its",
    "just", "may", "me", "might", "must", "my", "no", "not", "of", "on", "or", "our", "she", "should", "so", "than", "that",
    "the", "their", "them", "there", "these", "they", "this", "those", "to", "us", "very", "was", "we", "were", "what", "when",
    "where", "which", "who", "why", "will", "with", "would", "you", "your",
];

/// 给原文打分:汉字和全角中文标点算中文,英文词算英文(虚词再加一份);引号、括号、书名号里的只算十分之一;
/// 网址、代码样子的词、数字不算。扫两遍,只用整数。
pub fn score(text: &str) -> LangScore {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    // 第一遍:配对的引号、括号之间记为"引用内"(差分数组,嵌套不再递减)
    let mut diff = vec![0i32; n + 1];
    let mut stack: Vec<(char, usize)> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '\u{2019}' && i > 0 && i + 1 < n && is_letter(chars[i - 1]) && is_letter(chars[i + 1]) {
            continue; // 撇号:don’t
        }
        if let Some(&(open, at)) = stack.last() {
            let matches = if open == '"' { c == '"' } else { closer(open) == Some(c) };
            if matches {
                stack.pop();
                diff[at + 1] += 1;
                diff[i] -= 1;
                continue;
            }
        }
        if c == '"' || closer(c).is_some() {
            stack.push((c, i));
        }
    }
    let mut inside = vec![false; n];
    let mut depth = 0;
    for i in 0..n {
        depth += diff[i];
        inside[i] = depth > 0;
    }
    // 第二遍:计分
    let weight = |i: usize| if inside[i] { 1 } else { 10 };
    let mut s = LangScore::default();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if is_cjk(c) || is_zh_punct(c) {
            s.zh += weight(i);
            i += 1;
            continue;
        }
        if !word_start(c) {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && word_more(chars[i]) {
            i += 1;
        }
        let mut end = i;
        while end > start && matches!(chars[end - 1], '.' | ':' | '\'' | '\u{2019}' | '-') {
            end -= 1;
        }
        let word = &chars[start..end];
        if is_english_word(word) {
            let w = weight(start);
            s.en += w;
            let lower: String = word.iter().map(|c| if *c == '\u{2019}' { '\'' } else { c.to_ascii_lowercase() }).collect();
            if FUNCTION_WORDS.binary_search(&lower.as_str()).is_ok() {
                s.en += w;
            }
        }
    }
    s
}

/// 网址、代码样子的词、没有字母的词都不算英文词
fn is_english_word(w: &[char]) -> bool {
    let lower: String = w.iter().take(8).map(|c| c.to_ascii_lowercase()).collect();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
        return false;
    }
    let code = w.iter().any(|c| "_/\\@#$%&=+*<>~^|".contains(*c))
        || w.windows(2).any(|p| p == [':', ':'])
        || w.windows(3).any(|p| p[1] == '.' && p[0].is_alphanumeric() && p[2].is_alphanumeric());
    !code && w.iter().any(|c| is_letter(*c))
}

/// 一次翻译的方向:源语言(`None` 时让引擎自己判断)和目标语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Direction {
    pub source: Option<Target>,
    pub target: Target,
}

impl Direction {
    /// 取词框和"自动识别"的方向:不指定源语言,目标语言是 [`detect`] 结果的另一种(第 12 阶段第二轮)
    pub fn auto(text: &str) -> Self {
        Direction { source: None, target: detect(text).other() }
    }
}

/// 设置页里要用户填的一项(密钥、区域、应用 ID……)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// 存取密钥时用的名字
    pub id: &'static str,
    pub label: &'static str,
    /// 是否必填
    pub required: bool,
    /// 是否按密码显示
    pub secret: bool,
}

/// 用户为某个引擎填写的各项,键是 [`Field::id`]。
pub type Credentials = HashMap<String, String>;

pub type TranslateResult = Result<String, Error>;

/// 多段翻译的结果:各段的译文。条数可能与发出的不同,由调用方检查(第 13 阶段 A-16)。
pub type ManyResult = Result<Vec<String>, Error>;

/// 一次请求最多带几段、多少字(按编码后的字符数,第 13 阶段技术要点 3.3)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_items: usize,
    pub max_chars: usize,
}

/// 按顺序把各段装进批次:放不下就开下一批;一段本身超过单批字数时单独一批。
/// `lens` 是各段的字符数,返回每批的下标范围。
pub fn batches(lens: &[usize], limits: Limits) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = 0;
    for (i, &n) in lens.iter().enumerate() {
        let full = i - start >= limits.max_items || (i > start && chars + n > limits.max_chars);
        if full {
            out.push(start..i);
            start = i;
            chars = 0;
        }
        chars += n;
    }
    if start < lens.len() {
        out.push(start..lens.len());
    }
    out
}

pub trait Translator: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn fields(&self) -> &'static [Field];
    /// 申请密钥的官方页面
    fn key_url(&self) -> &'static str;
    /// 设置页里的一句说明(免费额度等)
    fn note(&self) -> &'static str;
    fn translate<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        text: &'a str,
        dir: Direction,
    ) -> BoxFuture<'a, TranslateResult>;
    /// 多段翻译时行内格式的标记方式(第 13 阶段 D11)
    fn markup(&self) -> Markup {
        Markup::Html
    }
    /// 一次请求的上限(第 13 阶段技术要点 3.3)
    fn limits(&self) -> Limits;
    /// 一次请求翻译多段(第 13 阶段)。`markup` 为 `Plain` 时按纯文字发(第二级退路)。
    /// 原来的 [`Translator::translate`] 不动:纯文字和取词框照旧走它。
    fn translate_many<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        texts: &'a [String],
        dir: Direction,
        markup: Markup,
    ) -> BoxFuture<'a, ManyResult>;
}

/// 预设的翻译引擎。顺序固定,下标可以当作稳定的编号使用。
pub fn registry() -> Vec<std::sync::Arc<dyn Translator>> {
    vec![
        std::sync::Arc::new(Azure),
        std::sync::Arc::new(Google),
        std::sync::Arc::new(Youdao),
        std::sync::Arc::new(DeepL),
    ]
}

/// 必填项是否都填了。
pub fn is_configured(t: &dyn Translator, creds: &Credentials) -> bool {
    t.fields().iter().filter(|f| f.required).all(|f| creds.get(f.id).is_some_and(|v| !v.trim().is_empty()))
}

fn cred<'a>(creds: &'a Credentials, id: &str) -> Result<&'a str, Error> {
    creds.get(id).map(|s| s.trim()).filter(|s| !s.is_empty()).ok_or(Error::NotConfigured)
}

fn json_body(body: &str) -> Result<Value, Error> {
    serde_json::from_str(body).map_err(|_| Error::Parse("响应不是预期的格式".into()))
}

fn non_empty(text: Option<&str>) -> TranslateResult {
    match text.map(str::trim) {
        Some(t) if !t.is_empty() => Ok(t.to_string()),
        _ => Err(Error::Parse("响应里没有译文".into())),
    }
}


// ---------------------------------------------------------------- Azure

/// Bing 翻译的官方接口:Azure AI Translator,文本翻译 v3。
pub struct Azure;

impl Translator for Azure {
    fn id(&self) -> &'static str {
        "azure"
    }
    fn name(&self) -> &'static str {
        "微软翻译(Azure)"
    }
    fn fields(&self) -> &'static [Field] {
        &[
            Field { id: "key", label: "密钥", required: true, secret: true },
            Field { id: "region", label: "区域(如 eastasia;全球资源可不填)", required: false, secret: false },
        ]
    }
    fn key_url(&self) -> &'static str {
        "https://azure.microsoft.com/products/ai-services/ai-translator"
    }
    fn note(&self) -> &'static str {
        "免费档每月 200 万字符"
    }
    fn translate<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        text: &'a str,
        dir: Direction,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let code = |t: Target| match t {
                Target::Chinese => "zh-Hans",
                Target::English => "en",
            };
            let mut query = vec![("api-version", "3.0"), ("to", code(dir.target))];
            if let Some(s) = dir.source {
                query.push(("from", code(s)));
            }
            let mut req = net
                .client()
                .post(net.url("azure", "/translate"))
                .query(&query)
                .header("Ocp-Apim-Subscription-Key", key)
                .json(&json!([{ "Text": text }]));
            if let Ok(region) = cred(creds, "region") {
                req = req.header("Ocp-Apim-Subscription-Region", region);
            }
            let (status, body) = net.send(req).await?;
            parse_azure(status, &body)
        })
    }
    fn limits(&self) -> Limits {
        Limits { max_items: 1000, max_chars: 50_000 }
    }
    fn translate_many<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        texts: &'a [String],
        dir: Direction,
        markup: Markup,
    ) -> BoxFuture<'a, ManyResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let code = |t: Target| match t {
                Target::Chinese => "zh-Hans",
                Target::English => "en",
            };
            let mut query = vec![("api-version", "3.0"), ("to", code(dir.target))];
            if let Some(s) = dir.source {
                query.push(("from", code(s)));
            }
            if markup == Markup::Html {
                query.push(("textType", "html"));
            }
            let body: Vec<Value> = texts.iter().map(|t| json!({ "Text": t })).collect();
            let mut req = net
                .client()
                .post(net.url("azure", "/translate"))
                .query(&query)
                .header("Ocp-Apim-Subscription-Key", key)
                .json(&body);
            if let Ok(region) = cred(creds, "region") {
                req = req.header("Ocp-Apim-Subscription-Region", region);
            }
            let (status, body) = net.send(req).await?;
            parse_azure_many(status, &body)
        })
    }
}

/// 成功:`[{"translations":[{"text":"…","to":"zh-Hans"}]}]`;
/// 失败:`{"error":{"code":401000,"message":"…"}}`。
pub fn parse_azure(status: u16, body: &str) -> TranslateResult {
    if status == 200 {
        let v = json_body(body)?;
        return non_empty(v[0]["translations"][0]["text"].as_str());
    }
    let code = json_body(body).ok().and_then(|v| v["error"]["code"].as_u64()).unwrap_or(0);
    Err(match (status, code) {
        // 403001:免费额度用完
        (403, 403001) | (429, _) => Error::QuotaExceeded,
        (401, _) | (403, _) => Error::InvalidKey,
        _ => status_error(status),
    })
}

/// 多段:`[{"translations":[{"text":"…"}]}, …]`,按顺序
pub fn parse_azure_many(status: u16, body: &str) -> ManyResult {
    if status != 200 {
        return parse_azure(status, body).map(|t| vec![t]);
    }
    let v = json_body(body)?;
    let items = v.as_array().ok_or_else(|| Error::Parse("响应不是预期的格式".into()))?;
    Ok(items.iter().map(|i| i["translations"][0]["text"].as_str().unwrap_or("").to_string()).collect())
}

// ---------------------------------------------------------------- Google

/// Google Cloud Translation,基础版(v2)。
pub struct Google;

impl Translator for Google {
    fn id(&self) -> &'static str {
        "google"
    }
    fn name(&self) -> &'static str {
        "Google"
    }
    fn fields(&self) -> &'static [Field] {
        &[Field { id: "key", label: "API 密钥", required: true, secret: true }]
    }
    fn key_url(&self) -> &'static str {
        "https://cloud.google.com/translate"
    }
    fn note(&self) -> &'static str {
        "Cloud Translation,免费额度以官方页面为准"
    }
    fn translate<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        text: &'a str,
        dir: Direction,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let code = |t: Target| match t {
                Target::Chinese => "zh-CN",
                Target::English => "en",
            };
            let mut body = json!({ "q": [text], "target": code(dir.target), "format": "text" });
            if let Some(s) = dir.source {
                body["source"] = json!(code(s));
            }
            // 密钥放在请求头里,不放进网址
            let req = net
                .client()
                .post(net.url("google", "/language/translate/v2"))
                .header("X-goog-api-key", key)
                .json(&body);
            let (status, body) = net.send(req).await?;
            parse_google(status, &body)
        })
    }
    fn limits(&self) -> Limits {
        Limits { max_items: 128, max_chars: 5000 }
    }
    fn translate_many<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        texts: &'a [String],
        dir: Direction,
        markup: Markup,
    ) -> BoxFuture<'a, ManyResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let code = |t: Target| match t {
                Target::Chinese => "zh-CN",
                Target::English => "en",
            };
            let format = if markup == Markup::Html { "html" } else { "text" };
            let mut body = json!({ "q": texts, "target": code(dir.target), "format": format });
            if let Some(s) = dir.source {
                body["source"] = json!(code(s));
            }
            let req = net
                .client()
                .post(net.url("google", "/language/translate/v2"))
                .header("X-goog-api-key", key)
                .json(&body);
            let (status, body) = net.send(req).await?;
            parse_google_many(status, &body)
        })
    }
}

/// 多段:`{"data":{"translations":[{"translatedText":"…"}, …]}}`
pub fn parse_google_many(status: u16, body: &str) -> ManyResult {
    if status != 200 {
        return parse_google(status, body).map(|t| vec![t]);
    }
    let v = json_body(body)?;
    let items = v["data"]["translations"].as_array().ok_or_else(|| Error::Parse("响应里没有译文".into()))?;
    Ok(items.iter().map(|i| i["translatedText"].as_str().unwrap_or("").to_string()).collect())
}

/// 成功:`{"data":{"translations":[{"translatedText":"…"}]}}`;
/// 失败:`{"error":{"code":403,"message":"…","status":"PERMISSION_DENIED","errors":[{"reason":"…"}]}}`。
pub fn parse_google(status: u16, body: &str) -> TranslateResult {
    if status == 200 {
        let v = json_body(body)?;
        return non_empty(v["data"]["translations"][0]["translatedText"].as_str());
    }
    let v = json_body(body).unwrap_or(Value::Null);
    let reason = v["error"]["errors"][0]["reason"].as_str().unwrap_or("");
    let message = v["error"]["message"].as_str().unwrap_or("");
    Err(if status == 429 || reason.contains("LimitExceeded") || reason.contains("rateLimit") {
        Error::QuotaExceeded
    } else if matches!(status, 400 | 401 | 403) && (message.contains("API key") || status != 400) {
        Error::InvalidKey
    } else {
        status_error(status)
    })
}

// ---------------------------------------------------------------- 有道

/// 有道智云文本翻译,v3 签名。
pub struct Youdao;

impl Translator for Youdao {
    fn id(&self) -> &'static str {
        "youdao"
    }
    fn name(&self) -> &'static str {
        "有道"
    }
    fn fields(&self) -> &'static [Field] {
        &[
            Field { id: "app_id", label: "应用 ID", required: true, secret: false },
            Field { id: "secret", label: "应用密钥", required: true, secret: true },
        ]
    }
    fn key_url(&self) -> &'static str {
        "https://ai.youdao.com/"
    }
    fn note(&self) -> &'static str {
        "有道智云,体验金以官方页面为准"
    }
    fn translate<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        text: &'a str,
        dir: Direction,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let app_id = cred(creds, "app_id")?;
            let secret = cred(creds, "secret")?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let curtime = now.as_secs().to_string();
            let salt = format!("{:x}", now.as_nanos());
            let sign = youdao_sign(app_id, text, &salt, &curtime, secret);
            let code = |t: Target| match t {
                Target::Chinese => "zh-CHS",
                Target::English => "en",
            };
            let req = net.client().post(net.url("youdao", "/api")).form(&[
                ("q", text),
                ("from", dir.source.map(code).unwrap_or("auto")),
                ("to", code(dir.target)),
                ("appKey", app_id),
                ("salt", &salt),
                ("sign", &sign),
                ("signType", "v3"),
                ("curtime", &curtime),
            ]);
            let (status, body) = net.send(req).await?;
            parse_youdao(status, &body)
        })
    }
    fn markup(&self) -> Markup {
        Markup::Placeholder
    }
    /// 各段用换行连成一个 `q`(X5:有道的接口一次一段),所以按一段算字数
    fn limits(&self) -> Limits {
        Limits { max_items: 1000, max_chars: 4500 }
    }
    fn translate_many<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        texts: &'a [String],
        dir: Direction,
        _markup: Markup,
    ) -> BoxFuture<'a, ManyResult> {
        Box::pin(async move {
            let joined = texts.join("\n");
            let one = self.translate(net, creds, &joined, dir).await?;
            Ok(one.lines().map(str::to_string).collect())
        })
    }
}

/// 签名里用的"输入":不超过 20 个字符时是原文;
/// 否则是 前 10 个字符 + 原文字符数 + 后 10 个字符。
pub fn youdao_input(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 20 {
        return text.to_string();
    }
    let head: String = chars[..10].iter().collect();
    let tail: String = chars[chars.len() - 10..].iter().collect();
    format!("{head}{}{tail}", chars.len())
}

/// v3 签名:sha256(应用 ID + 输入 + 盐 + 时间戳 + 应用密钥),十六进制小写。
pub fn youdao_sign(app_id: &str, text: &str, salt: &str, curtime: &str, secret: &str) -> String {
    use sha2::{Digest, Sha256};
    let raw = format!("{app_id}{}{salt}{curtime}{secret}", youdao_input(text));
    Sha256::digest(raw.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// 有道总是返回 200,用正文里的 `errorCode` 表示结果:
/// `{"errorCode":"0","translation":["…"]}`。
pub fn parse_youdao(status: u16, body: &str) -> TranslateResult {
    if status != 200 {
        return Err(status_error(status));
    }
    let v = json_body(body)?;
    let code = v["errorCode"].as_str().map(str::to_string).or_else(|| v["errorCode"].as_u64().map(|n| n.to_string()));
    match code.as_deref() {
        Some("0") => non_empty(v["translation"][0].as_str()),
        // 108 应用 ID 无效;202 签名校验失败(应用密钥不对);110 没有开通这项服务
        Some("108" | "202" | "110") => Err(Error::InvalidKey),
        // 401 账户欠费;411 访问频率受限;412 长请求过于频繁
        Some("401" | "411" | "412") => Err(Error::QuotaExceeded),
        Some(c) => Err(Error::Network(format!("有道返回错误码 {c}"))),
        None => Err(Error::Parse("响应里没有错误码".into())),
    }
}

// ---------------------------------------------------------------- DeepL

/// DeepL API。免费档的密钥以 `:fx` 结尾,要用另一个域名。
pub struct DeepL;

impl Translator for DeepL {
    fn id(&self) -> &'static str {
        "deepl"
    }
    fn name(&self) -> &'static str {
        "DeepL"
    }
    fn fields(&self) -> &'static [Field] {
        &[Field { id: "key", label: "认证密钥", required: true, secret: true }]
    }
    fn key_url(&self) -> &'static str {
        "https://www.deepl.com/pro-api"
    }
    fn note(&self) -> &'static str {
        "DeepL API,有免费档,额度以官方页面为准"
    }
    fn translate<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        text: &'a str,
        dir: Direction,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let to = match dir.target {
                Target::Chinese => "ZH",
                Target::English => "EN-US",
            };
            let mut body = json!({ "text": [text], "target_lang": to });
            // 源语言只能写 EN、ZH(不带地区)
            if let Some(s) = dir.source {
                body["source_lang"] = json!(match s {
                    Target::Chinese => "ZH",
                    Target::English => "EN",
                });
            }
            let req = net
                .client()
                .post(net.url(deepl_service(key), "/v2/translate"))
                .header("Authorization", format!("DeepL-Auth-Key {key}"))
                .json(&body);
            let (status, body) = net.send(req).await?;
            parse_deepl(status, &body)
        })
    }
    fn limits(&self) -> Limits {
        Limits { max_items: 50, max_chars: 30_000 }
    }
    fn translate_many<'a>(
        &'a self,
        net: &'a Net,
        creds: &'a Credentials,
        texts: &'a [String],
        dir: Direction,
        markup: Markup,
    ) -> BoxFuture<'a, ManyResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let to = match dir.target {
                Target::Chinese => "ZH",
                Target::English => "EN-US",
            };
            let mut body = json!({ "text": texts, "target_lang": to });
            if markup == Markup::Html {
                body["tag_handling"] = json!("html");
            }
            if let Some(s) = dir.source {
                body["source_lang"] = json!(match s {
                    Target::Chinese => "ZH",
                    Target::English => "EN",
                });
            }
            let req = net
                .client()
                .post(net.url(deepl_service(key), "/v2/translate"))
                .header("Authorization", format!("DeepL-Auth-Key {key}"))
                .json(&body);
            let (status, body) = net.send(req).await?;
            parse_deepl_many(status, &body)
        })
    }
}

/// 多段:`{"translations":[{"text":"…"}, …]}`
pub fn parse_deepl_many(status: u16, body: &str) -> ManyResult {
    if status != 200 {
        return parse_deepl(status, body).map(|t| vec![t]);
    }
    let v = json_body(body)?;
    let items = v["translations"].as_array().ok_or_else(|| Error::Parse("响应里没有译文".into()))?;
    Ok(items.iter().map(|i| i["text"].as_str().unwrap_or("").to_string()).collect())
}

/// DeepL 免费档的密钥以 `:fx` 结尾,要发到另一个域名。
pub fn deepl_service(key: &str) -> &'static str {
    if key.trim().ends_with(":fx") { "deepl_free" } else { "deepl" }
}

/// 成功:`{"translations":[{"detected_source_language":"EN","text":"…"}]}`;
/// 403 密钥无效,456 额度用完,429 请求太频繁。
pub fn parse_deepl(status: u16, body: &str) -> TranslateResult {
    match status {
        200 => non_empty(json_body(body)?["translations"][0]["text"].as_str()),
        401 | 403 => Err(Error::InvalidKey),
        456 | 429 => Err(Error::QuotaExceeded),
        s => Err(status_error(s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 第 12 阶段 A-08:技术要点 2b 的用例表(分数是表里的 10 倍)
    #[test]
    fn detect_cases() {
        let mine = "I also moved the dropdown arrow after the language name, added unit tests for the \"去翻译\" page and its message, and updated the architecture, feature and design docs.";
        let cases: [(&str, u32, u32, Target); 22] = [
            (mine, 3, 380, Target::English),
            (&mine.replace('"', "\\\""), 3, 380, Target::English),
            ("hello world", 0, 20, Target::English),
            ("你好世界", 40, 0, Target::Chinese),
            ("我用 Rust 写程序", 50, 10, Target::Chinese),
            ("我昨天用 Visual Studio Code 写了一个 Rust 程序", 100, 40, Target::Chinese),
            ("Tokyo 东京 is the capital of Japan", 20, 90, Target::English),
            ("点\"去翻译\"按钮", 33, 0, Target::Chinese),
            ("123", 0, 0, Target::English),
            ("", 0, 0, Target::English),
            ("他在信的最后写道：“I will always remember the summer we spent together.”读到这里，我忍不住哭了。", 210, 13, Target::Chinese),
            ("The shop sign said \"欢迎光临\" in big red letters, which means welcome.", 4, 140, Target::English),
            ("The word 不好意思 means sorry", 40, 50, Target::English),
            ("我们用 React Native、TypeScript 和 GraphQL 构建了 cross-platform 的 mobile app。", 100, 70, Target::Chinese),
            ("请打开 https://github.com/foo/bar 看看", 50, 0, Target::Chinese),
            ("调用 Target::for_text 和 detect_lang 函数", 50, 0, Target::Chinese),
            ("他说：\"I will always remember the summer we spent together in Paris.\"", 30, 16, Target::Chinese),
            ("The sign said \"欢迎光临本店，请随意参观，有问题随时问我们的店员\"", 24, 40, Target::English),
            ("我在读《The Great Gatsby》这本书", 60, 4, Target::Chinese),
            ("I love 北京 in autumn", 20, 60, Target::English),
            ("apple 苹果", 20, 10, Target::Chinese),
            ("好 OK", 10, 10, Target::English),
        ];
        for (i, (text, zh, en, lang)) in cases.iter().enumerate() {
            let s = score(text);
            assert_eq!((s.zh, s.en, s.lang()), (*zh, *en, *lang), "第 {} 条:{text}", i + 1);
            assert_eq!(detect(text), *lang);
        }
        // A-16 用的是 has_cjk
        assert!(has_cjk("running 跑"));
        assert_eq!(detect("running 跑"), Target::English);
        assert!(!has_cjk("running"));
        // 取词框的方向:目标语言是识别结果的另一种
        assert_eq!(Direction::auto(mine), Direction { source: None, target: Target::Chinese });
        assert_eq!(Direction::auto("这是一句中文").target, Target::English);
        assert_eq!(Target::English.other(), Target::Chinese);
    }

    #[test]
    fn function_words_sorted() {
        assert!(FUNCTION_WORDS.windows(2).all(|w| w[0] < w[1]));
    }

    /// 第 12 阶段 A-18:5000 个字符(中英文混排、带引号和括号)少于 2 毫秒(调试构建,20 次的中位数)
    #[test]
    fn score_speed() {
        let unit = "他说：“I don’t know (maybe) the answer.” 我们用 React 写了《书》，see https://a.b/c 和 foo_bar。";
        let mut text = String::new();
        while text.chars().count() < 5000 {
            text.push_str(unit);
        }
        let text: String = text.chars().take(5000).collect();
        let mut ms: Vec<f64> = (0..20)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(score(std::hint::black_box(&text)));
                t.elapsed().as_secs_f64() * 1000.
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        assert!(ms[10] < 2., "中位数 {} 毫秒", ms[10]);
    }

    #[test]
    fn configured() {
        let mut c = Credentials::new();
        assert!(!is_configured(&Azure, &c));
        c.insert("key".into(), "  ".into());
        assert!(!is_configured(&Azure, &c));
        c.insert("key".into(), "abc".into());
        // 区域不是必填
        assert!(is_configured(&Azure, &c));
        assert!(!is_configured(&Youdao, &c));
    }

    #[test]
    fn azure() {
        let ok = r#"[{"detectedLanguage":{"language":"en","score":1.0},"translations":[{"text":"你好","to":"zh-Hans"}]}]"#;
        assert_eq!(parse_azure(200, ok), Ok("你好".into()));
        let bad_key = r#"{"error":{"code":401000,"message":"The request is not authorized because credentials are missing or invalid."}}"#;
        assert_eq!(parse_azure(401, bad_key), Err(Error::InvalidKey));
        let quota = r#"{"error":{"code":403001,"message":"The operation is not allowed because the subscription has exceeded its free quota."}}"#;
        assert_eq!(parse_azure(403, quota), Err(Error::QuotaExceeded));
        assert_eq!(parse_azure(429, "{}"), Err(Error::QuotaExceeded));
        assert!(matches!(parse_azure(500, ""), Err(Error::Network(_))));
        assert!(matches!(parse_azure(200, "[]"), Err(Error::Parse(_))));
        assert!(matches!(parse_azure(200, "<html>"), Err(Error::Parse(_))));
    }

    #[test]
    fn google() {
        let ok = r#"{"data":{"translations":[{"translatedText":"你好","detectedSourceLanguage":"en"}]}}"#;
        assert_eq!(parse_google(200, ok), Ok("你好".into()));
        let bad = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#;
        assert_eq!(parse_google(400, bad), Err(Error::InvalidKey));
        let quota = r#"{"error":{"code":403,"message":"Daily Limit Exceeded","errors":[{"reason":"dailyLimitExceeded"}]}}"#;
        assert_eq!(parse_google(403, quota), Err(Error::QuotaExceeded));
        let other = r#"{"error":{"code":400,"message":"Invalid Value","status":"INVALID_ARGUMENT"}}"#;
        assert!(matches!(parse_google(400, other), Err(Error::Network(_))));
    }

    #[test]
    fn youdao() {
        assert_eq!(youdao_input("hello"), "hello");
        assert_eq!(youdao_input("12345678901234567890"), "12345678901234567890");
        assert_eq!(youdao_input("abcdefghijklmnopqrstuvwxyz"), "abcdefghij26qrstuvwxyz");
        assert_eq!(youdao_input("一二三四五六七八九十甲乙丙丁戊己庚辛壬癸子丑"), "一二三四五六七八九十22丙丁戊己庚辛壬癸子丑");
        // sha256("idhellosalt1700000000secret")
        let sign = youdao_sign("id", "hello", "salt", "1700000000", "secret");
        assert_eq!(sign.len(), 64);
        assert_eq!(sign, youdao_sign("id", "hello", "salt", "1700000000", "secret"));
        assert_ne!(sign, youdao_sign("id", "hello", "salt", "1700000001", "secret"));

        assert_eq!(parse_youdao(200, r#"{"errorCode":"0","translation":["你好"],"l":"en2zh-CHS"}"#), Ok("你好".into()));
        assert_eq!(parse_youdao(200, r#"{"errorCode":"108"}"#), Err(Error::InvalidKey));
        assert_eq!(parse_youdao(200, r#"{"errorCode":"202"}"#), Err(Error::InvalidKey));
        assert_eq!(parse_youdao(200, r#"{"errorCode":"401"}"#), Err(Error::QuotaExceeded));
        assert!(matches!(parse_youdao(200, r#"{"errorCode":"103"}"#), Err(Error::Network(_))));
    }

    #[test]
    fn deepl() {
        assert_eq!(deepl_service("abc:fx"), "deepl_free");
        assert_eq!(deepl_service("abc"), "deepl");
        let ok = r#"{"translations":[{"detected_source_language":"EN","text":"你好"}]}"#;
        assert_eq!(parse_deepl(200, ok), Ok("你好".into()));
        assert_eq!(parse_deepl(403, ""), Err(Error::InvalidKey));
        assert_eq!(parse_deepl(456, ""), Err(Error::QuotaExceeded));
        assert!(matches!(parse_deepl(503, ""), Err(Error::Network(_))));
    }

    #[test]
    fn more_status_classes() {
        // A-10
        let azure_400 = r#"{"error":{"code":400036,"message":"The target language is not valid."}}"#;
        assert_eq!(parse_azure(400, azure_400), Err(Error::Network("服务器返回 400".into())));
        assert_eq!(parse_youdao(200, r#"{"errorCode":108}"#), Err(Error::InvalidKey));
        assert_eq!(parse_youdao(200, r#"{"errorCode":411}"#), Err(Error::QuotaExceeded));
        assert_eq!(parse_deepl(413, ""), Err(Error::Network("服务器返回 413".into())));
        assert_eq!(parse_google(500, ""), Err(Error::Network("服务器返回 500".into())));
        let html = "<html><body>maintenance</body></html>";
        for r in [parse_azure(200, html), parse_google(200, html), parse_youdao(200, html), parse_deepl(200, html)] {
            assert!(matches!(r, Err(Error::Parse(_))), "{r:?}");
        }
    }

    #[test]
    fn sha256_known_value() {
        // 用已知的 SHA-256 值确认签名算法本身没接错:sha256("abc")
        use sha2::{Digest, Sha256};
        let hex: String = Sha256::digest(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
