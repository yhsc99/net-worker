//! 应用共享状态。
//!
//! 持有数据目录、JSON 存储、事件总线、连接管理器与设置，供 Tauri 命令层读取。
//! 事件推送任务句柄也放在这里，窗口销毁或应用退出时用于退订。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

use nw_core::connection::ConnectionManager;
use nw_core::error::{CoreError, ErrorCode};
use nw_core::event::{EventBus, EventKind};
use nw_core::settings::Settings;
use nw_core::storage::JsonStore;
use nw_core::vars::VarRuntime;
use serde_json::json;
use tauri::async_runtime::JoinHandle;

/// 设置缓存及其最近一次读取错误。
///
/// 设置文件损坏时仍允许应用启动（连接管理器使用默认设置），但命令层继续
/// 返回 `STORAGE_FAILED`，避免把损坏状态静默当作正常默认值。
struct SettingsState {
    value: Settings,
    load_error: Option<CoreError>,
}

/// Tauri 应用共享状态。
pub struct AppState {
    /// 数据目录 JSON 存储。
    pub store: JsonStore,
    /// 事件总线。
    pub events: EventBus,
    /// 连接管理器。
    pub manager: ConnectionManager,
    settings: RwLock<SettingsState>,
    /// 手工模板发送的自增变量运行时，按连接持久保留在进程内。
    template_runtimes: Mutex<HashMap<String, VarRuntime>>,
    event_forwarder: Mutex<Option<JoinHandle<()>>>,
}

impl AppState {
    /// 按数据根目录创建共享状态。
    ///
    /// 设置损坏时记录错误并回退默认值；连接配置读取失败则直接返回错误。
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let store = JsonStore::new(root);
        let (settings, load_error) = match Settings::load(&store) {
            Ok(settings) => (settings, None),
            Err(error) => {
                tracing::warn!(%error, "读取设置失败，回退默认设置");
                (Settings::default(), Some(error))
            }
        };
        let events = EventBus::new(settings.event_buffer_size);
        let manager = ConnectionManager::new(store.clone(), events.clone(), &settings)?;

