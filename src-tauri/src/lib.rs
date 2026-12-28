//! net-worker 的 Tauri 应用外壳。
//!
//! 负责数据目录、日志、单实例、WebView2 检测与窗口创建；
//! 业务能力由 `nw-core` 提供。

mod app_paths;
mod commands;
mod events;
mod logging;
mod mcp;
mod single_instance;
mod state;

use std::path::Path;
use std::process::ExitCode;

use nw_core::algo::LoadReport;
use nw_core::error::CoreError;
use nw_core::pack::{PackStore, PackSummary};
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

/// MCP 端口默认值。
pub const MCP_DEFAULT_PORT: u16 = 17890;
/// 覆盖 MCP 端口的环境变量名。
pub const MCP_PORT_ENV: &str = "NW_MCP_PORT";
/// 主窗口标题。
pub const WINDOW_TITLE: &str = "net-worker";
/// 主窗口标签。
pub const MAIN_WINDOW_LABEL: &str = "main";

/// 主窗口初始宽高。
const WINDOW_WIDTH: f64 = 1280.0;
const WINDOW_HEIGHT: f64 = 800.0;
/// 主窗口最小宽高。
const WINDOW_MIN_WIDTH: f64 = 960.0;
const WINDOW_MIN_HEIGHT: f64 = 640.0;

/// 启动时注入前端的引导信息。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    /// 数据目录绝对路径。
    data_dir: String,
    /// 数据目录来源标识。
    data_dir_source: &'static str,
    /// MCP 监听端口。
    mcp_port: u16,
    /// 应用版本号。
    app_version: String,
}

/// 启动时的数据目录准备结果。
///
/// 各步骤的错误分别保留，启动日志据此给出具体原因；任何一步失败都不阻止
/// 后续步骤，避免一个坏掉的算法目录连带挡住已有协议包。
#[derive(Debug, Default)]
pub struct DataPreparation {
    /// 本次首次播种写入的算法 id。
    pub seeded_algorithms: Vec<String>,
    /// 算法播种失败原因。
    pub seed_error: Option<CoreError>,
    /// 本次扫描加载的算法报告。
    pub algorithm_load: Option<LoadReport>,
    /// 算法扫描失败原因。
    pub algorithm_load_error: Option<CoreError>,
    /// 本次释放的内置示例协议包摘要；已存在时为空。
    pub released_pack: Option<PackSummary>,
    /// 内置示例协议包释放失败原因。
    pub pack_error: Option<CoreError>,
    /// 校验并加载成功的协议包摘要。
    pub packs: Vec<PackSummary>,
    /// 协议包校验 / 加载失败原因。
    pub packs_error: Option<CoreError>,
}

/// 按固定顺序准备数据目录。
///
/// 顺序为：播种算法 → 扫描加载算法 → 释放内置示例包 → 校验并加载协议包。
/// 内置示例包引用脚本算法，必须在算法注册后才能通过校验。
pub fn prepare_data(data_root: &Path) -> DataPreparation {
    let mut preparation = DataPreparation::default();

    match nw_core::algo::ensure_seed(data_root) {
        Ok(seeded) => preparation.seeded_algorithms = seeded,
        Err(error) => preparation.seed_error = Some(error),
    }

    match nw_core::algo::load_from(data_root) {
        Ok(report) => preparation.algorithm_load = Some(report),
        Err(error) => preparation.algorithm_load_error = Some(error),
    }

    let store = PackStore::new(data_root);
    match nw_core::pack::ensure_builtin(&store) {
        Ok(pack) => preparation.released_pack = pack,
        Err(error) => preparation.pack_error = Some(error),
    }

    match store.list() {
        Ok(packs) => preparation.packs = packs,
        Err(error) => preparation.packs_error = Some(error),
    }

    preparation
}

/// 解析命令行入口。
///
/// `--mcp-stdio` 走无窗口的 stdio 桥接；否则启动 GUI。
pub fn run_cli() -> ExitCode {
    if nw_mcp::bridge::is_stdio_bridge_arg(std::env::args().skip(1)) {
        return mcp::run_stdio_bridge();
    }
    run()
}

