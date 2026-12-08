//! MCP 服务:让 AI 代理调整主题和词典样式(功能文档 2.7)。
//!
//! 只暴露四类能力:列出可调整的对象、读写主题、读写词典的用户覆盖样式、
//! 查询指定的词并返回界面截图。不提供读写任意文件、执行命令之类的能力。
//!
//! 传输用 MCP 的"可流式 HTTP":客户端向 `http://127.0.0.1:<端口>/mcp` 发 POST,
//! 正文是一条 JSON-RPC 消息,服务端直接用 JSON 回复(规范允许不用事件流)。
//! 协议很小,这里自己实现,不依赖 MCP 的 SDK:
//! - [`protocol`]:JSON-RPC 消息的处理和工具定义,纯函数,有单元测试;
//! - [`server`]:`/mcp` 端点,校验访问令牌和来源;
//! - [`http`]:只监听本机地址的通用 HTTP 服务,调试接口(架构文档 7.5)也用它。
//!
//! 工具的实际执行由界面层实现 [`Host`]:它把命令通过通道发给界面线程,
//! 与用户在设置页里操作走同一条路径。

pub mod browser;
pub mod http;
pub mod protocol;
pub mod server;

pub use server::Server;

/// 工具返回的一段内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    /// PNG 图片的原始字节
    Png(Vec<u8>),
}

/// 工具的执行者。`call` 在 HTTP 服务的线程上被调用,可以阻塞等界面线程的结果。
pub trait Host: Send + Sync + 'static {
    /// 执行名为 `tool` 的工具。`Err` 的文字会作为工具错误返回给代理,
    /// 让它知道哪里不对、可以怎么改。
    fn call(&self, tool: &str, args: &serde_json::Value) -> Result<Vec<Content>, String>;
}
