//! 脚本算法列表与自测 MCP 工具。
//!
//! 创建、删除与重载属于写操作，只在界面提供；MCP 保持只读。

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BoxFuture, McpBackend};

/// `test_algorithm` 参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestAlgorithmArgs {
    /// 脚本算法 id。
    pub algorithm_id: String,
    /// 输入帧 HEX。
    pub data_hex: String,
    /// 参数名到取值的映射；密钥类参数不会出现在响应中。
    #[serde(default)]
    pub params: Option<Map<String, Value>>,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 列举算法。
pub async fn list(backend: &dyn McpBackend) -> Result<Value, CoreError> {
    call(backend, "list_algorithms", Value::Null).await
}

/// 用 HEX 输入与参数值跑一次脚本算法。
pub async fn test(
    backend: &dyn McpBackend,
    args: TestAlgorithmArgs,
) -> Result<Value, CoreError> {
    call(
        backend,
        "test_algorithm",
        crate::tools::to_params(args)?,
    )
    .await
}
