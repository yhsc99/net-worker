//! 协议包命令。
//!
//! 对应 DESIGN 第 10 节的 `list_packs`、`get_pack`、`get_pack_guide`、
//! `validate_pack`、`import_pack`、`export_pack`、`save_pack`、`delete_pack`、
//! `pick_pack_file`、`export_pack_to_dir` 与 `list_templates`。
//! 协议包模型、校验与存储全部复用 `nw-core`。

use std::path::PathBuf;

use nw_core::error::{CoreError, ErrorCode};
use nw_core::pack::{
    guide_file_name, validate_with_guide, ConflictPolicy, PackSummary, ProtocolPack, TemplateInfo,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::events::{data_action, data_category, data_source, emit_data_changed};
use crate::state::AppState;

use super::{load_pack, pack_store, required};

/// 界面文件选择器选中的协议包及其同目录说明。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedPackFile {
    /// 解析后的协议包。
    pub pack: ProtocolPack,
    /// 同目录说明正文；说明文件缺失时为 `None`。
    pub guide: Option<String>,
    /// 所选协议包文件路径。
    pub path: String,
}

/// 协议包校验结果。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackValidation {
    /// 是否通过校验。
    pub valid: bool,
    /// 校验错误列表；通过时为空。
    pub errors: Vec<CoreError>,
    /// 不影响通过的提示；例如模板引用了连接变量。
    pub warnings: Vec<String>,
}

/// 列举全部协议包摘要。
#[tauri::command]
pub fn list_packs(state: State<'_, AppState>) -> Result<Vec<PackSummary>, CoreError> {
    pack_store(state.inner()).list()
}

/// 读取完整协议包。
#[tauri::command]
pub fn get_pack(
    state: State<'_, AppState>,
    pack_id: Option<String>,
) -> Result<ProtocolPack, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    load_pack(state.inner(), &pack_id)
}

/// 读取协议包独立使用说明原文；缺失返回 `PACK_INVALID`。
#[tauri::command]
pub fn get_pack_guide(
    state: State<'_, AppState>,
    pack_id: Option<String>,
) -> Result<String, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    pack_store(state.inner()).load_guide(&pack_id)
}

/// 校验协议包及使用说明但不落盘。
#[tauri::command]
pub fn validate_pack(
    _state: State<'_, AppState>,
    pack: Option<ProtocolPack>,
    guide: Option<String>,
) -> Result<PackValidation, CoreError> {
    let pack = required(pack, "pack")?;
    let guide = required(guide, "guide")?;
    Ok(match validate_with_guide(&pack, &guide) {
        Ok(()) => PackValidation {
            valid: true,
            errors: Vec::new(),
            warnings: nw_core::pack::warnings(&pack)
                .into_iter()
                .chain(nw_core::pack::guide_warnings(&guide))
                .collect(),
        },
        Err(error) => PackValidation {
            valid: false,
            errors: vec![error],
            warnings: Vec::new(),
        },
    })
}

/// 按冲突策略导入协议包与使用说明，并返回实际落盘摘要。
#[tauri::command]
pub fn import_pack(
    state: State<'_, AppState>,
    app: AppHandle,
    pack: Option<ProtocolPack>,
    guide: Option<String>,
    strategy: Option<String>,
) -> Result<PackSummary, CoreError> {
    let pack = required(pack, "pack")?;
    let guide = required(guide, "guide")?;
    let strategy = required(strategy, "strategy")?;
    let policy = parse_conflict_policy(&strategy)?;
    let saved = pack_store(state.inner()).save(&pack, &guide, policy)?;
    emit_data_changed(
        &app,
        data_category::PACKS,
        data_action::IMPORTED,
        data_source::UI,
        Some(saved.id.clone()),
    );
    Ok(PackSummary::from_pack(&saved, true))
}

/// 导出规范化协议包。
#[tauri::command]
pub fn export_pack(
    state: State<'_, AppState>,
    pack_id: Option<String>,
) -> Result<ProtocolPack, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    load_pack(state.inner(), &pack_id)
}

/// 覆盖保存协议包与使用说明并返回摘要。
#[tauri::command]
pub fn save_pack(
    state: State<'_, AppState>,
    app: AppHandle,
    pack: Option<ProtocolPack>,
    guide: Option<String>,
) -> Result<PackSummary, CoreError> {
    let pack = required(pack, "pack")?;
    let guide = required(guide, "guide")?;
    let saved = pack_store(state.inner()).save(&pack, &guide, ConflictPolicy::Replace)?;
    emit_data_changed(
        &app,
        data_category::PACKS,
        data_action::UPDATED,
        data_source::UI,
        Some(saved.id.clone()),
    );
    Ok(PackSummary::from_pack(&saved, true))
}

