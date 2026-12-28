//! MCP 应用接入。
//!
//! 本模块把 Tauri 共享状态适配为 [`nw_mcp::McpBackend`]，负责：
//! - 启动/停止本机 Streamable HTTP 服务（仅绑定 `127.0.0.1`）；
//! - 实现 `--mcp-stdio` 桥接入口；
//! - 在 `mcpEnabled=false` 时让所有 MCP 调用返回 `MCP_DISABLED`。

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Arc;

use nw_core::connection::{
    ConnectionConfig, ConnectionDraft, ConnectionStatus, DisconnectReason, PeriodicSend,
};
use nw_core::error::{CoreError, ErrorCode};
use nw_core::event::{Event, EventFilter, EventKind};
use nw_core::framing::{self, FramingConfig};
use nw_core::layout::{self, BuildOptions};
use nw_core::message::{
    normalize_command_code, Direction, Message, MessageOrigin, MessageQuery, SendMode,
};
use nw_core::pack::{self, ConflictPolicy, PackStore, ProtocolPack};
use nw_core::rule::{run_test, RuleStatus, TestRunRequest};
use nw_core::settings::Settings;
use nw_core::storage::JsonStore;
use nw_core::transport::{self, ConnectionState, SendTarget};
use nw_core::vars::VarRuntime;
use nw_mcp::http::{self, McpHttpServer};
use nw_mcp::{BoxFuture, McpBackend};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Manager};

use crate::events::{data_action, data_category, data_source, emit_data_changed};
use crate::state::AppState;
use crate::MCP_PORT_ENV;

/// 内置分帧类型清单。
const FRAMINGS: &[&str] = &["RAW", "LENGTH_PREFIX", "LINE"];
/// v1 字段类型清单，与 DESIGN 6.8 一致。
const FIELD_TYPES: &[&str] = &[
    "U8",
    "U16BE",
    "U16LE",
    "U32BE",
    "U32LE",
    "U64BE",
    "U64LE",
    "I8",
    "I16BE",
    "I16LE",
    "I32BE",
    "I32LE",
    "I64BE",
    "I64LE",
    "ASCII",
    "UTF8",
    "BCD",
    "TIME_BCD8",
    "TIME_UNIX",
    "HEX",
    "BITFIELD",
    "REPEAT",
];
/// v1 变量类型清单。
const VARIABLE_KINDS: &[&str] = &["AUTO_SEQ", "CONSTANT", "INPUT"];
/// wait_events 默认单次上限。
const DEFAULT_WAIT_LIMIT: usize = 100;
/// wait_events 单次上限。
const MAX_WAIT_LIMIT: usize = 1_000;
/// wait_events 最长超时（毫秒）。
const MAX_WAIT_TIMEOUT_MS: u64 = 300_000;

/// 解析 MCP 端口：`NW_MCP_PORT` 优先，其次 `Settings.mcpPort`。
pub fn resolve_mcp_port(settings: &Settings) -> u16 {
    std::env::var(MCP_PORT_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port > 0)
        .unwrap_or(settings.mcp_port)
}

/// 基于共享状态创建 MCP 后端。
pub struct TauriMcpBackend {
    app: AppHandle,
}

impl TauriMcpBackend {
    /// 创建后端。
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    /// 执行一个后端操作。
    async fn dispatch(&self, operation: &str, params: Value) -> Result<Value, CoreError> {
        let state = self.app.state::<AppState>();
        let settings = state.settings()?;
        if !settings.mcp_enabled {
            return Err(CoreError::new(
                ErrorCode::McpDisabled,
                "MCP 已禁用：请在设置中开启 mcpEnabled，或重启后再试",
            ));
        }

        match operation {
            "list_connections" => to_value(state.manager.list()?),
            "create_connection" => {
                let draft: ConnectionDraft = from_value(params, "create_connection")?;
                let view = state.manager.create(draft).await?;
                emit_data_changed(
                    &self.app,
                    data_category::CONNECTIONS,
                    data_action::CREATED,
                    data_source::MCP,
                    Some(view.config.id.clone()),
                );
                to_value(view)
            }
            "update_connection" => {
                let connection_id = required_str(&params, "connectionId")?;
                let current = state.manager.get(&connection_id)?.config;
                let config = merge_connection(current, &params)?;
                let view = state.manager.update(&connection_id, config).await?;
                emit_data_changed(
                    &self.app,
                    data_category::CONNECTIONS,
                    data_action::UPDATED,
                    data_source::MCP,
                    Some(connection_id),
                );
                to_value(view)
            }
            "delete_connection" => {
                let connection_id = required_str(&params, "connectionId")?;
                state.manager.delete(&connection_id).await?;
                emit_data_changed(
                    &self.app,
                    data_category::CONNECTIONS,
                    data_action::DELETED,
                    data_source::MCP,
                    Some(connection_id),
                );
                Ok(Value::Null)
            }
            "start_connection" => {
                let connection_id = required_str(&params, "connectionId")?;
                to_value(state.manager.start(&connection_id).await?)
            }
            "stop_connection" => {
                let connection_id = required_str(&params, "connectionId")?;
                to_value(state.manager.stop(&connection_id).await?)
            }
            "list_peers" => {
                let connection_id = required_str(&params, "connectionId")?;
                to_value(state.manager.peers(&connection_id)?)
            }
            "send_message" => self.send_message(&state, params).await,
            "send_and_wait" => self.send_and_wait(&state, params).await,
            "list_messages" => {
                let connection_id = required_str(&params, "connectionId")?;
                let query = parse_message_query(params.get("query"))?;
                to_value(state.manager.messages(&connection_id, &query)?)
            }
            "get_message" => {
                let connection_id = required_str(&params, "connectionId")?;
                let message_id = required_str(&params, "messageId")?;
                to_value(state.manager.message(&connection_id, &message_id)?)
            }
            "clear_messages" => {
                let connection_id = required_str(&params, "connectionId")?;
                state.manager.clear_messages(&connection_id)?;
                Ok(Value::Null)
            }
            "parse_frame" => self.parse_frame(&state, params).await,
            "build_frame" => self.build_frame(&state, params).await,
            "list_templates" => {
                let pack_id = required_str(&params, "packId")?;
                let pack = load_pack(&state, pack_id).await?;
                to_value(pack::template_infos(&pack))
            }
            "list_packs" => self.list_packs(&state).await,
            "get_pack" => {
                let pack_id = required_str(&params, "packId")?;
                to_value(load_pack(&state, pack_id).await?)
            }
            "get_pack_guide" => {
                let pack_id = required_str(&params, "packId")?;
                let root = state.store.root().to_path_buf();
                let guide = load_pack_guide(root, pack_id).await?;
                to_value(guide)
            }
            "validate_pack" => validate_pack_source(&params).await,
            "suggest_pack_from_samples" => {
                let request: pack::SuggestRequest =
                    from_value(params, "suggest_pack_from_samples")?;
                to_value(pack::suggest_from_samples(&request)?)
            }
            "import_pack" => {
                let root = state.store.root().to_path_buf();
                let saved = import_pack_to_store(root, &params).await?;
                emit_data_changed(
                    &self.app,
                    data_category::PACKS,
                    data_action::IMPORTED,
                    data_source::MCP,
                    Some(saved.id.clone()),
                );
                to_value(pack::PackSummary::from_pack(&saved, true))
            }
            "export_pack" => {
                let pack_id = required_str(&params, "packId")?;
                to_value(load_pack(&state, pack_id).await?)
            }
            "save_pack" => {
                let root = state.store.root().to_path_buf();
                let saved = save_pack_to_store(root, &params).await?;
                emit_data_changed(
                    &self.app,
                    data_category::PACKS,
                    data_action::UPDATED,
                    data_source::MCP,
                    Some(saved.id.clone()),
                );
                to_value(pack::PackSummary::from_pack(&saved, true))
            }
            "delete_pack" => {
                let pack_id = required_str(&params, "packId")?;
                let root = state.store.root().to_path_buf();
                let target = pack_id.clone();
                spawn_blocking(move || PackStore::new(root).delete(&target)).await??;
                emit_data_changed(
                    &self.app,
                    data_category::PACKS,
                    data_action::DELETED,
                    data_source::MCP,
                    Some(pack_id),
                );
                Ok(Value::Null)
            }
            "list_rules" => self.list_rules(&state, params).await,
            "set_rule_enabled" => {
                let connection_id = required_str(&params, "connectionId")?;
                let rule_id = required_str(&params, "ruleId")?;
                let enabled = required_bool(&params, "enabled")?;
                state
                    .manager
                    .set_rule_enabled(&connection_id, &rule_id, enabled)
                    .await?;
                Ok(Value::Null)
            }
            "test_rule" => self.test_rule(&state, params).await,
            "get_state" => self.get_state(&state).await,
            "wait_events" => wait_events(&state, params).await,
            "get_capabilities" => to_value(self.capabilities(&settings)),
            "list_algorithms" => to_value(nw_core::algo::list_algorithms(
                &state.store.root().to_path_buf(),
            )),
            "test_algorithm" => {
                let algorithm_id = required_str(&params, "algorithmId")?;
                let data_hex = required_str(&params, "dataHex")?;
                let values = match params.get("params") {
                    None | Some(Value::Null) => None,
                    Some(Value::Object(map)) => Some(map.clone()),
                    Some(_) => {
                        return Err(CoreError::invalid_argument("params 必须是对象"));
                    }
                };
                to_value(
                    spawn_blocking(move || {
                        nw_core::algo::test_algorithm(&algorithm_id, &data_hex, values.as_ref())
                    })
                    .await??,
                )
            }
            other => Err(CoreError::invalid_argument(format!(
                "未知 MCP 操作：{other}"
            ))),
        }
    }

