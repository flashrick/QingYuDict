//! 第 13 阶段 A-12、A-15、A-16,以及第 2 层 W-03 ~ W-08 在网络层的部分:用本机的假服务器。

mod mock;

use mock::Mock;
use online::translate::{Credentials, Direction, Target};
use online::{Error, MdEvent, MdTranslated, Online};

fn creds(pairs: &[(&str, &str)]) -> Credentials {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn sample(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/markdown").join(name);
    std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")
}

fn engine(o: &Online, id: &str) -> usize {
    o.translators().iter().position(|t| t.id() == id).unwrap()
}

/// 各家用前缀 `prefix` 的密钥
fn key_for(id: &str, prefix: &str) -> Credentials {
    match id {
        "youdao" => {
            let app = format!("{prefix}-app");
            creds(&[("app_id", &app), ("secret", &format!("{app}-secret"))])
        }
        _ => creds(&[("key", &format!("{prefix}-{id}-1"))]),
    }
}

/// 收完通道:(进度列表, 结果)
fn run(o: &Online, id: &str, prefix: &str, text: &str) -> (Vec<(usize, usize)>, Result<MdTranslated, Error>) {
    let dir = Some(Direction { source: None, target: Target::Chinese });
    let rx = o.translate_markdown(engine(o, id), key_for(id, prefix), text, "main:translate", dir);
    let mut progress = Vec::new();
    loop {
        match rx.recv_blocking().expect("结果") {
            MdEvent::Progress { done, total } => progress.push((done, total)),
            MdEvent::Done(r) => return (progress, r),
        }
    }
}

const ENGINES: [&str; 4] = ["azure", "google", "youdao", "deepl"];

/// A-15、W-03、W-04:四家的请求参数和请求数;代码块的内容不发;受保护的部分逐字节相同
#[test]
fn requests_per_engine() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let readme = sample("readme_en.md");
    let tables = sample("tables.md");
    // (引擎, README 的请求数, tables.md 的请求数):按各家的上限实算(技术要点 3.3)
    for (id, n_readme, n_tables) in [("azure", 1, 1), ("google", 1, 2), ("youdao", 1, 1), ("deepl", 1, 3)] {
        for (doc, text, n) in [("readme", &readme, n_readme), ("tables", &tables, n_tables)] {
            m.clear();
            let (_, r) = run(&o, id, "ok", text);
            let r = r.unwrap_or_else(|e| panic!("{id} {doc}: {e:?}"));
            let reqs = m.requests();
            assert_eq!(reqs.len(), n, "{id} {doc}");
            assert_eq!(r.requests, n, "{id} {doc}");
            assert_eq!((r.split, r.kept), (0, 0), "{id} {doc}");
            assert_eq!(
                online::markdown::protected(&r.markdown),
                online::markdown::protected(text),
                "{id} {doc}\n{}",
                r.markdown
            );
            for q in &reqs {
                // 代码块的内容不发
                for code in ["mkdir -p", "println!", "lantern --version"] {
                    assert!(!q.body.contains(code) && !mock::percent_decode(&q.body).contains(code), "{id}: {code}");
                }
                match id {
                    "azure" => assert_eq!(q.q("textType"), Some("html")),
                    "google" => assert!(q.body.contains("\"format\":\"html\""), "{}", q.body),
                    "deepl" => assert!(q.body.contains("\"tag_handling\":\"html\""), "{}", q.body),
                    _ => assert!(q.form("q").unwrap_or_default().contains("{{"), "{:?}", q.form("q")),
                }
            }
            // 段数 = 请求正文里的条数之和(有道是行数)
            let items: usize = reqs
                .iter()
                .map(|q| match id {
                    "azure" => serde_json::from_str::<serde_json::Value>(&q.body).unwrap().as_array().unwrap().len(),
                    "google" => serde_json::from_str::<serde_json::Value>(&q.body).unwrap()["q"].as_array().unwrap().len(),
                    "deepl" => serde_json::from_str::<serde_json::Value>(&q.body).unwrap()["text"].as_array().unwrap().len(),
                    _ => q.form("q").unwrap_or_default().lines().count(),
                })
                .sum();
            assert_eq!(items, r.segments, "{id} {doc}");
            // 每段以引擎名开头(假服务器的译文)
            assert!(r.markdown.contains(&format!("{id}:")), "{id} {doc}");
        }
    }
}

