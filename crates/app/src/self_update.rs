//! 自动更新的界面一侧(验收文档《自动更新与首个发布》U-20 ~ U-26)。
//!
//! 自动检查:启动 1 分钟后一次,之后每 24 小时一次(设置里可关)。发现新版本时弹托盘通知、
//! 托盘菜单出现"更新到 vX";点通知或菜单项弹出系统对话框确认(用户决定:照 Hopkey 用系统对话框)。
//! 确认后下载、校验、解压,启动新版本的更新程序,本程序退出。没有确认就不下载。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use update::apply::{Elevation, Outcome};
use update::cli::AfterUpdate;
use update::net::{Client, Feed};
use update::{Check, Release, UpdateError};

use crate::window::MainWindow;
use crate::window::UpdateMain as _;

/// 第一次自动检查在启动后多久
const FIRST_CHECK: Duration = Duration::from_secs(60);
/// 之后每隔多久
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// 更新后多久清理暂存、备份
const CLEANUP_AFTER: Duration = Duration::from_secs(20);
const TITLE: &str = "轻语词典";

/// 更新后重启时命令行带的结果,`main` 里设一次
static AFTER_UPDATE: OnceLock<AfterUpdate> = OnceLock::new();

pub(crate) fn set_after_update(a: AfterUpdate) {
    let _ = AFTER_UPDATE.set(a);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available,
    /// 下载;下完之后是校验和解压
    Downloading,
    Launching,
    Failed(String),
}

/// 更新的状态(主窗口持有)
pub(crate) struct UpdateUi {
    pub phase: Phase,
    pub available: Option<Release>,
    /// 本次运行已经通知过的 tag(U-22)
    notified: HashSet<String>,
    /// 最近一条托盘通知是不是"发现新版本"(点通知时据此决定做什么)
    pub last_notice_is_update: bool,
    /// 上次更新的结果(重启后读到的)
    pub last_result: Option<String>,
    pub checks: u32,
    got: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    /// 确认对话框开着
    asking: Arc<AtomicBool>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            phase: Phase::Idle,
            available: None,
            notified: HashSet::new(),
            last_notice_is_update: false,
            last_result: None,
            checks: 0,
            got: Arc::default(),
            total: Arc::default(),
            asking: Arc::default(),
        }
    }
}

impl UpdateUi {
    /// 关于页的状态文字
    pub(crate) fn status_text(&self) -> String {
        match &self.phase {
            Phase::Idle => "尚未检查".into(),
            Phase::Checking => "正在检查…".into(),
            Phase::UpToDate => format!("已是最新版本(v{})", update::current_version()),
            Phase::Available => match &self.available {
                Some(r) => format!("发现新版本 {}", r.tag),
                None => "发现新版本".into(),
            },
            Phase::Downloading if self.got.load(Ordering::Relaxed) >= self.total.load(Ordering::Relaxed) => {
                "正在校验和解压…".into()
            }
            Phase::Downloading => {
                let mb = |b: u64| b as f64 / 1024.0 / 1024.0;
                format!(
                    "正在下载 {:.1} / {:.1} MB",
                    mb(self.got.load(Ordering::Relaxed)),
                    mb(self.total.load(Ordering::Relaxed))
                )
            }
            Phase::Launching => "即将关闭并完成更新…".into(),
            Phase::Failed(e) => e.clone(),
        }
    }

    pub(crate) fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading | Phase::Launching)
    }

    /// 托盘菜单里的"更新到 vX"
    pub(crate) fn menu_tag(&self) -> Option<&str> {
        self.available.as_ref().map(|r| r.tag.as_str())
    }
}

/// 从构建目录运行(`target\debug`、`build\release` 等)时不能自更新(U-26)
pub(crate) fn is_dev_build(install: &Path) -> bool {
    let s = format!("{}\\", install.to_string_lossy().to_ascii_lowercase().replace('/', "\\"));
    ["target", "build"]
        .iter()
        .flat_map(|dir| ["debug", "release"].map(|profile| format!("\\{dir}\\{profile}\\")))
        .any(|tail| s.contains(&tail))
}

fn install_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// 在单独的线程上弹消息框,不阻塞界面线程
fn message_async(text: String, warning: bool) {
    if settings::dirs().is_test() {
        return; // 测试模式不弹框
    }
    let _ = std::thread::Builder::new()
        .name("qy-update-msg".into())
        .spawn(move || ::platform::elevate::message(TITLE, &text, warning));
}

