//! 第 4 阶段验收 R 组:路由、页面、主题样式。不需要界面,也不需要词典。
//! (R-09 的真实词典部分在 `crates/realdict/tests/render.rs`;R-11 在 `crates/app/src/store.rs`,走程序自己的查询和页面代码。)

use std::fmt::Write as _;
use std::path::Path;

use render::page::{self, LemmaHint, Section};
use render::protocol::{self, Provider, Reply};
use render::{StyleSheet, Theme};

/// 测试用的数据来源:查询 7 有结果页,词典 0、1 有词条页,词典 0 有资源。
struct Fake;

impl Provider for Fake {
    fn page(&self, q: u64) -> Option<String> {
        (q == 7).then(|| "<html>page 7</html>".to_string())
    }
    fn entry(&self, q: u64, d: usize) -> Option<String> {
        (q == 7 && d < 2).then(|| format!("<html>entry {q} {d}</html>"))
    }
    fn resource(&self, d: usize, path: &str) -> Option<Vec<u8>> {
        // 只认这几个路径;回复里带上收到的路径,便于检查解码结果
        let known = ["LM5style.css", "img/a b.png", "img/图.png", "sound/x.mp3", "a/b.js"];
        (d == 0 && known.contains(&path)).then(|| format!("res:{path}").into_bytes())
    }
    fn theme_css(&self) -> String {
        Theme::default().css()
    }
    fn user_style(&self, d: usize) -> String {
        if d == 0 { ".x{color:red}".to_string() } else { String::new() }
    }
}

fn get(path: &str) -> Reply {
    protocol::route(&Fake, path)
}

/// 与 `tests/snapshots/<name>` 比对;不存在或设置了 `UPDATE_SNAPSHOTS=1` 时写入。
fn assert_snapshot(name: &str, actual: &str) {
    // 换行统一成 LF 再比较和保存(git 可能转换换行)
    let actual = &actual.replace("\r\n", "\n");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(name);
    let update = std::env::var("UPDATE_SNAPSHOTS").is_ok_and(|v| v == "1");
    match std::fs::read_to_string(&path) {
        Ok(expected) if !update => {
            let expected = expected.replace("\r\n", "\n");
            assert!(
                expected == *actual,
                "快照 {name} 不一致。确认是有意修改后用 UPDATE_SNAPSHOTS=1 重新生成。\n--- 快照\n{expected}\n--- 实际\n{actual}"
            );
        }
        _ => {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, actual).unwrap();
            eprintln!("已写入快照 {}", path.display());
        }
    }
}

// ------------------------------------------------------------------ 路由

