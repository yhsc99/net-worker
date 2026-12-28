//! 消息相关命令。
//!
//! 对应 DESIGN 第 10 节的 `send_message`、`list_messages`、`get_message`
//! 与 `clear_messages`。`send_message` 支持手工内容与协议包模板两种来源。

use std::collections::BTreeMap;

use nw_core::connection::SendRequest;
use nw_core::error::{CoreError, ErrorCode};
use nw_core::layout::{self, BuildOptions};
use nw_core::message::{
    normalize_command_code, Message, MessageOrigin, MessagePage, MessageQuery, SendMode,
};
use nw_core::pack::PackStore;
use nw_core::transport::SendTarget;
use serde_json::{Map, Value};
use tauri::State;

use crate::state::AppState;

use super::required;

/// 发送消息。
///
/// `mode`+`content` 与 `templateId`+`values` 二选一，同时给出返回
/// `INVALID_ARGUMENT`。模板来源按连接绑定协议包的布局组装后以 HEX 发送；
/// 连接未绑定或协议包不存在返回 `PACK_NOT_FOUND`，模板不存在返回 `NOT_FOUND`。
/// `origin` 仅允许 `MANUAL` 或 `AI`。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn send_message(
    state: State<'_, AppState>,
    connection_id: Option<String>,
    mode: Option<String>,
    content: Option<String>,
    target: Option<Value>,
    origin: Option<String>,
    template_id: Option<String>,
    values: Option<Value>,
    vars: Option<Value>,
) -> Result<Message, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let template_id = template_id.filter(|value| !value.trim().is_empty());
    let has_template = template_id.is_some();
    let has_values = values.as_ref().is_some_and(|value| !value.is_null());
    let has_vars = vars.as_ref().is_some_and(|value| !value.is_null());

    if has_template && (mode.is_some() || content.is_some()) {
        return Err(CoreError::invalid_argument(
            "mode+content 与 templateId+values 只能二选一",
        ));
    }
    if !has_template && (has_values || has_vars) {
        return Err(CoreError::invalid_argument(
            "values/vars 只能与 templateId 一起使用",
        ));
    }

    let request = if let Some(template_id) = template_id {
        build_template_request(
            &state,
            &connection_id,
            &template_id,
            values,
            vars,
            target,
            origin,
        )
        .await?
    } else {
        SendRequest {
            mode: parse_mode(mode)?,
            content: required(content, "content")?,
            target: parse_target(target)?,
            origin: parse_origin(origin)?,
        }
    };
    let manager = state.manager.clone();
    manager.send_message(&connection_id, request).await
}

/// 按连接绑定协议包组装模板报文并构造发送请求。
async fn build_template_request(
    state: &State<'_, AppState>,
    connection_id: &str,
    template_id: &str,
    values: Option<Value>,
    vars: Option<Value>,
    target: Option<Value>,
    origin: Option<String>,
) -> Result<SendRequest, CoreError> {
    let config = state.manager.get(connection_id)?.config;
    let target = parse_target(target)?;
    let pack_id = config
        .protocol_pack_id
        .clone()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| CoreError::new(ErrorCode::PackNotFound, "连接未绑定协议包"))?;
    let values = parse_values(values, "values")?;
    let variable_values = parse_vars(vars)?;
    let mut conn_vars = config.vars.clone();
    conn_vars.extend(
        state
            .manager
            .template_peer_vars_for_target(connection_id, &target)?,
    );

    let root = state.store.root().to_path_buf();
    let load_id = pack_id.clone();
    let pack = tokio::task::spawn_blocking(move || PackStore::new(root).load(&load_id))
        .await
        .map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("读取协议包任务失败：{error}"))
        })??;

    if pack.find_template(template_id).is_none() {
        return Err(CoreError::not_found(format!("模板不存在：{template_id}")));
    }

    let options = BuildOptions {
        layout_id: None,
        template_id: Some(template_id),
        values: Some(&values),
        variable_values: Some(&variable_values),
        conn_vars: Some(&conn_vars),
        connection_name: Some(&config.name),
        zero_fill_missing: false,
    };
    let built = state.with_template_runtime(connection_id, |runtime| {
        layout::build_frame(&pack, &options, None, runtime)
    })?;
    Ok(SendRequest {
        mode: SendMode::Hex,
        content: built.data_hex,
        target,
        origin: parse_origin(origin)?,
    })
}

