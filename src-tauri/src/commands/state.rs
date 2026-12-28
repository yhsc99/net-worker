//! 状态与设置命令。
//!
//! 对应 DESIGN 第 10 节的 `get_state`、`get_settings` 与 `update_settings`。
//! `get_state` 的协议包摘要来自 `data/packs/`，能力声明由传输注册表生成。

use nw_core::connection::ConnectionView;
use nw_core::error::{CoreError, ErrorCode};
use nw_core::pack::PackSummary;
use nw_core::settings::Settings;
use nw_core::transport::{self, ProtocolSpec};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::events::{data_action, data_category, data_source, emit_data_changed};
use crate::state::AppState;

use super::required;

/// 内置分帧类型清单；与 `nw_core::framing` 注册表一致。
const FRAMINGS: &[&str] = &["RAW", "LENGTH_PREFIX", "LINE"];

/// 应用整体状态快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSnapshot {
    /// 全部连接视图。
    pub connections: Vec<ConnectionView>,
    /// 协议包摘要；来自数据目录下的协议包文件。
    pub packs: Vec<PackSummary>,
    /// 当前设置。
    pub settings: Settings,
    /// 事件总线最新游标。
    pub event_cursor: u64,
    /// 能力声明。
    pub capabilities: Capabilities,
}

/// 能力声明。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// 已注册协议。
    pub protocols: Vec<ProtocolCapability>,
    /// 可用分帧类型。
    pub framings: Vec<&'static str>,
    /// MCP 端点信息。
    pub mcp: McpCapability,
}

/// 协议能力视图。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCapability {
    /// 注册表键。
    pub id: &'static str,
    /// 显示名称。
    pub display_name: &'static str,
    /// 是否支持监听。
    pub supports_listen: bool,
    /// 是否支持多个 peer。
    pub supports_multi_peer: bool,
    /// 是否支持按地址定向发送。
    pub supports_address_target: bool,
    /// 是否支持主题。
    pub supports_topic: bool,
    /// 参数 JSON Schema 文本。
    pub param_schema: &'static str,
}

impl From<&ProtocolSpec> for ProtocolCapability {
    fn from(spec: &ProtocolSpec) -> Self {
        Self {
            id: spec.id,
            display_name: spec.display_name,
            supports_listen: spec.supports_listen,
            supports_multi_peer: spec.supports_multi_peer,
            supports_address_target: spec.supports_address_target,
            supports_topic: spec.supports_topic,
            param_schema: spec.param_schema,
        }
    }
}

/// MCP 端点能力。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCapability {
    /// 是否启用。
    pub enabled: bool,
    /// 监听端口。
    pub port: u16,
    /// 本机回环端点。
    pub endpoint: String,
}

/// 返回连接、协议包、设置、事件游标与能力声明。
#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> Result<StateSnapshot, CoreError> {
    let settings = state.settings()?;
    Ok(StateSnapshot {
        connections: state.manager.list()?,
        packs: super::pack_store(state.inner()).list()?,
        event_cursor: state.events.latest_cursor()?,
        capabilities: capabilities(&settings),
        settings,
    })
}

/// 返回当前设置。
#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<Settings, CoreError> {
    state.settings()
}

/// 更新设置并返回新值。
#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    app: AppHandle,
    settings: Option<Settings>,
) -> Result<Settings, CoreError> {
    let settings = required(settings, "settings")?;
    let saved = state.update_settings(settings).await?;
    emit_data_changed(
        &app,
        data_category::SETTINGS,
        data_action::UPDATED,
        data_source::UI,
        None,
    );
    Ok(saved)
}

/// 用系统目录选择器选择数据目录；取消时返回 `None`。
///
/// 仅供界面调用，不进入 MCP 工具清单；选中结果由界面写入设置。
#[tauri::command]
pub async fn pick_data_dir(app: tauri::AppHandle) -> Result<Option<String>, CoreError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW_LABEL) {
        builder = builder.set_parent(&window);
    }
    builder.pick_folder(move |folder| {
        let _ = sender.send(folder);
    });
    let picked = receiver
        .await
        .map_err(|_| CoreError::new(ErrorCode::Internal, "目录选择器未返回结果"))?;
    match picked {
        None => Ok(None),
        Some(folder) => folder
            .into_path()
            .map(|path| Some(path.display().to_string()))
            .map_err(|error| {
                CoreError::new(ErrorCode::Internal, format!("无法读取所选目录：{error}"))
            }),
    }
}

/// 由注册表与设置生成能力声明。
fn capabilities(settings: &Settings) -> Capabilities {
    Capabilities {
        protocols: transport::specs()
            .into_iter()
            .map(ProtocolCapability::from)
            .collect(),
        framings: FRAMINGS.to_vec(),
        mcp: McpCapability {
            enabled: settings.mcp_enabled,
            port: settings.mcp_port,
            endpoint: format!("http://127.0.0.1:{}/mcp", settings.mcp_port),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_come_from_registry_and_settings() {
        let settings = Settings {
            mcp_port: 18_000,
            ..Settings::default()
        };
        let value = capabilities(&settings);

        assert!(value.protocols.iter().any(|spec| spec.id == "tcp_client"));
        assert!(value.protocols.iter().any(|spec| spec.id == "udp_server"));
        assert_eq!(value.framings, vec!["RAW", "LENGTH_PREFIX", "LINE"]);
        assert_eq!(value.mcp.port, 18_000);
        assert_eq!(value.mcp.endpoint, "http://127.0.0.1:18000/mcp");
    }

    #[test]
    fn snapshot_serializes_with_camel_case() {
        let settings = Settings::default();
        let snapshot = StateSnapshot {
            connections: Vec::new(),
            packs: vec![PackSummary {
                id: "demo-fictional".to_string(),
                name: "示例协议包（虚构）".to_string(),
                version: "1.0.0".to_string(),
                protocol: "DEMO".to_string(),
                description: None,
                layout_count: 1,
                template_count: 1,
                variable_count: 1,
                rule_count: 1,
                metadata: serde_json::Map::new(),
                has_guide: true,
            }],
            settings,
            event_cursor: 7,
            capabilities: capabilities(&Settings::default()),
        };
        let value = serde_json::to_value(&snapshot).expect("序列化状态");
        assert_eq!(value["eventCursor"], 7);
        assert_eq!(value["packs"][0]["id"], "demo-fictional");
        assert_eq!(value["packs"][0]["layoutCount"], 1);
        assert_eq!(
            value["capabilities"]["protocols"][0]["displayName"],
            "TCP 客户端"
        );
    }

    #[test]
    fn pack_summaries_come_from_pack_store() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-tauri-state-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        nw_core::algo::ensure_seed(&root).expect("写入默认算法种子");
        nw_core::algo::load_from(&root).expect("加载默认算法");

        let state = crate::state::AppState::new(&root).expect("创建状态");
        let pack = nw_core::pack::demo_pack().expect("读取内置示例包");
        nw_core::pack::PackStore::new(&root)
            .save(
                &pack,
                nw_core::pack::demo_pack_guide(),
                nw_core::pack::ConflictPolicy::Replace,
            )
            .expect("写入示例包");

        let packs = crate::commands::pack_store(&state)
            .list()
            .expect("列举协议包");
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].id, nw_core::pack::DEMO_PACK_ID);
        assert_eq!(
            packs[0]
                .metadata
                .get("fictional")
                .and_then(|value| value.as_bool()),
            Some(true)
        );
    }
}
