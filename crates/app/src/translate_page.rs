//! 主窗口的翻译页(第 12 阶段,验收文档《第12阶段-查词与翻译分开》)。
//!
//! 与设置页、生词本页一样是 gpui 原生整页:进入时把词条区的 WebView 藏起来,不重新加载。
//! 逻辑在 [`crate::translate_session`];这里是界面、发请求和"选中英文词查词"(D23)。

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::base::input::InputBaseState;
use gpui_kit::base::text::{TextView, TextViewState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Editor, EditorState, Enter, InputEvent, InputModeKind, Textarea, TextareaState, TextDecorationCollection,
};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use render::page::NoticeButton;
use serde_json::{Value, json};

use crate::settings_page::SettingsTab;
use crate::shortcuts::Act;
use crate::speak::{self, Part, Speaker, Speaking};
use crate::store::Tab;
use crate::translate_session::{
    Lang, PageState, Request, ResultView, Side, Stale, TranslateSession, char_count, direction_hint, loading_text,
    lookup_button_pos, lookup_word, md_notes, over_limit, rail_tooltip,
};
use online::markdown::{Evidence, Span};
use crate::window::{MainWindow, View};

/// "复制译文"点过之后显示"已复制"的时长(D10)
const COPIED_FOR: Duration = Duration::from_millis(1500);
/// "查询"按钮的大小
pub(crate) const LOOKUP_W: f32 = 48.;
pub(crate) const LOOKUP_H: f32 = 24.;
/// 改了原文之后等多久再在后台识别、着色(第 13 阶段技术要点 4.2)
const ANALYSE_AFTER: Duration = Duration::from_millis(100);
/// 输入框的行数范围(同第 12 阶段的自动变高)
pub(crate) const INPUT_ROWS: (usize, usize) = (4, 10);
/// 多行输入框上下的内边距;编辑器左边距比多行输入框少的部分
pub(crate) const INPUT_PAD_Y: f32 = 8.;
pub(crate) const EDITOR_EXTRA_LEFT: f32 = 4.;
/// 预览右边给滚动条留的宽度
pub(crate) const PREVIEW_SCROLLBAR_GAP: f32 = 20.;
/// 预览里不加载图片:任何图片都换成这张 1 × 1 的透明图(D12)
const BLANK_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01,
    0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41,
    0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
    0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// 预览里所有图片换成的透明图
fn blank_image() -> std::sync::Arc<gpui_kit::Image> {
    static IMG: std::sync::LazyLock<std::sync::Arc<gpui_kit::Image>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, BLANK_PNG.to_vec())));
    IMG.clone()
}

/// 输入框的 Markdown 识别结果(后台算,第 13 阶段技术要点 4.2)
#[derive(Default)]
pub(crate) struct InputMd {
    /// 算的是哪段文字
    text: String,
    pub markdown: bool,
    pub evidence: Evidence,
    pub spans: Vec<(Range<usize>, Span)>,
    /// 语言识别用的文字:Markdown 时只有正文
    pub prose: Option<String>,
    /// 后台还没算完
    pub pending: bool,
    generation: u64,
    /// 着色用的是哪套颜色(换主题时重设)
    colors: Option<crate::theme_ui::MdColors>,
}

impl InputMd {
    /// 方向提示、识别用的文字:上次识别是 Markdown 时用它的正文(打字时不来回跳),否则用原文
    pub(crate) fn basis<'a>(&'a self, text: &'a str) -> &'a str {
        match &self.prose {
            Some(p) if !text.trim().is_empty() => p,
            _ => text,
        }
    }
}

/// 后台识别的结果
struct Analysis {
    evidence: Evidence,
    spans: Vec<(Range<usize>, Span)>,
    prose: Option<String>,
}

fn analyse(text: &str) -> Analysis {
    let evidence = online::markdown::evidence(text);
    if evidence.is_markdown() {
        Analysis { spans: online::markdown::highlight_spans(text), prose: Some(online::markdown::prose(text)), evidence }
    } else {
        Analysis { evidence, spans: Vec::new(), prose: None }
    }
}

/// 译文区现在用的控件(调试状态 `markdown.result_widget`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultWidget {
    Textarea,
    TextView,
    Editor,
}

impl ResultWidget {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            ResultWidget::Textarea => "textarea",
            ResultWidget::TextView => "textview",
            ResultWidget::Editor => "editor",
        }
    }
}

/// 右键菜单的文字跟组件库的语言走
fn menu_label(en: &'static str, zh: &'static str) -> &'static str {
    if gpui_kit::component::locale().starts_with("zh") { zh } else { en }
}

/// 编辑器的右键菜单:与多行输入框相同的四项(组件库给代码编辑器加的"转到定义"等不要,X1)
pub(crate) fn edit_menu(state: Entity<EditorState>, editable: bool) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    use gpui_kit::component::input::{Copy, Cut, Paste, SelectAll};
    move |menu, _, cx| {
        let has_sel = !state.read(cx).selected_range().is_empty();
        menu.menu_with_disabled(menu_label("Cut", "剪切"), !(editable && has_sel), Box::new(Cut))
            .menu_with_disabled(menu_label("Copy", "复制"), !has_sel, Box::new(Copy))
            .menu_with_disabled(menu_label("Paste", "粘贴"), !editable, Box::new(Paste))
            .separator()
            .menu(menu_label("Select All", "全选"), Box::new(SelectAll))
    }
}

/// 一个输入框的选区:范围、文字、末尾右下角、文字区左边
/// 选区:范围、选中的文字、末尾右下角、文字区左边
type BoxSelection = (Range<usize>, String, Option<(f32, f32)>, Option<f32>);

fn selection_of<M: InputModeKind>(state: &InputBaseState<M>) -> BoxSelection {
    let range = state.selected_range();
    let text = if range.is_empty() { String::new() } else { state.selected_value().to_string() };
    let end = state.range_to_bounds(&(range.end..range.end)).map(|b| (f32::from(b.right()), f32::from(b.bottom())));
    let area = state.range_to_bounds(&(0..0)).map(|b| f32::from(b.left()));
    (range, text, end, area)
}

/// 输入框、源码视图用的编辑器:与多行输入框一样,不要行号、折叠等代码功能(技术要点 4.1)
pub(crate) fn new_editor(window: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
    EditorState::new(window, cx)
        .line_number(false)
        .folding(false)
        .indent_guides(false)
        .auto_close(false)
        .smart_indent(false)
        .searchable(false)
        .soft_wrap(true)
}

/// 调试接口的翻译页操作(要点 5):都调用与界面相同的函数
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TranslateOp {
    SetText(String),
    Submit,
    Tab(usize),
    Lang(Side, Lang),
    Select { from: TextBox, start: usize, end: usize },
    Lookup,
    Copy,
    /// 收藏或取消收藏这一句
    Star(bool),
    /// 把这一句拿到分析页去分析
    Analyze,
    /// 朗读英文的原文或译文;正在念时停止
    Speak(Part),
    Retry,
    Clear,
    OpenSettings,
    /// "预览 | 源码"(第 13 阶段)
    View(ResultView),
    /// 在框里全选(第 13 阶段);预览视图之后走松开鼠标的函数
    SelectAll(TextBox),
}

