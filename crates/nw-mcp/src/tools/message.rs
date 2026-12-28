//! 消息相关 MCP 工具的参数模型与执行入口。
//!
//! `send_message` 的 `origin` 由 MCP 固定为 `AI`，不向客户端暴露该参数。

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BoxFuture, McpBackend};

/// 发送消息参数，与 Tauri `send_message` 一致（不含 `origin`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct SendMessageArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 内容编码：`TEXT` / `HEX` / `BASE64`；与 `templateId` 二选一。
    pub mode: Option<String>,
    /// 手工内容；与 `templateId` 二选一。
    pub content: Option<String>,
    /// 发送目标：省略、`{ type: "PEER", peerId }`、`{ type: "ADDRESS", address }` 或 `host:port`。
    pub target: Option<Value>,
    /// 协议包模板 ID。
    pub template_id: Option<String>,
    /// 模板字段取值。
    pub values: Option<Value>,
    /// 协议包变量输入。
    pub vars: Option<Value>,
}

/// 发送并等待回复参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct SendAndWaitArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 协议包模板 ID。
    pub template_id: String,
    /// 期望的回复命令码；十进制文本，也接受 `0x` 前缀十六进制。
    pub expect_cmd: String,
    /// 等待回复的超时（毫秒），上限 300000。
    pub timeout_ms: u64,
    /// 模板字段取值。
    pub values: Option<Value>,
    /// 协议包变量输入。
    pub vars: Option<Value>,
    /// 发送目标：省略、`{ type: "PEER", peerId }`、`{ type: "ADDRESS", address }` 或 `host:port`。
    pub target: Option<Value>,
}

/// 历史消息查询参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListMessagesArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 查询条件，字段与 `MessageQuery` 一致。
    pub query: Option<Value>,
}

/// 单条消息参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 消息 ID。
    pub message_id: String,
}

/// 清空消息参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClearMessagesArgs {
    /// 连接 ID。
    pub connection_id: String,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 发送消息；来源固定为 `AI`。
pub async fn send(backend: &dyn McpBackend, args: SendMessageArgs) -> Result<Value, CoreError> {
    let mut params = crate::tools::to_params(args)?;
    if let Value::Object(map) = &mut params {
        map.insert("origin".to_string(), Value::String("AI".to_string()));
    }
    call(backend, "send_message", params).await
}

/// 发送并等待命令码匹配的回复。
pub async fn send_and_wait(
    backend: &dyn McpBackend,
    args: SendAndWaitArgs,
) -> Result<Value, CoreError> {
    call(backend, "send_and_wait", crate::tools::to_params(args)?).await
}

/// 分页查询历史消息。
pub async fn list(backend: &dyn McpBackend, args: ListMessagesArgs) -> Result<Value, CoreError> {
    call(backend, "list_messages", crate::tools::to_params(args)?).await
}

/// 获取单条消息（含拆解结果）。
pub async fn get(backend: &dyn McpBackend, args: GetMessageArgs) -> Result<Value, CoreError> {
    call(backend, "get_message", crate::tools::to_params(args)?).await
}

/// 清空连接消息缓冲（破坏性）。
pub async fn clear(backend: &dyn McpBackend, args: ClearMessagesArgs) -> Result<Value, CoreError> {
    call(backend, "clear_messages", crate::tools::to_params(args)?).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    /// 记录调用参数的后端。
    struct RecordingBackend {
        captured: Arc<Mutex<Option<Value>>>,
    }

    impl McpBackend for RecordingBackend {
        fn call<'a>(
            &'a self,
            _operation: &'a str,
            params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, CoreError>> + Send + 'a>> {
            *self.captured.lock().expect("捕获锁") = Some(params);
            Box::pin(async { Ok(Value::Null) })
        }

        fn endpoint(&self) -> String {
            "http://127.0.0.1:17890/mcp".to_string()
        }
    }

    #[tokio::test]
    async fn send_message_forces_ai_origin_and_hides_origin_param() {
        let captured = Arc::new(Mutex::new(None));
        let backend = RecordingBackend {
            captured: Arc::clone(&captured),
        };
        send(
            &backend,
            SendMessageArgs {
                connection_id: "conn_1".to_string(),
                mode: Some("HEX".to_string()),
                content: Some("AA".to_string()),
                ..SendMessageArgs::default()
            },
        )
        .await
        .expect("发送参数");
        let params = captured.lock().expect("捕获锁").clone().expect("参数");
        assert_eq!(params["origin"], "AI");
        assert_eq!(params["connectionId"], "conn_1");
    }

    #[tokio::test]
    async fn send_and_wait_params_keep_camel_case() {
        let captured = Arc::new(Mutex::new(None));
        let backend = RecordingBackend {
            captured: Arc::clone(&captured),
        };
        send_and_wait(
            &backend,
            SendAndWaitArgs {
                connection_id: "conn_1".to_string(),
                template_id: "tpl_1".to_string(),
                expect_cmd: "0x81".to_string(),
                timeout_ms: 2_000,
                ..SendAndWaitArgs::default()
            },
        )
        .await
        .expect("发送并等待参数");
        let params = captured.lock().expect("捕获锁").clone().expect("参数");
        assert_eq!(params["connectionId"], "conn_1");
        assert_eq!(params["templateId"], "tpl_1");
        assert_eq!(params["expectCmd"], "0x81");
        assert_eq!(params["timeoutMs"], 2_000);
        assert!(params.get("origin").is_none(), "发送并等待不携带 origin");
    }
}
