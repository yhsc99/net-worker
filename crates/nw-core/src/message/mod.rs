//! 消息模型。
//!
//! 字段与 DESIGN 6.5 一致；消息不落盘，ID 由进程内自增生成。
//! 同时包含 DESIGN 6.8 的拆解结果模型（`ParsedFrame` 等），供连接管线与 M2
//! 协议包模块共同复用，避免重复定义。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::framing;

pub mod buffer;

pub use buffer::MessageBuffer;

/// 消息方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Direction {
    /// 接收。
    Rx,
    /// 发送。
    Tx,
    /// 系统消息（不参与常规收发过滤）。
    System,
}

/// 消息来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MessageOrigin {
    /// 人工发送。
    Manual,
    /// 规则自动回复。
    Rule,
    /// AI 发起。
    Ai,
    /// 系统产生。
    System,
}

/// 发送内容编码方式。
///
/// 与 DESIGN 6.10 的 `SendMode` 语义一致，M2 协议包模块直接复用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SendMode {
    /// 文本，按 UTF-8 编码。
    #[default]
    Text,
    /// HEX 字符串。
    Hex,
    /// BASE64 字符串。
    Base64,
}

/// 消息实体。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    /// 消息 ID。
    pub message_id: String,
    /// 所属连接 ID。
    pub connection_id: String,
    /// 关联 peer。
    pub peer_id: Option<String>,
    /// 方向。
    pub direction: Direction,
    /// 来源。
    pub origin: MessageOrigin,
    /// 产生时间（毫秒时间戳）。
    pub timestamp: i64,
    /// 小写 HEX 数据。
    pub data_hex: String,
    /// UTF-8 可解码时的文本内容。
    pub text: Option<String>,
    /// 字节数。
    pub size: usize,
    /// 来源地址。
    pub source: Option<String>,
    /// 目标地址。
    pub destination: Option<String>,
    /// 命令码。
    pub command_code: Option<String>,
    /// 命令名。
    pub command_name: Option<String>,
    /// 命中的布局 ID。
    pub layout_id: Option<String>,
    /// 拆解结果。
    pub parse: Option<ParsedFrame>,
    /// 是否因超过单条上限被截断。
    pub truncated: bool,
}

impl Message {
    /// 由原始字节构造消息，自动回填 HEX、文本、大小与时间戳。
    pub fn from_bytes(
        connection_id: impl Into<String>,
        peer_id: Option<String>,
        direction: Direction,
        origin: MessageOrigin,
        data: &[u8],
        source: Option<String>,
        destination: Option<String>,
    ) -> Self {
        Self {
            message_id: crate::ids::next_message_id(),
            connection_id: connection_id.into(),
            peer_id,
            direction,
            origin,
            timestamp: now_ms(),
            data_hex: framing::encode_hex(data),
            text: String::from_utf8(data.to_vec()).ok(),
            size: data.len(),
            source,
            destination,
            command_code: None,
            command_name: None,
            layout_id: None,
            parse: None,
            truncated: false,
        }
    }

    /// 判断消息是否满足查询过滤条件。
    pub fn matches(&self, query: &MessageQuery) -> bool {
        if query
            .direction
            .is_some_and(|direction| direction != self.direction)
        {
            return false;
        }
        if query
            .command_code
            .as_ref()
            .is_some_and(|code| self.command_code.as_ref() != Some(code))
        {
            return false;
        }
        if query.origin.is_some_and(|origin| origin != self.origin) {
            return false;
        }
        if query.from_time.is_some_and(|from| self.timestamp < from) {
            return false;
        }
        if query.to_time.is_some_and(|to| self.timestamp > to) {
            return false;
        }
        if let Some(keyword) = query.keyword.as_deref() {
            let keyword = keyword.to_lowercase();
            if keyword.is_empty() {
                return true;
            }
            let hex_keyword = normalize_hex_keyword(keyword.trim());
            let in_hex = self.data_hex.contains(&keyword)
                || hex_keyword
                    .as_deref()
                    .is_some_and(|hex| hex != keyword && self.data_hex.contains(hex));
            let in_text = self
                .text
                .as_deref()
                .is_some_and(|text| text.to_lowercase().contains(&keyword));
            let in_command = self
                .command_name
                .as_deref()
                .is_some_and(|name| name.to_lowercase().contains(&keyword));
            if !(in_hex || in_text || in_command) {
                return false;
            }
        }
        true
    }

