//! 云端的文件操作(架构文档 12.14)。正式实现是 [`crate::dropbox::Dropbox`],
//! 测试用内存里的 [`MemRemote`]。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// 一个文件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    /// 小写的路径,以 `/` 开头
    pub path: String,
    pub rev: String,
    pub size: u64,
}

/// 列出来的结果
#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub files: Vec<FileMeta>,
    /// 给长轮询用的游标
    pub cursor: String,
}

/// 上传的方式
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// 新文件;已存在时冲突
    Add,
    /// 只有当前的 rev 是这个时才覆盖
    Update(String),
    /// 直接覆盖
    Overwrite,
}

/// 出错的种类(12.17)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// 没有网络、连不上、超时
    Offline(String),
    /// 刷新令牌失效、被撤销:要重新连接
    Reauth(String),
    /// 权限不够
    Scope(String),
    /// 429;秒数来自 `Retry-After`
    RateLimited(Option<u64>),
    /// 5xx
    Server(u16),
    /// 409 `path/conflict`(rev 不对、已存在)
    Conflict,
    /// 409 `path/not_found`
    NotFound,
    /// 409 `path/insufficient_space`
    NoSpace,
    /// 返回的内容不认识
    Bad(String),
}

impl RemoteError {
    pub fn detail(&self) -> String {
        format!("{self:?}")
    }
}

pub type Result<T> = std::result::Result<T, RemoteError>;

#[allow(async_fn_in_trait)]
pub trait Remote {
    /// 列出应用文件夹里的全部文件(递归)
    async fn list(&mut self) -> Result<Listing>;
    /// 下载;不存在时 `Ok(None)`。返回内容和 rev
    async fn download(&mut self, path: &str) -> Result<Option<(Vec<u8>, String)>>;
    /// 上传,返回新的 rev
    async fn upload(&mut self, path: &str, data: &[u8], mode: Mode) -> Result<String>;
    /// 删除;不存在也算成功
    async fn delete(&mut self, path: &str) -> Result<()>;
    /// 等变化;返回(有没有变化,要求的退避秒数)
    async fn longpoll(&mut self, cursor: &str, timeout_s: u64) -> Result<(bool, Option<u64>)>;
}

// ---------------------------------------------------------------- 内存里的实现

#[derive(Debug, Default)]
pub struct MemFiles {
    pub files: BTreeMap<String, (Vec<u8>, u64)>,
    pub next_rev: u64,
    /// 下一次请求失败(测试用)
    pub fail: Option<RemoteError>,
    pub requests: u64,
}

/// 几台"电脑"共用一份 `MemFiles`
#[derive(Debug, Clone, Default)]
pub struct MemRemote(pub Arc<Mutex<MemFiles>>);

impl MemRemote {
    pub fn new() -> Self {
        Self::default()
    }

    fn check(&self) -> Result<std::sync::MutexGuard<'_, MemFiles>> {
        let mut f = self.0.lock().unwrap();
        f.requests += 1;
        match f.fail.take() {
            Some(e) => Err(e),
            None => Ok(f),
        }
    }
}

fn rev_text(n: u64) -> String {
    format!("{n:015x}")
}

impl Remote for MemRemote {
    async fn list(&mut self) -> Result<Listing> {
        let f = self.check()?;
        Ok(Listing {
            files: f
                .files
                .iter()
                .map(|(p, (d, r))| FileMeta { path: p.clone(), rev: rev_text(*r), size: d.len() as u64 })
                .collect(),
            cursor: format!("c{}", f.next_rev),
        })
    }

    async fn download(&mut self, path: &str) -> Result<Option<(Vec<u8>, String)>> {
        let f = self.check()?;
        Ok(f.files.get(&path.to_lowercase()).map(|(d, r)| (d.clone(), rev_text(*r))))
    }

    async fn upload(&mut self, path: &str, data: &[u8], mode: Mode) -> Result<String> {
        let mut f = self.check()?;
        let key = path.to_lowercase();
        let cur = f.files.get(&key).map(|(_, r)| rev_text(*r));
        match (&mode, &cur) {
            (Mode::Add, Some(_)) => return Err(RemoteError::Conflict),
            (Mode::Update(want), Some(have)) if want != have => return Err(RemoteError::Conflict),
            (Mode::Update(_), None) => return Err(RemoteError::Conflict),
            _ => {}
        }
        f.next_rev += 1;
        let r = f.next_rev;
        f.files.insert(key, (data.to_vec(), r));
        Ok(rev_text(r))
    }

    async fn delete(&mut self, path: &str) -> Result<()> {
        let mut f = self.check()?;
        let key = path.to_lowercase();
        let prefix = format!("{key}/");
        f.files.retain(|p, _| *p != key && !p.starts_with(&prefix));
        Ok(())
    }

    async fn longpoll(&mut self, cursor: &str, _timeout_s: u64) -> Result<(bool, Option<u64>)> {
        let f = self.check()?;
        Ok((cursor != format!("c{}", f.next_rev), None))
    }
}
