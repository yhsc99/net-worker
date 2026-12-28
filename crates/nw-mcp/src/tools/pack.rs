//! 协议包相关 MCP 工具的参数模型与执行入口。

use nw_core::error::CoreError;
use nw_core::message::Direction;
use nw_core::pack::{Endian, SampleCommand, SampleFrame, SuggestHints, SuggestRequest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BoxFuture, McpBackend};

/// 协议包 ID 参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackIdArgs {
    /// 协议包 ID。
    pub pack_id: String,
}

/// 协议包校验参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct ValidatePackArgs {
    /// 待校验的完整协议包 JSON；与 `filePath` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<Value>,
    /// 本机协议包 JSON 文件路径；与 `pack` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// 独立成文的使用说明正文 Markdown；内联 `pack` 模式必填，`filePath` 模式读取同目录说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<String>,
}

/// 协议包导入参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportPackArgs {
    /// 待导入的完整协议包 JSON；与 `filePath` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<Value>,
    /// 本机协议包 JSON 文件路径；与 `pack` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// 独立成文的使用说明正文 Markdown；内联 `pack` 模式必填，`filePath` 模式读取同目录说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<String>,
    /// 冲突策略：`COPY` / `REPLACE` / `MERGE`。
    pub strategy: String,
}

/// 协议包保存参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SavePackArgs {
    /// 完整协议包 JSON，按 ID 覆盖保存。
    pub pack: Value,
    /// 独立成文的使用说明正文 Markdown（必填、非空、不限长度）；缺失由后端工具返回统一错误结构。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<String>,
}

/// 样例帧。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestSampleArg {
    /// 帧内容 HEX。
    pub hex: String,
    /// 可选方向：`RX` / `TX` / `SYSTEM`。
    #[serde(default)]
    pub direction: Option<String>,
}

/// 命令清单项。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestCommandArg {
    /// 命令码，十进制或 `0x` 前缀十六进制文本。
    pub code: String,
    /// 中文名称。
    pub name_zh: String,
    /// 可选方向：`RX` / `TX` / `SYSTEM`。
    #[serde(default)]
    pub direction: Option<String>,
}

/// 反推提示。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestHintsArg {
    /// 草稿协议包 ID。
    #[serde(default)]
    pub pack_id: Option<String>,
    /// 草稿显示名称。
    #[serde(default)]
    pub name: Option<String>,
    /// 命令码起始偏移。
    #[serde(default)]
    pub command_offset: Option<usize>,
    /// 命令码字节数，只允许 1 / 2 / 4。
    #[serde(default)]
    pub command_bytes: Option<usize>,
    /// 命令码字节序：`BE` / `LE`。
    #[serde(default)]
    pub command_endian: Option<String>,
    /// 帧首前缀 HEX；给出时只保留匹配该前缀的样例。
    #[serde(default)]
    pub header_hex: Option<String>,
}

/// 样例帧反推参数。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestPackArgs {
    /// 样例帧列表。
    pub samples: Vec<SuggestSampleArg>,
    /// 命令清单。
    pub commands: Vec<SuggestCommandArg>,
    /// 可选提示。
    #[serde(default)]
    pub hints: Option<SuggestHintsArg>,
}

fn call<'a>(
    backend: &'a dyn McpBackend,
    operation: &'a str,
    params: Value,
) -> BoxFuture<'a, Result<Value, CoreError>> {
    backend.call(operation, params)
}

/// 列举全部协议包摘要。
pub async fn list(backend: &dyn McpBackend) -> Result<Value, CoreError> {
    call(backend, "list_packs", Value::Null).await
}

/// 读取完整协议包。
pub async fn get(backend: &dyn McpBackend, args: PackIdArgs) -> Result<Value, CoreError> {
    call(backend, "get_pack", crate::tools::to_params(args)?).await
}

/// 校验协议包但不落盘。
pub async fn validate(
    backend: &dyn McpBackend,
    args: ValidatePackArgs,
) -> Result<Value, CoreError> {
    call(backend, "validate_pack", crate::tools::to_params(args)?).await
}

/// 按冲突策略导入协议包。
pub async fn import(backend: &dyn McpBackend, args: ImportPackArgs) -> Result<Value, CoreError> {
    call(backend, "import_pack", crate::tools::to_params(args)?).await
}

