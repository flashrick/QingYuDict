//! 把查询结果生成 HTML;主题与样式;自定义协议的路由。
//!
//! 本 crate 不依赖界面框架和 WebView,只产出字符串和字节,可单独测试。

pub mod fonts;
pub mod inspect;
pub mod online;
pub mod page;
pub mod protocol;
pub mod stylesheet;
pub mod theme;
pub mod theme_file;
pub mod user_css;

pub use stylesheet::StyleSheet;
pub use theme::Theme;

pub(crate) const PAGE_CSS: &str = include_str!("page.css");
pub(crate) const SHELL_JS: &str = include_str!("shell.js");
pub(crate) const ENTRY_JS: &str = include_str!("entry.js");
pub(crate) const ONLINE_CSS: &str = include_str!("online.css");
/// 深色主题下反转词典颜色的样式(第 5 阶段 G-02),放在该词典的用户覆盖样式之前
pub const INVERT_CSS: &str = include_str!("invert.css");