/// 启动 Tauri 应用并阻塞到退出。
///
/// 返回进程退出码：正常退出为成功码，初始化失败或运行期错误为失败码。
pub fn run() -> ExitCode {
    let (paths, source) = match app_paths::resolve() {
        Ok(value) => value,
        Err(error) => {
            eprintln!("net-worker 数据目录初始化失败：{error}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(error) = logging::init(&paths.logs) {
        eprintln!("net-worker 日志初始化失败：{error}");
    }
    tracing::info!(
        data_dir = %paths.root.display(),
        source = source.as_str(),
        log_file = %paths.log_file().display(),
        "数据目录就绪"
    );

    if !webview2::is_runtime_available() {
        let message = "未检测到 Microsoft Edge WebView2 运行时，程序无法启动。\n\
                       请安装 WebView2 运行时后重新启动 net-worker。";
        tracing::error!("{message}");
        eprintln!("{message}");
        webview2::show_error(message);
        return ExitCode::FAILURE;
    }

    let bootstrap = Bootstrap {
        data_dir: paths.root.display().to_string(),
        data_dir_source: source.as_str(),
        mcp_port: mcp_port(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    let data_root = paths.root.clone();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(single_instance::init())
        .invoke_handler(tauri::generate_handler![
            commands::algorithms::list_algorithms,
            commands::algorithms::create_algorithm,
            commands::algorithms::remove_algorithm,
            commands::algorithms::reload_algorithms,
            commands::algorithms::restore_default_algorithms,
            commands::algorithms::test_algorithm,
            commands::algorithms::open_algorithms_dir,
            commands::connection::list_connections,
            commands::connection::create_connection,
            commands::connection::update_connection,
            commands::connection::delete_connection,
            commands::connection::start_connection,
            commands::connection::stop_connection,
            commands::connection::list_peers,
            commands::connection::set_peer_vars,
            commands::connection::list_periodic_tasks,
            commands::connection::save_periodic_task,
            commands::connection::delete_periodic_task,
            commands::connection::set_periodic_task_enabled,
            commands::message::send_message,
            commands::message::list_messages,
            commands::message::get_message,
            commands::message::clear_messages,
            commands::pack::list_packs,
            commands::pack::get_pack,
            commands::pack::get_pack_guide,
            commands::pack::validate_pack,
            commands::pack::import_pack,
            commands::pack::export_pack,
            commands::pack::save_pack,
            commands::pack::delete_pack,
            commands::pack::pick_pack_file,
            commands::pack::export_pack_to_dir,
            commands::pack::list_templates,
            commands::parse::parse_frame,
            commands::parse::build_frame,
            commands::rule::list_rules,
            commands::rule::set_rule_enabled,
            commands::rule::test_rule,
            commands::state::get_state,
            commands::state::get_settings,
            commands::state::update_settings,
            commands::state::pick_data_dir,
        ])
        .setup(move |app| {
            let app_state = state::AppState::new(data_root.clone())?;
            // 事件推送任务在创建 ticker 时需要 Tokio 反应堆上下文；
            // setup 运行在主线程，这里显式进入 Tauri 异步运行时再创建任务。
            let runtime_handle = tauri::async_runtime::handle();
            let event_forwarder = {
                let _guard = runtime_handle.inner().enter();
                events::spawn_event_forwarder(app.handle().clone(), &app_state.events)
            };
            app_state.set_event_forwarder(event_forwarder);
            app.manage(app_state);

            let preparation = prepare_data(&data_root);
            if !preparation.seeded_algorithms.is_empty() {
                tracing::info!(
                    count = preparation.seeded_algorithms.len(),
                    "默认算法种子已写入数据目录"
                );
            }
            if let Some(error) = &preparation.seed_error {
                tracing::warn!(%error, "默认算法种子写入失败");
            }
            if let Some(report) = &preparation.algorithm_load {
                for skipped in &report.skipped {
                    tracing::warn!(
                        algorithm_id = %skipped.id,
                        reason = %skipped.reason,
                        "脚本算法已跳过"
                    );
                }
                tracing::info!(
                    loaded = report.loaded.len(),
                    skipped = report.skipped.len(),
                    "脚本算法加载完成"
                );
            }
            if let Some(error) = &preparation.algorithm_load_error {
                tracing::warn!(%error, "脚本算法目录加载失败");
            }
            if let Some(error) = &preparation.pack_error {
                tracing::warn!(
                    pack_id = nw_core::pack::DEMO_PACK_ID,
                    %error,
                    "释放内置示例协议包失败：示例包依赖的校验算法不可用或包内容无效"
                );
            }
            if let Some(error) = &preparation.packs_error {
                tracing::warn!(%error, "校验并加载协议包失败");
            } else {
                tracing::info!(count = preparation.packs.len(), "协议包校验完成");
            }

            match mcp::spawn(app.handle()) {
                Ok(Some(server)) => {
                    app.manage(server);
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::error!(%error, "MCP HTTP 启动失败");
                    if let Some(state) = app.try_state::<state::AppState>() {
                        let _ = state.events.publish(
                            nw_core::event::EventKind::Error,
                            None,
                            serde_json::json!({ "error": error }),
                        );
                    }
                }
            }

            let script = bootstrap_script(&bootstrap)?;
            let window = WebviewWindowBuilder::new(
                app,
                MAIN_WINDOW_LABEL,
                WebviewUrl::App("index.html".into()),
            )
            .title(WINDOW_TITLE)
            .inner_size(WINDOW_WIDTH, WINDOW_HEIGHT)
            .min_inner_size(WINDOW_MIN_WIDTH, WINDOW_MIN_HEIGHT)
            // Windows WebView2 默认由 Tauri 接管拖放，关闭后页面内 HTML5 拖动才能工作。
            .disable_drag_drop_handler()
            .maximized(true)
            .initialization_script(&script)
            .build()?;

            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    if let Some(state) = handle.try_state::<state::AppState>() {
                        state.stop_event_forwarder();
                    }
                }
            });
            Ok(())
        });

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "应用初始化失败");
            eprintln!("net-worker 初始化失败：{error}");
            return ExitCode::FAILURE;
        }
    };

    app.run(|handle, event| {
        if matches!(event, RunEvent::Exit) {
            if let Some(server) = handle.try_state::<nw_mcp::http::McpHttpServer>() {
                server.stop();
            }
            if let Some(state) = handle.try_state::<state::AppState>() {
                state.stop_event_forwarder();
            }
        }
    });

    ExitCode::SUCCESS
}

