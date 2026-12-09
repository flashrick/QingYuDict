//! 把主题数据应用到 gpui 组件库,并给自绘界面提供颜色。
//!
//! 界面代码里不写死任何颜色、字体、圆角(设计文档 2.4),一律从这里取。

use std::collections::HashSet;
use std::sync::OnceLock;

use gpui_kit::component::Theme as KitTheme;
use gpui_kit::*;
use render::Theme;
use render::theme::Rgb;

pub fn hsla(c: Rgb) -> Hsla {
    rgb(c.0).into()
}

pub fn hsla_a(c: Rgb, alpha: f32) -> Hsla {
    let mut h = hsla(c);
    h.a = alpha;
    h
}

/// 自绘部分用到的颜色和尺寸,由主题算出。
#[derive(Clone)]
pub struct Look {
    pub theme: Theme,
    pub shell_bg: Hsla,
    pub shell_text: Hsla,
    pub shell_muted: Hsla,
    pub shell_line: Hsla,
    pub paper_bg: Hsla,
    pub paper_text: Hsla,
    pub paper_muted: Hsla,
    pub paper_line: Hsla,
    pub accent: Hsla,
    pub accent_on: Hsla,
    pub accent_soft: Hsla,
    pub hover: Hsla,
    pub radius: Pixels,
    pub line: Pixels,
    pub font: SharedString,
    /// Markdown 着色:输入框(界面底色上)和译文区的源码视图(词条区底色上),第 13 阶段技术要点 4.3
    pub md: MdColors,
    pub md_paper: MdColors,
}

/// Markdown 着色的颜色:全部由现有配色算出,不新增配色变量
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MdColors {
    pub heading: Hsla,
    pub marker: Hsla,
    pub link: Hsla,
    pub quote: Hsla,
    pub code: Hsla,
    pub code_bg: Hsla,
}

impl MdColors {
    fn new(bg: Rgb, text: Rgb, muted: Rgb, accent: Rgb) -> Self {
        let min = render::theme::MUTED_MIN_CONTRAST;
        let readable = |c: Rgb| hsla(c.readable_on(bg, text, min));
        MdColors {
            heading: readable(accent),
            marker: readable(muted),
            link: readable(accent),
            quote: readable(muted),
            code: readable(text.mix(accent, 0.35)),
            code_bg: hsla_a(text, 0.06),
        }
    }
}

impl Look {
    pub fn new(theme: &Theme) -> Self {
        let p = &theme.palette;
        let s = &theme.shape;
        Self {
            theme: theme.clone(),
            shell_bg: hsla(p.shell_bg),
            shell_text: hsla(p.shell_text),
            shell_muted: hsla(p.shell_muted.readable_on(p.shell_bg, p.shell_text, render::theme::MUTED_MIN_CONTRAST)),
            shell_line: hsla(p.shell_line),
            paper_bg: hsla(p.paper_bg),
            paper_text: hsla(p.paper_text),
            paper_muted: hsla(p.paper_muted.readable_on(p.paper_bg, p.paper_text, render::theme::MUTED_MIN_CONTRAST)),
            paper_line: hsla(p.paper_line),
            accent: hsla(p.accent),
            accent_on: hsla(p.accent_on),
            accent_soft: hsla_a(p.accent, 0.13),
            hover: hsla_a(p.shell_text, 0.06),
            radius: px(s.control_radius),
            line: px(s.line_width),
            font: ui_font(theme).into(),
            md: MdColors::new(p.shell_bg, p.shell_text, p.shell_muted, p.accent),
            md_paper: MdColors::new(p.paper_bg, p.paper_text, p.paper_muted, p.accent_paper()),
        }
    }
}

/// 打包的字体里注册成功的字体族(第 8 阶段 D5)
static BUNDLED: OnceLock<Vec<String>> = OnceLock::new();
/// 本机已有的字体族(含注册的),启动时取一次
static AVAILABLE: OnceLock<HashSet<String>> = OnceLock::new();

/// 启动时调用一次(创建窗口之前):从内存注册打包的字体,记下本机有哪些字体。
pub fn register_fonts(cx: &mut App) {
    let data: Vec<std::borrow::Cow<'static, [u8]>> = render::fonts::ALL.iter().map(|f| f.data.into()).collect();
    let bundled = match cx.text_system().add_fonts(data) {
        Ok(()) => render::fonts::families().into_iter().map(str::to_string).collect(),
        Err(e) => {
            eprintln!("注册打包的字体失败: {e}");
            Vec::new()
        }
    };
    let available = cx.text_system().all_font_names().into_iter().map(|n| n.to_lowercase()).collect();
    let _ = BUNDLED.set(bundled);
    let _ = AVAILABLE.set(available);
}

/// 注册成功的打包字体族(状态里的 `fonts.bundled`)
pub fn bundled_fonts() -> Vec<String> {
    BUNDLED.get().cloned().unwrap_or_default()
}

