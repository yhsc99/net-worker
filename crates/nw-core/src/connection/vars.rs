//! 连接变量写入校验。
//!
//! 界面命令与 MCP 共用这一套规则：变量清单由协议包「变量」面板声明，
//! 连接只给「每条连接填写」的变量填值。违规写入返回 `INVALID_ARGUMENT`
//! 并说明可用名称，不静默丢弃。

use std::collections::BTreeMap;

use crate::error::CoreError;
use crate::message::{FieldStatus, ParsedField};
use crate::pack::model::ProtocolPack;
use crate::vars::{ConnectionRole, VariableDef, MAX_CONNECTION_VAR_VALUE_CHARS};

/// 校验连接值表与协议包变量声明是否一致（不区分连接角色）。
pub fn validate(
    vars: &BTreeMap<String, String>,
    pack: Option<&ProtocolPack>,
) -> Result<(), CoreError> {
    validate_for(vars, pack, None)
}

/// 按连接角色校验连接值表与协议包变量声明。
///
/// 规则：
/// - 未绑定协议包时不允许有值；
/// - 键必须是协议包里当前连接角色适用的「每条连接填写」变量；
/// - 当前角色适用且没有默认值（必填）时必须填值；
/// - 值不得包含占位符起始符，长度不超过 256 个字符。
pub fn validate_for(
    vars: &BTreeMap<String, String>,
    pack: Option<&ProtocolPack>,
    role: Option<ConnectionRole>,
) -> Result<(), CoreError> {
    let Some(pack) = pack else {
        if vars.is_empty() {
            return Ok(());
        }
        return Err(CoreError::invalid_argument(
            "连接还没有绑定协议包，不能填写变量；请先选择协议包",
        ));
    };

    for key in vars.keys() {
        let applicable = pack
            .find_variable(key)
            .filter(|variable| variable.is_connection())
            .filter(|variable| variable.applies_to_role(role))
            .is_some();
        if !applicable {
            return Err(CoreError::with_detail(
                crate::error::ErrorCode::InvalidArgument,
                format!(
                    "协议包「{}」没有「{}」这个每条连接填写的变量（{}适用端）；可以填写：{}",
                    pack.name,
                    key,
                    role.map(|value| value.label_zh()).unwrap_or("当前"),
                    legal_names(pack, role)
                ),
                serde_json::json!({ "legalNames": legal_names_json(pack, role) }),
            ));
        }
    }

    for variable in pack.connection_variables_for(role) {
        let value = vars
            .get(&variable.name)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty());
        if value.is_none() {
            if variable.requires_connection_value() {
                return Err(CoreError::with_detail(
                    crate::error::ErrorCode::InvalidArgument,
                    format!("必填变量「{}」还没有填值", variable.display_name()),
                    serde_json::json!({
                        "name": variable.name,
                        "nameZh": variable.display_name(),
                        "required": true,
                    }),
                ));
            }
            continue;
        }
        let value = vars.get(&variable.name).expect("已确认存在");
        check_value(variable, value)?;
    }
    Ok(())
}

/// 校验服务端连接上单个 peer 的客户端参数。
///
/// 键必须是协议包里客户端适用端（客户端或两端）的「每条连接填写」变量；
/// 值不得包含占位符，长度不超过 256 个字符。允许只填写部分变量。
pub fn validate_peer_vars(
    vars: &BTreeMap<String, String>,
    pack: Option<&ProtocolPack>,
) -> Result<(), CoreError> {
    let Some(pack) = pack else {
        if vars.is_empty() {
            return Ok(());
        }
        return Err(CoreError::invalid_argument(
            "连接还没有绑定协议包，不能填写 peer 参数；请先选择协议包",
        ));
    };

    for key in vars.keys() {
        let applicable = pack
            .find_variable(key)
            .filter(|variable| variable.is_connection())
            .filter(|variable| variable.applies_to_role(Some(ConnectionRole::Client)))
            .is_some();
        if !applicable {
            return Err(CoreError::with_detail(
                crate::error::ErrorCode::InvalidArgument,
                format!(
                    "协议包「{}」没有「{}」这个客户端参数；可以填写：{}",
                    pack.name,
                    key,
                    legal_names(pack, Some(ConnectionRole::Client))
                ),
                serde_json::json!({
                    "legalNames": legal_names_json(pack, Some(ConnectionRole::Client))
                }),
            ));
        }
    }
    for (key, value) in vars {
        let variable = pack.find_variable(key).expect("已确认存在");
        check_value(variable, value)?;
    }
    Ok(())
}

/// 从拆解字段提取客户端适用端变量的同名字段值，并合并进已有 peer 参数。
///
/// 仅提取解析成功且展示文本非空的字段；同名字段重复出现时以后者覆盖前者，
/// 提取结果覆盖已有同名 peer 参数。未在协议包声明或仅服务端适用的字段忽略。
pub fn merge_extracted_peer_vars(
    pack: &ProtocolPack,
    fields: &[ParsedField],
    existing: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut merged = existing.clone();
    collect_extracted_fields(pack, fields, &mut merged);
    merged
}