impl MainWindow {
    /// 启动时调用:处理更新后的重启结果,开始自动检查的计时
    pub(crate) fn start_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates = settings::dirs().updates();
        let mut cleanup_wait = None;
        if let Some(a) = AFTER_UPDATE.get() {
            let log = update::log::Log::new(&updates);
            let text = if a.ok {
                format!("已更新到 {}", a.tag)
            } else {
                let reason = Outcome::read(&updates).map(|o| o.error).filter(|e| !e.is_empty()).unwrap_or_else(|| "原因不明".into());
                format!("更新到 {} 没有成功,已恢复原来的版本。原因:{reason}", a.tag)
            };
            log.line(format!("重启后的程序 {}:{text}", update::current_version()));
            if let Some(t) = &self.tray
                && !settings::dirs().is_test()
            {
                t.notify(TITLE, &text);
            }
            self.update.last_result = Some(text);
            cleanup_wait = a.wait_pid;
        }
        // 清理以前更新留下的东西(更新程序已经退出)
        let _ = std::thread::Builder::new().name("qy-update-cleanup".into()).spawn(move || {
            std::thread::sleep(CLEANUP_AFTER);
            if let Some(pid) = cleanup_wait {
                ::platform::elevate::wait_pid(pid, Duration::from_secs(30));
            }
            update::apply::cleanup(&updates, &update::log::Log::new(&updates));
        });

