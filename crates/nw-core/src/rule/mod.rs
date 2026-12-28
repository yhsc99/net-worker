//! 自动回复规则引擎。
//!
//! 规则模型复用 `pack::model` 的冻结定义并通过 [`model`] 重导出；本模块
//! 提供条件求值、执行器、命中统计与试跑能力，供连接管线、界面与 MCP 复用。

pub mod condition;
pub mod executor;
pub mod model;
pub mod test_run;

pub use condition::{
    evaluate_condition, evaluate_node, rule_failed, ConditionContext, MAX_REGEX_PATTERN_LENGTH,
};
pub use executor::{
    checksum_defs, rx_from_parsed, RuleEngine, RuleExecution, RuleFailure, RuleHit, RuleInput,
};
pub use model::{
    is_enabled, Condition, ConditionNode, ConditionOperator, ConditionType, ReplyAction,
    ReplyTarget, Rule, RuleStats, RuleStatus,
};
pub use test_run::{
    run_test, TestRunFailure, TestRunHit, TestRunRequest, TestRunResult, TestRunStage,
};

pub use crate::pack::validate::MAX_CONDITION_DEPTH;
