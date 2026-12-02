//! 主题的文件形式:一份可以在运行时读入、修改、写回的数据(TOML 或 JSON)。
//!
//! 预设主题是程序内置的;用户(或通过 MCP 的代理)改过的主题存成
//! `%APPDATA%\QingYuDict\themes\current.toml`。风格和配色是两组独立的字段,可以自由组合。
//!
//! 读入时逐项校验:主题会被拼进 `/theme.css`,不能让任意文字混进去。

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::theme::{Decoration, ExampleStyle, Palette, Rgb, Selection, Shape, StyleId, TabStyle, Theme, shape};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFile {
    /// 显示名称
    pub name: String,
    /// 由哪一套预设改来(1..=20);纯自定义为 0
    #[serde(default)]
    pub base: u8,
    pub style: StyleId,
    pub colors: Colors,
    pub shape: ShapeFile,
}

/// 11 个颜色,`#RRGGBB`。含义见设计文档 3.2。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    pub shell_bg: String,
    pub shell_text: String,
    pub shell_muted: String,
    pub shell_line: String,
    pub paper_bg: String,
    pub paper_text: String,
    pub paper_muted: String,
    pub paper_line: String,
    pub accent: String,
    pub accent_on: String,
    /// 词条区内使用的强调色;省略时等于 `accent`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_paper: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeFile {
    pub ui_font: String,
    pub head_font: String,
    pub body_weight: u16,
    pub head_weight: u16,
    pub head_size: f32,
    pub control_radius: f32,
    pub window_radius: f32,
    pub button_radius: f32,
    pub line_width: f32,
    pub line_dashed: bool,
    pub titlebar_rule: f32,
    pub selection: Selection,
    pub tabs: TabStyle,
    /// 词条区内嵌卡片四周的留白;0 表示与外壳齐平
    pub paper_card_inset: f32,
    pub paper_card_border: f32,
    pub example: ExampleStyle,
    pub decoration: Decoration,
}

/// 各数值项允许的范围,`describe()` 和校验共用。
const LIMITS: &[(&str, f32, f32)] = &[
    ("body_weight", 100., 900.),
    ("head_weight", 100., 900.),
    ("head_size", 12., 72.),
    ("control_radius", 0., 24.),
    ("window_radius", 0., 32.),
    ("button_radius", 0., 32.),
    ("line_width", 0., 4.),
    ("titlebar_rule", 0., 4.),
    ("paper_card_inset", 0., 24.),
    ("paper_card_border", 0., 4.),
];

fn limit(name: &str) -> (f32, f32) {
    LIMITS.iter().find(|l| l.0 == name).map(|l| (l.1, l.2)).expect("已登记的项")
}

fn parse_color(field: &str, s: &str) -> Result<Rgb, String> {
    let hex = s.trim().strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    match hex {
        Some(h) => Ok(Rgb(u32::from_str_radix(h, 16).expect("已检查是十六进制"))),
        None => Err(format!("颜色 {field} 应为 #RRGGBB,实际是 {s:?}")),
    }
}

fn check_range(field: &str, v: f32) -> Result<f32, String> {
    let (lo, hi) = limit(field);
    if v.is_finite() && (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("{field} 应在 {lo} 到 {hi} 之间,实际是 {v}")) }
}

/// 字体列表:逗号分隔的字体名,只允许字母、数字、空格、连字符和中文,防止混入样式代码。
fn check_font(field: &str, s: &str) -> Result<String, String> {
    let ok = !s.trim().is_empty()
        && s.chars().count() <= 120
        && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | ',' | '-' | '_'));
    if ok { Ok(s.trim().to_string()) } else { Err(format!("字体 {field} 只能是逗号分隔的字体名,实际是 {s:?}")) }
}

impl ThemeFile {
    pub fn from_theme(t: &Theme) -> Self {
        let (p, s) = (&t.palette, &t.shape);
        let (inset, border) = s.paper_card.unwrap_or((0., 0.));
        Self {
            name: p.name.to_string(),
            base: t.base,
            style: s.id,
            colors: Colors {
                shell_bg: p.shell_bg.css(),
                shell_text: p.shell_text.css(),
                shell_muted: p.shell_muted.css(),
                shell_line: p.shell_line.css(),
                paper_bg: p.paper_bg.css(),
                paper_text: p.paper_text.css(),
                paper_muted: p.paper_muted.css(),
                paper_line: p.paper_line.css(),
                accent: p.accent.css(),
                accent_on: p.accent_on.css(),
                accent_paper: p.accent_paper.map(Rgb::css),
            },
            shape: ShapeFile {
                ui_font: s.ui_font.to_string(),
                head_font: s.head_font.to_string(),
                body_weight: s.body_weight,
                head_weight: s.head_weight,
                head_size: s.head_size,
                control_radius: s.control_radius,
                window_radius: s.window_radius,
                button_radius: s.button_radius,
                line_width: s.line_width,
                line_dashed: s.line_dashed,
                titlebar_rule: s.titlebar_rule,
                selection: s.selection,
                tabs: s.tabs,
                paper_card_inset: inset,
                paper_card_border: border,
                example: s.example,
                decoration: s.decoration,
            },
        }
    }

