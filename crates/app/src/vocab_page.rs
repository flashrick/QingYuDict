//! 生词本页(第 10 阶段 D8):主窗口里的整页,分页、排序、多选、批量删除、点词查词。
//!
//! 侧栏变成生词本列表(V-02),右边是表格。界面操作和调试接口(`vocab_page`)调用的是这里的同一组函数。

use std::collections::HashSet;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::history::key_of;
use crate::window::{MainWindow, ROW_HEIGHT, SIDEBAR_WIDTH, View};

pub(crate) const PAGE_SIZES: [usize; 3] = [50, 100, 200];
/// 内容区比这窄时不显示"最近查询"一列(A-39)
pub(crate) const NARROW_WIDTH: f32 = 640.;
const TABLE_ROW: f32 = 32.;

// ---------------- 纯逻辑(A-36 ~ A-39) ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortKey {
    Added,
    Count,
    Last,
    Word,
}

impl SortKey {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Count => "count",
            Self::Last => "last",
            Self::Word => "word",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        [Self::Added, Self::Count, Self::Last, Self::Word].into_iter().find(|k| k.slug() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "加入时间",
            Self::Count => "查询次数",
            Self::Last => "最近查询",
            Self::Word => "词",
        }
    }
}

/// 表格的一行
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub word: String,
    pub key: String,
    pub count: u32,
    pub added_ms: i64,
    pub last_ms: Option<i64>,
}

/// 排序(A-37):相同时依次按加入时间(新的在前)、字母;没查过的"最近查询"排在最后(不论升降)
pub(crate) fn sort_rows(rows: &mut [Row], key: SortKey, desc: bool) {
    use std::cmp::Ordering;
    let tie = |a: &Row, b: &Row| b.added_ms.cmp(&a.added_ms).then_with(|| a.key.cmp(&b.key));
    rows.sort_by(|a, b| {
        let primary = match key {
            SortKey::Added => a.added_ms.cmp(&b.added_ms),
            SortKey::Count => a.count.cmp(&b.count),
            SortKey::Word => a.key.cmp(&b.key),
            SortKey::Last => match (a.last_ms, b.last_ms) {
                (Some(x), Some(y)) => x.cmp(&y),
                // 没查过的总在最后:先返回,不受升降影响
                (None, Some(_)) => return Ordering::Greater,
                (Some(_), None) => return Ordering::Less,
                (None, None) => Ordering::Equal,
            },
        };
        let primary = if desc { primary.reverse() } else { primary };
        primary.then_with(|| tie(a, b))
    });
}

/// 页数(A-36):空的也算 1 页
pub(crate) fn page_count(total: usize, size: usize) -> usize {
    total.div_ceil(size.max(1)).max(1)
}

/// 页码(从 1 起)超出时改为最后一页
pub(crate) fn clamp_page(page: usize, total: usize, size: usize) -> usize {
    page.clamp(1, page_count(total, size))
}

/// 改每页条数后:原来第一行所在的那一页
pub(crate) fn page_after_resize(page: usize, old_size: usize, new_size: usize) -> usize {
    let first = (page.max(1) - 1) * old_size;
    first / new_size.max(1) + 1
}

/// 本页在全部行里的范围
pub(crate) fn page_range(page: usize, total: usize, size: usize) -> std::ops::Range<usize> {
    let start = ((page.max(1) - 1) * size).min(total);
    start..(start + size).min(total)
}

/// A-39
pub(crate) fn show_last_column(content_width: f32) -> bool {
    content_width >= NARROW_WIDTH
}

/// 表头复选框的样子:(全选, 半选)
pub(crate) fn header_state(page_keys: &[&str], selected: &HashSet<String>) -> (bool, bool) {
    let n = page_keys.iter().filter(|k| selected.contains(**k)).count();
    (n > 0 && n == page_keys.len(), n > 0 && n < page_keys.len())
}

