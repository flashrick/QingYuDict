//! 主题数据:一套主题 = 风格(形状)+ 配色。
//!
//! 同一份数据有两个去处:界面层据此生成 gpui 组件库的主题;
//! [`Theme::css`] 生成网页用的样式变量(`/theme.css`)。
//! 20 套预设的颜色照抄自 `docs/ui-drafts/screens.html` 的 `THEMES`、`NAMES`,
//! 形状照抄自设计文档 3.4 节。
//! 主题的文件形式(可在运行时读入、修改)见 `theme_file.rs`。

use std::borrow::Cow;

/// 24 位颜色,`0xRRGGBB`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Rgb {
    pub fn css(self) -> String {
        format!("#{:06X}", self.0)
    }
    pub fn r(self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn g(self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn b(self) -> u8 {
        self.0 as u8
    }

    /// 相对亮度(WCAG 2 的定义)
    pub fn luminance(self) -> f32 {
        let ch = |v: u8| {
            let c = v as f32 / 255.0;
            if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(self.r()) + 0.7152 * ch(self.g()) + 0.0722 * ch(self.b())
    }

    /// 与另一个颜色的对比度(1 ~ 21)
    pub fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// 按比例 `t`(0 ~ 1)向 `to` 混合
    pub fn mix(self, to: Rgb, t: f32) -> Rgb {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u32;
        Rgb(m(self.r(), to.r()) << 16 | m(self.g(), to.g()) << 8 | m(self.b(), to.b()))
    }

    /// 弱化的文字色:在 `bg` 上的对比度不足 `min` 时,逐步向正文色 `text` 靠拢,直到够清楚。
    pub fn readable_on(self, bg: Rgb, text: Rgb, min: f32) -> Rgb {
        (0..=20).map(|i| self.mix(text, i as f32 / 20.0)).find(|c| c.contrast(bg) >= min).unwrap_or(text)
    }
}

/// 界面上弱化文字(说明、次要信息)的最低对比度。用 WCAG AAA 的 7:1:
/// 2026-11-19 实测 04(原来约 5.6:1)、17(约 2.6:1)的说明文字都嫌看不清。
pub const MUTED_MIN_CONTRAST: f32 = 7.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleId {
    /// 瑞士排版
    Swiss,
    /// 日式留白
    Japanese,
    /// Linear 风
    Linear,
    /// 德式功能主义
    German,
    /// 可爱风
    Cute,
}

/// 选中项的画法
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    /// 强调色整块填充
    Fill,
    /// 行首一个小圆点
    Dot,
    /// 强调色浅底胶囊
    SoftPill,
    /// 加粗,行尾一个信号圆点
    BoldTrailingDot,
    /// 强调色实心胶囊,白色粗体字
    SolidPill,
}

/// 词典标签的画法
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabStyle {
    BoldText,
    Underline,
    SoftPill,
    Segmented,
    Pills,
}

/// 例句块的画法
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExampleStyle {
    LeftRule,
    ThinLeftRule,
    TintedLeftRule,
    AccentBlock,
}

/// 标题栏装饰
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decoration {
    None,
    SignalDot,
    Flower,
}

/// 风格:形状、字体与组件变体。
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub id: StyleId,
    pub name: &'static str,
    pub ui_font: Cow<'static, str>,
    pub head_font: Cow<'static, str>,
    pub body_weight: u16,
    pub head_weight: u16,
    /// 主窗口词头字号;取词框为 0.72 倍
    pub head_size: f32,
    pub control_radius: f32,
    pub window_radius: f32,
    pub button_radius: f32,
    pub line_width: f32,
    pub line_dashed: bool,
    /// 标题栏与侧栏之间的分隔线宽度,0 为无
    pub titlebar_rule: f32,
    pub selection: Selection,
    pub tabs: TabStyle,
    /// 词条区内嵌卡片:(四周留白, 描边宽度);`None` 为与外壳齐平
    pub paper_card: Option<(f32, f32)>,
    pub example: ExampleStyle,
    pub decoration: Decoration,
}

