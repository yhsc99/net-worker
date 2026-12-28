//! 内嵌的内置算法种子。
//!
//! 六个内置算法都是普通 Lua 脚本，随 exe 编译进来（不放在 `release/` 的
//! 外部目录）。首次启动且 `data/algorithms/` 不存在或为空时写入；之后只在
//! 用户显式「恢复默认」时补齐缺失项，已存在的目录一律不覆盖。

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{CoreError, ErrorCode};

use super::hash;
use super::manage::ALGORITHMS_DIR;
use super::manifest::{self, Manifest, ScriptAlgorithm};

/// 一个内嵌种子：目录名、清单与入口脚本。
pub struct EmbeddedSeed {
    /// 算法 id，同时是目录名。
    pub id: &'static str,
    /// `manifest.json` 原文。
    pub manifest: &'static str,
    /// `main.lua` 原文。
    pub script: &'static str,
}

/// 内嵌种子清单，顺序固定。
pub const EMBEDDED_SEEDS: &[EmbeddedSeed] = &[
    EmbeddedSeed {
        id: "crc16_ccitt_false",
        manifest: include_str!("../../seeds/algorithms/crc16_ccitt_false/manifest.json"),
        script: include_str!("../../seeds/algorithms/crc16_ccitt_false/main.lua"),
    },
    EmbeddedSeed {
        id: "crc16_modbus",
        manifest: include_str!("../../seeds/algorithms/crc16_modbus/manifest.json"),
        script: include_str!("../../seeds/algorithms/crc16_modbus/main.lua"),
    },
    EmbeddedSeed {
        id: "crc32",
        manifest: include_str!("../../seeds/algorithms/crc32/manifest.json"),
        script: include_str!("../../seeds/algorithms/crc32/main.lua"),
    },
    EmbeddedSeed {
        id: "lrc",
        manifest: include_str!("../../seeds/algorithms/lrc/manifest.json"),
        script: include_str!("../../seeds/algorithms/lrc/main.lua"),
    },
    EmbeddedSeed {
        id: "sum8",
        manifest: include_str!("../../seeds/algorithms/sum8/manifest.json"),
        script: include_str!("../../seeds/algorithms/sum8/main.lua"),
    },
    EmbeddedSeed {
        id: "xor",
        manifest: include_str!("../../seeds/algorithms/xor/manifest.json"),
        script: include_str!("../../seeds/algorithms/xor/main.lua"),
    },
];

/// 种子算法目录。
fn seed_root(data_root: &Path) -> PathBuf {
    data_root.join(ALGORITHMS_DIR)
}

/// 首次启动播种：仅当算法目录不存在或为空时写入全部内嵌种子。
///
/// 返回本次写入的算法 id；目录里已有内容时返回空列表，不碰任何文件。
pub fn seed_if_empty(data_root: &Path) -> Result<Vec<String>, CoreError> {
    let root = seed_root(data_root);
    match std::fs::read_dir(&root) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Ok(Vec::new());
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取算法目录失败：{error}"),
            ))
        }
    }
    write_all(&root)
}

/// 恢复默认：只写入不存在的种子目录，已存在的目录不覆盖。
pub fn restore_missing(data_root: &Path) -> Result<Vec<String>, CoreError> {
    let root = seed_root(data_root);
    std::fs::create_dir_all(&root).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建算法目录失败：{error}"),
        )
    })?;
    let mut restored = Vec::new();
    for seed in EMBEDDED_SEEDS {
        if root.join(seed.id).exists() {
            continue;
        }
        write_seed(&root, seed)?;
        restored.push(seed.id.to_string());
    }
    Ok(restored)
}

/// 把全部种子写入空目录。
fn write_all(root: &Path) -> Result<Vec<String>, CoreError> {
    std::fs::create_dir_all(root).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建算法目录失败：{error}"),
        )
    })?;
    let mut written = Vec::with_capacity(EMBEDDED_SEEDS.len());
    for seed in EMBEDDED_SEEDS {
        write_seed(root, seed)?;
        written.push(seed.id.to_string());
    }
    Ok(written)
}

/// 写入单个种子；失败时清理半成品目录。
fn write_seed(root: &Path, seed: &EmbeddedSeed) -> Result<(), CoreError> {
    let directory = root.join(seed.id);
    let (manifest, manifest_text) = seed_manifest(seed)?;
    std::fs::create_dir(&directory).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建算法目录 {} 失败：{error}", seed.id),
        )
    })?;
    let result = write_seed_files(&directory, &manifest, &manifest_text, seed);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&directory);
    }
    result
}

