//! 收发管线钩子与出站编码。
//!
//! M1 只实现传输、分帧、消息与统计；M2 在 [`RulePipelineHooks`] 中接入
//! 协议包拆解与自动回复规则。[`PipelineHooks`] 是唯一入站处理入口，
//! [`NoopPipelineHooks`] 为默认空实现。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::sync::Arc;
use std::time::SystemTime;

use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;

use crate::error::{CoreError, ErrorCode};
use crate::framing;
use crate::layout;
use crate::message::{Direction, MessageOrigin, ParsedFrame, SendMode};
use crate::pack::model::ProtocolPack;
use crate::pack::store::PackStore;
use crate::rule::{rx_from_parsed, RuleEngine, RuleFailure, RuleInput};
use crate::transport::SendTarget;
use crate::vars::{ConnectionRole, ConnVarContext};

use super::config::RuleOverride;

/// 入站帧上下文。
#[derive(Debug, Clone, Copy)]
pub struct InboundFrame<'a> {
    /// 连接 ID。
    pub connection_id: &'a str,
    /// peer ID。
    pub peer_id: Option<&'a str>,
    /// 来源地址。
    pub source: Option<&'a str>,
    /// 完整帧字节。
    pub data: &'a [u8],
    /// 连接绑定的协议包 ID。
    pub protocol_pack_id: Option<&'a str>,
    /// 连接是否处于 AI 托管模式。
    pub ai_managed: bool,
    /// 连接级规则启用覆盖。
    pub rule_overrides: &'a BTreeMap<String, RuleOverride>,
    /// 连接级变量：名称 → 文本值；自动回复模板使用。
    pub conn_vars: &'a BTreeMap<String, String>,
    /// 连接名称；连接变量缺失时用于错误提示。
    pub connection_name: &'a str,
    /// 连接角色；仅服务端连接启用 per-peer 参数提取。
    pub connection_role: Option<ConnectionRole>,
    /// 当前 peer 的运行期参数快照。
    pub peer_vars: &'a BTreeMap<String, String>,
}

/// 规则回复。
#[derive(Debug, Clone, PartialEq)]
pub struct RuleReply {
    /// 命中的规则 ID。
    pub rule_id: String,
    /// 规则名称。
    pub rule_name: String,
    /// 发送目标。
    pub target: SendTarget,
    /// 回复内容。
    pub data: Vec<u8>,
    /// 发送前延迟毫秒数。
    pub delay_ms: u64,
}

/// 入站处理结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InboundOutcome {
    /// 提取的命令码。
    pub command_code: Option<String>,
    /// 命令名。
    pub command_name: Option<String>,
    /// 命中的布局 ID。
    pub layout_id: Option<String>,
    /// 拆解结果。
    pub parse: Option<ParsedFrame>,
    /// 规则回复列表，按顺序发送。
    pub replies: Vec<RuleReply>,
    /// 单条规则失败列表，按发生顺序。
    pub failures: Vec<RuleFailure>,
    /// 服务端连接提取并合并后的 peer 参数；未变化时为 `None`。
    pub updated_peer_vars: Option<BTreeMap<String, String>>,
}

/// 出站帧上下文。
#[derive(Debug, Clone, Copy)]
pub struct OutboundFrame<'a> {
    /// 连接 ID。
    pub connection_id: &'a str,
    /// peer ID。
    pub peer_id: Option<&'a str>,
    /// 完整帧字节。
    pub data: &'a [u8],
    /// 连接绑定的协议包 ID。
    pub protocol_pack_id: Option<&'a str>,
}

/// 出站处理结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutboundOutcome {
    /// 提取的命令码。
    pub command_code: Option<String>,
    /// 命令名。
    pub command_name: Option<String>,
    /// 命中的布局 ID。
    pub layout_id: Option<String>,
    /// 拆解结果。
    pub parse: Option<ParsedFrame>,
}

/// 入站管线钩子。
///
/// M2 在此接入协议包拆解与规则执行；钩子抛错时管理器发布 `ERROR` 事件，
/// 并按空结果继续处理后续帧，不中断传输。
#[async_trait::async_trait]
pub trait PipelineHooks: Send + Sync {
    /// 处理一个完整入站帧。
    async fn on_inbound(&self, frame: InboundFrame<'_>) -> Result<InboundOutcome, CoreError> {
        let _ = frame;
        Ok(InboundOutcome::default())
    }

