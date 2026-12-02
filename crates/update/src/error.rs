/// 更新各步骤的错误。`Display` 是给用户看的中文原因。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("连不上 GitHub:{0}")]
    Network(String),
    #[error("GitHub 暂时拒绝了请求(访问次数过多),请稍后再试")]
    RateLimited,
    #[error("GitHub 的回应不对:{0}")]
    BadResponse(String),
    #[error("下载地址不可信:{0}")]
    Untrusted(String),
    #[error("安装包比发布信息里写的大,已停止下载")]
    TooLarge,
    #[error("安装包校验失败(SHA-256 不一致),已删除")]
    Checksum,
    #[error("安装包有问题:{0}")]
    Zip(String),
    #[error("安装包不完整:{0}")]
    Stage(String),
    #[error("读写文件失败:{0}")]
    Io(String),
    #[error("已取消")]
    Cancelled,
}

impl From<std::io::Error> for UpdateError {
    fn from(e: std::io::Error) -> Self {
        UpdateError::Io(e.to_string())
    }
}