/// 把模板取值解析为对象；省略或 `null` 视为空对象。
fn parse_values(values: Option<Value>, field: &str) -> Result<Map<String, Value>, CoreError> {
    match values {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(other) => Err(CoreError::invalid_argument(format!(
            "{field} 必须是对象：{other}"
        ))),
    }
}

/// 把协议包变量输入解析为按名称索引的表；省略或 `null` 视为空。
fn parse_vars(vars: Option<Value>) -> Result<BTreeMap<String, Value>, CoreError> {
    match vars {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => Ok(map.into_iter().collect()),
        Some(other) => Err(CoreError::invalid_argument(format!(
            "vars 必须是对象：{other}"
        ))),
    }
}

/// 分页查询消息。
#[tauri::command]
pub fn list_messages(
    state: State<'_, AppState>,
    connection_id: Option<String>,
    query: Option<MessageQuery>,
) -> Result<MessagePage, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let query = normalize_message_query(query.unwrap_or_default())?;
    state.manager.messages(&connection_id, &query)
}

/// 规范化查询条件中的命令码过滤文本：接受十进制或 `0x` 前缀十六进制。
fn normalize_message_query(mut query: MessageQuery) -> Result<MessageQuery, CoreError> {
    if let Some(raw) = query.command_code.as_deref() {
        query.command_code = Some(normalize_command_code(raw)?);
    }
    Ok(query)
}

/// 获取单条消息。
#[tauri::command]
pub fn get_message(
    state: State<'_, AppState>,
    connection_id: Option<String>,
    message_id: Option<String>,
) -> Result<Message, CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    let message_id = required(message_id, "messageId")?;
    state.manager.message(&connection_id, &message_id)
}

/// 清空连接消息缓冲。
#[tauri::command]
pub fn clear_messages(
    state: State<'_, AppState>,
    connection_id: Option<String>,
) -> Result<(), CoreError> {
    let connection_id = required(connection_id, "connectionId")?;
    state.manager.clear_messages(&connection_id)
}

/// 解析发送编码；缺省为 `TEXT`。
fn parse_mode(mode: Option<String>) -> Result<SendMode, CoreError> {
    let Some(raw) = mode else {
        return Ok(SendMode::default());
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "TEXT" => Ok(SendMode::Text),
        "HEX" => Ok(SendMode::Hex),
        "BASE64" => Ok(SendMode::Base64),
        other => Err(CoreError::invalid_argument(format!(
            "不支持的发送编码：{other}"
        ))),
    }
}

/// 解析发送来源；缺省为 `MANUAL`，只允许 `MANUAL` 与 `AI`。
fn parse_origin(origin: Option<String>) -> Result<MessageOrigin, CoreError> {
    let Some(raw) = origin else {
        return Ok(MessageOrigin::Manual);
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "MANUAL" => Ok(MessageOrigin::Manual),
        "AI" => Ok(MessageOrigin::Ai),
        other => Err(CoreError::invalid_argument(format!(
            "发送来源仅允许 MANUAL 或 AI：{other}"
        ))),
    }
}

/// 解析发送目标。
///
/// 支持三种简化写法：省略或 `DEFAULT`、对象 `{ type: "PEER", peerId }` /
/// `{ type: "ADDRESS", address }`、以及直接给出 `host:port` 字符串。
fn parse_target(target: Option<Value>) -> Result<SendTarget, CoreError> {
    match target {
        None | Some(Value::Null) => Ok(SendTarget::Default),
        Some(Value::String(text)) => parse_target_text(&text),
        Some(Value::Object(map)) => parse_target_object(&map),
        Some(other) => Err(CoreError::invalid_argument(format!(
            "发送目标格式非法：{other}"
        ))),
    }
}

/// 解析字符串形式的目标；空串与 `DEFAULT` 表示默认目标。
fn parse_target_text(text: &str) -> Result<SendTarget, CoreError> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("DEFAULT") {
        Ok(SendTarget::Default)
    } else {
        Ok(SendTarget::Address {
            address: trimmed.to_string(),
        })
    }
}

/// 解析对象形式的目标。
fn parse_target_object(map: &Map<String, Value>) -> Result<SendTarget, CoreError> {
    let kind = map
        .get("type")
        .or_else(|| map.get("kind"))
        .and_then(Value::as_str)
        .map(|value| value.trim().to_ascii_uppercase());

    match kind.as_deref() {
        Some("DEFAULT") => Ok(SendTarget::Default),
        Some("PEER") => peer_target(map),
        Some("ADDRESS") | Some("REMOTE") => address_target(map),
        Some("CUSTOM") => Ok(SendTarget::Custom(
            map.get("value").cloned().unwrap_or(Value::Null),
        )),
        Some(other) => Err(CoreError::invalid_argument(format!(
            "不支持的发送目标类型：{other}"
        ))),
        None if map.contains_key("peerId") => peer_target(map),
        None if map.contains_key("address") => address_target(map),
        None => Err(CoreError::invalid_argument(
            "发送目标对象缺少 type/peerId/address",
        )),
    }
}

