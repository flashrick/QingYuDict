//! 生成结果页外壳和各词典词条页的 HTML。
//!
//! 外壳:每本有结果的词典一个内嵌框架(iframe),各自加载 `/entry/<查询>/<词典>`,
//! 词典自带的样式和脚本互不干扰(架构文档 6.2)。

/// HTML 转义。
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn head(title: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title>\
         <link rel=\"stylesheet\" href=\"/theme.css\"><link rel=\"stylesheet\" href=\"/qy/page.css\">\
         <script src=\"/qy/keys.js\"></script><script src=\"/qy/shell.js\"></script></head>",
        escape(title)
    )
}

/// 结果页里的一本词典。
pub struct Section<'a> {
    /// 词典的编号(本地词典是它在词典库里的位置,在线词典另有一段编号)
    pub dict: usize,
    pub title: &'a str,
    /// 结果还没到(在线词典):先占位、隐藏,到了再由 `qy.reveal` 显示
    pub pending: bool,
    /// 本地词典(词条页是词典自己的 HTML):段上加 `data-local`,深色主题的"纸"只加在这些段上
    pub local: bool,
    /// 这本词典是经词形还原查到的:在这一段的标题下显示"`from` 是 `to` 的变形"
    pub hint: Option<LemmaHint<'a>>,
}

/// 词形还原提示:`from` 是 `to` 的变形。
///
/// 提示按词典分段显示:同一个词在各本词典里查到的方式可能不同(`went` 在朗文里有自己的词条,
/// 在牛津里要还原成 `go`),只有经词形还原查到的那几段才显示。
#[derive(Debug, Clone, Copy)]
pub struct LemmaHint<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

/// 有结果时的外壳。
pub fn result_page(query_id: u64, query: &str, sections: &[Section]) -> String {
    let mut html = head(query);
    html.push_str("<body>");
    // 一个本地结果都没有、只能等在线词典时,先显示一行等待提示
    if !sections.is_empty() && sections.iter().all(|s| s.pending) {
        html.push_str("<div class=\"qy-center\" id=\"qy-wait\">正在查询在线词典…</div>");
    }
    for s in sections {
        let (d, q, t) = (s.dict, query_id, escape(s.title));
        let local = if s.local { " data-local" } else { "" };
        let hint = s.hint.map_or_else(String::new, |h| {
            format!("<div class=\"qy-hint\"><b>{}</b> 是 <b>{}</b> 的变形</div>", escape(h.from), escape(h.to))
        });
        if s.pending {
            html.push_str(&format!(
                "<section class=\"qy-dict\" id=\"d{d}\" data-dict=\"{d}\"{local} data-src=\"/entry/{q}/{d}\" hidden>\
                 <div class=\"qy-dict-title\">{t}</div>{hint}\
                 <iframe scrolling=\"no\" title=\"{t}\"></iframe></section>"
            ));
        } else {
            html.push_str(&format!(
                "<section class=\"qy-dict\" id=\"d{d}\" data-dict=\"{d}\"{local}>\
                 <div class=\"qy-dict-title\">{t}</div>{hint}\
                 <iframe src=\"/entry/{q}/{d}\" scrolling=\"no\" title=\"{t}\"></iframe></section>"
            ));
        }
    }
    html.push_str("</body></html>");
    html
}

/// 所有词典都查不到时的外壳,附拼写建议。
pub fn not_found_page(query: &str, suggestions: &[String]) -> String {
    not_found_page_with(query, suggestions, false)
}

/// 主窗口查一句话查不到时(第 12 阶段 D18、A-13):`translate` 为真时不列拼写建议,
/// 改为"去翻译"按钮(`data-translate`),点它把这段文字带到翻译页。
pub fn not_found_page_with(query: &str, suggestions: &[String], translate: bool) -> String {
    let suggestions = if translate { &[][..] } else { suggestions };
    let mut html = head(query);
    html.push_str(&format!(
        "<body><div class=\"qy-center\"><div>没有找到 <span class=\"qy-word\">{}</span></div>",
        escape(query)
    ));
    if !suggestions.is_empty() {
        html.push_str("<div>你要找的是不是:</div><div class=\"qy-sugg\">");
        for s in suggestions {
            html.push_str(&format!("<a data-word=\"{0}\">{0}</a>", escape(s)));
        }
        html.push_str("</div>");
    }
    if translate {
        html.push_str("<div><a class=\"qy-button\" data-translate>去翻译</a></div>");
    }
    html.push_str("</div></body></html>");
    html
}

