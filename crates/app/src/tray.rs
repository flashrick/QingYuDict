//! 托盘、关闭即隐藏、重新显示、退出、单实例的界面一侧(托盘与图标验收 T2 ~ T4)。
//!
//! 托盘图标本身在 `platform::tray`(单独的线程);这里只处理它发来的事件。
//! 菜单、提示文字、首次关闭提示的判断、再次启动时传的消息都是纯函数,有单元测试(A-05 ~ A-07)。

use std::sync::OnceLock;
use std::time::Duration;

use ::platform::screen;
use ::platform::tray::{Tray, TrayConfig, TrayEvent, TrayItem};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::window::{MainWindow, View};
use crate::window::UpdateMain as _;

pub(crate) const CMD_SHOW: u16 = 1;
pub(crate) const CMD_CAPTURE: u16 = 2;
pub(crate) const CMD_QUIT: u16 = 3;
/// 第 10 阶段 C-17:双击取词、划词取词
pub(crate) const CMD_DOUBLE: u16 = 4;
pub(crate) const CMD_DRAG: u16 = 5;
/// 自动更新 U-22:更新到 vX
pub(crate) const CMD_UPDATE: u16 = 6;
/// 第 14 阶段:Alt+C+C 改句
pub(crate) const CMD_AI_ALT_CC: u16 = 7;

/// 退出后进程还在时,过多久强制结束(第 4 阶段出现过残留进程)
const QUIT_WATCHDOG: Duration = Duration::from_secs(5);

/// 本实例的标识(`platform::instance::instance_key`),启动时设一次
static INSTANCE_KEY: OnceLock<String> = OnceLock::new();

pub(crate) fn set_instance_key(key: String) {
    let _ = INSTANCE_KEY.set(key);
}

pub(crate) fn instance_key() -> &'static str {
    INSTANCE_KEY.get().map(String::as_str).unwrap_or("")
}

// ---------------- 纯函数 ----------------

/// A-06:托盘菜单。第 10 阶段在"Ctrl+C+C 取词"下面加了"双击取词""划词取词"(C-17)。
/// 第 14 阶段在"划词取词"下面加了"Alt+C+C 改句"。
/// 发现新版本时"退出"上方多一项"更新到 vX"(自动更新 U-22)。
pub(crate) fn tray_menu(capture_enabled: bool, double: bool, drag: bool, ai_alt_cc: bool, update: Option<&str>) -> Vec<TrayItem> {
    let check = |id, label: &str, on| TrayItem { id, label: label.into(), checked: Some(on), default: false, separator_before: false };
    let mut items = vec![
        TrayItem { id: CMD_SHOW, label: "显示主窗口".into(), checked: None, default: true, separator_before: false },
        TrayItem {
            id: CMD_CAPTURE,
            label: "Ctrl+C+C 取词".into(),
            checked: Some(capture_enabled),
            default: false,
            separator_before: false,
        },
        check(CMD_DOUBLE, "双击取词", double),
        check(CMD_DRAG, "划词取词", drag),
        check(CMD_AI_ALT_CC, "Alt+C+C 改句", ai_alt_cc),
    ];
    if let Some(tag) = update {
        items.push(TrayItem { id: CMD_UPDATE, label: format!("更新到 {tag}"), checked: None, default: false, separator_before: true });
    }
    items.push(TrayItem { id: CMD_QUIT, label: "退出".into(), checked: None, default: false, separator_before: true });
    items
}

/// A-06:托盘的提示文字。
pub(crate) fn tray_tooltip(capture_enabled: bool, test_mode: bool) -> String {
    let mut s = String::from(if test_mode { "轻语词典(测试模式)" } else { "轻语词典" });
    if !capture_enabled {
        s.push_str(" · 取词已关闭");
    }
    s
}

/// 首次关闭提示的文字。
pub(crate) fn hint_text(capture_enabled: bool) -> &'static str {
    if capture_enabled {
        "轻语词典仍在托盘运行,Ctrl+C+C 取词照常可用。右键托盘图标可以退出。"
    } else {
        "轻语词典仍在托盘运行。右键托盘图标可以退出。"
    }
}