    /// 按单条字节上限截断消息内容并置 `truncated=true`。
    ///
    /// 截断保留前 `max_bytes` 字节，同步更新 `dataHex`、`text` 与 `size`。
    pub fn enforce_size_limit(&mut self, max_bytes: usize) {
        if max_bytes == 0 || self.size <= max_bytes {
            return;
        }
        let mut bytes = framing::decode_hex(&self.data_hex).unwrap_or_default();
        bytes.truncate(max_bytes);
        self.data_hex = framing::encode_hex(&bytes);
        self.text = String::from_utf8(bytes.clone()).ok();
        self.size = bytes.len();
        self.truncated = true;
    }
}

/// 搜索关键词的 HEX 规范化串：仅由十六进制数字、ASCII 空白与冒号组成（可带 `0x` 前缀）时返回紧凑小写串。
fn normalize_hex_keyword(word: &str) -> Option<String> {
    let trimmed = word.trim();
    let without_prefix = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if without_prefix.is_empty() {
        return None;
    }
    let mut compact = String::with_capacity(without_prefix.len());
    for ch in without_prefix.chars() {
        if ch.is_ascii_whitespace() || ch == ':' {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return None;
        }
        compact.push(ch.to_ascii_lowercase());
    }
    if compact.is_empty() {
        None
    } else {
        Some(compact)
    }
}

/// 消息查询条件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageQuery {
    /// 单页条数，默认 200，上限 1000。
    #[serde(default = "default_query_limit")]
    pub limit: usize,
    /// 只返回该消息之前（更旧）的消息。
    #[serde(default)]
    pub before_message_id: Option<String>,
    /// 方向过滤。
    #[serde(default)]
    pub direction: Option<Direction>,
    /// 来源过滤。
    #[serde(default)]
    pub origin: Option<MessageOrigin>,
    /// 关键字，匹配 `dataHex` / `text` / `commandName`。
    #[serde(default)]
    pub keyword: Option<String>,
    /// 起始时间（含）。
    #[serde(default)]
    pub from_time: Option<i64>,
    /// 结束时间（含）。
    #[serde(default)]
    pub to_time: Option<i64>,
    /// 命令码过滤。
    #[serde(default)]
    pub command_code: Option<String>,
}

impl Default for MessageQuery {
    fn default() -> Self {
        Self {
            limit: default_query_limit(),
            before_message_id: None,
            direction: None,
            origin: None,
            keyword: None,
            from_time: None,
            to_time: None,
            command_code: None,
        }
    }
}

impl MessageQuery {
    /// 返回规范化后的单页条数：0 视为默认值，超上限截断到 1000。
    pub fn effective_limit(&self) -> usize {
        if self.limit == 0 {
            default_query_limit()
        } else {
            self.limit.min(MAX_QUERY_LIMIT)
        }
    }
}

/// 消息分页结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    /// 当前页消息，按时间从新到旧排列。
    pub items: Vec<Message>,
    /// 满足过滤条件的消息总数。
    pub total: usize,
    /// 是否还有更旧的消息。
    pub has_more: bool,
    /// 缓冲中仍保留的最旧消息 ID。
    pub oldest_message_id: Option<String>,
}

/// 默认单页条数。
pub const DEFAULT_QUERY_LIMIT: usize = 200;
/// 单页条数上限。
pub const MAX_QUERY_LIMIT: usize = 1_000;

/// 返回默认单页条数。
fn default_query_limit() -> usize {
    DEFAULT_QUERY_LIMIT
}

