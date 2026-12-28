//! 规则执行器。
//!
//! 按 `priority` 升序、同优先级按文件顺序执行；`enabled` 与连接覆盖决定
//! 是否执行；命中且 `stopOnMatch` 即停；每条规则最多回复一次；单条规则
//! 失败只记录 [`RuleFailure`]，不中断后续规则与连接。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};

use serde_json::{Map, Value};

use crate::checksum::ChecksumDef;
use crate::connection::config::RuleOverride;
use crate::error::{CoreError, ErrorCode};
use crate::framing;
use crate::layout::{self, BuildOptions};
use crate::message::ParsedFrame;
use crate::pack::model::{ProtocolPack, ReplyAction, ReplyTarget, Rule};
use crate::transport::SendTarget;
use crate::vars::{
    render_content, ConnVarContext, ConnectionRole, ResolveContext, RxContext, VarRuntime,
};

use super::condition::{evaluate_node, rule_failed, ConditionContext};
use super::model::{is_enabled, RuleStats, RuleStatus};

/// 规则执行输入。
#[derive(Debug, Clone, Copy)]
pub struct RuleInput<'a> {
    /// 连接 ID，用于隔离变量状态与命中统计。
    pub connection_id: &'a str,
    /// 入站 peer ID。
    pub peer_id: Option<&'a str>,
    /// 来源地址。
    pub source: Option<&'a str>,
    /// 完整帧字节。
    pub data: &'a [u8],
    /// 接收帧变量上下文。
    pub rx: Option<&'a RxContext>,
    /// 连接级规则覆盖。
    pub overrides: &'a BTreeMap<String, RuleOverride>,
    /// 命中的布局 ID，用于选择布局级校验定义。
    pub layout_id: Option<&'a str>,
    /// 连接级变量：名称 → 文本值。
    pub conn_vars: Option<&'a BTreeMap<String, String>>,
    /// 当前连接名称，用于连接变量缺失时的错误提示。
    pub connection_name: Option<&'a str>,
}

/// 一次命中的回复。
#[derive(Debug, Clone, PartialEq)]
pub struct RuleHit {
    /// 规则 ID。
    pub rule_id: String,
    /// 规则名称。
    pub rule_name: String,
    /// 回复内容字节。
    pub reply_data: Vec<u8>,
    /// 发送目标。
    pub target: SendTarget,
    /// 延迟毫秒数。
    pub delay_ms: u64,
}

/// 单条规则失败。
#[derive(Debug, Clone, PartialEq)]
pub struct RuleFailure {
    /// 规则 ID。
    pub rule_id: String,
    /// 规则名称。
    pub rule_name: String,
    /// 失败原因，错误码固定为 `RULE_FAILED`。
    pub error: CoreError,
    /// 条件是否已命中：`true` 表示命中但组装回复失败，`false` 表示条件求值失败。
    pub matched: bool,
}

/// 一次入站帧的规则执行结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuleExecution {
    /// 命中并成功生成回复的规则，按执行顺序。
    pub hits: Vec<RuleHit>,
    /// 条件求值或回复组装失败的规则。
    pub failures: Vec<RuleFailure>,
}

/// 规则引擎：保存按连接隔离的变量运行时与命中统计。
#[derive(Debug, Default)]
pub struct RuleEngine {
    stats: Mutex<HashMap<RuleKey, RuleStats>>,
    runtimes: Mutex<HashMap<String, VarRuntime>>,
}

/// 命中统计键。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RuleKey {
    connection_id: String,
    rule_id: String,
}

impl RuleEngine {
    /// 创建空引擎。
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回单条规则的命中统计；从未命中时返回 0。
    pub fn stats(&self, connection_id: &str, rule_id: &str) -> Result<RuleStats, CoreError> {
        let stats = self.stats_lock()?;
        Ok(stats
            .get(&RuleKey {
                connection_id: connection_id.to_string(),
                rule_id: rule_id.to_string(),
            })
            .cloned()
            .unwrap_or_else(|| RuleStats {
                rule_id: rule_id.to_string(),
                hits: 0,
                last_hit_at: None,
            }))
    }

