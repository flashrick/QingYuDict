//! 在线语音:把英文交给语音合成服务,拿回一段音频(MP3)。
//!
//! 只接传统的(非大模型)语音合成:出声快,每月有免费额度。解析写成纯函数,
//! 按官方文档(2026-12 查阅)里的响应格式写,有单元测试:
//! - 微软 Azure 语音:SSML 发到 `<区域>.tts.speech.microsoft.com`,直接返回音频;密钥只在自己的区域有效
//! - Google Cloud 语音:`POST /v1/text:synthesize`,音频是 base64
//!
//! 密钥由界面层从凭据管理器读出后传进来,这里不存。

use base64::Engine as _;
use serde_json::{Value, json};

use crate::ai::status_to_error;
use crate::{Error, Net};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Azure,
    Google,
}

/// 一家语音服务
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// 稳定的标识,用在设置文件和凭据名里
    pub id: &'static str,
    pub name: &'static str,
    pub api: Api,
    /// 设置页列出的声音:(标识, 说明);第一个是默认的
    pub voices: &'static [(&'static str, &'static str)],
    /// 申请密钥的页面
    pub key_url: &'static str,
    pub note: &'static str,
}

impl Provider {
    /// 要不要填区域
    pub fn needs_region(&self) -> bool {
        self.api == Api::Azure
    }

    pub fn default_voice(&self) -> &'static str {
        self.voices.first().map_or("", |v| v.0)
    }
}

/// 预设的语音服务,顺序固定。
pub const PROVIDERS: [Provider; 2] = [
    Provider {
        id: "azure",
        name: "微软 Azure 语音",
        api: Api::Azure,
        voices: &[
            ("en-US-AvaNeural", "美音女"),
            ("en-US-AndrewNeural", "美音男"),
            ("en-GB-SoniaNeural", "英音女"),
            ("en-GB-RyanNeural", "英音男"),
            ("en-AU-NatashaNeural", "澳音女"),
            ("en-CA-ClaraNeural", "加音女"),
            ("en-IN-NeerjaNeural", "印音女"),
            ("en-IE-EmilyNeural", "爱尔兰女"),
        ],
        key_url: "https://portal.azure.com/#create/Microsoft.CognitiveServicesSpeechServices",
        note: "创建语音服务时价格层选 F0,每月有免费额度(约 50 万字符,以官方页面为准)。和 Azure 翻译的密钥不是同一种",
    },
    Provider {
        id: "google",
        name: "Google Cloud 语音",
        api: Api::Google,
        voices: &[
            ("en-US-Neural2-F", "美音女"),
            ("en-US-Neural2-J", "美音男"),
            ("en-GB-Neural2-A", "英音女"),
            ("en-GB-Neural2-B", "英音男"),
            ("en-AU-Neural2-A", "澳音女"),
            ("en-IN-Neural2-A", "印音女"),
        ],
        key_url: "https://console.cloud.google.com/apis/library/texttospeech.googleapis.com",
        note: "先启用 Cloud Text-to-Speech API,再建 API 密钥。这些声音每月前 100 万字符免费,超出后收费(以官方页面为准)。和 Gemini 的密钥不是同一种",
    },
];

/// 按标识找一家
pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// 一次请求用到的配置
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct TtsConfig {
    /// [`Provider::id`]
    pub provider: String,
    pub key: String,
    /// 空时用这一家的默认声音
    pub voice: String,
    /// 区域,如 `eastasia`;只有 [`Provider::needs_region`] 的用,必填
    pub region: String,
}

/// 音频文件的内容(MP3)
pub type TtsResult = Result<Vec<u8>, Error>;

const TTS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// 一段最多多少个字符。短一些,第一段出来得快(Google 的上限是 5000 字节)
pub const MAX_CHUNK: usize = 400;

/// 把长文字按句子分成几段,每段不超过 `max` 个字符。一句就超过时在空格处断开。
pub fn split(text: &str, max: usize) -> Vec<String> {
    let len = |s: &str| s.chars().count();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut push = |piece: &str| {
        if !cur.is_empty() && len(&cur) + len(piece) > max {
            out.push(std::mem::take(&mut cur));
        }
        cur.push_str(piece);
    };
    for s in sentences(text) {
        if len(s) <= max {
            push(s);
            continue;
        }
        for word in s.split_inclusive(char::is_whitespace) {
            // 没有空格的超长串只能硬切
            let chars: Vec<char> = word.chars().collect();
            for part in chars.chunks(max) {
                push(&part.iter().collect::<String>());
            }
        }
    }
    out.push(cur);
    out.iter().map(|s| s.trim().to_string()).filter(|s| s.chars().any(char::is_alphanumeric)).collect()
}