/// 首次关闭提示的记录。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hint {
    /// 本次运行里判定"应当提示"的次数(最多 1)
    pub count: u32,
    /// 是否真的弹出了(测试模式下不弹)
    pub displayed: bool,
}

/// A-07:关闭主窗口时要不要提示。`shown_before` 是设置里记下的"提示过";
/// 不保存设置的运行里设置不落盘,靠 `hint.count` 保证本次运行只提示一次。
pub(crate) fn should_hint(shown_before: bool, hint: Hint) -> bool {
    !shown_before && hint.count == 0
}

/// 再次启动时交给已有实例的消息(A-05)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Handoff {
    pub v: u32,
    pub cmd: String,
    pub args: Vec<String>,
    pub exe: String,
    pub pid: u32,
}

const HANDOFF_VERSION: u32 = 1;
const HANDOFF_MAX: usize = 32 * 1024;

impl Handoff {
    pub(crate) fn activate(args: Vec<String>, exe: String, pid: u32) -> Self {
        Self { v: HANDOFF_VERSION, cmd: "activate".into(), args, exe, pid }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("序列化不会失败")
    }

    pub(crate) fn decode(data: &[u8]) -> Result<Self, String> {
        if data.len() > HANDOFF_MAX {
            return Err(format!("消息太长({} 字节)", data.len()));
        }
        let h: Handoff = serde_json::from_slice(data).map_err(|e| format!("消息格式不对: {e}"))?;
        if h.v != HANDOFF_VERSION {
            return Err(format!("不认识的消息版本 {}", h.v));
        }
        if h.cmd != "activate" {
            return Err(format!("不认识的命令 {}", h.cmd));
        }
        Ok(h)
    }
}

/// 退出程序(托盘"退出"、调试接口的 quit、主窗口真的被销毁时共用)。
/// 各模块在 `on_app_quit` 里收尾;另起一个线程,过一会儿进程还在就强制结束。
pub(crate) fn quit(cx: &mut App) {
    let _ = std::thread::Builder::new().name("qy-quit-watchdog".into()).spawn(|| {
        std::thread::sleep(QUIT_WATCHDOG);
        std::process::exit(0);
    });
    cx.quit();
}

// ---------------- 主窗口一侧 ----------------

/// 本实例收到"再次启动"的记录(调试状态的 `instance`)。
#[derive(Debug, Default, Clone)]
pub(crate) struct InstanceInfo {
    pub activations: u32,
    pub last_args: Vec<String>,
}