    /// 返回某连接全部规则的启用状态与命中统计，按协议包文件顺序。
    pub fn statuses(
        &self,
        pack: &ProtocolPack,
        connection_id: &str,
        overrides: &BTreeMap<String, RuleOverride>,
    ) -> Result<Vec<RuleStatus>, CoreError> {
        let stats = self.stats_lock()?;
        let mut statuses = Vec::with_capacity(pack.rules.len());
        for rule in &pack.rules {
            let stat = stats.get(&RuleKey {
                connection_id: connection_id.to_string(),
                rule_id: rule.id.clone(),
            });
            let mut effective = rule.clone();
            effective.enabled = is_enabled(rule, overrides);
            statuses.push(RuleStatus {
                rule: effective,
                hits: stat.map(|item| item.hits).unwrap_or(0),
                last_hit_at: stat.and_then(|item| item.last_hit_at),
                suppressed_by_ai_managed: false,
            });
        }
        Ok(statuses)
    }

    /// 清空某连接的命中统计与变量运行时。
    pub fn reset(&self, connection_id: &str) -> Result<(), CoreError> {
        self.stats_lock()?
            .retain(|key, _| key.connection_id != connection_id);
        self.runtimes_lock()?.remove(connection_id);
        Ok(())
    }

    /// 执行全部规则。
    ///
    /// 条件求值错误与回复组装错误进入 [`RuleExecution::failures`]，不影响
    /// 其他规则；只有内部锁中毒才返回 `Err`。
    pub fn execute(
        &self,
        pack: &ProtocolPack,
        input: &RuleInput<'_>,
    ) -> Result<RuleExecution, CoreError> {
        self.execute_with_role(pack, input, None)
    }

    /// 按连接角色执行全部规则。
    ///
    /// 服务端连接上目标为广播（`ALL` / `DEFAULT`）的回复如果引用客户端参数，
    /// 因各 peer 取值不同而明确失败，不静默串号；目标为来源（`SOURCE`）时按
    /// 源 peer 的有效参数取值。
    pub fn execute_with_role(
        &self,
        pack: &ProtocolPack,
        input: &RuleInput<'_>,
        role: Option<ConnectionRole>,
    ) -> Result<RuleExecution, CoreError> {
        let checksums = checksum_defs(pack, input.layout_id);
        let empty_conn_vars = BTreeMap::new();
        let conn_context = ConnVarContext {
            values: input.conn_vars.unwrap_or(&empty_conn_vars),
            connection_name: input.connection_name.unwrap_or(""),
        };
        let context = ConditionContext {
            data: input.data,
            source: input.source,
            checksums: &checksums,
            variables: &pack.variables,
            conn: Some(&conn_context),
        };
        let mut ordered: Vec<&Rule> = pack.rules.iter().collect();
        // `sort_by_key` 为稳定排序，同优先级保持协议包文件顺序。
        ordered.sort_by_key(|rule| rule.priority);

        let mut execution = RuleExecution::default();
        let mut matched: Vec<&Rule> = Vec::new();
        {
            let mut runtimes = self.runtimes_lock()?;
            let runtime = runtimes.entry(input.connection_id.to_string()).or_default();
            for rule in ordered {
                if !is_enabled(rule, input.overrides) {
                    continue;
                }
                match evaluate_node(&rule.matcher, &context) {
                    Ok(true) => {
                        matched.push(rule);
                        let broadcast_error = if role == Some(ConnectionRole::Server)
                            && matches!(rule.reply.target, ReplyTarget::All | ReplyTarget::Default)
                        {
                            reply_client_variable(pack, rule).map(|label| {
                                rule_failed(format!(
                                    "广播回复不能引用客户端参数「{label}」：不同 peer 的值不同，请把回复目标改为来源"
                                ))
                            })
                        } else {
                            None
                        };
                        let reply_result = match broadcast_error {
                            Some(error) => Err(error),
                            None => build_reply(pack, rule, input, &checksums, runtime),
                        };
                        match reply_result {
                            Ok(reply_data) => execution.hits.push(RuleHit {
                                rule_id: rule.id.clone(),
                                rule_name: rule.name.clone(),
                                reply_data,
                                target: resolve_target(&rule.reply, input),
                                delay_ms: rule.reply.delay_ms,
                            }),
                            Err(error) => execution.failures.push(RuleFailure {
                                rule_id: rule.id.clone(),
                                rule_name: rule.name.clone(),
                                error: normalize_failure(error),
                                matched: true,
                            }),
                        }
                        if rule.stop_on_match {
                            break;
                        }
                    }
                    Ok(false) => {}
                    Err(error) => execution.failures.push(RuleFailure {
                        rule_id: rule.id.clone(),
                        rule_name: rule.name.clone(),
                        error: normalize_failure(error),
                        matched: false,
                    }),
                }
            }
        }

        if !matched.is_empty() {
            let now = crate::message::now_ms();
            let mut stats = self.stats_lock()?;
            for rule in matched {
                let entry = stats
                    .entry(RuleKey {
                        connection_id: input.connection_id.to_string(),
                        rule_id: rule.id.clone(),
                    })
                    .or_insert_with(|| RuleStats {
                        rule_id: rule.id.clone(),
                        hits: 0,
                        last_hit_at: None,
                    });
                entry.hits = entry.hits.saturating_add(1);
                entry.last_hit_at = Some(now);
            }
        }
        Ok(execution)
    }

