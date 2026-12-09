//! 阅读页(第 16 阶段):让 AI 用用户的生词写一篇英文文章,以及把超纲词换简单。
//!
//! 用"设置 · AI 改句"里选用的服务([`crate::ai::AiConfig`]),一次请求回一个 JSON:标题、段落、
//! 生词表、可选的中文翻译。纯函数 [`article_prompt`]、[`simplify_prompt`]、[`parse_article`] 有单元测试。
//! 写得好不好由界面层按词频表核对(`reading::check`),这里只管请求和解析。

use serde_json::{Value, json};

use crate::ai::{AiConfig, chat_with, tidy};
use crate::{Error, Net};

/// 文章的回复上限(词元):1200 词的文章加中文翻译约 4000
pub const MAX_TOKENS: u32 = 8192;
/// 写一篇文章比改句慢得多
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(150);

/// 文章风格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Genre {
    /// 写进设置文件的名字
    pub id: &'static str,
    /// 界面上的名字
    pub label: &'static str,
    /// 给模型的说明
    pub brief: &'static str,
}

/// 预设的风格,顺序即界面上的顺序(验收文档 D9)
pub const GENRES: [Genre; 16] = [
    Genre { id: "romance", label: "爱情故事", brief: "a romance story with characters, feelings and a satisfying ending" },
    Genre { id: "adventure", label: "冒险故事", brief: "an adventure story with a journey, danger and a brave decision" },
    Genre {
        id: "xianxia",
        label: "修仙故事",
        brief: "a Chinese xianxia (immortal cultivation) story: a young cultivator, sects, spiritual energy (qi), breakthroughs and a mentor; use English names or pinyin for people and places, and explain any special term through the story itself",
    },
    Genre { id: "mystery", label: "悬疑推理", brief: "a mystery story with clues, a puzzle and a clever solution at the end" },
    Genre { id: "scifi", label: "科幻故事", brief: "a science fiction story about future technology, space or AI" },
    Genre { id: "fantasy", label: "奇幻故事", brief: "a fantasy story with magic, strange creatures and another world" },
    Genre { id: "campus", label: "校园生活", brief: "a story about student life at school or university: classes, friends, exams and clubs" },
    Genre { id: "workplace", label: "职场故事", brief: "a story about office life: a project, colleagues, a boss and a problem to solve" },
    Genre {
        id: "social",
        label: "社媒贴文",
        brief: "a social media thread: one main post written in a casual first-person voice, followed by several short replies from other users, each reply as its own paragraph starting with a made-up @username and a colon",
    },
    Genre { id: "news", label: "新闻报道", brief: "a news report about a made-up but realistic event, with a clear headline-style title, facts, and a quote" },
    Genre {
        id: "dialogue",
        label: "日常对话",
        brief: "an everyday conversation between two or three people; each line is its own paragraph and starts with the speaker's name and a colon",
    },
    Genre { id: "science", label: "科普短文", brief: "a popular science article that explains one interesting fact or phenomenon with simple examples" },
    Genre { id: "fable", label: "童话寓言", brief: "a fable or fairy tale with animals or simple characters and a clear lesson at the end" },
    Genre { id: "humor", label: "幽默故事", brief: "a funny short story with a misunderstanding and a surprising punchline" },
    Genre { id: "history", label: "历史故事", brief: "a story set in a real historical period, told through ordinary people's eyes" },
    Genre { id: "travel", label: "旅行见闻", brief: "a first-person travel diary about visiting a city or a natural place" },
];

/// 默认的风格
pub const DEFAULT_GENRE: &str = "adventure";

/// 按名字找风格;不认识的用默认的
pub fn genre(id: &str) -> &'static Genre {
    GENRES
        .iter()
        .find(|g| g.id == id)
        .or_else(|| GENRES.iter().find(|g| g.id == DEFAULT_GENRE))
        .unwrap_or(&GENRES[0])
}

/// 情节提示最多多少字
pub const MAX_TOPIC_CHARS: usize = 200;

/// 一次写文章的要求
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// [`Genre::id`]
    pub genre: String,
    /// 情节提示(可空)
    pub topic: String,
    /// 大约多少词
    pub length: u32,
    /// 读者的词汇量和 CEFR 等级
    pub vocab: u32,
    pub cefr: String,
    /// 目标生词(词或词组)
    pub targets: Vec<String>,
    /// 每个目标生词出现几次
    pub reps: u32,
    /// 生词百分比(给模型参考)
    pub percent: u8,
    /// 要不要中文翻译
    pub with_zh: bool,
}

