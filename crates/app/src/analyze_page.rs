//! 主窗口的"分析"页:输入一段英文,AI 改句并讲解,帮人学会在听说读写里用英语。
//!
//! 样子仿照翻译页:上面是风格和所用的服务,中间是输入框(Ctrl+Enter 分析)和大的"分析"按钮,
//! 下面是结果。结果固定六节(①改好的句子 ②中文意思 ③为什么改 ④怎么读懂这句话
//! ⑤换个说法 ⑥值得学的表达;①是不带标记的全文,下面有"复制",标出改动的全文放在③的表格前面),一次 AI 请求拿到(`ai_analysis`,深度 `Full`),和弹框共用
//! 请求、缓存的代码。结果用 Markdown 文字控件显示:可以用鼠标划选、复制;选中一个英文词
//! 旁边出现"查询",点了弹出取词框。风格按钮只对这一页有效,默认风格在设置里改。
//!
//! 左边是分析过的历史(`analyze_history`):点一条就放回原文和当时的结果,不再请求。

use gpui_kit::base::text::{MarkdownNode, TextView, TextViewState, markdown_ast};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Enter, InputEvent};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use online::ai::{Depth, Lesson, Style};
use serde_json::{Value, json};

use crate::ai_analysis::{Analysis, AnalysisHost, DEL_RGB, INS_RGB, Outcome};
use crate::ai_diff::Op;
use crate::analyze_history::{CAP, History};
use crate::settings_page::SettingsTab;
use crate::translate_page::{
    BoundsCell, EDITOR_EXTRA_LEFT, INPUT_PAD_Y, INPUT_ROWS, LOOKUP_H, LOOKUP_W, LookupButton,
    PREVIEW_SCROLLBAR_GAP, TextBox, bounds_json, edit_menu, new_editor, track,
};
use crate::translate_session::{lookup_button_pos, lookup_word};
use crate::window::{MainWindow, SIDEBAR_WIDTH, View};

/// 历史一行的高度:原文一行、时间一行
const HISTORY_ROW_H: f32 = 46.;

/// 调试接口的分析页操作:都调用与界面相同的函数
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AnalyzeOp {
    SetText(String),
    Submit,
    Style(Style),
    Retry,
    Copy,
    Clear,
    OpenSettings,
    /// 结果全选(同 Ctrl+A),之后走松开鼠标的函数
    SelectAll,
    /// 点"查询"
    Lookup,
    /// 点历史的第几条,0 是最新的
    HistoryOpen(usize),
    HistoryRemove(usize),
    /// 清空历史:`ask`、`confirm`、`cancel`
    HistoryClear(String),
}

pub(crate) struct AnalyzeUi {
    pub input: Entity<EditorState>,
    pub analysis: Analysis,
    /// 结果:Markdown,可以选中
    pub view: Entity<TextViewState>,
    /// 结果里现在放的 Markdown
    pub shown: Option<String>,
    /// 选区旁的"查询"按钮
    pub lookup: Option<LookupButton>,
    /// 分析过的
    pub history: History,
    history_scroll: UniformListScrollHandle,
    /// 正在确认清空历史
    history_confirming: bool,
    /// 上一帧画在哪(调试状态)
    pub input_bounds: BoundsCell,
    pub submit_bounds: BoundsCell,
    pub result_bounds: BoundsCell,
}

impl AnalyzeUi {
    pub(crate) fn new(store: std::sync::Arc<crate::store::Store>, style: Style, window: &mut Window, cx: &mut Context<MainWindow>) -> Self {
        let input = cx.new(|cx| new_editor(window, cx).placeholder("输入或粘贴要分析的英文,按 Ctrl+Enter 分析"));
        let view = cx.new(|cx| TextViewState::markdown("", cx).selectable(true).scrollable(true));
        Self {
            input,
            analysis: Analysis::new(store, style, Depth::Full),
            view,
            shown: None,
            lookup: None,
            history: History::load(&History::default_path()),
            history_scroll: UniformListScrollHandle::new(),
            history_confirming: false,
            input_bounds: BoundsCell::default(),
            submit_bounds: BoundsCell::default(),
            result_bounds: BoundsCell::default(),
        }
    }

