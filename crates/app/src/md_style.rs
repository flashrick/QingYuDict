//! 翻译页 Markdown 的样式(第 13 阶段技术要点 4.2、5):着色区间的画法、预览的样式。
//! 颜色全部来自 [`crate::theme_ui::Look`](`md`、`md_paper`),这里不写颜色值(G-05)。

use std::collections::BTreeMap;
use std::ops::Range;

use gpui_kit::component::input::TextDecoration;
use gpui_kit::base::text::TextViewStyle;
use gpui_kit::*;
use online::markdown::Span;

use crate::theme_ui::{Look, MdColors};

/// 一种着色区间的画法
pub(crate) fn highlight_style(span: Span, c: &MdColors) -> HighlightStyle {
    let color = |h: Hsla| HighlightStyle { color: Some(h), ..Default::default() };
    match span {
        Span::HeadingMark | Span::ListMark | Span::QuoteMark | Span::EmphMark | Span::TableMark | Span::Rule | Span::Html => {
            color(c.marker)
        }
        Span::Heading => HighlightStyle { color: Some(c.heading), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
        Span::Quote => HighlightStyle { color: Some(c.quote), font_style: Some(FontStyle::Italic), ..Default::default() },
        Span::Strong => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
        Span::Emph => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
        Span::Delete => HighlightStyle {
            strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }),
            ..Default::default()
        },
        Span::Code => HighlightStyle { color: Some(c.code), background_color: Some(c.code_bg), ..Default::default() },
        Span::LinkText => color(c.link),
        Span::LinkDest => HighlightStyle {
            color: Some(c.marker),
            underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
            ..Default::default()
        },
    }
}

/// 着色区间 → 编辑器的文字装饰
pub(crate) fn decorations(spans: &[(Range<usize>, Span)], c: &MdColors) -> Vec<TextDecoration> {
    spans.iter().map(|(r, s)| TextDecoration::new(r.clone(), highlight_style(*s, c))).collect()
}

/// 各种类的个数(调试状态 `markdown.highlights`)
pub(crate) fn counts(spans: &[(Range<usize>, Span)]) -> BTreeMap<&'static str, usize> {
    let mut m = BTreeMap::new();
    for (_, s) in spans {
        *m.entry(s.slug()).or_insert(0) += 1;
    }
    m
}

/// 预览(`TextView`)的样式:译文区的颜色
pub(crate) fn text_view_style(look: &Look) -> TextViewStyle {
    // 表格不设颜色时用组件库主题的底色(和译文区的主题无关,第 13 套等主题下会是深色,
    // 字看不见):表格、表头、单元格都按译文区的颜色画
    let table = StyleRefinement::default().bg(look.paper_bg).text_color(look.paper_text);
    let head = StyleRefinement::default().bg(look.md_paper.code_bg).text_color(look.paper_text);
    let cell = StyleRefinement::default().text_color(look.paper_text);
    TextViewStyle::default()
        .with_table(table)
        .with_table_head(head)
        .with_table_cell(cell)
        .with_foreground(look.paper_text)
        .with_muted_foreground(look.paper_muted)
        .with_link(look.md_paper.link)
        .with_selection(look.accent_soft)
        .with_code_background(look.md_paper.code_bg)
        .with_border(look.paper_line)
        .with_dark(look.theme.palette.paper_is_dark())
}