/// 生词表的一项
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Gloss {
    pub word: String,
    /// 在文中的意思(简体中文)
    pub zh: String,
    /// 一句用法说明(简体中文)
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Article {
    pub title: String,
    pub paragraphs: Vec<String>,
    pub glossary: Vec<Gloss>,
    /// 中文翻译,与段落一一对应(没要时为空;段数可能对不上)
    pub zh: Vec<String>,
}

pub type ArticleResult = Result<Article, Error>;

/// 回复的格式说明(写文章和换简单词共用)
fn shape(with_zh: bool) -> String {
    let zh = if with_zh {
        ",\"zh\":[\"...\"]}. \"zh\" is a natural Simplified Chinese translation, one item per paragraph in the same order."
    } else {
        "}."
    };
    format!(
        "Reply with one JSON object only, with no code fence and no other text. Shape: \
{{\"title\":\"...\",\"paragraphs\":[\"...\"],\"glossary\":[{{\"word\":\"...\",\"zh\":\"...\",\"note\":\"...\"}}]{zh} \
\"paragraphs\" holds the text, one string per paragraph, with no markdown. \
\"glossary\" has one item for every target word, in the given order: \"word\" is the target word as given, \
\"zh\" is its meaning as used in this text in Simplified Chinese (a few words), \
\"note\" is one short sentence in Simplified Chinese on how the word is typically used."
    )
}

/// 写文章的系统提示(验收文档 D12)
pub fn article_prompt(req: &Request) -> String {
    let g = genre(&req.genre);
    format!(
        "You write graded reading texts for Chinese-speaking learners of English. \
The reader knows roughly the {vocab} most common English words (about CEFR {cefr}). \
Write one original piece in English: {brief}. Length: about {len} words (within 10%). \
Vocabulary rule: apart from the target words, use only common words that a learner who knows the {vocab} most common English words already knows; \
when in doubt, choose the simpler word. Keep sentence length and grammar at the same level. Names of people and places are fine. \
Target words: the user gives a list of words the reader is learning. Use every target word about {reps} times (inflected forms are fine), \
spread through the text, in contexts that make the meaning easy to guess. Do not explain, define, translate, bold or list the target words inside the text. \
About {pct}% of the running words should be words the reader does not know, and those should be the target words. \
Make it interesting to read: a clear beginning, middle and end, concrete details, and natural English. Give it a short title. {shape}",
        vocab = req.vocab,
        cefr = req.cefr,
        brief = g.brief,
        len = req.length,
        reps = req.reps.max(1),
        pct = req.percent,
        shape = shape(req.with_zh),
    )
}

/// 写文章的用户消息:目标生词和情节提示
pub fn article_user(req: &Request) -> String {
    let mut s = format!("Target words: {}", req.targets.join(", "));
    let topic = req.topic.trim();
    if !topic.is_empty() {
        let topic: String = topic.chars().take(MAX_TOPIC_CHARS).collect();
        s.push_str(&format!("\nStory idea from the reader (may be in Chinese; follow it): {topic}"));
    }
    s
}

/// 换简单词的系统提示(验收文档 D14)
pub fn simplify_prompt(req: &Request) -> String {
    format!(
        "You edit graded reading texts for Chinese-speaking learners of English. \
The reader knows roughly the {vocab} most common English words (about CEFR {cefr}). \
The user sends a JSON object with a text and a list of words that are too difficult for this reader. \
Replace each too-difficult word with a simpler common word or a short simple phrase that the reader knows, keeping the meaning, the story and the style. \
Change nothing else. Never change or remove the target words, which the reader is learning on purpose. Keep the same paragraphs. {shape}",
        vocab = req.vocab,
        cefr = req.cefr,
        shape = shape(req.with_zh),
    )
}

/// 换简单词的用户消息
pub fn simplify_user(req: &Request, article: &Article, hard: &[String]) -> String {
    json!({
        "title": article.title,
        "paragraphs": article.paragraphs,
        "target_words": req.targets,
        "too_difficult": hard,
    })
    .to_string()
}

/// 从模型的回复里取出文章:取第一个 `{` 到最后一个 `}`
pub fn parse_article(reply: &str) -> ArticleResult {
    let reply = tidy(reply);
    let v = match (reply.find('{'), reply.rfind('}')) {
        (Some(a), Some(b)) if a < b => serde_json::from_str::<Value>(&reply[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = v.filter(Value::is_object) else {
        return Err(Error::Parse("回复不是 JSON".into()));
    };
    let text = |v: &Value| v.as_str().map(str::trim).unwrap_or_default().to_string();
    // 段落:字符串数组;有的模型给一整段字符串,按空行切开
    let paras = |v: &Value| -> Vec<String> {
        match v {
            Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
            Value::String(s) => s.split("\n\n").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    };
    let paragraphs = paras(&v["paragraphs"]);
    if paragraphs.is_empty() {
        return Err(Error::Parse("回复里没有文章".into()));
    }
    let glossary = v["glossary"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|g| Gloss { word: text(&g["word"]), zh: text(&g["zh"]), note: text(&g["note"]) })
                .filter(|g| !g.word.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Ok(Article { title: text(&v["title"]), paragraphs, glossary, zh: paras(&v["zh"]) })
}

impl Article {
    /// 存进历史用的 JSON(与模型回复的格式相同,读回来用 [`parse_article`])
    pub fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "paragraphs": self.paragraphs,
            "glossary": self.glossary.iter().map(|g| json!({"word": g.word, "zh": g.zh, "note": g.note})).collect::<Vec<_>>(),
            "zh": self.zh,
        })
    }

    /// 词数(粗略:按空白切)
    pub fn words(&self) -> usize {
        self.paragraphs.iter().map(|p| p.split_whitespace().count()).sum()
    }
}

/// 模型关不掉思考、思考用完了 [`MAX_TOKENS`] 时,再发一次用的上限
pub const THINKING_MAX_TOKENS: u32 = 32768;

/// 发一次;回复长度被思考用完时(`Error::Thinking`)放宽上限再发一次
async fn ask(net: &Net, config: &AiConfig, system: &str, user: &str) -> ArticleResult {
    let reply = match chat_with(net, config, system, user, MAX_TOKENS, TIMEOUT).await {
        Err(Error::Thinking) => chat_with(net, config, system, user, THINKING_MAX_TOKENS, TIMEOUT).await?,
        r => r?,
    };
    parse_article(&reply)
}

/// 写一篇文章
pub async fn write(net: &Net, config: &AiConfig, req: &Request) -> ArticleResult {
    ask(net, config, &article_prompt(req), &article_user(req)).await
}

/// 把 `hard` 里的词换简单
pub async fn simplify(net: &Net, config: &AiConfig, req: &Request, article: &Article, hard: &[String]) -> ArticleResult {
    ask(net, config, &simplify_prompt(req), &simplify_user(req, article, hard)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> Request {
        Request {
            genre: "xianxia".into(),
            topic: "主角是一个厨师".into(),
            length: 300,
            vocab: 4200,
            cefr: "B2".into(),
            targets: vec!["serene".into(), "give up".into()],
            reps: 2,
            percent: 2,
            with_zh: false,
        }
    }

    #[test]
    fn genres() {
        assert_eq!(GENRES.len(), 16);
        let ids: std::collections::HashSet<_> = GENRES.iter().map(|g| g.id).collect();
        assert_eq!(ids.len(), GENRES.len());
        assert_eq!(genre("xianxia").label, "修仙故事");
        assert_eq!(genre("nope").id, DEFAULT_GENRE);
        for want in ["爱情故事", "冒险故事", "修仙故事", "社媒贴文"] {
            assert!(GENRES.iter().any(|g| g.label == want), "{want}");
        }
    }

    #[test]
    fn stage16_a09_prompts() {
        let r = req();
        let p = article_prompt(&r);
        for want in ["xianxia", "about 300 words", "4200 most common", "CEFR B2", "about 2 times", "About 2%", "\"paragraphs\"", "\"glossary\""] {
            assert!(p.contains(want), "缺 {want}:{p}");
        }
        assert!(!p.contains("\"zh\":["), "不要中文时没有 zh");
        let u = article_user(&r);
        assert!(u.contains("Target words: serene, give up") && u.contains("主角是一个厨师"), "{u}");
        let mut z = r.clone();
        z.with_zh = true;
        z.topic = "  ".into();
        assert!(article_prompt(&z).contains("\"zh\":[\"...\"]"));
        assert!(!article_user(&z).contains("Story idea"));
        // 情节提示截到 200 字
        z.topic = "长".repeat(500);
        assert_eq!(article_user(&z).matches('长').count(), MAX_TOPIC_CHARS);
        let s = simplify_prompt(&r);
        assert!(s.contains("Never change or remove the target words") && s.contains("4200"));
        let a = Article { title: "T".into(), paragraphs: vec!["A b.".into()], ..Default::default() };
        let u: Value = serde_json::from_str(&simplify_user(&r, &a, &["tranquil".into()])).unwrap();
        assert_eq!(u["too_difficult"], json!(["tranquil"]));
        assert_eq!(u["target_words"], json!(["serene", "give up"]));
    }

    #[test]
    fn stage16_a10_parse() {
        let ok = r#"{"title":" The Cook ","paragraphs":["One.","  ","Two."],"glossary":[{"word":"serene","zh":"平静的","note":"形容人或地方"},{"word":"give up"},{"zh":"无词"}],"zh":["一。"]}"#;
        let a = parse_article(ok).unwrap();
        assert_eq!(a.title, "The Cook");
        assert_eq!(a.paragraphs, vec!["One.", "Two."]);
        assert_eq!(a.glossary.len(), 2);
        assert_eq!(a.glossary[1], Gloss { word: "give up".into(), ..Default::default() });
        assert_eq!(a.zh, vec!["一。"], "段数对不上照样收下");
        // 代码块、前后多了话
        let fenced = format!("```json\n{ok}\n```");
        assert_eq!(parse_article(&fenced).unwrap(), a);
        assert_eq!(parse_article(&format!("Here you go:\n{ok}\nEnjoy!")).unwrap(), a);
        // 段落是一整段字符串
        let s = parse_article(r#"{"title":"x","paragraphs":"A.\n\nB."}"#).unwrap();
        assert_eq!(s.paragraphs, vec!["A.", "B."]);
        assert!(s.glossary.is_empty() && s.zh.is_empty());
        // 没有文章
        assert!(matches!(parse_article(r#"{"title":"x"}"#), Err(Error::Parse(_))));
        assert!(matches!(parse_article("just text"), Err(Error::Parse(_))));
        // 存了再读回来
        assert_eq!(parse_article(&a.to_json().to_string()).unwrap(), a);
        assert_eq!(a.words(), 2);
    }
}
