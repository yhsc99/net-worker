//! 原子 JSON 存储。
//!
//! 写入采用「同目录临时文件 + 原子替换 + 覆盖前备份」；读取遇到 IO 错误或
//! JSON 损坏时，把原文件移入 `quarantine/` 并返回 `STORAGE_FAILED`，不静默丢弃。
//!
//! 本模块提供同步 API；异步上下文调用时应使用 `tokio::task::spawn_blocking`。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::{CoreError, ErrorCode};

/// 备份子目录名。
pub const BACKUP_DIR: &str = "backups";
/// 损坏文件隔离子目录名。
pub const QUARANTINE_DIR: &str = "quarantine";
/// 临时文件序号，保证并发写入时文件名不冲突。
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 基于数据根目录的 JSON 存储。
#[derive(Debug, Clone)]
pub struct JsonStore {
    root: PathBuf,
}

impl JsonStore {
    /// 以数据根目录创建存储句柄；目录在使用时按需创建。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 返回数据根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 返回指定文件在数据根目录下的完整路径。
    pub fn path(&self, file_name: &str) -> PathBuf {
        self.root.join(file_name)
    }

    /// 读取并反序列化 JSON 文件。
    ///
    /// 文件不存在返回 `Ok(None)`；文件损坏时移入 `quarantine/` 并返回 `STORAGE_FAILED`。
    pub fn load<T: DeserializeOwned>(&self, file_name: &str) -> Result<Option<T>, CoreError> {
        let path = self.path(file_name);
        if !path.exists() {
            return Ok(None);
        }

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                let quarantine = self.quarantine(file_name).ok();
                return Err(storage_error(
                    file_name,
                    &format!("读取文件失败：{error}"),
                    quarantine,
                ));
            }
        };

        match serde_json::from_slice::<T>(&bytes) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let quarantine = self.quarantine(file_name).ok();
                Err(storage_error(
                    file_name,
                    &format!("JSON 解析失败：{error}"),
                    quarantine,
                ))
            }
        }
    }

    /// 原子写入 JSON 文件。
    ///
    /// 覆盖已有文件前先备份到 `backups/`；任一步失败都会清理临时文件，
    /// 原文件保持不变。
    pub fn save<T: Serialize>(&self, file_name: &str, value: &T) -> Result<(), CoreError> {
        fs::create_dir_all(&self.root).map_err(|error| {
            storage_error(file_name, &format!("创建数据目录失败：{error}"), None)
        })?;

        let bytes = serde_json::to_vec_pretty(value).map_err(|error| {
            storage_error(file_name, &format!("JSON 序列化失败：{error}"), None)
        })?;

        let target = self.path(file_name);
        let temp = self.temp_path(file_name);
        if let Err(error) = write_temp(&temp, &bytes) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }

        if target.is_file() {
            if let Err(error) = self.backup(file_name) {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
        }

        if let Err(error) = fs::rename(&temp, &target) {
            let _ = fs::remove_file(&temp);
            return Err(storage_error(
                file_name,
                &format!("原子替换失败：{error}"),
                None,
            ));
        }
        Ok(())
    }

    /// 把损坏或不可读的文件移入隔离目录，尽量保留原文件名。
    fn quarantine(&self, file_name: &str) -> Result<PathBuf, CoreError> {
        let directory = self.root.join(QUARANTINE_DIR);
        fs::create_dir_all(&directory).map_err(|error| {
            storage_error(file_name, &format!("创建隔离目录失败：{error}"), None)
        })?;

        let source = self.path(file_name);
        let mut destination = directory.join(file_name);
        if destination.exists() {
            destination = unique_destination(&directory, file_name);
        }
        fs::rename(&source, &destination).map_err(|error| {
            storage_error(file_name, &format!("隔离损坏文件失败：{error}"), None)
        })?;
        Ok(destination)
    }

    /// 把当前文件复制到备份目录。
    fn backup(&self, file_name: &str) -> Result<(), CoreError> {
        let directory = self.root.join(BACKUP_DIR);
        fs::create_dir_all(&directory).map_err(|error| {
            storage_error(file_name, &format!("创建备份目录失败：{error}"), None)
        })?;
        let source = self.path(file_name);
        let destination = directory.join(format!("{file_name}.bak"));
        fs::copy(&source, &destination)
            .map_err(|error| storage_error(file_name, &format!("备份文件失败：{error}"), None))?;
        Ok(())
    }

    /// 为本次写入生成同目录临时文件路径。
    fn temp_path(&self, file_name: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.root.join(format!(
            ".{file_name}.{}.{sequence}.tmp",
            std::process::id()
        ))
    }
}