    /// 发送消息；来源固定为 AI。
    async fn send_message(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        to_value(send_message_request(state, &params).await?)
    }

    /// 发送模板并等待命令码匹配的回复。
    async fn send_and_wait(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        let connection_id = required_str(&params, "connectionId")?;
        let expect_cmd = normalize_command_code(&required_str(&params, "expectCmd")?)?;
        let timeout_ms = params
            .get("timeoutMs")
            .and_then(Value::as_u64)
            .ok_or_else(|| CoreError::invalid_argument("缺少参数：timeoutMs"))?;
        if timeout_ms == 0 {
            return Err(CoreError::invalid_argument("timeoutMs 必须大于 0"));
        }
        let timeout_ms = timeout_ms.min(MAX_WAIT_TIMEOUT_MS);

        let view = state.manager.get(&connection_id)?;
        let connection_name = view.config.name.clone();
        if view
            .config
            .protocol_pack_id
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err(CoreError::new(
                ErrorCode::PackNotFound,
                "连接未绑定协议包，无法按命令码匹配回复",
            ));
        }
        if !matches!(
            view.status.state,
            ConnectionState::Connected | ConnectionState::Listening
        ) {
            return Err(connection_disconnected_error(
                &connection_id,
                &connection_name,
                &view.status,
                None,
                &expect_cmd,
                timeout_ms,
                None,
            ));
        }

        let cursor = state.events.latest_cursor()?;
        let sent = send_message_request(state, &params).await?;

        let filter = EventFilter {
            kinds: Some(vec![
                EventKind::Message,
                EventKind::ConnectionState,
            ]),
            connection_ids: Some(vec![connection_id.clone()]),
        };
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        let mut cursor = cursor;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let waited = state.events.wait(cursor, &filter, remaining).await?;
            cursor = waited.cursor;
            // 同批事件里先判回复：已收到期望回复时优先成功，不被随后的关闭事件覆盖。
            if let Some(reply) = find_reply(&waited.events, &expect_cmd) {
                return Ok(json!({ "sent": sent, "reply": reply, "cursor": cursor }));
            }
            if let Some(status) = find_disconnect(&waited.events) {
                return Err(connection_disconnected_error(
                    &connection_id,
                    &connection_name,
                    &status,
                    Some(sent.message_id.as_str()),
                    &expect_cmd,
                    timeout_ms,
                    Some(cursor),
                ));
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
        }

        let latest = state.manager.get(&connection_id)?;
        let summary = disconnect_summary(&latest.status);
        Err(CoreError::with_detail(
            ErrorCode::NotFound,
            format!(
                "等待回复超时：{timeout_ms} 毫秒内没有收到命令码为 {expect_cmd} 的回复（已发送消息 {}）；当前连接状态：{}",
                sent.message_id, summary
            ),
            json!({
                "connectionId": connection_id,
                "expectCmd": expect_cmd,
                "timeoutMs": timeout_ms,
                "cursor": cursor,
                "sentMessageId": sent.message_id,
                "connectionStatus": latest.status,
            }),
        ))
    }

    /// 离线拆解。
    async fn parse_frame(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        let pack_id = required_str(&params, "packId")?;
        let data_hex = required_str(&params, "dataHex")?;
        let direction = parse_direction(optional_str(&params, "direction"))?;
        let data = decode_hex(&data_hex)?;
        let pack = load_pack(state, pack_id).await?;
        let layout_id = optional_str(&params, "layoutId").filter(|value| !value.is_empty());
        // 脚本算法在阻塞线程池执行，避免占用异步反应堆。
        let parsed = spawn_blocking(move || match layout_id {
            Some(layout_id) => layout::parse_with_layout(&pack, &layout_id, &data),
            None => Ok(layout::parse_frame(&pack, &data, direction)),
        })
        .await??;
        to_value(parsed)
    }

    /// 组装报文。
    async fn build_frame(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        let pack_id = required_str(&params, "packId")?;
        let values = match params.get("values") {
            None | Some(Value::Null) => Map::new(),
            Some(value) => parse_values(value.clone())?,
        };
        let vars = parse_vars(params.get("vars").cloned())?;
        let layout_id = optional_str(&params, "layoutId").filter(|value| !value.is_empty());
        let template_id = optional_str(&params, "templateId").filter(|value| !value.is_empty());
        let pack = load_pack(state, pack_id).await?;

        if let Some(template_id) = template_id.as_deref() {
            if pack.find_template(template_id).is_none() {
                return Err(CoreError::not_found(format!("模板不存在：{template_id}")));
            }
        }
        if let Some(layout_id) = layout_id.as_deref() {
            if pack.find_layout(layout_id).is_none() {
                return Err(CoreError::not_found(format!("布局不存在：{layout_id}")));
            }
        }

        let zero_fill_missing = zero_fill_missing_for(template_id.as_deref(), layout_id.as_deref());
        // 组装会调用脚本算法，放到阻塞线程池执行。
        let built = spawn_blocking(move || {
            let options = BuildOptions {
                layout_id: layout_id.as_deref(),
                template_id: template_id.as_deref(),
                values: Some(&values),
                variable_values: Some(&vars),
                conn_vars: None,
                connection_name: None,
                zero_fill_missing,
            };
            let mut runtime = VarRuntime::new();
            layout::build_frame(&pack, &options, None, &mut runtime)
        })
        .await??;
        Ok(json!({
            "dataHex": built.data_hex,
            "size": built.size,
            "parsed": built.parse,
            "warnings": built.warnings,
        }))
    }

    /// 列举协议包摘要。
    async fn list_packs(&self, state: &AppState) -> Result<Value, CoreError> {
        let root = state.store.root().to_path_buf();
        let packs = spawn_blocking(move || PackStore::new(root).list()).await??;
        to_value(packs)
    }

    /// 列举规则与命中统计。
    async fn list_rules(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        let connection_id = required_str(&params, "connectionId")?;
        let config = state.manager.get(&connection_id)?.config;
        let Some(pack_id) = config
            .protocol_pack_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return Ok(json!([]));
        };
        let pack = load_pack(state, pack_id.to_string()).await?;
        let engine = state
            .manager
            .rule_engine()
            .ok_or_else(|| CoreError::new(ErrorCode::Internal, "规则引擎不可用"))?;
        let mut statuses: Vec<RuleStatus> =
            engine.statuses(&pack, &connection_id, &config.rule_overrides)?;
        for status in &mut statuses {
            status.suppressed_by_ai_managed = config.ai_managed;
        }
        to_value(statuses)
    }

    /// 规则试跑。
    async fn test_rule(&self, state: &AppState, params: Value) -> Result<Value, CoreError> {
        let pack_id = required_str(&params, "packId")?;
        let data_hex = required_str(&params, "dataHex")?;
        let rule_id = optional_str(&params, "ruleId").filter(|value| !value.is_empty());
        let connection_id =
            optional_str(&params, "connectionId").filter(|value| !value.trim().is_empty());
        let mut conn_vars: Option<BTreeMap<String, String>> = None;
        let mut connection_name: Option<String> = None;
        if let Some(connection_id) = connection_id.as_deref() {
            let view = state.manager.get(connection_id)?;
            let name = view.config.name.clone();
            match view
                .config
                .protocol_pack_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(bound) if bound == pack_id => {}
                Some(bound) => {
                    return Err(CoreError::invalid_argument(format!(
                        "连接「{name}」绑定的协议包是 {bound}，与 packId {pack_id} 不一致"
                    )));
                }
                None => {
                    return Err(CoreError::invalid_argument(format!(
                        "连接「{name}」未绑定协议包，无法用于规则试跑"
                    )));
                }
            }
            let mut merged = view.config.vars;
            merged.extend(parse_conn_var_values(params.get("vars").cloned())?);
            conn_vars = Some(merged);
            connection_name = Some(name);
        } else if params.get("vars").is_some_and(|value| !value.is_null()) {
            conn_vars = Some(parse_conn_var_values(params.get("vars").cloned())?);
        }
        let pack = load_pack(state, pack_id).await?;
        let result = spawn_blocking(move || {
            run_test(
                &pack,
                &TestRunRequest {
                    data_hex,
                    rule_id,
                    conn_vars,
                    connection_name,
                },
            )
        })
        .await??;
        to_value(result)
    }

    /// 应用整体状态快照。
    async fn get_state(&self, state: &AppState) -> Result<Value, CoreError> {
        let settings = state.settings()?;
        let connections = state.manager.list()?;
        let root = state.store.root().to_path_buf();
        let packs = spawn_blocking(move || PackStore::new(root).list()).await??;
        let event_cursor = state.events.latest_cursor()?;
        Ok(json!({
            "connections": connections,
            "packs": packs,
            "settings": settings,
            "eventCursor": event_cursor,
            "capabilities": self.capabilities(&settings),
        }))
    }

    /// 能力声明。
    fn capabilities(&self, settings: &Settings) -> Value {
        let port = resolve_mcp_port(settings);
        json!({
            "protocols": transport::specs()
                .into_iter()
                .map(|spec| json!({
                    "id": spec.id,
                    "displayName": spec.display_name,
                    "supportsListen": spec.supports_listen,
                    "supportsMultiPeer": spec.supports_multi_peer,
                    "supportsAddressTarget": spec.supports_address_target,
                    "supportsTopic": spec.supports_topic,
                    "paramSchema": spec.param_schema,
                }))
                .collect::<Vec<_>>(),
            "framings": FRAMINGS,
            "fieldTypes": FIELD_TYPES,
            "checksumAlgorithms": nw_core::checksum::algorithms(),
            "variableKinds": VARIABLE_KINDS,
            "mcp": {
                "enabled": settings.mcp_enabled,
                "port": port,
                "endpoint": format!("http://127.0.0.1:{port}/mcp"),
            },
        })
    }
}

