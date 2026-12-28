//! net-worker 的 MCP server 库。
//!
//! 通过 MCP 协议向 AI 客户端开放连接、消息、协议包与规则等能力，
//! 依赖 `nw-core` 的公共模型，不反向被核心库依赖。
//!
//! 传输层：
//! - stdio：`NwMcpServer::serve_stdio()`；
//! - 本机 Streamable HTTP：由 [`http::start`] 绑定 `127.0.0.1`；
//! - `--mcp-stdio` 桥接：由应用壳调用 [`bridge`] 转发到运行实例。

use std::future::Future;
use std::pin::Pin;

use nw_core::error::CoreError;
use serde_json::Value;

pub mod bridge;
pub mod error;
pub mod http;
pub mod resources;
pub mod server;
pub mod tools;

/// 后端调用返回的装箱 Future。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// MCP 工具的执行后端。
///
/// 由应用壳（`src-tauri/src/mcp.rs`）基于共享状态实现；`nw-mcp` 只负责
/// MCP 协议、参数模型与结果封装，不依赖 Tauri。
pub trait McpBackend: Send + Sync {
    /// 调用一个后端操作；`operation` 与工具名一致，`params` 为 camelCase JSON。
    fn call<'a>(
        &'a self,
        operation: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, CoreError>>;

    /// 返回本机 Streamable HTTP 端点，例如 `http://127.0.0.1:17890/mcp`。
    fn endpoint(&self) -> String;
}

/// DESIGN 第 11 节约定的全部工具名。
pub const TOOL_NAMES: &[&str] = &[
    "list_connections",
    "create_connection",
    "update_connection",
    "delete_connection",
    "start_connection",
    "stop_connection",
    "list_peers",
    "send_message",
    "send_and_wait",
    "list_messages",
    "get_message",
    "clear_messages",
    "parse_frame",
    "build_frame",
    "list_templates",
    "list_packs",
    "get_pack",
    "validate_pack",
    "import_pack",
    "export_pack",
    "save_pack",
    "delete_pack",
    "suggest_pack_from_samples",
    "list_rules",
    "set_rule_enabled",
    "test_rule",
    "get_state",
    "wait_events",
    "get_capabilities",
    "list_algorithms",
    "test_algorithm",
];

/// 破坏性工具名；描述中必须标注。
pub const DESTRUCTIVE_TOOLS: &[&str] = &["delete_connection", "clear_messages", "delete_pack"];

pub use server::NwMcpServer;