    /// 校验并转成程序内部用的主题。
    /// `custom` 为真时结果的编号是 0(自定义主题);为假时沿用 `base`(读预设的文件形式时用)。
    pub fn to_theme(&self, custom: bool) -> Result<Theme, String> {
        let c = &self.colors;
        let s = &self.shape;
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err("主题名称应为 1 到 40 个字".into());
        }
        if self.base > crate::theme::PRESET_COUNT {
            return Err(format!("base 应在 0 到 {} 之间", crate::theme::PRESET_COUNT));
        }
        let palette = Palette {
            name: Cow::Owned(name.to_string()),
            shell_bg: parse_color("shell_bg", &c.shell_bg)?,
            shell_text: parse_color("shell_text", &c.shell_text)?,
            shell_muted: parse_color("shell_muted", &c.shell_muted)?,
            shell_line: parse_color("shell_line", &c.shell_line)?,
            paper_bg: parse_color("paper_bg", &c.paper_bg)?,
            paper_text: parse_color("paper_text", &c.paper_text)?,
            paper_muted: parse_color("paper_muted", &c.paper_muted)?,
            paper_line: parse_color("paper_line", &c.paper_line)?,
            accent: parse_color("accent", &c.accent)?,
            accent_on: parse_color("accent_on", &c.accent_on)?,
            accent_paper: c.accent_paper.as_deref().map(|v| parse_color("accent_paper", v)).transpose()?,
        };
        let inset = check_range("paper_card_inset", s.paper_card_inset)?;
        let border = check_range("paper_card_border", s.paper_card_border)?;
        let shape = Shape {
            id: self.style,
            name: shape(self.style).name,
            ui_font: Cow::Owned(check_font("ui_font", &s.ui_font)?),
            head_font: Cow::Owned(check_font("head_font", &s.head_font)?),
            body_weight: check_range("body_weight", s.body_weight as f32)? as u16,
            head_weight: check_range("head_weight", s.head_weight as f32)? as u16,
            head_size: check_range("head_size", s.head_size)?,
            control_radius: check_range("control_radius", s.control_radius)?,
            window_radius: check_range("window_radius", s.window_radius)?,
            button_radius: check_range("button_radius", s.button_radius)?,
            line_width: check_range("line_width", s.line_width)?,
            line_dashed: s.line_dashed,
            titlebar_rule: check_range("titlebar_rule", s.titlebar_rule)?,
            selection: s.selection,
            tabs: s.tabs,
            paper_card: (inset > 0.).then_some((inset, border)),
            example: s.example,
            decoration: s.decoration,
        };
        Ok(Theme { number: if custom { 0 } else { self.base }, base: self.base, shape, palette })
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("主题数据可以写成 TOML")
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| format!("主题文件格式错误: {e}"))
    }
}