/// 时间的写法(第 9 阶段 A-16):今天 `14:05`;昨天 `昨天`;今年更早 `11-17`;往年 `2025-11-17`
pub(crate) fn time_text(at_ms: i64, now_ms: i64, offset_ms: i64) -> String {
    let day = |ms: i64| (ms + offset_ms).div_euclid(86_400_000);
    let (d, today) = (day(at_ms), day(now_ms));
    let (y, m, dd) = crate::words_db::civil_from_days(d);
    if d == today {
        let mins = (at_ms + offset_ms).rem_euclid(86_400_000) / 60_000;
        return format!("{:02}:{:02}", mins / 60, mins % 60);
    }
    if d == today - 1 {
        return "昨天".into();
    }
    if y == crate::words_db::civil_from_days(today).0 {
        return format!("{m:02}-{dd:02}");
    }
    format!("{y:04}-{m:02}-{dd:02}")
}

// ---------------- 页面状态 ----------------

pub(crate) struct VocabPage {
    /// 正在看的生词本;0 表示还没打开过(进来时用当前生词本)
    pub book: u64,
    pub page: usize,
    pub page_size: usize,
    pub sort: SortKey,
    pub desc: bool,
    /// 选中的词(键);翻页、改排序时保留,换生词本、删除后清空(A-38)
    pub selected: HashSet<String>,
    /// 上一次点复选框的那一行(本页里的序号),Shift 连选用
    anchor: Option<usize>,
    /// 批量删除的确认行:个数
    pub confirming: Option<usize>,
    rows: Vec<Row>,
    dirty: bool,
    pub page_input: Option<Entity<InputState>>,
    pub content_width: f32,
    pub open_ms: Option<f64>,
    pub sort_ms: Option<f64>,
    pub frame_ms: std::rc::Rc<std::cell::Cell<Option<f64>>>,
    frame_started: Option<Instant>,
}

impl Default for VocabPage {
    fn default() -> Self {
        Self {
            book: 0,
            page: 1,
            page_size: PAGE_SIZES[0],
            sort: SortKey::Added,
            desc: true,
            selected: HashSet::new(),
            anchor: None,
            confirming: None,
            rows: Vec::new(),
            dirty: true,
            page_input: None,
            content_width: 1000.,
            open_ms: None,
            sort_ms: None,
            frame_ms: Default::default(),
            frame_started: None,
        }
    }
}

impl VocabPage {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn pages(&self) -> usize {
        page_count(self.rows.len(), self.page_size)
    }

    fn page_rows(&self) -> &[Row] {
        &self.rows[page_range(self.page, self.rows.len(), self.page_size)]
    }
}

/// 页面操作(调试接口的 `vocab_page`)
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PageOp {
    Book(u64),
    Page(usize),
    PageSize(usize),
    Sort { key: SortKey, desc: Option<bool> },
    /// 点第 `index` 行(本页里的序号)的复选框
    Select { index: usize, shift: bool },
    /// 表头复选框
    SelectPage(bool),
    SelectAll,
    Clear,
    Delete(String),
    Lookup(usize),
    /// 行尾的 ×(不确认)
    Remove(usize),
}