/// 读取协议包使用说明原文；缺失返回 `PACK_INVALID`。
async fn load_pack_guide(
    root: std::path::PathBuf,
    pack_id: String,
) -> Result<String, CoreError> {
    spawn_blocking(move || PackStore::new(root).load_guide(&pack_id)).await?
}

/// 保存协议包：必须同时传入 `guide` 说明正文，成对写入 JSON 与说明文件。
async fn save_pack_to_store(
    root: std::path::PathBuf,
    params: &Value,
) -> Result<ProtocolPack, CoreError> {
    let guide = required_str(params, "guide")?;
    let value = required(params, "pack")?;
    let pack: ProtocolPack = from_value(value, "pack")?;
    spawn_blocking(move || {
        PackStore::new(root).save(&pack, &guide, ConflictPolicy::Replace)
    })
    .await?
}

/// 导入协议包：读出协议包与说明正文并按冲突策略成对落盘。
async fn import_pack_to_store(
    root: std::path::PathBuf,
    params: &Value,
) -> Result<ProtocolPack, CoreError> {
    let strategy = required_str(params, "strategy")?;
    let policy = parse_conflict_policy(&strategy)?;
    let (pack, guide) = import_pack_source(params).await?;
    spawn_blocking(move || PackStore::new(root).save(&pack, &guide, policy)).await?
}

/// 读取导入源：`pack` 与 `filePath` 二选一；内联模式必须带 `guide`，
/// 文件模式读取同目录说明；导入前校验，失败不落盘。
async fn import_pack_source(params: &Value) -> Result<(ProtocolPack, String), CoreError> {
    let inline = params.get("pack").filter(|value| !value.is_null()).cloned();
    let file_path = optional_str(params, "filePath").filter(|value| !value.trim().is_empty());
    match (inline, file_path) {
        (Some(_), Some(_)) => Err(CoreError::invalid_argument("pack 与 filePath 只能二选一")),
        (Some(value), None) => {
            let pack: ProtocolPack = from_value(value, "pack")?;
            let guide = required_str(params, "guide")?;
            pack::validate_with_guide(&pack, &guide)?;
            Ok((pack, guide))
        }
        (None, Some(path)) => {
            let target = std::path::PathBuf::from(&path);
            spawn_blocking(move || pack::validate_file_with_guide(&target))
                .await?
                .map_err(|error| {
                    let message = wrap_file_error("导入协议包文件失败", &path, &error.message);
                    CoreError::with_detail(error.code, message, json!({ "filePath": path }))
                })
        }
        (None, None) => Err(CoreError::invalid_argument("缺少参数：pack 或 filePath")),
    }
}

/// 校验协议包：`pack` 与 `filePath` 二选一；文件读取失败直接抛出结构化错误，包或说明不合法进入 `errors`。
async fn validate_pack_source(params: &Value) -> Result<Value, CoreError> {
    let inline = params.get("pack").filter(|value| !value.is_null()).cloned();
    let file_path = optional_str(params, "filePath").filter(|value| !value.trim().is_empty());
    match (inline, file_path) {
        (Some(_), Some(_)) => Err(CoreError::invalid_argument("pack 与 filePath 只能二选一")),
        (Some(value), None) => {
            let guide = optional_str(params, "guide").unwrap_or_default();
            Ok(validate_pack(value, &guide))
        }
        (None, Some(path)) => {
            let target = std::path::PathBuf::from(&path);
            let path_for_detail = path.clone();
            spawn_blocking(move || match pack::validate_file_with_guide(&target) {
                Ok((validated, guide)) => {
                    let mut warnings = pack::warnings(&validated);
                    warnings.extend(pack::guide_warnings(&guide));
                    Ok(json!({
                        "valid": true,
                        "errors": [],
                        "warnings": warnings,
                    }))
                }
                Err(error) if error.code == ErrorCode::StorageFailed => {
                    let message = wrap_file_error(
                        "读取协议包文件失败",
                        &path_for_detail,
                        &error.message,
                    );
                    Err(CoreError::with_detail(
                        error.code,
                        message,
                        json!({ "filePath": path_for_detail }),
                    ))
                }
                Err(error) => Ok(json!({
                    "valid": false,
                    "errors": [error],
                    "warnings": [],
                })),
            })
            .await?
        }
        (None, None) => Err(CoreError::invalid_argument("缺少参数：pack 或 filePath")),
    }
}

