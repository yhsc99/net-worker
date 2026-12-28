//! 脚本算法清单。
//!
//! 每个脚本算法放在 `data/algorithms/<id>/` 下，`manifest.json` 声明入口、
//! 宽度、限额与参数；入口脚本用 `scriptSha256` 绑定。清单或脚本任一不合规
//! 都只跳过该算法，不影响其他算法与应用启动。

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{CoreError, ErrorCode};

use super::hash;

/// 清单自身格式版本。
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
/// 宿主提供的脚本 API 版本。
pub const MANIFEST_API_VERSION: u32 = 1;
/// 入口脚本大小上限（512 KiB）。
pub const MAX_SCRIPT_BYTES: usize = 512 * 1024;
/// 单次调用超时上限（毫秒）。
pub const MAX_TIMEOUT_MS: u64 = 5_000;
/// 内存上限下限（64 KiB）。
pub const MIN_MEMORY_LIMIT_BYTES: usize = 64 * 1024;
/// 内存上限上限（256 MiB）。
pub const MAX_MEMORY_LIMIT_BYTES: usize = 256 * 1024 * 1024;
/// 输出长度上限（1 MiB）。
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
/// 参数个数上限。
pub const MAX_PARAMS: usize = 32;
/// 算法 id 最大长度。
pub const MAX_ID_LEN: usize = 64;
/// 允许的 Lua 标准库。
pub const ALLOWED_LIBS: &[&str] = &["string", "table", "math", "utf8"];

/// 参数类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamType {
    /// 64 位整数。
    Integer,
    /// 文本。
    String,
    /// 字节串（协议包变量中按 HEX 书写）。
    Bytes,
    /// 布尔值。
    Boolean,
}

impl ParamType {
    /// 清单中的类型文本。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Integer => "integer",
            Self::String => "string",
            Self::Bytes => "bytes",
            Self::Boolean => "boolean",
        }
    }
}

/// 参数取值来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamSource {
    /// 由协议包绑定变量名，运行时解析变量取值。
    #[default]
    Variable,
    /// 由宿主提供的系统参数，不绑定协议包变量。
    System,
}

impl ParamSource {
    /// 清单中的来源文本。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Variable => "variable",
            Self::System => "system",
        }
    }
}

/// 目前唯一的系统参数名：协议包校验定义的字节序。
pub const SYSTEM_ENDIAN_PARAM: &str = "endian";

/// 参数声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamDecl {
    /// 参数名，同时作为 `params` table 的键。
    pub name: String,
    /// 参数类型。
    #[serde(rename = "type")]
    pub kind: ParamType,
    /// 参数取值来源；缺省为协议包变量。
    #[serde(default)]
    pub source: ParamSource,
    /// 协议包是否必须绑定；系统参数忽略此字段。
    #[serde(default)]
    pub required: bool,
    /// 是否密钥类参数；日志与 MCP 响应不打印取值。
    #[serde(default)]
    pub secret: bool,
}

/// 脚本算法清单。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// 清单格式版本。
    pub schema_version: u32,
    /// 算法 id，必须与目录名一致。
    pub id: String,
    /// 显示名称。
    #[serde(default)]
    pub name: Option<String>,
    /// 说明；性能超出预算时在此写明。
    #[serde(default)]
    pub description: Option<String>,
    /// 算法版本。
    pub version: String,
    /// 宿主 API 版本。
    pub api_version: u32,
    /// 入口文件名，必须位于算法目录内。
    pub entry: String,
    /// 入口函数名；脚本返回函数时优先使用返回值。
    pub function: String,
    /// 算法种类，当前只支持 `checksum`。
    pub kind: String,
    /// 输出字节宽度（1–8）。
    pub width: usize,
    /// 单次调用超时（毫秒）。
    pub timeout_ms: u64,
    /// Lua 分配器内存上限。
    pub memory_limit_bytes: usize,
    /// 输出字节上限。
    pub max_output_bytes: usize,
    /// 允许的库。
    pub allowed_libs: Vec<String>,
    /// 参数声明。
    pub params: Vec<ParamDecl>,
    /// 入口脚本 SHA-256。
    pub script_sha256: String,
    /// 是否确定性；脚本算法必须为 `true`。
    pub deterministic: bool,
    /// 作者。
    #[serde(default)]
    pub author: Option<String>,
    /// 回归向量相对路径（可选）。
    #[serde(default)]
    pub test_vectors: Option<String>,
}

