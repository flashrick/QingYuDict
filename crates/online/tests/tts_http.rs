//! 在线语音发请求的部分:用本机的假服务器,不联网。

mod mock;

use mock::Mock;
use online::tts::{PROVIDERS, TtsConfig};
use online::{Endpoints, Error, Online};
use serde_json::{Value, json};

fn cfg(m: &Mock, provider: &str, key: &str) -> TtsConfig {
    let region = if provider == "azure" { format!("{}/azure-tts", m.base) } else { String::new() };
    TtsConfig { provider: provider.into(), key: key.into(), region, ..Default::default() }
}

#[test]
fn each_provider() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let say = |c: TtsConfig| o.tts(c, " Hello. ", "settings").recv_blocking().unwrap();
    for p in PROVIDERS {
        let id = p.id;
        let want = |voice: &str| Ok(format!("RIFF:{voice}:Hello.").into_bytes());
        assert_eq!(say(cfg(&m, id, "ok-1")), want(p.default_voice()), "{id}");
        assert_eq!(say(TtsConfig { voice: " en-GB-V ".into(), ..cfg(&m, id, "ok-1") }), want("en-GB-V"), "{id}");
        let bad = say(cfg(&m, id, "bad-1"));
        // Azure 区域不对也是 401,提示里两种都说
        assert!(if id == "azure" { matches!(bad, Err(Error::Rejected(_))) } else { bad == Err(Error::InvalidKey) }, "{id}");
        assert_eq!(say(cfg(&m, id, " ")), Err(Error::NotConfigured), "{id}");
    }
    // 去掉的服务
    assert_eq!(say(cfg(&m, "gemini", "ok-1")), Err(Error::NotConfigured));
    assert!(matches!(say(TtsConfig { region: String::new(), ..cfg(&m, "azure", "ok-1") }), Err(Error::Rejected(_))));
    let sent = m.requests();
    let az = sent.iter().find(|r| r.path.starts_with("/azure-tts/")).unwrap();
    assert_eq!(az.header("Content-Type"), Some("application/ssml+xml"));
    assert!(az.header("X-Microsoft-OutputFormat").is_some_and(|f| f.ends_with("mp3")) && az.header("User-Agent").is_some());
    let g = sent.iter().find(|r| r.body.contains("en-GB-V") && r.path.starts_with("/google-tts/")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&g.body).unwrap()["voice"]["languageCode"], json!("en-GB"));
    assert!(o.requests_since(0).iter().any(|r| r.service == "tts/google" && r.outcome == "ok"));
    // 真实地址 + 禁止联网:一个也不发出去
    let o = Online::for_test(Endpoints::default()).unwrap();
    for p in PROVIDERS {
        let c = TtsConfig { region: "eastasia".into(), ..cfg(&m, p.id, "ok-1") };
        assert_eq!(o.tts(c, "Hi", "main").recv_blocking().unwrap(), Err(Error::Blocked), "{}", p.id);
    }
}
