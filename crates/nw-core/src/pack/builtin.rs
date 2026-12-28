//! 内置虚构示例协议包。
//!
//! 示例内容来自仓库根目录的 `packs/demo-fictional.nwpkg.json` 与
//! `packs/demo-fictional.md`，编译期嵌入二进制。首次启动时成对释放到
//! `data/packs/`；目标文件已存在时不覆盖用户修改。

use crate::error::{CoreError, ErrorCode};
use crate::pack::model::ProtocolPack;
use crate::pack::store::{ConflictPolicy, PackStore, PackSummary};
use crate::pack::validate::{validate_bytes, validate_guide_text};

/// 内置示例协议包 ID。
pub const DEMO_PACK_ID: &str = "demo-fictional";

/// 内置示例协议包 JSON 文本。
pub const DEMO_PACK_JSON: &str = include_str!("../../../../packs/demo-fictional.nwpkg.json");

/// 内置示例协议包使用说明正文。
pub fn demo_pack_guide() -> &'static str {
    include_str!("../../../../packs/demo-fictional.md")
}

/// 解析并校验内置示例协议包及其配套说明。
///
/// 示例包必须始终通过 `validate`；失败返回 `PACK_INVALID`，用于尽早发现
/// 仓库内示例文件被改坏。
pub fn demo_pack() -> Result<ProtocolPack, CoreError> {
    let pack = validate_bytes(DEMO_PACK_JSON.as_bytes()).map_err(|error| {
        CoreError::with_detail(
            error.code,
            format!("内置示例协议包 {DEMO_PACK_ID} 校验失败：{}", error.message),
            serde_json::json!({ "packId": DEMO_PACK_ID, "reason": error.message }),
        )
    })?;
    validate_guide_text(demo_pack_guide()).map_err(|error| {
        CoreError::with_detail(
            error.code,
            format!("内置示例协议包 {DEMO_PACK_ID} 说明校验失败：{}", error.message),
            serde_json::json!({ "packId": DEMO_PACK_ID, "reason": error.message }),
        )
    })?;
    if pack.id != DEMO_PACK_ID {
        return Err(CoreError::new(
            ErrorCode::PackInvalid,
            format!("内置示例协议包 ID 必须是 {DEMO_PACK_ID}，实际 {}", pack.id),
        ));
    }
    Ok(pack)
}