impl Manifest {
    /// 返回声明参数的名称集合。
    pub fn param_names(&self) -> Vec<&str> {
        self.params.iter().map(|param| param.name.as_str()).collect()
    }

    /// 按名称查找参数声明。
    pub fn param(&self, name: &str) -> Option<&ParamDecl> {
        self.params.iter().find(|param| param.name == name)
    }

    /// 是否声明了 `endian` 系统参数。
    ///
    /// 声明后协议包可以选择大端 / 小端，字节序由宿主传入；未声明的脚本
    /// 仍要求协议包字节序为 `NONE`，即由脚本自己决定。
    pub fn has_system_endian(&self) -> bool {
        self.params.iter().any(|param| {
            param.source == ParamSource::System && param.name == SYSTEM_ENDIAN_PARAM
        })
    }

    /// 只保留需要协议包绑定变量的参数。
    pub fn variable_params(&self) -> impl Iterator<Item = &ParamDecl> {
        self.params
            .iter()
            .filter(|param| param.source == ParamSource::Variable)
    }
}

/// 已完成清单校验并读入源码的脚本算法。
#[derive(Debug, Clone)]
pub struct ScriptAlgorithm {
    /// 清单。
    pub manifest: Manifest,
    /// 入口脚本源码。
    pub source: String,
    /// 入口脚本 SHA-256（小写）。
    pub sha256: String,
}

impl ScriptAlgorithm {
    /// 算法 id。
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// 结果字节宽度。
    pub fn width(&self) -> usize {
        self.manifest.width
    }
}

/// 被跳过的脚本算法。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedAlgorithm {
    /// 目录名或清单 id。
    pub id: String,
    /// 目录绝对路径。
    pub path: String,
    /// 跳过原因。
    pub reason: String,
}

/// 一次扫描的结果。
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    /// 加载成功的算法，按 id 排序。
    pub loaded: Vec<ScriptAlgorithm>,
    /// 被跳过的算法。
    pub skipped: Vec<SkippedAlgorithm>,
    /// 本次自动更新指纹的算法 id。
    pub updated: Vec<String>,
}

/// 清单指纹与入口脚本不一致时的处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintPolicy {
    /// 只读：不一致即拒绝加载，不写文件（启动扫描使用）。
    ReadOnly,
    /// 显式重载：重算 SHA-256 并写回清单后继续加载。
    Update,
}

/// 扫描算法根目录。
///
/// 目录不存在视为空集合；单个算法读取或校验失败只记入 `skipped`。
pub fn scan_dir(root: &Path) -> Result<ScanResult, CoreError> {
    scan_dir_with(root, FingerprintPolicy::ReadOnly)
}

/// 按指定指纹策略扫描算法根目录。
///
/// 只有 [`FingerprintPolicy::Update`] 会写回清单；启动扫描必须保持只读。
pub fn scan_dir_with(root: &Path, policy: FingerprintPolicy) -> Result<ScanResult, CoreError> {
    let mut result = ScanResult::default();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(result),
        Err(error) => {
            return Err(CoreError::with_detail(
                ErrorCode::StorageFailed,
                format!("读取算法目录失败：{error}"),
                json!({ "path": root.display().to_string() }),
            ))
        }
    };

    let mut directories: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取算法目录项失败：{error}"),
            )
        })?;
        let path = entry.path();
        if path.is_dir() {
            directories.push(path);
        }
    }
    directories.sort();

    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for directory in directories {
        let dir_id = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match load_algorithm_with(&directory, &dir_id, policy) {
            Ok((script, updated)) => {
                if updated {
                    result.updated.push(script.manifest.id.clone());
                }
                let key = script.manifest.id.to_ascii_lowercase();
                if let Some(existing) = seen.get(&key) {
                    result.skipped.push(skipped(
                        &directory,
                        &dir_id,
                        format!("与已加载脚本算法重复：{existing}"),
                    ));
                    continue;
                }
                seen.insert(key, script.manifest.id.clone());
                result.loaded.push(script);
            }
            Err(error) => result
                .skipped
                .push(skipped(&directory, &dir_id, error.message)),
        }
    }
    result
        .loaded
        .sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
    result.updated.sort();
    result.updated.dedup();
    Ok(result)
}

/// 读取并校验单个算法目录（只读，不写回清单）。
pub fn load_algorithm(directory: &Path, dir_id: &str) -> Result<ScriptAlgorithm, CoreError> {
    load_algorithm_with(directory, dir_id, FingerprintPolicy::ReadOnly).map(|(script, _)| script)
}

