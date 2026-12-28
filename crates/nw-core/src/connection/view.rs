//! 连接视图模型。
//!
//! `ConnectionStatus`、`ConnectionStats` 与 `ConnectionView` 的字段与
//! DESIGN 6.2 一致；`ConnectionState` 复用传输层定义，不重复声明。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::CoreError;
use crate::transport::ConnectionState;
use crate::vars::VariableDef;

use super::config::{ConnectionConfig, PeriodicManual, PeriodicTask};

/// 连接断开原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DisconnectReason {
    /// 本端主动关闭。
    LocalClose,
    /// 对端关闭或连接异常中断。
    RemoteClose,
    /// 发送失败导致连接中断。
    SendFailed,
    /// 连接尚未建立成功即失败（例如拒绝连接或端口占用）。
    ConnectFailed,
}

/// 连接状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStatus {
    /// 当前状态。
    pub state: ConnectionState,
    /// 最近一次错误。
    pub last_error: Option<CoreError>,
    /// 本地地址。
    pub local_address: Option<String>,
    /// 远端地址。
    pub remote_address: Option<String>,
    /// 连接建立时间（毫秒时间戳）。
    pub connected_at: Option<i64>,
    /// 最近一次断开时间（毫秒时间戳）。
    #[serde(default)]
    pub last_disconnected_at: Option<i64>,
    /// 最近一次断开原因。
    #[serde(default)]
    pub disconnect_reason: Option<DisconnectReason>,
}

impl Default for ConnectionStatus {
    fn default() -> Self {
        Self {
            state: ConnectionState::Idle,
            last_error: None,
            local_address: None,
            remote_address: None,
            connected_at: None,
            last_disconnected_at: None,
            disconnect_reason: None,
        }
    }
}

/// 连接统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStats {
    /// 接收字节数。
    pub rx_bytes: u64,
    /// 发送字节数。
    pub tx_bytes: u64,
    /// 接收消息数。
    pub rx_messages: u64,
    /// 发送消息数。
    pub tx_messages: u64,
    /// 已运行时长（毫秒）。
    pub uptime_ms: u64,
}

/// 单条定时任务的运行状态。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicTaskState {
    /// 是否正在按间隔运行。
    pub running: bool,
    /// 是否因当前没有已接入的 peer 而等待（不算错误，连接有 peer 后按间隔发送）。
    #[serde(default)]
    pub waiting_for_peer: bool,
    /// 最近一次成功发送时间（毫秒时间戳）。
    pub last_sent_at: Option<i64>,
    /// 最近一次失败原因；失败后任务停止运行。
    pub last_error: Option<CoreError>,
}

/// 全局定时任务视图：任务配置、所属连接与运行状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicTaskView {
    /// 任务 ID。
    pub id: String,
    /// 所属连接 ID。
    pub connection_id: String,
    /// 所属连接名称。
    pub connection_name: String,
    /// 是否启用。
    pub enabled: bool,
    /// 发送间隔（毫秒）。
    pub interval_ms: u64,
    /// 模板 ID；手工内容时为空。
    pub template_id: String,
    /// 模板字段显式取值。
    pub values: Option<Map<String, Value>>,
    /// 变量显式取值。
    pub vars: Option<BTreeMap<String, Value>>,
    /// 手工内容。
    pub manual: Option<PeriodicManual>,
    /// 目标 peer ID；缺省为默认目标。
    pub target: Option<String>,
    /// 是否正在运行。
    pub running: bool,
    /// 运行中但当前没有可发送的 peer，正在等待接入。
    #[serde(default)]
    pub waiting_for_peer: bool,
    /// 最近一次成功发送时间。
    pub last_sent_at: Option<i64>,
    /// 最近一次失败原因。
    pub last_error: Option<CoreError>,
}

impl PeriodicTaskView {
    /// 由任务配置、所属连接与运行状态构造视图。
    pub fn new(
        connection_id: &str,
        connection_name: &str,
        task: &PeriodicTask,
        state: PeriodicTaskState,
    ) -> Self {
        Self {
            id: task.id.clone(),
            connection_id: connection_id.to_string(),
            connection_name: connection_name.to_string(),
            enabled: task.enabled,
            interval_ms: task.interval_ms,
            template_id: task.template_id.clone(),
            values: task.values.clone(),
            vars: task.vars.clone(),
            manual: task.manual.clone(),
            target: task.target.clone(),
            running: state.running,
            waiting_for_peer: state.waiting_for_peer,
            last_sent_at: state.last_sent_at,
            last_error: state.last_error,
        }
    }
}

/// 连接视图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    /// 连接 ID，与 `config.id` 相同。
    pub connection_id: String,
    /// 连接配置。
    pub config: ConnectionConfig,
    /// 运行状态。
    pub status: ConnectionStatus,
    /// 收发统计。
    pub stats: ConnectionStats,
    /// 绑定协议包 ID。
    pub pack_id: Option<String>,
    /// 绑定协议包名称。
    pub pack_name: Option<String>,
    /// 绑定协议包里「每条连接填写」的变量清单。
    #[serde(default)]
    pub connection_variables: Vec<VariableDef>,
}

impl ConnectionView {
    /// 由配置、状态与统计组装视图。
    pub fn new(config: ConnectionConfig, status: ConnectionStatus, stats: ConnectionStats) -> Self {
        let connection_id = config.id.clone();
        let pack_id = config.protocol_pack_id.clone();
        Self {
            connection_id,
            config,
            status,
            stats,
            pack_id,
            pack_name: None,
            connection_variables: Vec::new(),
        }
    }

    /// 补充绑定协议包名称与可填变量清单。
    pub fn with_pack(
        mut self,
        pack_name: Option<String>,
        connection_variables: Vec<VariableDef>,
    ) -> Self {
        self.pack_name = pack_name;
        self.connection_variables = connection_variables;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::config::ConnectionDraft;

    #[test]
    fn view_defaults_to_idle_and_zero_stats() {
        let config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        let view = ConnectionView::new(
            config,
            ConnectionStatus::default(),
            ConnectionStats::default(),
        );
        assert_eq!(view.status.state, ConnectionState::Idle);
        assert_eq!(view.stats.rx_bytes, 0);
        assert_eq!(view.pack_id, None);
        assert_eq!(view.pack_name, None);
        assert_eq!(view.connection_id, view.config.id);

        let value = serde_json::to_value(&view).expect("序列化视图");
        assert_eq!(value["status"]["state"], "IDLE");
        assert_eq!(value["stats"]["uptimeMs"], 0);
        assert_eq!(value["connectionId"], "conn_1");
        assert_eq!(value["connectionId"], value["config"]["id"]);
    }
}