/// 首次启动或升级旧版内置包时，把内置示例协议包成对释放到协议包目录。
///
/// 返回 `Some(摘要)` 表示本次写入了文件；同 ID 文件已存在且包含非空说明时
/// 返回 `None`。仅当现有 JSON 与内置示例除旧版缺失 `guide` 字段外完全一致，
/// 才补回配套说明；用户修改过的包不会被覆盖。
pub fn ensure_builtin(store: &PackStore) -> Result<Option<PackSummary>, CoreError> {
    let json_exists = store.file_path(DEMO_PACK_ID).exists();
    if json_exists && store.load_guide(DEMO_PACK_ID).is_ok() {
        return Ok(None);
    }
    let pack = demo_pack()?;
    if json_exists && store.load(DEMO_PACK_ID)? != pack {
        return Ok(None);
    }
    let saved = store.save(&pack, demo_pack_guide(), ConflictPolicy::Replace)?;
    let has_guide = !store.load_guide(DEMO_PACK_ID)?.trim().is_empty();
    Ok(Some(PackSummary::from_pack(&saved, has_guide)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{build_frame, BuildOptions};
    use crate::message::ParseStatus;
    use crate::vars::VarRuntime;
    use std::path::PathBuf;

    /// 创建仓库 `target/test-tmp` 下的独立目录，避免写入系统盘。
    fn temp_root(label: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-core-builtin-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        root
    }

    #[test]
    fn builtin_demo_pack_is_valid_and_fictional() {
        let pack = demo_pack().expect("示例包应通过校验");
        assert_eq!(pack.id, DEMO_PACK_ID);
        assert_eq!(
            pack.metadata
                .get("fictional")
                .and_then(|value| value.as_bool()),
            Some(true)
        );
        assert!(pack.description.as_deref().expect("说明").contains("虚构"));
    }

    #[test]
    fn builtin_template_builds_and_parses() {
        let pack = demo_pack().expect("示例包应通过校验");
        let options = BuildOptions {
            template_id: Some("heartbeat.tx"),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("示例模板应可组装");

        assert_eq!(built.size, 10);
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert!(built.parse.checksums.iter().all(|item| item.passed));
    }

    #[test]
    fn ensure_builtin_does_not_overwrite_existing_pack() {
        let root = temp_root("release");
        let store = PackStore::new(&root);

        let first = ensure_builtin(&store)
            .expect("首次释放")
            .expect("首次应写入");
        assert_eq!(first.id, DEMO_PACK_ID);
        assert!(first.has_guide);
        assert!(store.file_path(DEMO_PACK_ID).is_file());
        assert!(store.guide_path(DEMO_PACK_ID).is_file());
        assert_eq!(
            std::fs::read_to_string(store.guide_path(DEMO_PACK_ID)).expect("读取示例说明"),
            demo_pack_guide()
        );
        assert!(!demo_pack_guide().trim().is_empty());

        let mut edited = store.load(DEMO_PACK_ID).expect("读取示例包");
        edited.name = "用户修改后的名称".to_string();
        store
            .save(&edited, "# 用户修改后的说明\n", ConflictPolicy::Replace)
            .expect("保存用户修改");

        let second = ensure_builtin(&store).expect("再次释放");
        assert!(second.is_none());
        assert_eq!(
            store.load(DEMO_PACK_ID).expect("读取用户修改").name,
            "用户修改后的名称"
        );
    }

    #[test]
    fn ensure_builtin_repairs_untouched_legacy_pack() {
        let root = temp_root("legacy");
        let store = PackStore::new(&root);
        std::fs::create_dir_all(store.packs_dir()).expect("创建协议包目录");
        let mut legacy = serde_json::from_str::<serde_json::Value>(DEMO_PACK_JSON)
            .expect("解析内置示例包");
        legacy
            .as_object_mut()
            .expect("协议包对象")
            .remove("guide");
        std::fs::write(
            store.file_path(DEMO_PACK_ID),
            serde_json::to_vec_pretty(&legacy).expect("序列化旧包"),
        )
        .expect("写入旧包");
        assert!(!store.guide_path(DEMO_PACK_ID).exists());

        let repaired = ensure_builtin(&store)
            .expect("修复旧版内置包")
            .expect("应补回配套文件");
        assert!(repaired.has_guide);
        assert_eq!(
            store.load(DEMO_PACK_ID).expect("读取修复后的包").guide,
            "demo-fictional.md"
        );
        assert_eq!(
            store
                .load_guide(DEMO_PACK_ID)
                .expect("读取修复后的说明"),
            demo_pack_guide()
        );
    }

    #[test]
    fn ensure_builtin_does_not_attach_guide_to_modified_legacy_pack() {
        let root = temp_root("modified-legacy");
        let store = PackStore::new(&root);
        std::fs::create_dir_all(store.packs_dir()).expect("创建协议包目录");
        let mut legacy = serde_json::from_str::<serde_json::Value>(DEMO_PACK_JSON)
            .expect("解析内置示例包");
        let object = legacy.as_object_mut().expect("协议包对象");
        object.remove("guide");
        object.insert(
            "name".to_string(),
            serde_json::json!("用户修改后的旧版示例包"),
        );
        std::fs::write(
            store.file_path(DEMO_PACK_ID),
            serde_json::to_vec_pretty(&legacy).expect("序列化旧包"),
        )
        .expect("写入旧包");

        assert!(ensure_builtin(&store)
            .expect("检查旧版包")
            .is_none());
        assert!(!store.guide_path(DEMO_PACK_ID).exists());
        let loaded = store.load(DEMO_PACK_ID).expect("读取用户修改后的旧包");
        assert_eq!(loaded.name, "用户修改后的旧版示例包");
        assert_eq!(loaded.guide, "demo-fictional.md");
    }
}