    /// 获取命中统计锁。
    fn stats_lock(&self) -> Result<MutexGuard<'_, HashMap<RuleKey, RuleStats>>, CoreError> {
        self.stats
            .lock()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "规则统计锁已中毒"))
    }

    /// 获取变量运行时锁。
    fn runtimes_lock(&self) -> Result<MutexGuard<'_, HashMap<String, VarRuntime>>, CoreError> {
        self.runtimes
            .lock()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "规则变量锁已中毒"))
    }
}

/// 由拆解结果构造接收帧上下文，字段名按英文名索引。
pub fn rx_from_parsed(data: &[u8], parsed: &ParsedFrame) -> RxContext {
    let mut rx = RxContext::new(data.to_vec());
    for field in &parsed.fields {
        append_field(&mut rx, field);
    }
    rx
}

/// 递归写入字段展示值。
fn append_field(rx: &mut RxContext, field: &crate::message::ParsedField) {
    rx.fields.insert(field.name.clone(), field.display.clone());
    for child in &field.children {
        append_field(rx, child);
    }
}

/// 选择当前帧相关校验定义：布局级优先，其次协议包级，最后其余布局。
pub fn checksum_defs(pack: &ProtocolPack, layout_id: Option<&str>) -> Vec<ChecksumDef> {
    let mut definitions: Vec<ChecksumDef> = Vec::new();
    if let Some(layout) = layout_id.and_then(|id| pack.find_layout(id)) {
        if let Some(defs) = &layout.checksums {
            push_unique(&mut definitions, defs);
        }
    }
    push_unique(&mut definitions, &pack.checksums);
    if layout_id.is_none() {
        for layout in &pack.layouts {
            if let Some(defs) = &layout.checksums {
                push_unique(&mut definitions, defs);
            }
        }
    }
    definitions
}

/// 按名称追加未出现过的校验定义。
fn push_unique(target: &mut Vec<ChecksumDef>, defs: &[ChecksumDef]) {
    for def in defs {
        if !target.iter().any(|existing| existing.name == def.name) {
            target.push(def.clone());
        }
    }
}

