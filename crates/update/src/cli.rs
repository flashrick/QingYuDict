//! 命令行(U-10)。程序最先调用 [`parse`]:更新模式在取单实例锁、读设置之前分出去;
//! 正常启动时把更新相关的参数拿掉,剩下的才是词典路径。
//!
//! - `--apply-update <stage> <install> --wait-pid <pid> [--restart]`:更新程序(新版本的 exe,从暂存目录启动)
//! - `--relaunch-after <pid> <install> <updates>`:提权更新时的不提权重启进程(D5)
//! - `--updated <tag> --wait-pid <pid>` / `--update-failed <tag> --wait-pid <pid>`:更新后重启的正常启动
//! - `--autostart`:登录 Windows 时由 Run 键启动,只进托盘(开机自启动验收 A-02)

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Normal {
        /// 其余参数(词典路径)
        dict_args: Vec<OsString>,
        /// 更新后重启时带的结果:(成功, tag, 更新程序的进程号)
        after_update: Option<AfterUpdate>,
        /// 带了 `--autostart`:只进托盘,不显示主窗口
        autostart: bool,
    },
    Apply {
        stage: PathBuf,
        install: PathBuf,
        wait_pid: u32,
        restart: bool,
    },
    Relaunch {
        pid: u32,
        install: PathBuf,
        updates: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterUpdate {
    pub ok: bool,
    pub tag: String,
    pub wait_pid: Option<u32>,
}

fn pid(s: Option<&OsString>) -> Result<u32, String> {
    let s = s.and_then(|s| s.to_str()).ok_or("缺少进程号")?;
    s.parse::<u32>().ok().filter(|p| *p > 0).ok_or_else(|| format!("进程号不对:{s}"))
}

fn abs(s: Option<&OsString>, what: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(s.ok_or_else(|| format!("缺少{what}"))?);
    if !p.is_absolute() {
        return Err(format!("{what}不是绝对路径:{}", p.display()));
    }
    Ok(p)
}

/// 暂存目录必须是 `...\updates\stage-v<版本>`(D3:防误用)
pub fn check_stage(stage: &Path) -> Result<(), String> {
    let name = stage.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let parent = stage.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("");
    if !name.starts_with("stage-v") || !parent.eq_ignore_ascii_case("updates") {
        return Err(format!("暂存目录不对:{}", stage.display()));
    }
    Ok(())
}

/// `args` 不含程序名。更新模式的参数有错时返回 `Err`(程序以退出码 2 结束,不启动界面)。
pub fn parse(args: Vec<OsString>) -> Result<Mode, String> {
    let is = |a: &OsString, s: &str| a.to_str().is_some_and(|x| x.eq_ignore_ascii_case(s));
    if let Some(i) = args.iter().position(|a| is(a, "--apply-update")) {
        let stage = abs(args.get(i + 1), "暂存目录")?;
        let install = abs(args.get(i + 2), "安装目录")?;
        check_stage(&stage)?;
        let w = args.iter().position(|a| is(a, "--wait-pid")).ok_or("缺少 --wait-pid")?;
        let wait_pid = pid(args.get(w + 1))?;
        let restart = args.iter().any(|a| is(a, "--restart"));
        return Ok(Mode::Apply { stage, install, wait_pid, restart });
    }
    if let Some(i) = args.iter().position(|a| is(a, "--relaunch-after")) {
        let pid = pid(args.get(i + 1))?;
        let install = abs(args.get(i + 2), "安装目录")?;
        let updates = abs(args.get(i + 3), "更新目录")?;
        return Ok(Mode::Relaunch { pid, install, updates });
    }
    // 正常启动:拿掉 --updated / --update-failed / --wait-pid 及其值;格式不对时忽略,照常启动
    let mut dict_args = Vec::new();
    let mut after: Option<(bool, String)> = None;
    let mut wait_pid = None;
    let mut autostart = false;
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.next() {
        if is(&a, "--updated") || is(&a, "--update-failed") {
            let ok = is(&a, "--updated");
            if let Some(tag) = it.next_if(|t| t.to_str().is_some_and(|t| t.starts_with('v'))) {
                after = Some((ok, tag.to_string_lossy().into_owned()));
            }
        } else if is(&a, "--wait-pid") {
            if let Some(p) = it.next_if(|t| pid(Some(t)).is_ok()) {
                wait_pid = pid(Some(&p)).ok();
            }
        } else if is(&a, "--autostart") {
            autostart = true;
        } else {
            dict_args.push(a);
        }
    }
    let after_update = after.map(|(ok, tag)| AfterUpdate { ok, tag, wait_pid });
    Ok(Mode::Normal { dict_args, after_update, autostart })
}

/// 拼给 `ShellExecuteExW` 的参数串(U-19):按 `CommandLineToArgvW` 的规则加引号
pub fn quote_args(args: &[OsString]) -> String {
    args.iter().map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ")
}

fn quote(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in s.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    /// U-10
    #[test]
    fn u10_parse() {
        let stage = r"C:\Users\x\AppData\Local\QingYuDict\updates\stage-v0.2.0";
        assert_eq!(
            parse(os(&["--apply-update", stage, r"D:\Apps\轻语 词典", "--wait-pid", "1234", "--restart"])).unwrap(),
            Mode::Apply { stage: stage.into(), install: r"D:\Apps\轻语 词典".into(), wait_pid: 1234, restart: true }
        );
        assert!(matches!(
            parse(os(&["--apply-update", stage, r"D:\a", "--wait-pid", "5"])).unwrap(),
            Mode::Apply { restart: false, .. }
        ));
        for bad in [
            vec!["--apply-update"],
            vec!["--apply-update", stage, r"D:\a"],
            vec!["--apply-update", stage, r"D:\a", "--wait-pid", "x"],
            vec!["--apply-update", stage, r"D:\a", "--wait-pid", "0"],
            vec!["--apply-update", "relative", r"D:\a", "--wait-pid", "5"],
            vec!["--apply-update", stage, "relative", "--wait-pid", "5"],
            vec!["--apply-update", r"C:\Windows\System32", r"D:\a", "--wait-pid", "5"],
            vec!["--relaunch-after", "x", r"D:\a", r"C:\u"],
            vec!["--relaunch-after", "5", r"D:\a"],
        ] {
            assert!(parse(os(&bad)).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse(os(&["--relaunch-after", "77", r"D:\a", r"C:\u\updates"])).unwrap(),
            Mode::Relaunch { pid: 77, install: r"D:\a".into(), updates: r"C:\u\updates".into() }
        );

        // 正常启动:更新参数不进词典路径
        assert_eq!(
            parse(os(&["--updated", "v0.1.1", "--wait-pid", "5"])).unwrap(),
            Mode::Normal {
                dict_args: vec![],
                after_update: Some(AfterUpdate { ok: true, tag: "v0.1.1".into(), wait_pid: Some(5) }),
                autostart: false,
            }
        );
        assert_eq!(
            parse(os(&["--update-failed", "v0.1.1"])).unwrap(),
            Mode::Normal {
                dict_args: vec![],
                after_update: Some(AfterUpdate { ok: false, tag: "v0.1.1".into(), wait_pid: None }),
                autostart: false,
            }
        );
        assert_eq!(
            parse(os(&["a.mdx", r"D:\b.mdx"])).unwrap(),
            Mode::Normal { dict_args: os(&["a.mdx", r"D:\b.mdx"]), after_update: None, autostart: false }
        );
        // 格式不对时忽略这几个参数,照常启动
        assert_eq!(parse(os(&["--updated", "a.mdx"])).unwrap(), Mode::Normal { dict_args: os(&["a.mdx"]), after_update: None, autostart: false });
        assert_eq!(parse(os(&["--wait-pid", "a.mdx"])).unwrap(), Mode::Normal { dict_args: os(&["a.mdx"]), after_update: None, autostart: false });
    }

    /// 开机自启动 A-02:`--autostart` 不进词典路径,也不影响更新模式
    #[test]
    fn a02_autostart() {
        assert_eq!(parse(os(&["--autostart"])).unwrap(), Mode::Normal { dict_args: vec![], after_update: None, autostart: true });
        assert_eq!(parse(os(&["--AutoStart"])).unwrap(), Mode::Normal { dict_args: vec![], after_update: None, autostart: true });
        assert_eq!(
            parse(os(&["--autostart", "a.mdx"])).unwrap(),
            Mode::Normal { dict_args: os(&["a.mdx"]), after_update: None, autostart: true }
        );
        assert_eq!(
            parse(os(&["--updated", "v0.1.1", "--wait-pid", "5", "--autostart"])).unwrap(),
            Mode::Normal {
                dict_args: vec![],
                after_update: Some(AfterUpdate { ok: true, tag: "v0.1.1".into(), wait_pid: Some(5) }),
                autostart: true,
            }
        );
        assert_eq!(parse(os(&[])).unwrap(), Mode::Normal { dict_args: vec![], after_update: None, autostart: false });
        let stage = r"C:\u\updates\stage-v0.2.0";
        assert!(matches!(parse(os(&["--apply-update", stage, r"D:\a", "--wait-pid", "5", "--autostart"])).unwrap(), Mode::Apply { .. }));
    }

    /// U-19:拼出的参数串按 CommandLineToArgvW 的规则拆回来与原值相同
    #[test]
    fn u19_quote() {
        let args = os(&[r"C:\Program Files\轻语\", "plain", r#"a"b"#, "", r"D:\x y\updates\stage-v1.0.0", r"tail\\"]);
        let line = quote_args(&args);
        assert_eq!(split(&line), args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(), "{line}");
    }

    /// CommandLineToArgvW 的拆分规则(参数部分)
    fn split(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            let mut cur = String::new();
            let mut inq = false;
            while i < chars.len() && (inq || chars[i] != ' ') {
                if chars[i] == '\\' {
                    let mut n = 0;
                    while i < chars.len() && chars[i] == '\\' {
                        n += 1;
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == '"' {
                        cur.extend(std::iter::repeat_n('\\', n / 2));
                        if n % 2 == 1 {
                            cur.push('"');
                            i += 1;
                        }
                    } else {
                        cur.extend(std::iter::repeat_n('\\', n));
                    }
                } else if chars[i] == '"' {
                    inq = !inq;
                    i += 1;
                } else {
                    cur.push(chars[i]);
                    i += 1;
                }
            }
            out.push(cur);
        }
        out
    }
}
