//! MCP 错误映射与工具结果封装。
//!
//! 项目错误统一为 [`nw_core::error::CoreError`]（`{ code, message, detail }`）。
//! MCP 工具失败时把该结构放入 JSON-RPC 错误的 `data`，同时保留人类可读的
//! `message`，便于 AI 客户端按稳定错误码分支处理。

use nw_core::error::CoreError;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::ErrorData as McpError;
use serde::Serialize;
use serde_json::{json, Value};

/// 把项目错误转换为 MCP 工具错误。
///
/// `data` 固定为 `{ code, message, detail }`，与 DESIGN 5 节一致。
pub fn to_mcp_error(error: CoreError) -> McpError {
    let detail = json!({
        "code": error.code.as_str(),
        "message": error.message,
        "detail": error.detail,
    });
    McpError::new(
        rmcp::model::ErrorCode::INTERNAL_ERROR,
        format!("{}: {}", error.code.as_str(), error.message),
        Some(detail),
    )
}

/// 把可序列化结果包装为单个文本内容块。
pub fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string(value).map_err(|error| {
        to_mcp_error(CoreError::new(
            nw_core::error::ErrorCode::Internal,
            format!("序列化工具结果失败：{error}"),
        ))
    })?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

/// 把 `Result<Value, CoreError>` 转换为 MCP 工具结果。
pub fn value_result(result: Result<Value, CoreError>) -> Result<CallToolResult, McpError> {
    match result {
        Ok(value) => json_result(&value),
        Err(error) => Err(to_mcp_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nw_core::error::ErrorCode;

    #[test]
    fn core_error_maps_to_structured_mcp_data() {
        let error = CoreError::with_detail(
            ErrorCode::PortInUse,
            "端口已被占用",
            json!({ "port": 17890 }),
        );
        let mapped = to_mcp_error(error);
        let data = mapped.data.expect("错误明细");
        assert_eq!(data["code"], "PORT_IN_USE");
        assert_eq!(data["message"], "端口已被占用");
        assert_eq!(data["detail"]["port"], 17890);
        assert!(mapped.message.contains("PORT_IN_USE"));
    }

    #[test]
    fn json_result_contains_serialized_payload() {
        let result = json_result(&json!({ "ok": true })).expect("工具结果");
        assert_eq!(result.is_error, Some(false));
        let content = result.content.first().expect("内容块");
        let text = content.as_text().expect("文本内容");
        assert_eq!(text.text, "{\"ok\":true}");
    }
}
