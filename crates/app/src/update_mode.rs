//! 更新模式(自动更新验收 U-11 ~ U-18):新版本的 `qingyu.exe` 从暂存目录启动,
//! 不取单实例锁、不读设置、不建窗口,装好文件后重启安装目录里的程序。
//!
//! 只启动 `qingyu.exe` 自己,不用脚本和外部程序(U-29)。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use update::apply::{ApplyOptions, Outcome};
use update::log::Log;

/// 等旧进程退出最多多久(U-15)
const WAIT_OLD: Duration = Duration::from_secs(60);
/// 重启进程等提权的更新程序最多多久(D5)
const WAIT_UPDATER: Duration = Duration::from_secs(600);

const TITLE: &str = "轻语词典";

/// 暂存目录名里的 tag(`stage-v0.2.0` → `v0.2.0`)
fn tag_of(stage: &Path) -> String {
    stage.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("stage-")).unwrap_or("").to_string()
}

/// `--apply-update`:返回进程的退出码
pub(crate) fn apply(stage: &Path, install: &Path, wait_pid: u32, restart: bool) -> i32 {
    let updates = stage.parent().expect("check_stage 已确认有上级目录").to_path_buf();
    let log = Log::new(&updates);
    let tag = tag_of(stage);
    log.line(format!(
        "更新程序 {}:暂存 {},安装到 {},等进程 {wait_pid},重启 {restart}",
        update::current_version(),
        stage.display(),
        install.display()
    ));
    if !install.join(update::EXE_NAME).is_file() {
        log.line("安装目录里没有 qingyu.exe,不更新");
        ::platform::elevate::message(TITLE, &format!("更新已取消:{} 里没有轻语词典。", install.display()), true);
        return 2;
    }
    if !::platform::elevate::wait_pid(wait_pid, WAIT_OLD) {
        log.line("旧进程 60 秒内没有退出,更新已取消");
        ::platform::elevate::message(TITLE, "轻语词典没有退出,更新已取消。", true);
        return 3;
    }
    let backup = updates.join("backup");
    let outcome = match update::apply::apply(stage, install, &backup, &ApplyOptions::default(), &log) {
        Ok(_) => Outcome { tag: tag.clone(), ok: true, error: String::new(), backup: String::new() },
        Err(e) => {
            let backup_note = if e.rollback_failed { backup.display().to_string() } else { String::new() };
            if e.rollback_failed {
                ::platform::elevate::message(
                    TITLE,
                    &format!("更新失败,恢复原来的版本时也出了错。\n原来的文件备份在:\n{}\n原因:{}", backup.display(), e.reason),
                    true,
                );
            }
            Outcome { tag: tag.clone(), ok: false, error: e.reason, backup: backup_note }
        }
    };
    if let Err(e) = outcome.write(&updates) {
        log.line(format!("写 result.json 失败:{e}"));
    }
    if restart {
        start_installed(install, &outcome, &log);
    }
    log.line(format!("更新程序结束:{}", if outcome.ok { "成功" } else { "失败,已恢复原来的版本" }));
    if outcome.ok { 0 } else { 1 }
}

/// `--relaunch-after`:等提权的更新程序结束,按它写下的结果不提权地重启程序(D5)
pub(crate) fn relaunch(pid: u32, install: &Path, updates: &Path) -> i32 {
    let log = Log::new(updates);
    log.line(format!("重启进程:等更新程序 {pid}"));
    if !::platform::elevate::wait_pid(pid, WAIT_UPDATER) {
        log.line("更新程序 10 分钟内没有结束,不重启");
        return 3;
    }
    let outcome = Outcome::read(updates).unwrap_or(Outcome {
        tag: String::new(),
        ok: false,
        error: "更新程序没有留下结果".into(),
        backup: String::new(),
    });
    start_installed(install, &outcome, &log);
    0
}

fn start_installed(install: &Path, outcome: &Outcome, log: &Log) {
    let exe = install.join(update::EXE_NAME);
    let flag = if outcome.ok { "--updated" } else { "--update-failed" };
    let mut cmd = Command::new(&exe);
    cmd.current_dir(install).arg(flag);
    if !outcome.tag.is_empty() {
        cmd.arg(&outcome.tag);
    }
    cmd.arg("--wait-pid").arg(std::process::id().to_string());
    match cmd.spawn() {
        Ok(c) => log.line(format!("已重启 {}(进程 {})", exe.display(), c.id())),
        Err(e) => log.line(format!("重启 {} 失败:{e}", exe.display())),
    }
}