/// 读取 MCP 端口；缺失或非法时使用默认值。
fn mcp_port() -> u16 {
    std::env::var(MCP_PORT_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port > 0)
        .unwrap_or(MCP_DEFAULT_PORT)
}

/// 生成注入前端的引导脚本。
fn bootstrap_script(bootstrap: &Bootstrap) -> Result<String, serde_json::Error> {
    let payload = serde_json::to_string(bootstrap)?;
    Ok(format!("window.__NW_BOOTSTRAP__ = {payload};"))
}

#[cfg(windows)]
mod webview2 {
    //! WebView2 运行时检测与原生错误提示。
    //!
    //! 只使用系统自带的 advapi32 / user32，不引入额外部件。

    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    /// `HKEY_CURRENT_USER` 句柄值。
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    /// `HKEY_LOCAL_MACHINE` 句柄值。
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as isize;
    /// 只接受 REG_SZ 类型。
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    /// 以 64 位视图读取，避免 WoW64 重定向。
    const RRF_SUBKEY_WOW6464KEY: u32 = 0x0001_0000;
    /// 注册表读取成功码。
    const ERROR_SUCCESS: i32 = 0;
    /// WebView2 运行时的 EdgeUpdate 客户端 GUID。
    const WEBVIEW2_CLIENT_GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    /// 版本号所在的注册表值名。
    const VERSION_VALUE: &str = "pv";
    /// 版本号缓冲区长度（UTF-16）。
    const VERSION_BUFFER_LEN: usize = 64;
    /// MessageBox 样式：仅确定按钮。
    const MB_OK: u32 = 0x0000_0000;
    /// MessageBox 样式：错误图标。
    const MB_ICONERROR: u32 = 0x0000_0010;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            value_type: *mut u32,
            data: *mut u8,
            data_size: *mut u32,
        ) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, msg_type: u32) -> i32;
    }

    /// 判断 WebView2 运行时是否已安装。
    pub fn is_runtime_available() -> bool {
        let machine_subkey = format!(
            "SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{WEBVIEW2_CLIENT_GUID}"
        );
        let user_subkey =
            format!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{WEBVIEW2_CLIENT_GUID}");

        read_runtime_version(HKEY_LOCAL_MACHINE, &machine_subkey).is_some()
            || read_runtime_version(HKEY_LOCAL_MACHINE, &user_subkey).is_some()
            || read_runtime_version(HKEY_CURRENT_USER, &user_subkey).is_some()
    }

    /// 弹出原生错误提示框。
    pub fn show_error(message: &str) {
        let text = wide(message);
        let caption = wide("net-worker");
        // 系统 API 调用：窗口句柄为空表示以当前进程的活动窗口为父窗口。
        unsafe {
            MessageBoxW(0, text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }

    /// 读取指定注册表项下的 WebView2 版本号。
    fn read_runtime_version(hkey: isize, subkey: &str) -> Option<String> {
        let subkey = wide(subkey);
        let value = wide(VERSION_VALUE);
        let mut buffer = [0u16; VERSION_BUFFER_LEN];
        let mut size = (buffer.len() * std::mem::size_of::<u16>()) as u32;

        // 系统 API 调用：缓冲区长度与类型由常量保证，返回值只用版本字符串。
        let status = unsafe {
            RegGetValueW(
                hkey,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }

        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        let version = String::from_utf16_lossy(&buffer[..length]);
        if version.trim().is_empty() {
            None
        } else {
            Some(version)
        }
    }

    /// 转换为以 NUL 结尾的宽字符序列。
    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
}

#[cfg(not(windows))]
mod webview2 {
    //! 非 Windows 平台不检测 WebView2。

    /// 非 Windows 平台视为可用。
    pub fn is_runtime_available() -> bool {
        true
    }

    /// 非 Windows 平台无原生提示框。
    pub fn show_error(_message: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_script_is_valid_assignment() {
        let bootstrap = Bootstrap {
            data_dir: r"D:\net-worker\data".to_string(),
            data_dir_source: "executable-dir",
            mcp_port: MCP_DEFAULT_PORT,
            app_version: "0.1.0".to_string(),
        };

        let script = bootstrap_script(&bootstrap).expect("生成引导脚本");

        assert!(script.starts_with("window.__NW_BOOTSTRAP__ = "));
        assert!(script.ends_with(';'));
        assert!(script.contains(r#""dataDir":"D:\\net-worker\\data""#));
        assert!(script.contains(r#""mcpPort":17890"#));
    }
}