impl MainWindow {
    /// 启动托盘,并拦住主窗口的关闭(改为隐藏)。托盘起不来时关闭照常退出程序。
    pub(crate) fn start_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<TrayEvent>();
        let test_mode = settings::dirs().is_test();
        let cfg = TrayConfig {
            title: ::platform::tray::window_title(instance_key()),
            tooltip: tray_tooltip(self.settings.capture_enabled, test_mode),
            menu: tray_menu(self.settings.capture_enabled, self.settings.select_double, self.settings.select_drag, self.settings.ai.alt_cc, None),
        };
        match Tray::start(cfg, move |e| {
            let _ = tx.try_send(e);
        }) {
            Ok(t) => self.tray = Some(t),
            Err(e) => {
                self.tray_error = Some(e.clone());
                self.set_status(format!("托盘图标不可用:{e}"), cx);
            }
        }

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                if this.update_main(cx, |this, window, cx| this.on_tray_event(e, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // 关闭按钮、Alt+F4、任务栏的"关闭窗口"、检查程序发的 WM_CLOSE 都走这里
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |m, cx| !m.hide_to_tray(cx)).unwrap_or(true)
        });

        // 退出时删除托盘图标
        let sub = cx.on_app_quit(|this, _| {
            this.tray = None;
            async {}
        });
        self.debug_subscriptions.push(sub);
    }

    fn on_tray_event(&mut self, e: TrayEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            TrayEvent::Activate | TrayEvent::Command(CMD_SHOW) => self.reveal(None, window, cx),
            TrayEvent::Command(CMD_CAPTURE) => self.set_capture_enabled(!self.settings.capture_enabled, cx),
            TrayEvent::Command(CMD_DOUBLE) => {
                let on = !self.settings.select_double;
                self.set_select(Some(on), None, None, None, None, cx);
            }
            TrayEvent::Command(CMD_DRAG) => {
                let on = !self.settings.select_drag;
                self.set_select(None, Some(on), None, None, None, cx);
            }
            TrayEvent::Command(CMD_AI_ALT_CC) => self.set_ai_alt_cc(!self.settings.ai.alt_cc, cx),
            TrayEvent::Command(CMD_QUIT) => quit(cx),
            TrayEvent::Command(CMD_UPDATE) => self.confirm_update(window, cx),
            TrayEvent::NoticeClicked => {
                if self.update.last_notice_is_update && self.update.available.is_some() {
                    self.confirm_update(window, cx);
                } else {
                    self.reveal(None, window, cx);
                }
            }
            TrayEvent::Command(_) | TrayEvent::Readded => {}
            TrayEvent::Handoff(data) => match Handoff::decode(&data) {
                Ok(h) => {
                    self.instance.activations += 1;
                    self.instance.last_args = h.args.clone();
                    self.reveal(None, window, cx);
                    if !h.args.is_empty() {
                        self.set_status("已在运行,命令行里的词典没有加载", cx);
                    }
                }
                Err(e) => {
                    if cfg!(debug_assertions) {
                        eprintln!("[托盘] 忽略再次启动的消息:{e}");
                    }
                }
            },
        }
    }

    /// 关闭主窗口:有托盘时隐藏并返回真;没有托盘时返回假(照常关闭、退出)。
    pub(crate) fn hide_to_tray(&mut self, cx: &mut Context<Self>) -> bool {
        crate::speak::stop(self, None, cx);
        let Some(tray) = &self.tray else { return false };
        screen::show_window(self.own_hwnd, false);
        if should_hint(self.settings.tray_hint_shown, self.hint) {
            self.hint.count += 1;
            // 测试模式只记录,不弹出,不打扰正在用电脑的人
            if !settings::dirs().is_test() {
                tray.notify("轻语词典", hint_text(self.settings.capture_enabled));
                self.hint.displayed = true;
                self.update.last_notice_is_update = false;
            }
            self.settings.tray_hint_shown = true;
            self.save_settings(cx);
        }
        cx.notify();
        true
    }

    /// 显示主窗口并带到前面;`view` 不为空时同时切换页面。
    /// 托盘左键、托盘菜单、再次启动、取词框的"去设置"共用。
    pub(crate) fn reveal(&mut self, view: Option<View>, window: &mut Window, cx: &mut Context<Self>) {
        screen::reveal_window(self.own_hwnd);
        // 测试模式不抢前台(与启动时一致):检查程序跑的时候不打扰正在用电脑的人。
        // 能否真的到前台由人工测试 M-03 覆盖。
        if !settings::dirs().is_test() {
            screen::activate(self.own_hwnd);
        }
        if let Some(v) = view {
            self.set_view(v, window, cx);
        }
        cx.notify();
    }

    /// 取词开关变了:同步托盘的菜单和提示文字。
    pub(crate) fn sync_tray(&self) {
        if let Some(t) = &self.tray {
            t.set_menu(tray_menu(
                self.settings.capture_enabled,
                self.settings.select_double,
                self.settings.select_drag,
                self.settings.ai.alt_cc,
                self.update.menu_tag(),
            ));
            t.set_tooltip(&tray_tooltip(self.settings.capture_enabled, settings::dirs().is_test()));
        }
    }
}

#[cfg(test)]
mod tests {
    // 不用 `super::*`:那样会经 `gpui_kit::*` 带进 gpui 的 `test` 宏,盖掉标准的 #[test]
    use super::{CMD_AI_ALT_CC, CMD_CAPTURE, CMD_DOUBLE, CMD_DRAG, CMD_QUIT, CMD_SHOW, CMD_UPDATE, HANDOFF_MAX, Handoff, Hint, hint_text, should_hint, tray_menu, tray_tooltip};