impl MainWindow {
    /// 进入生词本页(Ctrl+4、侧栏标题行、设置页的"打开")。再进来时页码和排序不变(W-28)。
    pub(crate) fn open_vocab_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let book = self.vocab.current;
        self.open_vocab_book(book, window, cx);
    }

    pub(crate) fn open_vocab_book(&mut self, book: u64, window: &mut Window, cx: &mut Context<Self>) {
        let t = Instant::now();
        if self.vocab_page.book != book {
            let size = self.vocab_page.page_size;
            let (sort, desc) = (self.vocab_page.sort, self.vocab_page.desc);
            self.vocab_page = VocabPage { book, page_size: size, sort, desc, ..Default::default() };
        }
        if self.vocab_page.page_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx));
            let sub = cx.subscribe_in(&input, window, |this, state, e: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    let text = state.read(cx).value().to_string();
                    if let Ok(p) = text.trim().parse::<usize>() {
                        let _ = this.vocab_page_op(PageOp::Page(p.clamp(1, this.vocab_page.pages())), cx);
                    }
                }
            });
            self.debug_subscriptions.push(sub);
            self.vocab_page.page_input = Some(input);
        }
        self.vocab_page.mark_dirty();
        self.refresh_vocab_rows();
        self.vocab_page.open_ms = Some(t.elapsed().as_secs_f64() * 1000.);
        self.vocab_page.frame_started = Some(t);
        self.sync_page_input(window, cx);
        if self.view != View::Vocab {
            self.set_view(View::Vocab, window, cx);
        }
        cx.notify();
    }

    /// 需要时重建表格的行(打开、改排序、词变了)
    pub(crate) fn refresh_vocab_rows(&mut self) {
        if !self.vocab_page.dirty {
            return;
        }
        let t = Instant::now();
        let p = &mut self.vocab_page;
        if self.vocab.book(p.book).is_none() {
            p.book = self.vocab.current;
        }
        let mut rows: Vec<Row> = self
            .vocab
            .book(p.book)
            .map(|b| {
                b.words
                    .iter()
                    .map(|e| {
                        let key = key_of(&e.word);
                        let c = self.counts.get_key(&key);
                        Row {
                            word: e.word.clone(),
                            count: c.map_or(0, |c| c.0),
                            last_ms: c.map(|c| c.1),
                            added_ms: e.at_ms,
                            key,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        sort_rows(&mut rows, p.sort, p.desc);
        p.rows = rows;
        p.page = clamp_page(p.page, p.rows.len(), p.page_size);
        // 已经不在本子里的选中项去掉
        if !p.selected.is_empty() {
            let keys: HashSet<&str> = p.rows.iter().map(|r| r.key.as_str()).collect();
            p.selected.retain(|k| keys.contains(k.as_str()));
        }
        p.dirty = false;
        p.sort_ms = Some(t.elapsed().as_secs_f64() * 1000.);
    }

    pub(crate) fn sync_page_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.vocab_page.page_input {
            let p = self.vocab_page.page.to_string();
            input.update(cx, |s, cx| s.set_value(p, window, cx));
        }
    }

    /// 生词本页的一个操作(界面和调试接口共用)
    pub(crate) fn vocab_page_op(&mut self, op: PageOp, cx: &mut Context<Self>) -> Result<(), String> {
        self.refresh_vocab_rows();
        let p = &mut self.vocab_page;
        match op {
            PageOp::Book(id) => {
                if self.vocab.book(id).is_none() {
                    return Err(format!("没有编号为 {id} 的生词本"));
                }
                if p.book != id {
                    let (size, sort, desc) = (p.page_size, p.sort, p.desc);
                    let input = p.page_input.take();
                    *p = VocabPage { book: id, page_size: size, sort, desc, page_input: input, ..Default::default() };
                }
            }
            PageOp::Page(n) => {
                if n == 0 || n > p.pages() {
                    return Err(format!("页码应为 1 到 {}", p.pages()));
                }
                p.page = n;
                p.anchor = None;
            }
            PageOp::PageSize(n) => {
                if !PAGE_SIZES.contains(&n) {
                    return Err("每页条数应为 50、100 或 200".into());
                }
                p.page = page_after_resize(p.page, p.page_size, n);
                p.page_size = n;
                p.page = clamp_page(p.page, p.rows.len(), n);
                p.anchor = None;
            }
            PageOp::Sort { key, desc } => {
                // 再点一次同一列:反过来
                p.desc = desc.unwrap_or(if p.sort == key { !p.desc } else { key != SortKey::Word });
                p.sort = key;
                p.page = 1;
                p.anchor = None;
                p.dirty = true;
            }
            PageOp::Select { index, shift } => {
                let rows = p.page_rows();
                if index >= rows.len() {
                    return Err(format!("本页只有 {} 行", rows.len()));
                }
                match (shift, p.anchor) {
                    (true, Some(a)) => {
                        let (lo, hi) = (a.min(index), a.max(index));
                        let keys: Vec<String> = rows[lo..=hi].iter().map(|r| r.key.clone()).collect();
                        p.selected.extend(keys);
                    }
                    _ => {
                        let k = rows[index].key.clone();
                        if !p.selected.remove(&k) {
                            p.selected.insert(k);
                        }
                    }
                }
                p.anchor = Some(index);
            }
            PageOp::SelectPage(on) => {
                let keys: Vec<String> = p.page_rows().iter().map(|r| r.key.clone()).collect();
                for k in keys {
                    if on {
                        p.selected.insert(k);
                    } else {
                        p.selected.remove(&k);
                    }
                }
            }
            PageOp::SelectAll => {
                let keys: Vec<String> = p.rows.iter().map(|r| r.key.clone()).collect();
                p.selected.extend(keys);
            }
            PageOp::Clear => {
                p.selected.clear();
                p.anchor = None;
            }
            PageOp::Delete(step) => match step.as_str() {
                "ask" => {
                    if p.selected.is_empty() {
                        return Err("没有选中的词".into());
                    }
                    p.confirming = Some(p.selected.len());
                }
                "cancel" => p.confirming = None,
                "confirm" => {
                    if p.confirming.is_none() {
                        return Err("还没有确认".into());
                    }
                    let keys = std::mem::take(&mut p.selected);
                    p.confirming = None;
                    p.anchor = None;
                    let book = p.book;
                    self.vocab.remove_many(book, &keys).map_err(|e| crate::sidebar::vocab_error_text(&e))?;
                    self.vocab_page.dirty = true;
                    self.after_vocab_change(cx);
                }
                other => return Err(format!("step 应为 ask、confirm 或 cancel,而不是 {other}")),
            },
            PageOp::Lookup(_) | PageOp::Remove(_) => return Err("另行处理".into()),
        }
        self.refresh_vocab_rows();
        cx.notify();
        Ok(())
    }

    /// 点词查词(W-28):进入查词页,记入后退 / 前进,不记入查词历史和次数(V-07)
    pub(crate) fn vocab_page_lookup(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.refresh_vocab_rows();
        let word = self.vocab_page.page_rows().get(index).map(|r| r.word.clone()).ok_or("没有这一行")?;
        self.set_view(View::Lookup, window, cx);
        self.input.update(cx, |s, cx| s.set_value(word.clone(), window, cx));
        if let Some(l) = self.nav.revisit(&word) {
            self.start_lookup(l, window, cx);
        }
        Ok(())
    }

    /// 行尾的 ×:移除一个词(不确认,与侧栏相同)
    pub(crate) fn vocab_page_remove(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        self.refresh_vocab_rows();
        let word = self.vocab_page.page_rows().get(index).map(|r| r.word.clone()).ok_or("没有这一行")?;
        let book = self.vocab_page.book;
        self.vocab_remove(&word, Some(book), cx).map_err(|e| crate::sidebar::vocab_error_text(&e))?;
        self.vocab_page.selected.remove(&key_of(&word));
        self.vocab_page.dirty = true;
        self.refresh_vocab_rows();
        cx.notify();
        Ok(())
    }

    fn empty_text(&self) -> Option<&'static str> {
        (self.vocab.loaded && self.vocab_page.rows.is_empty()).then_some("这个生词本还是空的")
    }

    // ---------------- 界面 ----------------

    /// 侧栏:生词本列表(V-02)
    pub(crate) fn render_vocab_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let current = self.vocab_page.book;
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .px_2()
            .gap_0p5()
            .children(self.vocab.books.iter().enumerate().map(|(i, b)| {
                let id = b.meta.id;
                let selected = id == current;
                h_flex()
                    .id(("vocab-nav", i))
                    .h(px(ROW_HEIGHT + 4.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(look.radius)
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(look.hover))
                    .when_else(selected, |el| el.bg(look.accent_soft).text_color(look.accent), |el| el.text_color(look.shell_muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.vocab_page_op(PageOp::Book(id), cx);
                    }))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(b.meta.name.clone()))
                    .child(div().text_xs().text_color(look.shell_muted).child(b.words.len().to_string()))
            }))
            .child(div().flex_1())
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

    pub(crate) fn checkbox(&self, id: impl Into<ElementId>, checked: bool, partial: bool) -> Stateful<Div> {
        let look = &self.look;
        let on = checked || partial;
        div()
            .id(id)
            .flex_shrink_0()
            .size(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(if on { look.accent } else { look.paper_line })
            .when(on, |el| el.bg(look.accent))
            .cursor_pointer()
            .when(on, |el| {
                el.child(Icon::new(if partial { Lucide::Minus } else { Lucide::Check }).size(px(12.)).text_color(look.accent_on))
            })
    }

    /// 右边的表格(D8)
    pub(crate) fn render_vocab_content(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let p = &self.vocab_page;
        if let Some(t) = p.frame_started {
            let cell = p.frame_ms.clone();
            window.on_next_frame(move |_, _| cell.set(Some(t.elapsed().as_secs_f64() * 1000.)));
        }
        let book = self.vocab.book(p.book);
        let name = book.map_or(String::new(), |b| b.meta.name.clone());
        let total = p.rows.len();
        let wide = show_last_column(p.content_width);
        let danger = crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E));
        let now = crate::wordlog::now_ms();
        let offset = ::platform::time::utc_offset_ms();
        let page_rows = p.page_rows();
        let page_keys: Vec<&str> = page_rows.iter().map(|r| r.key.as_str()).collect();
        let (all_page, partial) = header_state(&page_keys, &p.selected);
        let all_selected = total > 0 && p.selected.len() == total;
        let (inset, border) = look.theme.shape.paper_card.unwrap_or((0., 0.));

        let toolbar = h_flex()
            .h(px(40.))
            .px_4()
            .gap_3()
            .items_center()
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
            .child(div().text_sm().text_color(look.paper_muted).child(format!("{total} 个词")))
            .child(div().flex_1())
            .child(div().text_xs().text_color(look.paper_muted).child(format!(
                "排序:{} {}",
                p.sort.label(),
                if p.desc { "↓" } else { "↑" }
            )))
            .child(
                Button::new("vocab-page-export")
                    .small()
                    .ghost()
                    .icon(Icon::new(Lucide::Download))
                    .label("导出")
                    .disabled(!self.vocab.loaded)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let id = this.vocab_page.book;
                        this.vocab_export_dialog(id, cx);
                    })),
            );

        let selection_bar = (!p.selected.is_empty()).then(|| {
            h_flex()
                .px_4()
                .py_1p5()
                .gap_3()
                .items_center()
                .bg(look.accent_soft)
                .text_sm()
                .child(format!("已选 {} 个", p.selected.len()))
                .child(
                    Button::new("vocab-page-delete")
                        .small()
                        .danger()
                        .label("删除所选")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.vocab_page_op(PageOp::Delete("ask".into()), cx);
                        })),
                )
                .child(
                    Button::new("vocab-page-clear")
                        .small()
                        .ghost()
                        .label("取消选择")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.vocab_page_op(PageOp::Clear, cx);
                        })),
                )
                .when(all_page && !all_selected, |el| {
                    el.child(
                        div()
                            .id("vocab-page-select-all")
                            .text_color(look.accent)
                            .cursor_pointer()
                            .child(format!("选中这本的全部 {total} 个词"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.vocab_page_op(PageOp::SelectAll, cx);
                            })),
                    )
                })
                .when(all_selected, |el| {
                    el.child(
                        div()
                            .id("vocab-page-all-selected")
                            .text_color(look.accent)
                            .cursor_pointer()
                            .child(format!("已选中全部 {total} 个词 · 取消"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.vocab_page_op(PageOp::Clear, cx);
                            })),
                    )
                })
        });

        let confirm = p.confirming.map(|n| {
            crate::sidebar::confirm_row(
                look,
                format!("从「{name}」删除选中的 {n} 个词?删除后不能恢复。"),
                "删除",
                ("vocab-page-delete-yes", 0),
                ("vocab-page-delete-no", 0),
                cx.listener(|this, _, _, cx| {
                    let _ = this.vocab_page_op(PageOp::Delete("confirm".into()), cx);
                }),
                cx.listener(|this, _, _, cx| {
                    let _ = this.vocab_page_op(PageOp::Delete("cancel".into()), cx);
                }),
            )
        });

        let header_cell = |key: SortKey, w: Option<f32>, cx: &mut Context<Self>| {
            let arrow = if p.sort == key { if p.desc { " ↓" } else { " ↑" } } else { "" };
            div()
                .id(SharedString::from(format!("vocab-sort-{}", key.slug())))
                .map(|el| match w {
                    Some(w) => el.w(px(w)).flex_shrink_0(),
                    None => el.flex_1().min_w_0(),
                })
                .cursor_pointer()
                .hover(|s| s.text_color(look.paper_text))
                .when(p.sort == key, |el| el.text_color(look.paper_text).font_weight(FontWeight::MEDIUM))
                .child(format!("{}{arrow}", key.label()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = this.vocab_page_op(PageOp::Sort { key, desc: None }, cx);
                }))
        };
        let header = h_flex()
            .h(px(32.))
            .px_4()
            .gap_3()
            .items_center()
            .text_xs()
            .text_color(look.paper_muted)
            .border_b(look.line)
            .border_color(look.paper_line)
            .child(self.checkbox("vocab-check-page", all_page, partial).on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.vocab_page_op(PageOp::SelectPage(!all_page), cx);
            })))
            .child(header_cell(SortKey::Word, None, cx))
            .child(header_cell(SortKey::Count, Some(72.), cx))
            .child(header_cell(SortKey::Added, Some(96.), cx))
            .when(wide, |el| el.child(header_cell(SortKey::Last, Some(96.), cx)))
            .child(div().w(px(28.)).flex_shrink_0());

        let body: AnyElement = if !self.vocab.loaded {
            div().flex_1().flex().items_center().justify_center().text_sm().text_color(look.paper_muted).child("正在读取生词本…").into_any_element()
        } else if let Some(t) = self.empty_text() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_1()
                .child(div().text_sm().child(t))
                .child(div().text_xs().text_color(look.paper_muted).child(format!(
                    "查词时点标签栏右边的星标{}加入",
                    crate::shortcut_page::star_key_hint()
                )))
                .into_any_element()
        } else {
            v_flex()
                .id("vocab-page-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(page_rows.iter().enumerate().map(|(i, r)| {
                    let group: SharedString = format!("vp-row-{i}").into();
                    let checked = p.selected.contains(&r.key);
                    h_flex()
                        .id(("vocab-page-row", i))
                        .group(group.clone())
                        .w_full()
                        .h(px(TABLE_ROW))
                        .flex_shrink_0()
                        .px_4()
                        .gap_3()
                        .items_center()
                        .text_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(look.hover))
                        .when(checked, |el| el.bg(look.accent_soft))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let _ = this.vocab_page_lookup(i, window, cx);
                        }))
                        .child(self.checkbox(("vocab-check", i), checked, false).on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let shift = e.modifiers().shift;
                            let _ = this.vocab_page_op(PageOp::Select { index: i, shift }, cx);
                        })))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(r.word.clone()))
                        .child(div().w(px(72.)).flex_shrink_0().text_color(look.paper_muted).child(r.count.to_string()))
                        .child(div().w(px(96.)).flex_shrink_0().text_color(look.paper_muted).child(time_text(r.added_ms, now, offset)))
                        .when(wide, |el| {
                            el.child(
                                div()
                                    .w(px(96.))
                                    .flex_shrink_0()
                                    .text_color(look.paper_muted)
                                    .child(r.last_ms.map_or("—".to_string(), |t| time_text(t, now, offset))),
                            )
                        })
                        .child(
                            div().w(px(28.)).flex_shrink_0().invisible().group_hover(group, |s| s.visible()).child(
                                Button::new(("vocab-page-remove", i))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(Lucide::X))
                                    .tooltip("从生词本移除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let _ = this.vocab_page_remove(i, cx);
                                    })),
                            ),
                        )
                }))
                .into_any_element()
        };

        let pages = p.pages();
        let pager = h_flex()
            .h(px(40.))
            .px_4()
            .gap_2()
            .items_center()
            .text_sm()
            .border_t(look.line)
            .border_color(look.paper_line)
            .child(
                Button::new("vocab-page-prev")
                    .small()
                    .ghost()
                    .icon(Icon::new(Lucide::ChevronLeft))
                    .label("上一页")
                    .disabled(p.page <= 1)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let n = this.vocab_page.page - 1;
                        let _ = this.vocab_page_op(PageOp::Page(n), cx);
                        this.sync_page_input(window, cx);
                    })),
            )
            .child("第")
            .when_some(p.page_input.clone(), |el, input| el.child(div().w(px(56.)).child(Input::new(&input).small())))
            .child(format!("/ {pages} 页"))
            .child(
                Button::new("vocab-page-next")
                    .small()
                    .ghost()
                    .label("下一页")
                    .icon(Icon::new(Lucide::ChevronRight))
                    .disabled(p.page >= pages)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let n = this.vocab_page.page + 1;
                        let _ = this.vocab_page_op(PageOp::Page(n), cx);
                        this.sync_page_input(window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(div().text_xs().text_color(look.paper_muted).child("每页"))
            .children(PAGE_SIZES.iter().map(|&n| {
                Button::new(("vocab-page-size", n))
                    .xsmall()
                    .label(n.to_string())
                    .when_else(n == p.page_size, |b| b.primary(), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.vocab_page_op(PageOp::PageSize(n), cx);
                        this.sync_page_input(window, cx);
                    }))
            }));

        let _ = danger;
        div().flex_1().h_full().min_w_0().pr(px(inset)).pb(px(inset)).child(
            v_flex()
                .size_full()
                .bg(look.paper_bg)
                .text_color(look.paper_text)
                .border(px(border))
                .border_color(look.paper_line)
                .when(border == 0., |el| el.border_l(look.line).border_color(look.shell_line))
                .child(toolbar)
                .children(selection_bar)
                .children(confirm.map(|c| div().px_4().py_1().child(c)))
                .child(header)
                .child(body)
                .child(pager),
        )
    }

    /// 调试状态的 `vocab_page`(D10)
    pub(crate) fn vocab_page_state(&self) -> Value {
        let p = &self.vocab_page;
        let rows: Vec<Value> = p
            .page_rows()
            .iter()
            .map(|r| {
                json!({
                    "word": r.word, "count": r.count, "added_ms": r.added_ms, "last_ms": r.last_ms,
                    "selected": p.selected.contains(&r.key),
                })
            })
            .collect();
        json!({
            "book": p.book,
            "total": p.rows.len(),
            "page": p.page,
            "pages": p.pages(),
            "page_size": p.page_size,
            "sort": {"key": p.sort.slug(), "desc": p.desc},
            "rows": rows,
            "selected_count": p.selected.len(),
            "all_selected": !p.rows.is_empty() && p.selected.len() == p.rows.len(),
            "confirming": p.confirming.map(|n| json!({"count": n})),
            "loading": !self.vocab.loaded,
            "empty_text": self.empty_text(),
            "error": Value::Null,
            "show_last_column": show_last_column(p.content_width),
            "content_width": p.content_width,
        })
    }
}

