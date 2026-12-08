//! 发请求的部分(第 7 阶段 A-06、A-09、A-11):用本机的假服务器,不联网。

mod mock;

use std::time::{Duration, Instant};

use mock::{Mock, Rule};
use online::translate::Credentials;
use online::{Endpoints, Error, Online, OnlineOptions};

fn wait<T>(rx: async_channel::Receiver<T>) -> T {
    rx.recv_blocking().expect("结果")
}

fn creds(pairs: &[(&str, &str)]) -> Credentials {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn engine(o: &Online, id: &str) -> usize {
    o.translators().iter().position(|t| t.id() == id).unwrap()
}

/// 所有请求都只发往本机
fn assert_local_only(o: &Online) {
    for r in o.requests_since(0) {
        assert!(r.host == "127.0.0.1" || r.outcome == "blocked", "{r:?}");
    }
}

#[test]
fn bing_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let e = wait(o.lookup(0, "  hello ", "main")).unwrap().expect("有词条");
    assert_eq!(e.headword, "hello");
    let reqs = m.requests();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/bing/dict/search"));
    assert_eq!((r.q("q"), r.q("mkt"), r.q("setlang")), (Some("hello"), Some("zh-CN"), Some("zh-CN")));
    assert!(r.header("Accept-Language").unwrap().starts_with("zh-CN"));

    let log = o.requests_since(0);
    assert_eq!(log.len(), 1);
    let l = &log[0];
    assert_eq!((l.service.as_str(), l.method.as_str(), l.host.as_str()), ("bing", "GET", "127.0.0.1"));
    assert_eq!((l.path.as_str(), l.word.as_deref()), ("/bing/dict/search", Some("hello")));
    assert_eq!((l.status, l.outcome.as_str(), l.window.as_str()), (Some(200), "entry", "main"));
    assert!(l.ms.is_some());
    assert_eq!(o.inflight(), 0);
    assert_local_only(&o);
}

#[test]
fn azure_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let i = engine(&o, "azure");
    let r = wait(o.translate(i, creds(&[("key", "ok-azure-1")]), "hello world", "popup:1"));
    assert_eq!(r, Ok("azure:hello world".into()));
    let r = wait(o.translate(i, creds(&[("key", "ok-azure-1"), ("region", "eastasia")]), "这是一句中文", "popup:1"));
    assert_eq!(r, Ok("azure:这是一句中文".into()));
    let reqs = m.requests();
    assert_eq!(reqs.len(), 2);
    for r in &reqs {
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/azure/translate"));
        assert_eq!(r.q("api-version"), Some("3.0"));
        assert_eq!(r.header("Ocp-Apim-Subscription-Key"), Some("ok-azure-1"));
    }
    assert_eq!(reqs[0].q("to"), Some("zh-Hans"));
    assert_eq!(reqs[1].q("to"), Some("en"));
    assert_eq!(reqs[0].header("Ocp-Apim-Subscription-Region"), None);
    assert_eq!(reqs[1].header("Ocp-Apim-Subscription-Region"), Some("eastasia"));
    no_key_in_urls(&m, &["ok-azure-1"]);
    let log = o.requests_since(0);
    assert!(log.iter().all(|l| l.outcome == "ok" && l.word.is_none() && l.window == "popup:1"));
}

#[test]
fn google_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let r = wait(o.translate(engine(&o, "google"), creds(&[("key", "ok-g")]), "hello", "popup:1"));
    assert_eq!(r, Ok("google:hello".into()));
    let req = &m.requests()[0];
    assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/google/language/translate/v2"));
    assert_eq!(req.header("X-goog-api-key"), Some("ok-g"));
    let body: serde_json::Value = serde_json::from_str(&req.body).unwrap();
    assert_eq!(body["target"], "zh-CN");
    no_key_in_urls(&m, &["ok-g"]);
}

#[test]
fn youdao_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let i = engine(&o, "youdao");
    // 应用密钥按假服务器的约定:应用 ID + "-secret";假服务器重算签名
    let long = "The quick brown fox jumps over the lazy dog";
    let r = wait(o.translate(i, creds(&[("app_id", "ok-app"), ("secret", "ok-app-secret")]), long, "popup:1"));
    assert_eq!(r, Ok(format!("youdao:{long}")));
    // 应用密钥不对:签名对不上,假服务器回 202 → 密钥无效
    let r = wait(o.translate(i, creds(&[("app_id", "ok-app"), ("secret", "wrong")]), "hello", "popup:1"));
    assert_eq!(r, Err(Error::InvalidKey));
    let reqs = m.requests();
    let req = &reqs[0];
    assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/youdao/api"));
    assert_eq!(req.form("appKey").as_deref(), Some("ok-app"));
    assert_eq!(req.form("signType").as_deref(), Some("v3"));
    assert_eq!(req.form("to").as_deref(), Some("zh-CHS"));
    assert!(req.form("salt").is_some() && req.form("curtime").is_some());
    // 应用密钥不出现在请求的任何地方
    for r in &reqs {
        let all = format!("{} {:?} {:?} {}", r.path, r.query, r.headers, r.body);
        assert!(!all.contains("ok-app-secret") && !all.contains("wrong"), "{all}");
    }
}