/// 写入入口脚本与清单。
fn write_seed_files(
    directory: &Path,
    manifest: &Manifest,
    manifest_text: &str,
    seed: &EmbeddedSeed,
) -> Result<(), CoreError> {
    std::fs::write(directory.join(&manifest.entry), seed.script.as_bytes()).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("写入算法 {} 的脚本失败：{error}", seed.id),
        )
    })?;
    std::fs::write(directory.join("manifest.json"), manifest_text.as_bytes()).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("写入算法 {} 的清单失败：{error}", seed.id),
        )
    })
}

/// 解析内嵌清单并把指纹校正为入口脚本的实际值。
fn seed_manifest(seed: &EmbeddedSeed) -> Result<(Manifest, String), CoreError> {
    let mut document: Value = serde_json::from_str(seed.manifest).map_err(|error| {
        manifest::invalid(
            seed.id,
            format!("内嵌清单解析失败：{error}"),
        )
    })?;
    let sha256 = hash::hex_digest(seed.script.as_bytes());
    let Value::Object(fields) = &mut document else {
        return Err(manifest::invalid(seed.id, "内嵌清单顶层必须是对象"));
    };
    fields.insert(
        "scriptSha256".to_string(),
        Value::String(sha256.clone()),
    );
    let manifest: Manifest = serde_json::from_value(document.clone())
        .map_err(|error| manifest::invalid(seed.id, format!("内嵌清单字段无效：{error}")))?;
    manifest::validate_manifest(&manifest, seed.id)?;
    let text = serde_json::to_string_pretty(&document).map_err(|error| {
        CoreError::new(
            ErrorCode::Internal,
            format!("序列化内嵌清单失败：{error}"),
        )
    })?;
    Ok((manifest, text))
}

/// 把内嵌种子解析成脚本算法，不访问磁盘。
///
/// 供测试与播种共用，清单指纹始终与内嵌脚本一致。
pub fn embedded_algorithms() -> Result<Vec<ScriptAlgorithm>, CoreError> {
    let mut algorithms = Vec::with_capacity(EMBEDDED_SEEDS.len());
    for seed in EMBEDDED_SEEDS {
        let (manifest, _) = seed_manifest(seed)?;
        algorithms.push(ScriptAlgorithm {
            manifest,
            source: seed.script.to_string(),
            sha256: hash::hex_digest(seed.script.as_bytes()),
        });
    }
    Ok(algorithms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "nw-seed-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        root
    }

    #[test]
    fn embedded_seeds_are_consistent_and_valid() {
        let algorithms = embedded_algorithms().expect("内嵌种子应全部有效");
        assert_eq!(algorithms.len(), 6);
        let widths: Vec<(&str, usize)> = algorithms
            .iter()
            .map(|script| (script.manifest.id.as_str(), script.manifest.width))
            .collect();
        assert_eq!(
            widths,
            vec![
                ("crc16_ccitt_false", 2),
                ("crc16_modbus", 2),
                ("crc32", 4),
                ("lrc", 1),
                ("sum8", 1),
                ("xor", 1),
            ]
        );
        for script in &algorithms {
            assert_eq!(
                script.manifest.script_sha256,
                hash::hex_digest(script.source.as_bytes())
            );
        }
    }

    #[test]
    fn seeding_only_happens_when_directory_is_missing_or_empty() {
        let root = temp_root("once");
        let first = seed_if_empty(&root).expect("首次播种");
        assert_eq!(first.len(), 6);
        assert!(root.join(ALGORITHMS_DIR).join("sum8").is_dir());

        let marker = root.join(ALGORITHMS_DIR).join("sum8").join("main.lua");
        std::fs::write(&marker, "return function() end").expect("改脚本");
        let second = seed_if_empty(&root).expect("再次播种");
        assert!(second.is_empty(), "目录非空时不得重新播种");
        assert_eq!(
            std::fs::read_to_string(&marker).expect("读脚本"),
            "return function() end",
            "已有文件不得被覆盖"
        );
    }

    #[test]
    fn restore_only_adds_missing_algorithms() {
        let root = temp_root("restore");
        seed_if_empty(&root).expect("播种");
        let sum8 = root.join(ALGORITHMS_DIR).join("sum8");
        std::fs::remove_dir_all(&sum8).expect("删除一个算法");
        std::fs::create_dir_all(&sum8).expect("创建同名目录");
        std::fs::write(sum8.join("placeholder"), b"x").expect("写入占位文件");

        let restored = restore_missing(&root).expect("恢复默认");
        assert!(restored.is_empty(), "同名目录视为已存在，不覆盖");
        std::fs::remove_dir_all(&sum8).expect("删除占位目录");
        let restored = restore_missing(&root).expect("再次恢复");
        assert_eq!(restored, vec!["sum8".to_string()]);
        assert!(sum8.join("main.lua").is_file());
    }
}