        // 测试模式不自动检查,不联网(U-27)
        if settings::dirs().is_test() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut wait = FIRST_CHECK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = CHECK_EVERY;
                let ok = this.update_main(cx, |this, window, cx| {
                    if this.settings.auto_check_update {
                        this.check_update(false, window, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 检查更新。手动检查(`manual`)的结果用对话框告知,发现新版本时直接问要不要更新
    pub(crate) fn check_update(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.update.busy() {
            return;
        }
        if settings::dirs().is_test() && !manual {
            return;
        }
        self.update.phase = Phase::Checking;
        self.update.checks += 1;
        cx.notify();
        let current = update::current_version();
        let task = cx.background_spawn(async move {
            let client = Client::new(&update::user_agent(current), update::Trust::GitHub)?;
            client.check(&Feed::github(), current)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_main(cx, |this, window, cx| this.on_checked(result, manual, window, cx));
        })
        .detach();
    }

    fn on_checked(&mut self, result: Result<Check, UpdateError>, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        let log = update::log::Log::new(&settings::dirs().updates());
        match result {
            Ok(Check::Available(r)) => {
                log.line(format!("检查:发现 {}(当前 {})", r.tag, update::current_version()));
                let tag = r.tag.clone();
                self.update.available = Some(r);
                self.update.phase = Phase::Available;
                self.sync_tray();
                if manual {
                    self.confirm_update(window, cx);
                } else if self.update.notified.insert(tag.clone())
                    && let Some(t) = &self.tray
                {
                    t.notify(TITLE, &format!("发现新版本 {tag},点击更新"));
                    self.update.last_notice_is_update = true;
                }
            }
            Ok(other) => {
                let note = match &other {
                    Check::UpToDate { latest } => format!("已是最新(最新发布 {})", latest.as_deref().unwrap_or("无")),
                    Check::Rejected { tag, reason } => format!("{tag} 不合格,忽略:{reason}"),
                    Check::Available(_) => unreachable!(),
                };
                log.line(format!("检查:{note}"));
                self.update.phase = Phase::UpToDate;
                if manual {
                    message_async(self.update.status_text(), false);
                }
            }
            Err(e) => {
                log.line(format!("检查失败:{e}"));
                self.update.phase = Phase::Failed(format!("检查更新失败:{e}"));
                if manual {
                    message_async(self.update.status_text(), true);
                }
            }
        }
        cx.notify();
    }

    /// 托盘菜单项、点通知、手动检查发现新版本时:弹系统对话框确认(U-24)
    pub(crate) fn confirm_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.update.available.clone() else { return };
        if self.update.busy() || self.update.asking.swap(true, Ordering::SeqCst) {
            return; // 对话框已经开着
        }
        let asking = self.update.asking.clone();
        let text = format!(
            "发现新版本 {}(当前 v{}),现在更新吗?\n\n更新时轻语词典会关闭,完成后自动重新打开。",
            r.tag,
            update::current_version()
        );
        let (tx, rx) = async_channel::bounded::<bool>(1);
        let spawned = std::thread::Builder::new().name("qy-update-ask".into()).spawn(move || {
            let yes = ::platform::elevate::ask_yes_no(TITLE, &text);
            asking.store(false, Ordering::SeqCst);
            let _ = tx.try_send(yes);
        });
        if spawned.is_err() {
            self.update.asking.store(false, Ordering::SeqCst);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            if rx.recv().await == Ok(true) {
                let _ = this.update_main(cx, |this, window, cx| this.start_update_download(window, cx));
            }
        })
        .detach();
    }

    /// 确认之后:下载、校验、解压,然后启动更新程序并退出。调试接口的 `update_start` 也走这里
    pub(crate) fn start_update_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.update.available.clone() else { return };
        if self.update.busy() {
            return;
        }
        let Some(install) = install_dir() else { return };
        if is_dev_build(&install) {
            self.update.phase = Phase::Failed("开发构建不能自更新(程序在 target 目录下运行)".into());
            message_async(self.update.status_text(), true);
            cx.notify();
            return;
        }
        self.update.phase = Phase::Downloading;
        self.update.got.store(0, Ordering::Relaxed);
        self.update.total.store(r.size, Ordering::Relaxed);
        cx.notify();
        let (got, total) = (self.update.got.clone(), self.update.total.clone());
        let updates = settings::dirs().updates();
        let done = Arc::new(AtomicBool::new(false));
        let done2 = done.clone();
        let task = cx.background_spawn(async move {
            let result = download_and_stage(&r, &updates, &got, &total);
            done2.store(true, Ordering::Relaxed);
            result.map(|stage| (r, stage))
        });
        // 下载期间刷新进度
        cx.spawn_in(window, async move |this, cx| {
            while !done.load(Ordering::Relaxed) {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update_main(cx, |_, _, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_main(cx, |this, _, cx| match result {
                Ok((r, stage)) => this.launch_updater(&r, &stage, &install, cx),
                Err(e) => {
                    update::log::Log::new(&settings::dirs().updates()).line(format!("下载失败:{e}"));
                    this.update.phase = Phase::Failed(format!("更新失败:{e}"));
                    message_async(this.update.status_text(), true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn launch_updater(&mut self, r: &Release, stage: &Path, install: &Path, cx: &mut Context<Self>) {
        let log = update::log::Log::new(&settings::dirs().updates());
        let updates = settings::dirs().updates();
        let updater = stage.join(update::EXE_NAME);
        let me = std::process::id().to_string();
        let elevation = update::apply::elevation(update::apply::can_write(install), ::platform::elevate::is_elevated());
        log.line(format!("安装目录 {},权限判断 {elevation:?}", install.display()));
        let started: Result<(), String> = match elevation {
            Elevation::No => std::process::Command::new(&updater)
                .current_dir(stage)
                .arg("--apply-update")
                .arg(stage)
                .arg(install)
                .args(["--wait-pid", &me, "--restart"])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("启动更新程序失败:{e}")),
            Elevation::RunAs => {
                let args: Vec<std::ffi::OsString> = vec![
                    "--apply-update".into(),
                    stage.into(),
                    install.into(),
                    "--wait-pid".into(),
                    me.clone().into(),
                ];
                match ::platform::elevate::run_as(&updater, &update::cli::quote_args(&args), stage) {
                    Ok(pid) => std::process::Command::new(&updater)
                        .current_dir(stage)
                        .arg("--relaunch-after")
                        .arg(pid.to_string())
                        .arg(install)
                        .arg(&updates)
                        .spawn()
                        .map(|_| ())
                        .map_err(|e| format!("启动重启进程失败:{e}")),
                    Err(::platform::elevate::RunAsError::Declined) => {
                        Err(format!("需要管理员权限才能更新安装在 {} 的程序,已取消", install.display()))
                    }
                    Err(::platform::elevate::RunAsError::Failed(e)) => Err(format!("以管理员身份启动更新程序失败:{e}")),
                }
            }
            Elevation::Impossible => Err(format!("写不了安装目录 {}", install.display())),
        };
        match started {
            Ok(()) => {
                log.line(format!("已启动 {} 的更新程序,退出", r.tag));
                self.update.phase = Phase::Launching;
                cx.notify();
                crate::tray::quit(cx);
            }
            Err(e) => {
                log.line(&e);
                self.update.phase = Phase::Failed(e);
                message_async(self.update.status_text(), true);
                cx.notify();
            }
        }
    }

    pub(crate) fn set_auto_check_update(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.auto_check_update = on;
        self.save_settings(cx);
        cx.notify();
    }

    // ---------------- 设置 · 关于 ----------------

    pub(crate) fn render_about_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let row = || h_flex().py_3().gap_4().items_center();
        let failed = matches!(self.update.phase, Phase::Failed(_));
        let busy = self.update.busy();
        let status = self.update.status_text();
        let version = format!("版本 {}{}", update::current_version(), if settings::dirs().is_test() { "(测试模式)" } else { "" });
        v_flex()
            .gap_1()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("轻语词典"))
                    .child(div().text_sm().text_color(look.paper_muted).child(version))
                    .child(
                        div()
                            .id("about-home")
                            .text_sm()
                            .text_color(look.accent)
                            .cursor_pointer()
                            .child(update::HOME_URL)
                            .on_click(|_, _, cx| cx.open_url(update::HOME_URL)),
                    ),
            )
            .when_some(self.update.last_result.clone(), |el, t| {
                el.child(div().pt_2().text_sm().text_color(look.paper_muted).child(t))
            })
            .child(crate::theme_ui::rule(look))
            .child(self.render_autostart_row(cx))
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("自动检查更新"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(look.paper_muted)
                                    .child("启动 1 分钟后检查一次,之后每 24 小时一次。只访问 GitHub,只发送程序版本号。"),
                            ),
                    )
                    .child(
                        Switch::new("auto-check-update")
                            .checked(self.settings.auto_check_update)
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_auto_check_update(*on, cx))),
                    ),
            )
            .child(crate::theme_ui::rule(look))
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(if failed { crate::theme_ui::hsla(render::theme::Rgb(0xD83A2E)) } else { look.paper_muted })
                            .child(status),
                    )
                    .when(self.update.phase == Phase::Available, |el| {
                        el.child(
                            Button::new("update-now")
                                .small()
                                .label("立即更新")
                                .on_click(cx.listener(|this, _, window, cx| this.confirm_update(window, cx))),
                        )
                    })
                    .child(
                        Button::new("check-update")
                            .small()
                            .ghost()
                            .label("检查更新")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.check_update(true, window, cx))),
                    ),
            )
    }
}

