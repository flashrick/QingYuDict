//! AI 改句发请求的部分(第 14 阶段 A-14 ~ A-18,以及讲解请求):用本机的假服务器,不联网。

mod mock;

use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use online::ai::{AiConfig, Change, Depth, Style};
use online::{Endpoints, Error, Online};

fn wait<T>(rx: async_channel::Receiver<T>) -> T {
    rx.recv_blocking().expect("结果")
}

fn cfg(provider: &str, key: &str) -> AiConfig {
    AiConfig { provider: provider.into(), key: key.into(), ..Default::default() }
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).expect("请求正文是 JSON")
}

/// 所有请求都只发往本机
fn assert_local_only(o: &Online) {
    for r in o.requests_since(0) {
        assert!(r.host == "127.0.0.1" || r.outcome == "blocked", "{r:?}");
    }
}

#[test]
fn a14_openai_like_requests() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    // OpenAI:路径、Bearer、正文;原文去首尾空白;没有 max_tokens;模型为空用默认
    let r = wait(o.ai_correct(cfg("openai", "ok-1"), "  I has a apple.  ", Style::Normal, "ai"));
    assert_eq!(r, Ok("[normal] I has a apple.".into()));
    let rec = m.requests().last().cloned().unwrap();
    assert_eq!((rec.method.as_str(), rec.path.as_str()), ("POST", "/openai/chat/completions"));
    assert_eq!(rec.header("Authorization"), Some("Bearer ok-1"));
    let b = json(&rec.body);
    assert_eq!(b["model"], "gpt-6-luna");
    assert!(b.get("thinking").is_none(), "只有 DeepSeek 关思考模式");
    assert_eq!(b["messages"][0]["role"], "system");
    assert_eq!(b["messages"][1]["role"], "user");
    assert_eq!(b["messages"][1]["content"], "I has a apple.");
    assert!(b.get("max_tokens").is_none());
    // DeepSeek、Gemini 同形,路径不同;填了模型用填的
    for (p, path, model) in [("deepseek", "/deepseek/chat/completions", "deepseek-flash"), ("gemini", "/gemini/chat/completions", "gemini-3.6-flash")] {
        assert!(wait(o.ai_correct(cfg(p, "ok-2"), "x y", Style::Formal, "ai")).is_ok());
        let rec = m.requests().last().cloned().unwrap();
        assert_eq!(rec.path, path);
        assert_eq!(json(&rec.body)["model"], model);
        let thinking = if p == "deepseek" { serde_json::json!({"type": "disabled"}) } else { serde_json::Value::Null };
        assert_eq!(json(&rec.body)["thinking"], thinking);
    }
    let mut c = cfg("openai", "ok-3");
    c.model = "gpt-x".into();
    assert_eq!(wait(o.ai_correct(c, "hi", Style::Casual, "ai")), Ok("[casual] hi".into()));
    assert_eq!(json(&m.requests().last().unwrap().body)["model"], "gpt-x");
    // 自定义:根地址末尾带 / 也对;接口地址填了时覆盖默认
    let c = AiConfig { provider: "custom".into(), key: "ok-4".into(), model: "my-model".into(), base_url: format!("{}/custom/", m.base) };
    assert_eq!(wait(o.ai_correct(c, "hi", Style::Technical, "ai")), Ok("[technical] hi".into()));
    let rec = m.requests().last().cloned().unwrap();
    assert_eq!(rec.path, "/custom/chat/completions");
    assert_eq!(json(&rec.body)["model"], "my-model");
    let c = AiConfig { base_url: format!("{}/custom", m.base), ..cfg("openai", "ok-5") };
    assert!(wait(o.ai_correct(c, "hi", Style::Normal, "ai")).is_ok());
    assert_eq!(m.requests().last().unwrap().path, "/custom/chat/completions");
    // 请求记录:名字 ai/<服务>,来源 ai,结果 ok
    let log = o.requests_since(0);
    assert!(log.iter().any(|r| r.service == "ai/openai" && r.outcome == "ok"), "{log:?}");
    assert_local_only(&o);
}

