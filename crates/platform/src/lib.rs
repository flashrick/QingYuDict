//! Windows 专用的系统接口:Ctrl+C+C 检测、剪贴板、显示器与窗口位置。
//!
//! 判定逻辑([`detector`])和定位算法([`screen::place_popup`])是纯函数,有单元测试;
//! 其余是对系统调用的薄封装。

pub mod autostart;
pub mod clipboard;
pub mod cursor;
pub mod dialog;
pub mod elevate;
pub mod gesture;
pub mod detector;
pub mod hook;
pub mod hotkey;
pub mod input;
pub mod instance;
pub mod probe;
pub mod process;
pub mod screen;
pub mod secrets;
pub mod select_icon;
pub mod speech;
pub mod time;
pub mod tray;
pub mod uia;
pub mod window_info;

pub use hook::{ForegroundWatcher, Hold, KeyboardWatcher, Trigger};
