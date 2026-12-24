//! AI 改句:把用户选中的英文句子交给大模型,按选定的风格改正语法、用词和标点。
//!
//! 支持两类接口:
//! - OpenAI 的 Chat Completions(OpenAI、DeepSeek、Gemini 的兼容接口、用户自填地址的"自定义");
//! - Anthropic 的 Messages(Claude)。
//!
//! 和翻译引擎一样分成"发请求"和纯函数 `parse_*`(状态码 + 正文 → 改好的句子或错误),
//! 后者按各家官方文档里的响应格式写,有单元测试。密钥由界面层从凭据管理器读出后传进来,
//! 这里不存。
//!
//! 弹框和分析页都只发一次请求([`lesson`]):改好的句子和讲解放在同一个 JSON 里回来。
//! 弹框([`Depth::Quick`])要改好的句子和"为什么改";分析页([`Depth::Full`])另要中文意思、
//! 按意思切块、换个说法、值得学的表达。讲解用简体中文,讲实用,不讲考试用的语法术语。

use serde_json::{Value, json};

use crate::{Error, Net};

/// 改句风格
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Style {
    /// 口语
    Casual,
    /// 普通
    #[default]
    Normal,
    /// 书面
    Formal,
    /// 计算机(技术文档、代码注释、提交说明)
    Technical,
}

impl Style {
    pub const ALL: [Style; 4] = [
        Style::Casual,
        Style::Normal,
        Style::Formal,
        Style::Technical,
    ];

    /// 写进设置文件的名字
    pub fn id(self) -> &'static str {
        match self {
            Style::Casual => "casual",
            Style::Normal => "normal",
            Style::Formal => "formal",
            Style::Technical => "technical",
        }
    }

    /// 界面上的名字
    pub fn label(self) -> &'static str {
        match self {
            Style::Casual => "口语",
            Style::Normal => "普通",
            Style::Formal => "书面",
            Style::Technical => "计算机",
        }
    }

    /// 不认识的名字读成"普通"
    pub fn from_id(id: &str) -> Style {
        Style::ALL
            .into_iter()
            .find(|s| s.id() == id)
            .unwrap_or_default()
    }

    fn instruction(self) -> &'static str {
        match self {
            Style::Casual => {
                "Make it sound natural and conversational, the way a native speaker would say it in everyday speech or a chat message. Contractions and common idioms are welcome."
            }
            Style::Normal => {
                "Use clear, natural, neutral English suitable for most everyday writing such as emails and messages."
            }
            Style::Formal => {
                "Use a formal, polished written register suitable for academic papers, business letters and official documents. Avoid contractions and slang."
            }
            Style::Technical => {
                "Use the concise, precise style of software engineering writing: technical documentation, code comments, commit messages, issue reports and API descriptions. Keep identifiers, code, file paths, commands and product names exactly as they are, and use standard technical terminology."
            }
        }
    }
}

/// 给模型的系统提示
pub fn system_prompt(style: Style) -> String {
    format!(
        "You are an expert English editor. The user sends a piece of text they wrote. \
Correct its grammar, spelling, word choice and punctuation, and rewrite awkward phrasing so it reads naturally. \
Keep the original meaning, keep line breaks, and do not add new information. \
If the text is not in English, translate it into natural English. \
Style: {} \
Reply with the corrected text only: no explanation, no quotation marks, no preface.",
        style.instruction()
    )
}

/// 接口的种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// OpenAI 的 `POST <根地址>/chat/completions`
    OpenAi,
    /// Anthropic 的 `POST <根地址>/messages`
    Anthropic,
}

/// 一家 AI 服务
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// 稳定的标识,用在设置文件和凭据名里
    pub id: &'static str,
    pub name: &'static str,
    pub api: Api,
    /// [`crate::Endpoints`] 里的名字;"自定义"没有,用用户填的地址
    pub service: Option<&'static str>,
    /// 默认的模型
    pub default_model: &'static str,
    /// 申请密钥的页面;"自定义"没有
    pub key_url: &'static str,
    /// 设置页里的一句说明
    pub note: &'static str,
}