/// 需要翻译、但还没有可用的翻译引擎时的页面:原文 + 提示 + "去设置"。
pub fn no_translator_page(text: &str, speak: bool) -> String {
    let mut html = head("");
    html.push_str(&format!(
        "<body><div class=\"qy-source\">{}{}</div>\
         <div class=\"qy-notice\"><div>还没有可用的翻译引擎</div>\
         <a class=\"qy-button\" data-settings>去设置</a></div></body></html>",
        escape(text),
        speak_button(speak, "source")
    ));
    html
}

/// 出错提示下面的按钮(第 7 阶段 D7)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeButton {
    None,
    /// "去设置"(密钥没填或无效)
    Settings,
    /// "重试"(网络失败)
    Retry,
}

impl NoticeButton {
    /// 按钮的标记;没有按钮时为空。
    pub fn html(self) -> &'static str {
        match self {
            NoticeButton::None => "",
            NoticeButton::Settings => "<a class=\"qy-button\" data-settings>去设置</a>",
            NoticeButton::Retry => "<a class=\"qy-button qy-quiet\" data-retry>重试</a>",
        }
    }
}

/// 取词框翻译状态下的内容。
pub enum Translation<'a> {
    Loading,
    Done(&'a str),
    /// 出错:说明文字,以及下面的按钮
    Failed { message: &'a str, button: NoticeButton },
}

/// 翻译页面里哪边有朗读按钮(是英文的那边)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Speak {
    pub source: bool,
    pub result: bool,
}

/// 朗读按钮:喇叭;正在念时换成停止(外壳脚本的 `qy.speaking` 切换)。`on` 为假时为空。
fn speak_button(on: bool, part: &str) -> String {
    if !on {
        return String::new();
    }
    // 图标取自 Lucide 的 volume-2、circle-stop,与主窗口的按钮相同
    format!(
        "<a class=\"qy-speak\" data-speak=\"{part}\" title=\"朗读\">\
         <svg class=\"qy-play\" viewBox=\"0 0 24 24\"><path d=\"M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z\"/>\
         <path d=\"M16 9a5 5 0 0 1 0 6\"/><path d=\"M19.364 18.364a9 9 0 0 0 0-12.728\"/></svg>\
         <svg class=\"qy-stop\" viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"10\"/>\
         <rect x=\"9\" y=\"9\" width=\"6\" height=\"6\" rx=\"1\"/></svg></a>"
    )
}

/// 取词框的翻译页:原文(次要文字)→ 译文 → "复制译文"。英文的那边带朗读按钮。
/// 引擎标签在页面之外,由取词框自己画。
pub fn translation_page(text: &str, state: Translation, speak: Speak) -> String {
    let mut html = head("");
    html.push_str(&format!("<body><div class=\"qy-source\">{}{}</div>", escape(text), speak_button(speak.source, "source")));
    match state {
        Translation::Loading => html.push_str("<div class=\"qy-notice\">正在翻译…</div>"),
        Translation::Done(result) => html.push_str(&format!(
            "<div class=\"qy-translation\">{}</div>\
             <div class=\"qy-actions\"><a class=\"qy-button qy-quiet\" data-copy>复制译文</a>{}</div>",
            escape(result),
            speak_button(speak.result, "result")
        )),
        Translation::Failed { message, button } => {
            html.push_str(&format!("<div class=\"qy-notice\"><div>{}</div>{}</div>", escape(message), button.html()));
        }
    }
    html.push_str("</body></html>");
    html
}

/// 只有一行提示文字的页面(刚启动、没有词典等)。
/// 没有可用词典时的提示页(第 5 阶段 D4):一句话,可带一个进入 设置 · 词典 的按钮。
pub fn welcome_page(text: &str, button: Option<&str>) -> String {
    let mut html = head("");
    html.push_str(&format!("<body><div class=\"qy-center\"><div>{}</div>", escape(text)));
    if let Some(label) = button {
        html.push_str(&format!(
            "<a class=\"qy-button qy-welcome-button\" data-settings=\"dicts\">{}</a>",
            escape(label)
        ));
    }
    html.push_str("</div></body></html>");
    html
}

pub fn message_page(text: &str) -> String {
    let mut html = head("");
    html.push_str(&format!("<body><div class=\"qy-center\">{}</div></body></html>", escape(text)));
    html
}