/// 用系统文件选择器选择 `.nwpkg.json`，并读取同目录 `<id>.md`；取消返回 `None`。
///
/// 仅界面使用，不进入 MCP 工具清单。说明文件缺失时 `guide` 为 `None`。
#[tauri::command]
pub async fn pick_pack_file(app: AppHandle) -> Result<Option<PickedPackFile>, CoreError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW_LABEL) {
        builder = builder.set_parent(&window);
    }
    builder = builder.add_filter("协议包", &["nwpkg.json"]);
    builder.pick_file(move |file| {
        let _ = sender.send(file);
    });
    let picked = receiver
        .await
        .map_err(|_| CoreError::new(ErrorCode::Internal, "文件选择器未返回结果"))?;
    let Some(file) = picked else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|error| {
        CoreError::new(ErrorCode::Internal, format!("无法读取所选文件：{error}"))
    })?;
    let picked = tokio::task::spawn_blocking(move || read_picked_pack(path))
        .await
        .map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("读取协议包文件任务失败：{error}"))
        })??;
    Ok(Some(picked))
}

/// 读取所选协议包 JSON 与同目录说明；说明缺失返回 `guide: None`。
fn read_picked_pack(path: PathBuf) -> Result<PickedPackFile, CoreError> {
    let path_text = path.display().to_string();
    let bytes = std::fs::read(&path).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("读取协议包文件失败（{path_text}）：{error}"),
        )
    })?;
    let mut pack: ProtocolPack = serde_json::from_slice(&bytes).map_err(|error| {
        CoreError::new(
            ErrorCode::PackInvalid,
            format!("协议包 JSON 解析失败（{path_text}）：{error}"),
        )
    })?;
    if pack.guide.trim().is_empty() && nw_core::pack::store::is_safe_pack_id(&pack.id) {
        pack.guide = guide_file_name(&pack.id);
    }
    let guide_path = path.with_file_name(&pack.guide);
    let guide = match std::fs::read_to_string(&guide_path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包说明文件失败：{error}"),
            ));
        }
    };
    Ok(PickedPackFile {
        pack,
        guide,
        path: path_text,
    })
}

/// 用系统目录选择器选择目标目录，写出规范化的 `<id>.nwpkg.json` 与 `<id>.md`；
/// 取消返回 `None`，成功返回目标目录路径。
#[tauri::command]
pub async fn export_pack_to_dir(
    state: State<'_, AppState>,
    app: AppHandle,
    pack_id: Option<String>,
) -> Result<Option<String>, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    let (pack, guide_text) = {
        let store = pack_store(state.inner());
        let pack = store.load(&pack_id)?;
        let guide_text = store.load_guide(&pack_id)?;
        (pack, guide_text)
    };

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
    let Some(folder) = picked else {
        return Ok(None);
    };
    let directory = folder.into_path().map_err(|error| {
        CoreError::new(ErrorCode::Internal, format!("无法读取所选目录：{error}"))
    })?;
    let directory_text = directory.display().to_string();
    let json = serde_json::to_string_pretty(&pack).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("序列化协议包失败：{error}"),
        )
    })?;
    let returned = directory_text.clone();
    tokio::task::spawn_blocking(move || -> Result<(), CoreError> {
        let json_path = directory.join(format!("{}.nwpkg.json", pack.id));
        let guide_path = directory.join(guide_file_name(&pack.id));
        std::fs::write(&json_path, json.as_bytes()).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("写入协议包文件失败（{}）：{error}", json_path.display()),
            )
        })?;
        std::fs::write(&guide_path, guide_text.as_bytes()).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("写入协议包说明文件失败（{}）：{error}", guide_path.display()),
            )
        })?;
        Ok(())
    })
    .await
    .map_err(|error| {
        CoreError::new(ErrorCode::Internal, format!("导出协议包任务失败：{error}"))
    })??;
    Ok(Some(returned))
}

/// 删除协议包。
#[tauri::command]
pub fn delete_pack(
    state: State<'_, AppState>,
    app: AppHandle,
    pack_id: Option<String>,
) -> Result<(), CoreError> {
    let pack_id = required(pack_id, "packId")?;
    pack_store(state.inner()).delete(&pack_id)?;
    emit_data_changed(
        &app,
        data_category::PACKS,
        data_action::DELETED,
        data_source::UI,
        Some(pack_id),
    );
    Ok(())
}

