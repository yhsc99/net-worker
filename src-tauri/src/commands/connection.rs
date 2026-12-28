//! 连接相关命令。
//!
//! 对应 DESIGN 第 10 节的 `list_connections`、`create_connection`、
//! `update_connection`、`delete_connection`、`start_connection`、
//! `stop_connection` 与 `list_peers`。

use std::collections::BTreeMap;

use nw_core::connection::{
    ConnectionConfig, ConnectionDraft, ConnectionView, Peer, PeriodicSend, PeriodicTask,
    PeriodicTaskView, DEFAULT_RECONNECT_DELAY_MS,
};
use nw_core::error::CoreError;
use nw_core::framing::FramingConfig;
use serde_json::{Map, Value};
use tauri::{AppHandle, State};

use crate::events::{data_action, data_category, data_source, emit_data_changed};
use crate::state::AppState;

use super::required;

/// 列出全部连接视图。
#[tauri::command]
pub fn list_connections(state: State<'_, AppState>) -> Result<Vec<ConnectionView>, CoreError> {
    state.manager.list()
}

/// 创建连接（不自动启动）。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn create_connection(
    state: State<'_, AppState>,
    app: AppHandle,
    name: Option<String>,
    protocol: Option<String>,
    params: Option<Map<String, Value>>,
    protocol_pack_id: Option<String>,
    framing: Option<FramingConfig>,
    auto_reconnect: Option<bool>,
    reconnect_delay_ms: Option<u64>,
    ai_managed: Option<bool>,
    vars: Option<BTreeMap<String, String>>,
    periodic_send: Option<PeriodicSend>,
) -> Result<ConnectionView, CoreError> {
    let draft = ConnectionDraft {
        name: required(name, "name")?,
        protocol: required(protocol, "protocol")?,
        params: required(params, "params")?,
        protocol_pack_id,
        framing,
        auto_reconnect: auto_reconnect.unwrap_or(false),
        reconnect_delay_ms: reconnect_delay_ms.unwrap_or(DEFAULT_RECONNECT_DELAY_MS),
        ai_managed: ai_managed.unwrap_or(false),
        vars: vars.unwrap_or_default(),
        periodic_send,
    };
    let manager = state.manager.clone();
    let view = manager.create(draft).await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::CREATED,
        data_source::UI,
        Some(view.config.id.clone()),
    );
    Ok(view)
}

/// 更新连接可改字段；未提供的字段保持原值。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn update_connection(
    state: State<'_, AppState>,
    app: AppHandle,
    connection_id: Option<String>,
    name: Option<String>,
    protocol: Option<String>,
    params: Option<Map<String, Value>>,
    protocol_pack_id: Option<String>,
    framing: Option<FramingConfig>,
    auto_reconnect: Option<bool>,
    reconnect_delay_ms: Option<u64>,
    ai_managed: Option<bool>,
    vars: Option<BTreeMap<String, String>>,
    periodic_send: Option<PeriodicSend>,
) -> Result<ConnectionView, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let manager = state.manager.clone();
    let existing = manager.get(&connection_id)?;
    let config = merge_config(
        existing.config,
        name,
        protocol,
        params,
        protocol_pack_id,
        framing,
        auto_reconnect,
        reconnect_delay_ms,
        ai_managed,
        vars,
        periodic_send,
    );
    let view = manager.update(&connection_id, config).await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::UPDATED,
        data_source::UI,
        Some(connection_id),
    );
    Ok(view)
}

/// 列出全部连接的定时任务与运行状态。
#[tauri::command]
pub fn list_periodic_tasks(
    state: State<'_, AppState>,
) -> Result<Vec<PeriodicTaskView>, CoreError> {
    state.manager.list_periodic_tasks()
}

/// 新建或更新定时任务；任务 ID 为空时由后端生成。
#[tauri::command]
pub async fn save_periodic_task(
    state: State<'_, AppState>,
    app: AppHandle,
    connection_id: Option<String>,
    task: Option<PeriodicTask>,
) -> Result<PeriodicTaskView, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let task = task.ok_or_else(|| CoreError::invalid_argument("缺少参数：task"))?;
    let view = state
        .manager
        .save_periodic_task(&connection_id, task)
        .await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::UPDATED,
        data_source::UI,
        Some(connection_id),
    );
    Ok(view)
}

/// 删除指定定时任务。
#[tauri::command]
pub async fn delete_periodic_task(
    state: State<'_, AppState>,
    app: AppHandle,
    connection_id: Option<String>,
    task_id: Option<String>,
) -> Result<(), CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let task_id = required(task_id, "taskId")?;
    state
        .manager
        .delete_periodic_task(&connection_id, &task_id)
        .await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::UPDATED,
        data_source::UI,
        Some(connection_id),
    );
    Ok(())
}

/// 启用或停用指定定时任务。
#[tauri::command]
pub async fn set_periodic_task_enabled(
    state: State<'_, AppState>,
    app: AppHandle,
    connection_id: Option<String>,
    task_id: Option<String>,
    enabled: Option<bool>,
) -> Result<PeriodicTaskView, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let task_id = required(task_id, "taskId")?;
    let enabled = enabled.ok_or_else(|| CoreError::invalid_argument("缺少参数：enabled"))?;
    let view = state
        .manager
        .set_periodic_task_enabled(&connection_id, &task_id, enabled)
        .await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::UPDATED,
        data_source::UI,
        Some(connection_id),
    );
    Ok(view)
}