/// 预设的 AI 服务,顺序固定。
pub const PROVIDERS: [Provider; 5] = [
    Provider {
        id: "openai",
        name: "OpenAI",
        api: Api::OpenAi,
        service: Some("openai"),
        default_model: "gpt-6-luna",
        key_url: "https://platform.openai.com/api-keys",
        note: "按用量付费",
    },
    Provider {
        id: "anthropic",
        name: "Claude(Anthropic)",
        api: Api::Anthropic,
        service: Some("anthropic"),
        default_model: "claude-haiku-5-5",
        key_url: "https://console.anthropic.com/settings/keys",
        note: "按用量付费",
    },
    Provider {
        id: "deepseek",
        name: "DeepSeek",
        api: Api::OpenAi,
        service: Some("deepseek"),
        default_model: "deepseek-flash",
        key_url: "https://platform.deepseek.com/api_keys",
        note: "按用量付费,国内可直接访问",
    },
    Provider {
        id: "gemini",
        name: "Google Gemini",
        api: Api::OpenAi,
        service: Some("gemini"),
        default_model: "gemini-3.6-flash",
        key_url: "https://aistudio.google.com/apikey",
        note: "有免费额度,以官方页面为准",
    },
    Provider {
        id: "custom",
        name: "自定义(OpenAI 兼容)",
        api: Api::OpenAi,
        service: None,
        default_model: "",
        key_url: "",
        note: "填写兼容 OpenAI 接口的根地址,如 https://example.com/v1",
    },
];

/// 按标识找一家
pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// 一次请求用到的配置。密钥由界面层从凭据管理器读出。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AiConfig {
    /// [`Provider::id`]
    pub provider: String,
    pub key: String,
    /// 空时用这一家的默认模型
    pub model: String,
    /// 根地址;空时用这一家的默认地址。"自定义"必填
    pub base_url: String,
}

pub type CorrectResult = Result<String, Error>;

/// 回复最多多少个词元
const MAX_TOKENS: u32 = 4096;
/// 大模型比翻译慢,单个请求的超时单独放宽
const AI_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// 一处修改的说明
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Change {
    /// 原文里的词(新增时为空)
    pub from: String,
    /// 改后的词(删掉时为空)
    pub to: String,
    /// 为什么改(简体中文)
    pub why: String,
}

/// 按意思切开的一块:原文的一段和它在说什么
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chunk {
    pub text: String,
    pub meaning: String,
}

/// 值得学的表达
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Expression {
    pub phrase: String,
    /// 意思(简体中文)
    pub meaning: String,
    /// 什么时候用、为什么值得学(简体中文)
    pub usage: String,
    /// 新的例句(英文,不用原句)
    pub example: String,
}

/// 一次 AI 回复的全部内容。弹框([`Depth::Quick`])只有 `corrected` 和 `changes`;
/// 分析页([`Depth::Full`])六节都有。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lesson {
    /// ① 改好的句子
    pub corrected: String,
    /// ② 中文意思
    pub zh: String,
    /// ③ 为什么改
    pub changes: Vec<Change>,
    /// ④ 按意思切块,以及听、读时的提示
    pub chunks: Vec<Chunk>,
    pub tip: String,
    /// ⑤ 换个说法:说话时、写文章时
    pub spoken: String,
    pub written: String,
    /// ⑥ 值得学的表达
    pub expressions: Vec<Expression>,
}

pub type LessonResult = Result<Lesson, Error>;

/// 要多少内容
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// 弹框:改好的句子和为什么改
    Quick,
    /// 分析页:六节全有
    Full,
}

impl Depth {
    pub fn id(self) -> &'static str {
        match self {
            Depth::Quick => "quick",
            Depth::Full => "full",
        }
    }
}