/// 列举协议包内的发送模板。
#[tauri::command]
pub fn list_templates(
    state: State<'_, AppState>,
    pack_id: Option<String>,
) -> Result<Vec<TemplateInfo>, CoreError> {
    let pack_id = required(pack_id, "packId")?;
    let pack = load_pack(state.inner(), &pack_id)?;
    Ok(nw_core::pack::template_infos(&pack))
}

/// 解析导入冲突策略；大小写不敏感。
fn parse_conflict_policy(raw: &str) -> Result<ConflictPolicy, CoreError> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "COPY" => Ok(ConflictPolicy::Copy),
        "REPLACE" => Ok(ConflictPolicy::Replace),
        "MERGE" => Ok(ConflictPolicy::Merge),
        other => Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("不支持的冲突策略：{other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nw_core::pack::PackStore;

    #[test]
    fn conflict_policy_accepts_three_strategies_case_insensitively() {
        assert_eq!(
            parse_conflict_policy("copy").expect("COPY"),
            ConflictPolicy::Copy
        );
        assert_eq!(
            parse_conflict_policy("Replace").expect("REPLACE"),
            ConflictPolicy::Replace
        );
        assert_eq!(
            parse_conflict_policy("MERGE").expect("MERGE"),
            ConflictPolicy::Merge
        );
    }

    #[test]
    fn conflict_policy_rejects_unknown_value() {
        let error = parse_conflict_policy("append").expect_err("未知策略");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn validation_report_serializes_camel_case() {
        let report = PackValidation {
            valid: false,
            errors: vec![CoreError::new(ErrorCode::PackInvalid, "坏包")],
            warnings: Vec::new(),
        };
        let value = serde_json::to_value(&report).expect("序列化校验结果");
        assert_eq!(value["valid"], false);
        assert_eq!(value["errors"][0]["code"], "PACK_INVALID");
    }

    /// 保证仓库类型可从仓库内测试目录构造（不写系统盘缓存）。
    #[test]
    fn pack_store_uses_data_root() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join("nw-tauri-pack-store-test");
        let store = PackStore::new(&root);
        assert_eq!(store.root(), root.as_path());
    }

    #[test]
    fn template_infos_include_requires_rx_flag() {
        let pack: ProtocolPack = serde_json::from_value(serde_json::json!({
            "schemaVersion": "1.0",
            "kind": "net-worker-protocol-pack",
            "id": "demo",
            "name": "Demo",
            "version": "1.0.0",
            "protocol": "CUSTOM",
            "guide": "demo.md",
            "templates": [
                { "id": "tx", "name": "发送", "layoutId": "main", "values": { "value": "01" } },
                { "id": "reply", "name": "回复", "layoutId": "main", "values": { "value": "${rx.u8}" } }
            ]
        }))
        .expect("协议包");
        let infos = nw_core::pack::template_infos(&pack);
        assert_eq!(infos.len(), 2);
        assert!(!infos[0].requires_rx);
        assert!(infos[1].requires_rx);
        let value = serde_json::to_value(&infos).expect("序列化模板信息");
        assert_eq!(value[0]["requiresRx"], false);
        assert_eq!(value[1]["requiresRx"], true);
    }

    #[test]
    fn picked_pack_reads_companion_guide_or_returns_none() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-tauri-picked-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        let pack = ProtocolPack::empty("alpha", "Alpha");
        let path = root.join("alpha.nwpkg.json");
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&pack).expect("序列化协议包"),
        )
        .expect("写入协议包");

        let picked = read_picked_pack(path.clone()).expect("读取协议包");
        assert_eq!(picked.pack.id, "alpha");
        assert!(picked.guide.is_none(), "缺少说明文件时 guide 应为 null");
        assert_eq!(picked.path, path.display().to_string());

        std::fs::write(root.join("alpha.md"), "# 说明正文").expect("写入说明");
        let picked = read_picked_pack(path).expect("带说明读取协议包");
        assert_eq!(picked.guide.as_deref(), Some("# 说明正文"));

        let mut legacy = serde_json::to_value(&pack).expect("序列化旧包");
        legacy
            .as_object_mut()
            .expect("协议包对象")
            .remove("guide");
        let legacy_path = root.join("alpha.nwpkg.json");
        std::fs::write(
            &legacy_path,
            serde_json::to_vec_pretty(&legacy).expect("序列化旧包"),
        )
        .expect("写入旧包");
        let picked = read_picked_pack(legacy_path).expect("读取旧包");
        assert_eq!(picked.pack.guide, "alpha.md");
        assert_eq!(picked.guide.as_deref(), Some("# 说明正文"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