/// 从对象读取 `peerId` 构造 peer 目标。
fn peer_target(map: &Map<String, Value>) -> Result<SendTarget, CoreError> {
    let peer_id = map
        .get("peerId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CoreError::invalid_argument("发送目标缺少 peerId"))?;
    Ok(SendTarget::Peer {
        peer_id: peer_id.to_string(),
    })
}

/// 从对象读取 `address` 构造地址目标。
fn address_target(map: &Map<String, Value>) -> Result<SendTarget, CoreError> {
    let address = map
        .get("address")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CoreError::invalid_argument("发送目标缺少 address"))?;
    Ok(SendTarget::Address {
        address: address.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mode_defaults_and_accepts_all_values() {
        assert_eq!(parse_mode(None).expect("默认编码"), SendMode::Text);
        assert_eq!(
            parse_mode(Some("hex".to_string())).expect("HEX"),
            SendMode::Hex
        );
        assert_eq!(
            parse_mode(Some("BASE64".to_string())).expect("BASE64"),
            SendMode::Base64
        );
        assert_eq!(
            parse_mode(Some("bogus".to_string()))
                .expect_err("未知编码")
                .code,
            nw_core::error::ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn origin_only_allows_manual_and_ai() {
        assert_eq!(parse_origin(None).expect("默认来源"), MessageOrigin::Manual);
        assert_eq!(
            parse_origin(Some("ai".to_string())).expect("AI"),
            MessageOrigin::Ai
        );
        assert!(parse_origin(Some("SYSTEM".to_string())).is_err());
    }

    #[test]
    fn template_values_and_vars_accept_objects() {
        let values =
            parse_values(Some(json!({ "value": 1, "name": "abc" })), "values").expect("模板取值");
        assert_eq!(values["value"], json!(1));
        assert!(parse_vars(None).expect("空变量").is_empty());
        assert!(parse_values(None, "values").expect("空取值").is_empty());
        assert!(parse_values(Some(json!(1)), "values").is_err());
        assert!(parse_vars(Some(json!("bad"))).is_err());
    }

    #[test]
    fn list_messages_normalizes_hex_command_code_filter() {
        let normalized = normalize_message_query(MessageQuery {
            command_code: Some("0x13".to_string()),
            ..MessageQuery::default()
        })
        .expect("十六进制命令码");
        assert_eq!(normalized.command_code.as_deref(), Some("19"));

        let mut message = Message::from_bytes(
            "conn_1",
            None,
            nw_core::message::Direction::Rx,
            nw_core::message::MessageOrigin::Manual,
            &[0x13],
            None,
            None,
        );
        message.command_code = Some("19".to_string());
        assert!(message.matches(&normalized));

        let invalid = normalize_message_query(MessageQuery {
            command_code: Some("0xzz".to_string()),
            ..MessageQuery::default()
        })
        .expect_err("非法命令码");
        assert_eq!(invalid.code, ErrorCode::InvalidArgument);
        let empty = normalize_message_query(MessageQuery {
            command_code: Some(" ".to_string()),
            ..MessageQuery::default()
        })
        .expect_err("空命令码");
        assert_eq!(empty.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn target_forms_map_to_send_target() {
        assert_eq!(parse_target(None).expect("默认目标"), SendTarget::Default);
        assert_eq!(
            parse_target(Some(json!("default"))).expect("字符串默认"),
            SendTarget::Default
        );
        assert_eq!(
            parse_target(Some(json!("127.0.0.1:9000"))).expect("地址字符串"),
            SendTarget::Address {
                address: "127.0.0.1:9000".to_string()
            }
        );
        assert_eq!(
            parse_target(Some(json!({ "peerId": "peer_1" }))).expect("peer 对象"),
            SendTarget::Peer {
                peer_id: "peer_1".to_string()
            }
        );
        assert_eq!(
            parse_target(Some(json!({ "type": "ADDRESS", "address": "10.0.0.2:80" })))
                .expect("地址对象"),
            SendTarget::Address {
                address: "10.0.0.2:80".to_string()
            }
        );
        assert!(parse_target(Some(json!({ "type": "PEER" }))).is_err());
    }
}
