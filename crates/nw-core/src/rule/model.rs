//! 规则数据模型与运行视图。
//!
//! DESIGN 6.10 的冻结模型（`Rule`、`ConditionNode`、`Condition`、
//! `ReplyAction`）定义于 `pack::model`，本模块只做重导出，禁止重复定义。
//! 这里额外提供连接覆盖后的启用状态与命中统计视图，供界面与 MCP 使用。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::connection::config::RuleOverride;

pub use crate::pack::model::{
    Condition, ConditionNode, ConditionOperator, ConditionType, ReplyAction, ReplyTarget, Rule,
};

/// 单条规则在某个连接上的命中统计。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleStats {
    /// 规则 ID。
    pub rule_id: String,
    /// 累计命中次数。
    pub hits: u64,
    /// 最近一次命中时间（毫秒时间戳）。
    pub last_hit_at: Option<i64>,
}

/// 规则及其连接覆盖后的启用状态与命中统计。
///
/// 序列化时把 [`Rule`] 字段平铺到外层，`enabled` 为覆盖后的实际值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleStatus {
    /// 规则定义，`enabled` 已按连接覆盖修正。
    #[serde(flatten)]
    pub rule: Rule,
    /// 累计命中次数。
    pub hits: u64,
    /// 最近一次命中时间（毫秒时间戳）。
    pub last_hit_at: Option<i64>,
    /// 所属连接开启 AI 托管时规则被抑制，不参与自动回复。
    pub suppressed_by_ai_managed: bool,
}

/// 计算规则在连接上的实际启用状态。
///
/// 连接级 `ruleOverrides` 优先于协议包内的 `enabled`；未覆盖时使用协议包值。
pub fn is_enabled(rule: &Rule, overrides: &BTreeMap<String, RuleOverride>) -> bool {
    overrides
        .get(&rule.id)
        .and_then(|item| item.enabled)
        .unwrap_or(rule.enabled)
}