    /// A-05
    #[test]
    fn a05_handoff_roundtrip_and_rejects() {
        let h = Handoff::activate(
            vec![r"D:\Program Files\pack_en\content\牛津 高阶\牛津.mdx".into(), "--x".into()],
            r"E:\轻语\qingyu.exe".into(),
            1234,
        );
        assert_eq!(Handoff::decode(&h.encode()).unwrap(), h);
        assert_eq!(Handoff::decode(&Handoff::activate(vec![], String::new(), 1).encode()).unwrap().args.len(), 0);

        assert!(Handoff::decode(b"").is_err());
        assert!(Handoff::decode(b"not json").is_err());
        assert!(Handoff::decode(br#"{"v":1,"cmd":"activate"}"#).is_err(), "缺字段");
        assert!(Handoff::decode(br#"{"v":2,"cmd":"activate","args":[],"exe":"","pid":1}"#).is_err(), "版本");
        assert!(Handoff::decode(br#"{"v":1,"cmd":"format-c","args":[],"exe":"","pid":1}"#).is_err(), "命令");
        let long = Handoff::activate(vec!["x".repeat(HANDOFF_MAX)], String::new(), 1).encode();
        assert!(Handoff::decode(&long).is_err(), "超长");
        // 截断的数据、非 UTF-8 的字节:报错,不 panic
        let enc = h.encode();
        assert!(Handoff::decode(&enc[..enc.len() / 2]).is_err());
        assert!(Handoff::decode(&[0xff, 0xfe, 0x00, 0x7b]).is_err());
    }

    /// A-06
    #[test]
    fn a06_menu_and_tooltip() {
        for on in [true, false] {
            let m = tray_menu(on, !on, on, !on, None);
            assert_eq!(m.iter().map(|i| i.id).collect::<Vec<_>>(), [CMD_SHOW, CMD_CAPTURE, CMD_DOUBLE, CMD_DRAG, CMD_AI_ALT_CC, CMD_QUIT]);
            assert_eq!((m[1].checked, m[2].checked, m[3].checked, m[4].checked), (Some(on), Some(!on), Some(on), Some(!on)));
            assert_eq!((m[2].label.as_str(), m[3].label.as_str(), m[4].label.as_str()), ("双击取词", "划词取词", "Alt+C+C 改句"));
            assert!(m[0].default && m.iter().skip(1).all(|i| !i.default));
            assert!(m[5].separator_before && m.iter().take(5).all(|i| !i.separator_before));
            assert_eq!(m[0].checked, None);
        }
        // 自动更新 U-22:发现新版本时"退出"上方多一项
        let m = tray_menu(true, false, false, true, Some("v0.2.0"));
        assert_eq!(m.iter().map(|i| i.id).collect::<Vec<_>>(), [CMD_SHOW, CMD_CAPTURE, CMD_DOUBLE, CMD_DRAG, CMD_AI_ALT_CC, CMD_UPDATE, CMD_QUIT]);
        assert_eq!(m[5].label, "更新到 v0.2.0");
        assert!(m[5].separator_before && m[6].separator_before);
        assert_eq!(tray_tooltip(true, false), "轻语词典");
        assert_eq!(tray_tooltip(false, false), "轻语词典 · 取词已关闭");
        assert_eq!(tray_tooltip(true, true), "轻语词典(测试模式)");
        assert_eq!(tray_tooltip(false, true), "轻语词典(测试模式) · 取词已关闭");
        assert!(hint_text(true).contains("Ctrl+C+C"));
        assert!(!hint_text(false).contains("Ctrl+C+C"));
    }

    /// A-07
    #[test]
    fn a07_hint_once() {
        let mut hint = Hint::default();
        assert!(should_hint(false, hint));
        hint.count += 1;
        assert!(!should_hint(false, hint), "不保存设置的运行:本次只提示一次");
        assert!(!should_hint(true, Hint::default()), "提示过就不再提示");
    }
}
