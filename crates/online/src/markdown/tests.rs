//! 第 13 阶段 A-01 ~ A-13、A-18、A-19。

use super::*;

fn sample(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/markdown").join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n")
}

const SAMPLES: [&str; 5] = ["readme_en.md", "readme_zh.md", "nested_lists.md", "tables.md", "edge.md"];

// ---------------------------------------------------------------- 识别

/// A-01、A-02:技术要点 2.5 的用例表
#[test]
fn detect_cases() {
    let no: [(&str, &[&str]); 18] = [
        ("I like apples.", &[]),
        ("1. Hello", &[]),
        ("1. Open the file.\n2. Save it.", &["list"]),
        ("- milk\n- eggs\n- bread", &["list"]),
        ("5 * 3 * 2 = 30", &[]),
        ("Use my_var_name and *args here", &[]),
        ("Call __init__ first", &["strong"]),
        ("# 1 priority", &["heading1"]),
        ("> Thanks for the update.\n> See you.", &["quote"]),
        ("See section [3] for details (page 5).", &[]),
        ("arr[i](x) is a call", &[]),
        ("C# and F# are languages.\nI use C# daily.", &[]),
        ("Visit https://example.com/a_b_c now", &[]),
        ("[1] Smith, J. (2020). Title.", &[]),
        ("【注意】(重要)请勿触摸", &[]),
        ("Name\n----\nAge", &["rule"]),
        ("```\ncode without closing", &[]),
        ("a | b | c", &[]),
    ];
    for (i, (t, weak)) in no.iter().enumerate() {
        let e = evidence(t);
        assert!(!e.is_markdown(), "N{}: {t:?} {e:?}", i + 1);
        assert!(e.strong.is_empty(), "N{}: {e:?}", i + 1);
        assert_eq!(e.weak, *weak, "N{}: {t:?}", i + 1);
    }
    let yes: [(&str, &[&str], &[&str]); 19] = [
        ("# Title\n\nSome text.", &["heading"], &[]),
        ("```rust\nfn main() {}\n```", &["fence"], &[]),
        ("| Name | Age |\n|---|---|\n| Tom | 3 |", &["table"], &[]),
        ("See [the docs](https://example.com) for details.", &["link"], &[]),
        ("![logo](logo.png)", &["link"], &[]),
        ("- [ ] write tests\n- [x] fix bug", &["task"], &["list"]),
        ("- **Bold** item\n- other item", &["strong"], &["list"]),
        ("> Note: run `npm i` first", &["code"], &["quote"]),
        ("Title\n=====\nBody text", &["setext"], &[]),
        ("1. Run `make`\n2. Done", &["code"], &["list"]),
        ("Read [the guide][g].\n\n[g]: https://example.com/guide", &["link"], &[]),
        ("## 安装\n\n运行下面的命令。", &["heading"], &[]),
        ("---\n\n**Note** this is important", &["strong"], &["rule"]),
        ("```bash\n# install\nnpm i\n```", &["fence"], &[]),
        ("~~~\ncode\n~~~", &["fence"], &[]),
        // 句子里只有一处加粗、删除线或行内代码也算(原来是弱特征,引擎把 `**` 改成引号)
        ("but slowly they **drip away**.", &["strong"], &[]),
        ("**Warning:** do not touch", &["strong"], &[]),
        ("我们用 **React** 写前端", &["strong"], &[]),
        ("Run `git status` first.", &["code"], &[]),
    ];
    for (i, (t, strong, weak)) in yes.iter().enumerate() {
        let e = evidence(t);
        assert!(e.is_markdown(), "P{}: {t:?} {e:?}", i + 1);
        assert_eq!(e.strong, *strong, "P{}: {t:?}", i + 1);
        assert_eq!(e.weak, *weak, "P{}: {t:?}", i + 1);
    }
    // P16:README 全文
    let e = evidence(&sample("readme_en.md"));
    // "Why Lantern?" 下面是 `---`:规则里 Setext 只认 `===`(技术要点 2.2),`---` 算分隔线
    assert_eq!(e.strong, ["fence", "table", "link", "heading", "task", "strong", "code"]);
    assert_eq!(e.weak, ["list", "quote", "rule"]);
    // 不是 Markdown 的对照样例
    for f in ["plain_steps.txt", "plain_email.txt", "plain_paragraphs.txt"] {
        assert!(!is_markdown(&sample(f)), "{f}: {:?}", evidence(&sample(f)));
    }
}

