//! 应用设置模型与读写。
//!
//! 设置保存在数据根目录的 `settings.json`，字段名与 DESIGN 6.11 节一致。

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::storage::JsonStore;

/// 设置文件名。
pub const SETTINGS_FILE: &str = "settings.json";
/// 消息缓冲默认容量。
pub const DEFAULT_MESSAGE_BUFFER_SIZE: usize = 10_000;
/// 单条报文默认上限（1 MiB）。
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1_048_576;
/// 事件缓冲默认容量。
pub const DEFAULT_EVENT_BUFFER_SIZE: usize = 10_000;
/// MCP 默认端口。
pub const DEFAULT_MCP_PORT: u16 = 17_890;
/// v1 固定主题。
pub const DEFAULT_THEME: &str = "light";

/// 应用设置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// 每连接消息环形缓冲容量。
    pub message_buffer_size: usize,
    /// 单条报文上限（字节）。
    pub max_frame_bytes: usize,
    /// 事件环形缓冲容量。
    pub event_buffer_size: usize,
    /// 是否启用 MCP。
    pub mcp_enabled: bool,
    /// MCP 监听端口。
    pub mcp_port: u16,
    /// 数据目录覆盖值；为空表示使用默认目录。
    pub data_dir: Option<String>,
    /// 界面主题，v1 固定 `light`。
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            message_buffer_size: DEFAULT_MESSAGE_BUFFER_SIZE,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            event_buffer_size: DEFAULT_EVENT_BUFFER_SIZE,
            mcp_enabled: true,
            mcp_port: DEFAULT_MCP_PORT,
            data_dir: None,
            theme: DEFAULT_THEME.to_string(),
        }
    }
}

impl Settings {
    /// 从存储读取设置；文件不存在时返回默认值。
    pub fn load(store: &JsonStore) -> Result<Self, CoreError> {
        Ok(store.load::<Self>(SETTINGS_FILE)?.unwrap_or_default())
    }

    /// 把设置原子写入存储，并保留上一版本备份。
    pub fn save(&self, store: &JsonStore) -> Result<(), CoreError> {
        store.save(SETTINGS_FILE, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_store(label: &str) -> (JsonStore, PathBuf) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-core-settings-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建测试目录");
        (JsonStore::new(&root), root)
    }

    #[test]
    fn defaults_match_design() {
        let settings = Settings::default();
        assert_eq!(settings.message_buffer_size, 10_000);
        assert_eq!(settings.max_frame_bytes, 1_048_576);
        assert_eq!(settings.event_buffer_size, 10_000);
        assert!(settings.mcp_enabled);
        assert_eq!(settings.mcp_port, 17_890);
        assert_eq!(settings.data_dir, None);
        assert_eq!(settings.theme, "light");
    }

    #[test]
    fn missing_file_returns_defaults() {
        let (store, _root) = temp_store("missing");
        let settings = Settings::load(&store).expect("读取默认设置");
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn settings_round_trip_uses_camel_case_json() {
        let (store, _root) = temp_store("roundtrip");
        let settings = Settings {
            message_buffer_size: 42,
            data_dir: Some(r"D:\net-worker\data".to_string()),
            ..Settings::default()
        };

        settings.save(&store).expect("保存设置");
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path(SETTINGS_FILE)).expect("读取文件"))
                .expect("解析 JSON");
        assert_eq!(raw["messageBufferSize"], 42);
        assert_eq!(raw["maxFrameBytes"], 1_048_576);

        let loaded = Settings::load(&store).expect("重新读取设置");
        assert_eq!(loaded, settings);
    }

    #[test]
    fn corrupt_settings_returns_storage_failed_and_is_quarantined() {
        let (store, root) = temp_store("corrupt");
        fs::write(store.path(SETTINGS_FILE), b"not json").expect("写入损坏设置");

        let error = Settings::load(&store).expect_err("损坏设置应失败");
        assert_eq!(error.code, crate::error::ErrorCode::StorageFailed);
        assert!(root
            .join(crate::storage::QUARANTINE_DIR)
            .join(SETTINGS_FILE)
            .exists());
    }
}
