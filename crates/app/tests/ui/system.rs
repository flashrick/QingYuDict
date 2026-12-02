//! 只读的系统查询(W-17、A-04):进程树、命令行、监听端口。用 PowerShell 的 CIM 和 `Get-NetTCPConnection`。

use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub cmdline: String,
}

/// 执行一段 PowerShell,输出(JSON)解析成数组
fn ps_json(script: &str) -> Vec<Value> {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("启动 PowerShell");
    assert!(out.status.success(), "PowerShell 出错: {}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    match serde_json::from_str(text).unwrap_or_else(|e| panic!("PowerShell 的输出不是 JSON({e}): {text}")) {
        Value::Array(a) => a,
        v => vec![v],
    }
}

/// 全部进程
pub fn processes() -> Vec<Proc> {
    let script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
                  ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process | \
                  Select-Object ProcessId, ParentProcessId, Name, CommandLine)";
    ps_json(script)
        .iter()
        .map(|v| Proc {
            pid: v["ProcessId"].as_u64().unwrap_or(0) as u32,
            parent: v["ParentProcessId"].as_u64().unwrap_or(0) as u32,
            name: v["Name"].as_str().unwrap_or("").to_string(),
            cmdline: v["CommandLine"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

/// 某个进程及其全部子孙进程
pub fn tree(root: u32) -> Vec<Proc> {
    let all = processes();
    let mut out: Vec<Proc> = all.iter().filter(|p| p.pid == root).cloned().collect();
    let mut i = 0;
    while i < out.len() {
        let pid = out[i].pid;
        let kids: Vec<Proc> =
            all.iter().filter(|p| p.parent == pid && p.pid != pid && !out.iter().any(|o| o.pid == p.pid)).cloned().collect();
        out.extend(kids);
        i += 1;
    }
    out
}

/// 处于监听状态的 TCP 端口:(进程号, 地址, 端口)
pub fn listening() -> Vec<(u32, String, u16)> {
    let script = "ConvertTo-Json -Compress -InputObject @(Get-NetTCPConnection -State Listen | \
                  Select-Object OwningProcess, LocalAddress, LocalPort)";
    ps_json(script)
        .iter()
        .map(|v| {
            (
                v["OwningProcess"].as_u64().unwrap_or(0) as u32,
                v["LocalAddress"].as_str().unwrap_or("").to_string(),
                v["LocalPort"].as_u64().unwrap_or(0) as u16,
            )
        })
        .collect()
}

/// 命令行里含 `needle` 的 `msedgewebview2.exe`
pub fn webviews_with(needle: &str) -> Vec<Proc> {
    let needle = needle.to_lowercase();
    processes()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case("msedgewebview2.exe") && p.cmdline.to_lowercase().contains(&needle))
        .collect()
}

/// 等到条件成立,最多 `timeout`
pub fn wait_for(timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if f() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// 强制结束进程树
pub fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
}