/// 按参数组装并发送消息；来源固定为 AI。
async fn send_message_request(state: &AppState, params: &Value) -> Result<Message, CoreError> {
    let connection_id = required_str(params, "connectionId")?;
    let template_id = optional_str(params, "templateId").filter(|value| !value.is_empty());
    let mode = optional_str(params, "mode");
    let content = optional_str(params, "content");
    let values = params.get("values").cloned();
    let vars = params.get("vars").cloned();
    let target = parse_target(params.get("target").cloned())?;
    let has_values = values.as_ref().is_some_and(|value| !value.is_null());
    let has_vars = vars.as_ref().is_some_and(|value| !value.is_null());

    if template_id.is_some() && (mode.is_some() || content.is_some()) {
        return Err(CoreError::invalid_argument(
            "mode+content 与 templateId+values 只能二选一",
        ));
    }
    if template_id.is_none() && (has_values || has_vars) {
        return Err(CoreError::invalid_argument(
            "values/vars 只能与 templateId 一起使用",
        ));
    }

    let request = if let Some(template_id) = template_id {
        let config = state.manager.get(&connection_id)?.config;
        let pack_id = config
            .protocol_pack_id
            .clone()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| CoreError::new(ErrorCode::PackNotFound, "连接未绑定协议包"))?;
        let mut conn_vars = config.vars.clone();
        conn_vars.extend(
            state
                .manager
                .template_peer_vars_for_target(&connection_id, &target)?,
        );
        let connection_name = config.name.clone();
        let pack = load_pack(state, pack_id).await?;
        if pack.find_template(&template_id).is_none() {
            return Err(CoreError::not_found(format!("模板不存在：{template_id}")));
        }
        let values = match values {
            None | Some(Value::Null) => Map::new(),
            Some(value) => parse_values(value)?,
        };
        let variable_values = parse_vars(vars)?;
        let options = BuildOptions {
            layout_id: None,
            template_id: Some(&template_id),
            values: Some(&values),
            variable_values: Some(&variable_values),
            conn_vars: Some(&conn_vars),
            connection_name: Some(&connection_name),
            zero_fill_missing: false,
        };
        let built = state.with_template_runtime(&connection_id, |runtime| {
            layout::build_frame(&pack, &options, None, runtime)
        })?;
        nw_core::connection::SendRequest {
            mode: SendMode::Hex,
            content: built.data_hex,
            target,
            origin: MessageOrigin::Ai,
        }
    } else {
        nw_core::connection::SendRequest {
            mode: parse_mode(mode)?,
            content: required_str(params, "content")?,
            target,
            origin: MessageOrigin::Ai,
        }
    };

    state.manager.send_message(&connection_id, request).await
}

/// 从事件中找出命令码匹配的接收消息。
fn find_reply(events: &[Event], expect_cmd: &str) -> Option<Value> {
    events.iter().find_map(|event| {
        if event.kind != EventKind::Message {
            return None;
        }
        let message = event.payload.get("message")?;
        if message.get("direction").and_then(Value::as_str) != Some("RX") {
            return None;
        }
        let code = message.get("commandCode").and_then(Value::as_str)?;
        let normalized = normalize_command_code(code).ok()?;
        (normalized == expect_cmd).then(|| message.clone())
    })
}

/// 从事件中找出导致连接不可用的状态变化（已关闭、失败或空闲）。
fn find_disconnect(events: &[Event]) -> Option<ConnectionStatus> {
    events.iter().find_map(|event| {
        if event.kind != EventKind::ConnectionState {
            return None;
        }
        let status: ConnectionStatus =
            serde_json::from_value(event.payload.get("status")?.clone()).ok()?;
        matches!(
            status.state,
            ConnectionState::Closed | ConnectionState::Failed | ConnectionState::Idle
        )
        .then_some(status)
    })
}

/// 构造连接不可用时的明确中文错误。
fn connection_disconnected_error(
    connection_id: &str,
    connection_name: &str,
    status: &ConnectionStatus,
    sent_message_id: Option<&str>,
    expect_cmd: &str,
    timeout_ms: u64,
    cursor: Option<u64>,
) -> CoreError {
    let summary = disconnect_summary(status);
    let message = match sent_message_id {
        Some(message_id) => format!(
            "等待回复期间连接已断开：连接「{connection_name}」{summary}（已发送消息 {message_id}，期望命令码 {expect_cmd}）"
        ),
        None => format!(
            "连接「{connection_name}」当前{summary}，无法发送并等待命令码 {expect_cmd} 的回复"
        ),
    };
    let mut detail = json!({
        "connectionId": connection_id,
        "connectionName": connection_name,
        "connectionStatus": status,
        "expectCmd": expect_cmd,
        "timeoutMs": timeout_ms,
    });
    if let Some(message_id) = sent_message_id {
        detail["sentMessageId"] = json!(message_id);
    }
    if let Some(cursor) = cursor {
        detail["cursor"] = json!(cursor);
    }
    CoreError::with_detail(ErrorCode::ConnectionFailed, message, detail)
}

/// 把连接状态与断开原因转成人话。
fn disconnect_summary(status: &ConnectionStatus) -> String {
    let state = match status.state {
        ConnectionState::Idle => "空闲",
        ConnectionState::Connecting => "连接中",
        ConnectionState::Connected => "已连接",
        ConnectionState::Listening => "监听中",
        ConnectionState::Failed => "失败",
        ConnectionState::Closing => "关闭中",
        ConnectionState::Closed => "已关闭",
    };
    let mut text = state.to_string();
    if let Some(reason) = status.disconnect_reason {
        let label = match reason {
            DisconnectReason::LocalClose => "本端关闭",
            DisconnectReason::RemoteClose => "对端关闭",
            DisconnectReason::SendFailed => "发送失败",
            DisconnectReason::ConnectFailed => "连接失败",
        };
        text.push_str(&format!("（{label}）"));
    }
    if let Some(error) = &status.last_error {
        let message = error.message.trim();
        let duplicate = match status.disconnect_reason {
            Some(DisconnectReason::RemoteClose) => message.contains("对端关闭"),
            Some(DisconnectReason::SendFailed) => message.contains("发送失败"),
            Some(DisconnectReason::LocalClose) => {
                message.contains("本端") || message.contains("主动")
            }
            Some(DisconnectReason::ConnectFailed) => {
                message.contains("失败") || message.contains("拒绝")
            }
            None => false,
        };
        if !message.is_empty() && !duplicate {
            text.push_str(&format!("：{message}"));
        }
    }
    text
}

/// 解析规则试跑的 vars 覆盖值：字符串、数字或布尔值统一转成文本。
fn parse_conn_var_values(value: Option<Value>) -> Result<BTreeMap<String, String>, CoreError> {
    match value {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => {
            let mut values = BTreeMap::new();
            for (key, raw) in map {
                let text = match raw {
                    Value::String(text) => text,
                    Value::Number(number) => number.to_string(),
                    Value::Bool(flag) => flag.to_string(),
                    Value::Null => continue,
                    _ => {
                        return Err(CoreError::invalid_argument(format!(
                            "vars.{key} 必须是字符串、数字或布尔值"
                        )));
                    }
                };
                values.insert(key, text);
            }
            Ok(values)
        }
        Some(other) => Err(CoreError::invalid_argument(format!(
            "vars 必须是对象：{other}"
        ))),
    }
}

/// 解析历史消息查询并规范化命令码过滤文本。
fn parse_message_query(value: Option<&Value>) -> Result<MessageQuery, CoreError> {
    let mut query = match value {
        None | Some(Value::Null) => MessageQuery::default(),
        Some(value) => from_value(value.clone(), "query")?,
    };
    if let Some(raw) = query.command_code.as_deref() {
        query.command_code = Some(normalize_command_code(raw)?);
    }
    Ok(query)
}

/// 仅给出 `layoutId` 未给 `templateId` 时开启缺失定长 HEX 字段补零。
fn zero_fill_missing_for(template_id: Option<&str>, layout_id: Option<&str>) -> bool {
    layout_id.is_some() && template_id.is_none()
}

/// 包装协议包文件读取错误，避免重复核心层的「读取协议包文件失败：」前缀。
fn wrap_file_error(prefix: &str, path: &str, message: &str) -> String {
    let detail = message
        .strip_prefix("读取协议包文件失败：")
        .or_else(|| message.strip_prefix("读取协议包文件失败:"))
        .unwrap_or(message);
    format!("{prefix}（{path}）：{detail}")
}