#[test]
fn a14_anthropic_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let r = wait(o.ai_correct(cfg("anthropic", "ok-1"), "I has a apple.", Style::Formal, "ai"));
    assert_eq!(r, Ok("[formal] I has a apple.".into()));
    let rec = m.requests().last().cloned().unwrap();
    assert_eq!(rec.path, "/anthropic/messages");
    assert_eq!(rec.header("x-api-key"), Some("ok-1"));
    assert_eq!(rec.header("anthropic-version"), Some("2023-06-01"));
    assert!(rec.header("Authorization").is_none());
    let b = json(&rec.body);
    assert_eq!(b["model"], "claude-haiku-5-5");
    assert_eq!(b["max_tokens"], 4096);
    assert!(b["system"].as_str().unwrap().contains("formal"));
    assert_eq!(b["messages"][0]["role"], "user");
    assert_eq!(b["messages"][0]["content"], "I has a apple.");
    assert_local_only(&o);
}

#[test]
fn a15_no_request_cases() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    assert_eq!(wait(o.ai_correct(cfg("openai", "  "), "hi", Style::Normal, "ai")), Err(Error::NotConfigured));
    assert_eq!(wait(o.ai_correct(cfg("nobody", "ok-1"), "hi", Style::Normal, "ai")), Err(Error::NotConfigured));
    let c = AiConfig { model: "m".into(), ..cfg("custom", "ok-1") };
    assert!(matches!(wait(o.ai_correct(c, "hi", Style::Normal, "ai")), Err(Error::Rejected(_))));
    let c = AiConfig { base_url: m.base.clone(), ..cfg("custom", "ok-1") };
    assert!(matches!(wait(o.ai_correct(c, "hi", Style::Normal, "ai")), Err(Error::Rejected(_))));
    assert_eq!(m.requests().len(), 0);
    // 真实地址 + 禁止联网
    let o2 = Online::for_test(Endpoints::default()).unwrap();
    assert_eq!(wait(o2.ai_correct(cfg("openai", "ok-1"), "hi", Style::Normal, "ai")), Err(Error::Blocked));
    let log = o2.requests_since(0);
    assert_eq!((log[0].host.as_str(), log[0].outcome.as_str()), ("api.openai.com", "blocked"));
    assert_eq!(m.requests().len(), 0);
}

#[test]
fn a16_status_errors() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let e = |p: &str, k: &str| wait(o.ai_correct(cfg(p, k), "hi", Style::Normal, "ai")).unwrap_err();
    assert_eq!(e("openai", "bad-1"), Error::InvalidKey);
    assert_eq!(e("openai", "quota-1"), Error::QuotaExceeded);
    assert_eq!(e("openai", "rate-1"), Error::Network("请求太频繁,稍后再试".into()));
    assert_eq!(e("openai", "reject-1"), Error::Rejected("The model `x` does not exist".into()));
    assert_eq!(e("openai", "down-1"), Error::Network("服务器返回 503".into()));
    assert!(matches!(e("openai", "empty-1"), Error::Parse(_)));
    assert_eq!(e("anthropic", "bad-1"), Error::InvalidKey);
    assert_eq!(e("anthropic", "quota-1"), Error::QuotaExceeded);
    assert_eq!(e("anthropic", "busy-1"), Error::Network("服务器繁忙,稍后再试".into()));
    m.set_service("openai", Rule::body("<html>maintenance</html>"));
    assert!(matches!(e("openai", "ok-1"), Error::Parse(_)));
    m.reset_rules();
    // 外层引号去掉
    assert_eq!(wait(o.ai_correct(cfg("openai", "quoted-1"), "hi", Style::Normal, "ai")), Ok("[normal] hi".into()));
    // 请求记录的结果种类
    let outcomes: Vec<String> = o.requests_since(0).into_iter().map(|r| r.outcome).collect();
    for k in ["invalid_key", "quota", "network", "rejected", "parse", "ok"] {
        assert!(outcomes.iter().any(|o| o == k), "{k}: {outcomes:?}");
    }
    assert_local_only(&o);
}