/// 按指定指纹策略读取并校验单个算法目录。
///
/// 返回脚本算法与「本次是否自动更新了指纹」标记。
pub fn load_algorithm_with(
    directory: &Path,
    dir_id: &str,
    policy: FingerprintPolicy,
) -> Result<(ScriptAlgorithm, bool), CoreError> {
    let manifest_path = directory.join("manifest.json");
    let bytes = std::fs::read(&manifest_path).map_err(|error| {
        invalid(dir_id, format!("读取 manifest.json 失败：{error}"))
    })?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(dir_id, format!("manifest.json 解析失败：{error}")))?;
    validate_manifest(&manifest, dir_id)?;

    let entry_path = directory.join(&manifest.entry);
    let metadata = std::fs::metadata(&entry_path)
        .map_err(|error| invalid(dir_id, format!("读取入口脚本失败：{error}")))?;
    if metadata.len() > MAX_SCRIPT_BYTES as u64 {
        return Err(invalid(
            dir_id,
            format!("入口脚本超过 {MAX_SCRIPT_BYTES} 字节上限"),
        ));
    }
    let script_bytes = std::fs::read(&entry_path)
        .map_err(|error| invalid(dir_id, format!("读取入口脚本失败：{error}")))?;
    let source = String::from_utf8(script_bytes)
        .map_err(|_| invalid(dir_id, "入口脚本不是 UTF-8 文本"))?;
    let sha256 = hash::hex_digest(source.as_bytes());
    let mut updated = false;
    let mut manifest = manifest;
    if !sha256.eq_ignore_ascii_case(&manifest.script_sha256) {
        match policy {
            FingerprintPolicy::ReadOnly => {
                return Err(invalid(
                    dir_id,
                    format!(
                        "scriptSha256 不符：清单 {}，实际 {sha256}",
                        manifest.script_sha256
                    ),
                ));
            }
            FingerprintPolicy::Update => {
                write_back_fingerprint(dir_id, &manifest_path, &bytes, &sha256)?;
                manifest.script_sha256 = sha256.clone();
                updated = true;
            }
        }
    }
    Ok((
        ScriptAlgorithm {
            manifest,
            source,
            sha256,
        },
        updated,
    ))
}

/// 把新的入口脚本指纹写回 `manifest.json`。
///
/// 只替换 `scriptSha256` 一个字段，保留清单中的其它键与取值。
fn write_back_fingerprint(
    dir_id: &str,
    manifest_path: &Path,
    original: &[u8],
    sha256: &str,
) -> Result<(), CoreError> {
    let mut document: serde_json::Value = serde_json::from_slice(original)
        .map_err(|error| invalid(dir_id, format!("manifest.json 解析失败：{error}")))?;
    let serde_json::Value::Object(fields) = &mut document else {
        return Err(invalid(dir_id, "manifest.json 顶层必须是对象"));
    };
    fields.insert(
        "scriptSha256".to_string(),
        serde_json::Value::String(sha256.to_string()),
    );
    let text = serde_json::to_string_pretty(&document)
        .map_err(|error| invalid(dir_id, format!("序列化清单失败：{error}")))?;
    std::fs::write(manifest_path, text.as_bytes()).map_err(|error| {
        invalid(
            dir_id,
            format!(
                "脚本内容已变化，但清单无法写回（目录可能只读）：{error}。请确认算法目录可写后再点「重载脚本」。"
            ),
        )
    })
}