    pub(crate) fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// 分析了一次:记到历史最前面,列表滚回顶上
    fn history_add(&mut self, text: &str, style: Style, lesson: &Lesson) {
        log_failure(self.history.add(text, style, lesson, crate::wordlog::now_ms()));
        self.history_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

/// 输入框里的文字能不能分析:能时为整理好的文字,不能时为说明(空着时说明为空)
fn usable(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Err(String::new());
    }
    crate::ai_correct::prepare_text(raw).map_err(|e| match e {
        crate::ai_correct::NotUsable::NoLetter => "没有字母,不能分析".to_string(),
        crate::ai_correct::NotUsable::TooLong => format!("超过 {} 字,请分段分析", crate::ai_correct::MAX_CHARS),
    })
}

// ---------------- 结果的 Markdown ----------------

/// 正文里的文字:去掉换行,转义 Markdown 和 HTML 的特殊字符
pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' => {}
            '\n' => out.push(' '),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '#' | '~' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// 一个个词分别包上标记,空白留在标记外面(标记里的空白会被吃掉,词就粘在一起)
fn wrap_words(s: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |out: &mut String, word: &mut String| {
        if !word.is_empty() {
            out.push_str(open);
            out.push_str(&esc(word));
            out.push_str(close);
            word.clear();
        }
    };
    for ch in s.chars() {
        if ch.is_whitespace() {
            flush(&mut out, &mut word);
            out.push_str(&esc(&ch.to_string()));
        } else {
            word.push(ch);
        }
    }
    flush(&mut out, &mut word);
    out
}

/// 新加的:绿色底;删掉的:划线、淡红底
fn ins(s: &str) -> String {
    wrap_words(s, &format!("<mark style=\"background-color: #{INS_RGB:06X}40\">"), "</mark>")
}

fn del(s: &str) -> String {
    wrap_words(s, &format!("<mark style=\"background-color: #{DEL_RGB:06X}26\"><del>"), "</del></mark>")
}

/// ①下面放"复制"按钮的占位:这种语言的代码块在结果区画成按钮
const COPY_BLOCK: &str = "qingyu-copy";

/// 不带标记的全文,保留分段
fn paragraphs(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).map(esc).collect::<Vec<_>>().join("\n\n")
}

/// 标出改动的全文
fn marked(segs: &[(Op, String)]) -> String {
    let mut line = String::new();
    for (i, (op, t)) in segs.iter().enumerate() {
        match op {
            Op::Same => line.push_str(&esc(t)),
            Op::Del => {
                line.push_str(&del(t));
                if segs.get(i + 1).is_some_and(|(op, _)| *op == Op::Ins) {
                    line.push(' ');
                }
            }
            Op::Ins => line.push_str(&ins(t)),
        }
    }
    line
}

/// 六节的 Markdown。`segs` 是原文和改好的句子的改动(不标时为 `None`)
pub(crate) fn lesson_markdown(lesson: &Lesson, segs: Option<&[(Op, String)]>) -> String {
    let mut md = String::new();
    let none = |md: &mut String, t: &str| {
        md.push_str(t);
        md.push_str("\n\n");
    };
    // ① 改好的句子
    md.push_str("### ① 改好的句子\n\n");
    md.push_str(&paragraphs(&lesson.corrected));
    md.push_str(&format!("\n\n```{COPY_BLOCK}\n```\n\n"));
    // ② 中文意思
    md.push_str("### ② 中文意思\n\n");
    if lesson.zh.is_empty() {
        none(&mut md, "(没有给出)");
    } else {
        none(&mut md, &esc(&lesson.zh));
    }
    // ③ 为什么改
    md.push_str("### ③ 为什么改\n\n");
    let segs = segs.filter(|s| crate::ai_diff::changed(s));
    if let Some(segs) = segs {
        none(&mut md, &marked(segs));
    }
    if lesson.changes.is_empty() {
        if segs.is_none() {
            none(&mut md, "没有需要改的地方。");
        }
    } else {
        md.push_str("| 原来 → 改成 | 为什么 |\n|---|---|\n");
        for c in &lesson.changes {
            let what = match (c.from.is_empty(), c.to.is_empty()) {
                (true, _) => format!("加上 {}", ins(&c.to)),
                (_, true) => format!("删掉 {}", del(&c.from)),
                _ => format!("{} → {}", del(&c.from), ins(&c.to)),
            };
            md.push_str(&format!("| {what} | {} |\n", esc(&c.why)));
        }
        md.push('\n');
    }
    // ④ 怎么读懂这句话
    md.push_str("### ④ 怎么读懂这句话\n\n");
    if !lesson.chunks.is_empty() {
        md.push_str("| 这一块 | 在说什么 |\n|---|---|\n");
        for c in &lesson.chunks {
            md.push_str(&format!("| {} | {} |\n", esc(&c.text), esc(&c.meaning)));
        }
        md.push('\n');
    }
    if !lesson.tip.is_empty() {
        none(&mut md, &format!("**听或读的时候**:{}", esc(&lesson.tip)));
    } else if lesson.chunks.is_empty() {
        none(&mut md, "(没有给出)");
    }
    // ⑤ 换个说法
    md.push_str("### ⑤ 换个说法\n\n");
    if lesson.spoken.is_empty() && lesson.written.is_empty() {
        none(&mut md, "(没有给出)");
    } else {
        if !lesson.spoken.is_empty() {
            md.push_str(&format!("- **说话时**:{}\n", esc(&lesson.spoken)));
        }
        if !lesson.written.is_empty() {
            md.push_str(&format!("- **写文章时**:{}\n", esc(&lesson.written)));
        }
        md.push('\n');
    }
    // ⑥ 值得学的表达
    md.push_str("### ⑥ 值得学的表达\n\n");
    if lesson.expressions.is_empty() {
        none(&mut md, "这段话里没有特别值得学的表达。");
    } else {
        md.push_str("| 表达 | 意思 | 什么时候用 | 例句 |\n|---|---|---|---|\n");
        for e in &lesson.expressions {
            md.push_str(&format!(
                "| **{}** | {} | {} | {} |\n",
                esc(&e.phrase),
                esc(&e.meaning),
                esc(&e.usage),
                esc(&e.example)
            ));
        }
    }
    md.trim_end().to_string()
}

