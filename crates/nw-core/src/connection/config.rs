//! 连接配置模型。
//!
//! 字段与 DESIGN 6.2 一致；`ConnectionDraft` 是创建连接时的入参模型，
//! 由管理器补齐 ID 与创建时间。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::CoreError;
use crate::framing::{create_framer, FramingConfig};
use crate::ids;
use crate::message::SendMode;

/// 自动重连默认延迟（毫秒）。
pub const DEFAULT_RECONNECT_DELAY_MS: u64 = 3_000;

/// 定时发送的最小间隔（毫秒），避免发送过于频繁打爆对端。
pub const MIN_PERIODIC_INTERVAL_MS: u64 = 1_000;

/// 定时发送的手工内容。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicManual {
    /// 内容编码方式。
    pub mode: SendMode,
    /// 编码前内容。
    pub content: String,
}

/// 连接级定时发送设置。
///
/// 连接启动后按间隔自动发送指定模板或手工内容；停止连接即停止发送，重连成功后恢复。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicSend {
    /// 要发送的模板 ID，必须属于连接绑定的协议包；手工内容时为空。
    #[serde(default)]
    pub template_id: String,
    /// 发送间隔（毫秒），不得小于 [`MIN_PERIODIC_INTERVAL_MS`]。
    pub interval_ms: u64,
    /// 是否启用；关闭时保留设置但不发送。
    #[serde(default)]
    pub enabled: bool,
    /// 模板字段显式取值；缺省沿用模板默认值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Map<String, Value>>,
    /// 发送时输入类变量的显式取值；缺省使用变量默认值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vars: Option<BTreeMap<String, Value>>,
    /// 手工内容；给出时按手工内容发送，不再组装模板。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<PeriodicManual>,
}

/// 单条规则的连接级覆盖。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleOverride {
    /// 是否启用；空缺表示沿用协议包设置。
    pub enabled: Option<bool>,
}

/// 旧版单条定时任务的稳定迁移 ID。
pub fn legacy_periodic_task_id(connection_id: &str) -> String {
    format!("{connection_id}_legacy_task")
}

/// 连接下的一条定时任务。
///
/// 同一连接可有多条任务，各自独立间隔与启停；模板与手工内容二选一。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodicTask {
    /// 任务 ID；为空时由 `ids::next_periodic_task_id` 生成。
    #[serde(default)]
    pub id: String,
    /// 是否启用。
    #[serde(default)]
    pub enabled: bool,
    /// 发送间隔（毫秒），不得小于 [`MIN_PERIODIC_INTERVAL_MS`]。
    pub interval_ms: u64,
    /// 要发送的模板 ID；手工内容时为空。
    #[serde(default)]
    pub template_id: String,
    /// 模板字段显式取值；缺省沿用模板默认值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Map<String, Value>>,
    /// 发送时输入类变量的显式取值；缺省使用变量默认值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vars: Option<BTreeMap<String, Value>>,
    /// 手工内容；给出时不再走模板。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<PeriodicManual>,
    /// 发送目标 peer ID；缺省为默认目标（服务端为广播）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

impl PeriodicTask {
    /// 从旧版单条定时发送迁移为任务。
    pub fn from_legacy(id: impl Into<String>, legacy: &PeriodicSend) -> Self {
        Self {
            id: id.into(),
            enabled: legacy.enabled,
            interval_ms: legacy.interval_ms,
            template_id: legacy.template_id.clone(),
            values: legacy.values.clone(),
            vars: legacy.vars.clone(),
            manual: legacy.manual.clone(),
            target: None,
        }
    }

    /// 转换为旧版字段镜像，供旧客户端读取。
    pub fn to_legacy(&self) -> PeriodicSend {
        PeriodicSend {
            template_id: self.template_id.clone(),
            interval_ms: self.interval_ms,
            enabled: self.enabled,
            values: self.values.clone(),
            vars: self.vars.clone(),
            manual: self.manual.clone(),
        }
    }

