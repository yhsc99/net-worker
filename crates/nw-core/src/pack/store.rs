//! 协议包存储。
//!
//! 文件位于 `data/packs/<packId>.nwpkg.json`；写入采用同目录临时文件 +
//! 原子替换 + 覆盖前备份。导入前先校验，校验失败整包不落盘。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, ErrorCode};
use crate::pack::model::{guide_file_name, ProtocolPack};
use crate::pack::validate::{
    normalize_legacy_guide, validate_bytes, validate_with_guide, MAX_PACK_BYTES,
};

/// 协议包子目录。
pub const PACKS_DIR: &str = "packs";
/// 备份子目录。
pub const BACKUPS_DIR: &str = "backups";
/// 协议包文件后缀。
pub const PACK_SUFFIX: &str = ".nwpkg.json";
/// 临时文件序号。
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 导入冲突策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConflictPolicy {
    /// 新 ID 加 `-copy-n`。
    Copy,
    /// 同 ID 覆盖。
    Replace,
    /// 同 ID 合并模板与规则，冲突保留新导入项。
    Merge,
}

/// 协议包摘要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackSummary {
    /// 协议包 ID。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 协议名。
    pub protocol: String,
    /// 说明。
    pub description: Option<String>,
    /// 布局数量。
    pub layout_count: usize,
    /// 模板数量。
    pub template_count: usize,
    /// 变量数量。
    pub variable_count: usize,
    /// 规则数量。
    pub rule_count: usize,
    /// 元数据，供界面展示虚构标记等。
    pub metadata: serde_json::Map<String, serde_json::Value>,
    /// 是否存在非空的配套使用说明文件。
    pub has_guide: bool,
}

impl PackSummary {
    /// 从协议包生成摘要。
    pub fn from_pack(pack: &ProtocolPack, has_guide: bool) -> Self {
        Self {
            id: pack.id.clone(),
            name: pack.name.clone(),
            version: pack.version.clone(),
            protocol: pack.protocol.clone(),
            description: pack.description.clone(),
            layout_count: pack.layouts.len(),
            template_count: pack.templates.len(),
            variable_count: pack.variables.len(),
            rule_count: pack.rules.len(),
            metadata: pack.metadata.clone(),
            has_guide,
        }
    }
}

/// 协议包仓库。
#[derive(Debug, Clone)]
pub struct PackStore {
    root: PathBuf,
}