/// R-01:各类路径的状态码和内容类型。
#[test]
fn r01_routes() {
    const HTML: &str = "text/html; charset=utf-8";
    const CSS: &str = "text/css; charset=utf-8";
    const JS: &str = "text/javascript; charset=utf-8";
    for (path, mime, cacheable) in [
        ("/page/7", HTML, false),
        ("/entry/7/0", HTML, false),
        ("/entry/7/1", HTML, false),
        ("/res/0/LM5style.css", CSS, true),
        ("/res/0/a/b.js", JS, true),
        ("/res/0/sound/x.mp3", "audio/mpeg", true),
        ("/theme.css", CSS, false),
        ("/style/0/user.css", CSS, false),
        ("/style/5/user.css", CSS, false),
        ("/style/0/img/%E5%9B%BE.png", "image/png", true),
        ("/qy/fonts/Inter-Regular.ttf", "font/ttf", true),
        ("/qy/page.css", CSS, true),
        ("/qy/shell.js", JS, true),
        ("/qy/entry.js", JS, true),
        ("/qy/online.css", CSS, true),
    ] {
        let r = get(path);
        assert_eq!((r.status, r.mime, r.cacheable), (200, mime, cacheable), "{path}");
    }
    assert_eq!(get("/page/7").body, b"<html>page 7</html>");
    assert_eq!(get("/entry/7/1").body, b"<html>entry 7 1</html>");
    assert_eq!(get("/res/0/LM5style.css").body, b"res:LM5style.css");
    assert_eq!(get("/style/0/user.css").body, b".x{color:red}");
    assert!(get("/style/5/user.css").body.is_empty(), "没有覆盖样式时返回空内容");
    // A-10:覆盖样式旁边的相对地址就是这本词典的资源;旧地址和越界的路径 404
    assert_eq!(get("/style/0/LM5style.css").body, get("/res/0/LM5style.css").body);
    for bad in ["/style/0.css", "/style/x/user.css", "/style/3/%2E%2E/4/user.css", "/style/3/../x", "/qy/fonts/Arial.ttf"] {
        assert_eq!(get(bad).status, 404, "{bad}");
    }
    for path in ["/qy/page.css", "/qy/shell.js", "/qy/entry.js", "/theme.css"] {
        assert!(!get(path).body.is_empty(), "{path}");
    }

    for path in [
        "/page/8",
        "/page/x",
        "/page/",
        "/page",
        "/page/-1",
        "/page/7/extra",
        "/page/99999999999999999999999",
        "/entry/7/2",
        "/entry/8/0",
        "/entry/7",
        "/entry/7/x",
        "/entry/7/-1",
        "/res/1/LM5style.css",
        "/res/0/missing.png",
        "/res/x/LM5style.css",
        "/res/0",
        "/res/0/",
        "/res",
        "/style/x.css",
        "/style/0",
        "/style/0.txt",
        "/qy/nope.js",
        "/qy",
        "/theme.css/x",
        "/nope",
        "/",
        "",
        "//",
        "///",
    ] {
        let r = get(path);
        assert_eq!(r.status, 404, "{path:?}");
        assert!(!r.cacheable, "{path:?}: 404 不应被缓存");
    }

    // 查询串和片段不影响结果
    for (path, same_as) in [
        ("/page/7?x=1", "/page/7"),
        ("/page/7#top", "/page/7"),
        ("/entry/7/0?a=b&c=d#frag", "/entry/7/0"),
        ("/res/0/LM5style.css?v=2", "/res/0/LM5style.css"),
        ("/res/0/LM5style.css#x", "/res/0/LM5style.css"),
        ("/theme.css?t=123", "/theme.css"),
        ("/qy/shell.js?", "/qy/shell.js"),
    ] {
        assert_eq!(get(path), get(same_as), "{path}");
    }

    assert!(protocol::is_resource("/res/0/a.css"));
    assert!(protocol::is_resource("res/0/a.css"));
    assert!(!protocol::is_resource("/page/1"));
    assert!(!protocol::is_resource("/theme.css"));
}

/// R-02:路径解码和不正常的路径。
#[test]
fn r02_path_decoding() {
    assert_eq!(get("/res/0/img/a%20b.png").body, "res:img/a b.png".as_bytes());
    assert_eq!(get("/res/0/img/%E5%9B%BE.png").body, "res:img/图.png".as_bytes());
    assert_eq!(get("/res/0/img/图.png").body, "res:img/图.png".as_bytes());
    assert_eq!(get("/res/0/a%2Fb.js").body, b"res:a/b.js");
    assert_eq!(get("/res/0/img/a%20b.png").mime, "image/png");

    assert_eq!(protocol::percent_decode("a%20b"), "a b");
    assert_eq!(protocol::percent_decode("%E5%9B%BE"), "图");
    assert_eq!(protocol::percent_decode("100%"), "100%");
    assert_eq!(protocol::percent_decode("%"), "%");
    assert_eq!(protocol::percent_decode("%4"), "%4");
    assert_eq!(protocol::percent_decode("%zz"), "%zz");
    assert_eq!(protocol::percent_decode("%41"), "A");
    assert_eq!(protocol::percent_decode("x%41"), "xA");
    assert_eq!(protocol::percent_decode(""), "");

    // 不能逃出该词典的资源:这些路径原样交给词典查找,查不到就是 404
    let long = format!("/res/0/{}", "a/".repeat(5000));
    let long_flat = format!("/res/0/{}.png", "x".repeat(100_000));
    for path in [
        "/res/0/../../x",
        "/res/0/..%2F..%2Fx",
        "/res/0/%2e%2e/%2e%2e/windows/win.ini",
        "/res/0/..\\..\\x",
        "/res/0/C:/Windows/win.ini",
        "/res/0//etc/passwd",
        "/res/0/%00",
        "/res/0/a%00b.png",
        "/res/0/%",
        "/res/0/%%%",
        "/res/0/%e5",
        "/res/0/%e5%9b",
        "/res/0/%ff%fe",
        "/res/0/%图",
        "/res/0/%a图",
        "/res/0/%€",
        "/res/0/%a€",
        "/res/0/图%",
        "/res/0/图%4",
        "/%",
        "%",
        "/res/%30/LM5style.css.bak",
        long.as_str(),
        long_flat.as_str(),
    ] {
        assert_eq!(get(path).status, 404, "{:?}", &path[..path.len().min(60)]);
    }
    // 任意字节组合的 % 序列都不 panic
    for a in ["%", "%4", "%41", "%e5", "é", "€", "图", "a", "/", "?", "#", "\0", " "] {
        for b in ["%", "%4", "%41", "%e5", "é", "€", "图", "a", "/", "?", "#", "\0", " "] {
            for c in ["%", "%4", "é", "€", "图", "a", ""] {
                let p = format!("/res/0/{a}{b}{c}");
                let _ = protocol::percent_decode(&p);
                let _ = get(&p);
            }
        }
    }
}

