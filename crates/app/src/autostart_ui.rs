//! 开机自启动(开机自启动验收):关于页的开关、启动时的路径修正、隐藏启动时摆好主窗口。
//! 注册表的读写和判断在 `platform::autostart`。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use ::platform::autostart::{self, Raw, State};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::window::MainWindow;

/// 本次是否以 `--autostart` 启动(`main` 里设一次)
static LAUNCHED: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_launched(on: bool) {
    LAUNCHED.store(on, Ordering::Relaxed);
}

pub(crate) fn launched() -> bool {
    LAUNCHED.load(Ordering::Relaxed)
}

fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// 启动时的路径修正(A-06),在主窗口建好之前调用。失败只写日志。
pub(crate) fn fix_on_startup() {
    let Some(exe) = current_exe() else { return };
    match autostart::fix_on_startup(&exe) {
        Ok(true) => eprintln!("轻语词典:开机自启动指向的程序已不存在,改为 {}", exe.display()),
        Ok(false) => {}
        Err(e) => eprintln!("轻语词典:检查开机自启动失败:{e}"),
    }
}

/// 关于页开关的状态(进入关于页时、切换后重新读)
#[derive(Debug, Clone)]
pub(crate) struct AutostartUi {
    pub raw: Raw,
    pub state: State,
    /// 读写失败的原因;下一次成功的操作清掉
    pub error: Option<String>,
}

impl Default for AutostartUi {
    fn default() -> Self {
        Self { raw: Raw::default(), state: State::Off, error: None }
    }
}

/// 开关下面的说明(状态 + 开发构建);没有要说的时为 `None`
pub(crate) fn note(state: &State, memory: bool, dev_build: bool) -> Option<String> {
    let mut parts = Vec::new();
    match state {
        State::DisabledBySystem => parts.push("已在任务管理器(或\"设置 · 应用 · 启动\")里禁用。打开开关会重新启用。".to_string()),
        State::OtherCopy(p) => parts.push(format!("目前开机启动的是 {},打开开关会改为启动这一个。", p.display())),
        State::Stale => parts.push("开机启动指向的程序已不存在。打开开关会改为启动这一个。".to_string()),
        State::Off | State::On => {}
    }
    if memory {
        parts.push("测试模式:只记在内存里,不写注册表。".to_string());
    } else if dev_build {
        parts.push("从构建目录运行:开机启动的将是这个开发版本。".to_string());
    }
    (!parts.is_empty()).then(|| parts.join(""))
}

impl MainWindow {
    /// 重新读注册表(进入关于页时);读不出来时记下原因
    pub(crate) fn refresh_autostart(&mut self) {
        if let Err(e) = self.read_autostart() {
            self.autostart.error = Some(e);
        }
    }

    fn read_autostart(&mut self) -> Result<(), String> {
        let exe = current_exe().ok_or("取不到程序自己的路径")?;
        let (raw, state) = autostart::status(&exe)?;
        self.autostart.raw = raw;
        self.autostart.state = state;
        Ok(())
    }

    /// 打开或关闭(开关、调试动作 `autostart_set` 共用)。
    /// 失败时开关回到重新读到的状态,并显示原因;成功时清掉上一次的错误(A-07)。
    pub(crate) fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        let done = current_exe().ok_or_else(|| "取不到程序自己的路径".to_string()).and_then(|exe| autostart::set(on, &exe));
        let read = self.read_autostart();
        self.autostart.error = done.and(read).err();
        cx.notify();
    }

    /// 调试状态的 `autostart`
    pub(crate) fn autostart_state(&self) -> Value {
        json!({
            "store": if autostart::is_memory_store() { "memory" } else { "registry" },
            "state": self.autostart.state.as_str(),
            "other": match &self.autostart.state { State::OtherCopy(p) => Some(p.display().to_string()), _ => None },
            "run_value": self.autostart.raw.run,
            "approved": self.autostart.raw.approved.as_ref().map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
            "error": self.autostart.error,
            "launched": launched(),
        })
    }

    /// 关于页的一行
    pub(crate) fn render_autostart_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let dev = current_exe().and_then(|e| e.parent().map(crate::self_update::is_dev_build)).unwrap_or(false);
        let note = note(&self.autostart.state, autostart::is_memory_store(), dev);
        h_flex()
            .py_3()
            .gap_4()
            .items_center()
            .child(
                // 说明里可能有很长的路径:文字这一栏可以收窄、换行,开关不被挤出去
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("登录 Windows 时自动启动"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(look.paper_muted)
                            .child("启动后只在托盘里,不打开主窗口。移动或删除程序文件夹前请先关掉。"),
                    )
                    .when_some(note, |el, n| el.child(div().text_xs().text_color(look.paper_muted).child(n)))
                    .when_some(self.autostart.error.clone(), |el, e| {
                        el.child(div().text_xs().text_color(crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E))).child(e))
                    }),
            )
            .child(
                div().flex_shrink_0().child(
                    Switch::new("autostart")
                        .checked(self.autostart.state.is_on())
                        .on_click(cx.listener(|this, on: &bool, _, cx| this.set_autostart(*on, cx))),
                ),
            )
            .into_any_element()
    }
}

/// 隐藏启动时,gpui 不会把主窗口摆到创建时给的位置(只在它自己的 `activate_window` 里套用),
/// 我们的显示走 `ShowWindow`,所以在窗口还隐藏时自己摆好:与正常启动时 gpui 的算法相同
/// (逻辑像素 × 缩放,再加上边框)。
pub(crate) fn place_hidden(hwnd: isize, bounds: Bounds<Pixels>, scale: f32) {
    let (ex, ey) = ::platform::screen::frame_extra(hwnd);
    let x = (f32::from(bounds.origin.x) * scale).round() as i32;
    let y = (f32::from(bounds.origin.y) * scale).round() as i32;
    let w = (f32::from(bounds.size.width) * scale).round() as i32;
    let h = (f32::from(bounds.size.height) * scale).round() as i32;
    ::platform::screen::move_window(hwnd, x - ex / 2, y - ey / 2, w + ex, h + ey);
}

#[cfg(test)]
mod tests {
    use super::note;
    use ::platform::autostart::State;
    use std::path::PathBuf;

    #[test]
    fn notes() {
        assert_eq!(note(&State::Off, false, false), None);
        assert_eq!(note(&State::On, false, false), None);
        assert!(note(&State::DisabledBySystem, false, false).unwrap().contains("任务管理器"));
        assert!(note(&State::OtherCopy(PathBuf::from(r"D:\x\qingyu.exe")), false, false).unwrap().contains(r"D:\x\qingyu.exe"));
        assert!(note(&State::Stale, false, false).unwrap().contains("不存在"));
        assert!(note(&State::On, true, true).unwrap().contains("测试模式"));
        assert!(note(&State::Off, false, true).unwrap().contains("开发版本"));
    }
}