#[cfg(test)]
mod tests {
    // 不用 `super::*`:那样会把 gpui 的 `test` 宏一起引进来,盖掉标准的 `#[test]`
    use super::{Row, SortKey, header_state, key_of, page_after_resize, page_count, page_range, clamp_page, show_last_column, sort_rows, time_text};
    use std::collections::HashSet;

    fn row(word: &str, count: u32, added: i64, last: Option<i64>) -> Row {
        Row { word: word.into(), key: key_of(word), count, added_ms: added, last_ms: last }
    }

    /// A-36:分页
    #[test]
    fn a36_paging() {
        assert_eq!(page_count(0, 50), 1);
        assert_eq!(page_count(50, 50), 1);
        assert_eq!(page_count(51, 50), 2);
        assert_eq!(page_count(10_000, 50), 200);
        assert_eq!(page_count(10_000, 200), 50);
        assert_eq!(clamp_page(5, 120, 50), 3, "删除后超出时改为最后一页");
        assert_eq!(clamp_page(0, 120, 50), 1);
        // 改每页条数:显示原来第一行所在的那一页
        assert_eq!(page_after_resize(3, 50, 200), 1, "第 101 行在 200 一页的第 1 页");
        assert_eq!(page_after_resize(5, 50, 100), 3, "第 201 行在 100 一页的第 3 页");
        assert_eq!(page_after_resize(2, 200, 50), 5);
        assert_eq!(page_range(3, 120, 50), 100..120);
        assert_eq!(page_range(1, 0, 50), 0..0);
    }

