//! 状态、能力与事件等待 MCP 工具的参数模型与执行入口。

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BoxFuture, McpBackend};

/// 等待事件参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitEventsArgs {
    /// 上一次返回的游标；省略时从当前最新游标开始，只等待新事件。
    pub cursor: Option<u64>,
    /// 只接收这些连接的事件；省略表示全部。
    pub connection_ids: Option<Vec<String>>,
    /// 只接收这些事件类型；取值同 `EventKind`（如 `MESSAGE`、`RULE_HIT`）。
    pub kinds: Option<Vec<String>>,
    /// 等待超时（毫秒）；到期返回空列表与最新游标。
    pub timeout_ms: u64,
    /// 单次最多返回事件数，默认 100，上限 1000。
    pub limit: Option<usize>,
    /// 是否返回完整事件；默认 `false`，消息只给方向、命令码、大小与时间，
    /// 细节可用 `get_message` 单独读取。
    pub expand: Option<bool>,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 返回连接、协议包、设置、事件游标与能力。
pub async fn get_state(backend: &dyn McpBackend) -> Result<Value, CoreError> {
    call(backend, "get_state", Value::Null).await
}

/// 返回协议、分帧、字段类型、校验算法、变量类型与 MCP 端点。
pub async fn get_capabilities(backend: &dyn McpBackend) -> Result<Value, CoreError> {
    call(backend, "get_capabilities", Value::Null).await
}

/// 阻塞等待事件。
pub async fn wait_events(
    backend: &dyn McpBackend,
    args: WaitEventsArgs,
) -> Result<Value, CoreError> {
    call(backend, "wait_events", crate::tools::to_params(args)?).await
}
