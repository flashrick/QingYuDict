//! 收藏页:模式栏的"收藏",左边分"收藏的句子"和各生词本,右边是句子列表或生词本表格(vocab_page.rs)。
//!
//! 句子一行一句,点开在原地显示完整的原文和译文。界面操作和调试接口(`favorites`)调用的是这里的同一组函数。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::sentences::{Sentence, Sentences, is_sentence, key_of};
use crate::vocab_page::{PageOp, time_text};
use crate::window::{MainWindow, ROW_HEIGHT, SIDEBAR_WIDTH, View};

/// "复制译文"点过之后显示"已复制"的时长
const COPIED_FOR: Duration = Duration::from_millis(1500);
/// 调试状态最多列出多少句
const STATE_ITEMS: usize = 50;

pub(crate) struct FavoritesPage {
    /// 点开了译文的句子(键)
    open: HashSet<String>,
    /// 列表的滚动和各行高度;行数要和 `Sentences` 一致
    list: ListState,
    /// 刚复制了译文的句子(键)和时刻
    copied: Option<(String, Instant)>,
}

impl Default for FavoritesPage {
    fn default() -> Self {
        Self { open: HashSet::new(), list: ListState::new(0, ListAlignment::Top, px(400.)), copied: None }
    }
}

/// 页面操作(调试接口的 `favorites`)。`usize` 是第几句,0 是最新收藏的
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FavoritesOp {
    /// 点这一句:显示或收起译文
    Toggle(usize),
    Copy(usize),
    Remove(usize),
    /// 右键菜单的"分析":跳到分析页
    Analyze(usize),
}

impl MainWindow {
    /// 数据库读完了,或别的电脑的改动到了:换上读出的句子。列表停在原来那一句,点开的仍开着
    pub(crate) fn set_sentences(&mut self, s: Sentences) {
        let list = &self.favorites.list;
        let mut top = list.logical_scroll_top();
        let key = self.sentences.get(top.item_ix).filter(|_| top.item_ix > 0 || top.offset_in_item > px(0.)).map(|x| key_of(&x.text));
        let at = key.and_then(|k| s.iter().position(|x| key_of(&x.text) == k));
        list.reset(s.len());
        if let Some(i) = at {
            top.item_ix = i;
            list.scroll_to(top);
        }
        self.favorites.open.retain(|k| s.has_key(k));
        self.sentences = s;
    }