/// 拆解状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ParseStatus {
    /// 完全匹配。
    Ok,
    /// 部分解析。
    Partial,
    /// 解析失败。
    Failed,
    /// 未匹配布局。
    Unmatched,
}

/// 字段解析状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FieldStatus {
    /// 成功。
    Ok,
    /// 失败。
    Failed,
}

/// 拆解字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedField {
    /// 字段序号。
    pub index: usize,
    /// 英文字段名。
    pub name: String,
    /// 中文字段名。
    pub name_zh: String,
    /// 相对帧首的偏移。
    pub offset: usize,
    /// 字段字节数。
    pub length: usize,
    /// 原始字节。
    pub raw_hex: String,
    /// 展示文本。
    pub display: String,
    /// 枚举含义。
    pub enum_label: Option<String>,
    /// 单位。
    pub unit: Option<String>,
    /// 说明。
    pub description: Option<String>,
    /// 解析状态。
    pub status: FieldStatus,
    /// 失败原因。
    pub error: Option<String>,
    /// 位域或重复组子字段。
    pub children: Vec<ParsedField>,
}

/// 校验结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumResult {
    /// 校验名称。
    pub name: String,
    /// 算法名。
    pub algorithm: String,
    /// 期望值 HEX。
    pub expected_hex: String,
    /// 实际值 HEX。
    pub actual_hex: String,
    /// 是否通过。
    pub passed: bool,
    /// 是否实际完成校验；`false` 表示参数无法确定（标记「未校验」）。
    ///
    /// 为保持既有输出不变，`true` 时不序列化该字段。
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub verified: bool,
    /// 未校验或失败时的补充说明；正常通过时不输出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// 内置布尔默认值。
fn default_true() -> bool {
    true
}

/// 序列化时省略 `true`。
fn is_true(value: &bool) -> bool {
    *value
}

/// 拆解结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedFrame {
    /// 解析状态。
    pub status: ParseStatus,
    /// 被拆解帧的字节数。
    pub size: usize,
    /// 布局 ID。
    pub layout_id: Option<String>,
    /// 布局名。
    pub layout_name: Option<String>,
    /// 命令码。
    pub command_code: Option<String>,
    /// 命令名。
    pub command_name: Option<String>,
    /// 字段列表。
    pub fields: Vec<ParsedField>,
    /// 校验结果。
    pub checksums: Vec<ChecksumResult>,
    /// 布局消费末尾之后剩余的字节数。
    #[serde(default)]
    pub trailing_bytes: usize,
    /// 失败原因。
    pub error: Option<String>,
}

/// 规范化命令码过滤文本：接受十进制或 `0x`/`0X` 前缀十六进制，统一输出十进制文本。
pub fn normalize_command_code(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::invalid_argument("命令码不能为空"));
    }
    let value = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(CoreError::invalid_argument(format!(
                "命令码格式非法：{raw}"
            )));
        }
        u64::from_str_radix(hex, 16)
            .map_err(|_| CoreError::invalid_argument(format!("命令码超出范围：{raw}")))?
    } else {
        if !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CoreError::invalid_argument(format!(
                "命令码格式非法：{raw}"
            )));
        }
        trimmed
            .parse::<u64>()
            .map_err(|_| CoreError::invalid_argument(format!("命令码超出范围：{raw}")))?
    };
    Ok(value.to_string())
}