/// 等待事件；支持游标续读、超时、多连接与事件类型过滤。
async fn wait_events(state: &AppState, params: Value) -> Result<Value, CoreError> {
    let cursor = match params.get("cursor") {
        None | Some(Value::Null) => state.events.latest_cursor()?,
        Some(value) => value
            .as_u64()
            .ok_or_else(|| CoreError::invalid_argument("cursor 必须是非负整数"))?,
    };
    let connection_ids = parse_string_list(params.get("connectionIds"))?;
    let kinds = parse_event_kinds(params.get("kinds"))?;
    let timeout_ms = params
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .ok_or_else(|| CoreError::invalid_argument("缺少参数：timeoutMs"))?
        .min(MAX_WAIT_TIMEOUT_MS);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(DEFAULT_WAIT_LIMIT)
        .clamp(1, MAX_WAIT_LIMIT);
    let expand = params
        .get("expand")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let filter = EventFilter {
        kinds,
        connection_ids,
    };
    let result = state
        .events
        .wait(
            cursor,
            &filter,
            std::time::Duration::from_millis(timeout_ms),
        )
        .await?;
    let mut events = result.events;
    let cursor = if events.len() > limit {
        events.truncate(limit);
        events
            .last()
            .map(|event| event.event_id)
            .unwrap_or(result.cursor)
    } else {
        result.cursor
    };
    let events: Vec<Value> = if expand {
        events
            .into_iter()
            .map(|event| serde_json::to_value(event).unwrap_or(Value::Null))
            .collect()
    } else {
        events.iter().map(compact_event).collect()
    };
    Ok(json!({ "events": events, "cursor": cursor }))
}

/// 事件摘要：消息只保留方向、命令码、大小与时间，完整内容用 `get_message` 读取。
fn compact_event(event: &Event) -> Value {
    let mut value = json!({
        "eventId": event.event_id,
        "eventTime": event.event_time,
        "kind": event.kind,
        "connectionId": event.connection_id,
    });
    if event.kind == EventKind::Message {
        if let Some(message) = event.payload.get("message") {
            value["payload"] = json!({
                "message": {
                    "messageId": message.get("messageId"),
                    "direction": message.get("direction"),
                    "commandCode": message.get("commandCode"),
                    "commandName": message.get("commandName"),
                    "size": message.get("size"),
                    "timestamp": message.get("timestamp"),
                }
            });
            return value;
        }
    }
    value["payload"] = event.payload.clone();
    value
}

impl McpBackend for TauriMcpBackend {
    fn call<'a>(
        &'a self,
        operation: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, CoreError>> {
        Box::pin(async move { self.dispatch(operation, params).await })
    }

    fn endpoint(&self) -> String {
        let state = self.app.state::<AppState>();
        let settings = state.settings().unwrap_or_default();
        let port = resolve_mcp_port(&settings);
        format!("http://127.0.0.1:{port}/mcp")
    }
}

/// 启动 MCP HTTP 服务；`mcpEnabled=false` 时返回 `None`。
pub fn spawn(app: &AppHandle) -> Result<Option<McpHttpServer>, CoreError> {
    let state = app.state::<AppState>();
    let settings = state.settings()?;
    if !settings.mcp_enabled {
        tracing::info!("MCP 已禁用，不启动本机 HTTP 服务");
        return Ok(None);
    }
    let port = resolve_mcp_port(&settings);
    let backend: Arc<dyn McpBackend> = Arc::new(TauriMcpBackend::new(app.clone()));
    let server = tauri::async_runtime::block_on(http::start(backend, port))?;
    Ok(Some(server))
}

/// 运行 `--mcp-stdio` 桥接并返回退出码。
///
/// 不创建窗口、不初始化界面；无运行实例时输出明确错误并以非 0 退出。
pub fn run_stdio_bridge() -> ExitCode {
    let (paths, _) = match crate::app_paths::resolve() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("net-worker MCP 桥接初始化失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    let store = JsonStore::new(paths.root.clone());
    let settings = match Settings::load(&store) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("net-worker 读取设置失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    if !settings.mcp_enabled {
        eprintln!("MCP_DISABLED：MCP 已禁用，请在设置中开启 mcpEnabled 后重启主程序");
        return ExitCode::FAILURE;
    }
    let port = resolve_mcp_port(&settings);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("net-worker MCP 桥接运行时初始化失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(nw_mcp::bridge::run(port)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {}", error.code.as_str(), error.message);
            ExitCode::from(nw_mcp::bridge::BRIDGE_EXIT_CODE)
        }
    }
}

/// 合并连接更新字段；未给出的字段保持不变。
fn merge_connection(
    mut config: ConnectionConfig,
    params: &Value,
) -> Result<ConnectionConfig, CoreError> {
    if let Some(value) = params.get("name") {
        config.name = value
            .as_str()
            .ok_or_else(|| CoreError::invalid_argument("name 必须是字符串"))?
            .to_string();
    }
    if let Some(value) = params.get("protocol") {
        config.protocol = value
            .as_str()
            .ok_or_else(|| CoreError::invalid_argument("protocol 必须是字符串"))?
            .to_string();
    }
    if let Some(value) = params.get("params") {
        config.params = from_value(value.clone(), "params")?;
    }
    if let Some(value) = params.get("protocolPackId") {
        config.protocol_pack_id = match value {
            Value::Null => None,
            Value::String(text) if text.trim().is_empty() => None,
            Value::String(text) => Some(text.clone()),
            _ => {
                return Err(CoreError::invalid_argument(
                    "protocolPackId 必须是字符串或 null",
                ))
            }
        };
    }
    if let Some(value) = params.get("framing") {
        config.framing = match value {
            Value::Null => None,
            other => Some(from_value::<FramingConfig>(other.clone(), "framing")?),
        };
    }
    if let Some(value) = params.get("autoReconnect") {
        config.auto_reconnect = value
            .as_bool()
            .ok_or_else(|| CoreError::invalid_argument("autoReconnect 必须是布尔值"))?;
    }
    if let Some(value) = params.get("reconnectDelayMs") {
        config.reconnect_delay_ms = value
            .as_u64()
            .ok_or_else(|| CoreError::invalid_argument("reconnectDelayMs 必须是非负整数"))?;
    }
    if let Some(value) = params.get("aiManaged") {
        config.ai_managed = value
            .as_bool()
            .ok_or_else(|| CoreError::invalid_argument("aiManaged 必须是布尔值"))?;
    }
    if let Some(value) = params.get("vars") {
        config.vars = match value {
            Value::Null => BTreeMap::new(),
            other => from_value::<BTreeMap<String, String>>(other.clone(), "vars")?,
        };
    }
    if let Some(value) = params.get("periodicSend") {
        match value {
            Value::Null => config.clear_legacy_periodic_send(),
            other => {
                let legacy = from_value::<PeriodicSend>(other.clone(), "periodicSend")?;
                config.apply_legacy_periodic_send(legacy);
            }
        }
    }
    Ok(config)
}

/// 读取协议包。
async fn load_pack(state: &AppState, pack_id: String) -> Result<ProtocolPack, CoreError> {
    let root = state.store.root().to_path_buf();
    spawn_blocking(move || PackStore::new(root).load(&pack_id)).await?
}

/// 在阻塞线程池执行文件 IO。
async fn spawn_blocking<T, F>(task: F) -> Result<Result<T, CoreError>, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|error| CoreError::new(ErrorCode::Internal, format!("执行存储任务失败：{error}")))
}

/// 校验协议包及说明正文并返回 `{ valid, errors, warnings }`。
fn validate_pack(value: Value, guide: &str) -> Value {
    match serde_json::from_value::<ProtocolPack>(value) {
        Ok(pack) => match pack::validate_with_guide(&pack, guide) {
            Ok(()) => {
                let mut warnings = pack::warnings(&pack);
                warnings.extend(pack::guide_warnings(guide));
                json!({
                    "valid": true,
                    "errors": [],
                    "warnings": warnings,
                })
            }
            Err(error) => json!({ "valid": false, "errors": [error], "warnings": [] }),
        },
        Err(error) => json!({
            "valid": false,
            "errors": [CoreError::new(
                ErrorCode::PackInvalid,
                format!("协议包 JSON 非法：{error}"),
            )],
            "warnings": [],
        }),
    }
}

/// 解析导入冲突策略。
fn parse_conflict_policy(raw: &str) -> Result<ConflictPolicy, CoreError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "COPY" => Ok(ConflictPolicy::Copy),
        "REPLACE" => Ok(ConflictPolicy::Replace),
        "MERGE" => Ok(ConflictPolicy::Merge),
        other => Err(CoreError::invalid_argument(format!(
            "不支持的冲突策略：{other}"
        ))),
    }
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