/// 递归收集同名字段值。
fn collect_extracted_fields(
    pack: &ProtocolPack,
    fields: &[ParsedField],
    target: &mut BTreeMap<String, String>,
) {
    for field in fields {
        if field.status == FieldStatus::Ok {
            let value = field.display.trim();
            if !value.is_empty() {
                if let Some(variable) = pack.find_variable(&field.name) {
                    if variable.is_connection()
                        && variable.applies_to_role(Some(ConnectionRole::Client))
                    {
                        target.insert(variable.name.clone(), value.to_string());
                    }
                }
            }
        }
        collect_extracted_fields(pack, &field.children, target);
    }
}

/// 校验单个连接变量取值。
fn check_value(variable: &VariableDef, value: &str) -> Result<(), CoreError> {
    let reason = if value.trim().is_empty() {
        Some("不能为空".to_string())
    } else if value.chars().count() > MAX_CONNECTION_VAR_VALUE_CHARS {
        Some(format!(
            "不能超过 {MAX_CONNECTION_VAR_VALUE_CHARS} 个字符"
        ))
    } else if value.contains("${") {
        Some("不能包含占位符，请直接填写实际内容".to_string())
    } else {
        None
    };
    match reason {
        None => Ok(()),
        Some(reason) => Err(CoreError::with_detail(
            crate::error::ErrorCode::InvalidArgument,
            format!("变量「{}」的值{reason}", variable.display_name()),
            serde_json::json!({
                "name": variable.name,
                "nameZh": variable.display_name(),
            }),
        )),
    }
}

/// 可填变量的展示名清单。
fn legal_names(pack: &ProtocolPack, role: Option<ConnectionRole>) -> String {
    let names = pack
        .connection_variables_for(role)
        .map(|variable| variable.display_name().to_string())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return "协议包没有这类变量".to_string();
    }
    names.join("、")
}

