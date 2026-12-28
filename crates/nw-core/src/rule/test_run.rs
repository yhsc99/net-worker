//! 规则试跑。
//!
//! 输入 HEX 帧，返回命中规则与回复内容预览；不修改连接、消息与命中统计。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, ErrorCode};
use crate::framing;
use crate::layout;
use crate::message::{Direction, SendMode};
use crate::pack::model::ProtocolPack;
use crate::vars::ConnVarContext;

use super::executor::{rx_from_parsed, RuleEngine, RuleHit, RuleInput};
use super::model::{is_enabled, Rule};

/// 试跑入参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRunRequest {
    /// 待试跑的完整帧 HEX。
    pub data_hex: String,
    /// 只试跑指定规则；缺省执行全部规则。
    #[serde(default)]
    pub rule_id: Option<String>,
    /// 试跑时使用的连接变量；不传表示没有连接上下文。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conn_vars: Option<BTreeMap<String, String>>,
    /// 连接名称，用于连接变量缺失时的错误提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_name: Option<String>,
}

/// 单条命中结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRunHit {
    /// 规则 ID。
    pub rule_id: String,
    /// 规则名称。
    pub name: String,
    /// 回复编码方式。
    pub reply_mode: SendMode,
    /// 回复内容小写 HEX。
    pub reply_data_hex: String,
}

/// 试跑失败阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TestRunStage {
    /// 条件求值失败，还无法判断是否命中。
    Match,
    /// 规则已命中，但组装回复失败（例如缺少连接变量）。
    Reply,
}

/// 单条规则失败详情。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRunFailure {
    /// 规则 ID。
    pub rule_id: String,
    /// 规则名称。
    pub name: String,
    /// 失败阶段。
    pub stage: TestRunStage,
    /// 明确的错误原因。
    pub error: CoreError,
}

/// 试跑结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRunResult {
    /// 命中的规则，按执行顺序。
    pub hits: Vec<TestRunHit>,
    /// 未命中的规则 ID（不包含执行失败的规则）。
    pub misses: Vec<String>,
    /// 条件求值或回复组装失败的规则，单独列出避免与未命中混淆。
    #[serde(default)]
    pub failures: Vec<TestRunFailure>,
}

/// 试跑规则。
///
/// 指定 `ruleId` 时忽略规则的 `enabled` 并只执行该条；未指定时按优先级与
/// `stopOnMatch` 执行全部已启用规则。HEX 非法返回 `INVALID_HEX`，指定规则
/// 不存在返回 `NOT_FOUND`，该规则条件或回复非法返回 `RULE_FAILED`。
pub fn run_test(pack: &ProtocolPack, request: &TestRunRequest) -> Result<TestRunResult, CoreError> {
    let data = framing::decode_hex(&request.data_hex).map_err(|reason| {
        CoreError::with_detail(
            ErrorCode::InvalidHex,
            "试跑帧 HEX 非法",
            serde_json::json!({ "reason": reason }),
        )
    })?;
    let empty_vars = BTreeMap::new();
    let conn_vars = request.conn_vars.as_ref().unwrap_or(&empty_vars);
    let parsed = if request.conn_vars.is_some() || request.connection_name.is_some() {
        let conn = ConnVarContext {
            values: conn_vars,
            connection_name: request.connection_name.as_deref().unwrap_or(""),
        };
        layout::parse_frame_with_connection(pack, &data, Direction::Rx, Some(&conn))
    } else {
        layout::parse_frame(pack, &data, Direction::Rx)
    };
    let rx = rx_from_parsed(&data, &parsed);

    if let Some(rule_id) = request.rule_id.as_deref() {
        return run_single(
            pack,
            rule_id,
            &data,
            &parsed,
            &rx,
            conn_vars,
            request.connection_name.as_deref(),
        );
    }

    let overrides = BTreeMap::new();
    let input = RuleInput {
        connection_id: "test",
        peer_id: None,
        source: None,
        data: &data,
        rx: Some(&rx),
        overrides: &overrides,
        layout_id: parsed.layout_id.as_deref(),
        conn_vars: request.conn_vars.as_ref(),
        connection_name: request.connection_name.as_deref(),
    };
    let engine = RuleEngine::new();
    let execution = engine.execute(pack, &input)?;
    let hit_ids: Vec<String> = execution
        .hits
        .iter()
        .map(|hit| hit.rule_id.clone())
        .collect();
    let failed_ids: Vec<String> = execution
        .failures
        .iter()
        .map(|failure| failure.rule_id.clone())
        .collect();
    let failures: Vec<TestRunFailure> = execution
        .failures
        .iter()
        .map(|failure| TestRunFailure {
            rule_id: failure.rule_id.clone(),
            name: failure.rule_name.clone(),
            stage: if failure.matched {
                TestRunStage::Reply
            } else {
                TestRunStage::Match
            },
            error: failure.error.clone(),
        })
        .collect();
    let hits = execution
        .hits
        .into_iter()
        .map(|hit| to_hit(pack, &hit))
        .collect();
    let misses = pack
        .rules
        .iter()
        .filter(|rule| {
            is_enabled(rule, &overrides)
                && !hit_ids.contains(&rule.id)
                && !failed_ids.contains(&rule.id)
        })
        .map(|rule| rule.id.clone())
        .collect();
    Ok(TestRunResult {
        hits,
        misses,
        failures,
    })
}