/// 配色:外壳和词条区两组颜色,加一个强调色。
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub name: Cow<'static, str>,
    pub shell_bg: Rgb,
    pub shell_text: Rgb,
    pub shell_muted: Rgb,
    pub shell_line: Rgb,
    pub paper_bg: Rgb,
    pub paper_text: Rgb,
    pub paper_muted: Rgb,
    pub paper_line: Rgb,
    pub accent: Rgb,
    pub accent_on: Rgb,
    /// 词条区内使用的强调色;省略时等于 `accent`
    pub accent_paper: Option<Rgb>,
}

impl Palette {
    pub fn accent_paper(&self) -> Rgb {
        self.accent_paper.unwrap_or(self.accent)
    }
    /// 词条区是否为深色(用于决定 WebView 的配色方案)
    pub fn paper_is_dark(&self) -> bool {
        let c = self.paper_bg;
        (c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114) / 1000 < 128
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// 预设编号(1..=20);自定义的主题为 0
    pub number: u8,
    /// 由哪一套预设改来(1..=20);预设本身等于 `number`,纯自定义为 0
    pub base: u8,
    pub shape: Shape,
    pub palette: Palette,
}

pub const DEFAULT_PRESET: u8 = 9;
pub const PRESET_COUNT: u8 = 20;

impl Default for Theme {
    fn default() -> Self {
        Theme::preset(DEFAULT_PRESET).unwrap()
    }
}

impl Theme {
    /// 第 `n` 套预设主题(1..=20)。
    pub fn preset(n: u8) -> Option<Theme> {
        let (style, palette) = PRESETS.get((n as usize).checked_sub(1)?)?;
        Some(Theme { number: n, base: n, shape: shape(*style), palette: palette.clone() })
    }

    /// 是不是深色主题(按词条区底色判断,自定义主题同样适用)。
    /// 深色主题下,开了"深色主题下反色"的词典会被反色(第 5 阶段 G-02)。
    pub fn is_dark(&self) -> bool {
        self.palette.paper_is_dark()
    }

    /// 界面上显示的名字,如 "09 晴空蓝"。
    pub fn display_name(&self) -> String {
        if self.number == 0 {
            self.palette.name.to_string()
        } else {
            format!("{:02} {}", self.number, self.palette.name)
        }
    }

