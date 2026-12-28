//! 规则命令。
//!
//! 对应 DESIGN 第 10 节的 `list_rules`、`set_rule_enabled` 与 `test_rule`。
//! 规则模型、连接覆盖、命中统计与试跑全部复用 `nw-core`。

use nw_core::error::{CoreError, ErrorCode};
use nw_core::rule::{run_test, RuleStatus, TestRunRequest, TestRunResult};
use tauri::State;

use crate::state::AppState;

use super::{load_pack, required};

/// 列出连接绑定协议包的规则，含连接覆盖后的启用状态与命中统计。
///
/// 连接未绑定协议包时返回空列表；绑定的协议包文件缺失返回 `PACK_NOT_FOUND`。
#[tauri::command]
pub fn list_rules(
    state: State<'_, AppState>,
    connection_id: Option<String>,
) -> Result<Vec<RuleStatus>, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let config = state.manager.get(&connection_id)?.config;
    let Some(pack_id) = config
        .protocol_pack_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(Vec::new());
    };
    let pack = load_pack(state.inner(), pack_id)?;
    let engine = state
        .manager
        .rule_engine()
        .ok_or_else(|| CoreError::new(ErrorCode::Internal, "规则引擎不可用"))?;
    let mut statuses = engine.statuses(&pack, &connection_id, &config.rule_overrides)?;
    for status in &mut statuses {
        status.suppressed_by_ai_managed = config.ai_managed;
    }
    Ok(statuses)
}

/// 设置连接级规则启用覆盖并持久化。
#[tauri::command]
pub async fn set_rule_enabled(
    state: State<'_, AppState>,
    connection_id: Option<String>,
    rule_id: Option<String>,
    enabled: Option<bool>,
) -> Result<(), CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let rule_id = required(rule_id, "ruleId")?;
    let enabled = required(enabled, "enabled")?;
    state
        .manager
        .set_rule_enabled(&connection_id, &rule_id, enabled)
        .await
}

/// 按 HEX 帧试跑协议包规则，不修改连接、消息与命中统计。
#[tauri::command]
pub fn test_rule(
    state: State<'_, AppState>,
    pack_id: Option<String>,
    data_hex: Option<String>,
    rule_id: Option<String>,
) -> Result<TestRunResult, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    let data_hex = required(data_hex, "dataHex")?;
    let pack = load_pack(state.inner(), &pack_id)?;
    run_test(
        &pack,
        &TestRunRequest {
            data_hex,
            rule_id: rule_id.filter(|value| !value.trim().is_empty()),
            conn_vars: None,
            connection_name: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nw_core::message::SendMode;

    #[test]
    fn test_rule_result_serializes_contract_fields() {
        let result = TestRunResult {
            hits: vec![nw_core::rule::TestRunHit {
                rule_id: "r1".to_string(),
                name: "规则".to_string(),
                reply_mode: SendMode::Hex,
                reply_data_hex: "bb".to_string(),
            }],
            misses: vec!["r2".to_string()],
            failures: Vec::new(),
        };
        let value = serde_json::to_value(&result).expect("序列化试跑结果");
        assert_eq!(value["hits"][0]["ruleId"], "r1");
        assert_eq!(value["hits"][0]["replyMode"], "HEX");
        assert_eq!(value["hits"][0]["replyDataHex"], "bb");
        assert_eq!(value["misses"][0], "r2");
    }
}