/// 一本词典的词条页。`articles` 是该词典命中的各条词条正文(已做样式表替换)。
///
/// `<base>` 指向该词典的 MDD 资源目录,词条里 `LM5style.css`、`img/a.png` 这类
/// 相对路径因此直接落到 `/res/<词典>/...`。
pub fn entry_page(dict: usize, articles: &[String]) -> String {
    let mut html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><base href=\"/res/{dict}/\">\
         <style>html{{overflow:hidden}}body{{margin:0;padding:6px 16px 16px;}}\
         hr.qy-sep{{border:0;border-top:1px dashed rgba(128,128,128,.35);margin:14px 0}}</style>\
         </head><body>"
    );
    for (i, a) in articles.iter().enumerate() {
        if i > 0 {
            html.push_str("<hr class=\"qy-sep\">");
        }
        html.push_str(a);
    }
    // 用户覆盖层放在最后,排在词典自带的样式之后
    html.push_str(&format!(
        "<link rel=\"stylesheet\" href=\"/style/{dict}/user.css\"><script src=\"/qy/entry.js\"></script></body></html>"
    ));
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 第 12 阶段 A-13:主窗口查一句话查不到时有"去翻译";原来的页面不变
    #[test]
    fn not_found_with_translate() {
        let p = not_found_page_with("the quick brown fox", &[], true);
        assert!(p.contains("data-translate") && p.contains("去翻译") && !p.contains("你要找的是不是"));
        assert!(!not_found_page("teh", &["the".into()]).contains("data-translate"));
        assert_eq!(not_found_page_with("teh", &["the".into()], false), not_found_page("teh", &["the".into()]));
    }

    #[test]
    fn pages() {
        let hint = Some(LemmaHint { from: "went", to: "go" });
        let p = result_page(
            7,
            "went",
            &[
                Section { dict: 2, title: "A<B", pending: false, local: true, hint },
                Section { dict: 1000, title: "在线", pending: true, local: false, hint: None },
            ],
        );
        assert!(p.contains("data-src=\"/entry/7/1000\" hidden"));
        // A-11:本地词典的段有 data-local,在线词典的段没有
        assert!(p.contains("data-dict=\"2\" data-local>"));
        assert!(p.contains("data-dict=\"1000\" data-src"));
        assert!(!p.contains("qy-wait"));
        let waiting = result_page(8, "x", &[Section { dict: 1000, title: "在线", pending: true, local: false, hint: None }]);
        assert!(waiting.contains("id=\"qy-wait\""));
        assert!(p.contains("src=\"/entry/7/2\""));
        assert!(p.contains("<b>went</b> 是 <b>go</b> 的变形"));
        assert!(p.contains("A&lt;B"));
        let e = entry_page(3, &["<b>x</b>".into(), "y".into()]);
        assert!(e.contains("<base href=\"/res/3/\">"));
        assert!(e.contains("<b>x</b><hr class=\"qy-sep\">y"));
        assert!(e.contains("href=\"/style/3/user.css\""));
        let done = translation_page("hi <b>", Translation::Done("你好 & 再见"), Speak::default());
        assert!(done.contains("hi &lt;b&gt;") && done.contains("你好 &amp; 再见") && done.contains("data-copy"));
        let failed = translation_page("hi", Translation::Failed { message: "密钥无效", button: NoticeButton::Settings }, Speak::default());
        assert!(failed.contains("密钥无效") && failed.contains("data-settings") && !failed.contains("data-copy"));
        let retry = translation_page("hi", Translation::Failed { message: "连不上 <x>", button: NoticeButton::Retry }, Speak::default());
        assert!(retry.contains("连不上 &lt;x&gt;") && retry.contains("data-retry>重试") && !retry.contains("data-settings"));
        let none = translation_page("hi", Translation::Failed { message: "额度已用完", button: NoticeButton::None }, Speak::default());
        assert!(!none.contains("qy-button"));
        assert!(translation_page("hi", Translation::Loading, Speak::default()).contains("正在翻译"));
        let t = no_translator_page("a <long> sentence", true);
        assert!(t.contains("a &lt;long&gt; sentence") && t.contains("data-settings"));
        assert!(t.contains("data-speak=\"source\""));
        // 朗读按钮只在英文的那边
        assert!(!done.contains("data-speak"));
        let both = |source, result| translation_page("hi", Translation::Done("你好"), Speak { source, result });
        assert!(both(true, false).contains("data-speak=\"source\"") && !both(true, false).contains("data-speak=\"result\""));
        assert!(both(false, true).contains("data-speak=\"result\"") && !both(false, true).contains("data-speak=\"source\""));
        let n = not_found_page("teh", &["the".into()]);
        assert!(n.contains("data-word=\"the\""));
        assert_eq!(not_found_page_with("teh", &["the".into()], false), n);
        // 第 12 阶段 A-13
        let t = not_found_page_with("the quick <brown> fox", &["the".into()], true);
        assert!(t.contains("data-translate>去翻译") && !t.contains("data-word") && t.contains("&lt;brown&gt;"));
    }
}