/// 校验清单字段。
pub fn validate_manifest(manifest: &Manifest, dir_id: &str) -> Result<(), CoreError> {
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(invalid(
            dir_id,
            format!(
                "schemaVersion 必须为 {MANIFEST_SCHEMA_VERSION}，实际 {}",
                manifest.schema_version
            ),
        ));
    }
    if manifest.api_version != MANIFEST_API_VERSION {
        return Err(invalid(
            dir_id,
            format!(
                "apiVersion 不兼容：支持 {MANIFEST_API_VERSION}，实际 {}",
                manifest.api_version
            ),
        ));
    }
    if !valid_id(&manifest.id) {
        return Err(invalid(dir_id, "id 只能由小写字母、数字、- 与 _ 组成"));
    }
    if manifest.id != dir_id {
        return Err(invalid(
            dir_id,
            format!("id 与目录名不一致：id={}，目录={dir_id}", manifest.id),
        ));
    }
    if manifest.version.trim().is_empty() {
        return Err(invalid(dir_id, "version 不能为空"));
    }
    if manifest.kind != "checksum" {
        return Err(invalid(
            dir_id,
            format!("kind 只支持 checksum，实际 {}", manifest.kind),
        ));
    }
    if manifest.width == 0 || manifest.width > 8 {
        return Err(invalid(dir_id, "width 必须在 1..=8"));
    }
    if manifest.timeout_ms == 0 || manifest.timeout_ms > MAX_TIMEOUT_MS {
        return Err(invalid(
            dir_id,
            format!("timeoutMs 必须在 1..={MAX_TIMEOUT_MS}"),
        ));
    }
    if manifest.memory_limit_bytes < MIN_MEMORY_LIMIT_BYTES
        || manifest.memory_limit_bytes > MAX_MEMORY_LIMIT_BYTES
    {
        return Err(invalid(
            dir_id,
            format!(
                "memoryLimitBytes 必须在 {MIN_MEMORY_LIMIT_BYTES}..={MAX_MEMORY_LIMIT_BYTES}"
            ),
        ));
    }
    if manifest.max_output_bytes == 0 || manifest.max_output_bytes > MAX_OUTPUT_BYTES {
        return Err(invalid(
            dir_id,
            format!("maxOutputBytes 必须在 1..={MAX_OUTPUT_BYTES}"),
        ));
    }
    validate_entry(dir_id, &manifest.entry)?;
    if manifest.function.trim().is_empty() {
        return Err(invalid(dir_id, "function 不能为空"));
    }
    validate_allowed_libs(dir_id, &manifest.allowed_libs)?;
    validate_params(dir_id, &manifest.params)?;
    if manifest.script_sha256.len() != 64
        || !manifest
            .script_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(invalid(dir_id, "scriptSha256 必须是 64 位十六进制"));
    }
    if !manifest.deterministic {
        return Err(invalid(
            dir_id,
            "脚本算法必须确定性：deterministic 只能为 true",
        ));
    }
    if let Some(vectors) = &manifest.test_vectors {
        validate_relative_path(dir_id, "testVectors", vectors)?;
    }
    Ok(())
}

/// 校验算法 id 文本。
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_')
        && !id.starts_with('-')
}

/// 校验入口文件名：只能是算法目录内的相对文件。
fn validate_entry(dir_id: &str, entry: &str) -> Result<(), CoreError> {
    validate_relative_file(dir_id, "entry", entry)?;
    if !entry.to_ascii_lowercase().ends_with(".lua") {
        return Err(invalid(dir_id, "entry 必须是 .lua 文件"));
    }
    Ok(())
}

/// 校验相对文件名不含路径分隔符。
fn validate_relative_file(dir_id: &str, field: &str, value: &str) -> Result<(), CoreError> {
    if value.trim().is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
    {
        return Err(invalid(
            dir_id,
            format!("{field} 必须是算法目录内的相对文件名"),
        ));
    }
    Ok(())
}

/// 校验相对路径：允许 `test/vectors.json` 这类子目录，拒绝绝对路径与 `..`。
fn validate_relative_path(dir_id: &str, field: &str, value: &str) -> Result<(), CoreError> {
    let value = value.trim();
    let invalid_value = value.is_empty()
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || value.contains(':')
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if invalid_value {
        return Err(invalid(
            dir_id,
            format!("{field} 必须是算法目录内的相对路径"),
        ));
    }
    Ok(())
}

/// 校验库白名单。
fn validate_allowed_libs(dir_id: &str, libs: &[String]) -> Result<(), CoreError> {
    if libs.is_empty() {
        return Err(invalid(dir_id, "allowedLibs 不能为空"));
    }
    let mut seen = BTreeMap::new();
    for lib in libs {
        if !ALLOWED_LIBS.contains(&lib.as_str()) {
            return Err(invalid(
                dir_id,
                format!("allowedLibs 含未允许的库：{lib}"),
            ));
        }
        if seen.insert(lib, ()).is_some() {
            return Err(invalid(dir_id, format!("allowedLibs 重复：{lib}")));
        }
    }
    Ok(())
}

