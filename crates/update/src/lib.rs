//! 自动更新(验收文档《自动更新与首个发布》)。
//!
//! 照搬 Hopkey 的做法:GitHub Releases 就是更新源,没有自己的服务器。
//! 检查 → 用户确认 → 下载并按 GitHub 给出的 SHA-256 校验 → 解压到缓存目录下的 `updates\stage-<tag>` →
//! 以"更新模式"启动新版本的 `qingyu.exe`,它等旧进程退出后把文件复制到安装目录(先备份,失败回滚)→ 重启。
//!
//! 这里是不依赖界面的部分,都有单元测试;要调系统接口的地方(读文件版本、等进程)以参数传入。

pub mod apply;
pub mod archive;
pub mod cli;
mod error;
pub mod log;
pub mod net;
pub mod release;
pub mod version;

pub use error::UpdateError;
pub use release::{Check, Release, Trust};
pub use version::Version;

/// GitHub 上的仓库
pub const REPO: &str = "flashrick/QingYuDict";
/// 最新发布的接口
pub const LATEST_URL: &str = "https://api.github.com/repos/flashrick/QingYuDict/releases/latest";
/// 项目主页
pub const HOME_URL: &str = "https://github.com/flashrick/QingYuDict";
/// 程序文件名;暂存目录里必须有它
pub const EXE_NAME: &str = "qingyu.exe";

/// 每个发布带的附件名,如 `QingYuDict-v0.1.0-win-x64.zip`
pub fn asset_name(tag: &str) -> String {
    format!("QingYuDict-{tag}-win-x64.zip")
}

/// 本程序的版本(工作区的版本号,所有 crate 相同)
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("工作区版本号是 X.Y.Z")
}

/// 请求里唯一的标识:通用的产品名和版本号(U-05)
pub fn user_agent(current: Version) -> String {
    format!("QingYuDict/{current}")
}
