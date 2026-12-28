//! 统一错误模型。
//!
//! 对外结构固定为 `{ code, message, detail }`，其中 `detail` 为可选 JSON 补充信息。
//! 所有公共能力均以 [`CoreError`] 返回失败，避免吞掉底层异常。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 错误码集合，与 DESIGN 5、6.1 节保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// 参数缺失、类型错误或取值越界。
    InvalidArgument,
    /// 目标资源不存在。
    NotFound,
    /// 建立连接失败。
    ConnectionFailed,
    /// 端口已被占用。
    PortInUse,
    /// 数据发送失败。
    SendFailed,
    /// HEX 字符串非法。
    InvalidHex,
    /// 协议包内容非法。
    PackInvalid,
    /// 协议包不存在。
    PackNotFound,
    /// 未匹配到布局。
    LayoutNotMatched,
    /// 拆解报文失败。
    ParseFailed,
    /// 组装报文失败。
    BuildFailed,
    /// 规则执行失败。
    RuleFailed,
    /// 存储读写失败。
    StorageFailed,
    /// MCP 能力未启用。
    McpDisabled,
    /// 未归类的内部错误。
    Internal,
    /// 脚本算法清单或脚本文件非法。
    AlgorithmInvalid,
    /// 脚本算法超过清单声明的执行时限。
    AlgorithmTimeout,
    /// 脚本算法超过清单声明的内存上限。
    AlgorithmMemoryLimit,
    /// 脚本算法运行期错误。
    AlgorithmScriptError,
    /// 脚本算法输出超过清单声明的长度上限。
    AlgorithmOutputTooLarge,
    /// 脚本算法与内置算法同名或重复注册。
    AlgorithmConflict,
}

impl ErrorCode {
    /// 返回错误码的对外字符串表示。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::NotFound => "NOT_FOUND",
            Self::ConnectionFailed => "CONNECTION_FAILED",
            Self::PortInUse => "PORT_IN_USE",
            Self::SendFailed => "SEND_FAILED",
            Self::InvalidHex => "INVALID_HEX",
            Self::PackInvalid => "PACK_INVALID",
            Self::PackNotFound => "PACK_NOT_FOUND",
            Self::LayoutNotMatched => "LAYOUT_NOT_MATCHED",
            Self::ParseFailed => "PARSE_FAILED",
            Self::BuildFailed => "BUILD_FAILED",
            Self::RuleFailed => "RULE_FAILED",
            Self::StorageFailed => "STORAGE_FAILED",
            Self::McpDisabled => "MCP_DISABLED",
            Self::Internal => "INTERNAL",
            Self::AlgorithmInvalid => "ALGORITHM_INVALID",
            Self::AlgorithmTimeout => "ALGORITHM_TIMEOUT",
            Self::AlgorithmMemoryLimit => "ALGORITHM_MEMORY_LIMIT",
            Self::AlgorithmScriptError => "ALGORITHM_SCRIPT_ERROR",
            Self::AlgorithmOutputTooLarge => "ALGORITHM_OUTPUT_TOO_LARGE",
            Self::AlgorithmConflict => "ALGORITHM_CONFLICT",
        }
    }
}

/// 统一错误类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}", code = .code.as_str())]
pub struct CoreError {
    /// 稳定错误码。
    pub code: ErrorCode,
    /// 面向用户的可读错误信息。
    pub message: String,
    /// 结构化补充信息，可为空。
    pub detail: Option<Value>,
}

impl CoreError {
    /// 构造不带补充信息的错误。
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
        }
    }

    /// 构造带结构化补充信息的错误。
    pub fn with_detail(code: ErrorCode, message: impl Into<String>, detail: Value) -> Self {
        Self {
            code,
            message: message.into(),
            detail: Some(detail),
        }
    }

    /// 构造参数错误。
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }

    /// 构造资源不存在错误。
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    /// 构造连接失败错误。
    pub fn connection_failed(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ConnectionFailed, message)
    }

    /// 构造端口占用错误。
    pub fn port_in_use(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::PortInUse, message)
    }

    /// 构造发送失败错误。
    pub fn send_failed(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SendFailed, message)
    }

    /// 构造存储失败错误。
    pub fn storage_failed(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::StorageFailed, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_code_serializes_as_screaming_snake_case() {
        let value = serde_json::to_value(ErrorCode::PortInUse).expect("序列化错误码");
        assert_eq!(value, serde_json::json!("PORT_IN_USE"));
    }

    #[test]
    fn core_error_serializes_with_code_message_and_detail() {
        let error = CoreError::with_detail(
            ErrorCode::NotFound,
            "事件游标已过期",
            serde_json::json!({ "latestCursor": 42 }),
        );
        let value = serde_json::to_value(&error).expect("序列化错误");

        assert_eq!(value["code"], "NOT_FOUND");
        assert_eq!(value["message"], "事件游标已过期");
        assert_eq!(value["detail"]["latestCursor"], 42);
    }

    #[test]
    fn core_error_detail_defaults_to_null() {
        let value = serde_json::to_value(CoreError::invalid_argument("bad")).expect("序列化错误");
        assert!(value["detail"].is_null());
    }
}