/// 可填变量名数组，供 MCP 客户端程序化读取。
fn legal_names_json(pack: &ProtocolPack, role: Option<ConnectionRole>) -> serde_json::Value {
    serde_json::Value::Array(
        pack.connection_variables_for(role)
            .map(|variable| serde_json::Value::String(variable.name.clone()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::{VariableKind, VariableScope};
    use serde_json::json;

    fn variable(name: &str, default: Option<&str>) -> VariableDef {
        VariableDef {
            name: name.to_string(),
            name_zh: Some("枪号".to_string()),
            kind: VariableKind::Connection,
            value: default.map(|value| json!(value)),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        }
    }

    fn pack_with(variables: Vec<VariableDef>) -> ProtocolPack {
        let mut pack = ProtocolPack::empty("p", "示例包");
        pack.variables = variables;
        pack
    }

    #[test]
    fn unbound_pack_rejects_values() {
        let vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let error = validate(&vars, None).expect_err("未绑包");
        assert!(error.message.contains("没有绑定协议包"));
    }

    #[test]
    fn undeclared_key_lists_legal_names() {
        let pack = pack_with(vec![variable("pileNo", None)]);
        let vars = BTreeMap::from([("gunNo".to_string(), "02".to_string())]);
        let error = validate(&vars, Some(&pack)).expect_err("未声明键");
        assert!(error.message.contains("gunNo"));
        assert!(error.message.contains("枪号"));
        assert_eq!(
            error.detail.as_ref().expect("detail")["legalNames"][0],
            "pileNo"
        );
    }

    #[test]
    fn non_connection_variable_is_rejected() {
        let mut pack = pack_with(vec![variable("pileNo", None)]);
        pack.variables.push(VariableDef {
            name: "seq".to_string(),
            name_zh: None,
            kind: VariableKind::AutoSeq,
            value: None,
            initial: Some(1),
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        });
        let vars = BTreeMap::from([("seq".to_string(), "1".to_string())]);
        let error = validate(&vars, Some(&pack)).expect_err("常量变量不能由连接填");
        assert!(error.message.contains("每条连接填写"));
    }

    #[test]
    fn required_without_value_or_default_is_rejected() {
        let pack = pack_with(vec![variable("pileNo", None)]);
        let error = validate(&BTreeMap::new(), Some(&pack)).expect_err("必填未填");
        assert!(error.message.contains("枪号"));
    }

    #[test]
    fn optional_with_default_can_be_left_empty() {
        let pack = pack_with(vec![variable("model", Some("T-100"))]);
        validate(&BTreeMap::new(), Some(&pack)).expect("有默认值就是选填");
    }

    #[test]
    fn values_are_literal_and_bounded() {
        let pack = pack_with(vec![variable("text", None)]);

        let placeholder = validate(
            &BTreeMap::from([("text".to_string(), "A${seq}".to_string())]),
            Some(&pack),
        )
        .expect_err("占位符");
        assert!(placeholder.message.contains("不能包含占位符"));

        let too_long = validate(
            &BTreeMap::from([("text".to_string(), "x".repeat(257))]),
            Some(&pack),
        )
        .expect_err("超长");
        assert!(too_long.message.contains("256"));
    }

    fn scoped(name: &str, scope: Option<VariableScope>) -> VariableDef {
        let mut item = variable(name, None);
        item.scope = scope;
        item
    }

    #[test]
    fn server_role_ignores_client_only_required_variables() {
        let pack = pack_with(vec![scoped("pileNo", None)]);
        validate_for(&BTreeMap::new(), Some(&pack), Some(ConnectionRole::Server))
            .expect("服务端不要求客户端必填变量");
        let error = validate_for(
            &BTreeMap::from([("pileNo".to_string(), "A1".to_string())]),
            Some(&pack),
            Some(ConnectionRole::Server),
        )
        .expect_err("服务端不能写客户端变量");
        assert!(error.message.contains("服务端"));
        assert_eq!(
            error.detail.as_ref().expect("detail")["legalNames"]
                .as_array()
                .map(Vec::len),
            Some(0)
        );
    }

    #[test]
    fn client_role_ignores_server_only_required_variables() {
        let pack = pack_with(vec![scoped(
            "platformNo",
            Some(VariableScope::Server),
        )]);
        validate_for(&BTreeMap::new(), Some(&pack), Some(ConnectionRole::Client))
            .expect("客户端不要求服务端参数");
        validate_for(
            &BTreeMap::new(),
            Some(&pack),
            Some(ConnectionRole::Server),
        )
        .expect_err("服务端仍要求服务端参数");
        validate_for(
            &BTreeMap::from([("platformNo".to_string(), "P1".to_string())]),
            Some(&pack),
            Some(ConnectionRole::Server),
        )
        .expect("服务端填写服务端参数");
    }

    #[test]
    fn both_scope_requires_value_on_both_roles() {
        let pack = pack_with(vec![scoped("common", Some(VariableScope::Both))]);
        for role in [ConnectionRole::Client, ConnectionRole::Server] {
            validate_for(&BTreeMap::new(), Some(&pack), Some(role))
                .expect_err("两端参数在任一端都必填");
            validate_for(
                &BTreeMap::from([("common".to_string(), "C1".to_string())]),
                Some(&pack),
                Some(role),
            )
            .expect("两端参数填值通过");
        }
    }

    #[test]
    fn peer_vars_validate_client_scope_only() {
        let pack = pack_with(vec![
            scoped("pileNo", None),
            scoped("platformNo", Some(VariableScope::Server)),
            scoped("common", Some(VariableScope::Both)),
        ]);
        validate_peer_vars(&BTreeMap::new(), Some(&pack)).expect("允许为空或部分填写");
        validate_peer_vars(
            &BTreeMap::from([
                ("pileNo".to_string(), "A1".to_string()),
                ("common".to_string(), "C1".to_string()),
            ]),
            Some(&pack),
        )
        .expect("客户端与两端变量可写");

        let error = validate_peer_vars(
            &BTreeMap::from([("platformNo".to_string(), "P1".to_string())]),
            Some(&pack),
        )
        .expect_err("服务端变量不能写入 peer 参数");
        assert!(error.message.contains("客户端参数"));
        assert_eq!(
            error.detail.as_ref().expect("detail")["legalNames"][0],
            "pileNo"
        );

        let error = validate_peer_vars(
            &BTreeMap::from([("pileNo".to_string(), "${var:other}".to_string())]),
            Some(&pack),
        )
        .expect_err("占位符非法");
        assert!(error.message.contains("不能包含占位符"));

        let error = validate_peer_vars(
            &BTreeMap::from([("pileNo".to_string(), "A1".to_string())]),
            None,
        )
        .expect_err("未绑包不能写 peer 参数");
        assert!(error.message.contains("没有绑定协议包"));
    }

    #[test]
    fn extraction_merges_client_fields_only() {
        use crate::message::FieldStatus;
        let pack = pack_with(vec![
            scoped("pileNo", None),
            scoped("platformNo", Some(VariableScope::Server)),
            scoped("common", Some(VariableScope::Both)),
        ]);
        let field = |name: &str, display: &str, status: FieldStatus| ParsedField {
            index: 0,
            name: name.to_string(),
            name_zh: String::new(),
            offset: 0,
            length: 0,
            raw_hex: String::new(),
            display: display.to_string(),
            enum_label: None,
            unit: None,
            description: None,
            status,
            error: None,
            children: Vec::new(),
        };
        let fields = vec![
            field("pileNo", " A1 ", FieldStatus::Ok),
            field("platformNo", "P1", FieldStatus::Ok),
            field("pileNo", "失败", FieldStatus::Failed),
            ParsedField {
                children: vec![field("common", "C1", FieldStatus::Ok)],
                ..field("group", "", FieldStatus::Ok)
            },
        ];
        let existing = BTreeMap::from([
            ("pileNo".to_string(), "OLD".to_string()),
            ("keep".to_string(), "K".to_string()),
        ]);
        let merged = merge_extracted_peer_vars(&pack, &fields, &existing);
        assert_eq!(merged["pileNo"], "A1");
        assert_eq!(merged["common"], "C1");
        assert_eq!(merged["keep"], "K");
        assert!(!merged.contains_key("platformNo"));

        let unchanged = merge_extracted_peer_vars(&pack, &[], &existing);
        assert_eq!(unchanged, existing);
    }
}