    /// 处理一个即将记录的出站帧。
    ///
    /// 拆解失败不影响发送本身；管理器捕获错误后发布 `ERROR` 事件，
    /// 并按空结果记录消息。
    async fn on_outbound(&self, frame: OutboundFrame<'_>) -> Result<OutboundOutcome, CoreError> {
        let _ = frame;
        Ok(OutboundOutcome::default())
    }
}

/// 默认空实现：不拆解、不执行规则。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPipelineHooks;

impl PipelineHooks for NoopPipelineHooks {}

/// 协议包拆解与自动回复管线。
///
/// 按连接绑定的协议包拆解入站帧；`aiManaged=true` 时只拆解、不执行规则。
/// 协议包按文件修改时间缓存，协议包变更后下一帧自动重新载入。
pub struct RulePipelineHooks {
    packs: PackStore,
    engine: Arc<RuleEngine>,
    cache: AsyncMutex<HashMap<String, CachedPack>>,
}

/// 已缓存协议包及其文件修改时间。
struct CachedPack {
    modified: Option<SystemTime>,
    pack: Arc<ProtocolPack>,
}

impl RulePipelineHooks {
    /// 创建管线钩子。
    pub fn new(packs: PackStore, engine: Arc<RuleEngine>) -> Self {
        Self {
            packs,
            engine,
            cache: AsyncMutex::new(HashMap::new()),
        }
    }

    /// 返回共享规则引擎，供命中统计与规则列表查询。
    pub fn engine(&self) -> Arc<RuleEngine> {
        Arc::clone(&self.engine)
    }

    /// 读取协议包；文件未变化时复用缓存。
    async fn load_pack(&self, pack_id: &str) -> Result<Arc<ProtocolPack>, CoreError> {
        let path = self.packs.file_path(pack_id);
        let modified = tokio::task::spawn_blocking(move || {
            fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .ok()
        })
        .await
        .unwrap_or(None);

        {
            let cache = self.cache.lock().await;
            if let Some(entry) = cache.get(pack_id) {
                if entry.modified == modified {
                    return Ok(Arc::clone(&entry.pack));
                }
            }
        }

        let store = self.packs.clone();
        let owned_id = pack_id.to_string();
        let loaded = tokio::task::spawn_blocking(move || store.load(&owned_id))
            .await
            .map_err(|error| {
                CoreError::new(ErrorCode::Internal, format!("加载协议包任务失败：{error}"))
            })??;
        let pack = Arc::new(loaded);
        self.cache.lock().await.insert(
            pack_id.to_string(),
            CachedPack {
                modified,
                pack: Arc::clone(&pack),
            },
        );
        Ok(pack)
    }
}