/// 在句末标点加空白处、换行处切开,切下的各段连起来还是原文
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev = ' ';
    for (i, c) in text.char_indices() {
        if c == '\n' || (c.is_whitespace() && matches!(prev, '.' | '!' | '?' | ';')) {
            let end = i + c.len_utf8();
            out.push(&text[start..end]);
            start = end;
        }
        prev = c;
    }
    out.push(&text[start..]);
    out
}

/// 合成一段。`text` 不应超过 [`MAX_CHUNK`]。
pub async fn synthesize(net: &Net, config: &TtsConfig, text: &str) -> TtsResult {
    let Some(p) = provider(&config.provider) else { return Err(Error::NotConfigured) };
    let key = config.key.trim();
    if key.is_empty() {
        return Err(Error::NotConfigured);
    }
    let voice = Some(config.voice.trim()).filter(|v| !v.is_empty()).unwrap_or(p.default_voice());
    let post = |url: String| net.client().post(url).timeout(net.request_timeout(TTS_TIMEOUT));
    match p.api {
        Api::Azure => {
            let req = post(azure_url(&config.region)?)
                .header("Ocp-Apim-Subscription-Key", key)
                .header("Content-Type", "application/ssml+xml")
                .header("X-Microsoft-OutputFormat", "audio-24khz-96kbitrate-mono-mp3")
                .body(ssml(voice, text));
            let (status, bytes) = net.send_bytes(req).await?;
            parse_azure(status, bytes)
        }
        Api::Google => {
            let req = post(net.url("google_tts", "/v1/text:synthesize")).header("x-goog-api-key", key).json(&google_body(voice, text));
            let (status, reply) = net.send(req).await?;
            parse_google(status, &reply)
        }
    }
}

fn google_body(voice: &str, text: &str) -> Value {
    // 语言是声音名的前两节:en-GB-Neural2-A → en-GB
    let language = voice.splitn(3, '-').take(2).collect::<Vec<_>>().join("-");
    json!({
        "input": { "text": text },
        "voice": { "languageCode": language, "name": voice },
        "audioConfig": { "audioEncoding": "MP3" },
    })
}

/// `audioContent`(base64)
pub fn parse_google(status: u16, reply: &str) -> TtsResult {
    if status == 403 {
        return Err(Error::Rejected("没有权限:请确认已启用 Cloud Text-to-Speech API,并且密钥没有限制它".into()));
    }
    if !(200..300).contains(&status) {
        return Err(status_to_error(status, reply));
    }
    let v: Value = serde_json::from_str(reply).map_err(|e| Error::Parse(e.to_string()))?;
    let s = v["audioContent"].as_str().ok_or_else(|| Error::Parse("回复里没有音频".into()))?;
    audio(base64::engine::general_purpose::STANDARD.decode(s).map_err(|e| Error::Parse(e.to_string()))?)
}

/// Azure 的接口地址。`region` 是区域名(`eastasia`,也认 `East Asia`),
/// 或门户里显示的终结点 `https://eastasia.api.cognitive.microsoft.com/`;本机地址原样用(测试)
fn azure_url(region: &str) -> Result<String, Error> {
    let r = region.trim().trim_end_matches('/');
    if r.is_empty() {
        return Err(Error::Rejected("还没有填写区域".into()));
    }
    if r.starts_with("http://127.0.0.1:") {
        return Ok(format!("{r}/cognitiveservices/v1"));
    }
    let r = r.trim_start_matches("https://");
    let r = r.strip_suffix(".api.cognitive.microsoft.com").or(r.strip_suffix(".tts.speech.microsoft.com")).unwrap_or(r);
    let r: String = r.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    // 会拼进主机名:只许字母和数字
    if !r.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Error::Rejected("区域填得不对,应为 eastasia 这样的名称".into()));
    }
    Ok(format!("https://{r}.tts.speech.microsoft.com/cognitiveservices/v1"))
}

fn ssml(voice: &str, text: &str) -> String {
    let esc = |s: &str| -> String {
        // XML 里不许有控制字符
        let s: String = s.chars().filter(|c| !c.is_control() || c.is_whitespace()).collect();
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "&apos;")
    };
    format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'><voice name='{}'>{}</voice></speak>",
        esc(voice),
        esc(text)
    )
}