    /// 校验任务字段。
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::invalid_argument("定时任务 ID 不能为空"));
        }
        if let Some(manual) = &self.manual {
            if manual.content.trim().is_empty() {
                return Err(CoreError::invalid_argument("定时发送内容不能为空"));
            }
        } else if self.template_id.trim().is_empty() {
            return Err(CoreError::invalid_argument(
                "定时发送需要先选择要发送的模板",
            ));
        }
        if self.interval_ms < MIN_PERIODIC_INTERVAL_MS {
            return Err(CoreError::invalid_argument(format!(
                "定时发送间隔不能小于 {} 秒，避免发送过于频繁",
                MIN_PERIODIC_INTERVAL_MS / 1_000
            )));
        }
        Ok(())
    }
}

/// 连接配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionConfig {
    /// 连接 ID，形如 `conn_1`。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 协议注册表键。
    pub protocol: String,
    /// 协议专属参数。
    pub params: Map<String, Value>,
    /// 绑定的协议包 ID。
    pub protocol_pack_id: Option<String>,
    /// 分帧配置；缺省为 RAW。
    pub framing: Option<FramingConfig>,
    /// 是否自动重连。
    pub auto_reconnect: bool,
    /// 自动重连延迟（毫秒）。
    pub reconnect_delay_ms: u64,
    /// 是否由 AI 托管（托管时不触发自动回复规则）。
    pub ai_managed: bool,
    /// 连接填写的变量值：名称 → 文本值，仅用于「每条连接填写」变量。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vars: BTreeMap<String, String>,
    /// 连接级定时发送旧字段镜像；缺省表示不启用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub periodic_send: Option<PeriodicSend>,
    /// 连接下的多条定时任务；旧数据加载时自动迁移。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub periodic_tasks: Vec<PeriodicTask>,
    /// 规则连接级覆盖。
    pub rule_overrides: BTreeMap<String, RuleOverride>,
    /// 创建时间（毫秒时间戳）。
    pub created_at: i64,
}

impl ConnectionConfig {
    /// 校验配置；名称、协议、分帧参数非法时返回 `INVALID_ARGUMENT`。
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.id.trim().is_empty() {
            return Err(CoreError::invalid_argument("连接 ID 不能为空"));
        }
        if self.name.trim().is_empty() {
            return Err(CoreError::invalid_argument("连接名称不能为空"));
        }
        if self.protocol.trim().is_empty() {
            return Err(CoreError::invalid_argument("协议不能为空"));
        }
        if let Some(framing) = &self.framing {
            create_framer(framing)?;
        }
        self.validate_legacy_periodic()?;
        let mut seen = std::collections::BTreeSet::new();
        for task in &self.periodic_tasks {
            task.validate()?;
            if !seen.insert(task.id.as_str()) {
                return Err(CoreError::invalid_argument(format!(
                    "定时任务 ID 重复：{}",
                    task.id
                )));
            }
        }
        Ok(())
    }

    /// 校验旧版单条定时字段（若存在）。
    fn validate_legacy_periodic(&self) -> Result<(), CoreError> {
        let Some(periodic) = &self.periodic_send else {
            return Ok(());
        };
        if let Some(manual) = &periodic.manual {
            if manual.content.trim().is_empty() {
                return Err(CoreError::invalid_argument("定时发送内容不能为空"));
            }
        } else if periodic.template_id.trim().is_empty() {
            return Err(CoreError::invalid_argument(
                "定时发送需要先选择要发送的模板",
            ));
        }
        if periodic.interval_ms < MIN_PERIODIC_INTERVAL_MS {
            return Err(CoreError::invalid_argument(format!(
                "定时发送间隔不能小于 {} 秒，避免发送过于频繁",
                MIN_PERIODIC_INTERVAL_MS / 1_000
            )));
        }
        Ok(())
    }

    /// 把旧单条定时配置迁移为一条任务，并同步旧字段镜像。
    ///
    /// 旧数据只在任务数组为空时生成稳定 ID 的兼容任务；镜像始终取第一条任务，
    /// 保证旧客户端仍可读取 `periodicSend`。
    pub fn normalize_periodic(&mut self) {
        if self.periodic_tasks.is_empty() {
            if let Some(legacy) = &self.periodic_send {
                self.periodic_tasks.push(PeriodicTask::from_legacy(
                    legacy_periodic_task_id(&self.id),
                    legacy,
                ));
            }
        }
        self.periodic_send = self.periodic_tasks.first().map(PeriodicTask::to_legacy);
    }

    /// 把旧版 `periodicSend` 写入第一条兼容任务（没有则新建）。
    pub fn apply_legacy_periodic_send(&mut self, legacy: PeriodicSend) {
        if let Some(first) = self.periodic_tasks.first_mut() {
            let id = first.id.clone();
            *first = PeriodicTask::from_legacy(id, &legacy);
        } else {
            self.periodic_tasks.push(PeriodicTask::from_legacy(
                legacy_periodic_task_id(&self.id),
                &legacy,
            ));
        }
        self.normalize_periodic();
    }

    /// 清除第一条兼容任务（旧 `periodicSend=null` 语义）。
    pub fn clear_legacy_periodic_send(&mut self) {
        if !self.periodic_tasks.is_empty() {
            self.periodic_tasks.remove(0);
        }
        self.periodic_send = None;
        self.normalize_periodic();
    }

    /// 生成新任务 ID；与已有任务冲突时继续递增。
    pub fn next_task_id(&self) -> String {
        loop {
            let id = ids::next_periodic_task_id();
            if !self.periodic_tasks.iter().any(|task| task.id == id) {
                return id;
            }
        }
    }
}