/// 主题里可以改的项及其取值范围,给人和代理看(MCP 的"列出可调整对象"用)。
pub fn describe() -> String {
    let mut s = String::from(
        "name: 主题名称(1–40 字)\n\
         style: swiss | japanese | linear | german | cute(只是标记这套形状出自哪种风格)\n\
         colors.*: #RRGGBB。shell_bg/shell_text/shell_muted/shell_line 是外壳(标题栏、侧栏);\
         paper_bg/paper_text/paper_muted/paper_line 是词条区;accent 是强调色,accent_on 是压在强调色上的文字色,\
         accent_paper(可省略)是词条区里用的强调色\n\
         shape.ui_font, shape.head_font: 逗号分隔的字体名\n\
         shape.line_dashed: true | false\n\
         shape.selection: fill | dot | soft_pill | bold_trailing_dot | solid_pill(候选词选中项的画法)\n\
         shape.tabs: bold_text | underline | soft_pill | segmented | pills(词典标签的画法)\n\
         shape.example: left_rule | thin_left_rule | tinted_left_rule | accent_block\n\
         shape.decoration: none | signal_dot | flower\n",
    );
    for (name, lo, hi) in LIMITS {
        s.push_str(&format!("shape.{name}: {lo} 到 {hi}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_round_trips() {
        for n in 1..=crate::theme::PRESET_COUNT {
            let t = Theme::preset(n).unwrap();
            let f = ThemeFile::from_theme(&t);
            let back = ThemeFile::from_toml(&f.to_toml()).unwrap();
            assert_eq!(back, f);
            assert_eq!(back.to_theme(false).unwrap(), t, "预设 {n}");
            assert_eq!(back.to_theme(true).unwrap().number, 0);
            // 改过之后仍记得出自哪套预设
            let custom = back.to_theme(true).unwrap();
            assert_eq!((custom.base, ThemeFile::from_theme(&custom).base), (n, n));
        }
    }

    #[test]
    fn free_combination() {
        // 日式留白的形状 + 晴空蓝的颜色
        let mut f = ThemeFile::from_theme(&Theme::preset(5).unwrap());
        f.colors = ThemeFile::from_theme(&Theme::preset(9).unwrap()).colors;
        f.name = "留白晴空".into();
        let t = f.to_theme(true).unwrap();
        assert_eq!(t.shape.id, StyleId::Japanese);
        assert_eq!(t.palette.accent, Rgb(0x3B6CF6));
        assert_eq!(t.display_name(), "留白晴空");
    }

    #[test]
    fn rejects_bad_values() {
        let good = ThemeFile::from_theme(&Theme::default());
        let mut f = good.clone();
        f.colors.accent = "red".into();
        assert!(f.to_theme(true).unwrap_err().contains("accent"));
        let mut f = good.clone();
        f.colors.shell_bg = "#FFF".into();
        assert!(f.to_theme(true).is_err());
        let mut f = good.clone();
        f.shape.control_radius = 200.;
        assert!(f.to_theme(true).unwrap_err().contains("control_radius"));
        let mut f = good.clone();
        f.shape.head_size = f32::NAN;
        assert!(f.to_theme(true).is_err());
        // 字体名里不能混进样式代码
        let mut f = good.clone();
        f.shape.ui_font = "Inter; } body { display: none".into();
        assert!(f.to_theme(true).unwrap_err().contains("ui_font"));
        let mut f = good.clone();
        f.name = " ".into();
        assert!(f.to_theme(true).is_err());
        // 不认识的字段直接拒绝
        assert!(ThemeFile::from_toml(&format!("{}\nextra = 1\n", good.to_toml())).is_err());
        assert!(ThemeFile::from_toml("name = 'x'").is_err());
    }

    /// A-07:MCP 用的 JSON 形式、嵌套的不认识字段、名称长度、`base`、带引号的字体。
    #[test]
    fn a07_json_and_limits() {
        for n in 1..=crate::theme::PRESET_COUNT {
            let f = ThemeFile::from_theme(&Theme::preset(n).unwrap());
            let back: ThemeFile = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
            assert_eq!(back, f, "预设 {n}");
        }
        let good = ThemeFile::from_theme(&Theme::default());
        let mut json = serde_json::to_value(&good).unwrap();
        json["colors"]["glow"] = "#FFFFFF".into();
        assert!(serde_json::from_value::<ThemeFile>(json).unwrap_err().to_string().contains("glow"));
        let mut json = serde_json::to_value(&good).unwrap();
        json["shape"]["shadow"] = 1.into();
        assert!(serde_json::from_value::<ThemeFile>(json).unwrap_err().to_string().contains("shadow"));
        let mut f = good.clone();
        f.name = "字".repeat(40);
        assert!(f.to_theme(true).is_ok());
        f.name = "字".repeat(41);
        assert!(f.to_theme(true).unwrap_err().contains("名称"));
        let mut f = good.clone();
        f.base = 21;
        assert!(f.to_theme(true).unwrap_err().contains("base"));
        let mut f = good.clone();
        f.shape.head_font = "Georgia, \"Times\"".into();
        assert!(f.to_theme(true).unwrap_err().contains("head_font"));
    }

    #[test]
    fn enum_spelling() {
        let toml = ThemeFile::from_theme(&Theme::default()).to_toml();
        assert!(toml.contains("style = \"linear\""));
        assert!(toml.contains("selection = \"soft_pill\""));
        assert!(toml.contains("example = \"tinted_left_rule\""));
        assert!(describe().contains("shape.head_size: 12 到 72"));
    }
}