/// 当前毫秒时间戳；系统时钟异常时回退 0。
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    #[test]
    fn normalize_command_code_accepts_decimal_and_hex() {
        assert_eq!(normalize_command_code("102").expect("十进制"), "102");
        assert_eq!(normalize_command_code("0x66").expect("小写十六进制"), "102");
        assert_eq!(normalize_command_code("0X13").expect("大写十六进制"), "19");
        assert_eq!(normalize_command_code(" 0x13 ").expect("去空白"), "19");
        assert_eq!(normalize_command_code("0019").expect("十进制去前导零"), "19");
    }

    #[test]
    fn normalize_command_code_rejects_empty_and_invalid() {
        for raw in ["", "  ", "zz", "0x", "0xzz", "-1", "0x10000000000000000"] {
            let error = normalize_command_code(raw).expect_err(raw);
            assert_eq!(error.code, ErrorCode::InvalidArgument);
            assert!(!error.message.is_empty());
        }
    }

    #[test]
    fn message_serializes_with_camel_case_and_screaming_snake_enums() {
        let mut message = Message::from_bytes(
            "conn_1",
            Some("peer_1".to_string()),
            Direction::Rx,
            MessageOrigin::System,
            b"Hello",
            Some("127.0.0.1:1".to_string()),
            None,
        );
        message.command_code = Some("01".to_string());

        let value = serde_json::to_value(&message).expect("序列化消息");
        assert_eq!(value["messageId"], message.message_id);
        assert_eq!(value["dataHex"], "48656c6c6f");
        assert_eq!(value["direction"], "RX");
        assert_eq!(value["origin"], "SYSTEM");
        assert_eq!(value["text"], "Hello");
        assert_eq!(value["size"], 5);
        assert_eq!(value["truncated"], false);
    }

    #[test]
    fn invalid_utf8_leaves_text_empty() {
        let message = Message::from_bytes(
            "conn_1",
            None,
            Direction::Rx,
            MessageOrigin::System,
            &[0xff, 0x00],
            None,
            None,
        );
        assert_eq!(message.text, None);
        assert_eq!(message.data_hex, "ff00");
        assert_eq!(message.size, 2);
    }

    #[test]
    fn enforce_size_limit_truncates_and_flags() {
        let mut message = Message::from_bytes(
            "conn_1",
            None,
            Direction::Tx,
            MessageOrigin::Manual,
            b"0123456789",
            None,
            None,
        );
        message.enforce_size_limit(4);
        assert!(message.truncated);
        assert_eq!(message.size, 4);
        assert_eq!(message.data_hex, "30313233");
        assert_eq!(message.text.as_deref(), Some("0123"));
    }

    #[test]
    fn query_limit_is_clamped() {
        let mut query = MessageQuery::default();
        assert_eq!(query.effective_limit(), 200);
        query.limit = 5_000;
        assert_eq!(query.effective_limit(), 1_000);
        query.limit = 0;
        assert_eq!(query.effective_limit(), 200);
    }

    #[test]
    fn hex_keyword_accepts_spaces_colons_and_prefix() {
        let message = Message::from_bytes(
            "conn_1",
            None,
            Direction::Rx,
            MessageOrigin::System,
            &[0x0f, 0x00, 0x99],
            None,
            None,
        );
        for keyword in [
            "0f0099",
            "0F0099",
            "0f 00 99",
            "0f:00:99",
            "0x0f0099",
            "0X0F:00 99",
            " 0f\t00\n99 ",
        ] {
            let query = MessageQuery {
                keyword: Some(keyword.to_string()),
                ..MessageQuery::default()
            };
            assert!(message.matches(&query), "应命中：{keyword}");
        }
        for keyword in ["0f 00 88", "0f 00 9a", "0g0099"] {
            let query = MessageQuery {
                keyword: Some(keyword.to_string()),
                ..MessageQuery::default()
            };
            assert!(!message.matches(&query), "不应命中：{keyword}");
        }
    }

    #[test]
    fn keyword_still_matches_text_and_command_name() {
        let mut message = Message::from_bytes(
            "conn_1",
            None,
            Direction::Rx,
            MessageOrigin::System,
            "心跳 应答".as_bytes(),
            None,
            None,
        );
        message.command_name = Some("PING Reply".to_string());
        let text_query = MessageQuery {
            keyword: Some("心跳 应答".to_string()),
            ..MessageQuery::default()
        };
        assert!(message.matches(&text_query));
        let command_query = MessageQuery {
            keyword: Some("ping reply".to_string()),
            ..MessageQuery::default()
        };
        assert!(message.matches(&command_query));
    }
}