    /// 收藏(`on`)或取消收藏一句。收藏时要有译文。
    pub(crate) fn sentence_set(&mut self, text: &str, translation: Option<&str>, on: bool, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.sentences.loaded {
            return Err("收藏的句子还在读取".into());
        }
        if on {
            if !is_sentence(text) {
                return Err("不是句子".into());
            }
            if !self.sentences.contains(text) {
                let translation = translation.ok_or("翻译完成后才能收藏")?;
                if !self.sentences.add(text, translation) {
                    return Err("译文是空的".into());
                }
                self.favorites.list.splice(0..0, 1);
            }
        } else {
            let key = key_of(text);
            let at = self.sentences.iter().position(|s| key_of(&s.text) == key);
            if let Some(i) = at {
                self.sentences.remove(text);
                self.favorites.list.splice(i..i + 1, 0);
                self.favorites.open.remove(&key);
            }
        }
        self.notify_popups(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn favorites_op(&mut self, op: FavoritesOp, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let (FavoritesOp::Toggle(i) | FavoritesOp::Copy(i) | FavoritesOp::Remove(i) | FavoritesOp::Analyze(i)) = op;
        let Sentence { text, translation, .. } = self.sentences.get(i).cloned().ok_or("没有这一句")?;
        let key = key_of(&text);
        match op {
            FavoritesOp::Toggle(_) => {
                if !self.favorites.open.remove(&key) {
                    self.favorites.open.insert(key);
                }
                // 这一行的高度变了
                self.favorites.list.remeasure_items(i..i + 1);
            }
            FavoritesOp::Copy(_) => {
                crate::debug::log::write_clipboard(&translation, cx);
                self.favorites.copied = Some((key, Instant::now()));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            FavoritesOp::Remove(_) => self.sentence_set(&text, None, false, cx)?,
            FavoritesOp::Analyze(_) => self.analyze_text(&text, window, cx),
        }
        cx.notify();
        Ok(())
    }

    // ---------------- 界面 ----------------

    /// 左边一列:收藏的句子、各生词本(生词本页也用它)
    pub(crate) fn render_favorites_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let row = |id: ElementId, selected: bool, name: String, count: usize| {
            h_flex()
                .id(id)
                .h(px(ROW_HEIGHT + 4.))
                .flex_shrink_0()
                .px_2()
                .gap_2()
                .items_center()
                .rounded(look.radius)
                .text_sm()
                .cursor_pointer()
                .hover(|s| s.bg(look.hover))
                .when_else(selected, |el| el.bg(look.accent_soft).text_color(look.accent), |el| el.text_color(look.shell_muted))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(name))
                .child(div().text_xs().text_color(look.shell_muted).child(count.to_string()))
        };
        let on_vocab = self.view == View::Vocab;
        let books = self.vocab.books.iter().enumerate().map(|(i, b)| {
            let id = b.meta.id;
            let selected = on_vocab && id == self.vocab_page.book;
            row(("vocab-nav", i).into(), selected, b.meta.name.clone(), b.words.len()).on_click(cx.listener(move |this, _, window, cx| {
                if this.view == View::Vocab {
                    let _ = this.vocab_page_op(PageOp::Book(id), cx);
                    this.sync_page_input(window, cx);
                } else {
                    this.open_vocab_book(id, window, cx);
                }
            }))
        });
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .px_2()
            .pt_2()
            .gap_0p5()
            .child(
                row("favorites-sentences".into(), !on_vocab, "收藏的句子".into(), self.sentences.len())
                    .on_click(cx.listener(|this, _, window, cx| this.rail_click(View::Favorites, window, cx))),
            )
            .child(div().px_2().pt_3().pb_1().text_xs().text_color(look.shell_muted).child("生词本"))
            .child(v_flex().id("vocab-nav-list").flex_1().min_h_0().gap_0p5().overflow_y_scroll().children(books))
            .child(
                div()
                    .id("vocab-manage")
                    .px_2()
                    .pb_3()
                    .text_sm()
                    .text_color(look.shell_muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(look.shell_text))
                    .child("管理生词本…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_view(View::Settings(crate::settings_page::SettingsTab::Words), window, cx)
                    })),
            )
    }

    /// 右边:收藏的句子
    pub(crate) fn render_sentences(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let total = self.sentences.len();
        let (inset, border) = look.theme.shape.paper_card.unwrap_or((0., 0.));
        let center = || v_flex().flex_1().items_center().justify_center().gap_1();
        let body: AnyElement = if !self.sentences.loaded {
            center().text_sm().text_color(look.paper_muted).child("正在读取收藏的句子…").into_any_element()
        } else if total == 0 {
            center()
                .child(div().text_sm().child("还没有收藏句子"))
                .child(div().text_xs().text_color(look.paper_muted).child(format!(
                    "在小窗口或翻译页翻译一句话,点星标{}收藏",
                    crate::shortcut_page::star_key_hint()
                )))
                .into_any_element()
        } else {
            let state = self.favorites.list.clone();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    list(state.clone(), cx.processor(|this, i: usize, _, cx| this.render_sentence(i, cx))).size_full(),
                )
                .child(gpui_kit::component::scroll::Scrollbar::vertical(&state))
                .into_any_element()
        };
        div().flex_1().h_full().min_w_0().pr(px(inset)).pb(px(inset)).child(
            v_flex()
                .size_full()
                .bg(look.paper_bg)
                .text_color(look.paper_text)
                .border(px(border))
                .border_color(look.paper_line)
                .when(border == 0., |el| el.border_l(look.line).border_color(look.shell_line))
                .child(
                    h_flex()
                        .h(px(40.))
                        .flex_shrink_0()
                        .px_4()
                        .gap_3()
                        .items_center()
                        .border_b(look.line)
                        .border_color(look.paper_line)
                        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("收藏的句子"))
                        .child(div().text_sm().text_color(look.paper_muted).child(format!("{total} 句"))),
                )
                .child(body),
        )
    }

    /// 一句:平时一行;点开后是完整的原文和译文。右键菜单里是"分析"
    fn render_sentence(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let Some(s) = self.sentences.get(i) else { return div().into_any_element() };
        let key = key_of(&s.text);
        let open = self.favorites.open.contains(&key);
        let group: SharedString = format!("sentence-{i}").into();
        let time = time_text(s.at_ms, crate::wordlog::now_ms(), ::platform::time::utc_offset_ms());
        let copied = self.favorites.copied.as_ref().is_some_and(|(k, t)| *k == key && t.elapsed() < COPIED_FOR);
        let op = |op: FavoritesOp| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let _ = this.favorites_op(op, window, cx);
            })
        };
        let text = if open {
            div().child(s.text.clone())
        } else {
            div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(s.text.replace(['\r', '\n'], " "))
        };
        // 菜单开着时列表可能因为同步变了,所以记的是这句话,不是第几句
        let (this, menu_text) = (cx.entity().downgrade(), s.text.clone());
        div()
            .id(("sentence-box", i))
            .w_full()
            .border_b(look.line)
            .border_color(look.paper_line)
            .child(
                h_flex()
                    .id(("sentence", i))
                    .group(group.clone())
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_3()
                    .items_start()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(look.hover))
                    .on_click(op(FavoritesOp::Toggle(i)))
                    .child(
                        div().flex_shrink_0().pt(px(3.)).child(
                            Icon::new(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }).size(px(14.)).text_color(look.paper_muted),
                        ),
                    )
                    .child(text.flex_1().min_w_0())
                    .child(div().flex_shrink_0().text_xs().pt(px(2.)).text_color(look.paper_muted).child(time))
                    .child(
                        div().flex_shrink_0().invisible().group_hover(group, |s| s.visible()).child(
                            Button::new(("sentence-remove", i))
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(Lucide::X))
                                .tooltip("取消收藏")
                                .on_click(op(FavoritesOp::Remove(i))),
                        ),
                    ),
            )
            .when(open, |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .px_4()
                        .pb_3()
                        .gap_3()
                        // 空出箭头的位置,与原文左对齐
                        .child(div().flex_shrink_0().w(px(14.)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_start()
                                .child(div().w_full().text_sm().text_color(look.accent).child(s.translation.clone()))
                                .child(
                                    Button::new(("sentence-copy", i))
                                        .ghost()
                                        .xsmall()
                                        .label(if copied { "已复制" } else { "复制译文" })
                                        .on_click(op(FavoritesOp::Copy(i))),
                                ),
                        ),
                )
            })
            .context_menu(move |menu, _, _| {
                let (this, text) = (this.clone(), menu_text.clone());
                menu.item(crate::theme_ui::menu_item("分析", false).on_click(move |_, window, cx| {
                    let _ = this.update(cx, |m, cx| m.analyze_text(&text, window, cx));
                }))
            })
            .into_any_element()
    }

    /// 调试状态的 `favorites`
    pub(crate) fn favorites_state(&self) -> Value {
        let items: Vec<Value> = self
            .sentences
            .iter()
            .take(STATE_ITEMS)
            .map(|s| json!({"text": s.text, "translation": s.translation, "at_ms": s.at_ms, "open": self.favorites.open.contains(&key_of(&s.text))}))
            .collect();
        json!({"loaded": self.sentences.loaded, "total": self.sentences.len(), "rows": self.favorites.list.item_count(), "items": items})
    }
}