/// 校验参数声明。
fn validate_params(dir_id: &str, params: &[ParamDecl]) -> Result<(), CoreError> {
    if params.len() > MAX_PARAMS {
        return Err(invalid(
            dir_id,
            format!("params 数量超过 {MAX_PARAMS} 个上限"),
        ));
    }
    let mut seen = BTreeMap::new();
    for param in params {
        if param.name.is_empty()
            || !param
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(invalid(
                dir_id,
                format!("参数名只能由字母、数字与下划线组成：{}", param.name),
            ));
        }
        if seen.insert(param.name.as_str(), ()).is_some() {
            return Err(invalid(dir_id, format!("参数名重复：{}", param.name)));
        }
        if param.source == ParamSource::System {
            if param.name != SYSTEM_ENDIAN_PARAM {
                return Err(invalid(
                    dir_id,
                    format!("不支持的系统参数：{}（目前只支持 endian）", param.name),
                ));
            }
            if param.kind != ParamType::String {
                return Err(invalid(dir_id, "endian 系统参数必须是 string 类型"));
            }
            if param.required {
                return Err(invalid(dir_id, "系统参数由宿主提供，不能标记为必填"));
            }
            if param.secret {
                return Err(invalid(dir_id, "系统参数不能标记为密钥"));
            }
        }
    }
    Ok(())
}

/// 构造 skipped 记录。
fn skipped(directory: &Path, id: &str, reason: String) -> SkippedAlgorithm {
    SkippedAlgorithm {
        id: id.to_string(),
        path: directory.display().to_string(),
        reason,
    }
}

/// 构造 `ALGORITHM_INVALID` 错误。
pub fn invalid(id: &str, message: impl Into<String>) -> CoreError {
    CoreError::with_detail(
        ErrorCode::AlgorithmInvalid,
        message.into(),
        json!({ "algorithmId": id }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_manifest() -> Manifest {
        Manifest {
            schema_version: 1,
            id: "demo".to_string(),
            name: Some("示例".to_string()),
            description: None,
            version: "1.0.0".to_string(),
            api_version: 1,
            entry: "main.lua".to_string(),
            function: "process".to_string(),
            kind: "checksum".to_string(),
            width: 1,
            timeout_ms: 50,
            memory_limit_bytes: 16 * 1024 * 1024,
            max_output_bytes: 4096,
            allowed_libs: vec!["string".to_string(), "table".to_string()],
            params: Vec::new(),
            script_sha256: "a".repeat(64),
            deterministic: true,
            author: None,
            test_vectors: None,
        }
    }

    #[test]
    fn valid_manifest_passes() {
        validate_manifest(&base_manifest(), "demo").expect("合法清单");
    }

    #[test]
    fn id_must_match_directory_and_format() {
        let manifest = base_manifest();
        assert_eq!(
            validate_manifest(&manifest, "other").expect_err("目录不符").code,
            ErrorCode::AlgorithmInvalid
        );

        let mut manifest = base_manifest();
        manifest.id = "Demo".to_string();
        assert_eq!(
            validate_manifest(&manifest, "Demo").expect_err("大写 id").code,
            ErrorCode::AlgorithmInvalid
        );
    }

    #[test]
    fn version_width_and_limits_are_bounded() {
        let mut manifest = base_manifest();
        manifest.api_version = 2;
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.width = 9;
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.timeout_ms = 0;
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.memory_limit_bytes = 1024;
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.max_output_bytes = MAX_OUTPUT_BYTES + 1;
        assert!(validate_manifest(&manifest, "demo").is_err());
    }

    #[test]
    fn allowed_libs_entry_and_determinism_are_checked() {
        let mut manifest = base_manifest();
        manifest.allowed_libs = vec!["os".to_string()];
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.entry = "../main.lua".to_string();
        assert!(validate_manifest(&manifest, "demo").is_err());

        let mut manifest = base_manifest();
        manifest.deterministic = false;
        assert!(validate_manifest(&manifest, "demo").is_err());
    }

    #[test]
    fn param_names_are_unique_and_typed() {
        let mut manifest = base_manifest();
        manifest.params = vec![ParamDecl {
            name: "key".to_string(),
            kind: ParamType::Bytes,
            source: ParamSource::Variable,
            required: true,
            secret: true,
        }];
        validate_manifest(&manifest, "demo").expect("合法参数");

        manifest.params.push(ParamDecl {
            name: "key".to_string(),
            kind: ParamType::String,
            source: ParamSource::Variable,
            required: false,
            secret: false,
        });
        assert!(validate_manifest(&manifest, "demo").is_err());
    }

    #[test]
    fn test_vectors_allow_subdirectories_but_not_parent_paths() {
        let mut manifest = base_manifest();
        manifest.test_vectors = Some("test/vectors.json".to_string());
        validate_manifest(&manifest, "demo").expect("允许子目录");

        manifest.test_vectors = Some("../vectors.json".to_string());
        assert!(validate_manifest(&manifest, "demo").is_err());

        manifest.test_vectors = Some("/vectors.json".to_string());
        assert!(validate_manifest(&manifest, "demo").is_err());
    }
}
