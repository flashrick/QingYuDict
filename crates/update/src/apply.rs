//! 把暂存目录的文件装进安装目录(U-12 ~ U-14),以及更新后的清理(U-16)。
//!
//! 被覆盖的文件先备份;任何一个文件失败,已经替换的从备份恢复、新增的删除,旧版本照常能用。
//! 安装目录里新版本没有的文件不动。每个文件先写成 `<名字>.qy-new` 再改名替换,不会留下写了一半的程序。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::log::Log;

#[derive(Debug, Clone, Copy)]
pub struct ApplyOptions {
    /// 每个文件被占用时最多重试多久
    pub retry_budget: Duration,
    pub retry_every: Duration,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        ApplyOptions { retry_budget: Duration::from_secs(15), retry_every: Duration::from_millis(250) }
    }
}

/// 更新程序写下的结果(`updates\result.json`),重启后的程序读它
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub tag: String,
    pub ok: bool,
    #[serde(default)]
    pub error: String,
    /// 回滚本身失败时,备份所在的位置
    #[serde(default)]
    pub backup: String,
}

impl Outcome {
    pub fn path(updates: &Path) -> PathBuf {
        updates.join("result.json")
    }

    pub fn write(&self, updates: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(updates)?;
        std::fs::write(Self::path(updates), serde_json::to_vec_pretty(self).expect("序列化不会失败"))
    }

    pub fn read(updates: &Path) -> Option<Outcome> {
        serde_json::from_slice(&std::fs::read(Self::path(updates)).ok()?).ok()
    }
}

/// 文件被占用一类的错误(共享冲突、锁冲突、拒绝访问):值得重试
fn transient(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33)) || e.kind() == std::io::ErrorKind::PermissionDenied
}

fn retry<T>(opt: &ApplyOptions, log: &Log, what: &Path, mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let until = Instant::now() + opt.retry_budget;
    let mut tries = 0;
    loop {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) if transient(&e) && Instant::now() < until => {
                tries += 1;
                if tries == 1 {
                    log.line(format!("文件被占用,重试:{}({e})", what.display()));
                }
                std::thread::sleep(opt.retry_every);
            }
            Err(e) => return Err(e),
        }
    }
}

/// 暂存目录里的全部文件(相对路径),按路径排序
fn list_files(stage: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![stage.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let ty = e.file_type()?;
            if ty.is_dir() {
                stack.push(e.path());
            } else if ty.is_file() {
                out.push(e.path().strip_prefix(stage).expect("在暂存目录里").to_path_buf());
            }
        }
    }
    out.sort();
    Ok(out)
}

#[derive(Debug)]
pub struct ApplyError {
    pub reason: String,
    /// 回滚也失败了(这时备份要留着)
    pub rollback_failed: bool,
}

/// 安装。成功时返回复制的文件数。
pub fn apply(stage: &Path, install: &Path, backup: &Path, opt: &ApplyOptions, log: &Log) -> Result<usize, ApplyError> {
    let fail = |reason: String| ApplyError { reason, rollback_failed: false };
    let files = list_files(stage).map_err(|e| fail(format!("读不了暂存目录:{e}")))?;
    if backup.exists() {
        std::fs::remove_dir_all(backup).map_err(|e| fail(format!("清不掉旧的备份:{e}")))?;
    }
    std::fs::create_dir_all(backup).map_err(|e| fail(format!("建不了备份目录:{e}")))?;
    // (目标, 备份;None 表示原来没有这个文件)
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for rel in &files {
        let src = stage.join(rel);
        let dest = install.join(rel);
        let saved = dest.is_file().then(|| backup.join(rel));
        let step = (|| -> std::io::Result<()> {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if let Some(saved) = &saved {
                std::fs::create_dir_all(saved.parent().expect("备份路径有上级"))?;
                retry(opt, log, &dest, || std::fs::copy(&dest, saved))?;
            }
            let tmp = new_name(&dest);
            std::fs::copy(&src, &tmp)?;
            let r = retry(opt, log, &dest, || std::fs::rename(&tmp, &dest));
            if r.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            r
        })();
        match step {
            Ok(()) => {
                log.line(format!("已复制 {}", rel.display()));
                done.push((dest, saved));
            }
            Err(e) => {
                let reason = format!("{} 复制失败:{e}", rel.display());
                log.line(format!("{reason};回滚 {} 个文件", done.len()));
                // 这个文件本身可能已经备份过,但没被替换,不用恢复
                let ok = rollback(&done, opt, log);
                return Err(ApplyError { reason, rollback_failed: !ok });
            }
        }
    }
    log.line(format!("安装完成:{} 个文件复制到 {}", done.len(), install.display()));
    Ok(done.len())
}