/// 导出规范化协议包 JSON。
pub async fn export(backend: &dyn McpBackend, args: PackIdArgs) -> Result<Value, CoreError> {
    call(backend, "export_pack", crate::tools::to_params(args)?).await
}

/// 覆盖保存协议包。
///
/// `guide` 缺失或为 `null` 时返回统一 `INVALID_ARGUMENT` 错误结构，避免框架暴露
/// 参数反序列化原始字符串；空白说明仍交给后端校验并返回 `PACK_INVALID`。
pub async fn save(backend: &dyn McpBackend, args: SavePackArgs) -> Result<Value, CoreError> {
    let SavePackArgs { pack, guide } = args;
    let Some(guide) = guide else {
        return Err(CoreError::invalid_argument(
            "缺少参数：guide（协议包使用说明正文，必填）",
        ));
    };
    let params = crate::tools::to_params(SavePackArgs {
        pack,
        guide: Some(guide),
    })?;
    call(backend, "save_pack", params).await
}

/// 删除协议包（破坏性）。
pub async fn delete(backend: &dyn McpBackend, args: PackIdArgs) -> Result<Value, CoreError> {
    call(backend, "delete_pack", crate::tools::to_params(args)?).await
}

/// 列举协议包模板。
pub async fn templates(backend: &dyn McpBackend, args: PackIdArgs) -> Result<Value, CoreError> {
    call(backend, "list_templates", crate::tools::to_params(args)?).await
}

/// 从样例帧反推协议包草稿；草稿不落盘。
pub async fn suggest(backend: &dyn McpBackend, args: SuggestPackArgs) -> Result<Value, CoreError> {
    let request = request_from_args(args)?;
    call(
        backend,
        "suggest_pack_from_samples",
        crate::tools::to_params(request)?,
    )
    .await
}

/// 把 MCP 参数转换为核心反推入参。
fn request_from_args(args: SuggestPackArgs) -> Result<SuggestRequest, CoreError> {
    let mut samples = Vec::with_capacity(args.samples.len());
    for sample in args.samples {
        samples.push(SampleFrame {
            hex: sample.hex,
            direction: parse_direction(sample.direction)?,
        });
    }
    let mut commands = Vec::with_capacity(args.commands.len());
    for command in args.commands {
        commands.push(SampleCommand {
            code: command.code,
            name_zh: command.name_zh,
            direction: parse_direction(command.direction)?,
        });
    }
    let hints = match args.hints {
        None => None,
        Some(hints) => Some(SuggestHints {
            pack_id: hints.pack_id,
            name: hints.name,
            command_offset: hints.command_offset,
            command_bytes: hints.command_bytes,
            command_endian: parse_endian(hints.command_endian)?,
            header_hex: hints.header_hex,
        }),
    };
    Ok(SuggestRequest {
        samples,
        commands,
        hints,
    })
}

/// 解析方向文本。
fn parse_direction(raw: Option<String>) -> Result<Option<Direction>, CoreError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" => Ok(None),
        "RX" => Ok(Some(Direction::Rx)),
        "TX" => Ok(Some(Direction::Tx)),
        "SYSTEM" => Ok(Some(Direction::System)),
        other => Err(CoreError::invalid_argument(format!(
            "不支持的方向：{other}"
        ))),
    }
}