/// 创建连接的入参。
///
/// 未给出的可选字段使用默认值；ID 与创建时间由 [`ConnectionManager`] 补齐。
///
/// [`ConnectionManager`]: super::ConnectionManager
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectionDraft {
    /// 显示名称。
    pub name: String,
    /// 协议注册表键。
    pub protocol: String,
    /// 协议专属参数。
    pub params: Map<String, Value>,
    /// 绑定的协议包 ID。
    pub protocol_pack_id: Option<String>,
    /// 分帧配置。
    pub framing: Option<FramingConfig>,
    /// 是否自动重连。
    pub auto_reconnect: bool,
    /// 自动重连延迟（毫秒）。
    pub reconnect_delay_ms: u64,
    /// 是否由 AI 托管。
    pub ai_managed: bool,
    /// 连接级变量：名称 → 文本值。
    pub vars: BTreeMap<String, String>,
    /// 连接级定时发送；缺省表示不启用。
    pub periodic_send: Option<PeriodicSend>,
}

impl Default for ConnectionDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            protocol: String::new(),
            params: Map::new(),
            protocol_pack_id: None,
            framing: None,
            auto_reconnect: false,
            reconnect_delay_ms: DEFAULT_RECONNECT_DELAY_MS,
            ai_managed: false,
            vars: BTreeMap::new(),
            periodic_send: None,
        }
    }
}