/// 选区在哪个框里
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextBox {
    Input,
    Result,
}

impl TextBox {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            TextBox::Input => "input",
            TextBox::Result => "result",
        }
    }
}

/// 翻译页星标的样子;提交的原文不是句子时没有星标
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SentenceStar {
    pub on: bool,
    pub enabled: bool,
}

/// 句子星标的提示(取词框也用)
pub(crate) fn sentence_star_tip(on: bool) -> String {
    format!("{}{}", if on { "取消收藏" } else { "收藏这句话" }, crate::shortcut_page::star_key_hint())
}

/// 选区旁的"查询"按钮(D23)
#[derive(Debug, Clone)]
pub(crate) struct LookupButton {
    pub word: String,
    /// 窗口里的位置(逻辑像素)
    pub x: f32,
    pub y: f32,
    pub from: TextBox,
}

pub(crate) struct TranslateUi {
    pub session: TranslateSession,
    /// 输入框:编辑器,Markdown 时着色(第 13 阶段 D3)
    pub input: Entity<EditorState>,
    input_marks: TextDecorationCollection,
    pub md: InputMd,
    /// 纯文字的译文框
    pub output: Entity<TextareaState>,
    /// Markdown 译文的预览、源码视图
    pub preview: Entity<TextViewState>,
    pub source: Entity<EditorState>,
    source_marks: TextDecorationCollection,
    /// 源码视图的着色区间、种类和个数、用的颜色
    source_spans: Vec<(Range<usize>, Span)>,
    pub source_highlights: BTreeMap<&'static str, usize>,
    source_colors: Option<crate::theme_ui::MdColors>,
    /// "预览 | 源码"的选择,本次运行中保持(D7)
    pub result_view: ResultView,
    /// 译文区里现在放的文字,是不是 Markdown
    output_text: Option<(String, bool)>,
    pub strip: crate::tab_strip::TabStrip,
    /// 带"加载中"标记的引擎标签(标签栏用;每次画之前更新)
    pub tabs: Vec<Tab>,
    copied_until: Option<Instant>,
    pub lookup: Option<LookupButton>,
    /// 最近一次复制的译文(调试状态的 `copied`)
    pub copied: Option<String>,
    /// 英文朗读
    pub(crate) speaking: Speaking,
    /// 切换页面、打字到下一帧画完的耗时(T-01、T-02)
    pub timing: Timing,
    /// 各部分上一帧画在哪(调试状态,W-20)
    pub layout: Layout,
}

/// 模式栏宽度和一项的大小(设计文档 4.2.1)
pub(crate) const RAIL_W: f32 = 56.;
const RAIL_ITEM_W: f32 = 48.;
const RAIL_ITEM_H: f32 = 52.;

pub(crate) type BoundsCell = std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>;

/// 上一帧画出的位置,逻辑像素(W-20)
#[derive(Default)]
pub(crate) struct Layout {
    pub rail: [BoundsCell; 5],
    pub content: BoundsCell,
    pub lang_row: BoundsCell,
    pub input: BoundsCell,
    pub submit: BoundsCell,
    pub clear: BoundsCell,
    /// 译文区(预览全选时"查询"按钮的位置,A-20)
    pub result: BoundsCell,
}

/// 记下所在元素这一帧的位置(放在 `relative` 的元素里)
pub(crate) fn track(cell: BoundsCell) -> impl IntoElement {
    canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

/// 调试状态里的位置:`{x, y, w, h}`
pub(crate) fn bounds_json(cell: &BoundsCell) -> Value {
    cell.get().map_or(Value::Null, |b| {
        json!({"x": f32::from(b.origin.x), "y": f32::from(b.origin.y), "w": f32::from(b.size.width), "h": f32::from(b.size.height)})
    })
}

/// 量到下一帧画完的耗时:开始时记下时刻,主窗口下一次画时登记 `on_next_frame`(同 T-06)
#[derive(Default)]
pub(crate) struct Timing {
    pub switch_started: Option<Instant>,
    pub type_started: Option<Instant>,
    pub switch_ms: std::rc::Rc<std::cell::Cell<Option<f64>>>,
    pub type_ms: std::rc::Rc<std::cell::Cell<Option<f64>>>,
}

impl Timing {
    /// 主窗口每次画之前调用
    pub(crate) fn on_render(&mut self, window: &mut Window) {
        for (started, cell) in [(&mut self.switch_started, &self.switch_ms), (&mut self.type_started, &self.type_ms)] {
            if let Some(t) = started.take() {
                let cell = cell.clone();
                window.on_next_frame(move |_, _| cell.set(Some(t.elapsed().as_secs_f64() * 1000.)));
            }
        }
    }
}

impl TranslateUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<MainWindow>) -> Self {
        let input = cx.new(|cx| new_editor(window, cx).placeholder("输入或粘贴要翻译的文字,按 Ctrl+Enter 翻译"));
        let input_marks = input.update(cx, |s, cx| s.create_decorations_collection(Vec::new(), cx));
        let output = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx).soft_wrap(true);
            s.set_readonly(true, cx);
            s
        });
        let preview = cx.new(|cx| TextViewState::markdown("", cx).selectable(true).scrollable(true));
        let source = cx.new(|cx| {
            let mut s = new_editor(window, cx);
            s.set_readonly(true, cx);
            s
        });
        let source_marks = source.update(cx, |s, cx| s.create_decorations_collection(Vec::new(), cx));
        Self {
            session: TranslateSession::default(),
            input,
            input_marks,
            md: InputMd::default(),
            output,
            preview,
            source,
            source_marks,
            source_spans: Vec::new(),
            source_highlights: BTreeMap::new(),
            source_colors: None,
            result_view: ResultView::default(),
            output_text: None,
            strip: Default::default(),
            tabs: Vec::new(),
            copied_until: None,
            lookup: None,
            copied: None,
            speaking: Speaking::default(),
            timing: Timing::default(),
            layout: Layout::default(),
        }
    }

    pub(crate) fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// 能朗读的原文:英文,Markdown 时只念正文
    fn speakable_source(&self, text: &str) -> Option<String> {
        let text = match &self.md.prose {
            Some(p) if self.md.text == text => p.trim(),
            _ => text.trim(),
        };
        let english = match self.session.source {
            Lang::Auto => speak::is_english(text),
            Lang::En => speak::has_letters(text),
            Lang::Zh => false,
        };
        english.then(|| text.to_string())
    }

    /// 能朗读的译文:译成了英文,Markdown 时只念正文
    fn speakable_result(&self) -> Option<String> {
        if self.session.submitted_dir()?.target != online::translate::Target::English {
            return None;
        }
        let text = self.session.active_text()?;
        let text = if self.session.active_report().is_some() { online::markdown::prose(text) } else { text.to_string() };
        speak::has_letters(&text).then_some(text)
    }

    fn copied_now(&self) -> bool {
        self.copied_until.is_some_and(|t| Instant::now() < t)
    }
}

