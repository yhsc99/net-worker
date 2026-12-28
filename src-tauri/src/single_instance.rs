//! 单实例控制：重复启动时聚焦已有主窗口，不再创建第二个进程。

use tauri::{AppHandle, Manager, Runtime};

/// 主窗口标签。
const MAIN_WINDOW_LABEL: &str = "main";

/// 创建单实例插件，回调中聚焦已有主窗口。
pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        focus_main_window(app);
    })
}

/// 恢复、显示并聚焦主窗口。
fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        tracing::warn!("收到二次启动通知，但未找到主窗口");
        return;
    };

    if let Err(error) = window.unminimize() {
        tracing::warn!(%error, "恢复主窗口失败");
    }
    if let Err(error) = window.show() {
        tracing::warn!(%error, "显示主窗口失败");
    }
    if let Err(error) = window.set_focus() {
        tracing::warn!(%error, "聚焦主窗口失败");
    }
}