    /// 生成网页用的样式变量。
    pub fn css(&self) -> String {
        let p = &self.palette;
        let s = &self.shape;
        let card = s.paper_card.map_or("0".to_string(), |(inset, _)| format!("{inset}px"));
        let card_border = s.paper_card.map_or("0".to_string(), |(_, w)| format!("{w}px"));
        let (example_rule, example_bg, example_radius) = example_vars(s.example);
        format!(
            "{}:root {{\n\
             --shell-bg: {};\n  --shell-text: {};\n  --shell-muted: {};\n  --shell-line: {};\n\
             --paper-bg: {};\n  --paper-text: {};\n  --paper-muted: {};\n  --paper-line: {};\n\
             --accent: {};\n  --accent-on: {};\n  --accent-paper: {};\n\
             --font-ui: {}, \"Microsoft YaHei UI\", sans-serif;\n\
             --font-head: {}, \"Microsoft YaHei UI\", serif;\n\
             --weight-body: {};\n  --weight-head: {};\n  --size-head: {}px;\n\
             --radius: {}px;\n  --radius-button: {}px;\n\
             --line-width: {}px;\n  --line-style: {};\n\
             --card-inset: {card};\n  --card-border: {card_border};\n\
             --example-rule: {example_rule};\n  --example-bg: {example_bg};\n  --example-radius: {example_radius};\n\
             color-scheme: {};\n}}\n",
            crate::fonts::font_face_css(),
            p.shell_bg.css(),
            p.shell_text.css(),
            p.shell_muted.css(),
            p.shell_line.css(),
            p.paper_bg.css(),
            p.paper_text.css(),
            p.paper_muted.css(),
            p.paper_line.css(),
            p.accent.css(),
            p.accent_on.css(),
            p.accent_paper().css(),
            quote_font(&s.ui_font),
            quote_font(&s.head_font),
            s.body_weight,
            s.head_weight,
            s.head_size,
            s.control_radius,
            s.button_radius,
            s.line_width,
            if s.line_dashed { "dashed" } else { "solid" },
            if p.paper_is_dark() { "dark" } else { "light" },
        )
    }
}

/// 例句块的三个变量(设计 3.4;第 8 阶段 D4):左边竖线的宽度、底色、圆角。
fn example_vars(style: ExampleStyle) -> (&'static str, &'static str, &'static str) {
    match style {
        ExampleStyle::LeftRule => ("var(--line-width)", "transparent", "0"),
        ExampleStyle::ThinLeftRule => ("1px", "transparent", "0"),
        ExampleStyle::TintedLeftRule => (
            "var(--line-width)",
            "color-mix(in srgb, var(--paper-text) 4%, transparent)",
            "0 var(--radius) var(--radius) 0",
        ),
        ExampleStyle::AccentBlock => {
            ("0px", "color-mix(in srgb, var(--accent-paper) 10%, transparent)", "var(--radius)")
        }
    }
}

/// 深色主题下本地词典的"纸"(设计 7;第 8 阶段 D1):词条页没有声明深色,WebView2 给框架画白底,
/// 四周留 12 像素、加控件圆角,像一张放在深色桌面上的纸。开了反色的词典(`inverted`,词典编号)不加。
/// `display: flow-root` 让最后一个框架的下边距留在段落里,外壳量高度时不漏掉。
pub fn paper_css(radius: f32, inverted: &[usize]) -> String {
    let not: String = inverted.iter().map(|d| format!(":not([data-dict=\"{d}\"])")).collect();
    format!(
        "section.qy-dict[data-local] {{ display: flow-root; }}\n\
         section.qy-dict[data-local]{not} iframe {{ margin: 12px; width: calc(100% - 24px); border-radius: {radius}px; }}\n"
    )
}

fn quote_font(list: &str) -> String {
    list.split(',').map(|f| format!("\"{}\"", f.trim())).collect::<Vec<_>>().join(", ")
}

pub fn shape(id: StyleId) -> Shape {
    match id {
        StyleId::Swiss => Shape {
            id,
            name: "瑞士排版",
            ui_font: Cow::Borrowed("Helvetica, Arial"),
            head_font: Cow::Borrowed("Helvetica, Arial"),
            body_weight: 400,
            head_weight: 800,
            head_size: 46.0,
            control_radius: 0.0,
            window_radius: 0.0,
            button_radius: 0.0,
            line_width: 2.0,
            line_dashed: false,
            titlebar_rule: 2.0,
            selection: Selection::Fill,
            tabs: TabStyle::BoldText,
            paper_card: None,
            example: ExampleStyle::LeftRule,
            decoration: Decoration::None,
        },
        StyleId::Japanese => Shape {
            id,
            name: "日式留白",
            ui_font: Cow::Borrowed("Yu Gothic UI"),
            head_font: Cow::Borrowed("Georgia"),
            body_weight: 300,
            head_weight: 400,
            head_size: 36.0,
            control_radius: 2.0,
            window_radius: 2.0,
            button_radius: 2.0,
            line_width: 1.0,
            line_dashed: false,
            titlebar_rule: 0.0,
            selection: Selection::Dot,
            tabs: TabStyle::Underline,
            paper_card: None,
            example: ExampleStyle::ThinLeftRule,
            decoration: Decoration::None,
        },
        StyleId::Linear => Shape {
            id,
            name: "Linear 风",
            ui_font: Cow::Borrowed("Inter, Segoe UI"),
            head_font: Cow::Borrowed("Inter, Segoe UI"),
            body_weight: 400,
            head_weight: 600,
            head_size: 28.0,
            control_radius: 6.0,
            window_radius: 10.0,
            button_radius: 6.0,
            line_width: 1.0,
            line_dashed: false,
            titlebar_rule: 0.0,
            selection: Selection::SoftPill,
            tabs: TabStyle::SoftPill,
            paper_card: Some((6.0, 1.0)),
            example: ExampleStyle::TintedLeftRule,
            decoration: Decoration::None,
        },
        StyleId::German => Shape {
            id,
            name: "德式功能主义",
            ui_font: Cow::Borrowed("Bahnschrift"),
            head_font: Cow::Borrowed("Bahnschrift"),
            body_weight: 400,
            head_weight: 500,
            head_size: 32.0,
            control_radius: 3.0,
            window_radius: 4.0,
            button_radius: 14.0,
            line_width: 1.0,
            line_dashed: false,
            titlebar_rule: 1.0,
            selection: Selection::BoldTrailingDot,
            tabs: TabStyle::Segmented,
            paper_card: None,
            example: ExampleStyle::LeftRule,
            decoration: Decoration::SignalDot,
        },
        StyleId::Cute => Shape {
            id,
            name: "可爱风",
            ui_font: Cow::Borrowed("Nunito, Segoe UI"),
            head_font: Cow::Borrowed("Nunito, Segoe UI"),
            body_weight: 500,
            head_weight: 800,
            head_size: 34.0,
            control_radius: 10.0,
            window_radius: 16.0,
            button_radius: 14.0,
            line_width: 2.0,
            line_dashed: true,
            titlebar_rule: 0.0,
            selection: Selection::SolidPill,
            tabs: TabStyle::Pills,
            paper_card: Some((8.0, 2.0)),
            example: ExampleStyle::AccentBlock,
            decoration: Decoration::Flower,
        },
    }
}

macro_rules! pal {
    ($name:expr, $sb:expr, $st:expr, $sm:expr, $sl:expr, $pb:expr, $pt:expr, $pm:expr, $pl:expr, $ac:expr, $oa:expr) => {
        pal!($name, $sb, $st, $sm, $sl, $pb, $pt, $pm, $pl, $ac, $oa, None)
    };
    ($name:expr, $sb:expr, $st:expr, $sm:expr, $sl:expr, $pb:expr, $pt:expr, $pm:expr, $pl:expr, $ac:expr, $oa:expr, $pa:expr) => {
        Palette {
            name: Cow::Borrowed($name),
            shell_bg: Rgb($sb),
            shell_text: Rgb($st),
            shell_muted: Rgb($sm),
            shell_line: Rgb($sl),
            paper_bg: Rgb($pb),
            paper_text: Rgb($pt),
            paper_muted: Rgb($pm),
            paper_line: Rgb($pl),
            accent: Rgb($ac),
            accent_on: Rgb($oa),
            accent_paper: $pa,
        }
    };
}

use StyleId::*;

static PRESETS: [(StyleId, Palette); 20] = [
    (Swiss, pal!("信号红", 0xFFFFFF, 0x111111, 0x767676, 0x111111, 0xFFFFFF, 0x111111, 0x767676, 0x111111, 0xE30613, 0xFFFFFF)),
    (Swiss, pal!("青花蓝", 0xF1EDE2, 0x1A1A1A, 0x7A756A, 0x1A1A1A, 0xF1EDE2, 0x1A1A1A, 0x7A756A, 0x1A1A1A, 0x0A3FE0, 0xFFFFFF)),
    (Swiss, pal!("宝石蓝", 0x1F3FD0, 0xFFFFFF, 0xB9C4F2, 0xFFFFFF, 0xFFFFFF, 0x111111, 0x6F7480, 0x111111, 0xFFD91A, 0x111111, Some(Rgb(0x1F3FD0)))),
    (Swiss, pal!("极夜黑", 0x111111, 0xF2F2F2, 0x8C8C8C, 0xF2F2F2, 0x111111, 0xF2F2F2, 0x8C8C8C, 0xF2F2F2, 0xFFD91A, 0x111111)),
    (Japanese, pal!("宣纸白", 0xF7F5F0, 0x3A3A38, 0xA09C94, 0xE4E0D8, 0xF7F5F0, 0x3A3A38, 0xA09C94, 0xE4E0D8, 0xB5483A, 0xFFFFFF)),
    (Japanese, pal!("雾霭蓝", 0xECEEEF, 0x2F3437, 0x9AA1A6, 0xDADEE0, 0xF8F9F9, 0x2F3437, 0x9AA1A6, 0xE4E7E8, 0x2F4B6E, 0xFFFFFF)),
    (Japanese, pal!("抹茶绿", 0xE3E8DA, 0x3B4036, 0x8E957F, 0xD2D8C6, 0xF6F7F1, 0x3B4036, 0x8E957F, 0xE3E6DA, 0x6B7F4F, 0xFFFFFF)),
    (Japanese, pal!("松烟墨", 0x2B2B2A, 0xDEDBD3, 0x8C8980, 0x3D3D3B, 0x323231, 0xDEDBD3, 0x8C8980, 0x454543, 0xC9A66B, 0x2B2B2A)),
    (Linear, pal!("晴空蓝", 0xF3F4F6, 0x1C1D21, 0x7B7F8A, 0xE0E2E7, 0xFFFFFF, 0x1C1D21, 0x7B7F8A, 0xE6E8EC, 0x3B6CF6, 0xFFFFFF)),
    (Linear, pal!("极光青", 0x151619, 0xE6E7EA, 0x858893, 0x2A2C32, 0x1C1D21, 0xE6E7EA, 0x858893, 0x2A2C32, 0x4FC4B5, 0x0E1513)),
    (Linear, pal!("沙丘橙", 0xEFEBE3, 0x26231F, 0x8A8378, 0xDDD7CB, 0xFBF9F5, 0x26231F, 0x8A8378, 0xE8E3D9, 0xD9622B, 0xFFFFFF)),
    (Linear, pal!("深潭青", 0x103A3A, 0xE4EFED, 0x86A9A5, 0x1F5352, 0xF6F9F8, 0x16302F, 0x6F8886, 0xDFE8E6, 0x5FD6C4, 0x0B2A29, Some(Rgb(0x0B7F75)))),
    (German, pal!("暖阳橙", 0xE9E6E0, 0x1F1F1D, 0x85827A, 0xD2CFC7, 0xF7F6F2, 0x1F1F1D, 0x85827A, 0xE0DDD5, 0xF05A1A, 0xFFFFFF)),
    (German, pal!("橄榄灰", 0xB8B7AC, 0x1E1E1A, 0x5E5D54, 0xA3A297, 0xEDECE4, 0x23231F, 0x7A796F, 0xD6D5CA, 0xF2C200, 0x1E1E1A, Some(Rgb(0x9A7400)))),
    (German, pal!("信号绿", 0x1E1E1C, 0xE8E6DF, 0x8B897F, 0x343431, 0xF2F0EA, 0x1F1F1D, 0x807D74, 0xDDDAD1, 0x3DBE6B, 0x0F1F15, Some(Rgb(0x1F8F49)))),
    (German, pal!("海雾灰", 0xD5DDE1, 0x1D2326, 0x6E7B82, 0xBFC9CE, 0xF5F7F8, 0x1D2326, 0x6E7B82, 0xDDE3E6, 0xD83A2E, 0xFFFFFF)),
    (Cute, pal!("樱花粉", 0xFCE6EB, 0x5A3E46, 0xB08D97, 0xF3CAD4, 0xFFFAFB, 0x5A3E46, 0xA88993, 0xF6DDE3, 0xEE6F93, 0xFFFFFF)),
    (Cute, pal!("蜜桃橘", 0xFBEADB, 0x5B4636, 0xB39A86, 0xF1D6BE, 0xFFFCF8, 0x5B4636, 0xA8927F, 0xF3E3D3, 0xEE7B45, 0xFFFFFF)),
    (Cute, pal!("薄荷绿", 0xDCF3EA, 0x2F4F45, 0x7FA597, 0xBFE4D5, 0xFAFFFC, 0x2F4F45, 0x7B9C90, 0xD9EFE6, 0x2BA583, 0xFFFFFF)),
    (Cute, pal!("香芋紫", 0xEBE4F8, 0x453A5E, 0x9B8FB8, 0xD6CAEE, 0xFCFAFF, 0x453A5E, 0x9287AD, 0xE6DEF5, 0x9273DD, 0xFFFFFF)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        let t = Theme::default();
        assert_eq!(t.display_name(), "09 晴空蓝");
        assert_eq!(t.shape.id, StyleId::Linear);
        assert!(Theme::preset(0).is_none());
        assert!(Theme::preset(21).is_none());
        for n in 1..=PRESET_COUNT {
            assert!(Theme::preset(n).is_some());
        }
        assert_eq!(Theme::preset(3).unwrap().palette.accent_paper(), Rgb(0x1F3FD0));
        assert!(Theme::preset(10).unwrap().palette.paper_is_dark());
        assert!(!t.palette.paper_is_dark());
    }

    /// A-14:20 套预设里深色的恰好是 04、08、10;词条区为纯黑的自定义主题也是深色。
    #[test]
    fn a14_dark_presets() {
        let dark: Vec<u8> = (1..=PRESET_COUNT).filter(|&n| Theme::preset(n).unwrap().is_dark()).collect();
        assert_eq!(dark, vec![4, 8, 10]);
        let base = Theme::default();
        let custom = Theme { number: 0, palette: Palette { paper_bg: Rgb(0x000000), ..base.palette.clone() }, ..base };
        assert!(custom.is_dark());
    }

    /// B-01:界面上的弱化文字,在 20 套预设里对比度都不低于 MUTED_MIN_CONTRAST
    #[test]
    fn b01_muted_readable() {
        for n in 1..=PRESET_COUNT {
            let p = Theme::preset(n).unwrap().palette;
            for (m, bg, text) in [(p.shell_muted, p.shell_bg, p.shell_text), (p.paper_muted, p.paper_bg, p.paper_text)] {
                let c = m.readable_on(bg, text, MUTED_MIN_CONTRAST);
                assert!(c.contrast(bg) >= MUTED_MIN_CONTRAST || c == text, "主题 {n}");
                assert_ne!(c, text, "主题 {n}:弱化色仍应和正文色有区别");
            }
        }
        assert!((Rgb(0xFFFFFF).contrast(Rgb(0x000000)) - 21.0).abs() < 0.01);
        assert_eq!(Rgb(0x767676).readable_on(Rgb(0xFFFFFF), Rgb(0x111111), 4.5), Rgb(0x767676));
    }

    #[test]
    fn css_vars() {
        let css = Theme::default().css();
        assert!(css.contains("--accent: #3B6CF6;"));
        assert!(css.contains("--font-ui: \"Inter\", \"Segoe UI\""));
        assert!(css.contains("color-scheme: light"));
        assert!(css.contains("--example-radius: 0 var(--radius) var(--radius) 0;"));
        assert!(css.starts_with("@font-face"));
    }

    #[test]
    fn example_vars_by_style() {
        let get = |n: u8| Theme::preset(n).unwrap().css();
        assert!(get(1).contains(
            "--example-rule: var(--line-width);\n  --example-bg: transparent;\n  --example-radius: 0;"
        ));
        assert!(get(5).contains("--example-rule: 1px;"));
        assert!(get(13).contains("--example-rule: var(--line-width);"));
        assert!(get(17).contains(
            "--example-rule: 0px;\n  --example-bg: color-mix(in srgb, var(--accent-paper) 10%, transparent);\n  --example-radius: var(--radius);"
        ));
    }

    #[test]
    fn paper_rules() {
        let css = paper_css(6.0, &[]);
        assert!(css.contains(
            "section.qy-dict[data-local] iframe { margin: 12px; width: calc(100% - 24px); border-radius: 6px; }"
        ));
        let css = paper_css(0.0, &[0, 3]);
        assert!(css.contains("section.qy-dict[data-local]:not([data-dict=\"0\"]):not([data-dict=\"3\"]) iframe"));
        assert!(css.contains("border-radius: 0px"));
    }
}