fn new_name(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".qy-new");
    PathBuf::from(s)
}

fn rollback(done: &[(PathBuf, Option<PathBuf>)], opt: &ApplyOptions, log: &Log) -> bool {
    let mut ok = true;
    for (dest, saved) in done.iter().rev() {
        let r = match saved {
            Some(saved) => retry(opt, log, dest, || std::fs::copy(saved, dest).map(|_| ())),
            None => retry(opt, log, dest, || std::fs::remove_file(dest)),
        };
        if let Err(e) = r {
            ok = false;
            log.line(format!("回滚 {} 失败:{e}", dest.display()));
        }
    }
    ok
}

/// 安装目录能不能写:在里面"新建"一个临时文件再删掉(U-17)
pub fn can_write(dir: &Path) -> bool {
    let probe = dir.join(format!(".qingyu-write-test-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(f) => {
            drop(f);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 要不要提权(U-17)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// 直接启动更新程序
    No,
    /// 用"以管理员身份运行"启动
    RunAs,
    /// 已经是管理员还写不了:报错
    Impossible,
}

pub fn elevation(writable: bool, elevated: bool) -> Elevation {
    match (writable, elevated) {
        (true, _) => Elevation::No,
        (false, false) => Elevation::RunAs,
        (false, true) => Elevation::Impossible,
    }
}

/// 删掉以前更新留下的东西(暂存目录、备份、zip、`.part`、`result.json`),保留日志
pub fn cleanup(updates: &Path, log: &Log) {
    let Ok(rd) = std::fs::read_dir(updates) else { return };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("update.log") {
            continue;
        }
        let p = e.path();
        let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        match r {
            Ok(()) => n += 1,
            Err(err) => log.line(format!("清理 {name} 失败(下次再删):{err}")),
        }
    }
    if n > 0 {
        log.line(format!("清理了 {n} 项"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qy-apply-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn quick() -> ApplyOptions {
        ApplyOptions { retry_budget: Duration::from_millis(300), retry_every: Duration::from_millis(50) }
    }

    fn setup(d: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let (stage, install, backup) = (d.join("stage"), d.join("install"), d.join("backup"));
        fs::create_dir_all(stage.join("sub")).unwrap();
        fs::create_dir_all(&install).unwrap();
        fs::write(stage.join("qingyu.exe"), b"new exe").unwrap();
        fs::write(stage.join("a.txt"), b"new a").unwrap();
        fs::write(stage.join("sub").join("b.txt"), b"new b").unwrap();
        fs::write(install.join("qingyu.exe"), b"old exe").unwrap();
        fs::write(install.join("a.txt"), b"old a").unwrap();
        fs::write(install.join("keep.txt"), b"mine").unwrap();
        (stage, install, backup)
    }

    /// U-12
    #[test]
    fn u12_apply() {
        let d = temp("ok");
        let (stage, install, backup) = setup(&d);
        assert_eq!(apply(&stage, &install, &backup, &quick(), &Log::none()).unwrap(), 3);
        assert_eq!(fs::read(install.join("qingyu.exe")).unwrap(), b"new exe");
        assert_eq!(fs::read(install.join("sub").join("b.txt")).unwrap(), b"new b");
        assert_eq!(fs::read(install.join("keep.txt")).unwrap(), b"mine", "新版本没有的文件不动");
        assert_eq!(fs::read(backup.join("qingyu.exe")).unwrap(), b"old exe");
        assert!(!install.join("qingyu.exe.qy-new").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// U-13、U-14:文件一直被占用 → 回滚,安装目录与更新前相同
    #[test]
    fn u13_u14_locked_rollback() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("locked");
        let (stage, install, backup) = setup(&d);
        // 排序后 a.txt、qingyu.exe 在 sub\b.txt 之前;占住 sub\b.txt 的目标,让最后一个失败
        fs::create_dir_all(install.join("sub")).unwrap();
        fs::write(install.join("sub").join("b.txt"), b"old b").unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(install.join("sub").join("b.txt")).unwrap();
        let err = apply(&stage, &install, &backup, &quick(), &Log::none()).unwrap_err();
        assert!(!err.rollback_failed, "{err:?}");
        assert!(err.reason.contains("b.txt"), "{}", err.reason);
        drop(lock);
        assert_eq!(fs::read(install.join("qingyu.exe")).unwrap(), b"old exe", "已恢复");
        assert_eq!(fs::read(install.join("a.txt")).unwrap(), b"old a");
        assert_eq!(fs::read(install.join("sub").join("b.txt")).unwrap(), b"old b");
        let _ = fs::remove_dir_all(&d);
    }

    /// U-13:占用在重试期间释放 → 成功
    #[test]
    fn u13_lock_released() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("released");
        let (stage, install, backup) = setup(&d);
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(install.join("qingyu.exe")).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(lock);
        });
        let opt = ApplyOptions { retry_budget: Duration::from_secs(5), retry_every: Duration::from_millis(50) };
        apply(&stage, &install, &backup, &opt, &Log::none()).unwrap();
        t.join().unwrap();
        assert_eq!(fs::read(install.join("qingyu.exe")).unwrap(), b"new exe");
        let _ = fs::remove_dir_all(&d);
    }

    /// U-14:新增的文件回滚时删除
    #[test]
    fn u14_new_files_removed() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("newfiles");
        let (stage, install, backup) = setup(&d);
        fs::write(stage.join("zz.txt"), b"z").unwrap(); // 排在最后
        fs::write(install.join("zz.txt"), b"old z").unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(install.join("zz.txt")).unwrap();
        assert!(apply(&stage, &install, &backup, &quick(), &Log::none()).is_err());
        drop(lock);
        assert!(!install.join("sub").join("b.txt").exists(), "新增的文件已删");
        assert_eq!(fs::read(install.join("qingyu.exe")).unwrap(), b"old exe");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn u16_outcome_and_cleanup() {
        let d = temp("cleanup");
        let o = Outcome { tag: "v0.2.0".into(), ok: false, error: "x".into(), backup: String::new() };
        o.write(&d).unwrap();
        assert_eq!(Outcome::read(&d), Some(o));
        fs::create_dir_all(d.join("stage-v0.2.0").join("sub")).unwrap();
        fs::write(d.join("a.zip"), b"z").unwrap();
        fs::write(d.join("a.zip.part"), b"z").unwrap();
        fs::write(d.join("update.log"), b"log").unwrap();
        fs::write(d.join("update.log.1"), b"log").unwrap();
        cleanup(&d, &Log::none());
        let left: Vec<_> = fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(Outcome::read(&d).is_none());
        let _ = fs::remove_dir_all(&d);
    }

    /// U-17
    #[test]
    fn u17_elevation() {
        assert_eq!(elevation(true, false), Elevation::No);
        assert_eq!(elevation(true, true), Elevation::No);
        assert_eq!(elevation(false, false), Elevation::RunAs);
        assert_eq!(elevation(false, true), Elevation::Impossible);
        let d = temp("write");
        assert!(can_write(&d));
        assert!(!can_write(&d.join("missing")));
        let _ = fs::remove_dir_all(&d);
    }
}
