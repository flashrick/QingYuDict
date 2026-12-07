//! 在线词典词条的模板。
//!
//! 在线词典返回的是数据,这里用本软件自己的版式排出来,全部使用主题变量,
//! 所以随主题变化(设计文档第 7 节)。样式在 `online.css`。
//! 本模块不依赖 `online` crate,界面层把结果转成这里的 [`OnlineEntry`]。

use crate::page::escape;

#[derive(Debug, Clone, Default)]
pub struct OnlineEntry {
    pub headword: String,
    /// (标签, 音标, 发音地址)
    pub prons: Vec<(String, String, Option<String>)>,
    /// (词性, 释义)
    pub senses: Vec<(String, String)>,
    /// (标签, 变形)
    pub forms: Vec<(String, String)>,
    /// (英文, 中文)
    pub examples: Vec<(String, String)>,
}

/// `dict` 是这本在线词典的编号,用来加载它的用户覆盖样式(排在内置样式之后)。
fn head(dict: usize) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <link rel=\"stylesheet\" href=\"/theme.css\"><link rel=\"stylesheet\" href=\"/qy/online.css\">\
         <link rel=\"stylesheet\" href=\"/style/{dict}/user.css\">\
         </head><body class=\"qy-online\">"
    )
}

const TAIL: &str = "<script src=\"/qy/entry.js\"></script></body></html>";

/// 一条在线词典词条的页面。
pub fn entry_page(dict: usize, e: &OnlineEntry) -> String {
    let mut h = head(dict);
    h.push_str(&format!("<div class=\"qy-head\">{}</div>", escape(&e.headword)));

    if !e.prons.is_empty() {
        h.push_str("<div class=\"qy-prons\">");
        for (label, ipa, audio) in &e.prons {
            h.push_str(&format!("<span class=\"qy-pron\"><span class=\"qy-pron-label\">{}</span>", escape(label)));
            // 没有音标时只显示标签和发音按钮
            if !ipa.is_empty() {
                h.push_str(&format!(" /{}/", escape(ipa)));
            }
            if let Some(url) = audio {
                h.push_str(&format!(
                    " <a class=\"qy-audio\" data-audio=\"{}\" title=\"发音\">&#9658;</a>",
                    escape(url)
                ));
            }
            h.push_str("</span>");
        }
        h.push_str("</div>");
    }

    h.push_str("<div class=\"qy-senses\">");
    for (pos, text) in &e.senses {
        h.push_str("<div class=\"qy-sense\">");
        if !pos.is_empty() {
            h.push_str(&format!("<span class=\"qy-pos\">{}</span>", escape(pos)));
        }
        h.push_str(&format!("<span class=\"qy-def\">{}</span></div>", escape(text)));
    }
    h.push_str("</div>");

    if !e.forms.is_empty() {
        h.push_str("<div class=\"qy-forms\">");
        for (label, word) in &e.forms {
            // 点击变形就查这个词(与本地词典的词条跳转走同一条路)
            h.push_str(&format!(
                "<span class=\"qy-form\">{} <a href=\"entry://{}\">{}</a></span>",
                escape(label),
                escape(word),
                escape(word)
            ));
        }
        h.push_str("</div>");
    }

    if !e.examples.is_empty() {
        h.push_str("<div class=\"qy-examples\">");
        for (en, zh) in &e.examples {
            h.push_str(&format!(
                "<div class=\"qy-example\"><div class=\"qy-en\">{}</div><div class=\"qy-zh\">{}</div></div>",
                escape(en),
                escape(zh)
            ));
        }
        h.push_str("</div>");
    }
    h.push_str(TAIL);
    h
}

/// 在线词典出错时显示在它的位置上:不影响其他词典。第一行固定,`detail` 是第二行;
/// `retry` 时下面给一个"重试"(网络失败,第 7 阶段 D7)。
pub fn error_page(dict: usize, detail: &str, retry: bool) -> String {
    let button = if retry { crate::page::NoticeButton::Retry.html() } else { "" };
    format!(
        "{}<div class=\"qy-unavailable\">该词典暂时不可用<span>{}</span>{button}</div>{TAIL}",
        head(dict),
        escape(detail)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template() {
        let e = OnlineEntry {
            headword: "went".into(),
            prons: vec![
                ("美".into(), "went".into(), Some("https://x/a.mp3?b=1&c=2".into())),
                ("英".into(), String::new(), Some("https://x/b.mp3".into())),
            ],
            senses: vec![("v.".into(), "走 <去>".into()), (String::new(), "无词性".into())],
            forms: vec![("过去分词".into(), "gone".into())],
            examples: vec![("I went.".into(), "我去了。".into())],
        };
        let h = entry_page(1000, &e);
        assert!(h.contains("href=\"/style/1000/user.css\""));
        assert!(h.contains("<div class=\"qy-head\">went</div>"));
        assert!(h.contains("data-audio=\"https://x/a.mp3?b=1&amp;c=2\""));
        assert!(h.contains("<span class=\"qy-pron-label\">美</span> /went/ <a"));
        // 没有音标:只有标签和发音按钮,不出现空的 //
        assert!(h.contains("<span class=\"qy-pron-label\">英</span> <a class=\"qy-audio\" data-audio=\"https://x/b.mp3\""));
        assert!(h.contains("<span class=\"qy-pos\">v.</span><span class=\"qy-def\">走 &lt;去&gt;</span>"));
        assert!(h.contains("<div class=\"qy-sense\"><span class=\"qy-def\">无词性</span>"));
        assert!(h.contains("href=\"entry://gone\""));
        assert!(h.contains("/qy/entry.js"));
        let err = error_page(1000, "网络请求失败:请求超时", true);
        assert!(err.contains("该词典暂时不可用<span>网络请求失败:请求超时</span>"));
        assert!(err.contains("data-retry>重试"));
        assert!(!error_page(1000, "网页结构可能变了,需要更新程序", false).contains("data-retry"));
    }
}