/// 删除连接；运行中的连接会先停止。
#[tauri::command]
pub async fn delete_connection(
    state: State<'_, AppState>,
    app: AppHandle,
    connection_id: Option<String>,
) -> Result<(), CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    state.manager.delete(&connection_id).await?;
    emit_data_changed(
        &app,
        data_category::CONNECTIONS,
        data_action::DELETED,
        data_source::UI,
        Some(connection_id),
    );
    Ok(())
}

/// 启动连接。
#[tauri::command]
pub async fn start_connection(
    state: State<'_, AppState>,
    connection_id: Option<String>,
) -> Result<ConnectionView, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    state.manager.start(&connection_id).await
}

/// 停止连接。
#[tauri::command]
pub async fn stop_connection(
    state: State<'_, AppState>,
    connection_id: Option<String>,
) -> Result<ConnectionView, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    state.manager.stop(&connection_id).await
}

/// 列出连接当前 peer。
#[tauri::command]
pub fn list_peers(
    state: State<'_, AppState>,
    connection_id: Option<String>,
) -> Result<Vec<Peer>, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    state.manager.peers(&connection_id)
}

/// 设置服务端连接指定 peer 的客户端参数，返回更新后的 peer 并推送 `PEER_LIST`。
#[tauri::command]
pub fn set_peer_vars(
    state: State<'_, AppState>,
    connection_id: Option<String>,
    peer_id: Option<String>,
    vars: Option<BTreeMap<String, String>>,
) -> Result<Peer, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let peer_id = required(peer_id, "peerId")?;
    state
        .manager
        .set_peer_vars(&connection_id, &peer_id, vars.unwrap_or_default())
}

/// 把命令入参合并进已有连接配置；ID、创建时间与规则覆盖保持不变。
#[allow(clippy::too_many_arguments)]
fn merge_config(
    mut config: ConnectionConfig,
    name: Option<String>,
    protocol: Option<String>,
    params: Option<Map<String, Value>>,
    protocol_pack_id: Option<String>,
    framing: Option<FramingConfig>,
    auto_reconnect: Option<bool>,
    reconnect_delay_ms: Option<u64>,
    ai_managed: Option<bool>,
    vars: Option<BTreeMap<String, String>>,
    periodic_send: Option<PeriodicSend>,
) -> ConnectionConfig {
    if let Some(name) = name {
        config.name = name;
    }
    if let Some(protocol) = protocol {
        config.protocol = protocol;
    }
    if let Some(params) = params {
        config.params = params;
    }
    if let Some(protocol_pack_id) = protocol_pack_id {
        config.protocol_pack_id = Some(protocol_pack_id);
    }
    if let Some(framing) = framing {
        config.framing = Some(framing);
    }
    if let Some(auto_reconnect) = auto_reconnect {
        config.auto_reconnect = auto_reconnect;
    }
    if let Some(reconnect_delay_ms) = reconnect_delay_ms {
        config.reconnect_delay_ms = reconnect_delay_ms;
    }
    if let Some(ai_managed) = ai_managed {
        config.ai_managed = ai_managed;
    }
    if let Some(vars) = vars {
        config.vars = vars;
    }
    if let Some(periodic_send) = periodic_send {
        config.apply_legacy_periodic_send(periodic_send);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_config() -> ConnectionConfig {
        let mut params = Map::new();
        params.insert("host".to_string(), json!("127.0.0.1"));
        params.insert("port".to_string(), json!(9_000));
        ConnectionDraft {
            name: "原连接".to_string(),
            protocol: "tcp_client".to_string(),
            params,
            ..ConnectionDraft::default()
        }
        .into_config("conn_1".to_string(), 1)
    }

    #[test]
    fn merge_config_keeps_unset_fields() {
        let config = merge_config(
            sample_config(),
            Some("新名称".to_string()),
            None,
            None,
            None,
            None,
            Some(true),
            Some(1_500),
            None,
            Some(BTreeMap::from([("pileNo".to_string(), "A1".to_string())])),
            Some(PeriodicSend {
                template_id: "tick".to_string(),
                interval_ms: 1_000,
                enabled: false,
                values: None,
                vars: None,
                manual: None,
            }),
        );
        assert_eq!(config.id, "conn_1");
        assert_eq!(config.created_at, 1);
        assert_eq!(config.name, "新名称");
        assert_eq!(config.protocol, "tcp_client");
        assert_eq!(config.params["port"], json!(9_000));
        assert!(config.auto_reconnect);
        assert_eq!(config.reconnect_delay_ms, 1_500);
        assert!(!config.ai_managed);
        assert_eq!(config.vars["pileNo"], "A1");
        let periodic = config.periodic_send.as_ref().expect("定时发送");
        assert_eq!(periodic.template_id, "tick");
        assert!(!periodic.enabled);
    }
}