/// A-03:5000 字的识别少于 2 毫秒(20 次中位数,调试构建)
#[test]
fn detect_speed() {
    let base: String = sample("readme_en.md").lines().filter(|l| !l.starts_with("```")).collect::<Vec<_>>().join("\n");
    let mut text = String::new();
    while text.chars().count() < 5000 {
        text.push_str(&base);
        text.push('\n');
    }
    let text: String = text.chars().take(5000).collect();
    let mut times: Vec<f64> = (0..20)
        .map(|_| {
            let t = std::time::Instant::now();
            std::hint::black_box(is_markdown(&text));
            t.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    times.sort_by(f64::total_cmp);
    assert!(times[10] < 2., "中位数 {} ms", times[10]);
}

// ---------------------------------------------------------------- 解析和分段

/// X4:位置是字节
#[test]
fn offsets_are_bytes() {
    let t = "中文 **粗体** 和 `code`";
    let p = plan(t);
    let seg = &p.segments[0];
    let Run::Pair { open, close, .. } = &seg.runs[1] else { panic!("{:?}", seg.runs) };
    assert_eq!(&t[open.clone()], "**");
    assert_eq!(&t[close.clone()], "**");
    let Run::Atom { src, label, .. } = &seg.runs[3] else { panic!("{:?}", seg.runs) };
    assert_eq!(&t[src.clone()], "`code`");
    assert_eq!(label, "code");
}

/// A-04:不成段的部分;段的种类
#[test]
fn plan_segments() {
    let p = plan(&sample("edge.md"));
    let texts: Vec<String> = p.segments.iter().map(Segment::text).collect();
    // YAML、缩进代码块不成段
    assert!(!texts.iter().any(|t| t.contains("title:") || t.contains("indented code")), "{texts:#?}");
    assert_eq!(p.segments[0].kind, SegKind::Heading(1));
    // $5 and $10 不当公式
    assert!(texts.iter().any(|t| t.contains("$5 and $10")), "{texts:#?}");
    // 转义去掉了
    assert!(texts.iter().any(|t| t.contains("*not emphasis*")), "{texts:#?}");
    // 表格:每格一段,只有数字的不成段
    let t = plan(&sample("tables.md"));
    let cells = t.segments.iter().filter(|s| s.kind == SegKind::TableCell).count();
    assert!(cells > 120, "{cells}");
    assert!(!t.segments.iter().any(|s| s.text().trim() == "42" || s.text().trim() == "1.5"));
    // 软换行并成一个空格
    let r = plan("Line one\nline two");
    assert_eq!(r.segments[0].text(), "Line one line two");
    let z = plan("第一行\n第二行");
    assert_eq!(z.segments[0].text(), "第一行第二行");
}

// ---------------------------------------------------------------- 编码

/// A-06、A-08:技术要点 3.2 的例子
#[test]
fn encode_examples() {
    let cases = [
        ("Use **bold** words", "Use <b id=\"1\">bold</b> words", "Use {{1}}bold{{/1}} words"),
        (
            "Run `cargo build` first",
            "Run <code id=\"1\" translate=\"no\" class=\"notranslate\">cargo build</code> first",
            "Run {{1}} first",
        ),
        ("See [the docs](https://x.y/a) now", "See <a id=\"1\">the docs</a> now", "See {{1}}the docs{{/1}} now"),
        ("**see [x](u)** & more", "<b id=\"1\">see <a id=\"2\">x</a></b> &amp; more", "{{1}}see {{2}}x{{/2}}{{/1}} & more"),
        ("a < b and more", "a &lt; b and more", "a < b and more"),
    ];
    for (src, html, ph) in cases {
        let p = plan(src);
        assert_eq!(p.segments.len(), 1, "{src}");
        assert_eq!(encode(&p.segments[0], Markup::Html).as_deref(), Some(html), "{src}");
        assert_eq!(encode(&p.segments[0], Markup::Placeholder).as_deref(), Some(ph), "{src}");
    }
    // 原文里有 {{ 的不能用占位符
    let p = plan("Use {{name}} and **bold** here");
    assert_eq!(encode(&p.segments[0], Markup::Placeholder), None);
}

// ---------------------------------------------------------------- 解码

fn seg(src: &str) -> Segment {
    plan(src).segments.remove(0)
}

/// A-07:HTML 解码的容错
#[test]
fn decode_html_tolerance() {
    let s = seg("Use **bold** and [a link](https://x.y) or `code` here");
    let ok = |t: &str| decode(&s, t, Markup::Html, false);
    // 大写、单引号、没有引号、多余空格、实体、标签挪了位置
    for t in [
        "Use <B ID='1'>bold</B> and <a id=2>a link</a> or <code id=\"3\">x</code> here",
        "Use < b id = \"1\" >bold</b> and <a id=\"2\">a link</a> or <code id=\"3\">code</code> here",
        "<a id=\"2\">a link</a> &amp; <b id=\"1\">bold</b> &#39;use&#x27; &nbsp;<code id=\"3\"></code>",
    ] {
        assert!(ok(t).is_ok(), "{t}: {:?}", ok(t));
    }
    // 编号丢了、重复、不配对、不认识
    for (t, e) in [
        ("Use bold and <a id=\"2\">a link</a> or <code id=\"3\"></code> here", DecodeError::Missing(1)),
        ("<b id=\"1\">x</b> <b id=\"1\">y</b> <a id=\"2\">z</a> <code id=\"3\"></code>", DecodeError::Duplicate(1)),
        ("<b id=\"1\">a <a id=\"2\">b</b> c</a> <code id=\"3\"></code>", DecodeError::BadMarkup),
        ("<p>Use</p> <b id=\"1\">x</b>", DecodeError::BadMarkup),
        ("<b id=\"9\">x</b>", DecodeError::Unknown(9)),
        ("<b id=\"1\">x</b> <a id=\"2\"></a> <code id=\"3\"></code>", DecodeError::EmptyLink(2)),
        ("", DecodeError::Empty),
    ] {
        let r = ok(t);
        assert!(r.is_err(), "{t}: {r:?}");
        if e != DecodeError::BadMarkup {
            assert_eq!(r, Err(e), "{t}");
        }
    }
    // 强调里空了:去掉这处强调,不算失败
    let r = ok("<b id=\"1\"> </b>and <a id=\"2\">x</a> <code id=\"3\"></code>").unwrap();
    assert!(!r.iter().any(|o| matches!(o, Out::Pair(1, _))));
}

/// A-08:占位符的解码
#[test]
fn decode_placeholder() {
    let s = seg("Use **bold** and `code` here");
    for t in ["用{{1}}粗体{{/1}}和{{2}}", "用｛｛1｝｝粗体｛｛/1｝｝和 {{ 2 }}", "{ {1} }粗体{ { / 1 } }{{2}}"] {
        assert!(decode(&s, t, Markup::Placeholder, true).is_ok(), "{t}: {:?}", decode(&s, t, Markup::Placeholder, true));
    }
    assert!(decode(&s, "用粗体和{{2}}", Markup::Placeholder, true).is_err());
    assert!(decode(&s, "{{1}}x{{/2}}{{2}}", Markup::Placeholder, true).is_err());
}

/// A-11:译成中文时去掉标记两边的空格
#[test]
fn cjk_spaces() {
    let p = plan("Use **bold** words");
    let s = &p.segments[0];
    let out = decode(s, "使用 <b id=\"1\">粗体</b> 词", Markup::Html, true).unwrap();
    assert_eq!(write_segment(&p, s, &out), "使用**粗体**词");
    // 英文不去
    let out = decode(s, "Use <b id=\"1\">bold</b> words", Markup::Html, false).unwrap();
    assert_eq!(write_segment(&p, s, &out), "Use **bold** words");
    // 强调紧挨标点、重新解析后没了:外侧加空格
    let p = plan("say **\"note\"** now");
    let s = &p.segments[0];
    let out = decode(s, "说<b id=\"1\">“注意”</b>现在", Markup::Html, true).unwrap();
    let w = write_segment(&p, s, &out);
    assert_eq!(count_emphasis(&parse(&w)), 1, "{w}");
}

// ---------------------------------------------------------------- 转义

/// A-10
#[test]
fn escaping() {
    let p = plan("Plain words here");
    let s = &p.segments[0];
    let w = write_segment(&p, s, &[Out::Text("a*b_c `d` [e] <f> \\g ~h".into())]);
    assert_eq!(w, "a\\*b\\_c \\`d\\` \\[e\\] \\<f\\> \\\\g \\~h");
    for (t, want) in [("# x", "\\# x"), ("- x", "\\- x"), ("+ x", "\\+ x"), ("1. x", "1\\. x"), ("> x", "\\> x")] {
        assert_eq!(write_segment(&p, s, &[Out::Text(t.into())]), want);
    }
    assert_eq!(write_segment(&p, s, &[Out::Text("a &amp; b & c".into())]), "a &amp;amp; b & c");
    let t = plan("| a | b |\n|---|---|\n| one | two |");
    let cell = t.segments.iter().find(|s| s.kind == SegKind::TableCell).unwrap();
    assert_eq!(write_segment(&t, cell, &[Out::Text("x | y\nz".into())]), "x \\| y z");
}

// ---------------------------------------------------------------- 结构不变

/// 块的结构:标题级别、列表(有序、深度)、表格行列、引用层数、代码块
fn shape(text: &str) -> Vec<String> {
    fn go(n: &Node, depth: usize, out: &mut Vec<String>) {
        match n {
            Node::Heading(h) => out.push(format!("h{}", h.depth)),
            Node::List(l) => out.push(format!("list:{}:{depth}", l.ordered)),
            Node::Table(t) => {
                let cols = t.children.first().and_then(|r| r.children()).map_or(0, Vec::len);
                out.push(format!("table:{}x{cols}", t.children.len()))
            }
            Node::Blockquote(_) => out.push(format!("quote:{depth}")),
            Node::Code(_) => out.push("code".into()),
            Node::ThematicBreak(_) => out.push("hr".into()),
            _ => {}
        }
        let d = depth + usize::from(matches!(n, Node::List(_) | Node::Blockquote(_)));
        if let Some(k) = n.children() {
            k.iter().for_each(|k| go(k, d, out));
        }
    }
    let mut out = Vec::new();
    go(&parse(text), 0, &mut out);
    out
}

/// 假引擎:只改标记外面的文字
fn fake(encoded: &str, markup: Markup, f: &dyn Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut String| {
        if !text.is_empty() {
            let t = if markup == Markup::Html { decode_entities(text) } else { text.clone() };
            let t = f(&t);
            out.push_str(&if markup == Markup::Html { escape_html(&t) } else { t });
            text.clear();
        }
    };
    let mut i = 0;
    while i < encoded.len() {
        let rest = &encoded[i..];
        let tag_len = match markup {
            Markup::Html if rest.starts_with("<code") => rest.find("</code>").map(|e| e + 7),
            Markup::Html if rest.starts_with('<') => rest.find('>').map(|e| e + 1),
            Markup::Placeholder if rest.starts_with("{{") => rest.find("}}").map(|e| e + 2),
            _ => None,
        };
        if let Some(n) = tag_len {
            flush(&mut text, &mut out);
            out.push_str(&rest[..n]);
            i += n;
        } else {
            let c = rest.chars().next().unwrap();
            text.push(c);
            i += c.len_utf8();
        }
    }
    flush(&mut text, &mut out);
    out
}

/// 走一遍:编码 → 假引擎 → 解码(失败走第二级)→ 组装
fn run_fake(text: &str, markup: Markup, f: &dyn Fn(&str) -> String, mangle: &mut dyn FnMut(String) -> String) -> String {
    let p = plan(text);
    let outs: Vec<Vec<Out>> = p
        .segments
        .iter()
        .map(|s| {
            let first = encode(s, markup).map(|e| mangle(fake(&e, markup, f)));
            match first.as_deref().map(|t| decode(s, t, markup, false)) {
                Some(Ok(o)) => o,
                _ => {
                    let done: Vec<(usize, String)> = pieces(s).into_iter().map(|(k, t)| (k, f(&t))).collect();
                    with_pieces(s, &done, false)
                }
            }
        })
        .collect();
    let result = assemble(&p, &outs);
    // 假引擎不调换先后:逐项、按顺序相同
    assert_eq!(protected(&result), protected(text), "受保护的部分变了:\n{result}");
    result
}

type FakeEngine = Box<dyn Fn(&str) -> String>;

fn engines() -> Vec<(&'static str, FakeEngine)> {
    vec![
        ("upper", Box::new(|t: &str| t.to_uppercase())),
        ("prefix", Box::new(|t: &str| format!("译:{t}"))),
        ("han", Box::new(|t: &str| t.chars().map(|c| if c.is_alphabetic() { '汉' } else { c }).collect())),
        ("reverse", Box::new(|t: &str| t.split(' ').rev().collect::<Vec<_>>().join(" "))),
    ]
}

/// A-05:四个假引擎、三种标记、全部样例(含 CRLF),结构不变、受保护的部分逐字节相同
#[test]
fn structure_kept() {
    let mut docs: Vec<(String, String)> = SAMPLES.iter().map(|n| (n.to_string(), sample(n))).collect();
    docs.push(("readme_en.md (CRLF)".into(), sample("readme_en.md").replace('\n', "\r\n")));
    for (name, text) in &docs {
        let want = shape(text);
        for (engine, f) in engines() {
            for markup in [Markup::Html, Markup::Placeholder] {
                let out = run_fake(text, markup, f.as_ref(), &mut |s| s);
                assert_eq!(shape(&out), want, "{name} {engine} {markup:?}\n{out}");
            }
        }
    }
}

/// 第一级应当几乎都成功(假引擎不碰标记)
#[test]
fn first_level_succeeds() {
    let text = sample("readme_en.md");
    let p = plan(&text);
    for s in &p.segments {
        for markup in [Markup::Html, Markup::Placeholder] {
            let e = encode(s, markup).unwrap();
            let t = fake(&e, markup, &|t| t.to_uppercase());
            assert!(decode(s, &t, markup, false).is_ok(), "{markup:?} {e} → {t}: {:?}", decode(s, &t, markup, false));
        }
    }
}

/// A-09:乱改测试。固定种子,每段编码结果随机破坏 1000 次,受保护的部分仍逐字节相同、不崩溃
#[test]
fn mangle_never_breaks_protected() {
    let text = sample("readme_en.md");
    let mut seed: u64 = 0x5eed_1234;
    let mut rnd = move |n: usize| -> usize {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for round in 0..1000 {
        let markup = if round % 2 == 0 { Markup::Html } else { Markup::Placeholder };
        let mut mangle = |s: String| -> String {
            let chars: Vec<char> = s.chars().collect();
            let n = chars.len();
            match rnd(6) {
                0 if n > 0 => {
                    let (a, b) = (rnd(n), rnd(n));
                    let (a, b) = (a.min(b), a.max(b));
                    chars[..a].iter().chain(&chars[b..]).collect()
                }
                1 => format!("{s}{s}"),
                2 => s.replacen("id=\"1\"", "id=\"2\"", 1).replacen("{{1}}", "{{2}}", 1),
                3 => chars[..n / 2].iter().collect(),
                4 => {
                    let at = rnd(n + 1);
                    let mut c = chars.clone();
                    c.insert(at, '<');
                    c.into_iter().collect::<String>().replacen('<', "</b>", 1)
                }
                _ => s.replace("</a>", "").replace("{{/1}}", ""),
            }
        };
        run_fake(&text, markup, &|t: &str| t.to_string(), &mut mangle);
    }
}

// ---------------------------------------------------------------- 语言识别

/// A-13:Markdown 原文只看正文
#[test]
fn prose_detect() {
    use crate::translate::{Target, detect, score};
    let zh = sample("readme_zh.md");
    let whole = score(&zh);
    let body = score(&prose(&zh));
    assert!(whole.en > whole.zh, "整段 {whole:?}");
    assert!(body.zh > body.en, "正文 {body:?}");
    assert_eq!(detect(&prose(&zh)), Target::Chinese);
    let pr = prose(&zh);
    assert!(!pr.contains("fn build") && !pr.contains("is_draft"), "{pr}");
}

// ---------------------------------------------------------------- 界面用

/// A-18:预览用的源码里没有图片
#[test]
fn display_source_has_no_images() {
    let d = display_source(&sample("readme_en.md"));
    fn has_image(n: &Node) -> bool {
        matches!(n, Node::Image(_) | Node::ImageReference(_)) || n.children().is_some_and(|k| k.iter().any(has_image))
    }
    assert!(!has_image(&parse(&d)), "{d}");
    assert!(d.contains("[图片:Screenshot of the main window](docs/shot.png)"), "{d}");
    assert!(d.contains("[图片:build](https://ci.example/x)"), "{d}");
    assert_eq!(display_source("no images **here**"), "no images **here**");
}

/// A-19:着色区间
#[test]
fn highlights() {
    let t = sample("readme_en.md");
    let spans = highlight_spans(&t);
    assert!(!spans.is_empty());
    for (r, _) in &spans {
        assert!(t.is_char_boundary(r.start) && t.is_char_boundary(r.end) && r.start < r.end, "{r:?}");
    }
    let kinds: std::collections::BTreeSet<Span> = spans.iter().map(|s| s.1).collect();
    for k in [Span::HeadingMark, Span::Heading, Span::ListMark, Span::QuoteMark, Span::Quote, Span::EmphMark, Span::Strong, Span::Emph, Span::Delete, Span::Code, Span::LinkText, Span::LinkDest, Span::TableMark, Span::Rule, Span::Html] {
        assert!(kinds.contains(&k), "{k:?}");
    }
    // 围栏里只有"代码"一种
    let fence = t.find("```rust").unwrap();
    let fence_end = t[fence..].find("}\n```").unwrap() + fence;
    assert!(spans.iter().filter(|(r, _)| r.start > fence && r.end < fence_end).all(|(_, s)| *s == Span::Code));
    // 外层在前
    for w in spans.windows(2) {
        assert!(w[0].0.start < w[1].0.start || w[0].0.end >= w[1].0.end, "{w:?}");
    }
    // 不是 Markdown 时为空
    assert!(highlight_spans("I like *apples*.").is_empty());
    // 含汉字
    let z = sample("readme_zh.md");
    for (r, _) in highlight_spans(&z) {
        assert!(z.is_char_boundary(r.start) && z.is_char_boundary(r.end));
    }
}

/// 第二级拆开翻译后拼回:译成中文时只去掉挨着汉字的空格,挨着英文的照留(沙盒 W-05 的截图查出)
#[test]
fn pieces_keep_latin_spaces() {
    let p = plan("Read the **getting started** guide now");
    let s = &p.segments[0];
    let ps = pieces(s);
    let zh: Vec<(usize, String)> = ps.iter().map(|(i, t)| (*i, if t.starts_with("Read") { "阅读".into() } else { format!("x:{t}") })).collect();
    let out = with_pieces(s, &zh, true);
    let md = write_segment(&p, s, &out);
    // "阅读" 后面挨着汉字的空格去掉;"x:getting started" 两边是英文,空格留着
    assert_eq!(md, "阅读**x:getting started** x:guide now", "{md}");
}