    /// A-37:排序
    #[test]
    fn a37_sorting() {
        let base = vec![
            row("apple", 3, 10, Some(500)),
            row("Banana", 3, 20, None),
            row("cherry", 1, 30, Some(900)),
            row("date", 5, 5, Some(100)),
            row("Éclair", 0, 15, None),
        ];
        let order = |key, desc| {
            let mut r = base.clone();
            sort_rows(&mut r, key, desc);
            r.iter().map(|x| x.word.clone()).collect::<Vec<_>>()
        };
        assert_eq!(order(SortKey::Added, true), ["cherry", "Banana", "Éclair", "apple", "date"], "默认:新加入的在前");
        assert_eq!(order(SortKey::Added, false), ["date", "apple", "Éclair", "Banana", "cherry"]);
        assert_eq!(order(SortKey::Count, true), ["date", "Banana", "apple", "cherry", "Éclair"], "次数相同时新加入的在前");
        assert_eq!(order(SortKey::Last, true), ["cherry", "apple", "date", "Banana", "Éclair"], "没查过的在最后");
        assert_eq!(order(SortKey::Last, false), ["date", "apple", "cherry", "Banana", "Éclair"], "升序时没查过的也在最后");
        assert_eq!(order(SortKey::Word, false), ["apple", "Banana", "cherry", "date", "Éclair"], "先转小写再按码点");
        assert_eq!(order(SortKey::Word, true), ["Éclair", "date", "cherry", "Banana", "apple"]);
        assert_eq!(SortKey::from_slug("count"), Some(SortKey::Count));
        assert_eq!(SortKey::from_slug("nope"), None);
    }

    /// A-38:表头复选框的三种样子
    #[test]
    fn a38_header_state() {
        let sel: HashSet<String> = ["a".to_string(), "b".to_string()].into_iter().collect();
        assert_eq!(header_state(&["a", "b"], &sel), (true, false));
        assert_eq!(header_state(&["a", "c"], &sel), (false, true));
        assert_eq!(header_state(&["c"], &sel), (false, false));
        assert_eq!(header_state(&[], &sel), (false, false));
    }

    /// A-39:窄的时候不显示"最近查询"
    #[test]
    fn a39_narrow() {
        assert!(!show_last_column(639.));
        assert!(show_last_column(640.));
    }

    /// 时间的写法(同第 9 阶段 A-16)
    #[test]
    fn time_labels() {
        let off = 8 * 3_600_000;
        // 2026-11-20 10:00(东八区)
        let now = 1_795_132_800_000 + 2 * 3_600_000;
        assert_eq!(time_text(now - 3_600_000, now, off), "09:00");
        assert_eq!(time_text(now - 86_400_000, now, off), "昨天");
        assert_eq!(time_text(now - 3 * 86_400_000, now, off), "11-17");
        assert_eq!(time_text(now - 400 * 86_400_000, now, off), "2025-10-16");
    }
}