#[async_trait::async_trait]
impl PipelineHooks for RulePipelineHooks {
    async fn on_inbound(&self, frame: InboundFrame<'_>) -> Result<InboundOutcome, CoreError> {
        let Some(pack_id) = frame.protocol_pack_id else {
            return Ok(InboundOutcome::default());
        };
        let pack = self.load_pack(pack_id).await?;
        // 拆解与规则回复可能调用 Lua 脚本算法，统一放到阻塞线程池。
        let data = frame.data.to_vec();
        let connection_id = frame.connection_id.to_string();
        let peer_id = frame.peer_id.map(str::to_string);
        let source = frame.source.map(str::to_string);
        let ai_managed = frame.ai_managed;
        let overrides = frame.rule_overrides.clone();
        let conn_vars = frame.conn_vars.clone();
        let connection_name = frame.connection_name.to_string();
        let connection_role = frame.connection_role;
        let peer_vars = frame.peer_vars.clone();
        let engine = Arc::clone(&self.engine);
        let parse_pack = Arc::clone(&pack);
        let rule_pack = Arc::clone(&pack);
        let (parsed, execution, updated_peer_vars) = tokio::task::spawn_blocking(
            move || -> Result<
                (
                    ParsedFrame,
                    Option<crate::rule::RuleExecution>,
                    Option<BTreeMap<String, String>>,
                ),
                CoreError,
            > {
                let conn_context = ConnVarContext {
                    values: &conn_vars,
                    connection_name: &connection_name,
                };
                let parsed = layout::parse_frame_with_connection(
                    &parse_pack,
                    &data,
                    Direction::Rx,
                    Some(&conn_context),
                );

                // 服务端连接：按客户端适用端变量名从拆解字段提取同名字段值，
                // 合并进该 peer 的运行期参数，供当前及后续帧的规则回复使用。
                let mut effective_vars = conn_vars.clone();
                let mut updated_peer_vars = None;
                if connection_role == Some(ConnectionRole::Server) && peer_id.is_some() {
                    let merged = super::vars::merge_extracted_peer_vars(
                        &rule_pack,
                        &parsed.fields,
                        &peer_vars,
                    );
                    if merged != peer_vars {
                        updated_peer_vars = Some(merged.clone());
                    }
                    effective_vars.extend(merged);
                }

                if ai_managed {
                    return Ok((parsed, None, updated_peer_vars));
                }
                let rx = rx_from_parsed(&data, &parsed);
                let layout_id = parsed.layout_id.clone();
                let input = RuleInput {
                    connection_id: &connection_id,
                    peer_id: peer_id.as_deref(),
                    source: source.as_deref(),
                    data: &data,
                    rx: Some(&rx),
                    overrides: &overrides,
                    layout_id: layout_id.as_deref(),
                    conn_vars: Some(&effective_vars),
                    connection_name: Some(&connection_name),
                };
                let execution =
                    engine.execute_with_role(&rule_pack, &input, connection_role)?;
                Ok((parsed, Some(execution), updated_peer_vars))
            },
        )
        .await
        .map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("拆解任务失败：{error}"))
        })??;

        let mut outcome = InboundOutcome {
            command_code: parsed.command_code.clone(),
            command_name: parsed.command_name.clone(),
            layout_id: parsed.layout_id.clone(),
            parse: Some(parsed),
            replies: Vec::new(),
            failures: Vec::new(),
            updated_peer_vars,
        };

        if ai_managed {
            return Ok(outcome);
        }

        let Some(execution) = execution else {
            return Ok(outcome);
        };
        outcome.replies = execution
            .hits
            .into_iter()
            .map(|hit| RuleReply {
                rule_id: hit.rule_id,
                rule_name: hit.rule_name,
                target: hit.target,
                data: hit.reply_data,
                delay_ms: hit.delay_ms,
            })
            .collect();
        outcome.failures = execution.failures;
        Ok(outcome)
    }

    async fn on_outbound(&self, frame: OutboundFrame<'_>) -> Result<OutboundOutcome, CoreError> {
        let Some(pack_id) = frame.protocol_pack_id else {
            return Ok(OutboundOutcome::default());
        };
        let pack = self.load_pack(pack_id).await?;
        let data = frame.data.to_vec();
        let parsed = tokio::task::spawn_blocking(move || {
            layout::parse_frame(&pack, &data, Direction::Tx)
        })
        .await
        .map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("拆解任务失败：{error}"))
        })?;
        Ok(OutboundOutcome {
            command_code: parsed.command_code.clone(),
            command_name: parsed.command_name.clone(),
            layout_id: parsed.layout_id.clone(),
            parse: Some(parsed),
        })
    }
}

/// 手工发送请求。
#[derive(Debug, Clone, PartialEq)]
pub struct SendRequest {
    /// 内容编码方式。
    pub mode: SendMode,
    /// 编码前内容。
    pub content: String,
    /// 发送目标。
    pub target: SendTarget,
    /// 来源，仅允许 `MANUAL` 或 `AI`。
    pub origin: MessageOrigin,
}

impl SendRequest {
    /// 按 `mode` 编码发送内容。
    ///
    /// HEX 非法返回 `INVALID_HEX`；BASE64 非法返回 `INVALID_ARGUMENT`。
    pub fn encode(&self) -> Result<Vec<u8>, CoreError> {
        match self.mode {
            SendMode::Text => Ok(self.content.as_bytes().to_vec()),
            SendMode::Hex => framing::decode_hex(&self.content).map_err(|reason| {
                CoreError::with_detail(
                    ErrorCode::InvalidHex,
                    "HEX 内容非法",
                    json!({ "reason": reason }),
                )
            }),
            SendMode::Base64 => decode_base64(&self.content).map_err(|reason| {
                CoreError::with_detail(
                    ErrorCode::InvalidArgument,
                    "BASE64 内容非法",
                    json!({ "reason": reason }),
                )
            }),
        }
    }
}