impl AnalysisHost for MainWindow {
    fn analysis(&mut self) -> &mut Analysis {
        &mut self.analyze.analysis
    }

    fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(View::Settings(SettingsTab::Ai), window, cx);
    }

    /// 换风格:结果已经有了时,历史里记下现在看的是哪种
    fn pick_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.analyze.analysis.set_style(style, cx);
        let AnalyzeUi { analysis: a, history, .. } = &mut self.analyze;
        if let Some(l) = a.lesson() {
            log_failure(history.viewed(&a.text, a.style, l));
        }
    }

    fn analyzed(&mut self, text: &str, style: Style, lesson: &Lesson) {
        self.analyze.history_add(text, style, lesson);
    }
}

/// 历史写不进文件时只记日志:内存里的仍可用
fn log_failure(r: Result<(), String>) {
    if let Err(e) = r {
        eprintln!("[分析] 历史没有存下: {e}");
    }
}

impl MainWindow {
    /// 订阅输入框的变化:重画(字数、"原文已修改")
    pub(crate) fn subscribe_analyze(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let input = self.analyze.input.clone();
        cx.subscribe_in(&input, window, |_, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
    }

    /// 进入分析页时:焦点在输入框,原有文字全选(同翻译页)
    pub(crate) fn focus_analyze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.analyze.input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    }

    /// "分析"按钮、Ctrl+Enter:原文和服务都没变、结果已在或正在请求时不重发
    pub(crate) fn analyze_submit(&mut self, cx: &mut Context<Self>) {
        let Ok(text) = usable(&self.analyze.text(cx)) else {
            return;
        };
        let (config, provider_name) = self.ai_current();
        let a = &self.analyze.analysis;
        if a.same_input(&text, config.as_ref()) && !matches!(a.outcome, Outcome::Failed { .. }) {
            return;
        }
        self.analyze.analysis.start(text, config, provider_name, cx);
        // 本地缓存里有,马上就出了结果:也算分析了一次(要请求的等结果到了再记)
        let a = &self.analyze.analysis;
        if let Some(l) = a.lesson().cloned() {
            let (text, style) = (a.text.clone(), a.style);
            self.analyze.history_add(&text, style, &l);
        }
    }

    /// 点历史的一条:放回原文和当时的结果,不请求;位置和时间不变
    fn analyze_history_open(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let (config, provider_name) = self.ai_current();
        let ui = &mut self.analyze;
        let s = ui.history.get(id).ok_or("历史里没有这一条")?;
        ui.analysis.restore(s.text.clone(), s.style, &s.lessons, config, provider_name);
        ui.lookup = None;
        let text = s.text.clone();
        ui.input.update(cx, |s, cx| s.set_value(text, window, cx));
        cx.notify();
        Ok(())
    }