/// 正文就是音频;出错时正文常常是空的,按状态码说明
fn parse_azure(status: u16, bytes: Vec<u8>) -> TtsResult {
    match status {
        200 => audio(bytes),
        401 | 403 => Err(Error::Rejected("密钥无效,或者区域和密钥不对应".into())),
        400 => Err(Error::Rejected("请求不被接受,请检查声音的名称".into())),
        429 => Err(Error::Rejected("请求太频繁,或者免费额度用完了".into())),
        _ => Err(crate::status_error(status)),
    }
}

/// 确认拿到的是音频,不是网页或 JSON
fn audio(bytes: Vec<u8>) -> TtsResult {
    match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
        None => Err(Error::Parse("音频是空的".into())),
        Some(b'{' | b'<' | b'[') => Err(Error::Parse("返回的不是音频".into())),
        Some(_) => Ok(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_sentences() {
        assert_eq!(split("One. Two! Three?", 100), ["One. Two! Three?"]);
        assert_eq!(split("One one. Two two. Three.", 10), ["One one.", "Two two.", "Three."]);
        assert_eq!(split("Pi is 3.14 today.", 12), ["Pi is 3.14", "today."], "小数点不是句末");
        assert_eq!(split("aaaaaaaaaa", 4), ["aaaa", "aaaa", "aa"]);
        assert!(split(" \n -- ", 10).is_empty());
        let long = "The quick brown fox jumps over the lazy dog. ".repeat(60);
        let parts = split(&long, MAX_CHUNK);
        assert!(parts.len() > 5 && parts.iter().all(|p| p.chars().count() <= MAX_CHUNK));
        assert_eq!(parts.join(" "), long.trim(), "一个字也不少");
    }

    #[test]
    fn azure() {
        let want = Ok("https://eastasia.tts.speech.microsoft.com/cognitiveservices/v1".to_string());
        for r in ["eastasia", " East Asia ", "https://eastasia.api.cognitive.microsoft.com/", "https://eastasia.tts.speech.microsoft.com"] {
            assert_eq!(azure_url(r), want, "{r}");
        }
        for r in ["", "evil.com/", "a@evil.com", "https://my-speech.cognitiveservices.azure.com/"] {
            assert!(matches!(azure_url(r), Err(Error::Rejected(_))), "{r}");
        }
        let s = ssml("en-GB-SoniaNeural", "A & B <i>don't</i>\u{1}");
        assert!(s.contains("<voice name='en-GB-SoniaNeural'>A &amp; B &lt;i&gt;don&apos;t&lt;/i&gt;</voice>"), "{s}");
        assert_eq!(parse_azure(200, b"ID3".to_vec()), Ok(b"ID3".to_vec()));
        for status in [400, 401, 429] {
            assert!(matches!(parse_azure(status, vec![]), Err(Error::Rejected(_))));
        }
    }

    #[test]
    fn google() {
        let b = google_body("en-GB-Neural2-A", "Hi.");
        assert_eq!(b["voice"], json!({"languageCode": "en-GB", "name": "en-GB-Neural2-A"}));
        assert_eq!((&b["input"]["text"], &b["audioConfig"]["audioEncoding"]), (&json!("Hi."), &json!("MP3")));
        assert_eq!(parse_google(200, r#"{"audioContent":"SUQz"}"#), Ok(b"ID3".to_vec()));
        for bad in ["{}", r#"{"audioContent":"***"}"#, r#"{"audioContent":""}"#, "<html>"] {
            assert!(matches!(parse_google(200, bad), Err(Error::Parse(_))), "{bad}");
        }
        // 2026-12-24 用假密钥实测的回复
        let r = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#;
        assert_eq!(parse_google(400, r), Err(Error::InvalidKey));
        assert!(matches!(parse_google(403, "{}"), Err(Error::Rejected(m)) if m.contains("启用")));
        let r = r#"{"error":{"code":400,"message":"Voice 'x' does not exist."}}"#;
        assert_eq!(parse_google(400, r), Err(Error::Rejected("Voice 'x' does not exist.".into())));
    }

    #[test]
    fn providers() {
        for p in PROVIDERS {
            assert_eq!(provider(p.id), Some(&p));
            assert!(p.default_voice().starts_with("en-US-"));
            assert!(p.key_url.starts_with("https://"));
        }
        assert_eq!(provider("gemini"), None, "去掉的服务");
        assert!(audio(b" {\"error\":1}".to_vec()).is_err());
    }
}
