//! 连接相关 MCP 工具的参数模型与执行入口。
//!
//! 参数名与 DESIGN 第 11 节、Tauri 第 10 节保持一致；实际状态操作由
//! 应用壳实现的后端完成。

use std::collections::BTreeMap;

use nw_core::error::CoreError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{BoxFuture, McpBackend};

/// 连接 ID 参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionIdArgs {
    /// 连接 ID，形如 `conn_1`。
    pub connection_id: String,
}

/// 连接创建参数，与 Tauri `create_connection` 一致。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct CreateConnectionArgs {
    /// 显示名称。
    pub name: String,
    /// 协议注册表键：`tcp_client` / `tcp_server` / `udp_client` / `udp_server`。
    pub protocol: String,
    /// 协议专属参数。
    pub params: Map<String, Value>,
    /// 绑定的协议包 ID。
    pub protocol_pack_id: Option<String>,
    /// 分帧配置；缺省取协议包或 RAW。
    pub framing: Option<Value>,
    /// 是否自动重连。
    pub auto_reconnect: bool,
    /// 自动重连延迟（毫秒）。
    pub reconnect_delay_ms: u64,
    /// 是否由 AI 托管。
    pub ai_managed: bool,
    /// 连接填写的变量值：名称 → 文本值；只接受协议包里「每条连接填写」的变量。
    pub vars: BTreeMap<String, String>,
    /// 定时发送：`{ templateId, intervalMs, enabled }`；可选。
    pub periodic_send: Option<Value>,
}

impl Default for CreateConnectionArgs {
    fn default() -> Self {
        Self {
            name: String::new(),
            protocol: String::new(),
            params: Map::new(),
            protocol_pack_id: None,
            framing: None,
            auto_reconnect: false,
            reconnect_delay_ms: nw_core::connection::DEFAULT_RECONNECT_DELAY_MS,
            ai_managed: false,
            vars: BTreeMap::new(),
            periodic_send: None,
        }
    }
}

/// 连接更新参数；只应用给出的字段。
///
/// 可清空字段使用 `Option<Value>` + `deserialize_some`，以区分「未给出」
/// 与显式 `null`（解绑 / 回退默认）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdateConnectionArgs {
    /// 连接 ID。
    pub connection_id: String,
    /// 显示名称。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 协议注册表键。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    /// 协议专属参数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Map<String, Value>>,
    /// 绑定的协议包 ID；`null` 表示解绑。
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub protocol_pack_id: Option<Value>,
    /// 分帧配置；`null` 表示回退默认。
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub framing: Option<Value>,
    /// 是否自动重连。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_reconnect: Option<bool>,
    /// 自动重连延迟（毫秒）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_delay_ms: Option<u64>,
    /// 是否由 AI 托管。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_managed: Option<bool>,
    /// 连接级变量：名称 → 文本值；空对象表示清空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vars: Option<BTreeMap<String, String>>,
    /// 定时发送：`{ templateId, intervalMs, enabled }`；`null` 表示清除。
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub periodic_send: Option<Value>,
}

/// 把任意 JSON（包括 `null`）反序列化为 `Some(Value)`；字段缺失时才为 `None`。
fn deserialize_some<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 列举全部连接。
pub async fn list(backend: &dyn McpBackend) -> Result<Value, CoreError> {
    call(backend, "list_connections", Value::Null).await
}

/// 创建连接（不自动启动）。
pub async fn create(
    backend: &dyn McpBackend,
    args: CreateConnectionArgs,
) -> Result<Value, CoreError> {
    call(backend, "create_connection", crate::tools::to_params(args)?).await
}

/// 更新连接配置。
pub async fn update(
    backend: &dyn McpBackend,
    args: UpdateConnectionArgs,
) -> Result<Value, CoreError> {
    call(backend, "update_connection", crate::tools::to_params(args)?).await
}