impl PackStore {
    /// 以数据根目录创建仓库。
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            root: data_dir.into(),
        }
    }

    /// 返回数据根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 返回协议包目录。
    pub fn packs_dir(&self) -> PathBuf {
        self.root.join(PACKS_DIR)
    }

    /// 返回指定 ID 的文件路径。
    pub fn file_path(&self, pack_id: &str) -> PathBuf {
        self.packs_dir().join(format!("{pack_id}{PACK_SUFFIX}"))
    }

    /// 返回指定 ID 的使用说明文件路径 `<packId>.md`。
    pub fn guide_path(&self, pack_id: &str) -> PathBuf {
        self.packs_dir().join(guide_file_name(pack_id))
    }

    /// 判断指定协议包的说明文件是否存在且 trim 后非空。
    fn guide_present(&self, pack_id: &str) -> bool {
        fs::read_to_string(self.guide_path(pack_id))
            .map(|text| !text.trim().is_empty())
            .unwrap_or(false)
    }

    /// 列举全部协议包摘要，按 ID 升序。
    pub fn list(&self) -> Result<Vec<PackSummary>, CoreError> {
        let directory = self.packs_dir();
        if !directory.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&directory).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包目录失败：{error}"),
            )
        })?;
        let mut packs = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                CoreError::new(
                    ErrorCode::StorageFailed,
                    format!("读取协议包目录项失败：{error}"),
                )
            })?;
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if !file_name.ends_with(PACK_SUFFIX) {
                continue;
            }
            let pack = self.load_file(&entry.path())?;
            let has_guide = self.guide_present(&pack.id);
            packs.push(PackSummary::from_pack(&pack, has_guide));
        }
        packs.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(packs)
    }

    /// 读取协议包；不存在返回 `PACK_NOT_FOUND`。
    pub fn load(&self, pack_id: &str) -> Result<ProtocolPack, CoreError> {
        ensure_safe_id(pack_id)?;
        let path = self.file_path(pack_id);
        if !path.exists() {
            return Err(CoreError::new(
                ErrorCode::PackNotFound,
                format!("协议包不存在：{pack_id}"),
            ));
        }
        self.load_file(&path)
    }

    /// 读取协议包使用说明全文；包不存在返回 `PACK_NOT_FOUND`，
    /// 说明缺失或为空返回 `PACK_INVALID`，整篇读取不截断。
    pub fn load_guide(&self, pack_id: &str) -> Result<String, CoreError> {
        ensure_safe_id(pack_id)?;
        if !self.file_path(pack_id).exists() {
            return Err(CoreError::new(
                ErrorCode::PackNotFound,
                format!("协议包不存在：{pack_id}"),
            ));
        }
        let path = self.guide_path(pack_id);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(CoreError::new(
                    ErrorCode::PackInvalid,
                    format!(
                        "协议包缺少配套说明文件：{}；请在协议包页补齐后保存，或重新导入同目录 JSON 与说明文件",
                        guide_file_name(pack_id)
                    ),
                ));
            }
            Err(error) => {
                return Err(CoreError::new(
                    ErrorCode::StorageFailed,
                    format!("读取协议包说明文件失败：{error}"),
                ));
            }
        };
        if text.trim().is_empty() {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!(
                    "协议包说明文件为空：{}；请填写后保存",
                    guide_file_name(pack_id)
                ),
            ));
        }
        Ok(text)
    }

    /// 导入 JSON 文本及配套使用说明正文。
    pub fn import_json(
        &self,
        json: &str,
        guide: &str,
        policy: ConflictPolicy,
    ) -> Result<ProtocolPack, CoreError> {
        let pack = validate_bytes(json.as_bytes())?;
        self.save(&pack, guide, policy)
    }

    /// 保存协议包及配套使用说明，并按冲突策略处理同 ID 文件。
    ///
    /// 返回实际落盘的协议包（`COPY` 时 ID 与 `guide` 字段同步变化）。
    pub fn save(
        &self,
        pack: &ProtocolPack,
        guide: &str,
        policy: ConflictPolicy,
    ) -> Result<ProtocolPack, CoreError> {
        validate_with_guide(pack, guide)?;
        ensure_safe_id(&pack.id)?;
        let target = self.file_path(&pack.id);
        let (final_pack, final_guide) = if target.exists() {
            match policy {
                ConflictPolicy::Replace => (pack.clone(), guide.to_string()),
                ConflictPolicy::Copy => {
                    let mut copied = pack.clone();
                    copied.id = self.next_copy_id(&pack.id);
                    copied.guide = guide_file_name(&copied.id);
                    ensure_safe_id(&copied.id)?;
                    let copy_guide = format!(
                        "> 本说明由协议包 {} 复制为 {}，正文中的旧 ID 请按新 ID 理解。\n\n{}",
                        pack.id, copied.id, guide
                    );
                    (copied, copy_guide)
                }
                ConflictPolicy::Merge => {
                    let existing = self.load(&pack.id)?;
                    (merge_packs(&existing, pack), guide.to_string())
                }
            }
        } else {
            (pack.clone(), guide.to_string())
        };
        validate_with_guide(&final_pack, &final_guide)?;
        self.write_pair(&final_pack, &final_guide)?;
        Ok(final_pack)
    }

    /// 删除协议包及其配套说明文件；说明文件缺失不报错。
    pub fn delete(&self, pack_id: &str) -> Result<(), CoreError> {
        ensure_safe_id(pack_id)?;
        let path = self.file_path(pack_id);
        if !path.exists() {
            return Err(CoreError::new(
                ErrorCode::PackNotFound,
                format!("协议包不存在：{pack_id}"),
            ));
        }
        fs::remove_file(&path).map_err(|error| {
            CoreError::new(ErrorCode::StorageFailed, format!("删除协议包失败：{error}"))
        })?;
        let guide_path = self.guide_path(pack_id);
        match fs::remove_file(&guide_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("删除协议包说明文件失败：{error}"),
            )),
        }
    }

    /// 导出规范化 JSON（两空格缩进，字段按模型顺序）。
    pub fn export(&self, pack_id: &str) -> Result<String, CoreError> {
        let pack = self.load(pack_id)?;
        serde_json::to_string_pretty(&pack).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("序列化协议包失败：{error}"),
            )
        })
    }

    /// 读取并校验单个文件。
    fn load_file(&self, path: &Path) -> Result<ProtocolPack, CoreError> {
        let metadata = fs::metadata(path).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包元数据失败：{error}"),
            )
        })?;
        if metadata.len() > MAX_PACK_BYTES as u64 {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!("协议包文件超过 5 MiB 上限（{} 字节）", metadata.len()),
            ));
        }
        let bytes = fs::read(path).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包文件失败：{error}"),
            )
        })?;
        let mut pack: ProtocolPack = serde_json::from_slice(&bytes).map_err(|error| {
            CoreError::with_detail(
                ErrorCode::StorageFailed,
                format!("协议包 JSON 损坏：{error}"),
                serde_json::json!({
                    "file": path.file_name().and_then(|name| name.to_str()).unwrap_or("unknown")
                }),
            )
        })?;
        // 旧包可能早于 guide 字段出现或值为空；读取时只做内存规范化，真正落盘仍由保存流程完成。
        normalize_legacy_guide(&mut pack);
        Ok(pack)
    }

    /// 原子成对写入协议包 JSON 与说明文件；覆盖前同时备份两份。
    fn write_pair(&self, pack: &ProtocolPack, guide: &str) -> Result<(), CoreError> {
        let directory = self.packs_dir();
        fs::create_dir_all(&directory).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("创建协议包目录失败：{error}"),
            )
        })?;
        let bytes = serde_json::to_vec_pretty(pack).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("序列化协议包失败：{error}"),
            )
        })?;
        let target_json = self.file_path(&pack.id);
        let target_md = self.guide_path(&pack.id);
        let temp_json = self.temp_path(&pack.id);
        let temp_md = self.temp_guide_path(&pack.id);
        if let Err(error) = write_temp(&temp_json, &bytes) {
            let _ = fs::remove_file(&temp_json);
            let _ = fs::remove_file(&temp_md);
            return Err(error);
        }
        if let Err(error) = write_temp(&temp_md, guide.as_bytes()) {
            let _ = fs::remove_file(&temp_json);
            let _ = fs::remove_file(&temp_md);
            return Err(error);
        }
        if target_json.is_file() || target_md.is_file() {
            if let Err(error) = self.backup_pair(&pack.id) {
                let _ = fs::remove_file(&temp_json);
                let _ = fs::remove_file(&temp_md);
                return Err(error);
            }
        }
        if let Err(error) = fs::rename(&temp_json, &target_json) {
            let _ = fs::remove_file(&temp_json);
            let _ = fs::remove_file(&temp_md);
            return Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("协议包原子替换失败：{error}"),
            ));
        }
        if let Err(error) = fs::rename(&temp_md, &target_md) {
            let _ = fs::remove_file(&temp_md);
            return Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("协议包说明文件原子替换失败：{error}"),
            ));
        }
        Ok(())
    }

    /// 覆盖前把协议包与说明文件备份到 `data/backups/`；不存在的文件跳过。
    fn backup_pair(&self, pack_id: &str) -> Result<(), CoreError> {
        let directory = self.root.join(BACKUPS_DIR);
        fs::create_dir_all(&directory).map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("创建备份目录失败：{error}"),
            )
        })?;
        let backup_one = |source: PathBuf, destination: PathBuf, label: &str| {
            if !source.is_file() {
                return Ok(());
            }
            fs::copy(&source, &destination).map_err(|error| {
                CoreError::new(
                    ErrorCode::StorageFailed,
                    format!("备份{label}失败：{error}"),
                )
            })?;
            Ok(())
        };
        backup_one(
            self.file_path(pack_id),
            directory.join(format!("{pack_id}{PACK_SUFFIX}.bak")),
            "协议包",
        )?;
        backup_one(
            self.guide_path(pack_id),
            directory.join(format!("{pack_id}.md.bak")),
            "协议包说明文件",
        )?;
        Ok(())
    }

    /// 为本次写入生成同目录临时文件路径。
    fn temp_path(&self, pack_id: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.packs_dir().join(format!(
            ".{pack_id}{PACK_SUFFIX}.{}.{sequence}.tmp",
            std::process::id()
        ))
    }

    /// 为本次说明文件写入生成同目录临时文件路径。
    fn temp_guide_path(&self, pack_id: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.packs_dir().join(format!(
            ".{pack_id}.md.{}.{sequence}.tmp",
            std::process::id()
        ))
    }

    /// 生成不冲突的 `-copy-n` ID。
    fn next_copy_id(&self, base: &str) -> String {
        for index in 1..=u32::MAX {
            let candidate = format!("{base}-copy-{index}");
            if !self.file_path(&candidate).exists() {
                return candidate;
            }
        }
        format!("{base}-copy-{}", u32::MAX)
    }
}

