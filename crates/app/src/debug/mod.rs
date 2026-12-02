//! 调试接口与页面调试(架构文档 7.5)。
//!
//! - [`server`] —— 本机 HTTP 接口(路由、鉴权、错误格式),跑在自己的线程上;
//! - [`host`] —— 界面线程一侧,执行接口转来的命令;
//! - [`state`] —— `GET /debug/state` 的内容;
//! - [`recorder`] —— 查词、联想、启动的计时。
//!
//! 开关只有一处:设置里的 `developer_mode && debug_api`,启动时决定([`decide`]),
//! 运行中打开要重启才生效;运行中关闭时 HTTP 服务立即停,远程调试端口要到重启才关。

pub(crate) mod host;
pub(crate) mod log;
pub(crate) mod recorder;
pub(crate) mod server;
mod state;

use std::sync::OnceLock;

/// 接口版本
pub(crate) const API_VERSION: u32 = 1;

/// 启动时决定的调试开关
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Startup {
    /// 是否开调试接口(同时决定页面调试)
    pub api: bool,
    /// 调试接口的端口;0 表示由系统分配
    pub port: u16,
    /// WebView2 远程调试端口;只在 `api` 为真时有
    pub devtools_port: Option<u16>,
}

/// 按设置决定这次启动开不开调试接口和远程调试端口。
pub(crate) fn decide(s: &settings::Settings) -> Startup {
    let api = s.developer_mode && s.debug_api;
    if !api {
        return Startup::default();
    }
    let devtools_port = match s.devtools_port {
        0 => free_port(),
        p => Some(p),
    };
    Startup { api, port: s.debug_port, devtools_port }
}

/// 绑定一次 `127.0.0.1:0` 取得空闲端口号,立即释放(架构文档 7.5.5)。
fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|a| a.port())
}

static STARTUP: OnceLock<Startup> = OnceLock::new();

/// `main` 里调用一次
pub(crate) fn init(s: Startup) {
    let _ = STARTUP.set(s);
}

/// 本次启动的决定;没有初始化时全关
pub(crate) fn startup() -> &'static Startup {
    STARTUP.get_or_init(Startup::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_needs_both_switches() {
        let mut s = settings::Settings::default();
        assert_eq!(decide(&s), Startup::default());
        s.debug_api = true;
        assert_eq!(decide(&s), Startup::default(), "没有开发者模式时不开");
        s.developer_mode = true;
        s.debug_api = false;
        assert_eq!(decide(&s), Startup::default());
        s.debug_api = true;
        let d = decide(&s);
        assert!(d.api);
        assert_eq!(d.port, 0);
        assert!(d.devtools_port.is_some_and(|p| p != 0), "端口 0 时由程序选一个");
        s.devtools_port = 9333;
        s.debug_port = 9334;
        let d = decide(&s);
        assert_eq!((d.port, d.devtools_port), (9334, Some(9333)));
    }
}