/// 只试跑指定规则。
fn run_single(
    pack: &ProtocolPack,
    rule_id: &str,
    data: &[u8],
    parsed: &crate::message::ParsedFrame,
    rx: &crate::vars::RxContext,
    conn_vars: &BTreeMap<String, String>,
    connection_name: Option<&str>,
) -> Result<TestRunResult, CoreError> {
    let rule = pack
        .rules
        .iter()
        .find(|rule| rule.id == rule_id)
        .ok_or_else(|| CoreError::not_found(format!("规则不存在：{rule_id}")))?;

    let mut temporary = pack.clone();
    temporary.rules = vec![rule.clone()];
    let mut overrides = BTreeMap::new();
    overrides.insert(
        rule.id.clone(),
        crate::connection::config::RuleOverride {
            enabled: Some(true),
        },
    );
    let input = RuleInput {
        connection_id: "test",
        peer_id: None,
        source: None,
        data,
        rx: Some(rx),
        overrides: &overrides,
        layout_id: parsed.layout_id.as_deref(),
        conn_vars: if conn_vars.is_empty() {
            None
        } else {
            Some(conn_vars)
        },
        connection_name,
    };
    let engine = RuleEngine::new();
    let execution = engine.execute(&temporary, &input)?;
    if let Some(failure) = execution.failures.into_iter().next() {
        return Err(failure.error);
    }
    if let Some(hit) = execution.hits.into_iter().next() {
        return Ok(TestRunResult {
            hits: vec![to_hit(&temporary, &hit)],
            misses: Vec::new(),
            failures: Vec::new(),
        });
    }
    Ok(TestRunResult {
        hits: Vec::new(),
        misses: vec![rule.id.clone()],
        failures: Vec::new(),
    })
}

/// 把执行器命中转换为试跑展示项。
fn to_hit(pack: &ProtocolPack, hit: &RuleHit) -> TestRunHit {
    let mode = find_rule(pack, &hit.rule_id)
        .map(|rule| rule.reply.mode)
        .unwrap_or_default();
    TestRunHit {
        rule_id: hit.rule_id.clone(),
        name: hit.rule_name.clone(),
        reply_mode: mode,
        reply_data_hex: framing::encode_hex(&hit.reply_data),
    }
}