/// 合并两个同 ID 协议包：保留原包其他字段，模板与规则按 ID 合并，
/// 冲突时保留新导入项。
pub fn merge_packs(existing: &ProtocolPack, imported: &ProtocolPack) -> ProtocolPack {
    let mut merged = existing.clone();
    merged.guide = guide_file_name(&imported.id);
    merged.templates = merge_by_id(&existing.templates, &imported.templates, |item| {
        item.id.as_str()
    });
    merged.rules = merge_by_id(&existing.rules, &imported.rules, |item| item.id.as_str());
    merged
}

/// 按 ID 合并列表：冲突时新项覆盖旧项，旧项保持原顺序。
fn merge_by_id<T: Clone>(existing: &[T], imported: &[T], id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut merged = existing.to_vec();
    for item in imported {
        let item_id = id(item);
        if let Some(position) = merged.iter().position(|current| id(current) == item_id) {
            merged[position] = item.clone();
        } else {
            merged.push(item.clone());
        }
    }
    merged
}

/// 判断协议包 ID 是否可安全用作文件名。
pub fn is_safe_pack_id(pack_id: &str) -> bool {
    !pack_id.is_empty()
        && pack_id != "."
        && pack_id != ".."
        && pack_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

/// 校验 ID；非法返回 `INVALID_ARGUMENT`。
fn ensure_safe_id(pack_id: &str) -> Result<(), CoreError> {
    if is_safe_pack_id(pack_id) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(format!(
            "协议包 ID 非法：{pack_id}"
        )))
    }
}