/// 生成规则回复字节。
fn build_reply(
    pack: &ProtocolPack,
    rule: &Rule,
    input: &RuleInput<'_>,
    checksums: &[ChecksumDef],
    runtime: &mut VarRuntime,
) -> Result<Vec<u8>, CoreError> {
    let reply = &rule.reply;
    let overrides = reply_overrides(reply.values.as_ref());
    let data = if let Some(template_id) = reply.template_id.as_deref() {
        let options = BuildOptions {
            layout_id: None,
            template_id: Some(template_id),
            values: reply.values.as_ref(),
            variable_values: Some(&overrides),
            conn_vars: input.conn_vars,
            connection_name: input.connection_name,
            zero_fill_missing: false,
        };
        let built = layout::build_frame(pack, &options, input.rx, runtime)?;
        framing::decode_hex(&built.data_hex)
            .map_err(|reason| rule_failed(format!("模板回复 HEX 非法：{reason}")))?
    } else if let Some(content) = reply.content.as_deref() {
        let empty_checksums = BTreeMap::new();
        let mut context = ResolveContext {
            variables: &pack.variables,
            rx: input.rx,
            overrides: &overrides,
            checksums: &empty_checksums,
            runtime,
            conn_vars: input.conn_vars,
            connection_name: input.connection_name,
            now_ms: crate::message::now_ms(),
        };
        render_content(content, reply.mode, checksums, &mut context)?.bytes
    } else {
        return Err(rule_failed(format!("规则 {} 缺少回复内容", rule.id)));
    };

    if data.is_empty() {
        return Err(rule_failed(format!("规则 {} 的回复内容为空", rule.id)));
    }
    Ok(data)
}

/// 把回复取值同时作为变量输入覆盖。
fn reply_overrides(values: Option<&Map<String, Value>>) -> BTreeMap<String, Value> {
    values
        .map(|map| {
            map.iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// 找出规则回复中引用的客户端适用端变量，返回其展示名。
fn reply_client_variable(pack: &ProtocolPack, rule: &Rule) -> Option<String> {
    let mut names = BTreeSet::new();
    if let Some(content) = rule.reply.content.as_deref() {
        collect_var_tokens(content, &mut names);
    }
    if let Some(template_id) = rule.reply.template_id.as_deref() {
        if let Some(template) = pack.find_template(template_id) {
            for value in template.values.values() {
                collect_value_vars(value, &mut names);
            }
        }
    }
    if let Some(values) = &rule.reply.values {
        for value in values.values() {
            collect_value_vars(value, &mut names);
        }
    }
    names.into_iter().find_map(|name| {
        pack.find_variable(&name)
            .filter(|variable| variable.is_connection())
            .filter(|variable| variable.applies_to_role(Some(ConnectionRole::Client)))
            .map(|variable| variable.display_name().to_string())
    })
}

/// 递归扫描 JSON 值里的变量引用。
fn collect_value_vars(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => collect_var_tokens(text, names),
        Value::Array(items) => {
            for item in items {
                collect_value_vars(item, names);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_value_vars(item, names);
            }
        }
        _ => {}
    }
}

/// 扫描文本中的 `${var:名称}` 引用。
fn collect_var_tokens(text: &str, names: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            return;
        };
        if let Some(name) = after[..end].strip_prefix("var:") {
            let name = name.trim();
            if !name.is_empty() {
                names.insert(name.to_string());
            }
        }
        rest = &after[end + 1..];
    }
}

/// 按回复目标解析发送目标。
fn resolve_target(reply: &ReplyAction, input: &RuleInput<'_>) -> SendTarget {
    match reply.target {
        ReplyTarget::Source => match input.peer_id {
            Some(peer_id) => SendTarget::Peer {
                peer_id: peer_id.to_string(),
            },
            None => match input.source {
                Some(source) => SendTarget::Address {
                    address: source.to_string(),
                },
                None => SendTarget::Default,
            },
        },
        ReplyTarget::All | ReplyTarget::Default => SendTarget::Default,
    }
}