/// R-03:内容类型。
#[test]
fn r03_mime_types() {
    for (ext, mime) in [
        ("css", "text/css; charset=utf-8"),
        ("js", "text/javascript; charset=utf-8"),
        ("html", "text/html; charset=utf-8"),
        ("htm", "text/html; charset=utf-8"),
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
        ("svg", "image/svg+xml"),
        ("webp", "image/webp"),
        ("bmp", "image/bmp"),
        ("ico", "image/x-icon"),
        ("mp3", "audio/mpeg"),
        ("wav", "audio/wav"),
        ("spx", "audio/ogg"),
        ("ogg", "audio/ogg"),
        ("ttf", "font/ttf"),
        ("otf", "font/otf"),
        ("woff", "font/woff"),
        ("woff2", "font/woff2"),
    ] {
        assert_eq!(protocol::mime_for(&format!("dir/file.{ext}")), mime, "{ext}");
        assert_eq!(protocol::mime_for(&format!("FILE.{}", ext.to_uppercase())), mime, "{ext} 大写");
        assert_eq!(protocol::mime_for(&format!("a.b.c.{ext}")), mime, "{ext} 多个点");
    }
    for path in ["file.xyz", "file", "", ".", "file.", "dir.png/file", "file.exe", "file.css.bak"] {
        assert_eq!(protocol::mime_for(path), "application/octet-stream", "{path:?}");
    }
}

// ------------------------------------------------------------------ 页面

const NASTY: &str = "<script>alert(\"x\")</script>&'q'";

fn assert_escaped(html: &str, what: &str) {
    assert!(!html.contains("<script>alert"), "{what}: 页面里有未转义的 <script>");
    assert!(!html.contains("alert(\"x\")"), "{what}: 页面里有未转义的引号");
    assert!(!html.contains("&'q'"), "{what}: 页面里有未转义的 & 或单引号");
    assert!(
        html.contains("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;&amp;&#39;q&#39;"),
        "{what}: 应以转义后的形式出现"
    );
}

/// R-04:结果页外壳。
#[test]
fn r04_result_page() {
    let sections = [
        Section { dict: 0, title: "朗文 5++", pending: false, local: true, hint: None },
        Section { dict: 2, title: "21 世纪", pending: false, local: true, hint: Some(LemmaHint { from: "went", to: "go" }) },
        Section { dict: 100, title: "必应词典", pending: true, local: false, hint: None },
    ];
    let html = page::result_page(42, "went", &sections);

    // 每本词典一段,按给定顺序
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("页面里没有 {needle}"));
    assert!(at("id=\"d0\"") < at("id=\"d2\"") && at("id=\"d2\"") < at("id=\"d100\""));
    assert_eq!(html.matches("<section").count(), 3);
    assert_eq!(html.matches("<iframe").count(), 3);
    assert!(html.contains("<iframe src=\"/entry/42/0\""));
    assert!(html.contains("<iframe src=\"/entry/42/2\""));
    assert!(html.contains("朗文 5++") && html.contains("21 世纪"));
    // 还没到的在线词典:先隐藏,地址放在 data-src 里,框架不加载
    assert!(html.contains("data-src=\"/entry/42/100\" hidden"));
    assert!(!html.contains("<iframe src=\"/entry/42/100\""));
    // 外壳引用主题和内置文件
    for needle in ["href=\"/theme.css\"", "href=\"/qy/page.css\"", "src=\"/qy/shell.js\"", "<meta charset=\"utf-8\">"] {
        assert!(html.contains(needle), "{needle}");
    }
    assert!(!html.contains("qy-wait"), "有本地结果时不显示等待提示");
    assert_snapshot("result_page.html", &html);

    // 只有在线词典在等时,显示等待提示
    let only_pending =
        page::result_page(1, "x", &[Section { dict: 100, title: "必应", pending: true, local: false, hint: None }]);
    assert!(only_pending.contains("id=\"qy-wait\""));
    // 没有任何词典段
    let empty = page::result_page(1, "x", &[]);
    assert_eq!(empty.matches("<section").count(), 0);
    assert!(!empty.contains("qy-wait"));
}