/// 第 12 阶段 A-08c:指定源语言时四家各自的参数;不指定时与原来相同。
#[test]
fn source_language_params() {
    use online::translate::{Direction, Target};
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let en_zh = Some(Direction { source: Some(Target::English), target: Target::Chinese });
    let zh_en = Some(Direction { source: Some(Target::Chinese), target: Target::English });
    let auto_en = Some(Direction { source: None, target: Target::English });
    let azure = engine(&o, "azure");
    wait(o.translate_dir(azure, creds(&[("key", "ok-a")]), "hello", "main:translate", en_zh)).unwrap();
    wait(o.translate_dir(azure, creds(&[("key", "ok-a")]), "hello", "main:translate", auto_en)).unwrap();
    let google = engine(&o, "google");
    wait(o.translate_dir(google, creds(&[("key", "ok-g")]), "你好", "main:translate", zh_en)).unwrap();
    wait(o.translate_dir(google, creds(&[("key", "ok-g")]), "hello", "main:translate", auto_en)).unwrap();
    let youdao = engine(&o, "youdao");
    let yc = creds(&[("app_id", "ok-app"), ("secret", "ok-app-secret")]);
    wait(o.translate_dir(youdao, yc.clone(), "hello", "main:translate", en_zh)).unwrap();
    wait(o.translate_dir(youdao, yc, "hello", "main:translate", auto_en)).unwrap();
    let deepl = engine(&o, "deepl");
    wait(o.translate_dir(deepl, creds(&[("key", "ok-d")]), "你好", "main:translate", zh_en)).unwrap();
    wait(o.translate_dir(deepl, creds(&[("key", "ok-d")]), "hello", "main:translate", auto_en)).unwrap();
    let r = m.requests();
    assert_eq!(r.len(), 8);
    assert_eq!((r[0].q("from"), r[0].q("to")), (Some("en"), Some("zh-Hans")));
    assert_eq!((r[1].q("from"), r[1].q("to")), (None, Some("en")));
    let body = |i: usize| serde_json::from_str::<serde_json::Value>(&r[i].body).unwrap();
    assert_eq!((body(2)["source"].as_str(), body(2)["target"].as_str()), (Some("zh-CN"), Some("en")));
    assert!(body(3).get("source").is_none());
    assert_eq!((r[4].form("from").as_deref(), r[4].form("to").as_deref()), (Some("en"), Some("zh-CHS")));
    assert_eq!((r[5].form("from").as_deref(), r[5].form("to").as_deref()), (Some("auto"), Some("en")));
    assert_eq!((body(6)["source_lang"].as_str(), body(6)["target_lang"].as_str()), (Some("ZH"), Some("EN-US")));
    assert!(body(7).get("source_lang").is_none());
    assert!(o.requests_since(0).iter().all(|l| l.window == "main:translate"));
}

#[test]
fn deepl_request() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let i = engine(&o, "deepl");
    assert_eq!(wait(o.translate(i, creds(&[("key", "ok-pro")]), "hello", "x")), Ok("deepl:hello".into()));
    assert_eq!(wait(o.translate(i, creds(&[("key", "ok-free:fx")]), "你好世界", "x")), Ok("deepl-free:你好世界".into()));
    let reqs = m.requests();
    assert_eq!(reqs[0].path, "/deepl/v2/translate");
    assert_eq!(reqs[1].path, "/deepl-free/v2/translate");
    assert_eq!(reqs[0].header("Authorization"), Some("DeepL-Auth-Key ok-pro"));
    let b0: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    let b1: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!((b0["target_lang"].as_str(), b1["target_lang"].as_str()), (Some("ZH"), Some("EN-US")));
    no_key_in_urls(&m, &["ok-pro", "ok-free:fx"]);
}

fn no_key_in_urls(m: &Mock, keys: &[&str]) {
    for r in m.requests() {
        let url = format!("{}?{:?}", r.path, r.query);
        for k in keys {
            assert!(!url.contains(k), "密钥出现在网址里:{url}");
        }
    }
}

