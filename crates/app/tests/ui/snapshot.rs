//! 目录快照(A-04):每个文件的相对路径、大小、修改时间。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub root: PathBuf,
    pub exists: bool,
    /// 相对路径 → (大小, 修改时间);目录记为大小 `u64::MAX`
    pub files: BTreeMap<String, (u64, Option<SystemTime>)>,
}

pub fn take(root: &Path) -> Snapshot {
    let mut files = BTreeMap::new();
    let exists = root.exists();
    if exists {
        walk(root, root, &mut files);
    }
    Snapshot { root: root.to_path_buf(), exists, files }
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u64, Option<SystemTime>)>) {
    let Ok(list) = fs::read_dir(dir) else { return };
    for e in list.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
        if meta.is_dir() {
            out.insert(rel, (u64::MAX, None));
            walk(root, &path, out);
        } else {
            out.insert(rel, (meta.len(), meta.modified().ok()));
        }
    }
}

/// 两次快照的差别,每条一行;一样时为空
pub fn diff(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    if before.exists != after.exists {
        out.push(format!("{}: 之前{}存在,之后{}存在", before.root.display(), yes(before.exists), yes(after.exists)));
    }
    for (k, v) in &before.files {
        match after.files.get(k) {
            None => out.push(format!("删除了 {k}")),
            Some(w) if w != v => out.push(format!("改动了 {k}")),
            _ => {}
        }
    }
    for k in after.files.keys().filter(|k| !before.files.contains_key(*k)) {
        out.push(format!("新增了 {k}"));
    }
    out
}

fn yes(b: bool) -> &'static str {
    if b { "" } else { "不" }
}