/// 界面字体:主题字体列表里第一个已注册或本机有的;都没有时用 Segoe UI。
pub fn ui_font(theme: &Theme) -> String {
    let available = AVAILABLE.get();
    theme
        .shape
        .ui_font
        .split(',')
        .map(str::trim)
        .find(|f| !f.is_empty() && available.is_some_and(|a| a.contains(&f.to_lowercase())))
        .unwrap_or("Segoe UI")
        .to_string()
}

/// 设置页里的分隔线。可爱风是虚线(设计 3.4;第 8 阶段 X2:gpui 能画虚线边框)。
pub fn rule(look: &Look) -> Div {
    let d = div().border_t(look.line).border_color(look.paper_line);
    if look.theme.shape.line_dashed { d.border_dashed() } else { d }
}

/// 下拉菜单的一项。组件库的菜单项用普通文字色(`foreground`),但浮层底色是反色的(见 `apply` 里的
/// `popover`,为了鼠标停留的提示看得清):照常用会是深底深字,什么都看不见。这里自己画文字和勾,
/// 用浮层的文字色。
pub fn menu_item(label: impl Into<SharedString>, checked: bool) -> gpui_kit::component::menu::PopupMenuItem {
    let label: SharedString = label.into();
    gpui_kit::component::menu::PopupMenuItem::element(move |_, cx| {
        let fg = KitTheme::global(cx).popover_foreground;
        h_flex_row()
            .gap_2()
            .text_color(fg)
            .child(div().w(px(12.)).flex_shrink_0().child(if checked { "✓" } else { "" }))
            .child(label.clone())
    })
}

fn h_flex_row() -> Div {
    div().flex().flex_row().items_center()
}

/// 把主题应用到组件库的全局主题上。
pub fn apply(theme: &Theme, cx: &mut App) {
    let look = Look::new(theme);
    // 必须走 `Theme::update`:组件库把颜色存了两份(colors 和 tokens),
    // 直接改全局主题只会改到其中一份,按钮、开关等仍用旧颜色。
    let look_for_edit = look.clone();
    let theme = theme.clone();
    KitTheme::update(cx, move |t| edit(t, &theme, &look_for_edit));
}

fn edit(t: &mut KitTheme, theme: &Theme, look: &Look) {
    let p = &theme.palette;
    t.font_family = look.font.clone();
    t.font_size = px(14.);
    t.radius = look.radius;
    t.radius_lg = px(theme.shape.window_radius);
    t.shadow = false;
    // 滚动条一直显示(R-05:原来只在滚动时出现、停下就淡出,看起来像没有)
    t.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always;
    // 翻译页的输入框是编辑器状态(第 13 阶段 D3):底色跟普通输入框一样,不用代码高亮主题的编辑器底色
    let mut h = (*t.highlight_theme).clone();
    h.style.editor_background = None;
    t.highlight_theme = std::sync::Arc::new(h);

    let c = &mut t.colors;
    c.background = look.shell_bg;
    c.foreground = look.shell_text;
    c.muted = look.hover;
    c.muted_foreground = look.shell_muted;
    c.border = look.shell_line;
    c.input = look.shell_line;
    c.ring = look.accent;
    c.caret = look.accent;
    c.selection = hsla_a(p.accent, 0.25);
    c.primary = look.accent;
    c.primary_hover = look.accent;
    c.primary_active = look.accent;
    c.primary_foreground = look.accent_on;
    c.button_primary = look.accent;
    c.button_primary_hover = hsla_a(p.accent, 0.9);
    c.button_primary_active = hsla_a(p.accent, 0.8);
    c.button_primary_foreground = look.accent_on;
    c.progress_bar = look.accent;
    c.switch = hsla_a(p.paper_text, 0.22);
    c.accent = look.hover;
    c.accent_foreground = look.shell_text;
    c.secondary = look.shell_bg;
    c.secondary_hover = look.hover;
    c.secondary_active = hsla_a(p.shell_text, 0.1);
    c.secondary_foreground = look.shell_text;
    c.title_bar = look.shell_bg;
    c.title_bar_border = if theme.shape.titlebar_rule > 0. { look.shell_line } else { look.shell_bg };
    c.sidebar = look.shell_bg;
    c.sidebar_foreground = look.shell_text;
    c.sidebar_border = look.shell_line;
    c.list = look.shell_bg;
    c.list_hover = look.hover;
    c.list_active = look.accent_soft;
    c.list_active_border = look.accent;
    // 浮层颜色在程序里只用于鼠标停留的提示(没有用组件库的菜单、下拉框;输入框的右键菜单是系统菜单)。
    // 用和界面相反的颜色:浅色主题里是深底浅字,深色主题里是浅底深字(2026-11-19 复测:和主题同色看不出来)
    c.popover = look.shell_text;
    c.popover_foreground = look.shell_bg;
    c.scrollbar = look.shell_bg;
    c.scrollbar_thumb = hsla_a(p.shell_text, 0.2);
    c.scrollbar_thumb_hover = hsla_a(p.shell_text, 0.35);
    c.window_border = look.shell_line;
    c.tab_bar = look.shell_bg;
    c.tab = look.shell_bg;
    c.tab_active = look.accent_soft;
    c.tab_active_foreground = look.accent;
    c.tab_foreground = look.shell_muted;
    c.link = hsla(p.accent_paper());
}