/// R-05:转义。
#[test]
fn r05_escaping() {
    assert_eq!(page::escape("<a href=\"x\">&'</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;");
    assert_eq!(page::escape("普通文字 plain"), "普通文字 plain");
    assert_eq!(page::escape(""), "");

    let sections = [
        Section { dict: 0, title: NASTY, pending: false, local: true, hint: None },
        Section { dict: 1, title: NASTY, pending: true, local: false, hint: None },
    ];
    assert_escaped(&page::result_page(1, NASTY, &sections), "结果页");
    let hinted = [Section { dict: 0, title: "词典", pending: false, local: true, hint: Some(LemmaHint { from: NASTY, to: NASTY }) }];
    assert_escaped(&page::result_page(1, "x", &hinted), "结果页的词形还原提示");
    assert_escaped(&page::not_found_page(NASTY, &[NASTY.to_string()]), "查不到页");
    assert_escaped(&page::message_page(NASTY), "提示页");
    assert_escaped(&page::welcome_page(NASTY, Some(NASTY)), "没有词典的提示页");
    assert_escaped(&page::no_translator_page(NASTY, true), "没有翻译引擎页");
    assert_escaped(&page::translation_page(NASTY, page::Translation::Done(NASTY), page::Speak { source: true, result: true }), "翻译页");
    assert_escaped(
        &page::translation_page(NASTY, page::Translation::Failed { message: NASTY, button: page::NoticeButton::Retry }, page::Speak::default()),
        "翻译出错页",
    );

    // 第 7 阶段 A-12:在线词条页的每个字段、出错页的说明
    let n = || NASTY.to_string();
    let field = |i: usize| {
        let mut e = render::online::OnlineEntry::default();
        match i {
            0 => e.headword = n(),
            1 => e.prons = vec![(n(), "x".into(), None)],
            2 => e.prons = vec![("美".into(), n(), None)],
            3 => e.prons = vec![("美".into(), "x".into(), Some(n()))],
            4 => e.senses = vec![(n(), "x".into())],
            5 => e.senses = vec![("v.".into(), n())],
            6 => e.forms = vec![(n(), "x".into())],
            7 => e.forms = vec![("过去式".into(), n())],
            8 => e.examples = vec![(n(), "x".into())],
            _ => e.examples = vec![("x".into(), n())],
        }
        e
    };
    for i in 0..10 {
        assert_escaped(&render::online::entry_page(1000, &field(i)), &format!("在线词条页第 {i} 项"));
    }
    assert_escaped(&render::online::error_page(1000, NASTY, true), "在线词典出错页");
    // 发音地址只出现在 data-audio 属性里
    let audio = render::online::entry_page(1000, &field(3));
    assert_eq!(audio.matches("&lt;script&gt;alert").count(), 1, "{audio}");
    assert!(audio.contains("data-audio=\"&lt;script&gt;"));

    // 拼写建议放在属性里:引号必须转义,否则能跳出属性
    let html = page::not_found_page("x", &["a\" onclick=\"evil()".to_string()]);
    assert!(!html.contains("\" onclick=\"evil()"), "{html}");
}

/// R-06:词形还原提示按词典分段显示。
#[test]
fn r06_lemma_hint() {
    // 查 went:朗文直接查到(不提示),牛津经词形还原查到(提示),21 世纪直接查到(不提示)
    let sections = [
        Section { dict: 0, title: "朗文", pending: false, local: true, hint: None },
        Section { dict: 1, title: "牛津", pending: false, local: true, hint: Some(LemmaHint { from: "went", to: "go" }) },
        Section { dict: 2, title: "21 世纪", pending: false, local: true, hint: None },
    ];
    let html = page::result_page(1, "went", &sections);
    assert_eq!(html.matches("class=\"qy-hint\"").count(), 1);
    assert_eq!(html.matches("<b>went</b> 是 <b>go</b> 的变形").count(), 1);

    // 提示在牛津那一段里面:标题之后、框架之前
    let section = |id: &str| {
        let start = html.find(&format!("id=\"{id}\"")).unwrap();
        let end = start + html[start..].find("</section>").unwrap();
        &html[start..end]
    };
    let oxford = section("d1");
    let (title, hint, frame) =
        (oxford.find("qy-dict-title").unwrap(), oxford.find("qy-hint").unwrap(), oxford.find("<iframe").unwrap());
    assert!(title < hint && hint < frame, "{oxford}");
    assert!(!section("d0").contains("qy-hint") && !section("d2").contains("的变形"));

    // 每本都经词形还原查到:每段各一条
    let all: Vec<Section> = (0..3)
        .map(|d| Section { dict: d, title: "词典", pending: false, local: true, hint: Some(LemmaHint { from: "studies", to: "study" }) })
        .collect();
    let html = page::result_page(1, "studies", &all);
    assert_eq!(html.matches("<b>studies</b> 是 <b>study</b> 的变形").count(), 3);

    // 都不是:没有提示
    let none = [Section { dict: 0, title: "词典", pending: false, local: true, hint: None }];
    let html = page::result_page(1, "went", &none);
    assert!(!html.contains("qy-hint") && !html.contains("的变形"));
}

/// R-07:词条页。
#[test]
fn r07_entry_page() {
    // 词条正文里有各种会被"好心"改写的东西:相对路径、实体、脚本、反引号、中文
    let a = "<link href=\"LM5style.css\" rel=\"stylesheet\"><div class=\"e\">&amp; &lt;b&gt; `1` 释义<img src=\"img/a.png\">\
             <a href=\"entry://go\">go</a><script>var x = '</b>';</script></div>"
        .to_string();
    let b = "第二条 <b>正文</b>\r\n".to_string();
    let html = page::entry_page(3, &[a.clone(), b.clone()]);

    assert!(html.contains("<base href=\"/res/3/\">"));
    assert!(html.find("<base").unwrap() < html.find(&a).expect("第一条应原样出现"), "<base> 要在词条之前");
    let (pa, pb) = (html.find(&a).unwrap(), html.find(&b).expect("第二条应原样出现"));
    assert!(pa < pb, "按给定顺序");
    assert_eq!(html.matches(&a).count(), 1);
    assert!(html[pa + a.len()..pb].contains("qy-sep"), "两条之间有分隔");
    assert_eq!(html.matches("qy-sep\">").count(), 1, "两条词条只有一个分隔");

    // 用户覆盖样式在词条之后,脚本在最后
    let style = html.find("href=\"/style/3/user.css\"").expect("引用用户覆盖样式");
    let script = html.find("src=\"/qy/entry.js\"").expect("引用内置脚本");
    assert!(pb < style && style < script);
    assert!(html.trim_end().ends_with("<script src=\"/qy/entry.js\"></script></body></html>"));

    // 一条、零条
    let one = page::entry_page(0, std::slice::from_ref(&b));
    assert!(one.contains(&b) && !one.contains("qy-sep\">"));
    assert!(one.contains("<base href=\"/res/0/\">"));
    let none = page::entry_page(0, &[]);
    assert!(none.contains("src=\"/qy/entry.js\""));
    assert_snapshot("entry_page.html", &html);
}

/// R-08:查不到页。
#[test]
fn r08_not_found_page() {
    let html = page::not_found_page("recieve", &["receive".to_string(), "relieve".to_string()]);
    assert!(html.contains("没有找到") && html.contains("recieve"));
    assert!(html.contains("<a data-word=\"receive\">receive</a>"));
    assert!(html.contains("<a data-word=\"relieve\">relieve</a>"));
    assert!(html.find("data-word=\"receive\"").unwrap() < html.find("data-word=\"relieve\"").unwrap());
    assert_eq!(html.matches("data-word=").count(), 2);
    assert!(html.contains("src=\"/qy/shell.js\""), "点击建议靠外壳脚本处理");
    assert_snapshot("not_found_page.html", &html);

    let none = page::not_found_page("qwertyzxcv", &[]);
    assert!(none.contains("没有找到") && none.contains("qwertyzxcv"));
    assert!(!none.contains("qy-sugg") && !none.contains("data-word") && !none.contains("是不是"));
}

// ------------------------------------------------------------------ 样式

/// R-09(不需要词典的部分):编号样式表的边界情况。
#[test]
fn r09_stylesheet_edge_cases() {
    let ss = StyleSheet::parse("1\n<b>\n</b>\n2\n<i class=\"x\">\n</i>\r\n10\n<u>\n</u>\n");
    assert!(!ss.is_empty());
    assert_eq!(ss.apply("`1`hel.lo`2`int.`10`end"), "<b>hel.lo</b><i class=\"x\">int.</i><u>end</u>");
    // 标记之前的文字原样保留;最后一个样式在结尾闭合
    assert_eq!(ss.apply("前`1`后"), "前<b>后</b>");
    // 不认识的编号、不是数字、不成对的反引号:原样
    for text in ["`9`unknown", "a `x` b", "只有一个 ` 反引号", "`", "``", "```", "`1", "1`", "` 1 `", "`１`全角", ""] {
        assert_eq!(ss.apply(text), text, "{text:?}");
    }
    // 认识和不认识的混在一起
    assert_eq!(ss.apply("`9`a`1`b"), "`9`a<b>b</b>");
    assert_eq!(ss.apply("`1`a`9`b"), "<b>a`9`b</b>");
    // 没有样式表:原样
    let empty = StyleSheet::parse("");
    assert!(empty.is_empty());
    assert_eq!(empty.apply("`1`hello"), "`1`hello");
    // 样式表本身不规整:行数不是 3 的倍数、编号不是数字、空行
    for text in ["1\n<b>", "1", "\n\n\n", "abc\n<b>\n</b>", "1\n<b>\n</b>\n2\n<i>", "\r\n", " 1 \n<b>\n</b>"] {
        let ss = StyleSheet::parse(text);
        let _ = ss.apply("`1`x`2`y");
    }
    assert_eq!(StyleSheet::parse(" 1 \n<b>\n</b>").apply("`1`x"), "<b>x</b>");
    // 很长的输入、很多标记
    let many = "`1`x".repeat(50_000);
    assert_eq!(ss.apply(&many).len(), "<b>x</b>".len() * 50_000);
    let backticks = "`".repeat(100_000);
    assert_eq!(ss.apply(&backticks), backticks);
}

/// R-10:20 套预设主题的样式变量。
#[test]
fn r10_theme_css() {
    const VARS: &[&str] = &[
        "--shell-bg", "--shell-text", "--shell-muted", "--shell-line", "--paper-bg", "--paper-text", "--paper-muted",
        "--paper-line", "--accent", "--accent-on", "--accent-paper", "--font-ui", "--font-head", "--weight-body",
        "--weight-head", "--size-head", "--radius", "--radius-button", "--line-width", "--line-style", "--card-inset",
        "--card-border", "--example-rule", "--example-bg", "--example-radius",
    ];
    const COLORS: usize = 11;
    let mut out = format!("/* 每套预设前面相同的 @font-face */
{}", render::fonts::font_face_css());
    let mut names = std::collections::HashSet::new();
    for n in 1..=render::theme::PRESET_COUNT {
        let t = Theme::preset(n).unwrap_or_else(|| panic!("预设 {n} 不存在"));
        let full = t.css();
        // A-08:前面是打包字体的 @font-face(只指向本程序的 /qy/fonts/),后面是一条 :root 规则
        let css = full.strip_prefix(&render::fonts::font_face_css()).expect("以 @font-face 开头");
        assert!(!full.contains("http"), "预设 {n}: 不引用外部地址");
        assert!(css.starts_with(":root {") && css.trim_end().ends_with('}'), "预设 {n}: {css}");
        assert_eq!(css.matches('{').count(), 1, "预设 {n}: 只应有一条规则");
        assert_eq!(css.matches('}').count(), 1, "预设 {n}");
        for v in VARS {
            let decl = format!("{v}: ");
            assert_eq!(css.matches(&decl).count(), 1, "预设 {n}: {v} 应恰好出现一次");
            let value = css.split(&decl).nth(1).unwrap().split(';').next().unwrap().trim();
            assert!(!value.is_empty() && !value.contains('\n'), "预设 {n}: {v} 的值是 {value:?}");
            if VARS.iter().position(|x| x == v).unwrap() < COLORS {
                assert!(
                    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                    "预设 {n}: {v} 应是 #RRGGBB,实际 {value:?}"
                );
            }
        }
        let scheme = if t.palette.paper_is_dark() { "color-scheme: dark;" } else { "color-scheme: light;" };
        assert!(css.contains(scheme), "预设 {n}");
        assert!(names.insert(t.display_name()), "预设 {n} 的名字重复: {}", t.display_name());
        writeln!(out, "/* {} */\n{css}", t.display_name()).unwrap();
    }
    assert!(Theme::preset(0).is_none());
    assert!(Theme::preset(render::theme::PRESET_COUNT + 1).is_none());
    assert!(Theme::preset(255).is_none());
    assert_eq!(Theme::default(), Theme::preset(render::theme::DEFAULT_PRESET).unwrap());
    assert_snapshot("theme_presets.css", &out);
}

/// A-15(页面部分):没有可用词典的提示页。带按钮时按钮指向 设置 · 词典;不带时没有按钮。
#[test]
fn a15_welcome_page() {
    let with = page::welcome_page("还没有词典", Some("添加词典"));
    assert!(with.contains("还没有词典"));
    assert!(with.contains(r#"<a class="qy-button qy-welcome-button" data-settings="dicts">添加词典</a>"#), "{with}");
    let without = page::welcome_page("正在加载词典…", None);
    assert!(without.contains("正在加载词典…"));
    assert!(!without.contains("qy-button"));
    // 外壳脚本把 data-settings 的值带进消息,没有值时仍是原来的消息
    let js = String::from_utf8(render::protocol::route(&Fake, "/qy/shell.js").body).unwrap();
    assert!(js.contains("{ t: 'settings', tab: s.dataset.settings }"));
    assert!(js.contains("{ t: 'settings' }"));
}

/// A-06:20 套预设与设计稿一致。颜色和名字读 `docs/ui-drafts/screens.html` 的 `THEMES`、`NAMES`;
/// 形状逐项对照设计文档 3.4 的表。
#[test]
fn a06_presets_match_design() {
    use render::theme::{Decoration, ExampleStyle, Selection, StyleId, TabStyle};
    let html = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui-drafts/screens.html"))
        .expect("读 screens.html");
    let names_line = html.lines().find(|l| l.starts_with("const NAMES = [")).expect("NAMES");
    let names: Vec<&str> =
        names_line.split('[').nth(1).unwrap().split(']').next().unwrap().split(',').map(|s| s.trim().trim_matches('\'')).collect();
    let themes: Vec<&str> = html
        .lines()
        .skip_while(|l| !l.starts_with("const THEMES = ["))
        .skip(1)
        .take_while(|l| !l.starts_with("];"))
        .filter(|l| l.trim_start().starts_with("{s:"))
        .collect();
    assert_eq!((names.len(), themes.len()), (20, 20));
    let field = |line: &str, key: &str| -> Option<String> {
        let pat = format!("{key}:'");
        let i = line.find(&format!(",{pat}")).map(|i| i + 1).or_else(|| line.find(&format!(" {pat}")).map(|i| i + 1))?;
        Some(line[i + pat.len()..].split('\'').next().unwrap().to_string())
    };
    let styles = [StyleId::Swiss, StyleId::Japanese, StyleId::Linear, StyleId::German, StyleId::Cute];
    for (i, line) in themes.iter().enumerate() {
        let n = i as u8 + 1;
        let t = Theme::preset(n).unwrap();
        let p = &t.palette;
        assert_eq!(p.name, names[i], "预设 {n} 的名字");
        let s: usize = line.trim_start()[3..].split(',').next().unwrap().parse().unwrap();
        assert_eq!(t.shape.id, styles[s], "预设 {n} 的风格");
        for (key, ours) in [
            ("sb", p.shell_bg),
            ("st", p.shell_text),
            ("sm", p.shell_muted),
            ("sl", p.shell_line),
            ("pb", p.paper_bg),
            ("pt", p.paper_text),
            ("pm", p.paper_muted),
            ("pl", p.paper_line),
            ("ac", p.accent),
            ("oa", p.accent_on),
        ] {
            assert_eq!(Some(ours.css()), field(line, key).map(|v| v.to_uppercase()), "预设 {n} 的 {key}");
        }
        assert_eq!(p.accent_paper.map(|c| c.css()), field(line, "pa").map(|v| v.to_uppercase()), "预设 {n} 的 pa");
    }
    // 设计 3.4 的表:(界面字体首选, 词头字体首选, 正文字重, 词头字重, 词头字号, 控件/窗口/按钮圆角,
    // 分隔线宽度, 虚线, 标题栏分隔线, 内嵌卡片, 选中项, 标签, 例句块, 装饰)
    type Row = (&'static str, &'static str, u16, u16, f32, [f32; 3], f32, bool, f32, Option<(f32, f32)>, Selection, TabStyle, ExampleStyle, Decoration);
    let table: [(StyleId, Row); 5] = [
        (StyleId::Swiss, ("Helvetica", "Helvetica", 400, 800, 46., [0., 0., 0.], 2., false, 2., None, Selection::Fill, TabStyle::BoldText, ExampleStyle::LeftRule, Decoration::None)),
        (StyleId::Japanese, ("Yu Gothic UI", "Georgia", 300, 400, 36., [2., 2., 2.], 1., false, 0., None, Selection::Dot, TabStyle::Underline, ExampleStyle::ThinLeftRule, Decoration::None)),
        (StyleId::Linear, ("Inter", "Inter", 400, 600, 28., [6., 10., 6.], 1., false, 0., Some((6., 1.)), Selection::SoftPill, TabStyle::SoftPill, ExampleStyle::TintedLeftRule, Decoration::None)),
        (StyleId::German, ("Bahnschrift", "Bahnschrift", 400, 500, 32., [3., 4., 14.], 1., false, 1., None, Selection::BoldTrailingDot, TabStyle::Segmented, ExampleStyle::LeftRule, Decoration::SignalDot)),
        (StyleId::Cute, ("Nunito", "Nunito", 500, 800, 34., [10., 16., 14.], 2., true, 0., Some((8., 2.)), Selection::SolidPill, TabStyle::Pills, ExampleStyle::AccentBlock, Decoration::Flower)),
    ];
    for (id, (ui, head, bw, hw, hs, radii, lw, dashed, tbr, card, sel, tabs, ex, deco)) in table {
        let s = render::theme::shape(id);
        assert_eq!(s.ui_font.split(',').next().unwrap().trim(), ui, "{id:?}");
        assert_eq!(s.head_font.split(',').next().unwrap().trim(), head, "{id:?}");
        assert_eq!((s.body_weight, s.head_weight, s.head_size), (bw, hw, hs), "{id:?}");
        assert_eq!([s.control_radius, s.window_radius, s.button_radius], radii, "{id:?}");
        assert_eq!((s.line_width, s.line_dashed, s.titlebar_rule, s.paper_card), (lw, dashed, tbr, card), "{id:?}");
        assert_eq!((s.selection, s.tabs, s.example, s.decoration), (sel, tabs, ex, deco), "{id:?}");
    }
}

/// T-05:64 KB 覆盖样式的校验、一份主题的 `to_theme`,发布构建,20 次中位数。
/// `cargo test --release -p render --test render -- --ignored style_speed`
#[test]
#[ignore]
fn style_speed() {
    use std::time::Instant;
    let unit = ".qy-a > .b:hover { color: #123456; background: url(img/a.png); content: 'x'; }\n";
    let css = unit.repeat(render::user_css::MAX_BYTES / unit.len());
    let median = |f: &dyn Fn()| {
        let mut v: Vec<f64> = (0..20)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        v.sort_by(f64::total_cmp);
        v[10]
    };
    let validate = median(&|| {
        render::user_css::validate(std::hint::black_box(&css)).unwrap();
    });
    let file = render::theme_file::ThemeFile::from_theme(&Theme::default());
    let to_theme = median(&|| {
        std::hint::black_box(&file).to_theme(true).unwrap();
    });
    println!("T-05 validate {} 字节: {validate:.3} ms;to_theme: {to_theme:.4} ms", css.len());
    // 阈值已确认(第 8 阶段验收 2.5);只在发布构建下有意义
    if !cfg!(debug_assertions) {
        assert!(validate <= 0.5, "T-05 校验 {validate:.3} ms,阈值 0.5 ms");
        assert!(to_theme <= 0.01, "T-05 to_theme {to_theme:.4} ms,阈值 0.01 ms");
    }
}
