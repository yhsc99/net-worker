//! 拆解与组装命令。
//!
//! 对应 DESIGN 第 10 节的 `parse_frame` 与 `build_frame`。拆解模型、布局
//! 匹配、变量与校验全部复用 `nw-core`，本模块只做参数解析与 DTO 转换。

use std::collections::BTreeMap;

use nw_core::error::{CoreError, ErrorCode};
use nw_core::framing;
use nw_core::layout::{self, BuildOptions, ParsedFrame};
use nw_core::message::Direction;
use nw_core::vars::VarRuntime;
use serde::Serialize;
use serde_json::{Map, Value};
use tauri::State;

use crate::state::AppState;

use super::{load_pack, required};

/// 组装结果。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildFrameResult {
    /// 小写 HEX 报文。
    pub data_hex: String,
    /// 字节数。
    pub size: usize,
    /// 回读拆解结果。
    pub parsed: ParsedFrame,
    /// 自检提示。
    pub warnings: Vec<String>,
}

/// 离线拆解报文。
///
/// 给出 `layoutId` 时按指定布局拆解，否则按协议包布局顺序自动匹配；
/// `direction` 缺省为 `RX`，HEX 非法返回 `INVALID_HEX`。
#[tauri::command]
pub fn parse_frame(
    state: State<'_, AppState>,
    pack_id: Option<String>,
    layout_id: Option<String>,
    direction: Option<String>,
    data_hex: Option<String>,
) -> Result<ParsedFrame, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    let data_hex = required(data_hex, "dataHex")?;
    let direction = parse_direction(direction)?;
    let data = decode_hex(&data_hex)?;
    let pack = load_pack(state.inner(), &pack_id)?;

    match layout_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        Some(layout_id) => layout::parse_with_layout(&pack, layout_id, &data),
        None => Ok(layout::parse_frame(&pack, &data, direction)),
    }
}

/// 按布局或模板组装报文。
///
/// `values` 为字段显式取值（可省略，默认空对象），`vars` 为协议包变量输入；
/// 给出 `connectionId` 时启用该连接为「每条连接填写」变量保存的值，
/// 供发送前预览使用。服务端连接组装模板时可按 `peerId` 指定预览目标 peer，
/// 未指定时唯一 peer 自动选中、多个 peer 返回明确错误。非法取值返回
/// `BUILD_FAILED`，协议包或引用对象不存在返回 `PACK_NOT_FOUND` / `NOT_FOUND`。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn build_frame(
    state: State<'_, AppState>,
    pack_id: Option<String>,
    layout_id: Option<String>,
    template_id: Option<String>,
    values: Option<Map<String, Value>>,
    vars: Option<Map<String, Value>>,
    connection_id: Option<String>,
    peer_id: Option<String>,
) -> Result<BuildFrameResult, CoreError> {
    build_frame_inner(
        state.inner(),
        pack_id,
        layout_id,
        template_id,
        values,
        vars,
        connection_id,
        peer_id,
    )
}

/// 组装实现；拆出便于单元测试直接使用 `AppState`。
#[allow(clippy::too_many_arguments)]
fn build_frame_inner(
    state: &AppState,
    pack_id: Option<String>,
    layout_id: Option<String>,
    template_id: Option<String>,
    values: Option<Map<String, Value>>,
    vars: Option<Map<String, Value>>,
    connection_id: Option<String>,
    peer_id: Option<String>,
) -> Result<BuildFrameResult, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    let values = values.unwrap_or_default();
    let pack = load_pack(state, &pack_id)?;
    let connection = match connection_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        Some(connection_id) => Some(state.manager.get(connection_id)?.config),
        None => None,
    };
    let template_id = template_id
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    let layout_id = layout_id
        .as_deref()
        .filter(|value| !value.trim().is_empty());

    if let Some(template_id) = template_id {
        if pack.find_template(template_id).is_none() {
            return Err(CoreError::not_found(format!("模板不存在：{template_id}")));
        }
    }
    if let Some(layout_id) = layout_id {
        if pack.find_layout(layout_id).is_none() {
            return Err(CoreError::not_found(format!("布局不存在：{layout_id}")));
        }
    }

    let mut effective_vars = connection.as_ref().map(|config| config.vars.clone());
    if template_id.is_some() {
        if let (Some(connection_id), Some(config)) = (
            connection_id
                .as_deref()
                .filter(|value| !value.trim().is_empty()),
            connection.as_ref(),
        ) {
            if nw_core::vars::ConnectionRole::from_protocol(&config.protocol)
                == Some(nw_core::vars::ConnectionRole::Server)
            {
                let peer_vars = state
                    .manager
                    .template_peer_vars(connection_id, peer_id.as_deref())?;
                effective_vars
                    .get_or_insert_with(BTreeMap::new)
                    .extend(peer_vars);
            }
        }
    }

    let variable_values = to_variable_values(vars);
    let zero_fill_missing = template_id.is_none() && layout_id.is_some();
    let options = BuildOptions {
        layout_id,
        template_id,
        values: Some(&values),
        variable_values: Some(&variable_values),
        conn_vars: effective_vars.as_ref(),
        connection_name: connection.as_ref().map(|config| config.name.as_str()),
        zero_fill_missing,
    };
    let mut runtime = VarRuntime::new();
    let built = layout::build_frame(&pack, &options, None, &mut runtime)?;
    Ok(BuildFrameResult {
        data_hex: built.data_hex,
        size: built.size,
        parsed: built.parse,
        warnings: built.warnings,
    })
}