/// 解析字节序文本。
fn parse_endian(raw: Option<String>) -> Result<Option<Endian>, CoreError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" => Ok(None),
        "BE" => Ok(Some(Endian::Be)),
        "LE" => Ok(Some(Endian::Le)),
        "NONE" => Ok(Some(Endian::None)),
        other => Err(CoreError::invalid_argument(format!(
            "不支持的字节序：{other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_args_convert_to_core_request() {
        let args = SuggestPackArgs {
            samples: vec![SuggestSampleArg {
                hex: "AA66".to_string(),
                direction: Some("rx".to_string()),
            }],
            commands: vec![SuggestCommandArg {
                code: "0x66".to_string(),
                name_zh: "心跳".to_string(),
                direction: None,
            }],
            hints: Some(SuggestHintsArg {
                command_offset: Some(1),
                command_bytes: Some(1),
                command_endian: Some("BE".to_string()),
                ..SuggestHintsArg::default()
            }),
        };
        let request = request_from_args(args).expect("转换成功");
        assert_eq!(request.samples[0].direction, Some(Direction::Rx));
        assert_eq!(
            request
                .hints
                .as_ref()
                .and_then(|hints| hints.command_endian),
            Some(Endian::Be)
        );
    }

    #[test]
    fn invalid_direction_is_rejected() {
        let error = parse_direction(Some("sideways".to_string())).expect_err("非法方向");
        assert_eq!(error.code, nw_core::error::ErrorCode::InvalidArgument);
    }

    #[test]
    fn validate_pack_args_accept_inline_or_file_path() {
        let inline: ValidatePackArgs = serde_json::from_value(
            serde_json::json!({ "pack": { "id": "demo" }, "guide": "# 用法" }),
        )
        .expect("inline 参数");
        assert!(inline.pack.is_some());
        assert!(inline.file_path.is_none());
        assert_eq!(inline.guide.as_deref(), Some("# 用法"));

        let by_file: ValidatePackArgs =
            serde_json::from_value(serde_json::json!({ "filePath": "C:/tmp/pack.json" }))
                .expect("filePath 参数");
        assert!(by_file.pack.is_none());
        assert_eq!(by_file.file_path.as_deref(), Some("C:/tmp/pack.json"));
        assert!(by_file.guide.is_none());

        let empty: ValidatePackArgs =
            serde_json::from_value(serde_json::json!({})).expect("空参数交由后端报错");
        assert!(empty.pack.is_none());
        assert!(empty.file_path.is_none());
    }

    #[test]
    fn save_pack_args_guide_is_optional_and_import_guide_is_optional() {
        let missing: SavePackArgs = serde_json::from_value(serde_json::json!({
            "pack": { "id": "demo" }
        }))
        .expect("缺 guide 先进入工具层返回统一错误");
        assert!(missing.guide.is_none());

        let null: SavePackArgs = serde_json::from_value(serde_json::json!({
            "pack": { "id": "demo" },
            "guide": null
        }))
        .expect("null guide 由工具层统一报错");
        assert!(null.guide.is_none());

        let saved: SavePackArgs = serde_json::from_value(serde_json::json!({
            "pack": { "id": "demo" },
            "guide": "# 使用说明"
        }))
        .expect("带 guide 的保存参数");
        assert_eq!(saved.guide.as_deref(), Some("# 使用说明"));

        let imported: ImportPackArgs = serde_json::from_value(serde_json::json!({
            "pack": { "id": "demo" },
            "strategy": "COPY"
        }))
        .expect("导入参数 guide 可选");
        assert!(imported.guide.is_none());
    }

    struct RecordingBackend {
        captured: std::sync::Arc<std::sync::Mutex<Option<Value>>>,
    }

    impl McpBackend for RecordingBackend {
        fn call<'a>(
            &'a self,
            operation: &'a str,
            params: Value,
        ) -> crate::BoxFuture<'a, Result<Value, CoreError>> {
            Box::pin(async move {
                assert_eq!(operation, "save_pack");
                *self.captured.lock().expect("捕获锁") = Some(params);
                Ok(Value::Null)
            })
        }

        fn endpoint(&self) -> String {
            "http://127.0.0.1:17890/mcp".to_string()
        }
    }

    #[tokio::test]
    async fn save_pack_missing_or_null_guide_returns_unified_error() {
        let captured = std::sync::Arc::new(std::sync::Mutex::new(None));
        let backend = RecordingBackend {
            captured: std::sync::Arc::clone(&captured),
        };
        for raw in [
            serde_json::json!({ "pack": { "id": "demo" } }),
            serde_json::json!({ "pack": { "id": "demo" }, "guide": null }),
        ] {
            let args: SavePackArgs = serde_json::from_value(raw).expect("参数模型容许缺失");
            let error = save(&backend, args).await.expect_err("缺少 guide 统一报错");
            assert_eq!(error.code, nw_core::error::ErrorCode::InvalidArgument);
            assert_eq!(
                error.message,
                "缺少参数：guide（协议包使用说明正文，必填）"
            );
        }
        assert!(
            captured.lock().expect("捕获锁").is_none(),
            "缺参不应调用后端"
        );

        let blank_args: SavePackArgs = serde_json::from_value(serde_json::json!({
            "pack": { "id": "demo" },
            "guide": "  \n "
        }))
        .expect("空白说明参数");
        save(&backend, blank_args).await.expect("空白说明交后端返回");
        let params = captured
            .lock()
            .expect("捕获锁")
            .clone()
            .expect("后端收到参数");
        assert_eq!(params["guide"], "  \n ");
    }
}
