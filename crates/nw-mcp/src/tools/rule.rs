//! 规则相关 MCP 工具的参数模型与执行入口。

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BoxFuture, McpBackend};

/// 列举规则参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListRulesArgs {
    /// 连接 ID。
    pub connection_id: String,
}

/// 启停规则参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetRuleEnabledArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 规则 ID。
    pub rule_id: String,
    /// 是否启用。
    pub enabled: bool,
}

/// 规则试跑参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestRuleArgs {
    /// 协议包 ID。
    pub pack_id: String,
    /// 待试跑帧的小写 HEX。
    pub data_hex: String,
    /// 只试跑指定规则。
    pub rule_id: Option<String>,
    /// 可选连接 ID：代入该连接的变量与连接名，并校验绑定协议包与 packId 一致。
    pub connection_id: Option<String>,
    /// 可选连接变量覆盖（名称 → 字符串/数字/布尔值），优先于连接里的同名变量。
    pub vars: Option<Map<String, Value>>,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 列出规则与命中统计。
pub async fn list(backend: &dyn McpBackend, args: ListRulesArgs) -> Result<Value, CoreError> {
    call(backend, "list_rules", crate::tools::to_params(args)?).await
}

/// 设置连接级规则启用覆盖。
pub async fn set_enabled(
    backend: &dyn McpBackend,
    args: SetRuleEnabledArgs,
) -> Result<Value, CoreError> {
    call(backend, "set_rule_enabled", crate::tools::to_params(args)?).await
}

/// 按 HEX 帧试跑规则。
pub async fn test(backend: &dyn McpBackend, args: TestRuleArgs) -> Result<Value, CoreError> {
    call(backend, "test_rule", crate::tools::to_params(args)?).await
}