        Ok(Self {
            store,
            events,
            manager,
            settings: RwLock::new(SettingsState {
                value: settings,
                load_error,
            }),
            template_runtimes: Mutex::new(HashMap::new()),
            event_forwarder: Mutex::new(None),
        })
    }

    /// 在连接的手工模板变量运行时上执行组装；只有成功时才推进并保存运行时。
    pub fn with_template_runtime<T>(
        &self,
        connection_id: &str,
        build: impl FnOnce(&mut VarRuntime) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut guard = self.template_runtimes.lock().map_err(|_| {
            CoreError::new(ErrorCode::Internal, "模板变量运行时锁已中毒")
        })?;
        let mut runtime = guard.get(connection_id).cloned().unwrap_or_default();
        let result = build(&mut runtime);
        if result.is_ok() {
            guard.insert(connection_id.to_string(), runtime);
        }
        result
    }

    /// 返回当前设置；启动时读取失败且尚未成功更新时返回 `STORAGE_FAILED`。
    pub fn settings(&self) -> Result<Settings, CoreError> {
        let guard = self
            .settings
            .read()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "设置锁已中毒"))?;
        if let Some(error) = &guard.load_error {
            return Err(error.clone());
        }
        Ok(guard.value.clone())
    }

    /// 校验、持久化并更新设置，成功后发布 `SETTINGS_CHANGED` 事件。
    ///
    /// 缓冲容量类设置从下次启动生效；v1 不做运行期重建。
    pub async fn update_settings(&self, settings: Settings) -> Result<Settings, CoreError> {
        validate_settings(&settings)?;

        let snapshot = settings.clone();
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || snapshot.save(&store))
            .await
            .map_err(|error| {
                CoreError::new(ErrorCode::Internal, format!("保存设置任务失败：{error}"))
            })??;

        {
            let mut guard = self
                .settings
                .write()
                .map_err(|_| CoreError::new(ErrorCode::Internal, "设置锁已中毒"))?;
            guard.value = settings.clone();
            guard.load_error = None;
        }

        self.events.publish(
            EventKind::SettingsChanged,
            None,
            json!({ "settings": settings }),
        )?;
        Ok(settings)
    }

    /// 记录事件推送任务句柄，重复设置时先中止旧任务。
    pub fn set_event_forwarder(&self, handle: JoinHandle<()>) {
        if let Ok(mut guard) = self.event_forwarder.lock() {
            if let Some(previous) = guard.take() {
                previous.abort();
            }
            *guard = Some(handle);
        }
    }

    /// 中止事件推送任务，退订事件总线；可重复调用。
    pub fn stop_event_forwarder(&self) {
        if let Ok(mut guard) = self.event_forwarder.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

/// 校验设置取值；非法时返回 `INVALID_ARGUMENT`。
fn validate_settings(settings: &Settings) -> Result<(), CoreError> {
    if settings.message_buffer_size == 0 {
        return Err(CoreError::invalid_argument("messageBufferSize 必须大于 0"));
    }
    if settings.max_frame_bytes == 0 {
        return Err(CoreError::invalid_argument("maxFrameBytes 必须大于 0"));
    }
    if settings.event_buffer_size == 0 {
        return Err(CoreError::invalid_argument("eventBufferSize 必须大于 0"));
    }
    if settings.mcp_port == 0 {
        return Err(CoreError::invalid_argument("mcpPort 必须大于 0"));
    }
    if settings.theme.trim().is_empty() {
        return Err(CoreError::invalid_argument("theme 不能为空"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 创建仓库 `target/test-tmp` 下的独立目录，避免写入系统盘。
    fn temp_root(label: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-tauri-state-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        root
    }

    #[test]
    fn state_reads_default_settings() {
        let root = temp_root("defaults");
        let state = AppState::new(&root).expect("创建状态");
        let settings = state.settings().expect("读取设置");
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn corrupt_settings_surface_storage_failed_until_updated() {
        let root = temp_root("corrupt");
        std::fs::write(root.join("settings.json"), b"not json").expect("写入损坏设置");
        let state = AppState::new(&root).expect("创建状态");

        let error = state.settings().expect_err("损坏设置应失败");
        assert_eq!(error.code, ErrorCode::StorageFailed);

        let runtime = tokio::runtime::Runtime::new().expect("创建运行时");
        runtime
            .block_on(state.update_settings(Settings::default()))
            .expect("更新设置");
        assert_eq!(state.settings().expect("读取设置"), Settings::default());
    }

    #[test]
    fn update_settings_rejects_zero_values() {
        let root = temp_root("invalid");
        let state = AppState::new(&root).expect("创建状态");
        let runtime = tokio::runtime::Runtime::new().expect("创建运行时");

        let settings = Settings {
            mcp_port: 0,
            ..Settings::default()
        };
        let error = runtime
            .block_on(state.update_settings(settings))
            .expect_err("非法设置应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn template_runtime_persists_only_successful_builds() {
        let root = temp_root("template-runtime");
        let state = AppState::new(&root).expect("创建状态");
        let first = state
            .with_template_runtime("conn_1", |runtime| Ok(runtime.next_sequence()))
            .expect("首次组装");
        let second = state
            .with_template_runtime("conn_1", |runtime| Ok(runtime.next_sequence()))
            .expect("第二次组装");
        assert_eq!((first, second), (1, 2));

        let failed: Result<(), CoreError> = state.with_template_runtime("conn_1", |runtime| {
            runtime.next_sequence();
            Err(CoreError::invalid_argument("组装失败"))
        });
        assert!(failed.is_err());
        let third = state
            .with_template_runtime("conn_1", |runtime| Ok(runtime.next_sequence()))
            .expect("失败后再次组装");
        assert_eq!(third, 3, "失败的组装不应推进自增序列");
        let other = state
            .with_template_runtime("conn_2", |runtime| Ok(runtime.next_sequence()))
            .expect("另一连接独立计数");
        assert_eq!(other, 1);
    }

    #[test]
    fn settings_update_persists_and_publishes_event() {
        let root = temp_root("persist");
        let state = AppState::new(&root).expect("创建状态");
        let runtime = tokio::runtime::Runtime::new().expect("创建运行时");

        let settings = Settings {
            mcp_port: 18_000,
            ..Settings::default()
        };
        runtime
            .block_on(state.update_settings(settings.clone()))
            .expect("更新设置");

        let reloaded = Settings::load(&state.store).expect("读取设置");
        assert_eq!(reloaded, settings);
        let events = state.events.since(0).expect("读取事件");
        assert!(events
            .iter()
            .any(|event| event.kind == EventKind::SettingsChanged));
    }
}