/// "为什么改"的写法要求(两种深度共用)
const WHY_RULES: &str = "\"changes\" lists every edit from the user's text to \"corrected\" in reading order, one item per edit: \
\"from\" is the exact words in the user's text (empty for an insertion), \"to\" is the exact words in \"corrected\" (empty for a deletion), \
\"why\" is one or two short sentences in Simplified Chinese saying, in plain practical terms, why a native speaker would say it this way \
(what sounds wrong, unclear or unnatural, and what the change does for the listener or reader). \
Do not lecture with grammar terminology such as subject, predicate, object or clause names; mention a term only when it truly helps. \
If the text is not English (so \"corrected\" is a translation) or nothing needed changing, \"changes\" is [].";

/// 一次请求的系统提示:改句的要求 + 回复的 JSON 格式
pub fn lesson_prompt(style: Style, depth: Depth) -> String {
    let base = format!(
        "You are an expert English editor and a practical English coach for Chinese-speaking learners. \
The user sends a piece of text. Correct its grammar, spelling, word choice and punctuation, and fix awkward phrasing so it reads naturally. \
Keep the original meaning and line breaks, and do not add new information. If the text is not in English, translate it into natural English. \
Style of the corrected text: {} \
Reply with one JSON object only, with no code fence and no other text.",
        style.instruction()
    );
    match depth {
        Depth::Quick => format!(
            "{base} Shape: {{\"corrected\":\"...\",\"changes\":[{{\"from\":\"...\",\"to\":\"...\",\"why\":\"...\"}}]}}. \
\"corrected\" is the corrected text. {WHY_RULES}"
        ),
        Depth::Full => format!(
            "{base} The goal is to help the learner actually use English in listening, speaking, reading and writing, not to pass exams. \
Shape: {{\"corrected\":\"...\",\"zh\":\"...\",\"changes\":[{{\"from\":\"...\",\"to\":\"...\",\"why\":\"...\"}}],\
\"chunks\":[{{\"text\":\"...\",\"meaning\":\"...\"}}],\"tip\":\"...\",\"spoken\":\"...\",\"written\":\"...\",\
\"expressions\":[{{\"phrase\":\"...\",\"meaning\":\"...\",\"usage\":\"...\",\"example\":\"...\"}}]}}. \
\"corrected\" is the corrected text. \"zh\" is a natural Simplified Chinese translation of \"corrected\". {WHY_RULES} \
\"chunks\" splits \"corrected\" into its meaning units in order, the way a fluent listener groups it; each \"text\" is copied exactly from \"corrected\" \
and \"meaning\" says in Simplified Chinese what that unit does in the message (for example: the main point, the reason, an example). \
\"tip\" is one or two sentences in Simplified Chinese on how to follow this sentence when listening or reading: what to catch first and which words signal what comes next. \
Avoid grammar terminology in \"chunks\" and \"tip\"; use a term only when it truly helps. \
\"spoken\" is how a native speaker would naturally say the same thing in conversation; \"written\" is how they would write it. \
\"expressions\" lists 3 to 6 expressions worth learning from this text, chosen for real-world value: common, transferable phrases and collocations \
a learner will meet again in news, work, conversation or writing. Prefer the idiomatic form when the text used an unnatural one (for example teach \
\"hold someone accountable\" rather than \"have accountability\"). Skip filler words, repetitions, slang or regional phrases a learner should not copy, \
and trivially basic words. For each: \"phrase\" in English, \"meaning\" in Simplified Chinese, \"usage\" in Simplified Chinese saying when to use it \
and why it is worth learning, \"example\" a new natural English sentence that is not taken from the text."
        ),
    }
}