/// 写入临时文件并刷盘。
fn write_temp(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let mut file = fs::File::create(path).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建协议包临时文件失败：{error}"),
        )
    })?;
    file.write_all(bytes).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("写入协议包临时文件失败：{error}"),
        )
    })?;
    file.sync_all().map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("刷新协议包临时文件失败：{error}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
    use crate::pack::model::ProtocolPack;
    use std::collections::BTreeMap;

    fn temp_root(label: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!(
                "nw-core-pack-{label}-{}-{sequence}",
                std::process::id()
            ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建测试目录");
        root
    }

    const GUIDE: &str = "# 文例\n\n正文内容";

    fn sample_pack(id: &str, template_ids: &[&str]) -> ProtocolPack {
        let mut pack = ProtocolPack::empty(id, format!("包 {id}"));
        pack.layouts.push(Layout {
            id: "main".to_string(),
            name: "主布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields: vec![FieldSpec {
                name: "value".to_string(),
                name_zh: "值".to_string(),
                kind: FieldKind::U8,
                offset: Some(0),
                length: Some(1),
                length_from: None,
                rest: None,
                enum_map: None,
                scale: None,
                scale_offset: None,
                unit: None,
                description: None,
                bitfields: None,
                count_from: None,
                fields: None,
                auto_length: None,
            }],
            checksums: None,
        });
        for template_id in template_ids {
            pack.templates.push(crate::pack::model::Template {
                id: (*template_id).to_string(),
                name: (*template_id).to_string(),
                layout_id: "main".to_string(),
                values: {
                    let mut values = serde_json::Map::new();
                    values.insert("value".to_string(), serde_json::json!(1));
                    values
                },
            });
        }
        pack
    }

    #[test]
    fn save_load_list_export_delete_round_trip() {
        let root = temp_root("roundtrip");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &["t1"]);

        let saved = store
            .save(&pack, GUIDE, ConflictPolicy::Replace)
            .expect("保存");
        assert_eq!(saved.id, "alpha");
        assert!(store.file_path("alpha").is_file());
        assert!(store.guide_path("alpha").is_file());
        assert_eq!(store.load_guide("alpha").expect("读取说明"), GUIDE);

        let loaded = store.load("alpha").expect("读取");
        assert_eq!(loaded.name, pack.name);
        assert_eq!(loaded.guide, "alpha.md");

        let summaries = store.list().expect("列举");
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, "alpha");
        assert_eq!(summaries[0].template_count, 1);
        assert!(summaries[0].has_guide);

        let exported = store.export("alpha").expect("导出");
        assert!(exported.contains("\"schemaVersion\": \"1.0\""));
        assert!(exported.contains("\"layoutId\": \"main\""));
        assert!(exported.contains("\"guide\": \"alpha.md\""));

        store.delete("alpha").expect("删除");
        assert!(!store.file_path("alpha").exists());
        assert!(!store.guide_path("alpha").exists());
        assert_eq!(
            store.load("alpha").expect_err("已删除").code,
            ErrorCode::PackNotFound
        );
        assert_eq!(
            store.load_guide("alpha").expect_err("已删除").code,
            ErrorCode::PackNotFound
        );
    }

    #[test]
    fn copy_policy_generates_new_id() {
        let root = temp_root("copy");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &[]);
        store
            .save(&pack, GUIDE, ConflictPolicy::Replace)
            .expect("首次");

        let copied = store
            .save(&pack, GUIDE, ConflictPolicy::Copy)
            .expect("复制");
        assert_eq!(copied.id, "alpha-copy-1");
        assert_eq!(copied.guide, "alpha-copy-1.md");
        assert!(store.file_path("alpha-copy-1").is_file());
        assert!(store.guide_path("alpha-copy-1").is_file());
        let copied_guide = store.load_guide("alpha-copy-1").expect("复制说明");
        let first_line = copied_guide.lines().next().expect("复制提示首行");
        assert!(first_line.contains("alpha"));
        assert!(first_line.contains("alpha-copy-1"));
        assert!(copied_guide.ends_with(GUIDE));
        assert!(copied_guide.contains(GUIDE));
        assert_eq!(store.load_guide("alpha").expect("原说明"), GUIDE);

        let copied_again = store
            .save(&pack, GUIDE, ConflictPolicy::Copy)
            .expect("再次复制");
        assert_eq!(copied_again.id, "alpha-copy-2");
        assert_eq!(copied_again.guide, "alpha-copy-2.md");
        let copied_again_guide = store.load_guide("alpha-copy-2").expect("再次复制说明");
        let again_first_line = copied_again_guide.lines().next().expect("再次复制提示首行");
        assert!(again_first_line.contains("alpha"));
        assert!(again_first_line.contains("alpha-copy-2"));
        assert!(copied_again_guide.ends_with(GUIDE));
    }

    #[test]
    fn merge_policy_merges_templates_and_rules() {
        let root = temp_root("merge");
        let store = PackStore::new(&root);
        let existing = sample_pack("alpha", &["t1", "t2"]);
        store
            .save(&existing, "旧说明", ConflictPolicy::Replace)
            .expect("首次");

        let mut imported = sample_pack("alpha", &["t2", "t3"]);
        imported.templates[0].name = "t2-new".to_string();
        imported.name = "新名称".to_string();
        let merged = store
            .save(&imported, "新导入说明", ConflictPolicy::Merge)
            .expect("合并");

        assert_eq!(merged.name, "包 alpha", "合并保留原包基础字段");
        assert_eq!(merged.guide, "alpha.md");
        assert_eq!(store.load_guide("alpha").expect("合并说明"), "新导入说明");
        let ids: Vec<_> = merged
            .templates
            .iter()
            .map(|template| template.id.as_str())
            .collect();
        assert_eq!(ids, vec!["t1", "t2", "t3"]);
        let t2 = merged
            .templates
            .iter()
            .find(|template| template.id == "t2")
            .expect("t2");
        assert_eq!(t2.name, "t2-new");
    }

    #[test]
    fn invalid_import_does_not_touch_existing_file() {
        let root = temp_root("invalid");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &[]);
        store
            .save(&pack, GUIDE, ConflictPolicy::Replace)
            .expect("首次");
        let before = fs::read(store.file_path("alpha")).expect("读取原文件");
        let before_guide = fs::read(store.guide_path("alpha")).expect("读取原说明");

        let mut broken = serde_json::to_value(&pack).expect("序列化");
        broken["templates"] = serde_json::json!([
            { "id": "bad", "name": "坏模板", "layoutId": "missing" }
        ]);
        let error = store
            .import_json(
                &serde_json::to_string(&broken).expect("JSON"),
                "新说明",
                ConflictPolicy::Replace,
            )
            .expect_err("非法包");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        let error = store
            .import_json(
                &serde_json::to_string(&pack).expect("JSON"),
                "   ",
                ConflictPolicy::Replace,
            )
            .expect_err("空说明");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        let after = fs::read(store.file_path("alpha")).expect("读取现文件");
        assert_eq!(before, after);
        let after_guide = fs::read(store.guide_path("alpha")).expect("读取现说明");
        assert_eq!(before_guide, after_guide);
    }

    #[test]
    fn failed_write_leaves_no_partial_file_or_temp() {
        let root = temp_root("failure");
        let store = PackStore::new(&root);
        fs::create_dir_all(store.packs_dir()).expect("创建目录");
        // 用同名目录迫使原子替换失败。
        fs::create_dir_all(store.file_path("alpha")).expect("创建同名目录");

        let error = store
            .save(&sample_pack("alpha", &[]), GUIDE, ConflictPolicy::Replace)
            .expect_err("写入应失败");
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(store.file_path("alpha").is_dir());

        let leftovers: Vec<_> = fs::read_dir(store.packs_dir())
            .expect("读取目录")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "失败后不应残留临时文件");
    }

    #[test]
    fn unsafe_ids_are_rejected() {
        let root = temp_root("unsafe");
        let store = PackStore::new(&root);
        let mut pack = sample_pack("alpha", &[]);
        pack.id = "../evil".to_string();
        pack.guide = "../evil.md".to_string();
        let error = store
            .save(&pack, GUIDE, ConflictPolicy::Replace)
            .expect_err("非法 ID");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        assert!(is_safe_pack_id("demo-fictional.2"));
        assert!(!is_safe_pack_id(""));
        assert!(!is_safe_pack_id("../x"));
    }

    #[test]
    fn save_overwrite_backs_up_both_files_and_tracks_has_guide() {
        let root = temp_root("backup");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &[]);
        store
            .save(&pack, "旧说明", ConflictPolicy::Replace)
            .expect("首次");
        store
            .save(&pack, "新说明", ConflictPolicy::Replace)
            .expect("覆盖");

        let backups = root.join(BACKUPS_DIR);
        assert_eq!(
            fs::read_to_string(backups.join("alpha.nwpkg.json.bak"))
                .expect("JSON 备份")
                .contains("\"alpha\""),
            true
        );
        assert_eq!(
            fs::read_to_string(backups.join("alpha.md.bak")).expect("说明备份"),
            "旧说明"
        );
        assert_eq!(store.load_guide("alpha").expect("读取新说明"), "新说明");
        assert!(store.list().expect("列表")[0].has_guide);

        fs::write(store.guide_path("alpha"), "  \n\t").expect("写入空说明");
        assert!(!store.list().expect("列表")[0].has_guide);
        assert_eq!(
            store.load_guide("alpha").expect_err("空说明").code,
            ErrorCode::PackInvalid
        );

        fs::remove_file(store.guide_path("alpha")).expect("删除说明文件");
        assert!(!store.list().expect("列表")[0].has_guide);
        assert_eq!(
            store.load_guide("alpha").expect_err("缺说明").code,
            ErrorCode::PackInvalid
        );
        store.delete("alpha").expect("说明已缺失时仍可删除");
        assert_eq!(
            store.delete("alpha").expect_err("再次删除").code,
            ErrorCode::PackNotFound
        );
    }

    #[test]
    fn import_json_writes_guide_and_rejects_empty_without_writing() {
        let root = temp_root("import-guide");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &["t1"]);
        let json = serde_json::to_string(&pack).expect("JSON");

        let error = store
            .import_json(&json, "  ", ConflictPolicy::Replace)
            .expect_err("空说明");
        assert_eq!(error.code, ErrorCode::PackInvalid);
        assert!(!store.file_path("alpha").exists());
        assert!(!store.guide_path("alpha").exists());

        let saved = store
            .import_json(&json, "# 导入说明", ConflictPolicy::Replace)
            .expect("导入成功");
        assert_eq!(saved.guide, "alpha.md");
        assert_eq!(store.load_guide("alpha").expect("读取说明"), "# 导入说明");
    }

    #[test]
    fn legacy_pack_without_guide_field_can_be_loaded_and_resaved() {
        let root = temp_root("legacy-guide");
        let store = PackStore::new(&root);
        std::fs::create_dir_all(store.packs_dir()).expect("创建协议包目录");
        let pack = sample_pack("legacy", &["t1"]);
        let mut value = serde_json::to_value(&pack).expect("序列化旧包");
        value
            .as_object_mut()
            .expect("协议包对象")
            .remove("guide");
        std::fs::write(
            store.file_path("legacy"),
            serde_json::to_vec_pretty(&value).expect("旧包 JSON"),
        )
        .expect("写入旧包");

        let loaded = store.load("legacy").expect("读取旧包");
        assert_eq!(loaded.guide, "legacy.md");
        assert!(
            !fs::read_to_string(store.file_path("legacy"))
                .expect("读取旧包文件")
                .contains("\"guide\""),
            "只读取不应改写用户文件"
        );

        let saved = store
            .save(&loaded, "# 补齐说明\n", ConflictPolicy::Replace)
            .expect("补齐说明后保存");
        assert_eq!(saved.guide, "legacy.md");
        assert!(fs::read_to_string(store.file_path("legacy"))
            .expect("读取重存文件")
            .contains("\"guide\": \"legacy.md\""));
        assert_eq!(
            store.load_guide("legacy").expect("读取补齐后的说明"),
            "# 补齐说明\n"
        );
    }

    #[test]
    fn long_guide_is_saved_and_loaded_without_truncation() {
        let root = temp_root("long-guide");
        let store = PackStore::new(&root);
        let pack = sample_pack("alpha", &[]);
        let long = format!("# 长说明\n{}", "内容".repeat(120_000));
        assert!(long.chars().count() > 200_000);
        store
            .save(&pack, &long, ConflictPolicy::Replace)
            .expect("保存长说明");
        assert_eq!(store.load_guide("alpha").expect("读取长说明"), long);
    }

    #[test]
    fn merge_by_id_keeps_unrelated_entries() {
        let existing = vec!["a".to_string(), "b".to_string()];
        let imported = vec!["b".to_string(), "c".to_string()];
        let merged = merge_by_id(&existing, &imported, |item| item.as_str());
        assert_eq!(merged, vec!["a", "b", "c"]);

        // 避免未使用导入告警。
        let _ = BTreeMap::<String, String>::new();
    }
}