/// 解码标准 BASE64（忽略空白，容忍缺少填充符）。
fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 == 1 {
        return Err("BASE64 长度非法".to_string());
    }

    let group_count = cleaned.len().div_ceil(4);
    let mut output = Vec::with_capacity(group_count * 3);
    for (index, group) in cleaned.chunks(4).enumerate() {
        let is_last = index + 1 == group_count;
        let mut values = [0u8; 4];
        let mut padding = 0usize;
        for (position, value) in values.iter_mut().enumerate() {
            let byte = group.get(position).copied().unwrap_or(b'=');
            if byte == b'=' {
                padding += 1;
                *value = 0;
            } else {
                if padding > 0 {
                    return Err("BASE64 填充符位置非法".to_string());
                }
                *value = base64_value(byte)?;
            }
        }
        if padding > 2 {
            return Err("BASE64 填充符过多".to_string());
        }
        if padding > 0 && !is_last {
            return Err("BASE64 填充符只能出现在末尾".to_string());
        }

        output.push((values[0] << 2) | (values[1] >> 4));
        if padding < 2 {
            output.push(((values[1] & 0x0f) << 4) | (values[2] >> 2));
        }
        if padding < 1 {
            output.push(((values[2] & 0x03) << 6) | values[3]);
        }
    }
    Ok(output)
}

/// 单个 BASE64 字符的 6 位值。
fn base64_value(byte: u8) -> Result<u8, String> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        other => Err(format!("非法 BASE64 字符：{}", char::from(other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mode: SendMode, content: &str, origin: MessageOrigin) -> SendRequest {
        SendRequest {
            mode,
            content: content.to_string(),
            target: SendTarget::Default,
            origin,
        }
    }

    #[test]
    fn text_and_hex_encoding() {
        let encoded = request(SendMode::Text, "AB", MessageOrigin::Manual)
            .encode()
            .expect("文本编码");
        assert_eq!(encoded, b"AB");

        let encoded = request(SendMode::Hex, "41 42", MessageOrigin::Ai)
            .encode()
            .expect("HEX 编码");
        assert_eq!(encoded, b"AB");
    }

    #[test]
    fn invalid_hex_returns_invalid_hex() {
        let error = request(SendMode::Hex, "zz", MessageOrigin::Manual)
            .encode()
            .expect_err("非法 HEX 应失败");
        assert_eq!(error.code, ErrorCode::InvalidHex);
    }

    #[test]
    fn base64_encoding_and_validation() {
        let encoded = request(SendMode::Base64, "aGVsbG8=", MessageOrigin::Manual)
            .encode()
            .expect("BASE64 编码");
        assert_eq!(encoded, b"hello");

        let unpadded = request(SendMode::Base64, "aGVsbG8", MessageOrigin::Manual)
            .encode()
            .expect("无填充 BASE64");
        assert_eq!(unpadded, b"hello");

        let error = request(SendMode::Base64, "!!!!", MessageOrigin::Manual)
            .encode()
            .expect_err("非法 BASE64 应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);

        let error = request(SendMode::Base64, "====", MessageOrigin::Manual)
            .encode()
            .expect_err("填充符过多应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[tokio::test]
    async fn noop_hooks_return_empty_outcome() {
        let overrides = BTreeMap::new();
        let conn_vars = BTreeMap::new();
        let hooks = NoopPipelineHooks;
        let outcome = hooks
            .on_inbound(InboundFrame {
                connection_id: "conn_1",
                peer_id: None,
                source: None,
                data: b"data",
                protocol_pack_id: None,
                ai_managed: false,
                rule_overrides: &overrides,
                conn_vars: &conn_vars,
                connection_name: "测试连接",
                connection_role: None,
                peer_vars: &conn_vars,
            })
            .await
            .expect("空钩子");
        assert_eq!(outcome, InboundOutcome::default());
    }
}