    /// 从历史里删掉一条;正显示着的结果不动
    fn analyze_history_remove(&mut self, id: i64, cx: &mut Context<Self>) -> Result<(), String> {
        self.analyze.history.remove(id)?;
        if self.analyze.history.items.is_empty() {
            self.analyze.history_confirming = false;
        }
        cx.notify();
        Ok(())
    }

    /// 清空历史:`ask` 出确认行,`confirm` 清空,`cancel` 收起
    fn analyze_history_clear(&mut self, step: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let ui = &mut self.analyze;
        match step {
            "ask" if ui.history.items.is_empty() => return Err("没有分析历史".into()),
            "ask" => ui.history_confirming = true,
            "cancel" => ui.history_confirming = false,
            "confirm" if !ui.history_confirming => return Err("还没有确认".into()),
            "confirm" => {
                ui.history_confirming = false;
                ui.history.clear()?;
            }
            other => return Err(format!("step 应为 ask、confirm 或 cancel,而不是 {other}")),
        }
        cx.notify();
        Ok(())
    }

    /// 从别的页(收藏的句子、翻译页)点"分析":跳到分析页,放进这段文字并开始分析。
    /// 太长等不能分析时只跳过去,分析页自己会说明
    pub(crate) fn analyze_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(View::Analyze, window, cx);
        self.analyze.input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
        self.analyze_submit(cx);
        cx.notify();
    }

    fn analyze_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.analyze.input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        let style = self.analyze.analysis.style;
        self.analyze.analysis = Analysis::new(self.store.clone(), style, Depth::Full);
        self.analyze.lookup = None;
        cx.notify();
    }

    /// 结果里松开鼠标、改了选区之后:选中的是一个能查的英文词就在旁边放"查询",否则收起。
    /// 没有鼠标位置时(全选)放在结果区左上角往里 8、8
    fn analyze_selection_changed(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let word = lookup_word(&self.analyze.view.read(cx).selected_text());
        let Some(word) = word else {
            if self.analyze.lookup.take().is_some() {
                cx.notify();
            }
            return;
        };
        let area = self.analyze.result_bounds.get();
        let pos = at
            .map(|p| (f32::from(p.x), f32::from(p.y)))
            .or_else(|| area.map(|b| (f32::from(b.origin.x) + 8., f32::from(b.origin.y) + 8.)));
        let Some((x, y)) = pos else { return };
        let left = area.map_or(0., |b| f32::from(b.origin.x));
        let right = f32::from(self.window_width) - 12.;
        let (x, y) = if at.is_some() { lookup_button_pos((x, y), (left, right), LOOKUP_W) } else { (x, y) };
        self.analyze.lookup = Some(LookupButton { word, x, y, from: TextBox::Result });
        cx.notify();
    }

    /// 点"查询":在按钮下方弹出取词框
    fn analyze_lookup(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let b = self.analyze.lookup.take().ok_or("没有查询按钮")?;
        let at = ::platform::screen::client_rect_on_screen(self.own_hwnd).map(|r| {
            let s = self.scale_factor;
            (r.left + ((b.x + LOOKUP_W / 2.) * s) as i32, r.top + ((b.y + LOOKUP_H) * s) as i32)
        });
        let opts = crate::popup::ShowOpts { origin: crate::popup::Origin::Translate, activate: true };
        self.show_popup(crate::selection::Selection::Lookup(b.word), at, None, opts, cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn analyze_op(&mut self, op: AnalyzeOp, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        match op {
            AnalyzeOp::SetText(t) => {
                self.analyze.input.update(cx, |s, cx| s.set_value(t, window, cx));
                cx.notify();
            }
            AnalyzeOp::Submit => self.analyze_submit(cx),
            AnalyzeOp::Style(s) => self.pick_style(s, cx),
            AnalyzeOp::Retry => self.analyze.analysis.retry(cx),
            AnalyzeOp::Copy => {
                if !self.analyze.analysis.copy(cx) {
                    return Err("还没有结果,不能复制".into());
                }
            }
            AnalyzeOp::Clear => self.analyze_clear(window, cx),
            AnalyzeOp::OpenSettings => self.open_ai_settings(window, cx),
            AnalyzeOp::SelectAll => {
                if self.analyze.shown.is_none() {
                    return Err("还没有结果".into());
                }
                self.analyze.view.update(cx, |s, cx| s.select_all(cx));
                self.analyze_selection_changed(None, cx);
            }
            AnalyzeOp::Lookup => self.analyze_lookup(cx)?,
            AnalyzeOp::HistoryOpen(i) | AnalyzeOp::HistoryRemove(i) => {
                let id = self.analyze.history.items.get(i).ok_or("历史里没有这一条")?.id;
                match op {
                    AnalyzeOp::HistoryOpen(_) => self.analyze_history_open(id, window, cx)?,
                    _ => self.analyze_history_remove(id, cx)?,
                }
            }
            AnalyzeOp::HistoryClear(step) => self.analyze_history_clear(&step, cx)?,
        }
        Ok(())
    }

    /// 调试状态的 `analyze`
    pub(crate) fn analyze_state(&self, cx: &App) -> Value {
        let text = self.analyze.text(cx);
        let a = &self.analyze.analysis;
        let mut v = a.state();
        v["input"] = json!(text);
        v["stale"] = json!(self.analyze_stale(&text));
        v["note"] = json!(usable(&text).err());
        v["markdown"] = json!(self.analyze.shown);
        v["selected"] = json!(self.analyze.view.read(cx).selected_text());
        v["lookup"] = json!(self.analyze.lookup.as_ref().map(|b| json!({"word": b.word, "x": b.x, "y": b.y})));
        v["history"] = json!(
            self.analyze
                .history
                .items
                .iter()
                .map(|s| json!({
                    "text": s.text, "at_ms": s.id, "style": s.style.id(), "current": self.analyze_is_current(&s.text),
                    "styles": s.lessons.iter().map(|(st, _)| st.id()).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        );
        v["history_confirming"] = json!(self.analyze.history_confirming);
        v["layout"] = json!({
            "input": bounds_json(&self.analyze.input_bounds),
            "submit": bounds_json(&self.analyze.submit_bounds),
            "result": bounds_json(&self.analyze.result_bounds),
        });
        v
    }

    /// 输入框里的文字和显示的结果对不上(改过原文)
    fn analyze_stale(&self, text: &str) -> bool {
        let a = &self.analyze.analysis;
        !matches!(a.outcome, Outcome::Idle) && usable(text).is_ok_and(|t| t != a.text)
    }

    /// 结果区现在显示的是不是这段原文
    fn analyze_is_current(&self, text: &str) -> bool {
        let a = &self.analyze.analysis;
        !matches!(a.outcome, Outcome::Idle) && a.text == text
    }

    // ---------------- 界面 ----------------

    /// 左边一列:分析过的,最新的在前
    pub(crate) fn render_analyze_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let count = self.analyze.history.items.len();
        let head = h_flex()
            .h(px(36.))
            .flex_shrink_0()
            .pl_4()
            .pr_3()
            .items_center()
            .text_xs()
            .text_color(look.shell_muted)
            .child(div().flex_1().child(if count == 0 { "历史".to_string() } else { format!("历史({count}/{CAP})") }))
            .when(count > 0, |el| {
                el.child(Button::new("analyze-history-clear").ghost().xsmall().label("清空历史").on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.analyze_history_clear("ask", cx);
                })))
            });
        let confirm = self.analyze.history_confirming.then(|| {
            div().px_2().pb_2().child(crate::sidebar::confirm_row(
                look,
                "清空后不能恢复".into(),
                "清空",
                ("analyze-history-yes", 0),
                ("analyze-history-no", 0),
                cx.listener(|this, _, _, cx| {
                    if let Err(e) = this.analyze_history_clear("confirm", cx) {
                        eprintln!("[分析] 历史没有清空: {e}");
                    }
                }),
                cx.listener(|this, _, _, cx| {
                    let _ = this.analyze_history_clear("cancel", cx);
                }),
            ))
        });
        let body: AnyElement = if count == 0 {
            div()
                .px_4()
                .text_xs()
                .line_height(relative(1.6))
                .text_color(look.shell_muted)
                .child("分析过的句子会存在这里,点一下就能再看,不用重新分析")
                .into_any_element()
        } else {
            let scroll = &self.analyze.history_scroll;
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    uniform_list(
                        "analyze-history",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.render_analyze_history_row(i, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(scroll)
                    .size_full()
                    // 右边多留一点,滚动条不压在行上
                    .pl_2()
                    .pr_3(),
                )
                .child(gpui_kit::component::scroll::Scrollbar::vertical(scroll))
                .into_any_element()
        };
        v_flex().w(px(SIDEBAR_WIDTH)).h_full().flex_shrink_0().child(head).children(confirm).child(body)
    }

    /// 历史的一条:原文(一行,放不下的省略)、风格和时间;鼠标停在上面时右边有删除
    fn render_analyze_history_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let Some(s) = self.analyze.history.items.get(i) else { return div().into_any_element() };
        let (id, current) = (s.id, self.analyze_is_current(&s.text));
        let group: SharedString = format!("analyze-history-{i}").into();
        let time = crate::vocab_page::time_text(s.id, crate::wordlog::now_ms(), ::platform::time::utc_offset_ms());
        // 只取开头一段:原文最长 5000 字,一行放不下那么多
        let line: String = s.text.chars().take(200).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
        h_flex()
            .id(("analyze-history", i))
            .group(group.clone())
            .w_full()
            .h(px(HISTORY_ROW_H))
            .px_2()
            .gap_1()
            .items_center()
            .rounded(look.radius)
            .cursor_pointer()
            .hover(|s| s.bg(look.hover))
            .when(current, |el| el.bg(look.accent_soft))
            .on_click(cx.listener(move |this, _, window, cx| {
                let _ = this.analyze_history_open(id, window, cx);
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .w_full()
                            .text_sm()
                            .text_color(if current { look.accent } else { look.shell_text })
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(line),
                    )
                    .child(div().text_xs().text_color(look.shell_muted).child(format!("{} · {time}", s.style.label()))),
            )
            .child(
                div().flex_shrink_0().invisible().group_hover(group, |s| s.visible()).child(
                    Button::new(("analyze-history-remove", i))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::X))
                        .tooltip("从历史删除")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let _ = this.analyze_history_remove(id, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    pub(crate) fn render_analyze_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let text = self.analyze.text(cx);
        // 结果的 Markdown 变了才放进文字控件(放进去会清掉选区)
        let md = self
            .analyze
            .analysis
            .lesson()
            .map(|l| lesson_markdown(l, self.analyze.analysis.segments().as_deref()));
        if md != self.analyze.shown {
            let t = md.clone().unwrap_or_default();
            self.analyze.view.update(cx, |s, cx| s.set_text(&t, cx));
            self.analyze.shown = md;
            self.analyze.lookup = None;
        }
        let pad = match look.theme.shape.paper_card {
            Some((inset, _)) => px(inset.max(6.)),
            None => px(12.),
        };
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .px(pad)
            .pb(pad)
            .child(self.render_analyze_top(cx))
            .child(self.render_analyze_input(window, cx))
            .child(self.render_analyze_actions(&text, cx))
            .child(self.render_analyze_result(&text, cx))
            .children(self.render_analyze_lookup(cx))
    }

    /// 上面一行:风格按钮,右边是所用的 AI 服务
    fn render_analyze_top(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let (_, provider) = self.ai_current();
        h_flex()
            .h(px(36.))
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(div().text_xs().text_color(look.shell_muted).child("风格"))
            .child(self.analyze.analysis.render_styles(cx))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(look.shell_muted)
                    .whitespace_nowrap()
                    .child(format!("AI 服务:{provider}")),
            )
    }

    fn render_analyze_input(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let input = self.analyze.input.clone();
        // 自动变高:同翻译页,4 ~ 10 行
        let (height, focused) = {
            let s = input.read(cx);
            let line = s.line_height().unwrap_or(window.rem_size() * 1.25);
            let rows = s.display_map().wrap_row_count().clamp(INPUT_ROWS.0, INPUT_ROWS.1);
            (line * rows as f32 + px(INPUT_PAD_Y * 2. + 2.), s.focus_handle(cx).is_focused(window))
        };
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            // Ctrl+Enter 分析:在输入框插入换行之前截下
            .capture_action(cx.listener(|this, a: &Enter, _, cx| {
                if a.secondary {
                    cx.stop_propagation();
                    this.analyze_submit(cx);
                }
            }))
            .child(
                Editor::new(&input)
                    .font_family(look.font.clone())
                    .text_size(px(14.))
                    .line_height(rems(1.25))
                    .pl(px(EDITOR_EXTRA_LEFT))
                    .h(height)
                    .when(focused, |e| e.border_color(look.accent))
                    .context_menu(edit_menu(input.clone(), true)),
            )
            .child(track(self.analyze.input_bounds.clone()))
    }

    /// 操作行:正中大的"分析"按钮(停在上面马上提示 Ctrl+Enter);左端说明,右端字数、"复制结果"和"清空"
    fn render_analyze_actions(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let a = &self.analyze.analysis;
        let ok = usable(text);
        let note = ok.as_ref().err().cloned().unwrap_or_default();
        let loading = matches!(a.outcome, Outcome::Loading) && !self.analyze_stale(text);
        let can_copy = a.result_text().is_some();
        let count = text.trim().chars().count();
        h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .gap_3()
            .items_center()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(div().text_xs().text_color(look.shell_muted).text_ellipsis().whitespace_nowrap().child(note)),
            )
            .child(
                div().relative().flex_shrink_0().child(track(self.analyze.submit_bounds.clone())).child(
                    Button::new("analyze-submit")
                        .primary()
                        .h(px(36.))
                        .min_w(px(120.))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .label(if loading { "分析中" } else { "分析" })
                        .loading(loading)
                        .disabled(ok.is_err() && !loading)
                        .tooltip("Ctrl+Enter")
                        .tooltip_show_delay(std::time::Duration::ZERO)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.analyze.input.update(cx, |s, cx| s.focus(window, cx));
                            this.analyze_submit(cx);
                        })),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_3()
                    .items_center()
                    .justify_end()
                    .when(count > 0, |el| {
                        el.child(div().text_xs().text_color(look.shell_muted).whitespace_nowrap().child(format!("{count} 字")))
                    })
                    .child(
                        Button::new("analyze-copy")
                            .ghost()
                            .small()
                            .label(if a.copied { "已复制" } else { "复制结果" })
                            .disabled(!can_copy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.analyze.analysis.copy(cx);
                            })),
                    )
                    .child(
                        Button::new("analyze-clear")
                            .ghost()
                            .small()
                            .label("清空")
                            .disabled(text.is_empty() && matches!(a.outcome, Outcome::Idle))
                            .on_click(cx.listener(|this, _, window, cx| this.analyze_clear(window, cx))),
                    ),
            )
    }

    /// 结果区:还没分析时一句提示;加载中、出错同弹框;有结果时是可选中的六节
    fn render_analyze_result(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let a = &self.analyze.analysis;
        let stale = self.analyze_stale(text).then(|| {
            div().text_xs().text_color(look.paper_muted).child("原文已修改,按 Ctrl+Enter 重新分析")
        });
        let body: AnyElement = match a.render_waiting(look, cx) {
            Some(el) => v_flex().p_3().gap_2().children(stale).child(el).into_any_element(),
            None if self.analyze.shown.is_some() => v_flex()
                .size_full()
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .px_3()
                        .pt_2()
                        .gap_1()
                        .children(stale)
                        .child(a.render_note_row(look, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .pl_3()
                        .pb_2()
                        .text_size(px(15.))
                        .line_height(relative(1.6))
                        .text_color(look.paper_text)
                        .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| {
                            this.analyze_selection_changed(Some(e.position), cx)
                        }))
                        .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                            if e.keystroke.modifiers.shift || e.keystroke.modifiers.control {
                                this.analyze_selection_changed(None, cx)
                            }
                        }))
                        .child(
                            TextView::new(&self.analyze.view)
                                .markdown_block_parser(|node, _| match node {
                                    markdown_ast::Node::Code(c) if c.lang.as_deref() == Some(COPY_BLOCK) => {
                                        Some(MarkdownNode::new(COPY_BLOCK, ()))
                                    }
                                    _ => None,
                                })
                                .markdown_block_renderer(COPY_BLOCK, {
                                    let (window, copied) = (cx.entity().downgrade(), a.copied);
                                    move |_, _, _| {
                                        let window = window.clone();
                                        h_flex().pb_2().child(
                                            Button::new("analyze-copy-corrected")
                                                .outline()
                                                .small()
                                                .label(if copied { "已复制" } else { "复制" })
                                                .on_click(move |_, _, cx| {
                                                    let _ = window.update(cx, |this, cx| {
                                                        this.analyze.analysis.copy(cx);
                                                    });
                                                }),
                                        )
                                    }
                                })
                                .selectable(true)
                                .scrollable(true)
                                .pr(px(PREVIEW_SCROLLBAR_GAP))
                                .style(crate::md_style::text_view_style(look)),
                        ),
                )
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(look.paper_muted)
                .child("输入或粘贴英文,按 Ctrl+Enter 分析:改正、讲清为什么改,并整理出值得学的表达")
                .into_any_element(),
        };
        let card = v_flex()
            .flex_1()
            .min_h_0()
            .relative()
            .bg(look.paper_bg)
            .text_color(look.paper_text)
            .child(track(self.analyze.result_bounds.clone()))
            .child(body)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.analyze.lookup.take().is_some() {
                    cx.notify();
                }
            }));
        match look.theme.shape.paper_card {
            Some((_, border)) => card.border(px(border)).border_color(look.paper_line).rounded(look.radius),
            None => card.border_t(look.line).border_color(look.shell_line),
        }
    }

    fn render_analyze_lookup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let b = self.analyze.lookup.as_ref()?;
        Some(deferred(
            anchored().position(point(px(b.x), px(b.y))).child(
                Button::new("analyze-lookup")
                    .small()
                    .label("查询")
                    .w(px(LOOKUP_W))
                    .h(px(LOOKUP_H))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.analyze_lookup(cx);
                    })),
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Lesson, Op, del, lesson_markdown, usable};
    use online::ai::{Change, Chunk, Expression};

    #[test]
    fn stage14_a22_usable() {
        assert_eq!(usable("   \n"), Err(String::new()));
        assert_eq!(usable("123 ,."), Err("没有字母,不能分析".into()));
        assert_eq!(usable("  I has a apple.\r\n"), Ok("I has a apple.".into()));
        assert_eq!(usable(&"a".repeat(5000)), Ok("a".repeat(5000)));
        assert_eq!(usable(&"a".repeat(5001)), Err("超过 5000 字,请分段分析".into()));
    }

    #[test]
    fn stage14_a23_lesson_markdown() {
        let l = Lesson {
            corrected: "I have a *big* apple.".into(),
            zh: "我有一个大苹果。".into(),
            changes: vec![
                Change { from: "has".into(), to: "have".into(), why: "说自己用 have".into() },
                Change { from: String::new(), to: "big".into(), why: "加上形容".into() },
            ],
            chunks: vec![Chunk { text: "I have | a".into(), meaning: "我有".into() }],
            tip: "先听动词".into(),
            spoken: "I've got one.".into(),
            written: String::new(),
            expressions: vec![Expression { phrase: "have got".into(), meaning: "有".into(), usage: "口语".into(), example: "I've got time.".into() }],
        };
        let segs = vec![(Op::Same, "I ".to_string()), (Op::Del, "has".into()), (Op::Ins, "have".into()), (Op::Same, " a <x> apple.".into())];
        let md = lesson_markdown(&l, Some(&segs));
        // 固定六节,顺序不变
        let heads: Vec<&str> = md.lines().filter(|s| s.starts_with("### ")).collect();
        assert_eq!(heads, ["### ① 改好的句子", "### ② 中文意思", "### ③ 为什么改", "### ④ 怎么读懂这句话", "### ⑤ 换个说法", "### ⑥ 值得学的表达"]);
        // ① 是不带标记的全文和"复制"的占位;标出改动的全文在③的标题和表格之间
        assert!(md.starts_with("### ① 改好的句子\n\nI have a \\*big\\* apple.\n\n```qingyu-copy\n```\n\n### ② "), "{md}");
        let why = md.split("### ③ 为什么改\n\n").nth(1).unwrap();
        let diff = why.find("<del>has</del></mark> <mark style=\"background-color: #1F9D5540\">have</mark>");
        assert!(diff.is_some_and(|i| i < why.find("| 原来 → 改成").unwrap()), "{md}");
        // 多个词:每个词单独标,空白在标记外面
        assert_eq!(del("you  will "), "<mark style=\"background-color: #D83A2E26\"><del>you</del></mark>  <mark style=\"background-color: #D83A2E26\"><del>will</del></mark> ");
        // 转义:HTML 和表格里的竖线
        assert!(md.contains("a &lt;x&gt; apple.") && md.contains("I have \\| a"), "{md}");
        assert!(md.contains("| 加上 <mark"));
        assert!(md.contains("**听或读的时候**:先听动词"));
        assert!(md.contains("- **说话时**:I've got one.") && !md.contains("写文章时"));
        assert!(md.contains("| **have got** | 有 | 口语 | I've got time. |"));
        // ① 保留分段、转义星号;空的几节写说明
        let empty = Lesson { corrected: "Hi *x*\r\n\r\n  Bye.".into(), ..Lesson::default() };
        let md = lesson_markdown(&empty, None);
        assert!(md.contains("Hi \\*x\\*\n\nBye.\n\n") && md.contains("没有需要改的地方。") && md.contains("这段话里没有特别值得学的表达。"));
        assert_eq!(md.matches("(没有给出)").count(), 3);
    }
}
