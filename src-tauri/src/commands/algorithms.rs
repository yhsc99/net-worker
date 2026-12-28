//! 算法管理命令。
//!
//! 对应 DESIGN 第 10 节的 `list_algorithms`、`create_algorithm`、
//! `remove_algorithm`、`reload_algorithms` 与 `test_algorithm`。创建、删除与
//! 重载属于写操作，只在界面提供。

use std::path::{Path, PathBuf};

use nw_core::algo::{self, AlgorithmInfo, LoadReport, RestoreReport, TestReport};
use nw_core::error::{CoreError, ErrorCode};
use serde_json::{Map, Value};
use tauri::{AppHandle, State};

use crate::events::{data_action, data_category, data_source, emit_data_changed};
use crate::state::AppState;

use super::required;

/// 算法根目录所在的共享数据目录。
fn data_root(state: &AppState) -> PathBuf {
    state.store.root().to_path_buf()
}

/// 脚本算法目录：`<数据目录>/algorithms`。
fn algorithm_dir(root: &Path) -> PathBuf {
    root.join("algorithms")
}

/// 列出内置与脚本算法。
#[tauri::command]
pub fn list_algorithms(state: State<'_, AppState>) -> Result<Vec<AlgorithmInfo>, CoreError> {
    Ok(algo::list_algorithms(&data_root(state.inner())))
}

/// 按 id 与名称生成脚本算法模板。
#[tauri::command]
pub fn create_algorithm(
    state: State<'_, AppState>,
    app: AppHandle,
    id: Option<String>,
    name: Option<String>,
) -> Result<AlgorithmInfo, CoreError> {
    let id = required(id, "id")?;
    let info = algo::create_algorithm(&data_root(state.inner()), &id, name.as_deref())?;
    emit_data_changed(
        &app,
        data_category::ALGORITHMS,
        data_action::CREATED,
        data_source::UI,
        Some(id),
    );
    Ok(info)
}

/// 删除脚本算法目录。
#[tauri::command]
pub fn remove_algorithm(
    state: State<'_, AppState>,
    app: AppHandle,
    id: Option<String>,
) -> Result<(), CoreError> {
    let id = required(id, "id")?;
    algo::remove_algorithm(&data_root(state.inner()), &id)?;
    emit_data_changed(
        &app,
        data_category::ALGORITHMS,
        data_action::DELETED,
        data_source::UI,
        Some(id),
    );
    Ok(())
}

/// 重新扫描 `data/algorithms/`；脚本指纹变化时自动写回清单。
#[tauri::command]
pub fn reload_algorithms(
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<LoadReport, CoreError> {
    let report = algo::reload_from(&data_root(state.inner()))?;
    emit_data_changed(
        &app,
        data_category::ALGORITHMS,
        data_action::RELOADED,
        data_source::UI,
        None,
    );
    Ok(report)
}

/// 恢复默认算法：只补回缺失的默认算法，已存在的算法不覆盖。
#[tauri::command]
pub fn restore_default_algorithms(
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<RestoreReport, CoreError> {
    let report = algo::restore_default_algorithms(&data_root(state.inner()))?;
    emit_data_changed(
        &app,
        data_category::ALGORITHMS,
        data_action::RESTORED,
        data_source::UI,
        None,
    );
    Ok(report)
}

/// 用系统文件管理器打开脚本算法目录；目录不存在时先创建。
///
/// 仅供界面调用，不进入 MCP 工具清单。
#[tauri::command]
pub fn open_algorithms_dir(state: State<'_, AppState>) -> Result<(), CoreError> {
    let dir = algorithm_dir(&data_root(state.inner()));
    std::fs::create_dir_all(&dir)
        .map_err(|error| CoreError::storage_failed(format!("创建算法目录失败：{error}")))?;
    open_directory(&dir)
}

/// 调用系统文件管理器打开目录。
#[cfg(windows)]
fn open_directory(dir: &Path) -> Result<(), CoreError> {
    use std::process::Command;

    Command::new("explorer")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|error| CoreError::new(ErrorCode::Internal, format!("打开算法目录失败：{error}")))
}

/// 调用系统文件管理器打开目录。
#[cfg(target_os = "macos")]
fn open_directory(dir: &Path) -> Result<(), CoreError> {
    use std::process::Command;

    Command::new("open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|error| CoreError::new(ErrorCode::Internal, format!("打开算法目录失败：{error}")))
}

/// 调用系统文件管理器打开目录。
#[cfg(all(unix, not(target_os = "macos")))]
fn open_directory(dir: &Path) -> Result<(), CoreError> {
    use std::process::Command;

    Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|error| CoreError::new(ErrorCode::Internal, format!("打开算法目录失败：{error}")))
}

/// 用 HEX 输入与参数值跑一次脚本算法。
#[tauri::command]
pub fn test_algorithm(
    algorithm_id: Option<String>,
    data_hex: Option<String>,
    params: Option<Map<String, Value>>,
) -> Result<TestReport, CoreError> {
    let algorithm_id = required(algorithm_id, "algorithmId")?;
    let data_hex = required(data_hex, "dataHex")?;
    algo::test_algorithm(&algorithm_id, &data_hex, params.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn algorithm_directory_lives_under_data_root() {
        let root = PathBuf::from("data");
        assert_eq!(algorithm_dir(&root), root.join("algorithms"));
    }

    #[test]
    fn missing_required_arguments_are_rejected() {
        assert_eq!(
            required::<String>(None, "id").expect_err("缺少 id").code,
            nw_core::error::ErrorCode::InvalidArgument
        );
        assert_eq!(
            required::<String>(None, "algorithmId")
                .expect_err("缺少 algorithmId")
                .code,
            nw_core::error::ErrorCode::InvalidArgument
        );
    }
}