/// 下载 → 校验 → 解压 → 暂存校验(后台线程)
fn download_and_stage(r: &Release, updates: &Path, got: &AtomicU64, total: &AtomicU64) -> Result<PathBuf, UpdateError> {
    let log = update::log::Log::new(updates);
    log.line(format!("开始下载 {}({} 字节)", r.url, r.size));
    let client = Client::new(&update::user_agent(update::current_version()), update::Trust::GitHub)?;
    let zip = client.download(
        r,
        updates,
        &|g, t| {
            got.store(g, Ordering::Relaxed);
            total.store(t, Ordering::Relaxed);
        },
        &AtomicBool::new(false),
    )?;
    log.line(format!("下载完成,SHA-256 一致:{}", r.sha256));
    let stage = updates.join(format!("stage-{}", r.tag));
    let n = update::archive::extract(&zip, &stage, Default::default())?;
    let _ = std::fs::remove_file(&zip);
    update::archive::validate_stage(&stage, r.version, &|p| ::platform::elevate::file_version(p))?;
    log.line(format!("已解压 {n} 个文件到 {}", stage.display()));
    Ok(stage)
}

#[cfg(test)]
mod tests {
    use super::{Phase, UpdateUi, is_dev_build};
    use std::path::Path;

    /// U-26
    #[test]
    fn u26_dev_build() {
        assert!(is_dev_build(Path::new(r"E:\w\QingYuDict\target\debug")));
        assert!(is_dev_build(Path::new(r"E:\w\QingYuDict\target\release")));
        assert!(is_dev_build(Path::new(r"E:\w\QingYuDict\target\debug\deps")));
        assert!(is_dev_build(Path::new(r"E:\w\QingYuDict\build\debug")));
        assert!(is_dev_build(Path::new(r"E:\w\QingYuDict\build\release")));
        assert!(!is_dev_build(Path::new(r"D:\build")));
        assert!(!is_dev_build(Path::new(r"D:\Apps\QingYuDict")));
        assert!(!is_dev_build(Path::new(r"D:\target")));
    }

    #[test]
    fn status_and_menu() {
        let mut u = UpdateUi::default();
        assert_eq!(u.status_text(), "尚未检查");
        assert_eq!(u.menu_tag(), None);
        u.phase = Phase::Checking;
        assert!(u.busy());
        u.phase = Phase::Failed("x".into());
        assert!(!u.busy());
    }
}
