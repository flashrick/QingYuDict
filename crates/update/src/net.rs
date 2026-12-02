//! 检查和下载(U-04 ~ U-07)。同步接口,由界面一侧开的后台线程调用;
//! 每次调用在当前线程上建一个 `current_thread` 的 tokio 运行时跑 reqwest。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::release::{Check, Release, Trust, parse_latest};
use crate::{UpdateError, Version};

/// 跳转最多几次
const MAX_REDIRECTS: usize = 5;

/// 更新源:检查哪个地址、信哪些下载地址
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub url: String,
    pub trust: Trust,
}

impl Feed {
    pub fn github() -> Self {
        Feed { url: crate::LATEST_URL.to_string(), trust: Trust::GitHub }
    }
}

pub struct Client {
    http: reqwest::Client,
    trust: Trust,
}

fn net_err(e: reqwest::Error) -> UpdateError {
    // 跳转被拦下时,reqwest 把策略返回的错误包在里面
    let mut src: Option<&dyn std::error::Error> = Some(&e);
    while let Some(s) = src {
        if let Some(u) = s.downcast_ref::<Untrusted>() {
            return UpdateError::Untrusted(u.0.clone());
        }
        src = s.source();
    }
    if e.is_timeout() {
        UpdateError::Network("超时".into())
    } else {
        UpdateError::Network(e.to_string())
    }
}

#[derive(Debug)]
struct Untrusted(String);

impl std::fmt::Display for Untrusted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "跳转到不可信的地址 {}", self.0)
    }
}

impl std::error::Error for Untrusted {}

impl Client {
    pub fn new(user_agent: &str, trust: Trust) -> Result<Self, UpdateError> {
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > MAX_REDIRECTS {
                return attempt.error(Untrusted("(跳转次数过多)".into()));
            }
            let url = attempt.url().to_string();
            if trust.allows(&url) { attempt.follow() } else { attempt.error(Untrusted(url)) }
        });
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .redirect(policy)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(net_err)?;
        Ok(Client { http, trust })
    }

    fn run<T>(fut: impl Future<Output = Result<T, UpdateError>>) -> Result<T, UpdateError> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| UpdateError::Io(e.to_string()))?
            .block_on(fut)
    }

    /// 检查有没有新版本
    pub fn check(&self, feed: &Feed, current: Version) -> Result<Check, UpdateError> {
        if !self.trust.allows(&feed.url) {
            return Err(UpdateError::Untrusted(feed.url.clone()));
        }
        Self::run(async {
            let resp = self
                .http
                .get(&feed.url)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(net_err)?;
            let status = resp.status().as_u16();
            let body = resp.text().await.map_err(net_err)?;
            parse_latest(status, &body, self.trust, current)
        })
    }

    /// 下载附件到 `dir\<附件名>`,边下边算 SHA-256;不一致、超长、出错、取消时删除写了一半的文件。
    /// `progress(已下载, 总大小)`。
    pub fn download(
        &self,
        r: &Release,
        dir: &Path,
        progress: &dyn Fn(u64, u64),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, UpdateError> {
        std::fs::create_dir_all(dir)?;
        let dest = dir.join(&r.asset);
        // 已经下过、而且哈希一致:直接用
        if dest.is_file() && sha256_file(&dest).ok().as_deref() == Some(r.sha256.as_str()) {
            progress(r.size, r.size);
            return Ok(dest);
        }
        if !self.trust.allows(&r.url) {
            return Err(UpdateError::Untrusted(r.url.clone()));
        }
        let part = dir.join(format!("{}.part", r.asset));
        let result = Self::run(self.fetch(r, &part, progress, cancel));
        match result {
            Ok(()) => {
                std::fs::rename(&part, &dest)?;
                Ok(dest)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    }

    async fn fetch(&self, r: &Release, part: &Path, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<(), UpdateError> {
        let mut resp = self.http.get(&r.url).send().await.map_err(net_err)?;
        if !self.trust.allows(resp.url().as_str()) {
            return Err(UpdateError::Untrusted(resp.url().to_string()));
        }
        let status = resp.status().as_u16();
        if status != 200 {
            return Err(if status == 403 || status == 429 {
                UpdateError::RateLimited
            } else {
                UpdateError::BadResponse(format!("HTTP {status}"))
            });
        }
        let mut file = std::fs::File::create(part)?;
        let mut hasher = Sha256::new();
        let mut got = 0u64;
        progress(0, r.size);
        while let Some(chunk) = resp.chunk().await.map_err(net_err)? {
            if cancel.load(Ordering::Relaxed) {
                return Err(UpdateError::Cancelled);
            }
            got += chunk.len() as u64;
            if got > r.size {
                return Err(UpdateError::TooLarge);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)?;
            progress(got, r.size);
        }
        file.sync_all()?;
        drop(file);
        if hex(&hasher.finalize()) != r.sha256 {
            return Err(UpdateError::Checksum);
        }
        Ok(())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 文件的 SHA-256(小写十六进制)
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex(&h.finalize()))
}
