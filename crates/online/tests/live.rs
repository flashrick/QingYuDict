//! 联网检查(第 7 阶段 N 组)。全部 `#[ignore]`,平时不跑、不作为必过项:
//!
//! ```text
//! cargo test -p online --test live -- --ignored --test-threads=1
//! ```
//!
//! - `record_samples`:重新录 Bing 的网页样本(去掉脚本和样式),只在网页改版后手动跑。
//! - N-01:真实的 Bing 按样本测试的条件检查。
//! - N-02:以每秒 1 次连续查 30 个词,记下状态码和耗时。
//! - N-03:假密钥发到四家的真实服务器,各自识别为"密钥无效"。
//! - N-04:环境变量 `QINGYU_LIVE_<引擎>_KEY` 设了时用真实密钥翻译 `hello`。密钥不写日志。

use std::time::{Duration, Instant};

use online::{Error, Online};

/// 要录样本的词:(文件名里的名字, 查的词)。
const SAMPLES: &[(&str, &str)] = &[
    ("hello", "hello"),
    ("went", "went"),
    ("give_up", "give up"),
    ("xyzzyq", "xyzzyq"),
    ("nihao", "你好"),
    ("helo", "helo"),
    ("london", "London"),
    ("sentence", "the quick brown fox jumps"),
    ("selfie", "selfie"),
    ("emoji", "emoji"),
    ("hangry", "hangry"),
];

fn samples_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("samples")
}

/// 去掉 `<tag …>…</tag>` 整段。
fn strip(html: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(&open) {
        out.push_str(&rest[..i]);
        match rest[i..].find(&close) {
            Some(j) => rest = &rest[i + j + close.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn fetch(word: &str) -> (u16, String) {
    let rt = tokio_rt();
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) dictionary-client")
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        let r = client
            .get("https://www.bing.com/dict/search")
            .query(&[("q", word), ("mkt", "zh-CN"), ("setlang", "zh-CN")])
            .header("Accept-Language", "zh-CN,zh;q=0.9")
            .send()
            .await
            .expect("请求");
        let status = r.status().as_u16();
        (status, r.text().await.expect("正文"))
    })
}

fn tokio_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[test]
#[ignore = "联网;只在 Bing 改版后手动重录样本"]
fn record_samples() {
    let only = std::env::var("QINGYU_RECORD_ONLY").ok();
    let date = std::env::var("QINGYU_RECORD_DATE").unwrap_or_else(|_| "unknown".into());
    for (name, word) in SAMPLES {
        if only.as_deref().is_some_and(|o| !o.split(',').any(|x| x == *name)) {
            continue;
        }
        let (status, html) = fetch(word);
        assert_eq!(status, 200, "{word}");
        let html = strip(&strip(&html, "script"), "style");
        let body = format!("<!-- Bing 词典样本:q={word},抓取于 {date},已去掉脚本和样式 -->\n{html}");
        std::fs::write(samples_dir().join(format!("bing_{name}.html")), body).unwrap();
        println!("{name}: {} 字节", html.len());
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn wait<T>(rx: async_channel::Receiver<T>) -> T {
    rx.recv_blocking().expect("结果")
}

#[test]
#[ignore = "联网"]
fn n01_real_bing() {
    let online = Online::new().unwrap();
    let i = online.index_of("bing").unwrap();
    let mut failures = Vec::new();
    for (name, word) in SAMPLES {
        let r = wait(online.lookup(i, word, "live"));
        let want_entry = !matches!(*name, "xyzzyq" | "sentence");
        let ok = match &r {
            Ok(Some(e)) => want_entry && !e.headword.is_empty() && !e.senses.is_empty(),
            Ok(None) => !want_entry || *name == "helo",
            Err(_) => false,
        };
        println!("N-01 {word}: {}", match &r {
            Ok(Some(e)) => format!("词条 {}({} 条释义)", e.headword, e.senses.len()),
            Ok(None) => "没有这个词".into(),
            Err(e) => format!("出错 {e}"),
        });
        if !ok {
            failures.push(*word);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    assert!(failures.is_empty(), "与样本不一致,网页可能改版了:{failures:?}");
}

#[test]
#[ignore = "联网"]
fn n02_rate() {
    let words = [
        "apple", "banana", "cherry", "delta", "eagle", "falcon", "garden", "harbor", "island", "jungle", "kettle",
        "ladder", "meadow", "needle", "orange", "pepper", "quiver", "rabbit", "saddle", "tunnel", "umbrella",
        "velvet", "window", "yellow", "zipper", "anchor", "bridge", "candle", "dragon", "engine",
    ];
    let online = Online::new().unwrap();
    let i = online.index_of("bing").unwrap();
    for w in words {
        let t = Instant::now();
        let r = wait(online.lookup(i, w, "live"));
        let rec = online.requests_since(0).into_iter().last().unwrap();
        println!(
            "N-02 {w}: 状态 {:?},{} 毫秒,{}",
            rec.status,
            t.elapsed().as_millis(),
            match r {
                Ok(Some(_)) => "词条".to_string(),
                Ok(None) => "没有".to_string(),
                Err(e) => e.to_string(),
            }
        );
        std::thread::sleep(Duration::from_millis(1000));
    }
}

#[test]
#[ignore = "联网"]
fn n03_fake_keys() {
    let online = Online::new().unwrap();
    for (i, t) in online.translators().iter().enumerate() {
        let mut creds = online::translate::Credentials::new();
        for f in t.fields() {
            creds.insert(f.id.into(), "qingyu-invalid-test-key-0000".into());
        }
        let r = wait(online.translate(i, creds, "hello", "live"));
        println!("N-03 {}: {r:?}", t.id());
        assert_eq!(r, Err(Error::InvalidKey), "{}", t.id());
    }
}

#[test]
#[ignore = "联网;需要真实密钥"]
fn n04_real_keys() {
    let online = Online::new().unwrap();
    for (i, t) in online.translators().iter().enumerate() {
        let var = format!("QINGYU_LIVE_{}_KEY", t.id().to_uppercase());
        let Ok(key) = std::env::var(&var) else {
            println!("N-04 {}: 没有设 {var},跳过", t.id());
            continue;
        };
        let mut creds = online::translate::Credentials::new();
        // 有道的两项用"应用 ID|应用密钥"的形式给
        let parts: Vec<&str> = key.splitn(2, '|').collect();
        for (f, v) in t.fields().iter().filter(|f| f.required).zip(parts.iter().cycle()) {
            creds.insert(f.id.into(), v.to_string());
        }
        let r = wait(online.translate(i, creds, "hello", "live"));
        println!("N-04 {}: {}", t.id(), if r.is_ok() { "成功".into() } else { format!("{r:?}") });
        assert!(r.is_ok(), "{}", t.id());
    }
}