/// 解析方向；缺省为 `RX`。
fn parse_direction(direction: Option<String>) -> Result<Direction, CoreError> {
    let Some(raw) = direction else {
        return Ok(Direction::Rx);
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "RX" => Ok(Direction::Rx),
        "TX" => Ok(Direction::Tx),
        "SYSTEM" => Ok(Direction::System),
        other => Err(CoreError::invalid_argument(format!(
            "不支持的方向：{other}"
        ))),
    }
}

/// 解码 HEX；非法返回 `INVALID_HEX`。
fn decode_hex(text: &str) -> Result<Vec<u8>, CoreError> {
    framing::decode_hex(text).map_err(|reason| {
        CoreError::with_detail(
            ErrorCode::InvalidHex,
            "报文 HEX 非法",
            json!({ "reason": reason }),
        )
    })
}

/// 解析发送目标。
fn parse_target(target: Option<Value>) -> Result<SendTarget, CoreError> {
    match target {
        None | Some(Value::Null) => Ok(SendTarget::Default),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("DEFAULT") {
                Ok(SendTarget::Default)
            } else {
                Ok(SendTarget::Address {
                    address: trimmed.to_string(),
                })
            }
        }
        Some(Value::Object(map)) => {
            let kind = map
                .get("type")
                .or_else(|| map.get("kind"))
                .and_then(Value::as_str)
                .map(|value| value.trim().to_ascii_uppercase());
            match kind.as_deref() {
                Some("DEFAULT") => Ok(SendTarget::Default),
                Some("PEER") | None if map.contains_key("peerId") => peer_target(&map),
                Some("ADDRESS") | Some("REMOTE") | None if map.contains_key("address") => {
                    address_target(&map)
                }
                Some("CUSTOM") => Ok(SendTarget::Custom(
                    map.get("value").cloned().unwrap_or(Value::Null),
                )),
                Some(other) => Err(CoreError::invalid_argument(format!(
                    "不支持的发送目标类型：{other}"
                ))),
                None => Err(CoreError::invalid_argument(
                    "发送目标对象缺少 type/peerId/address",
                )),
            }
        }
        Some(other) => Err(CoreError::invalid_argument(format!(
            "发送目标格式非法：{other}"
        ))),
    }
}

/// 构造 peer 目标。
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

/// 构造地址目标。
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

/// 把模板取值解析为对象。
fn parse_values(value: Value) -> Result<Map<String, Value>, CoreError> {
    match value {
        Value::Object(map) => Ok(map),
        other => Err(CoreError::invalid_argument(format!(
            "values 必须是对象：{other}"
        ))),
    }
}

/// 把变量输入解析为按名称索引的表。
fn parse_vars(value: Option<Value>) -> Result<BTreeMap<String, Value>, CoreError> {
    match value {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => Ok(map.into_iter().collect()),
        Some(other) => Err(CoreError::invalid_argument(format!(
            "vars 必须是对象：{other}"
        ))),
    }
}

/// 解析连接 ID 列表。
fn parse_string_list(value: Option<&Value>) -> Result<Option<Vec<String>>, CoreError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut result = Vec::with_capacity(items.len());
            for item in items {
                let text = item
                    .as_str()
                    .ok_or_else(|| CoreError::invalid_argument("connectionIds 必须是字符串数组"))?;
                result.push(text.to_string());
            }
            Ok((!result.is_empty()).then_some(result))
        }
        Some(_) => Err(CoreError::invalid_argument(
            "connectionIds 必须是字符串数组",
        )),
    }
}

/// 解析事件类型列表。
fn parse_event_kinds(value: Option<&Value>) -> Result<Option<Vec<EventKind>>, CoreError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value
        .as_array()
        .ok_or_else(|| CoreError::invalid_argument("kinds 必须是字符串数组"))?;
    let mut kinds = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| CoreError::invalid_argument("kinds 必须是字符串数组"))?;
        let kind: EventKind = serde_json::from_value(Value::String(text.to_uppercase()))
            .map_err(|_| CoreError::invalid_argument(format!("未知事件类型：{text}")))?;
        kinds.push(kind);
    }
    Ok((!kinds.is_empty()).then_some(kinds))
}

/// 读取必填字段。
fn required(params: &Value, field: &str) -> Result<Value, CoreError> {
    params
        .get(field)
        .cloned()
        .filter(|value| !value.is_null())
        .ok_or_else(|| CoreError::invalid_argument(format!("缺少参数：{field}")))
}

/// 读取必填字符串。
fn required_str(params: &Value, field: &str) -> Result<String, CoreError> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CoreError::invalid_argument(format!("缺少参数：{field}")))
}

/// 读取可选字符串。
fn optional_str(params: &Value, field: &str) -> Option<String> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// 读取必填布尔值。
fn required_bool(params: &Value, field: &str) -> Result<bool, CoreError> {
    params
        .get(field)
        .and_then(Value::as_bool)
        .ok_or_else(|| CoreError::invalid_argument(format!("缺少参数：{field}")))
}

/// 把 JSON 反序列化为指定类型。
fn from_value<T: serde::de::DeserializeOwned>(value: Value, field: &str) -> Result<T, CoreError> {
    serde_json::from_value(value).map_err(|error| {
        CoreError::with_detail(
            ErrorCode::InvalidArgument,
            format!("{field} 参数非法"),
            json!({ "reason": error.to_string() }),
        )
    })
}