#[test]
fn a17_timeout() {
    let m = Mock::start();
    let o = Online::for_test_with(m.endpoints(), Some(Duration::from_millis(1000)), Duration::from_secs(600)).unwrap();
    let t = Instant::now();
    assert_eq!(wait(o.ai_correct(cfg("openai", "hang-1"), "hi", Style::Normal, "ai")), Err(Error::Network("请求超时".into())));
    let ms = t.elapsed().as_millis();
    assert!((900..=2500).contains(&ms), "{ms} ms");
}

#[test]
fn a18_truncated() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    assert_eq!(wait(o.ai_correct(cfg("openai", "length-1"), "hi", Style::Normal, "ai")), Err(Error::Incomplete));
    assert_eq!(wait(o.ai_correct(cfg("anthropic", "length-1"), "hi", Style::Normal, "ai")), Err(Error::Incomplete));
    assert!(o.requests_since(0).iter().all(|r| r.outcome == "incomplete"));
}

#[test]
fn lesson_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    for p in ["openai", "anthropic"] {
        // 弹框:一次请求拿到改句和为什么改
        let l = wait(o.ai_lesson(cfg(p, "ok-1"), " I has a apple. ", Style::Formal, Depth::Quick, "ai")).unwrap();
        assert_eq!(l.corrected, "[formal] I has a apple.");
        assert_eq!(l.changes, vec![Change { from: "has".into(), to: "have".into(), why: mock::AI_WHY.into() }]);
        assert!(l.zh.is_empty() && l.expressions.is_empty());
        let rec = m.requests().last().cloned().unwrap();
        let b = json(&rec.body);
        let user = if p == "anthropic" { &b["messages"][0]["content"] } else { &b["messages"][1]["content"] };
        assert_eq!(user, "I has a apple.");
        // 分析页:六节全有
        let l = wait(o.ai_lesson(cfg(p, "ok-1"), "I has a apple.", Style::Normal, Depth::Full, "main")).unwrap();
        assert_eq!(l.zh, "中文:[normal] I has a apple.");
        assert!(!l.chunks.is_empty() && !l.tip.is_empty() && !l.spoken.is_empty() && !l.written.is_empty() && l.expressions.len() == 1);
    }
    // 回复不是 JSON:弹框当作改好的句子,分析页出错
    m.set_service("openai", Rule::body(r#"{"choices":[{"message":{"content":"Sorry."},"finish_reason":"stop"}]}"#));
    assert_eq!(wait(o.ai_lesson(cfg("openai", "ok-1"), "a", Style::Normal, Depth::Quick, "ai")).unwrap().corrected, "Sorry.");
    assert!(matches!(wait(o.ai_lesson(cfg("openai", "ok-1"), "a", Style::Normal, Depth::Full, "main")), Err(Error::Parse(_))));
    let log = o.requests_since(0);
    assert!(log.iter().any(|r| r.service == "ai/openai" && r.outcome == "ok"), "{log:?}");
    assert!(log.iter().any(|r| r.service == "ai/openai/analyze" && r.outcome == "ok"), "{log:?}");
    assert_local_only(&o);
}

/// 第 16 阶段 A-14:阅读页的文章请求
#[test]
fn stage16_a14_article_request() {
    use online::article::{Request, MAX_TOKENS};
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let req = Request {
        genre: "romance".into(),
        length: 300,
        vocab: 4000,
        cefr: "B2".into(),
        targets: vec!["serene".into(), "give up".into()],
        reps: 2,
        percent: 2,
        with_zh: true,
        ..Default::default()
    };
    for p in ["openai", "deepseek", "anthropic"] {
        let a = wait(o.ai_article(cfg(p, "ok-1"), req.clone(), None, "main")).unwrap();
        assert_eq!(a.title, "A Story of 300 Words");
        assert_eq!(a.paragraphs.len(), 3);
        assert!(a.paragraphs[2].contains(mock::AI_HARD));
        assert_eq!(a.glossary.len(), 2);
        assert_eq!(a.zh.len(), 3);
        let b = json(&m.requests().last().unwrap().body);
        match p {
            "anthropic" => {
                assert_eq!(b["max_tokens"], MAX_TOKENS);
                assert!(b["messages"][0]["content"].as_str().unwrap().starts_with("Target words: serene, give up"));
            }
            "openai" => assert_eq!(b["max_completion_tokens"], MAX_TOKENS),
            _ => assert_eq!(b["max_tokens"], MAX_TOKENS),
        }
        // 换简单词:目标词留着,超纲词没了
        let s = wait(o.ai_article(cfg(p, "ok-1"), req.clone(), Some((a.clone(), vec![mock::AI_HARD.into()])), "main")).unwrap();
        assert_eq!(s.paragraphs.len(), 3);
        assert!(!s.paragraphs[2].contains(mock::AI_HARD) && s.paragraphs[0].contains("serene"));
        let b = json(&m.requests().last().unwrap().body);
        let user = if p == "anthropic" { &b["messages"][0]["content"] } else { &b["messages"][1]["content"] };
        let u = json(user.as_str().unwrap());
        assert_eq!(u["too_difficult"], serde_json::json!([mock::AI_HARD]));
    }
    // 关思考:地址是 OpenRouter 的带 reasoning.effort = none;DeepSeek 官方的带 thinking
    let router = |key: &str, model: &str| AiConfig {
        provider: "custom".into(),
        key: key.into(),
        model: model.into(),
        base_url: format!("{}/custom/openrouter.ai/api/v1", m.base),
    };
    assert!(wait(o.ai_article(router("ok-7", "deepseek/x"), req.clone(), None, "main")).is_ok());
    let b = json(&m.requests().last().unwrap().body);
    assert_eq!(b["reasoning"], serde_json::json!({"effort": "none"}));
    assert!(b.get("thinking").is_none());
    assert!(wait(o.ai_correct(cfg("deepseek", "ok-8"), "hi", Style::Normal, "ai")).is_ok());
    assert_eq!(json(&m.requests().last().unwrap().body)["thinking"], serde_json::json!({"type": "disabled"}));
    assert!(wait(o.ai_correct(cfg("openai", "ok-9"), "hi", Style::Normal, "ai")).is_ok());
    let b = json(&m.requests().last().unwrap().body);
    assert!(b.get("reasoning").is_none() && b.get("thinking").is_none(), "别的接口不加");
    // 不许关思考:400 后去掉再发;思考用完了 8192 → 放宽到 32768 再发一次,成功
    let n = m.requests().len();
    let a = wait(o.ai_article(router("think-1", "noff-r1"), req.clone(), None, "main")).unwrap();
    assert_eq!(a.title, "A Story of 300 Words");
    let sent: Vec<_> = m.requests()[n..].iter().map(|r| json(&r.body)).collect();
    // 每一轮都是:带关思考被拒 → 去掉再发;第一轮 8192 被思考用完,第二轮 32768 成功
    assert_eq!(sent.len(), 4, "{sent:?}");
    let off: Vec<bool> = sent.iter().map(|b| b.get("reasoning").is_some()).collect();
    assert_eq!(off, [true, false, true, false]);
    let max: Vec<_> = sent.iter().map(|b| b["max_tokens"].as_u64().unwrap_or(0)).collect();
    assert_eq!(max, [8192, 8192, 32768, 32768]);
    // 截断、不是 JSON
    assert_eq!(wait(o.ai_article(cfg("openai", "length-1"), req.clone(), None, "main")), Err(Error::Incomplete));
    assert!(matches!(wait(o.ai_article(cfg("openai", "junk-1"), req.clone(), None, "main")), Err(Error::Parse(_))));
    let log = o.requests_since(0);
    assert!(log.iter().any(|r| r.service == "ai/openai/article" && r.outcome == "ok"), "{log:?}");
    assert!(log.iter().any(|r| r.service == "ai/anthropic/simplify" && r.outcome == "ok"), "{log:?}");
    assert_local_only(&o);
}
