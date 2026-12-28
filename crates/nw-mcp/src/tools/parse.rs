//! 拆解与组装 MCP 工具的参数模型与执行入口。

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BoxFuture, McpBackend};

/// 离线拆解参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ParseFrameArgs {
    /// 协议包 ID。
    pub pack_id: String,
    /// 指定布局 ID；省略时按布局顺序自动匹配。
    pub layout_id: Option<String>,
    /// 方向：`RX`（默认）/ `TX` / `SYSTEM`。
    pub direction: Option<String>,
    /// 待拆解报文的小写 HEX。
    pub data_hex: String,
}

/// 组装参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuildFrameArgs {
    /// 协议包 ID。
    pub pack_id: String,
    /// 指定布局 ID；与 `templateId` 至少给出一个。
    pub layout_id: Option<String>,
    /// 模板 ID。
    pub template_id: Option<String>,
    /// 字段显式取值；省略时视为空对象。
    #[serde(default)]
    pub values: Map<String, Value>,
    /// 协议包变量输入。
    pub vars: Option<Map<String, Value>>,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 离线拆解报文。
pub async fn parse(backend: &dyn McpBackend, args: ParseFrameArgs) -> Result<Value, CoreError> {
    call(backend, "parse_frame", crate::tools::to_params(args)?).await
}

/// 按布局或模板组装报文。
pub async fn build(backend: &dyn McpBackend, args: BuildFrameArgs) -> Result<Value, CoreError> {
    call(backend, "build_frame", crate::tools::to_params(args)?).await
}