/// 把字节写入临时文件并刷盘。
fn write_temp(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let mut file = fs::File::create(path).map_err(|error| {
        storage_error(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("unknown"),
            &format!("创建临时文件失败：{error}"),
            None,
        )
    })?;
    file.write_all(bytes).map_err(|error| {
        storage_error(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("unknown"),
            &format!("写入临时文件失败：{error}"),
            None,
        )
    })?;
    file.sync_all().map_err(|error| {
        storage_error(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("unknown"),
            &format!("刷新临时文件失败：{error}"),
            None,
        )
    })
}

/// 为重复的隔离文件生成带序号的文件名。
fn unique_destination(directory: &Path, file_name: &str) -> PathBuf {
    let base = Path::new(file_name);
    let stem = base
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(file_name);
    let extension = base.extension().and_then(|value| value.to_str());

    for index in 1..=u32::MAX {
        let candidate = match extension {
            Some(extension) => directory.join(format!("{stem}.{index}.{extension}")),
            None => directory.join(format!("{stem}.{index}")),
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    directory.join(file_name)
}

/// 构造存储错误，附带文件名与隔离位置。
fn storage_error(file_name: &str, message: &str, quarantine: Option<PathBuf>) -> CoreError {
    let detail = serde_json::json!({
        "file": file_name,
        "quarantine": quarantine.map(|path| path.display().to_string()),
    });
    CoreError::with_detail(ErrorCode::StorageFailed, message.to_string(), detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 创建仓库 target 下的独立临时目录，避免写入系统盘。
    fn temp_root(label: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!(
                "nw-core-storage-{label}-{}-{sequence}",
                std::process::id()
            ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建测试目录");
        root
    }

    #[test]
    fn save_then_load_round_trips() {
        let root = temp_root("roundtrip");
        let store = JsonStore::new(&root);
        let value = serde_json::json!({ "messageBufferSize": 64, "theme": "light" });

        store.save("settings.json", &value).expect("保存 JSON");
        let loaded: Option<serde_json::Value> = store.load("settings.json").expect("读取 JSON");

        assert_eq!(loaded, Some(value));
        let leftovers: Vec<_> = fs::read_dir(&root)
            .expect("读取目录")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不应残留临时文件");
    }

    #[test]
    fn overwrite_keeps_previous_version_as_backup() {
        let root = temp_root("backup");
        let store = JsonStore::new(&root);

        store
            .save("settings.json", &serde_json::json!({ "version": 1 }))
            .expect("首次保存");
        store
            .save("settings.json", &serde_json::json!({ "version": 2 }))
            .expect("再次保存");

        let backup = root.join(BACKUP_DIR).join("settings.json.bak");
        let backup_value: serde_json::Value =
            serde_json::from_slice(&fs::read(&backup).expect("读取备份")).expect("解析备份");
        assert_eq!(backup_value, serde_json::json!({ "version": 1 }));

        let current: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path("settings.json")).expect("读取当前文件"))
                .expect("解析当前文件");
        assert_eq!(current, serde_json::json!({ "version": 2 }));
    }

    #[test]
    fn corrupt_json_is_quarantined_and_reports_storage_failed() {
        let root = temp_root("corrupt");
        let store = JsonStore::new(&root);
        fs::write(store.path("settings.json"), b"{ not-json").expect("写入损坏文件");

        let error = store
            .load::<serde_json::Value>("settings.json")
            .expect_err("损坏 JSON 应失败");

        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(!store.path("settings.json").exists());
        let quarantined = root.join(QUARANTINE_DIR).join("settings.json");
        assert_eq!(fs::read(&quarantined).expect("读取隔离文件"), b"{ not-json");
    }

    #[test]
    fn failed_atomic_replace_keeps_original_and_cleans_temp() {
        let root = temp_root("failure");
        let store = JsonStore::new(&root);

        store
            .save("settings.json", &serde_json::json!({ "version": 1 }))
            .expect("首次保存");
        let original = fs::read(store.path("settings.json")).expect("读取原文件");

        // 用同名目录让原子替换失败。
        fs::remove_file(store.path("settings.json")).expect("删除原文件");
        fs::create_dir_all(store.path("settings.json")).expect("创建同名目录");

        let error = store
            .save("settings.json", &serde_json::json!({ "version": 2 }))
            .expect_err("替换应失败");
        assert_eq!(error.code, ErrorCode::StorageFailed);

        let leftovers: Vec<_> = fs::read_dir(&root)
            .expect("读取目录")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "失败后不应残留临时文件");
        assert!(store.path("settings.json").is_dir(), "原目标保持不变");

        // 恢复普通文件后仍能正常读取旧内容。
        fs::remove_dir(store.path("settings.json")).expect("删除同名目录");
        fs::write(store.path("settings.json"), &original).expect("恢复原文件");
        let loaded: Option<serde_json::Value> = store.load("settings.json").expect("读取原文件");
        assert_eq!(loaded, Some(serde_json::json!({ "version": 1 })));
    }
}
