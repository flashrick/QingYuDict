//! 翻译引擎:统一接口和四家官方接口的实现。全部需要用户自己的密钥。
//!
//! 每一家分成两部分:发请求(需要网络和密钥),以及把"状态码 + 响应正文"
//! 变成译文或错误的纯函数 `parse_*`。后者按各家官方文档里的响应格式写,有单元测试;
//! 发请求的部分没有密钥无法实测,见架构文档 5.2 的说明。

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{BoxFuture, Error, Net, status_error};

/// 翻译的目标语言。方向是自动判断的:原文以中文为主就译成英文,否则译成中文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Chinese,
    English,
}

impl Target {
    /// 按原文自动选择目标语言。
    pub fn for_text(text: &str) -> Self {
        let (mut cjk, mut letters) = (0usize, 0usize);
        for c in text.chars() {
            if ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3400}'..='\u{4dbf}').contains(&c) {
                cjk += 1;
            } else if c.is_alphabetic() {
                letters += 1;
            }
        }
        if cjk > 0 && cjk * 2 >= letters { Target::English } else { Target::Chinese }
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
        target: Target,
    ) -> BoxFuture<'a, TranslateResult>;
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
        target: Target,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let to = match target {
                Target::Chinese => "zh-Hans",
                Target::English => "en",
            };
            let mut req = net
                .client()
                .post(net.url("azure", "/translate"))
                .query(&[("api-version", "3.0"), ("to", to)])
                .header("Ocp-Apim-Subscription-Key", key)
                .json(&json!([{ "Text": text }]));
            if let Ok(region) = cred(creds, "region") {
                req = req.header("Ocp-Apim-Subscription-Region", region);
            }
            let (status, body) = net.send(req).await?;
            parse_azure(status, &body)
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
        target: Target,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let to = match target {
                Target::Chinese => "zh-CN",
                Target::English => "en",
            };
            // 密钥放在请求头里,不放进网址
            let req = net
                .client()
                .post(net.url("google", "/language/translate/v2"))
                .header("X-goog-api-key", key)
                .json(&json!({ "q": [text], "target": to, "format": "text" }));
            let (status, body) = net.send(req).await?;
            parse_google(status, &body)
        })
    }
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
        target: Target,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let app_id = cred(creds, "app_id")?;
            let secret = cred(creds, "secret")?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let curtime = now.as_secs().to_string();
            let salt = format!("{:x}", now.as_nanos());
            let sign = youdao_sign(app_id, text, &salt, &curtime, secret);
            let to = match target {
                Target::Chinese => "zh-CHS",
                Target::English => "en",
            };
            let req = net.client().post(net.url("youdao", "/api")).form(&[
                ("q", text),
                ("from", "auto"),
                ("to", to),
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
        target: Target,
    ) -> BoxFuture<'a, TranslateResult> {
        Box::pin(async move {
            let key = cred(creds, "key")?;
            let to = match target {
                Target::Chinese => "ZH",
                Target::English => "EN-US",
            };
            let req = net
                .client()
                .post(net.url(deepl_service(key), "/v2/translate"))
                .header("Authorization", format!("DeepL-Auth-Key {key}"))
                .json(&json!({ "text": [text], "target_lang": to }));
            let (status, body) = net.send(req).await?;
            parse_deepl(status, &body)
        })
    }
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

    #[test]
    fn direction() {
        assert_eq!(Target::for_text("The quick brown fox"), Target::Chinese);
        assert_eq!(Target::for_text("这是一句中文"), Target::English);
        assert_eq!(Target::for_text("我喜欢 Rust 语言"), Target::English);
        assert_eq!(Target::for_text("Tokyo 东京 is the capital of Japan"), Target::Chinese);
        assert_eq!(Target::for_text("123"), Target::Chinese);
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