/// 从模型的回复里取出内容。回复外面可能包了代码块或多了几句话:取第一个 `{` 到最后一个 `}`。
/// 弹框的回复里完全没有 JSON 时(模型没照格式回),把整段当作改好的句子。
pub fn parse_lesson(reply: &str, depth: Depth) -> LessonResult {
    let json = match (reply.find('{'), reply.rfind('}')) {
        (Some(a), Some(b)) if a < b => serde_json::from_str::<Value>(&reply[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json.filter(Value::is_object) else {
        let t = tidy(reply);
        return match depth {
            Depth::Quick if !t.is_empty() => Ok(Lesson {
                corrected: t,
                ..Lesson::default()
            }),
            _ => Err(Error::Parse("回复不是 JSON".into())),
        };
    };
    let text = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let corrected = tidy(&text(&v["corrected"]));
    if corrected.is_empty() {
        return Err(Error::Parse("回复里没有改好的句子".into()));
    }
    let changes = list(&v["changes"])
        .iter()
        .map(|c| Change {
            from: text(&c["from"]),
            to: text(&c["to"]),
            why: text(&c["why"]),
        })
        .filter(|c| !(c.from.is_empty() && c.to.is_empty()) && c.from != c.to)
        .collect();
    let chunks = list(&v["chunks"])
        .iter()
        .map(|c| Chunk {
            text: text(&c["text"]),
            meaning: text(&c["meaning"]),
        })
        .filter(|c| !c.text.is_empty())
        .collect();
    let expressions = list(&v["expressions"])
        .iter()
        .map(|e| Expression {
            phrase: text(&e["phrase"]),
            meaning: text(&e["meaning"]),
            usage: text(&e["usage"]),
            example: text(&e["example"]),
        })
        .filter(|e| !e.phrase.is_empty())
        .collect();
    Ok(Lesson {
        corrected,
        zh: text(&v["zh"]),
        changes,
        chunks,
        tip: text(&v["tip"]),
        spoken: text(&v["spoken"]),
        written: text(&v["written"]),
        expressions,
    })
}

impl Lesson {
    /// 存进本地缓存用的 JSON(与模型回复的格式相同,读回来用 [`parse_lesson`])
    pub fn to_json(&self) -> String {
        json!({
            "corrected": self.corrected,
            "zh": self.zh,
            "changes": self.changes.iter().map(|c| json!({"from": c.from, "to": c.to, "why": c.why})).collect::<Vec<_>>(),
            "chunks": self.chunks.iter().map(|c| json!({"text": c.text, "meaning": c.meaning})).collect::<Vec<_>>(),
            "tip": self.tip,
            "spoken": self.spoken,
            "written": self.written,
            "expressions": self.expressions.iter().map(|e| json!({"phrase": e.phrase, "meaning": e.meaning, "usage": e.usage, "example": e.example})).collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// 请求一次改句(只要改好的句子;设置页的"测试"用)。
pub async fn correct(net: &Net, config: &AiConfig, text: &str, style: Style) -> CorrectResult {
    chat(net, config, &system_prompt(style), text).await
}

/// 一次请求拿到改句和讲解:弹框要改好的句子和为什么改,分析页要六节全部
pub async fn lesson(
    net: &Net,
    config: &AiConfig,
    text: &str,
    style: Style,
    depth: Depth,
) -> LessonResult {
    let reply = chat(net, config, &lesson_prompt(style, depth), text).await?;
    parse_lesson(&reply, depth)
}

/// 发一次对话:系统提示 + 一条用户消息,回复的文字
async fn chat(net: &Net, config: &AiConfig, system: &str, text: &str) -> CorrectResult {
    chat_with(net, config, system, text, MAX_TOKENS, AI_TIMEOUT).await
}

/// 关掉思考(推理)用的请求参数。只对认得的接口加:DeepSeek 官方用 `thinking`,
/// OpenRouter 用 `reasoning`(`effort: none`);别的兼容接口不认识这些参数,不加
fn no_thinking(provider: &str, base: &str) -> Option<(&'static str, Value)> {
    let base = base.to_ascii_lowercase();
    if provider == "deepseek" || base.contains("api.deepseek.com") {
        Some(("thinking", json!({"type": "disabled"})))
    } else if base.contains("openrouter.ai") {
        Some(("reasoning", json!({"effort": "none"})))
    } else {
        None
    }
}

/// 同 [`chat`],另给回复的词元上限(Anthropic 必填)和单个请求的超时(阅读页的文章用)
pub(crate) async fn chat_with(
    net: &Net,
    config: &AiConfig,
    system: &str,
    text: &str,
    max_tokens: u32,
    timeout: std::time::Duration,
) -> CorrectResult {
    let Some(p) = provider(&config.provider) else {
        return Err(Error::NotConfigured);
    };
    let key = config.key.trim();
    if key.is_empty() {
        return Err(Error::NotConfigured);
    }
    let model = if config.model.trim().is_empty() {
        p.default_model
    } else {
        config.model.trim()
    };
    if model.is_empty() {
        return Err(Error::Rejected("还没有填写模型名".into()));
    }
    let base = config.base_url.trim().trim_end_matches('/');
    let base = if !base.is_empty() {
        base.to_string()
    } else if let Some(service) = p.service {
        net.url(service, "")
    } else {
        return Err(Error::Rejected("还没有填写接口地址".into()));
    };
    match p.api {
        Api::OpenAi => {
            let mut body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": system },
                    { "role": "user", "content": text },
                ],
            });
            // 长回复(阅读页的文章)才写上限:有的兼容接口默认只给 4096 个词元。
            // OpenAI 自家的新模型只认 max_completion_tokens
            if max_tokens > MAX_TOKENS {
                let name = if p.id == "openai" { "max_completion_tokens" } else { "max_tokens" };
                body[name] = json!(max_tokens);
            }
            // 关掉思考:思考既慢(改句可能超过 45 秒),又和正文共用回复的长度上限(文章会写不完)
            let off = no_thinking(p.id, &base);
            if let Some((name, value)) = &off {
                body[*name] = value.clone();
            }
            let send = |body: &Value| {
                net.client()
                    .post(format!("{base}/chat/completions"))
                    .timeout(net.request_timeout(timeout))
                    .bearer_auth(key)
                    .json(body)
            };
            let (mut status, mut reply) = net.send(send(&body)).await?;
            // 有的模型不许关思考,会拒绝这一项:去掉再发一次
            if let Some((name, _)) = off
                && status == 400
            {
                if let Some(o) = body.as_object_mut() {
                    o.remove(name);
                }
                (status, reply) = net.send(send(&body)).await?;
            }
            parse_openai(status, &reply)
        }
        Api::Anthropic => {
            let body = json!({
                "model": model,
                "max_tokens": max_tokens,
                "system": system,
                "messages": [ { "role": "user", "content": text } ],
            });
            let req = net
                .client()
                .post(format!("{base}/messages"))
                .timeout(net.request_timeout(timeout))
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .json(&body);
            let (status, body) = net.send(req).await?;
            parse_anthropic(status, &body)
        }
    }
}

/// 错误正文里的说明(`error.message`,或者 `error` 本身是字符串)
fn error_message(v: &Value) -> String {
    let e = &v["error"];
    let msg = e["message"]
        .as_str()
        .or_else(|| e.as_str())
        .or_else(|| v["message"].as_str())
        .unwrap_or_default();
    msg.chars().take(200).collect()
}

/// 各家共用的出错判断(语音合成 `tts` 也用)
pub(crate) fn status_to_error(status: u16, body: &str) -> Error {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let msg = error_message(&v);
    let lower = format!(
        "{} {}",
        v["error"]["code"].as_str().unwrap_or_default(),
        v["error"]["type"].as_str().unwrap_or_default()
    ) + " "
        + &msg.to_lowercase();
    let quota = lower.contains("insufficient_quota")
        || lower.contains("quota")
        || lower.contains("credit balance")
        || lower.contains("insufficient balance")
        || lower.contains("billing");
    match status {
        401 | 403 => Error::InvalidKey,
        402 => Error::QuotaExceeded,
        429 if quota => Error::QuotaExceeded,
        400 if quota => Error::QuotaExceeded,
        400 if lower.contains("api key") || lower.contains("api_key") => Error::InvalidKey,
        400 | 404 | 422 => Error::Rejected(if msg.is_empty() {
            format!("服务器返回 {status}")
        } else {
            msg
        }),
        _ => crate::status_error(status),
    }
}

/// 去掉模型有时多加的外层引号或代码块
pub fn tidy(text: &str) -> String {
    let mut t = text.trim();
    if let Some(rest) = t.strip_prefix("```") {
        // 去掉第一行(可能是语言名)和结尾的 ```
        let rest = rest.split_once('\n').map(|(_, r)| r).unwrap_or(rest);
        t = rest.trim_end().strip_suffix("```").unwrap_or(rest).trim();
    }
    for (open, close) in [('"', '"'), ('\u{201c}', '\u{201d}')] {
        if t.len() >= 2
            && t.starts_with(open)
            && t.ends_with(close)
            && !t[open.len_utf8()..t.len() - close.len_utf8()].contains(close)
        {
            t = &t[open.len_utf8()..t.len() - close.len_utf8()];
        }
    }
    t.trim().to_string()
}

/// OpenAI Chat Completions 的响应:`choices[0].message.content`
pub fn parse_openai(status: u16, body: &str) -> CorrectResult {
    if !(200..300).contains(&status) {
        return Err(status_to_error(status, body));
    }
    let v: Value = serde_json::from_str(body).map_err(|e| Error::Parse(e.to_string()))?;
    // 达到长度上限:半截的句子不能拿去替换
    if v["choices"][0]["finish_reason"] == "length" {
        return Err(if used_thinking(&v) { Error::Thinking } else { Error::Incomplete });
    }
    let content = &v["choices"][0]["message"]["content"];
    let text = match content {
        Value::String(s) => s.clone(),
        // 少数兼容接口把内容拆成若干段
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<String>(),
        _ => return Err(Error::Parse("缺少 choices[0].message.content".into())),
    };
    let text = tidy(&text);
    if text.is_empty() {
        Err(Error::Parse("回复是空的".into()))
    } else {
        Ok(text)
    }
}

/// 被截断的回复是不是大半用在了思考上:看用量里的 `reasoning_tokens`(至少占一半),
/// 没有用量时看回复里有没有思考的文字(`reasoning` / `reasoning_content`)
fn used_thinking(v: &Value) -> bool {
    let usage = &v["usage"];
    if let (Some(think), Some(all)) =
        (usage["completion_tokens_details"]["reasoning_tokens"].as_u64(), usage["completion_tokens"].as_u64())
    {
        return think > 0 && think * 2 >= all;
    }
    let msg = &v["choices"][0]["message"];
    ["reasoning", "reasoning_content"].iter().any(|k| msg[*k].as_str().is_some_and(|s| !s.trim().is_empty()))
}

/// Anthropic Messages 的响应:`content` 里各个 `type = "text"` 的段
pub fn parse_anthropic(status: u16, body: &str) -> CorrectResult {
    if status == 529 {
        return Err(Error::Network("服务器繁忙,稍后再试".into()));
    }
    if !(200..300).contains(&status) {
        return Err(status_to_error(status, body));
    }
    let v: Value = serde_json::from_str(body).map_err(|e| Error::Parse(e.to_string()))?;
    if v["stop_reason"] == "max_tokens" {
        return Err(Error::Incomplete);
    }
    let Some(parts) = v["content"].as_array() else {
        return Err(Error::Parse("缺少 content".into()));
    };
    let text: String = parts
        .iter()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect();
    let text = tidy(&text);
    if text.is_empty() {
        Err(Error::Parse("回复是空的".into()))
    } else {
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles() {
        for s in Style::ALL {
            assert_eq!(Style::from_id(s.id()), s);
            assert!(system_prompt(s).contains(s.instruction()));
        }
        assert_eq!(Style::from_id("x"), Style::Normal);
    }

    #[test]
    fn providers() {
        for p in PROVIDERS {
            assert_eq!(provider(p.id), Some(&p));
            if let Some(s) = p.service {
                assert!(crate::Endpoints::default().get(s).is_some(), "{s}");
            }
        }
        assert!(provider("x").is_none());
    }

    #[test]
    fn openai_ok() {
        let body = r#"{"choices":[{"index":0,"message":{"role":"assistant","content":"\"I went to school yesterday.\""}}]}"#;
        assert_eq!(
            parse_openai(200, body),
            Ok("I went to school yesterday.".into())
        );
        let parts = r#"{"choices":[{"message":{"content":[{"type":"text","text":"Hi "},{"type":"text","text":"there."}]}}]}"#;
        assert_eq!(parse_openai(200, parts), Ok("Hi there.".into()));
        assert!(matches!(
            parse_openai(200, r#"{"choices":[]}"#),
            Err(Error::Parse(_))
        ));
        assert!(matches!(parse_openai(200, "<html>"), Err(Error::Parse(_))));
        let cut = r#"{"choices":[{"finish_reason":"length","message":{"content":"I went to"}}]}"#;
        assert_eq!(parse_openai(200, cut), Err(Error::Incomplete));
        // 截断而且大半用在思考上:用量里的 reasoning_tokens,或回复里的思考文字
        let think = r#"{"choices":[{"finish_reason":"length","message":{"content":""}}],
            "usage":{"completion_tokens":8192,"completion_tokens_details":{"reasoning_tokens":8000}}}"#;
        assert_eq!(parse_openai(200, think), Err(Error::Thinking));
        let little = r#"{"choices":[{"finish_reason":"length","message":{"content":"I went"}}],
            "usage":{"completion_tokens":8192,"completion_tokens_details":{"reasoning_tokens":100}}}"#;
        assert_eq!(parse_openai(200, little), Err(Error::Incomplete));
        let text = r#"{"choices":[{"finish_reason":"length","message":{"content":"","reasoning":"Let me think"}}]}"#;
        assert_eq!(parse_openai(200, text), Err(Error::Thinking));
    }

    #[test]
    fn no_thinking_params() {
        assert_eq!(no_thinking("deepseek", "").map(|t| t.0), Some("thinking"));
        assert_eq!(no_thinking("custom", "https://api.deepseek.com/v1").map(|t| t.0), Some("thinking"));
        let (name, v) = no_thinking("custom", "https://OpenRouter.ai/api/v1").unwrap();
        assert_eq!((name, v), ("reasoning", json!({"effort": "none"})));
        assert_eq!(no_thinking("custom", "https://example.com/v1"), None);
        assert_eq!(no_thinking("openai", "https://api.openai.com/v1"), None);
    }

    #[test]
    fn openai_errors() {
        let e = |s, b: &str| parse_openai(s, b).unwrap_err();
        assert_eq!(
            e(
                401,
                r#"{"error":{"message":"Incorrect API key provided","code":"invalid_api_key"}}"#
            ),
            Error::InvalidKey
        );
        assert_eq!(
            e(
                429,
                r#"{"error":{"message":"You exceeded your current quota","type":"insufficient_quota"}}"#
            ),
            Error::QuotaExceeded
        );
        assert_eq!(
            e(429, r#"{"error":{"message":"Rate limit reached"}}"#),
            Error::Network("请求太频繁,稍后再试".into())
        );
        assert_eq!(
            e(402, r#"{"error":{"message":"Insufficient Balance"}}"#),
            Error::QuotaExceeded
        );
        assert_eq!(
            e(
                404,
                r#"{"error":{"message":"The model `gpt-x` does not exist"}}"#
            ),
            Error::Rejected("The model `gpt-x` does not exist".into())
        );
        assert_eq!(
            e(400, r#"[{"error":{"message":"API key not valid."}}]"#),
            Error::Rejected("服务器返回 400".into())
        );
        assert_eq!(
            e(
                400,
                r#"{"error":{"message":"API key not valid. Please pass a valid API key."}}"#
            ),
            Error::InvalidKey
        );
        assert_eq!(e(503, ""), Error::Network("服务器返回 503".into()));
    }

    #[test]
    fn anthropic() {
        let ok = r#"{"content":[{"type":"text","text":"It works."}],"stop_reason":"end_turn"}"#;
        assert_eq!(parse_anthropic(200, ok), Ok("It works.".into()));
        let e = |s, b: &str| parse_anthropic(s, b).unwrap_err();
        assert_eq!(
            e(
                401,
                r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#
            ),
            Error::InvalidKey
        );
        assert_eq!(
            e(
                400,
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#
            ),
            Error::QuotaExceeded
        );
        assert_eq!(e(529, ""), Error::Network("服务器繁忙,稍后再试".into()));
        assert!(matches!(
            parse_anthropic(200, r#"{"content":[]}"#),
            Err(Error::Parse(_))
        ));
        let cut = r#"{"content":[{"type":"text","text":"I went to"}],"stop_reason":"max_tokens"}"#;
        assert_eq!(parse_anthropic(200, cut), Err(Error::Incomplete));
    }

    #[test]
    fn lesson_parse() {
        let r = r#"```json
{"corrected":"I have an apple.","zh":"我有一个苹果。",
 "changes":[{"from":"has","to":"have","why":"说自己用 have"},{"from":"","to":"an","why":"apple 前用 an"},{"from":"x","to":"x","why":"没改"}],
 "chunks":[{"text":"I have","meaning":"我有"},{"text":"","meaning":"空的去掉"}],"tip":["先听动词"],
 "spoken":"I've got an apple.","written":"I have an apple.",
 "expressions":[{"phrase":"have got","meaning":"有","usage":"口语","example":"I've got time."},{"phrase":""}]}
```"#;
        let l = parse_lesson(r, Depth::Full).unwrap();
        assert_eq!(l.corrected, "I have an apple.");
        assert_eq!(l.zh, "我有一个苹果。");
        assert_eq!(l.changes.len(), 2);
        assert_eq!(l.changes[0], Change { from: "has".into(), to: "have".into(), why: "说自己用 have".into() });
        assert_eq!(l.changes[1].from, "");
        assert_eq!(l.chunks.len(), 1);
        assert_eq!(l.tip, "先听动词");
        assert_eq!(l.expressions.len(), 1);
        assert_eq!(l.expressions[0].example, "I've got time.");
        // 存进缓存再读回来不变
        assert_eq!(parse_lesson(&l.to_json(), Depth::Full), Ok(l));
        // 弹框:只有改句和为什么改
        let q = parse_lesson(r#"{"corrected":"\"Hi.\"","changes":[]}"#, Depth::Quick).unwrap();
        assert_eq!((q.corrected.as_str(), q.changes.len(), q.zh.as_str()), ("Hi.", 0, ""));
        // 没照格式回:弹框把整段当改好的句子,分析页出错
        assert_eq!(parse_lesson("Hello there.", Depth::Quick).unwrap().corrected, "Hello there.");
        assert!(matches!(parse_lesson("Hello there.", Depth::Full), Err(Error::Parse(_))));
        assert!(matches!(parse_lesson(r#"{"a":1}"#, Depth::Quick), Err(Error::Parse(_))));
        assert!(matches!(parse_lesson("", Depth::Quick), Err(Error::Parse(_))));
        // 提示词
        let full = lesson_prompt(Style::Formal, Depth::Full);
        assert!(full.contains("formal, polished") && full.contains("\"expressions\"") && full.contains("Simplified Chinese"));
        let quick = lesson_prompt(Style::Normal, Depth::Quick);
        assert!(quick.contains("\"changes\"") && !quick.contains("\"chunks\""));
    }

    #[test]
    fn tidy_wrappers() {
        assert_eq!(tidy("  ```text\nHello world.\n```  "), "Hello world.");
        assert_eq!(tidy("\u{201c}Hi.\u{201d}"), "Hi.");
        assert_eq!(tidy("\"a\" and \"b\""), "\"a\" and \"b\"");
        assert_eq!(tidy("Line 1\nLine 2"), "Line 1\nLine 2");
    }
}