/// 删除连接（破坏性）。
pub async fn delete(backend: &dyn McpBackend, args: ConnectionIdArgs) -> Result<Value, CoreError> {
    call(backend, "delete_connection", crate::tools::to_params(args)?).await
}

/// 启动连接。
pub async fn start(backend: &dyn McpBackend, args: ConnectionIdArgs) -> Result<Value, CoreError> {
    call(backend, "start_connection", crate::tools::to_params(args)?).await
}

/// 停止连接。
pub async fn stop(backend: &dyn McpBackend, args: ConnectionIdArgs) -> Result<Value, CoreError> {
    call(backend, "stop_connection", crate::tools::to_params(args)?).await
}

/// 列出服务端已接入的客户端。
pub async fn peers(backend: &dyn McpBackend, args: ConnectionIdArgs) -> Result<Value, CoreError> {
    call(backend, "list_peers", crate::tools::to_params(args)?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_args_skip_absent_fields() {
        let value = crate::tools::to_params(UpdateConnectionArgs {
            connection_id: "conn_1".to_string(),
            ..UpdateConnectionArgs::default()
        })
        .expect("序列化更新参数");
        assert_eq!(value["connectionId"], "conn_1");
        assert!(value.get("name").is_none());
        assert!(value.get("protocolPackId").is_none());
        assert!(value.get("framing").is_none());
        assert!(value.get("vars").is_none());
        assert!(value.get("periodicSend").is_none());
    }

    #[test]
    fn connection_args_carry_periodic_send() {
        let created = crate::tools::to_params(CreateConnectionArgs {
            name: "定时连接".to_string(),
            protocol: "tcp_client".to_string(),
            periodic_send: Some(serde_json::json!({
                "templateId": "tick",
                "intervalMs": 1000,
                "enabled": true
            })),
            ..CreateConnectionArgs::default()
        })
        .expect("序列化创建参数");
        assert_eq!(created["periodicSend"]["templateId"], "tick");

        let value: Value = serde_json::from_str(
            r#"{ "connectionId": "conn_1", "periodicSend": { "templateId": "tick", "intervalMs": 2000, "enabled": false } }"#,
        )
        .expect("解析更新参数");
        let args: UpdateConnectionArgs = serde_json::from_value(value).expect("更新参数");
        let serialized = crate::tools::to_params(args).expect("重新序列化");
        assert_eq!(serialized["periodicSend"]["intervalMs"], 2000);
    }

    #[test]
    fn connection_args_carry_vars() {
        let created = crate::tools::to_params(CreateConnectionArgs {
            name: "一号枪".to_string(),
            protocol: "tcp_client".to_string(),
            vars: BTreeMap::from([("pileNo".to_string(), "A1".to_string())]),
            ..CreateConnectionArgs::default()
        })
        .expect("序列化创建参数");
        assert_eq!(created["vars"]["pileNo"], "A1");

        let value: Value =
            serde_json::from_str(r#"{ "connectionId": "conn_1", "vars": { "pileNo": "B2" } }"#)
                .expect("解析更新参数");
        let args: UpdateConnectionArgs = serde_json::from_value(value).expect("更新参数");
        let serialized = crate::tools::to_params(args).expect("重新序列化");
        assert_eq!(serialized["vars"]["pileNo"], "B2");
    }

    #[test]
    fn update_args_preserve_explicit_null_for_clearable_fields() {
        let value: Value = serde_json::from_str(
            r#"{ "connectionId": "conn_1", "protocolPackId": null, "framing": null, "periodicSend": null }"#,
        )
        .expect("解析更新参数");
        let args: UpdateConnectionArgs = serde_json::from_value(value).expect("更新参数");
        let serialized = crate::tools::to_params(args).expect("重新序列化");
        assert!(serialized["protocolPackId"].is_null());
        assert!(serialized["framing"].is_null());
        assert!(serialized["periodicSend"].is_null());
        assert!(serialized.get("name").is_none());
    }
}