/// 按 ID 查找规则。
fn find_rule<'a>(pack: &'a ProtocolPack, rule_id: &str) -> Option<&'a Rule> {
    pack.rules.iter().find(|rule| rule.id == rule_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
    use crate::pack::model::{
        Condition, ConditionNode, ConditionType, ReplyAction, ReplyTarget, Rule, Template,
    };
    use serde_json::{Map, Value};

    /// 构造 PREFIX_HEX 条件节点。
    fn prefix(value: &str) -> ConditionNode {
        ConditionNode::Leaf(Condition {
            kind: ConditionType::PrefixHex,
            operator: None,
            value: Some(serde_json::Value::String(value.to_string())),
            offset: None,
            bytes: None,
            endian: None,
            mask: None,
            min: None,
            max: None,
            pattern: None,
            checksum: None,
            extra: Map::new(),
        })
    }

    /// 构造规则。
    fn rule(id: &str, prefix_hex: &str, content: &str) -> Rule {
        Rule {
            id: id.to_string(),
            name: format!("规则 {id}"),
            enabled: true,
            priority: 0,
            stop_on_match: false,
            matcher: prefix(prefix_hex),
            reply: ReplyAction {
                mode: SendMode::Hex,
                content: Some(content.to_string()),
                template_id: None,
                values: None,
                target: ReplyTarget::Default,
                delay_ms: 0,
            },
        }
    }

    #[test]
    fn test_run_reports_hits_and_misses() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.rules.push(rule("hit", "AA", "BB"));
        pack.rules.push(rule("miss", "CC", "DD"));

        let result = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "AA01".to_string(),
                rule_id: None,
                conn_vars: None,
                connection_name: None,
            },
        )
        .expect("试跑");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].rule_id, "hit");
        assert_eq!(result.hits[0].reply_mode, SendMode::Hex);
        assert_eq!(result.hits[0].reply_data_hex, "bb");
        assert_eq!(result.misses, vec!["miss".to_string()]);
        assert!(result.failures.is_empty());
    }

    #[test]
    fn test_run_can_target_one_rule_and_ignores_enabled() {
        let mut pack = ProtocolPack::empty("p", "包");
        let mut only = rule("only", "AA", "BB");
        only.enabled = false;
        pack.rules.push(only);
        pack.rules.push(rule("other", "AA", "CC"));

        let result = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "AA".to_string(),
                rule_id: Some("only".to_string()),
                conn_vars: None,
                connection_name: None,
            },
        )
        .expect("试跑");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].rule_id, "only");
        assert!(result.misses.is_empty());

        let error = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "AA".to_string(),
                rule_id: Some("missing".to_string()),
                conn_vars: None,
                connection_name: None,
            },
        )
        .expect_err("规则不存在");
        assert_eq!(error.code, ErrorCode::NotFound);
    }

    #[test]
    fn test_run_rejects_invalid_hex() {
        let pack = ProtocolPack::empty("p", "包");
        let error = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "zz".to_string(),
                rule_id: None,
                conn_vars: None,
                connection_name: None,
            },
        )
        .expect_err("非法 HEX");
        assert_eq!(error.code, ErrorCode::InvalidHex);
    }

    /// 构造模板回复引用连接变量 `pileNo` 的协议包。
    fn connection_variable_pack() -> ProtocolPack {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.variables.push(crate::vars::VariableDef {
            name: "pileNo".to_string(),
            name_zh: Some("枪号".to_string()),
            kind: crate::vars::VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        });
        pack.layouts.push(Layout {
            id: "main".to_string(),
            name: "主布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields: vec![FieldSpec {
                name: "pileNo".to_string(),
                name_zh: "枪号".to_string(),
                kind: FieldKind::ASCII,
                offset: Some(0),
                length: Some(2),
                length_from: None,
                rest: None,
                enum_map: None,
                scale: None,
                scale_offset: None,
                unit: None,
                description: None,
                bitfields: None,
                count_from: None,
                fields: None,
                auto_length: None,
            }],
            checksums: None,
        });
        pack.templates.push(Template {
            id: "t".to_string(),
            name: "模板".to_string(),
            layout_id: "main".to_string(),
            values: [("pileNo".to_string(), Value::from("${var:pileNo}"))]
                .into_iter()
                .collect(),
        });
        let mut action = rule("r", "AA", "").reply;
        action.content = None;
        action.template_id = Some("t".to_string());
        let mut target = rule("r", "AA", "");
        target.reply = action;
        pack.rules.push(target);
        pack.rules.push(rule("miss", "CC", "DD"));
        pack
    }

    #[test]
    fn test_run_reports_reply_failure_without_listing_as_miss() {
        let pack = connection_variable_pack();
        let result = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "AA01".to_string(),
                rule_id: None,
                conn_vars: None,
                connection_name: None,
            },
        )
        .expect("试跑");
        assert!(result.hits.is_empty());
        assert_eq!(result.misses, vec!["miss".to_string()]);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].rule_id, "r");
        assert_eq!(result.failures[0].stage, TestRunStage::Reply);
        assert_eq!(result.failures[0].error.code, ErrorCode::RuleFailed);
    }

    #[test]
    fn test_run_uses_connection_vars() {
        let pack = connection_variable_pack();
        let conn_vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let result = run_test(
            &pack,
            &TestRunRequest {
                data_hex: "AA01".to_string(),
                rule_id: None,
                conn_vars: Some(conn_vars),
                connection_name: Some("一号枪".to_string()),
            },
        )
        .expect("试跑");
        assert!(result.failures.is_empty());
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].reply_data_hex, "4131");
        assert_eq!(result.misses, vec!["miss".to_string()]);
    }
}