impl ConnectionDraft {
    /// 补齐 ID、创建时间与默认覆盖表，转换为持久化配置。
    pub fn into_config(self, id: String, created_at: i64) -> ConnectionConfig {
        let mut config = ConnectionConfig {
            id,
            name: self.name.trim().to_string(),
            protocol: self.protocol.trim().to_string(),
            params: self.params,
            protocol_pack_id: self.protocol_pack_id,
            framing: self.framing,
            auto_reconnect: self.auto_reconnect,
            reconnect_delay_ms: self.reconnect_delay_ms,
            ai_managed: self.ai_managed,
            vars: self.vars,
            periodic_send: self.periodic_send,
            periodic_tasks: Vec::new(),
            rule_overrides: BTreeMap::new(),
            created_at,
        };
        config.normalize_periodic();
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draft_defaults_and_conversion() {
        let draft = ConnectionDraft {
            name: "  测试连接  ".to_string(),
            protocol: " tcp_client ".to_string(),
            ..ConnectionDraft::default()
        };
        let config = draft.into_config("conn_9".to_string(), 123);
        assert_eq!(config.id, "conn_9");
        assert_eq!(config.name, "测试连接");
        assert_eq!(config.protocol, "tcp_client");
        assert_eq!(config.reconnect_delay_ms, DEFAULT_RECONNECT_DELAY_MS);
        assert_eq!(config.created_at, 123);
        assert!(config.rule_overrides.is_empty());
        assert!(config.vars.is_empty());
    }

    #[test]
    fn config_serializes_with_camel_case() {
        let config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        let value = serde_json::to_value(&config).expect("序列化配置");
        assert_eq!(value["protocolPackId"], Value::Null);
        assert_eq!(value["autoReconnect"], false);
        assert_eq!(value["reconnectDelayMs"], 3_000);
        assert_eq!(value["aiManaged"], false);
        assert!(value["ruleOverrides"].is_object());
        assert!(value.get("vars").is_none());
        assert!(value.get("periodicSend").is_none());
    }

    #[test]
    fn periodic_send_round_trips_and_respects_interval_floor() {
        let mut config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        config.periodic_send = Some(PeriodicSend {
            template_id: "tick".to_string(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            enabled: true,
            values: None,
            vars: None,
            manual: None,
        });

        let text = serde_json::to_string(&config).expect("序列化配置");
        assert!(text.contains("\"periodicSend\":{\"templateId\":\"tick\",\"intervalMs\":1000,\"enabled\":true}"));
        let restored: ConnectionConfig = serde_json::from_str(&text).expect("反序列化配置");
        assert_eq!(restored, config);

        let mut manual = config.clone();
        manual.name = "手工定时".to_string();
        manual.protocol = "tcp_client".to_string();
        manual.periodic_send = Some(PeriodicSend {
            template_id: String::new(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            enabled: true,
            values: None,
            vars: None,
            manual: Some(PeriodicManual {
                mode: SendMode::Hex,
                content: "0102".to_string(),
            }),
        });
        assert!(manual.validate().is_ok());
        let restored: ConnectionConfig =
            serde_json::from_str(&serde_json::to_string(&manual).expect("序列化手工定时"))
                .expect("反序列化手工定时");
        assert_eq!(restored, manual);

        let mut too_fast = config.clone();
        too_fast.periodic_send = Some(PeriodicSend {
            template_id: "tick".to_string(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS - 1,
            enabled: true,
            values: None,
            vars: None,
            manual: None,
        });
        assert!(too_fast.validate().is_err());

        let mut no_template = config;
        no_template.periodic_send = Some(PeriodicSend {
            template_id: "  ".to_string(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            enabled: true,
            values: None,
            vars: None,
            manual: None,
        });
        assert!(no_template.validate().is_err());
    }

    #[test]
    fn legacy_config_without_vars_deserializes() {
        let value = json!({
            "id": "conn_1",
            "name": "旧连接",
            "protocol": "tcp_client",
            "params": { "host": "127.0.0.1", "port": 9000 },
            "protocolPackId": null,
            "framing": null,
            "autoReconnect": false,
            "reconnectDelayMs": 3000,
            "aiManaged": false,
            "ruleOverrides": {},
            "createdAt": 1
        });
        let config: ConnectionConfig = serde_json::from_value(value).expect("兼容旧配置");
        assert!(config.vars.is_empty());
        assert!(config.periodic_send.is_none());
        assert_eq!(config.name, "旧连接");
    }

    #[test]
    fn config_with_vars_round_trips() {
        let mut config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        config.vars.insert("pileNo".to_string(), "A1".to_string());
        config.vars.insert("gunNo".to_string(), "02".to_string());

        let text = serde_json::to_string(&config).expect("序列化配置");
        assert!(text.contains("\"vars\":{\"gunNo\":\"02\",\"pileNo\":\"A1\"}"));
        let restored: ConnectionConfig = serde_json::from_str(&text).expect("反序列化配置");
        assert_eq!(restored, config);

        let value = serde_json::to_value(&restored).expect("序列化配置值");
        assert_eq!(value["vars"]["pileNo"], "A1");
        assert_eq!(value["vars"]["gunNo"], "02");
    }

    #[test]
    fn invalid_config_is_rejected() {
        let config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        let error = config.validate().expect_err("空名称应失败");
        assert_eq!(error.code, crate::error::ErrorCode::InvalidArgument);

        let mut with_bad_framing = ConnectionDraft {
            name: "a".to_string(),
            protocol: "tcp_client".to_string(),
            framing: Some(FramingConfig {
                kind: "LINE".to_string(),
                params: json!({ "delimiterHex": "" }),
            }),
            ..ConnectionDraft::default()
        }
        .into_config("conn_2".to_string(), 2);
        assert!(with_bad_framing.validate().is_err());
        with_bad_framing.framing = None;
        assert!(with_bad_framing.validate().is_ok());
    }

    #[test]
    fn legacy_periodic_send_migrates_to_stable_task() {
        let value = json!({
            "id": "conn_1",
            "name": "旧定时",
            "protocol": "tcp_client",
            "params": { "host": "127.0.0.1", "port": 9000 },
            "protocolPackId": null,
            "framing": null,
            "autoReconnect": false,
            "reconnectDelayMs": 3000,
            "aiManaged": false,
            "periodicSend": { "templateId": "tick", "intervalMs": 2000, "enabled": true },
            "ruleOverrides": {},
            "createdAt": 1
        });
        let mut config: ConnectionConfig = serde_json::from_value(value).expect("旧配置");
        assert!(config.periodic_tasks.is_empty());
        config.normalize_periodic();

        assert_eq!(config.periodic_tasks.len(), 1);
        let task = &config.periodic_tasks[0];
        assert_eq!(task.id, legacy_periodic_task_id("conn_1"));
        assert_eq!(task.template_id, "tick");
        assert_eq!(task.interval_ms, 2_000);
        assert!(task.enabled);
        let mirror = config.periodic_send.as_ref().expect("旧字段镜像");
        assert_eq!(mirror.template_id, "tick");

        let serialized = serde_json::to_value(&config).expect("序列化");
        assert_eq!(
            serialized["periodicTasks"][0]["id"],
            legacy_periodic_task_id("conn_1")
        );
        assert_eq!(serialized["periodicSend"]["templateId"], "tick");
    }

    #[test]
    fn periodic_tasks_round_trip_and_keep_legacy_mirror() {
        let mut config = ConnectionDraft::default().into_config("conn_1".to_string(), 1);
        config.periodic_tasks.push(PeriodicTask {
            id: "task_1".to_string(),
            enabled: true,
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            template_id: "tick".to_string(),
            values: Some(Map::from_iter([("field".to_string(), json!("v"))])),
            vars: Some(BTreeMap::from([("name".to_string(), json!("x"))])),
            manual: None,
            target: Some("peer_1".to_string()),
        });
        config.periodic_tasks.push(PeriodicTask {
            id: "task_2".to_string(),
            enabled: false,
            interval_ms: 2_000,
            template_id: String::new(),
            values: None,
            vars: None,
            manual: Some(PeriodicManual {
                mode: SendMode::Hex,
                content: "0102".to_string(),
            }),
            target: None,
        });
        config.normalize_periodic();
        assert_eq!(
            config.periodic_send.as_ref().map(|item| item.template_id.as_str()),
            Some("tick")
        );

        let text = serde_json::to_string(&config).expect("序列化任务数组");
        let restored: ConnectionConfig = serde_json::from_str(&text).expect("反序列化任务数组");
        assert_eq!(restored.periodic_tasks, config.periodic_tasks);
        assert_eq!(restored.periodic_send, config.periodic_send);
        assert_eq!(restored.periodic_tasks[0].target.as_deref(), Some("peer_1"));
        assert_eq!(
            restored.periodic_tasks[1]
                .manual
                .as_ref()
                .map(|manual| manual.content.as_str()),
            Some("0102")
        );

        let mut cleared = config.clone();
        cleared.clear_legacy_periodic_send();
        assert_eq!(cleared.periodic_tasks.len(), 1);
        assert_eq!(cleared.periodic_tasks[0].id, "task_2");
        assert_eq!(
            cleared
                .periodic_send
                .as_ref()
                .and_then(|item| item.manual.as_ref())
                .map(|manual| manual.content.as_str()),
            Some("0102")
        );
        cleared.clear_legacy_periodic_send();
        assert!(cleared.periodic_tasks.is_empty());
        assert!(cleared.periodic_send.is_none());
    }
}