/// 统一失败错误码为 `RULE_FAILED`。
fn normalize_failure(error: CoreError) -> CoreError {
    if error.code == ErrorCode::RuleFailed {
        error
    } else {
        CoreError::with_detail(
            ErrorCode::RuleFailed,
            error.message,
            error.detail.unwrap_or(Value::Null),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
    use crate::pack::model::{Condition, ConditionNode, ConditionType, Template};
    use crate::rule::model::ReplyAction;

    /// 构造 PREFIX_HEX 条件节点。
    fn prefix_condition(value: &str) -> ConditionNode {
        ConditionNode::Leaf(Condition {
            kind: ConditionType::PrefixHex,
            operator: None,
            value: Some(Value::String(value.to_string())),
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

    /// 构造回复动作。
    fn reply(content: &str) -> ReplyAction {
        ReplyAction {
            mode: crate::message::SendMode::Hex,
            content: Some(content.to_string()),
            template_id: None,
            values: None,
            target: ReplyTarget::Source,
            delay_ms: 0,
        }
    }

    /// 构造规则。
    fn make_rule(
        id: &str,
        priority: i32,
        stop_on_match: bool,
        matcher: ConditionNode,
        reply: ReplyAction,
    ) -> Rule {
        Rule {
            id: id.to_string(),
            name: id.to_string(),
            enabled: true,
            priority,
            stop_on_match,
            matcher,
            reply,
        }
    }

    /// 使用空覆盖执行规则。
    fn execute(engine: &RuleEngine, pack: &ProtocolPack, data: &[u8]) -> RuleExecution {
        let overrides = BTreeMap::new();
        execute_with(engine, pack, data, &overrides)
    }

    /// 使用指定覆盖执行规则。
    fn execute_with(
        engine: &RuleEngine,
        pack: &ProtocolPack,
        data: &[u8],
        overrides: &BTreeMap<String, RuleOverride>,
    ) -> RuleExecution {
        let input = RuleInput {
            connection_id: "conn_1",
            peer_id: Some("peer_1"),
            source: Some("127.0.0.1:1"),
            data,
            rx: None,
            overrides,
            layout_id: None,
            conn_vars: None,
            connection_name: None,
        };
        engine.execute(pack, &input).expect("执行规则")
    }

    #[test]
    fn priority_file_order_and_stop_on_match_are_respected() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.rules.push(make_rule(
            "stop",
            5,
            true,
            prefix_condition("AA"),
            reply("01"),
        ));
        pack.rules.push(make_rule(
            "first",
            1,
            false,
            prefix_condition("AA"),
            reply("02"),
        ));
        pack.rules.push(make_rule(
            "second",
            1,
            false,
            prefix_condition("AA"),
            reply("03"),
        ));
        pack.rules.push(make_rule(
            "later",
            9,
            false,
            prefix_condition("AA"),
            reply("04"),
        ));

        let engine = RuleEngine::new();
        let execution = execute(&engine, &pack, &[0xaa]);
        let ids: Vec<&str> = execution
            .hits
            .iter()
            .map(|hit| hit.rule_id.as_str())
            .collect();
        assert_eq!(ids, vec!["first", "second", "stop"]);
        assert!(execution.failures.is_empty());
    }

    #[test]
    fn hit_statistics_accumulate_per_connection() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.rules.push(make_rule(
            "r",
            0,
            false,
            prefix_condition("AA"),
            reply("01"),
        ));
        let engine = RuleEngine::new();
        execute(&engine, &pack, &[0xaa]);
        execute(&engine, &pack, &[0xaa]);

        let stats = engine.stats("conn_1", "r").expect("统计");
        assert_eq!(stats.hits, 2);
        assert!(stats.last_hit_at.is_some());
        assert_eq!(engine.stats("other", "r").expect("统计").hits, 0);

        let statuses = engine
            .statuses(&pack, "conn_1", &BTreeMap::new())
            .expect("规则状态");
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].hits, 2);
        assert!(statuses[0].rule.enabled);
    }

    #[test]
    fn single_rule_failure_does_not_interrupt_following_rules() {
        let mut pack = ProtocolPack::empty("p", "包");
        let mut invalid = Condition {
            kind: ConditionType::OffsetInt,
            operator: None,
            value: Some(Value::from(1)),
            offset: Some(10),
            bytes: Some(1),
            endian: None,
            mask: None,
            min: None,
            max: None,
            pattern: None,
            checksum: None,
            extra: Map::new(),
        };
        invalid.offset = Some(10);
        pack.rules.push(make_rule(
            "broken",
            0,
            false,
            ConditionNode::Leaf(invalid),
            reply("01"),
        ));
        pack.rules.push(make_rule(
            "ok",
            1,
            false,
            prefix_condition("AA"),
            reply("02"),
        ));
        pack.rules.push(make_rule(
            "after",
            2,
            false,
            prefix_condition("AA"),
            reply("03"),
        ));

        let engine = RuleEngine::new();
        let execution = execute(&engine, &pack, &[0xaa]);
        assert_eq!(execution.hits.len(), 2);
        assert_eq!(execution.failures.len(), 1);
        assert_eq!(execution.failures[0].rule_id, "broken");
        assert_eq!(execution.failures[0].error.code, ErrorCode::RuleFailed);
    }

    #[test]
    fn connection_override_controls_enabled_state() {
        let mut pack = ProtocolPack::empty("p", "包");
        let mut rule = make_rule("r", 0, false, prefix_condition("AA"), reply("01"));
        rule.enabled = false;
        pack.rules.push(rule);

        let engine = RuleEngine::new();
        let empty = BTreeMap::new();
        assert!(execute_with(&engine, &pack, &[0xaa], &empty)
            .hits
            .is_empty());

        let mut enabled = BTreeMap::new();
        enabled.insert(
            "r".to_string(),
            RuleOverride {
                enabled: Some(true),
            },
        );
        assert_eq!(
            execute_with(&engine, &pack, &[0xaa], &enabled).hits.len(),
            1
        );

        let mut disabled = BTreeMap::new();
        disabled.insert(
            "r".to_string(),
            RuleOverride {
                enabled: Some(false),
            },
        );
        let mut enabled_rule = pack.rules[0].clone();
        enabled_rule.enabled = true;
        let mut pack = ProtocolPack::empty("p2", "包");
        pack.rules.push(enabled_rule);
        assert!(execute_with(&engine, &pack, &[0xaa], &disabled)
            .hits
            .is_empty());
    }

    #[test]
    fn reply_content_renders_checksum_placeholder() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut pack = ProtocolPack::empty("p", "包");
        pack.checksums.push(ChecksumDef {
            name: "sum".to_string(),
            algorithm: "SUM8".to_string(),
            range_from: 0,
            range_to: -2,
            write_offset: -1,
            write_bytes: 1,
            endian: crate::pack::model::Endian::None,
            params: None,
        });
        pack.rules.push(make_rule(
            "r",
            0,
            false,
            prefix_condition("AA"),
            reply("AA${checksum:sum}"),
        ));

        let engine = RuleEngine::new();
        let execution = execute(&engine, &pack, &[0xaa]);
        assert_eq!(execution.hits[0].reply_data, vec![0xaa, 0xaa]);
    }

    #[test]
    fn template_reply_builds_frame() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.layouts.push(Layout {
            id: "main".to_string(),
            name: "主布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields: vec![FieldSpec {
                name: "value".to_string(),
                name_zh: "值".to_string(),
                kind: FieldKind::U8,
                offset: Some(0),
                length: Some(1),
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
            values: Map::new(),
        });
        let mut action = reply("");
        action.content = None;
        action.template_id = Some("t".to_string());
        action.values = Some(
            [("value".to_string(), Value::from(5))]
                .into_iter()
                .collect(),
        );
        pack.rules
            .push(make_rule("r", 0, false, prefix_condition("AA"), action));

        let engine = RuleEngine::new();
        let execution = execute(&engine, &pack, &[0xaa]);
        assert_eq!(execution.hits[0].reply_data, vec![5]);
    }

    /// 构造一个模板回复引用连接变量的协议包。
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
        let mut action = reply("");
        action.content = None;
        action.template_id = Some("t".to_string());
        pack.rules
            .push(make_rule("r", 0, false, prefix_condition("AA"), action));
        pack
    }

    /// 使用指定连接变量执行规则。
    fn execute_with_conn_vars(
        engine: &RuleEngine,
        pack: &ProtocolPack,
        connection_name: &str,
        conn_vars: &BTreeMap<String, String>,
    ) -> RuleExecution {
        let overrides = BTreeMap::new();
        let input = RuleInput {
            connection_id: "conn_1",
            peer_id: Some("peer_1"),
            source: Some("127.0.0.1:1"),
            data: &[0xaa],
            rx: None,
            overrides: &overrides,
            layout_id: None,
            conn_vars: Some(conn_vars),
            connection_name: Some(connection_name),
        };
        engine.execute(pack, &input).expect("执行规则")
    }

    #[test]
    fn template_reply_uses_connection_variables() {
        let pack = connection_variable_pack();
        let engine = RuleEngine::new();
        let conn_vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let execution = execute_with_conn_vars(&engine, &pack, "一号枪", &conn_vars);
        assert!(execution.failures.is_empty());
        assert_eq!(execution.hits[0].reply_data, b"A1".to_vec());
    }

    #[test]
    fn missing_connection_variable_fails_without_reply() {
        let pack = connection_variable_pack();
        let engine = RuleEngine::new();
        let execution = execute_with_conn_vars(&engine, &pack, "二号枪", &BTreeMap::new());
        assert!(execution.hits.is_empty());
        assert_eq!(execution.failures.len(), 1);
        let error = &execution.failures[0].error;
        assert_eq!(error.code, ErrorCode::RuleFailed);
        assert!(error.message.contains("枪号"));
        assert!(error.message.contains("二号枪"));
    }

    fn execute_with_role(
        engine: &RuleEngine,
        pack: &ProtocolPack,
        conn_vars: &BTreeMap<String, String>,
        role: Option<ConnectionRole>,
    ) -> RuleExecution {
        let overrides = BTreeMap::new();
        let input = RuleInput {
            connection_id: "conn_1",
            peer_id: Some("peer_1"),
            source: Some("127.0.0.1:1"),
            data: &[0xaa],
            rx: None,
            overrides: &overrides,
            layout_id: None,
            conn_vars: Some(conn_vars),
            connection_name: Some("一号枪"),
        };
        engine
            .execute_with_role(pack, &input, role)
            .expect("执行规则")
    }

    #[test]
    fn server_broadcast_reply_referencing_client_variable_fails() {
        for target in [ReplyTarget::All, ReplyTarget::Default] {
            let mut pack = connection_variable_pack();
            pack.rules[0].reply.target = target;
            let engine = RuleEngine::new();
            let conn_vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
            let execution = execute_with_role(&engine, &pack, &conn_vars, Some(ConnectionRole::Server));
            assert!(execution.hits.is_empty(), "广播引用客户端参数不应命中回复");
            assert_eq!(execution.failures.len(), 1);
            let error = &execution.failures[0].error;
            assert_eq!(error.code, ErrorCode::RuleFailed);
            assert!(error.message.contains("广播"));
            assert!(error.message.contains("枪号"));
            assert!(error.message.contains("来源"));
        }
    }

    #[test]
    fn client_role_broadcast_with_client_variable_still_works() {
        let mut pack = connection_variable_pack();
        pack.rules[0].reply.target = ReplyTarget::All;
        let engine = RuleEngine::new();
        let conn_vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let execution = execute_with_role(&engine, &pack, &conn_vars, Some(ConnectionRole::Client));
        assert!(execution.failures.is_empty());
        assert_eq!(execution.hits[0].reply_data, b"A1".to_vec());
    }

    #[test]
    fn server_broadcast_with_server_variable_still_works() {
        let mut pack = connection_variable_pack();
        pack.variables[0].scope = Some(crate::vars::VariableScope::Server);
        pack.rules[0].reply.target = ReplyTarget::All;
        let engine = RuleEngine::new();
        let conn_vars = BTreeMap::from([("pileNo".to_string(), "P1".to_string())]);
        let execution = execute_with_role(&engine, &pack, &conn_vars, Some(ConnectionRole::Server));
        assert!(execution.failures.is_empty());
        assert_eq!(execution.hits[0].reply_data, b"P1".to_vec());
    }
}