impl Speaker for MainWindow {
    fn net(&self) -> std::sync::Arc<crate::store::Store> {
        self.store.clone()
    }

    fn speaking(&mut self) -> &mut Speaking {
        &mut self.translate.speaking
    }

    fn speaking_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

impl MainWindow {
    /// 订阅翻译框的变化:改了原文就收起"查询"按钮,并重画(字数、方向、"原文已修改")
    pub(crate) fn subscribe_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let input = self.translate.input.clone();
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.translate.timing.type_started = Some(Instant::now());
                this.translate.lookup = None;
                this.translate.speaking.clear_error();
                this.analyse_input(cx);
                cx.notify();
            }
        })
    }

    /// 原文变了:等 100 毫秒,在后台识别 Markdown、算着色区间和正文;回来时文字没再变就着色(技术要点 4.2)
    pub(crate) fn analyse_input(&mut self, cx: &mut Context<Self>) {
        let md = &mut self.translate.md;
        md.generation += 1;
        md.pending = true;
        let generation = md.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANALYSE_AFTER).await;
            let Ok(Some(text)) = this.update(cx, |this, cx| {
                (this.translate.md.generation == generation).then(|| this.translate.text(cx))
            }) else {
                return;
            };
            let (text, result) = cx
                .background_executor()
                .spawn(async move {
                    let r = analyse(&text);
                    (text, r)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.translate.md.generation != generation {
                    return;
                }
                let md = &mut this.translate.md;
                md.markdown = result.evidence.is_markdown();
                md.evidence = result.evidence;
                md.spans = result.spans;
                md.prose = result.prose;
                md.text = text;
                md.pending = false;
                md.colors = None;
                this.sync_input_marks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 把识别出的着色放进输入框;换了主题时用新颜色重放
    fn sync_input_marks(&mut self, cx: &mut Context<Self>) {
        let colors = self.look.md;
        let md = &mut self.translate.md;
        if md.colors == Some(colors) {
            return;
        }
        md.colors = Some(colors);
        if md.spans.is_empty() {
            self.translate.input_marks.clear(cx);
        } else {
            self.translate.input_marks.set(crate::md_style::decorations(&md.spans, &colors), cx);
        }
    }

    /// 查词页 ↔ 翻译页(快捷键"查词 / 翻译",D14)。在设置页、生词本页里按:进入翻译页。
    pub(crate) fn toggle_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.view == View::Translate { View::Lookup } else { View::Translate };
        self.translate.timing.switch_started = Some(Instant::now());
        self.set_view(to, window, cx);
    }

    /// 进入翻译页时:焦点在输入框,原有文字全选(D17)
    pub(crate) fn focus_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.translate.input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    }

    pub(crate) fn translate_set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.translate.input.update(cx, |s, cx| s.set_value(text, window, cx));
        self.translate.lookup = None;
        self.analyse_input(cx);
        cx.notify();
    }

    /// "翻译"按钮、`Ctrl+Enter`
    pub(crate) fn translate_submit(&mut self, cx: &mut Context<Self>) {
        let text = self.translate.text(cx);
        if let Some(req) = self.translate.session.submit(&text) {
            speak::stop(self, Some(Part::Result), cx);
            self.send_translate(req, cx);
        }
        cx.notify();
    }

    /// 点引擎标签
    pub(crate) fn translate_pick(&mut self, key: usize, cx: &mut Context<Self>) {
        if self.translate.session.active != Some(key) {
            speak::stop(self, Some(Part::Result), cx);
        }
        if let Some(req) = self.translate.session.pick(key) {
            self.send_translate(req, cx);
        }
        cx.notify();
    }

    pub(crate) fn translate_retry(&mut self, cx: &mut Context<Self>) {
        if let Some(req) = self.translate.session.retry() {
            self.send_translate(req, cx);
        }
        cx.notify();
    }

    pub(crate) fn translate_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        speak::stop(self, None, cx);
        self.translate.session.clear();
        self.translate.input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.translate.lookup = None;
        self.analyse_input(cx);
        cx.notify();
    }

    pub(crate) fn translate_set_lang(&mut self, side: Side, lang: Lang, cx: &mut Context<Self>) {
        self.translate.session.set_lang(side, lang);
        cx.notify();
    }

    /// 朗读按钮:念英文的原文或译文,再点一次停止。没有可念的英文时返回假。
    pub(crate) fn translate_speak(&mut self, part: Part, cx: &mut Context<Self>) -> bool {
        let text = match part {
            Part::Source => self.translate.speakable_source(&self.translate.text(cx)),
            Part::Result => self.translate.speakable_result(),
            Part::Sample => None,
        };
        let Some(text) = text else { return false };
        speak::toggle(self, part, &text, cx);
        true
    }

    /// 朗读按钮:喇叭;正在念时是停止
    fn speak_button(&self, part: Part, cx: &mut Context<Self>) -> Button {
        let on = self.translate.speaking.part() == Some(part);
        let (id, tip) = match part {
            Part::Source => ("translate-speak-source", "朗读原文"),
            Part::Result => ("translate-speak-result", "朗读译文"),
            Part::Sample => ("speech-sample", "试听"),
        };
        Button::new(id)
            .ghost()
            .small()
            .icon(Icon::new(if on { Lucide::CircleStop } else { Lucide::Volume2 }))
            .when(on, |b| b.text_color(self.look.accent))
            .tooltip(if on { "停止" } else { tip })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.translate_speak(part, cx);
            }))
    }

    /// 星标收藏的是提交翻译的那段原文和当前引擎的译文;译文到了才能收藏,已收藏的随时可以取消
    pub(crate) fn translate_star_state(&self) -> Option<SentenceStar> {
        let s = &self.translate.session;
        let text = s.submitted_text().filter(|t| crate::sentences::is_sentence(t))?;
        let on = self.sentences.contains(text);
        Some(SentenceStar { on, enabled: self.sentences.loaded && (on || s.active_text().is_some()) })
    }

    pub(crate) fn translate_star(&mut self, on: bool, cx: &mut Context<Self>) -> Result<(), String> {
        self.translate_star_state().ok_or("没有可收藏的句子")?;
        let s = &self.translate.session;
        let text = s.submitted_text().unwrap_or_default().to_string();
        let translation = s.active_text().map(str::to_string);
        self.sentence_set(&text, translation.as_deref(), on, cx)
    }

    /// "分析":把提交翻译的那段原文拿到分析页去分析;不用等译文。和星标一样,单个的词没有
    pub(crate) fn translate_analyze(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.translate_star_state().ok_or("没有可分析的句子")?;
        let text = self.translate.session.submitted_text().unwrap_or_default().to_string();
        self.analyze_text(&text, window, cx);
        Ok(())
    }

    /// "复制译文"
    pub(crate) fn translate_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.translate.session.active_text().map(str::to_string) else { return false };
        crate::debug::log::write_clipboard(&text, cx);
        self.translate.copied = Some(text);
        self.translate.copied_until = Some(Instant::now() + COPIED_FOR);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
        true
    }

    /// "去设置":设置 · 翻译引擎,返回时回到翻译页(D19)
    pub(crate) fn translate_open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(View::Settings(SettingsTab::Translate), window, cx);
    }

    /// "没有找到"页上的"去翻译"(D18):把这段文字放进输入框(替换原有内容)、切到翻译页并翻译
    pub(crate) fn translate_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.translate_set_text(text, window, cx);
        self.set_view(View::Translate, window, cx);
        self.translate_submit(cx);
    }

    fn send_translate(&mut self, req: Request, cx: &mut Context<Self>) {
        if req.markdown {
            self.send_translate_markdown(req, cx);
            return;
        }
        let Some(rx) = self.store.translate_dir(req.key, &req.text, "main:translate", req.dir) else {
            self.translate.session.on_result(&req, Err(online::Error::Parse("没有这个翻译引擎".into())));
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_else(|_| Err(online::Error::Network("请求被中断".into())));
            let _ = this.update(cx, |this, cx| {
                if this.translate.session.on_result(&req, result) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 按 Markdown 翻译(第 13 阶段):进度依次到达,最后是结果
    fn send_translate_markdown(&mut self, req: Request, cx: &mut Context<Self>) {
        let Some(rx) = self.store.translate_markdown(req.key, &req.text, "main:translate", req.dir) else {
            self.translate.session.on_result(&req, Err(online::Error::Parse("没有这个翻译引擎".into())));
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                let ev = rx.recv().await.unwrap_or_else(|_| online::MdEvent::Done(Err(online::Error::Network("请求被中断".into()))));
                let done = matches!(ev, online::MdEvent::Done(_));
                let _ = this.update(cx, |this, cx| {
                    let changed = match ev {
                        online::MdEvent::Progress { done, total } => this.translate.session.on_progress(&req, done, total),
                        online::MdEvent::Done(r) => this.translate.session.on_md_result(&req, r),
                    };
                    if changed {
                        cx.notify();
                    }
                });
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------------- 选中英文词查词(D23 ~ D25) ----------------

    /// 译文区现在用的控件
    pub(crate) fn result_widget(&self) -> ResultWidget {
        match &self.translate.output_text {
            Some((_, true)) => match self.translate.result_view {
                ResultView::Rendered => ResultWidget::TextView,
                ResultView::Source => ResultWidget::Editor,
            },
            _ => ResultWidget::Textarea,
        }
    }

    /// 某个框的选区(预览视图没有按位置的选区,返回 None)
    fn box_selection(&self, from: TextBox, cx: &App) -> Option<BoxSelection> {
        match (from, self.result_widget()) {
            (TextBox::Input, _) => Some(selection_of(self.translate.input.read(cx))),
            (TextBox::Result, ResultWidget::Textarea) => Some(selection_of(self.translate.output.read(cx))),
            (TextBox::Result, ResultWidget::Editor) => Some(selection_of(self.translate.source.read(cx))),
            (TextBox::Result, ResultWidget::TextView) => None,
        }
    }

    /// 某个框的文字(按位置选中用)
    fn box_text(&self, from: TextBox, cx: &App) -> String {
        match (from, self.result_widget()) {
            (TextBox::Input, _) => self.translate.text(cx),
            (TextBox::Result, ResultWidget::Editor) => self.translate.source.read(cx).value().to_string(),
            _ => self.translate.output.read(cx).value().to_string(),
        }
    }

    /// 松开鼠标、用键盘改了选区之后:选区能查就在选区旁放"查询"按钮,否则收起
    pub(crate) fn translate_selection_changed(&mut self, from: TextBox, fallback: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if from == TextBox::Result && self.result_widget() == ResultWidget::TextView {
            self.preview_selection_changed(fallback, cx);
            return;
        }
        let Some((range, text, end, area)) = self.box_selection(from, cx) else { return };
        let word = (!range.is_empty()).then_some(text).and_then(|s| lookup_word(&s));
        let Some(word) = word else {
            if self.translate.lookup.take().is_some() {
                cx.notify();
            }
            return;
        };
        // 选区末尾的右下角;拿不到时用松开鼠标的位置(X4 的退路)
        let Some((x, y)) = end.or_else(|| fallback.map(|p| (f32::from(p.x), f32::from(p.y)))) else { return };
        let right = f32::from(self.window_width) - 12.;
        let (x, y) = lookup_button_pos((x, y), (area.unwrap_or(0.), right), LOOKUP_W);
        self.translate.lookup = Some(LookupButton { word, x, y, from });
        cx.notify();
    }

    /// 预览视图的选区变了(D9、A-20):读纯文字的选中内容;按钮放在松开鼠标的位置,
    /// 没有鼠标位置时(全选)放在译文区左上角往里 8、8
    fn preview_selection_changed(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let word = lookup_word(&self.translate.preview.read(cx).selected_text());
        let Some(word) = word else {
            if self.translate.lookup.take().is_some() {
                cx.notify();
            }
            return;
        };
        let area = self.translate.layout.result.get();
        let pos = at.map(|p| (f32::from(p.x), f32::from(p.y)))
            .or_else(|| area.map(|b| (f32::from(b.origin.x) + 8., f32::from(b.origin.y) + 8.)));
        let Some((x, y)) = pos else { return };
        let left = area.map_or(0., |b| f32::from(b.origin.x));
        let right = f32::from(self.window_width) - 12.;
        let (x, y) = if at.is_some() { lookup_button_pos((x, y), (left, right), LOOKUP_W) } else { (x, y) };
        self.translate.lookup = Some(LookupButton { word, x, y, from: TextBox::Result });
        cx.notify();
    }

    /// "预览 | 源码"(D7):本次运行中记住
    pub(crate) fn translate_set_view(&mut self, view: ResultView, cx: &mut Context<Self>) {
        if self.translate.result_view != view {
            self.translate.result_view = view;
            if self.translate.lookup.as_ref().is_some_and(|b| b.from == TextBox::Result) {
                self.translate.lookup = None;
            }
            cx.notify();
        }
    }

    /// 在框里全选(调试接口;同 Ctrl+A),之后走与松开鼠标相同的函数
    pub(crate) fn translate_select_all(&mut self, from: TextBox, window: &mut Window, cx: &mut Context<Self>) {
        match (from, self.result_widget()) {
            (TextBox::Input, _) => self.translate.input.update(cx, |s, cx| s.select_all(window, cx)),
            (TextBox::Result, ResultWidget::Textarea) => self.translate.output.update(cx, |s, cx| s.select_all(window, cx)),
            (TextBox::Result, ResultWidget::Editor) => self.translate.source.update(cx, |s, cx| s.select_all(window, cx)),
            (TextBox::Result, ResultWidget::TextView) => self.translate.preview.update(cx, |s, cx| s.select_all(cx)),
        }
        self.translate_selection_changed(from, None, cx);
        if self.translate.lookup.is_none() {
            self.retry_selection(from, 5, window, cx);
        }
    }

    /// 调试接口的 `translate` 操作
    pub(crate) fn translate_op(&mut self, op: TranslateOp, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        match op {
            TranslateOp::SetText(t) => {
                // 与打字相同:发出 Change
                self.translate.input.update(cx, |s, cx| s.replace_all(t, window, cx));
            }
            TranslateOp::Submit => self.translate_submit(cx),
            TranslateOp::Tab(key) => {
                if !self.translate.session.engines.iter().any(|t| t.key == key) {
                    return Err(format!("没有编号为 {key} 的引擎标签"));
                }
                self.translate_pick(key, cx)
            }
            TranslateOp::Lang(side, lang) => self.translate_set_lang(side, lang, cx),
            TranslateOp::Select { from, start, end } => self.translate_select(from, start, end, window, cx)?,
            TranslateOp::Lookup => self.translate_lookup(cx)?,
            TranslateOp::Copy => {
                if !self.translate_copy(cx) {
                    return Err("没有可复制的译文".into());
                }
            }
            TranslateOp::Star(on) => self.translate_star(on, cx)?,
            TranslateOp::Analyze => self.translate_analyze(window, cx)?,
            TranslateOp::Speak(part) => {
                if !self.translate_speak(part, cx) {
                    return Err("这一边没有可朗读的英文".into());
                }
            }
            TranslateOp::Retry => self.translate_retry(cx),
            TranslateOp::Clear => self.translate_clear(window, cx),
            TranslateOp::OpenSettings => self.translate_open_settings(window, cx),
            TranslateOp::View(view) => {
                if self.translate.session.active_report().is_none() {
                    return Err("现在的译文不是 Markdown,没有预览和源码".into());
                }
                self.translate_set_view(view, cx)
            }
            TranslateOp::SelectAll(from) => self.translate_select_all(from, window, cx),
        }
        Ok(())
    }

    /// 调试接口:在某个框里选中一段(字符位置)
    pub(crate) fn translate_select(&mut self, from: TextBox, start: usize, end: usize, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let widget = self.result_widget();
        if from == TextBox::Result && widget == ResultWidget::TextView {
            return Err("预览视图不能按位置选中,请先切到源码".into());
        }
        let text = self.box_text(from, cx);
        let byte = |i: usize| text.char_indices().nth(i).map(|(b, _)| b).unwrap_or(text.len());
        if start > end || end > text.chars().count() {
            return Err("选区超出文字范围".into());
        }
        let range = byte(start)..byte(end);
        match (from, widget) {
            (TextBox::Input, _) => self.translate.input.update(cx, |s, cx| s.set_selected_range(range, cx)),
            (_, ResultWidget::Editor) => self.translate.source.update(cx, |s, cx| s.set_selected_range(range, cx)),
            _ => self.translate.output.update(cx, |s, cx| s.set_selected_range(range, cx)),
        }
        self.translate_selection_changed(from, None, cx);
        if self.translate.lookup.is_none() {
            // 文字刚换过、还没排版时拿不到选区的位置:画完下一帧再算一次
            self.retry_selection(from, 5, window, cx);
        }
        Ok(())
    }

    /// 让窗口画一帧,画完再看选区;最多试 `tries` 次(窗口在后台时不一定自己画)
    fn retry_selection(&mut self, from: TextBox, tries: u8, window: &mut Window, cx: &mut Context<Self>) {
        if tries == 0 {
            return;
        }
        window.refresh();
        cx.on_next_frame(window, move |this, window, cx| {
            this.translate_selection_changed(from, None, cx);
            if this.translate.lookup.is_none() {
                this.retry_selection(from, tries - 1, window, cx);
            }
        });
    }

    /// 点"查询":在选区旁弹出取词框(D23、D24)
    pub(crate) fn translate_lookup(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let b = self.translate.lookup.take().ok_or("没有查询按钮")?;
        let at = ::platform::screen::client_rect_on_screen(self.own_hwnd).map(|r| {
            let s = self.scale_factor;
            (r.left + ((b.x + LOOKUP_W / 2.) * s) as i32, r.top + ((b.y + LOOKUP_H) * s) as i32)
        });
        let opts = crate::popup::ShowOpts { origin: crate::popup::Origin::Translate, activate: true };
        self.show_popup(crate::selection::Selection::Lookup(b.word), at, None, opts, cx);
        cx.notify();
        Ok(())
    }

    // ---------------- 界面 ----------------

    /// 窗口最左边的模式栏"查词 / 翻译 / 分析 / 阅读 / 收藏"(第二轮 D1,设计文档 4.2.1):选中项的画法同侧栏的切换条
    pub(crate) fn render_mode_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let current = self.view.rail_item();
        let keys = self.shortcuts.get(Act::ToggleTranslate)[0].as_ref().map(|c| c.display());
        let item = |i: usize, view: View, icon: Lucide, label: &'static str, id: &'static str| {
            let on = Some(view) == current;
            // 快捷键"查词 / 翻译"只在这两页之间切换,其余的不提示它
            let tip = rail_tooltip(label, if matches!(view, View::Lookup | View::Translate) { keys.as_deref() } else { None });
            v_flex()
                .id(id)
                .relative()
                .w(px(RAIL_ITEM_W))
                .h(px(RAIL_ITEM_H))
                .flex_shrink_0()
                .justify_center()
                .items_center()
                .gap_1()
                .rounded(look.radius)
                .text_xs()
                .cursor_pointer()
                .when_else(
                    on,
                    |el| el.bg(look.accent_soft).text_color(look.accent).font_weight(FontWeight::MEDIUM),
                    |el| el.text_color(look.shell_muted).hover(|s| s.bg(look.hover)),
                )
                .child(Icon::new(icon).size(px(18.)))
                .child(label)
                .child(track(self.translate.layout.rail[i].clone()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.rail_click(view, window, cx)))
        };
        let rule = look.theme.shape.titlebar_rule;
        v_flex()
            .w(px(RAIL_W))
            .h_full()
            .flex_shrink_0()
            .items_center()
            .pt_2()
            .gap_1()
            .when(rule > 0., |el| el.border_r(px(rule)).border_color(look.shell_line))
            .child(item(0, View::Lookup, Lucide::BookOpen, "查词", "rail-lookup"))
            .child(item(1, View::Translate, Lucide::Languages, "翻译", "rail-translate"))
            .child(item(2, View::Analyze, Lucide::SpellCheck, "分析", "rail-analyze"))
            .child(item(3, View::Reading, Lucide::BookOpenText, "阅读", "rail-reading"))
            .child(item(4, View::Favorites, Lucide::Star, "收藏", "rail-favorites"))
    }

    /// 点模式栏的一项;点当前页的那一项没有作用
    pub(crate) fn rail_click(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != view {
            self.translate.timing.switch_started = Some(Instant::now());
            self.set_view(view, window, cx);
        }
    }

    pub(crate) fn render_translate_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let text = self.translate.text(cx);
        let session = &self.translate.session;
        let state = session.view();
        let stale = session.stale(&text);
        self.translate.tabs = session.tabs();
        let active = session.active;
        self.translate.strip.sync(session.submitted_text().map_or(0, |_| 1), &self.translate.tabs, active);

        // 译文区:只在有译文时放内容;Markdown 的译文放进预览和源码视图
        let done = match &state {
            PageState::Done(t) => Some((t.clone(), session.active_report().is_some())),
            _ => None,
        };
        if done != self.translate.output_text {
            match &done {
                Some((value, true)) => {
                    let shown = online::markdown::display_source(value);
                    self.translate.preview.update(cx, |s, cx| s.set_text(&shown, cx));
                    let v = value.clone();
                    self.translate.source.update(cx, |s, cx| s.set_value(v, window, cx));
                    let spans = online::markdown::highlight_spans(value);
                    self.translate.source_highlights = crate::md_style::counts(&spans);
                    self.translate.source_spans = spans;
                    self.translate.source_colors = None;
                }
                Some((value, false)) => {
                    let v = value.clone();
                    self.translate.output.update(cx, |s, cx| s.set_value(v, window, cx));
                }
                None => self.translate.output.update(cx, |s, cx| s.set_value("", window, cx)),
            }
            if self.translate.lookup.as_ref().is_some_and(|b| b.from == TextBox::Result) {
                self.translate.lookup = None;
            }
            self.translate.output_text = done;
        }
        // 着色的颜色跟主题走
        self.sync_input_marks(cx);
        if self.translate.source_colors != Some(look.md_paper) {
            self.translate.source_colors = Some(look.md_paper);
            let decos = crate::md_style::decorations(&self.translate.source_spans, &look.md_paper);
            self.translate.source_marks.set(decos, cx);
        }

        let pad = match look.theme.shape.paper_card {
            Some((inset, _)) => px(inset.max(6.)),
            None => px(12.),
        };
        let has_engine = !self.translate.session.engines.is_empty();

        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .px(pad)
            .pb(pad)
            .relative()
            .child(track(self.translate.layout.content.clone()))
            .child(self.render_lang_row(&text, cx))
            .child(self.render_translate_input(window, cx))
            .child(self.render_action_row(&text, cx))
            .when(has_engine, |el| el.child(self.render_translate_tabs(cx)))
            .child(self.render_translate_result(state, stale, cx))
            .children(self.render_lookup_button(cx))
    }

    fn render_translate_input(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let input = self.translate.input.clone();
        // 自动变高(技术要点 4.1):编辑器没有 auto_grow,按换行后的行数算,同多行输入框的 4 ~ 10 行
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
            // Ctrl+Enter 翻译:在输入框插入换行之前截下(X1)
            .capture_action(cx.listener(|this, a: &Enter, _, cx| {
                if a.secondary {
                    cx.stop_propagation();
                    this.translate_submit(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| {
                this.translate_selection_changed(TextBox::Input, Some(e.position), cx)
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                if e.keystroke.modifiers.shift {
                    this.translate_selection_changed(TextBox::Input, None, cx)
                }
            }))
            .child(
                Editor::new(&input)
                    // 与多行输入框相同:界面字体、行高 1.25rem、左边距 10(编辑器自己只留 6)
                    .font_family(look.font.clone())
                    .text_size(px(14.))
                    .line_height(rems(1.25))
                    .pl(px(EDITOR_EXTRA_LEFT))
                    .h(height)
                    .when(focused, |e| e.border_color(look.accent))
                    .context_menu(edit_menu(input.clone(), true)),
            )
            .child(track(self.translate.layout.input.clone()))
    }

    fn render_lang_select(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement {
        let current = match side {
            Side::Source => self.translate.session.source,
            Side::Target => self.translate.session.target,
        };
        let id = match side {
            Side::Source => "lang-source",
            Side::Target => "lang-target",
        };
        let this = cx.entity().downgrade();
        Button::new(id).ghost().small().label(current.label()).dropdown_caret(true).dropdown_menu(
            move |mut menu, _, _| {
                for lang in Lang::ALL {
                    let this = this.clone();
                    menu = menu.item(crate::theme_ui::menu_item(lang.label(), lang == current).on_click(
                        move |_, _, cx| {
                            let _ = this.update(cx, |m, cx| m.translate_set_lang(side, lang, cx));
                        },
                    ));
                }
                menu
            },
        )
    }

    /// 语言行:原文、译文的语言选择和方向提示(设计文档 4.2.2)
    fn render_lang_row(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.translate.session;
        h_flex()
            .relative()
            .h(px(36.))
            .flex_shrink_0()
            .gap_1()
            .items_center()
            .child(div().text_xs().text_color(look.shell_muted).child("原文"))
            .child(self.render_lang_select(Side::Source, cx))
            .child(div().text_xs().text_color(look.shell_muted).child("→ 译文"))
            .child(self.render_lang_select(Side::Target, cx))
            .child(
                div()
                    .pl_4()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_xs()
                    .text_color(look.shell_muted)
                    .child(direction_hint(s.source, s.target, self.translate.md.basis(text))),
            )
            .when(self.translate.md.markdown && !text.trim().is_empty(), |el| {
                el.child(div().flex_1()).child(
                    div()
                        .id("markdown-badge")
                        .ml_2()
                        .px_1p5()
                        .flex_shrink_0()
                        .rounded(look.radius)
                        .border_1()
                        .border_color(look.shell_line)
                        .text_xs()
                        .text_color(look.shell_muted)
                        .child("Markdown")
                        .tooltip(|window, cx| Tooltip::new("按 Markdown 翻译:代码和网址保持原样,译文保留格式").build(window, cx)),
                )
            })
            .child(track(self.translate.layout.lang_row.clone()))
    }

    /// 操作行:正中大的"翻译"按钮(停在上面马上提示 Ctrl+Enter);左端超长提示,右端字数和"清空"。
    /// 左右两块等宽,按钮才在整行正中,和下面居中的引擎标签对齐
    fn render_action_row(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.translate.session;
        let b = s.button(text);
        // 朗读出错时在左端说明,没有出错时是超长提示
        let note = self.translate.speaking.error().map_or(SharedString::from(b.note), |e| e.to_string().into());
        let speak = self.translate.speakable_source(text).is_some() || self.translate.speaking.part() == Some(Part::Source);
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
                div().relative().flex_shrink_0().child(track(self.translate.layout.submit.clone())).child(
                    Button::new("translate-submit")
                        .primary()
                        .h(px(36.))
                        .min_w(px(120.))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .label(if b.loading { "翻译中" } else { "翻译" })
                        .loading(b.loading)
                        .disabled(!b.enabled && !b.loading)
                        .tooltip("Ctrl+Enter")
                        .tooltip_show_delay(std::time::Duration::ZERO)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.translate.input.update(cx, |s, cx| s.focus(window, cx));
                            this.translate_submit(cx);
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
                    .child(div().text_xs().text_color(look.shell_muted).whitespace_nowrap().child(b.count))
                    .when(speak, |el| el.child(self.speak_button(Part::Source, cx)))
                    .child(
                        div().relative().flex_shrink_0().child(track(self.translate.layout.clear.clone())).child(
                            Button::new("translate-clear")
                                .ghost()
                                .small()
                                .label("清空")
                                .disabled(!s.can_clear(text))
                                .on_click(cx.listener(|this, _, window, cx| this.translate_clear(window, cx))),
                        ),
                    ),
            )
    }

    fn render_translate_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let can_copy = self.translate.session.active_text().is_some();
        let label = if self.translate.copied_now() { "已复制" } else { "复制译文" };
        let markdown = can_copy && self.translate.session.active_report().is_some();
        let copy = Button::new("translate-copy")
            .ghost()
            .small()
            .label(label)
            .disabled(!can_copy)
            .when(markdown, |b| b.tooltip("复制 Markdown 源码"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.translate_copy(cx);
            }));
        // "预览 | 源码":只在选中的引擎有 Markdown 译文时出现(技术要点 5)
        let current = self.translate.result_view;
        let seg = |id: &'static str, text: &'static str, view: ResultView| {
            let on = view == current;
            Button::new(id)
                .ghost()
                .small()
                .label(text)
                .when(on, |b| b.bg(look.accent_soft).text_color(look.accent).font_weight(FontWeight::MEDIUM))
                .on_click(cx.listener(move |this, _, _, cx| this.translate_set_view(view, cx)))
        };
        let trailing = h_flex()
            .gap_2()
            .items_center()
            .when(markdown, |el| {
                el.child(
                    h_flex()
                        .child(seg("translate-view-rendered", "预览", ResultView::Rendered))
                        .child(seg("translate-view-source", "源码", ResultView::Source)),
                )
            })
            .when(self.translate.speakable_result().is_some(), |el| el.child(self.speak_button(Part::Result, cx)))
            .when_some(self.translate_star_state(), |el, SentenceStar { on, enabled }| {
                el.child(
                    Button::new("translate-star")
                        .ghost()
                        .small()
                        .icon(Icon::new(if on { Lucide::StarFill } else { Lucide::Star }))
                        .when(enabled, |b| b.text_color(look.accent))
                        .disabled(!enabled)
                        .tooltip(sentence_star_tip(on))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.translate_star(!on, cx);
                        })),
                )
                .child(
                    Button::new("translate-analyze")
                        .ghost()
                        .small()
                        .label("分析")
                        .tooltip("到分析页分析这句话")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let _ = this.translate_analyze(window, cx);
                        })),
                )
            })
            .child(copy)
            .into_any_element();
        crate::tab_strip::render_centered(
            &self.translate.strip,
            &self.translate.tabs,
            self.translate.session.active,
            &self.look,
            crate::tab_strip::Size::Main,
            Some(trailing),
            cx,
        )
    }

    fn render_translate_result(&self, state: PageState, stale: Option<Stale>, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let center = |el: Div| el.flex_1().flex().flex_col().items_center().justify_center().gap_2();
        let stale_line = stale.map(|s| {
            let t = match s {
                Stale::Text => "原文已修改,按 Ctrl+Enter 重新翻译",
                Stale::Lang => "语言已修改,按 Ctrl+Enter 重新翻译",
            };
            div().px_3().pt_2().text_xs().text_color(look.paper_muted).child(t)
        });
        // Markdown 的说明行:拆开翻译、保留原文的段数(技术要点 6)
        let notes = match (&state, self.translate.session.active_report()) {
            (PageState::Done(_), Some(r)) => md_notes(&r),
            _ => Vec::new(),
        };
        let note_lines = notes.into_iter().map(|t| div().px_3().pt_2().text_xs().text_color(look.paper_muted).child(t));
        let body: AnyElement = match state {
            PageState::Idle => center(div())
                .text_sm()
                .text_color(look.paper_muted)
                .child("输入或粘贴文字,按 Ctrl+Enter 翻译")
                .into_any_element(),
            PageState::NoEngine => center(div())
                .text_sm()
                .text_color(look.paper_text)
                .child("还没有可用的翻译引擎")
                .child(div().text_xs().text_color(look.paper_muted).child("填写任意一个翻译引擎的密钥后,就能翻译整句。"))
                .child(
                    Button::new("translate-settings-empty")
                        .primary()
                        .small()
                        .label("去设置")
                        .on_click(cx.listener(|this, _, window, cx| this.translate_open_settings(window, cx))),
                )
                .into_any_element(),
            PageState::Loading => center(div())
                .text_sm()
                .text_color(look.paper_muted)
                .child(loading_text(self.translate.session.active_progress()))
                .into_any_element(),
            PageState::Done(_) => div()
                .flex_1()
                .min_h_0()
                .p_2()
                .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| {
                    this.translate_selection_changed(TextBox::Result, Some(e.position), cx)
                }))
                .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                    if e.keystroke.modifiers.shift {
                        this.translate_selection_changed(TextBox::Result, None, cx)
                    }
                }))
                .child(self.render_result_widget())
                .into_any_element(),
            PageState::Failed { message, button } => {
                let btn = match button {
                    NoticeButton::Settings => Some(
                        Button::new("translate-settings")
                            .small()
                            .label("去设置")
                            .on_click(cx.listener(|this, _, window, cx| this.translate_open_settings(window, cx))),
                    ),
                    NoticeButton::Retry => Some(
                        Button::new("translate-retry")
                            .small()
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.translate_retry(cx))),
                    ),
                    NoticeButton::None => None,
                };
                center(div())
                    .px_4()
                    .text_sm()
                    .text_color(look.paper_text)
                    .child(div().text_center().child(message))
                    .children(btn)
                    .into_any_element()
            }
        };
        let card = v_flex()
            .flex_1()
            .min_h_0()
            .relative()
            .bg(look.paper_bg)
            .text_color(look.paper_text)
            .child(track(self.translate.layout.result.clone()))
            .children(stale_line)
            .children(note_lines)
            .child(body)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.translate.lookup.take().is_some() {
                    cx.notify();
                }
            }));
        match look.theme.shape.paper_card {
            Some((_, border)) => card.border(px(border)).border_color(look.paper_line).rounded(look.radius),
            None => card.border_t(look.line).border_color(look.shell_line),
        }
    }

    /// 有译文时的控件:纯文字是只读多行框;Markdown 是预览或源码(技术要点 5)
    fn render_result_widget(&self) -> AnyElement {
        let look = &self.look;
        match self.result_widget() {
            ResultWidget::Textarea => Textarea::new(&self.translate.output)
                .appearance(false)
                .h_full()
                .text_size(px(15.))
                .text_color(look.paper_text)
                .into_any_element(),
            ResultWidget::Editor => Editor::new(&self.translate.source)
                .readonly(true)
                .appearance(false)
                .font_family(look.font.clone())
                .text_size(px(15.))
                .line_height(rems(1.25))
                .pl(px(EDITOR_EXTRA_LEFT))
                .h_full()
                .text_color(look.paper_text)
                .context_menu(edit_menu(self.translate.source.clone(), false))
                .into_any_element(),
            ResultWidget::TextView => div()
                .size_full()
                .pl_3()
                .py_2()
                .text_size(px(15.))
                .line_height(relative(1.6))
                .text_color(look.paper_text)
                .child(
                    TextView::new(&self.translate.preview)
                        .selectable(true)
                        .scrollable(true)
                        // 滚动条画在文字上面(贴着右边):右边留出它的宽度,文字才不被盖住
                        .pr(px(PREVIEW_SCROLLBAR_GAP))
                        .style(crate::md_style::text_view_style(look))
                        .image_source(|_| gpui_kit::ImageSource::Image(blank_image()))
                        .on_link_click(|url, _, _, cx| {
                            if crate::debug::log::external_link(url, "main") {
                                cx.open_url(url);
                            }
                        })
                        .link_tooltip(|url, window, cx| Tooltip::new(url.clone()).build(window, cx)),
                )
                .into_any_element(),
        }
    }

    fn render_lookup_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let b = self.translate.lookup.as_ref()?;
        Some(deferred(
            anchored().position(point(px(b.x), px(b.y))).child(
                Button::new("translate-lookup")
                    .small()
                    .label("查询")
                    .w(px(LOOKUP_W))
                    .h(px(LOOKUP_H))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.translate_lookup(cx);
                    })),
            ),
        ))
    }

    /// 调试状态的 `translate.markdown`(第 13 阶段技术要点 7.2)
    fn translate_md_state(&self) -> Value {
        let t = &self.translate;
        let s = &t.session;
        let md = &t.md;
        let report = s.active_report();
        let widget = self.result_widget();
        json!({
            "input": md.markdown,
            "evidence": {"strong": md.evidence.strong, "weak": md.evidence.weak},
            "highlights": crate::md_style::counts(&md.spans),
            "pending": md.pending,
            "input_font": self.look.font.to_string(),
            "submitted": s.submitted_markdown(),
            "segments": report.map(|r| r.segments),
            "progress": s.active_progress().map(|(done, total)| json!({"done": done, "total": total})),
            "last": report.map(|r| json!({"requests": r.requests, "batches": r.batches, "split": r.split, "kept": r.kept})),
            "view": (widget != ResultWidget::Textarea).then(|| t.result_view.slug()),
            "result_widget": widget.slug(),
            "result_highlights": if widget == ResultWidget::Editor { json!(t.source_highlights) } else { json!({}) },
            "prose_detect": md.prose.as_ref().map(|p| {
                let sc = online::translate::score(p.trim());
                json!({"zh": sc.zh, "en": sc.en})
            }),
        })
    }

    /// 调试状态的 `translate`(要点 5)
    pub(crate) fn translate_state(&self, window: &Window, cx: &App) -> Value {
        let t = &self.translate;
        let s = &t.session;
        let text = t.text(cx);
        let state = s.view();
        let btn = s.button(&text);
        let score = online::translate::score(text.trim());
        let (result, message, button) = match &state {
            PageState::Done(r) => (Some(r.clone()), None, None),
            PageState::Failed { message, button } => (
                None,
                Some(message.clone()),
                match button {
                    NoticeButton::Settings => Some("settings"),
                    NoticeButton::Retry => Some("retry"),
                    NoticeButton::None => None,
                },
            ),
            _ => (None, None, None),
        };
        let basis = t.md.basis(&text).trim().to_string();
        let dir = (!text.trim().is_empty() || s.source != Lang::Auto)
            .then(|| crate::translate_session::direction(s.source, s.target, &basis));
        let lang = |t: online::translate::Target| crate::translate_session::lang_name(t);
        let input = t.input.read(cx);
        let sel = input.selected_range();
        let to_chars = |b: usize| text.get(..b).map_or(0, |p| p.chars().count());
        let mut speaking = t.speaking.debug_state();
        speaking["can"] = json!({"source": t.speakable_source(&text).is_some(), "result": t.speakable_result().is_some()});
        let mut out = json!({
            "text": text,
            "chars": char_count(&text),
            "over_limit": over_limit(&text),
            "source": s.source.slug(),
            "target": s.target.slug(),
            "direction": {
                "from": dir.map(|_| {
                    let src = s.source;
                    match src {
                        Lang::Auto => lang(online::translate::detect(&basis)),
                        Lang::En => "英文",
                        Lang::Zh => "中文",
                    }
                }),
                "to": dir.map(|d| lang(d.target)),
                "sends_source": dir.map(|d| d.source.is_some()),
            },
            "hint": direction_hint(s.source, s.target, t.md.basis(&text)),
            "submitted": s.submitted_text(),
            "stale": s.stale(&text).map(|x| match x { Stale::Text => "text", Stale::Lang => "lang" }),
            "tabs": s.tabs().iter().map(|t| json!({"key": t.key, "title": t.title, "loading": t.loading})).collect::<Vec<_>>(),
            "active_tab": s.active,
            "state": state.slug(),
            "result": result,
            "message": message,
            "button": button,
            "results": s.result_kinds().into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "requests": s.requests,
            "timing": {"switch_ms": t.timing.switch_ms.get(), "type_ms": t.timing.type_ms.get()},
            "can_translate": s.can_translate(&text),
            "can_clear": s.can_clear(&text),
            "can_copy": s.active_text().is_some(),
            "button_loading": btn.loading,
            "button_enabled": btn.enabled,
            "button_note": btn.note,
            "count_text": btn.count,
            "detect": {"zh": score.zh, "en": score.en},
            "content_bounds": bounds_json(&t.layout.content),
            "lang_row_bounds": bounds_json(&t.layout.lang_row),
            "input_bounds": bounds_json(&t.layout.input),
            "submit_bounds": bounds_json(&t.layout.submit),
            "clear_bounds": bounds_json(&t.layout.clear),
            "focused": input.focus_handle(cx).is_focused(window),
            "selection": {"start": to_chars(sel.start), "end": to_chars(sel.end)},
            "copied": t.copied,
            "lookup_button": t.lookup.as_ref().map(|b| json!({"x": b.x, "y": b.y, "word": b.word, "box": b.from.slug()})),
            "strip": t.strip.debug_state(&t.tabs),
            "markdown": self.translate_md_state(),
        });
        // 单独加:json! 里的项太多会超过宏的递归上限
        out["speaking"] = speaking;
        out["star"] = json!(self.translate_star_state().map(|s| json!({"on": s.on, "enabled": s.enabled})));
        out
    }
}