/// W-05:第一级失败 → 第二级(纯文字)
#[test]
fn drop_goes_to_second_level() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let readme = sample("readme_en.md");
    let plan = online::markdown::plan(&readme);
    let with_marks = plan
        .segments
        .iter()
        .filter(|s| online::markdown::encode(s, online::markdown::Markup::Html).is_some_and(|e| e.contains('<')))
        .count();
    let (_, r) = run(&o, "google", "drop", &readme);
    let r = r.unwrap();
    assert_eq!(r.split, with_marks);
    assert_eq!(r.requests, 2);
    let reqs = m.requests();
    assert!(reqs[1].body.contains("\"format\":\"text\""), "{}", reqs[1].body);
    assert_eq!(online::markdown::protected(&r.markdown), online::markdown::protected(&readme));
}

/// W-06:第二级也少一条 → 保留原文
#[test]
fn count_keeps_original() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let readme = sample("readme_en.md");
    let (_, r) = run(&o, "deepl", "count", &readme);
    let r = r.unwrap();
    assert!(r.kept > 0, "{r:?}");
    assert_eq!(r.split, r.segments);
    assert_eq!(online::markdown::protected(&r.markdown), online::markdown::protected(&readme));
}

/// 标签两边加空格、大写、单引号;链接对调:都不算失败
#[test]
fn tolerant_markup() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let readme = sample("readme_en.md");
    for prefix in ["space", "swap"] {
        let (_, r) = run(&o, "azure", prefix, &readme);
        let r = r.unwrap();
        assert_eq!((r.split, r.kept), (0, 0), "{prefix}");
    }
}

/// W-07:分批的进度;一批接一批
#[test]
fn progress_and_order() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    m.set_service("deepl", mock::Rule::delay(200));
    let (p, r) = run(&o, "deepl", "ok", &sample("tables.md"));
    assert!(r.is_ok());
    assert_eq!(p, [(0, 3), (1, 3), (2, 3), (3, 3)]);
    let reqs = m.requests();
    assert_eq!(reqs.len(), 3);
    for w in reqs.windows(2) {
        // 后一个在前一个回复之后才到(假服务器每批晚 200 毫秒回)
        assert!(w[1].at.duration_since(w[0].at).as_millis() >= 190, "{:?}", w[1].at.duration_since(w[0].at));
    }
}

/// A-16、W-08:出错照第 12 阶段分类;整次算出错
#[test]
fn errors() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let readme = sample("readme_en.md");
    for id in ENGINES {
        assert_eq!(run(&o, id, "bad", &readme).1, Err(Error::InvalidKey), "{id}");
        assert_eq!(run(&o, id, "quota", &readme).1, Err(Error::QuotaExceeded), "{id}");
        assert!(matches!(run(&o, id, "down", &readme).1, Err(Error::Network(_))), "{id}");
    }
}

/// A-12:超过 10 批不发请求
#[test]
fn too_many_segments() {
    let m = Mock::start();
    let o = Online::for_test(m.endpoints()).unwrap();
    let text: String = (0..600).map(|i| format!("Paragraph number {i} has **words**.\n\n")).collect();
    let (_, r) = run(&o, "deepl", "ok", &text);
    assert_eq!(r, Err(Error::TooManySegments));
    assert!(m.requests().is_empty());
}

/// A-12:分批按顺序、按上限
#[test]
fn batching() {
    use online::translate::{Limits, batches};
    assert_eq!(batches(&[10, 10, 10], Limits { max_items: 2, max_chars: 100 }), [0..2, 2..3]);
    assert_eq!(batches(&[60, 60, 10], Limits { max_items: 50, max_chars: 100 }), [0..1, 1..3]);
    assert_eq!(batches(&[500, 10], Limits { max_items: 50, max_chars: 100 }), [0..1, 1..2]);
    assert!(batches(&[], Limits { max_items: 1, max_chars: 1 }).is_empty());
}