/// 解析方向；缺省为接收方向。
fn parse_direction(direction: Option<String>) -> Result<Direction, CoreError> {
    let Some(raw) = direction else {
        return Ok(Direction::Rx);
    };
    match raw.trim().to_ascii_uppercase().as_str() {
        "" | "RX" => Ok(Direction::Rx),
        "TX" => Ok(Direction::Tx),
        "SYSTEM" => Ok(Direction::System),
        other => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("不支持的方向：{other}"),
        )),
    }
}

/// 解码 HEX；非法时返回 `INVALID_HEX`。
fn decode_hex(text: &str) -> Result<Vec<u8>, CoreError> {
    framing::decode_hex(text).map_err(|reason| {
        CoreError::with_detail(
            ErrorCode::InvalidHex,
            "报文 HEX 非法",
            serde_json::json!({ "reason": reason }),
        )
    })
}

/// 把 JSON 变量输入转换为按名称索引的表。
fn to_variable_values(vars: Option<Map<String, Value>>) -> BTreeMap<String, Value> {
    vars.unwrap_or_default().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nw_core::message::{ParseStatus, ParsedFrame};

    #[test]
    fn direction_defaults_to_rx_and_accepts_all_values() {
        assert_eq!(parse_direction(None).expect("默认方向"), Direction::Rx);
        assert_eq!(
            parse_direction(Some("tx".to_string())).expect("TX"),
            Direction::Tx
        );
        assert_eq!(
            parse_direction(Some("SYSTEM".to_string())).expect("SYSTEM"),
            Direction::System
        );
        assert_eq!(
            parse_direction(Some("sideways".to_string()))
                .expect_err("未知方向")
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn decode_hex_maps_errors_to_invalid_hex() {
        assert_eq!(decode_hex("4a 4b").expect("合法 HEX"), vec![0x4a, 0x4b]);
        assert_eq!(
            decode_hex("zz").expect_err("非法 HEX").code,
            ErrorCode::InvalidHex
        );
    }

    #[test]
    fn layout_only_build_zero_fills_missing_hex_and_template_stays_strict() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-tauri-build-frame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        let state = AppState::new(&root).expect("创建共享状态");
        let pack: nw_core::pack::ProtocolPack = serde_json::from_value(serde_json::json!({
            "schemaVersion": "1.0",
            "kind": "net-worker-protocol-pack",
            "id": "test",
            "name": "Test",
            "version": "1.0.0",
            "protocol": "CUSTOM",
            "guide": "test.md",
            "layouts": [
                {
                    "id": "layout",
                    "name": "Layout",
                    "matcher": {},
                    "fields": [
                        { "name": "header", "nameZh": "头", "kind": "HEX", "offset": 0, "length": 2 },
                        { "name": "body", "nameZh": "体", "kind": "HEX", "offset": 2, "length": 2 }
                    ]
                }
            ],
            "templates": [
                { "id": "tpl", "name": "模板", "layoutId": "layout", "values": { "header": "aaff" } }
            ]
        }))
        .expect("协议包 JSON");
        nw_core::pack::PackStore::new(&root)
            .save(&pack, "# 测试说明", nw_core::pack::ConflictPolicy::Replace)
            .expect("保存协议包");

        let values = Map::from_iter([("header".to_string(), serde_json::json!("aaff"))]);
        let built = build_frame_inner(
            &state,
            Some("test".to_string()),
            Some("layout".to_string()),
            None,
            Some(values),
            None,
            None,
            None,
        )
        .expect("仅 layoutId 时补零组装");
        assert_eq!(built.data_hex, "aaff0000");
        assert_eq!(built.warnings.len(), 1);
        assert!(built.warnings[0].contains("body"));

        let error = build_frame_inner(
            &state,
            Some("test".to_string()),
            None,
            Some("tpl".to_string()),
            Some(Map::new()),
            None,
            None,
            None,
        )
        .expect_err("模板组装仍严格校验");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.message.contains("body"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn build_result_serializes_contract_fields() {
        let result = BuildFrameResult {
            data_hex: "aa".to_string(),
            size: 1,
            parsed: ParsedFrame {
                status: ParseStatus::Unmatched,
                size: 1,
                layout_id: None,
                layout_name: None,
                command_code: None,
                command_name: None,
                fields: Vec::new(),
                checksums: Vec::new(),
                trailing_bytes: 0,
                error: None,
            },
            warnings: vec!["提示".to_string()],
        };
        let value = serde_json::to_value(&result).expect("序列化组装结果");
        assert_eq!(value["dataHex"], "aa");
        assert_eq!(value["size"], 1);
        assert_eq!(value["parsed"]["status"], "UNMATCHED");
        assert_eq!(value["warnings"][0], "提示");
    }
}