/// 序列化为 JSON 值。
fn to_value<T: Serialize>(value: T) -> Result<Value, CoreError> {
    serde_json::to_value(value)
        .map_err(|error| CoreError::new(ErrorCode::Internal, format!("序列化结果失败：{error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_bridge_flag_is_detected_from_process_args() {
        assert!(nw_mcp::bridge::is_stdio_bridge_arg([
            "--mcp-stdio".to_string()
        ]));
        assert!(!nw_mcp::bridge::is_stdio_bridge_arg([
            "--window".to_string()
        ]));
    }

    #[test]
    fn missing_instance_exit_is_non_zero() {
        assert_ne!(nw_mcp::bridge::BRIDGE_EXIT_CODE, 0);
        assert!(
            nw_mcp::bridge::missing_instance_message(crate::MCP_DEFAULT_PORT)
                .contains("未检测到运行中的 net-worker 实例")
        );
    }

    #[test]
    fn parse_message_query_normalizes_hex_command_code_and_rejects_invalid() {
        let query = parse_message_query(Some(&json!({ "commandCode": "0x13" })))
            .expect("十六进制命令码");
        assert_eq!(query.command_code.as_deref(), Some("19"));
        let mut message = Message::from_bytes(
            "conn_1",
            None,
            Direction::Rx,
            MessageOrigin::Manual,
            &[0x13],
            None,
            None,
        );
        message.command_code = Some("19".to_string());
        assert!(message.matches(&query));

        let invalid = parse_message_query(Some(&json!({ "commandCode": "0xzz" })))
            .expect_err("非法命令码");
        assert_eq!(invalid.code, ErrorCode::InvalidArgument);
        let empty = parse_message_query(Some(&json!({ "commandCode": "" })))
            .expect_err("空命令码");
        assert_eq!(empty.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn template_infos_payload_includes_requires_rx() {
        let pack: ProtocolPack = serde_json::from_value(json!({
            "schemaVersion": "1.0",
            "kind": "net-worker-protocol-pack",
            "id": "demo",
            "name": "Demo",
            "version": "1.0.0",
            "protocol": "CUSTOM",
            "templates": [
                { "id": "tx", "name": "发送", "layoutId": "main", "values": { "value": "01" } },
                { "id": "reply", "name": "回复", "layoutId": "main", "values": { "value": "${rx.field}" } }
            ]
        }))
        .expect("协议包");
        let value = to_value(pack::template_infos(&pack)).expect("序列化模板信息");
        assert_eq!(value[0]["requiresRx"], false);
        assert_eq!(value[1]["requiresRx"], true);
    }

    #[test]
    fn build_frame_zero_fill_flag_is_only_enabled_for_layout_only() {
        assert!(zero_fill_missing_for(None, Some("layout")));
        assert!(!zero_fill_missing_for(Some("tpl"), Some("layout")));
        assert!(!zero_fill_missing_for(Some("tpl"), None));
        assert!(!zero_fill_missing_for(None, None));
    }

    #[test]
    fn file_error_wrapper_removes_duplicate_read_prefix() {
        let message = wrap_file_error(
            "读取协议包文件失败",
            "C:/tmp/a.json",
            "读取协议包文件失败：系统找不到指定的文件。",
        );
        assert_eq!(
            message,
            "读取协议包文件失败（C:/tmp/a.json）：系统找不到指定的文件。"
        );
        assert_eq!(message.matches("读取协议包文件失败").count(), 1);
        let imported = wrap_file_error(
            "导入协议包文件失败",
            "C:/tmp/a.json",
            "读取协议包文件失败：拒绝访问。",
        );
        assert_eq!(
            imported,
            "导入协议包文件失败（C:/tmp/a.json）：拒绝访问。"
        );
    }

    #[tokio::test]
    async fn created_connection_view_contains_top_level_connection_id() {
        let state = temp_state("create-view-id");
        let view = state
            .manager
            .create(ConnectionDraft {
                name: "测试连接".to_string(),
                protocol: "tcp_client".to_string(),
                params: Map::from_iter([
                    ("host".to_string(), json!("127.0.0.1")),
                    ("port".to_string(), json!(9_000)),
                ]),
                ..ConnectionDraft::default()
            })
            .await
            .expect("创建连接");
        let value = to_value(&view).expect("序列化连接视图");
        assert_eq!(value["connectionId"], value["config"]["id"]);
        assert_eq!(value["connectionId"], view.config.id);
    }

    #[tokio::test]
    async fn validate_pack_accepts_pack_or_file_path_and_rejects_both() {
        let both = validate_pack_source(&json!({ "pack": {}, "filePath": "x.json" }))
            .await
            .expect_err("二选一");
        assert_eq!(both.code, ErrorCode::InvalidArgument);

        let none = validate_pack_source(&json!({}))
            .await
            .expect_err("缺少参数");
        assert_eq!(none.code, ErrorCode::InvalidArgument);

        let inline = validate_pack_source(&json!({ "pack": { "bad": true } }))
            .await
            .expect("内联校验返回结果结构");
        assert_eq!(inline["valid"], false);

        let pack = serde_json::to_value(ProtocolPack::empty("alpha", "Alpha")).expect("协议包 JSON");
        let no_guide = validate_pack_source(&json!({ "pack": pack }))
            .await
            .expect("缺少说明返回结果结构");
        assert_eq!(no_guide["valid"], false);
        assert_eq!(no_guide["errors"][0]["code"], "PACK_INVALID");

        let blank_guide = validate_pack_source(&json!({ "pack": pack, "guide": "   " }))
            .await
            .expect("空说明返回结果结构");
        assert_eq!(blank_guide["valid"], false);
        assert_eq!(blank_guide["errors"][0]["code"], "PACK_INVALID");

        let with_guide = validate_pack_source(&json!({ "pack": pack, "guide": "# 用法\n正文" }))
            .await
            .expect("带说明校验");
        assert_eq!(with_guide["valid"], true);

        let missing = validate_pack_source(&json!({ "filePath": "C:/definitely/not/exist.json" }))
            .await
            .expect_err("读取失败");
        assert_eq!(missing.code, ErrorCode::StorageFailed);
        assert_eq!(
            missing
                .detail
                .as_ref()
                .and_then(|detail| detail.get("filePath"))
                .and_then(Value::as_str),
            Some("C:/definitely/not/exist.json")
        );
    }

    #[tokio::test]
    async fn validate_and_import_file_accept_legacy_pack_without_guide_field() {
        let state = temp_state("legacy-file-guide");
        let root = state.store.root().to_path_buf();
        let source_dir = root.join("incoming");
        std::fs::create_dir_all(&source_dir).expect("创建校验源目录");
        let pack = ProtocolPack::empty("legacy-file", "Legacy");
        let mut value = serde_json::to_value(&pack).expect("序列化旧包");
        value
            .as_object_mut()
            .expect("协议包对象")
            .remove("guide");
        let pack_path = source_dir.join("legacy-file.nwpkg.json");
        std::fs::write(
            &pack_path,
            serde_json::to_vec_pretty(&value).expect("旧包 JSON"),
        )
        .expect("写入旧包");
        std::fs::write(source_dir.join("legacy-file.md"), "# 旧包说明\n\n正文")
            .expect("写入说明");

        let validated = validate_pack_source(&json!({
            "filePath": pack_path.display().to_string()
        }))
        .await
        .expect("旧包文件校验");
        assert_eq!(validated["valid"], true);

        let imported = import_pack_to_store(
            root.clone(),
            &json!({
                "filePath": pack_path.display().to_string(),
                "strategy": "REPLACE"
            }),
        )
        .await
        .expect("旧包文件导入");
        assert_eq!(imported.guide, "legacy-file.md");
        let store = PackStore::new(&root);
        assert_eq!(
            store.load_guide("legacy-file").expect("读取导入说明"),
            "# 旧包说明\n\n正文"
        );
        assert!(std::fs::read_to_string(store.file_path("legacy-file"))
            .expect("读取导入协议包")
            .contains("\"guide\": \"legacy-file.md\""));
    }

    #[tokio::test]
    async fn validate_pack_reports_guide_placeholders_without_blocking() {
        let state = temp_state("validate-guide-warning");
        let source_dir = state.store.root().join("incoming");
        std::fs::create_dir_all(&source_dir).expect("创建校验源目录");
        let pack = ProtocolPack::empty("draft", "Draft");
        let pack_path = source_dir.join("draft.nwpkg.json");
        std::fs::write(
            &pack_path,
            serde_json::to_vec_pretty(&pack).expect("序列化协议包"),
        )
        .expect("写入协议包");
        std::fs::write(source_dir.join("draft.md"), "# 草稿\nTODO: 补充流程\n")
            .expect("写入说明");

        let by_file = validate_pack_source(&json!({
            "filePath": pack_path.display().to_string()
        }))
        .await
        .expect("文件校验返回结果");
        assert_eq!(by_file["valid"], true);
        assert!(by_file["warnings"]
            .as_array()
            .expect("warnings 数组")
            .iter()
            .any(|warning| warning.as_str().is_some_and(|text| text.contains("TODO"))));

        let by_inline = validate_pack_source(&json!({
            "pack": pack,
            "guide": "# 草稿\n待补充\n"
        }))
        .await
        .expect("内联校验返回结果");
        assert_eq!(by_inline["valid"], true);
        assert!(by_inline["warnings"]
            .as_array()
            .expect("warnings 数组")
            .iter()
            .any(|warning| warning.as_str().is_some_and(|text| text.contains("待补充"))));
    }

    #[test]
    fn conflict_policy_accepts_three_strategies() {
        assert_eq!(
            parse_conflict_policy("copy").expect("COPY"),
            ConflictPolicy::Copy
        );
        assert_eq!(
            parse_conflict_policy("Replace").expect("REPLACE"),
            ConflictPolicy::Replace
        );
        assert_eq!(
            parse_conflict_policy("MERGE").expect("MERGE"),
            ConflictPolicy::Merge
        );
        assert!(parse_conflict_policy("append").is_err());
    }

    #[test]
    fn target_forms_map_to_send_target() {
        assert_eq!(parse_target(None).expect("默认目标"), SendTarget::Default);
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
    }

    #[test]
    fn event_filters_parse_camel_case_kinds() {
        let kinds = parse_event_kinds(Some(&json!(["MESSAGE", "rule_hit"]))).expect("事件类型");
        assert_eq!(kinds, Some(vec![EventKind::Message, EventKind::RuleHit]));
        assert!(parse_event_kinds(Some(&json!(["bogus"]))).is_err());
    }

    /// 创建仓库 `target/test-tmp` 下的共享状态，避免写入系统盘。
    fn temp_state(label: &str) -> AppState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-tauri-mcp-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        AppState::new(&root).expect("创建共享状态")
    }

    #[tokio::test]
    async fn save_pack_requires_guide_and_writes_pair() {
        let state = temp_state("save-guide");
        let root = state.store.root().to_path_buf();
        let pack = ProtocolPack::empty("alpha", "Alpha");
        let pack_json = serde_json::to_value(&pack).expect("协议包 JSON");

        let rejected = save_pack_to_store(root.clone(), &json!({ "pack": pack_json }))
            .await
            .expect_err("缺少 guide 应被拒绝");
        assert_eq!(rejected.code, ErrorCode::InvalidArgument);
        assert!(!PackStore::new(&root).file_path("alpha").exists());
        assert!(!PackStore::new(&root).guide_path("alpha").exists());

        let blank = save_pack_to_store(
            root.clone(),
            &json!({ "pack": pack_json, "guide": "  \n  " }),
        )
        .await
        .expect_err("空说明应被拒绝");
        assert_eq!(blank.code, ErrorCode::PackInvalid);
        assert!(!PackStore::new(&root).file_path("alpha").exists());

        let saved = save_pack_to_store(
            root.clone(),
            &json!({ "pack": pack_json, "guide": "# 使用说明\n正文" }),
        )
        .await
        .expect("带说明保存成功");
        assert_eq!(saved.id, "alpha");
        assert_eq!(saved.guide, "alpha.md");
        let store = PackStore::new(&root);
        assert!(store.file_path("alpha").is_file());
        assert!(store.guide_path("alpha").is_file());
        assert_eq!(
            store.load_guide("alpha").expect("读取说明"),
            "# 使用说明\n正文"
        );
    }

    #[tokio::test]
    async fn import_copy_renames_guide_file() {
        let state = temp_state("copy-guide");
        let root = state.store.root().to_path_buf();
        let pack = ProtocolPack::empty("alpha", "Alpha");
        let pack_json = serde_json::to_value(&pack).expect("协议包 JSON");
        save_pack_to_store(
            root.clone(),
            &json!({ "pack": pack_json, "guide": "# 原说明" }),
        )
        .await
        .expect("首次保存");

        let copied = import_pack_to_store(
            root.clone(),
            &json!({
                "pack": pack_json,
                "guide": "# 副本说明",
                "strategy": "COPY"
            }),
        )
        .await
        .expect("COPY 导入");
        assert_eq!(copied.id, "alpha-copy-1");
        assert_eq!(copied.guide, "alpha-copy-1.md");
        let store = PackStore::new(&root);
        assert!(store.file_path("alpha-copy-1").is_file());
        assert!(store.guide_path("alpha-copy-1").is_file());
        let copied_guide = store.load_guide("alpha-copy-1").expect("读取副本说明");
        assert!(
            copied_guide.starts_with(
                "> 本说明由协议包 alpha 复制为 alpha-copy-1，正文中的旧 ID 请按新 ID 理解。"
            ),
            "COPY 说明开头应提示原 ID → 新 ID：{copied_guide}"
        );
        assert!(copied_guide.ends_with("# 副本说明"), "原正文应保留");
        assert_eq!(store.load_guide("alpha").expect("原说明保留"), "# 原说明");
    }

    #[tokio::test]
    async fn import_from_file_path_fails_when_guide_missing() {
        let state = temp_state("file-import-guide");
        let root = state.store.root().to_path_buf();
        let source_dir = root.join("incoming");
        std::fs::create_dir_all(&source_dir).expect("创建导入源目录");
        let pack = ProtocolPack::empty("alpha", "Alpha");
        let pack_path = source_dir.join("alpha.nwpkg.json");
        std::fs::write(
            &pack_path,
            serde_json::to_string_pretty(&pack).expect("协议包 JSON"),
        )
        .expect("写入协议包文件");

        let error = import_pack_to_store(
            root.clone(),
            &json!({ "filePath": pack_path.display().to_string(), "strategy": "REPLACE" }),
        )
        .await
        .expect_err("缺少同名说明文件应失败");
        assert_eq!(error.code, ErrorCode::PackInvalid);
        assert!(error.message.contains("说明"));
        let store = PackStore::new(&root);
        assert!(!store.file_path("alpha").exists());
        assert!(!store.guide_path("alpha").exists());

        std::fs::write(source_dir.join("alpha.md"), "# 文件导入说明").expect("写入说明文件");
        let imported = import_pack_to_store(
            root.clone(),
            &json!({ "filePath": pack_path.display().to_string(), "strategy": "REPLACE" }),
        )
        .await
        .expect("补齐说明后导入成功");
        assert_eq!(imported.id, "alpha");
        assert_eq!(
            store.load_guide("alpha").expect("读取导入说明"),
            "# 文件导入说明"
        );
    }

    #[tokio::test]
    async fn get_pack_guide_reads_text_and_rejects_missing_guide() {
        let state = temp_state("guide-read");
        let root = state.store.root().to_path_buf();
        let pack = ProtocolPack::empty("alpha", "Alpha");
        let pack_json = serde_json::to_value(&pack).expect("协议包 JSON");
        save_pack_to_store(
            root.clone(),
            &json!({ "pack": pack_json, "guide": "# 原文\n完整内容" }),
        )
        .await
        .expect("保存协议包");

        let guide = load_pack_guide(root.clone(), "alpha".to_string())
            .await
            .expect("读取说明成功");
        assert_eq!(guide, "# 原文\n完整内容");

        let store = PackStore::new(&root);
        std::fs::remove_file(store.guide_path("alpha")).expect("删除说明文件");
        let error = load_pack_guide(root.clone(), "alpha".to_string())
            .await
            .expect_err("说明缺失");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[tokio::test]
    async fn wait_events_filters_connections_and_kinds_with_cursor() {
        let state = temp_state("wait-filter");
        state
            .events
            .publish(
                EventKind::Message,
                Some("conn_1".to_string()),
                json!({ "n": 1 }),
            )
            .expect("事件 1");
        state
            .events
            .publish(
                EventKind::Message,
                Some("conn_2".to_string()),
                json!({ "n": 2 }),
            )
            .expect("事件 2");
        state
            .events
            .publish(EventKind::Stats, Some("conn_1".to_string()), json!({}))
            .expect("事件 3");

        let result = wait_events(
            &state,
            json!({
                "cursor": 0,
                "connectionIds": ["conn_1"],
                "kinds": ["MESSAGE"],
                "timeoutMs": 100,
                "limit": 10
            }),
        )
        .await
        .expect("等待事件");
        let events = result["events"].as_array().expect("事件数组");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["connectionId"], "conn_1");
        assert_eq!(events[0]["kind"], "MESSAGE");
        assert_eq!(result["cursor"], 3);

        let result = wait_events(&state, json!({ "cursor": 3, "timeoutMs": 20, "limit": 10 }))
            .await
            .expect("超时等待");
        assert!(result["events"].as_array().expect("事件数组").is_empty());
        assert_eq!(result["cursor"], 3);
    }

    #[tokio::test]
    async fn wait_events_limit_allows_cursor_continuation() {
        let state = temp_state("wait-limit");
        let first = state
            .events
            .publish(
                EventKind::Message,
                Some("conn_1".to_string()),
                json!({ "n": 1 }),
            )
            .expect("事件 1");
        let second = state
            .events
            .publish(
                EventKind::Message,
                Some("conn_1".to_string()),
                json!({ "n": 2 }),
            )
            .expect("事件 2");
        let third = state
            .events
            .publish(
                EventKind::Message,
                Some("conn_1".to_string()),
                json!({ "n": 3 }),
            )
            .expect("事件 3");

        let result = wait_events(
            &state,
            json!({
                "cursor": 0,
                "connectionIds": ["conn_1"],
                "kinds": ["MESSAGE"],
                "timeoutMs": 100,
                "limit": 2
            }),
        )
        .await
        .expect("第一页事件");
        assert_eq!(result["events"].as_array().expect("事件数组").len(), 2);
        assert_eq!(result["cursor"], second.event_id);

        let result = wait_events(
            &state,
            json!({
                "cursor": second.event_id,
                "connectionIds": ["conn_1"],
                "kinds": ["MESSAGE"],
                "timeoutMs": 100,
                "limit": 2
            }),
        )
        .await
        .expect("第二页事件");
        let events = result["events"].as_array().expect("事件数组");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["eventId"], third.event_id);
        assert_eq!(result["cursor"], third.event_id);
        assert!(first.event_id < second.event_id);
    }
}