#[test]
fn error_classes_by_key() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    for id in ["azure", "google", "deepl"] {
        let i = engine(&o, id);
        let t = |k: &str| wait(o.translate(i, creds(&[("key", k)]), "hello", "x"));
        assert_eq!(t("bad-1"), Err(Error::InvalidKey), "{id}");
        assert_eq!(t("quota-1"), Err(Error::QuotaExceeded), "{id}");
        assert_eq!(t("down-1"), Err(Error::Network("服务器返回 503".into())), "{id}");
        assert!(matches!(t("junk-1"), Err(Error::Parse(_))), "{id}");
        assert_eq!(t(""), Err(Error::NotConfigured), "{id}");
    }
    let i = engine(&o, "youdao");
    let y = |a: &str| wait(o.translate(i, creds(&[("app_id", a), ("secret", "s")]), "hello", "x"));
    assert_eq!(y("bad-app"), Err(Error::InvalidKey));
    assert_eq!(y("quota-app"), Err(Error::QuotaExceeded));
    assert!(matches!(y("junk-app"), Err(Error::Parse(_))));
    // 密钥没填:不发请求
    let before = m.requests().len();
    assert_eq!(wait(o.translate(i, creds(&[]), "hello", "x")), Err(Error::NotConfigured));
    assert_eq!(m.requests().len(), before);
    let log = o.requests_since(0);
    assert!(log.iter().any(|l| l.outcome == "invalid_key"));
    assert!(log.iter().any(|l| l.outcome == "not_configured"));
}

#[test]
fn timeouts_and_closed_port() {
    let m = Mock::start();
    let o = Online::for_test_with(m.endpoints(), Some(Duration::from_millis(300)), Duration::from_secs(600)).unwrap();
    m.set_word("hello", Rule::hang());
    let t = Instant::now();
    let r = wait(o.lookup(0, "hello", "main"));
    let ms = t.elapsed().as_millis();
    assert_eq!(r, Err(Error::Network("请求超时".into())));
    assert!((300..=800).contains(&ms), "{ms} ms");

    let i = engine(&o, "azure");
    let t = Instant::now();
    assert_eq!(wait(o.translate(i, creds(&[("key", "slow-1")]), "hi", "x")), Err(Error::Network("请求超时".into())));
    assert!(t.elapsed() < Duration::from_millis(800));

    // 关着的端口
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let o2 = Online::for_test(Endpoints::local(&format!("http://127.0.0.1:{closed}"))).unwrap();
    match wait(o2.lookup(0, "hello", "main")) {
        Err(Error::Network(msg)) => {
            assert_eq!(msg, "连接不上服务器");
            assert!(!msg.contains("127.0.0.1"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn bing_status_errors() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    m.set_word("hello", Rule::status(500));
    assert_eq!(wait(o.lookup(0, "hello", "main")), Err(Error::Network("服务器返回 500".into())));
    m.set_word("hello", Rule::status(429));
    assert_eq!(wait(o.lookup(0, "hello", "main")), Err(Error::Network("请求太频繁,稍后再试".into())));
    m.set_word("hello", Rule::body("<html><body><p>请完成验证</p></body></html>"));
    assert!(matches!(wait(o.lookup(0, "hello", "main")), Err(Error::Parse(_))));
    // 错误一律不缓存:三次都发了请求
    assert_eq!(m.count("bing"), 3);
    assert_eq!(o.cache_entries(), 0);
}

#[test]
fn cache_rules() {
    let m = Mock::start();
    let o = Online::for_test_with(m.endpoints(), None, Duration::from_millis(400)).unwrap();
    // 有词条和"没有这个词"都缓存;大小写、首尾空白共用一条
    assert!(wait(o.lookup(0, "hello", "main")).unwrap().is_some());
    assert!(wait(o.lookup(0, " HeLLo ", "main")).unwrap().is_some());
    assert_eq!(wait(o.lookup(0, "xyzzyq", "main")), Ok(None));
    assert_eq!(wait(o.lookup(0, "xyzzyq", "main")), Ok(None));
    assert_eq!(m.count("bing"), 2);
    assert_eq!(o.cache_entries(), 2);
    // 过期后再发
    std::thread::sleep(Duration::from_millis(500));
    assert!(wait(o.lookup(0, "hello", "main")).unwrap().is_some());
    assert_eq!(m.count("bing"), 3);
    // 换端点时清空
    o.set_options(OnlineOptions { endpoints: Some(m.endpoints()), block_external: true, timeout: None }).unwrap();
    assert_eq!(o.cache_entries(), 0);
    assert!(wait(o.lookup(0, "hello", "main")).unwrap().is_some());
    assert_eq!(m.count("bing"), 4);
}

#[test]
fn block_external() {
    // 真实地址 + 禁止联网:请求不发出,记为 blocked
    let o = Online::for_test(Endpoints::default()).unwrap();
    assert_eq!(wait(o.lookup(0, "hello", "main")), Err(Error::Blocked));
    let i = engine(&o, "azure");
    assert_eq!(wait(o.translate(i, creds(&[("key", "ok-1")]), "hi", "x")), Err(Error::Blocked));
    let log = o.requests_since(0);
    assert_eq!(log.len(), 2);
    assert_eq!((log[0].host.as_str(), log[0].outcome.as_str(), log[0].status), ("www.bing.com", "blocked", None));
    assert_eq!((log[1].host.as_str(), log[1].outcome.as_str()), ("api.cognitive.microsofttranslator.com", "blocked"));
    assert_eq!(o.request_count(), 2);
}
