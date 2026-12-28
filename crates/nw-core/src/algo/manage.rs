//! 脚本算法的加载、管理、自测与列表。
//!
//! 算法目录为 `data/algorithms/<id>/`；加载失败只跳过单个算法。创建 / 删除 /
//! 重载属于写操作，只在界面提供；MCP 只读。

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::checksum::registry;
use crate::error::{CoreError, ErrorCode};
use crate::framing::{decode_hex, encode_hex};
use crate::settings::DEFAULT_MAX_FRAME_BYTES;

use super::engine;
use super::hash;
use super::manifest::{
    self, invalid, FingerprintPolicy, Manifest, ParamDecl, ScriptAlgorithm, SkippedAlgorithm,
    ALLOWED_LIBS, MANIFEST_API_VERSION, MANIFEST_SCHEMA_VERSION,
};
use super::params::{describe_params, AlgorithmParams, ParamDeclaration};
use super::seeds;

/// 数据目录下的算法子目录名。
pub const ALGORITHMS_DIR: &str = "algorithms";
/// 模板脚本默认超时（毫秒）。
const DEFAULT_TIMEOUT_MS: u64 = 50;
/// 模板脚本默认内存上限（16 MiB）。
const DEFAULT_MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
/// 模板脚本默认输出上限（4 KiB）。
const DEFAULT_MAX_OUTPUT_BYTES: usize = 4096;

/// 算法根目录。
pub fn algorithms_root(data_root: &Path) -> PathBuf {
    data_root.join(ALGORITHMS_DIR)
}

/// 一次加载结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadReport {
    /// 加载成功的算法 id。
    pub loaded: Vec<String>,
    /// 本次自动更新指纹的算法 id；启动扫描与只读接口恒为空。
    pub updated: Vec<String>,
    /// 被跳过的算法与原因。
    pub skipped: Vec<SkippedAlgorithm>,
}

/// 算法列表项。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlgorithmInfo {
    /// 算法 id，用于协议包 `algorithm` 字段。
    pub id: String,
    /// 展示名称。
    pub name: String,
    /// 来源：`BUILTIN` / `SCRIPT`。
    pub source: String,
    /// 结果字节宽度；被跳过的脚本为 0。
    pub width: usize,
    /// 说明。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 参数声明。
    pub params: Vec<ParamDeclaration>,
    /// 是否可用。
    pub available: bool,
    /// 不可用原因。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 脚本文件路径；内置算法不提供。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_path: Option<String>,
}

/// 自测结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    /// 算法 id。
    pub algorithm_id: String,
    /// 结果字节（小写 HEX）。
    pub output_hex: String,
    /// 结果字节数。
    pub size: usize,
    /// 耗时（毫秒）。
    pub elapsed_ms: f64,
    /// 清单声明宽度。
    pub width: usize,
}

/// 恢复默认算法的结果。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    /// 本次补回的缺失算法 id。
    pub restored: Vec<String>,
    /// 恢复后加载成功的算法 id。
    pub loaded: Vec<String>,
    /// 恢复后仍被跳过的算法与原因。
    pub skipped: Vec<SkippedAlgorithm>,
}

/// 首次启动播种：算法目录不存在或为空时写入内嵌种子。
///
/// 返回本次写入的算法 id；目录已有内容时返回空列表。删除的算法不会因为
/// 重启而自动复活。
pub fn ensure_seed(data_root: &Path) -> Result<Vec<String>, CoreError> {
    seeds::seed_if_empty(data_root)
}

/// 恢复默认算法：只补缺失项，已存在的算法目录不覆盖。
pub fn restore_default_algorithms(data_root: &Path) -> Result<RestoreReport, CoreError> {
    let restored = seeds::restore_missing(data_root)?;
    let report = load_from(data_root)?;
    Ok(RestoreReport {
        restored,
        loaded: report.loaded,
        skipped: report.skipped,
    })
}

/// 扫描并安装算法（只读）。
///
/// 启动扫描不得写文件；清单指纹不一致时只跳过该算法。语法错误或内存上限
/// 不足的脚本同样只跳过，不影响其他算法。
pub fn load_from(data_root: &Path) -> Result<LoadReport, CoreError> {
    load_with_policy(data_root, FingerprintPolicy::ReadOnly)
}

/// 显式重新加载：指纹不一致时自动写回清单后继续加载。
///
/// 只有界面上的「重新加载」走这条路径；写回失败（例如目录只读）时退回
/// 跳过该算法并给出可读原因。
pub fn reload_from(data_root: &Path) -> Result<LoadReport, CoreError> {
    load_with_policy(data_root, FingerprintPolicy::Update)
}

/// 扫描、校验并安装算法，返回加载报告。
fn load_with_policy(
    data_root: &Path,
    policy: FingerprintPolicy,
) -> Result<LoadReport, CoreError> {
    let root = algorithms_root(data_root);
    let scan = manifest::scan_dir_with(&root, policy)?;
    let mut loaded: Vec<ScriptAlgorithm> = Vec::new();
    let mut skipped = scan.skipped;
    for script in scan.loaded {
        match engine::validate_script(&script) {
            Ok(()) => loaded.push(script),
            Err(error) => skipped.push(SkippedAlgorithm {
                id: script.manifest.id.clone(),
                path: root.join(&script.manifest.id).display().to_string(),
                reason: error.message,
            }),
        }
    }
    let ids = loaded
        .iter()
        .map(|script| script.manifest.id.clone())
        .collect();
    registry::install_scripts(loaded, skipped.clone());
    Ok(LoadReport {
        loaded: ids,
        updated: scan.updated,
        skipped,
    })
}

/// 列出已注册的算法；加载失败的脚本也列出并附原因。
pub fn list_algorithms(data_root: &Path) -> Vec<AlgorithmInfo> {
    let root = algorithms_root(data_root);
    let mut infos: Vec<AlgorithmInfo> = Vec::new();
    for name in registry::algorithms() {
        let Some(spec) = registry::find(name) else {
            continue;
        };
        let Some(script) = spec.script() else {
            continue;
        };
        infos.push(script_info(&root, script, None));
    }
    for skipped in registry::skipped_scripts() {
        infos.push(AlgorithmInfo {
            id: skipped.id.clone(),
            name: skipped.id.clone(),
            source: registry::AlgorithmSource::Script.as_str().to_string(),
            width: 0,
            description: None,
            params: Vec::new(),
            available: false,
            error: Some(skipped.reason),
            script_path: Some(skipped.path),
        });
    }
    infos
}

/// 构造脚本算法列表项。
fn script_info(root: &Path, script: &ScriptAlgorithm, error: Option<String>) -> AlgorithmInfo {
    AlgorithmInfo {
        id: script.manifest.id.clone(),
        name: script
            .manifest
            .name
            .clone()
            .unwrap_or_else(|| script.manifest.id.clone()),
        source: registry::AlgorithmSource::Script.as_str().to_string(),
        width: script.manifest.width,
        description: script.manifest.description.clone(),
        params: describe_params(script),
        available: error.is_none(),
        error,
        script_path: Some(
            root.join(&script.manifest.id)
                .join(&script.manifest.entry)
                .display()
                .to_string(),
        ),
    }
}

/// 在 `data/algorithms/<id>/` 生成可运行模板。
pub fn create_algorithm(
    data_root: &Path,
    id: &str,
    name: Option<&str>,
) -> Result<AlgorithmInfo, CoreError> {
    let id = id.trim();
    if !manifest::valid_id(id) {
        return Err(invalid(
            id,
            "算法 id 只能由小写字母、数字、- 与 _ 组成，且不超过 64 字符",
        ));
    }
    let root = algorithms_root(data_root);
    std::fs::create_dir_all(&root).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建算法目录失败：{error}"),
        )
    })?;
    let directory = root.join(id);
    if directory.exists() {
        return Err(CoreError::invalid_argument(format!(
            "算法目录已存在：{id}"
        )));
    }
    std::fs::create_dir(&directory).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("创建算法目录失败：{error}"),
        )
    })?;

    let source = TEMPLATE_SCRIPT;
    let script_path = directory.join("main.lua");
    std::fs::write(&script_path, source.as_bytes()).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("写入算法脚本失败：{error}"),
        )
    })?;

    let display_name = name
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(id)
        .to_string();
    let template_manifest = Manifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        id: id.to_string(),
        name: Some(display_name),
        description: Some("逐字节累加和示例；修改 main.lua 后点「重载脚本」即可生效".to_string()),
        version: "1.0.0".to_string(),
        api_version: MANIFEST_API_VERSION,
        entry: "main.lua".to_string(),
        function: "process".to_string(),
        kind: "checksum".to_string(),
        width: 1,
        timeout_ms: DEFAULT_TIMEOUT_MS,
        memory_limit_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
        max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        allowed_libs: ALLOWED_LIBS.iter().map(|lib| lib.to_string()).collect(),
        params: Vec::<ParamDecl>::new(),
        script_sha256: hash::hex_digest(source.as_bytes()),
        deterministic: true,
        author: None,
        test_vectors: None,
    };
    let manifest_text = serde_json::to_string_pretty(&template_manifest).map_err(|error| {
        CoreError::new(ErrorCode::Internal, format!("序列化算法清单失败：{error}"))
    })?;
    std::fs::write(directory.join("manifest.json"), manifest_text.as_bytes()).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("写入算法清单失败：{error}"),
        )
    })?;

    load_from(data_root)?;
    registry::script_of(id)
        .map(|script| script_info(&root, &script, None))
        .ok_or_else(|| {
            CoreError::with_detail(
                ErrorCode::AlgorithmInvalid,
                format!("算法 {id} 创建后未能加载，请检查 manifest.json 与 main.lua"),
                serde_json::json!({ "algorithmId": id }),
            )
        })
}

/// 删除脚本算法目录。
///
/// 被 `data/packs/` 下的协议包引用时拒绝删除，并在错误里列出包名；不提供
/// 强制删除。删除后立即重新扫描注册表。
pub fn remove_algorithm(data_root: &Path, id: &str) -> Result<(), CoreError> {
    let id = id.trim();
    if !manifest::valid_id(id) {
        return Err(CoreError::invalid_argument("算法 id 非法"));
    }
    let root = algorithms_root(data_root);
    let directory = root.join(id);
    if !directory.is_dir() {
        return Err(CoreError::not_found(format!("算法不存在：{id}")));
    }
    let referenced_by = referencing_packs(data_root, id)?;
    if !referenced_by.is_empty() {
        return Err(CoreError::with_detail(
            ErrorCode::AlgorithmConflict,
            format!(
                "算法 {id} 正被协议包引用，不能删除：{}。请先在协议包里改用其他算法。",
                referenced_by.join("、")
            ),
            serde_json::json!({ "algorithmId": id, "packs": referenced_by }),
        ));
    }
    let canonical_root = root.canonicalize().map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("解析算法目录失败：{error}"),
        )
    })?;
    let canonical_dir = directory.canonicalize().map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("解析算法目录失败：{error}"),
        )
    })?;
    if !canonical_dir.starts_with(&canonical_root) || canonical_dir == canonical_root {
        return Err(CoreError::invalid_argument("算法目录越界，拒绝删除"));
    }
    std::fs::remove_dir_all(&directory).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("删除算法目录失败：{error}"),
        )
    })?;
    load_from(data_root)?;
    Ok(())
}

/// 查找引用了指定算法的协议包 id。
///
/// 只读取 `data/packs/*.nwpkg.json`；无法解析的包跳过并记日志，避免一个
/// 损坏文件挡住算法删除。
fn referencing_packs(data_root: &Path, algorithm: &str) -> Result<Vec<String>, CoreError> {
    let directory = data_root.join(crate::pack::store::PACKS_DIR);
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包目录失败：{error}"),
            ))
        }
    };
    let mut packs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            CoreError::new(
                ErrorCode::StorageFailed,
                format!("读取协议包目录项失败：{error}"),
            )
        })?;
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !file_name.ends_with(crate::pack::store::PACK_SUFFIX) {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, file = %path.display(), "读取协议包失败，跳过引用检查");
                continue;
            }
        };
        let pack: crate::pack::model::ProtocolPack = match serde_json::from_slice(&bytes) {
            Ok(pack) => pack,
            Err(error) => {
                tracing::warn!(%error, file = %path.display(), "协议包无法解析，跳过引用检查");
                continue;
            }
        };
        if pack
            .checksums
            .iter()
            .any(|def| def.algorithm.eq_ignore_ascii_case(algorithm))
        {
            packs.push(pack.id);
        }
    }
    packs.sort();
    packs.dedup();
    Ok(packs)
}

/// 用 HEX 输入与参数值跑一次脚本算法。
pub fn test_algorithm(
    id: &str,
    data_hex: &str,
    params: Option<&Map<String, Value>>,
) -> Result<TestReport, CoreError> {
    if let Some(skipped) = registry::skipped_scripts()
        .into_iter()
        .find(|item| item.id.eq_ignore_ascii_case(id))
    {
        return Err(CoreError::with_detail(
            ErrorCode::AlgorithmInvalid,
            format!("脚本算法 {id} 未能加载：{}", skipped.reason),
            serde_json::json!({ "algorithmId": id }),
        ));
    }
    let script =
        registry::script_of(id).ok_or_else(|| CoreError::not_found(format!("算法不存在：{id}")))?;
    let frame = decode_hex(data_hex).map_err(|reason| {
        CoreError::with_detail(
            ErrorCode::InvalidHex,
            "自测输入 HEX 非法",
            serde_json::json!({ "reason": reason }),
        )
    })?;
    if frame.len() > DEFAULT_MAX_FRAME_BYTES {
        return Err(CoreError::invalid_argument(format!(
            "自测输入超过单帧 {DEFAULT_MAX_FRAME_BYTES} 字节上限"
        )));
    }
    let empty = Map::new();
    let values = params.unwrap_or(&empty);
    let params = AlgorithmParams::from_json(&script.manifest, values)?;
    let (output, elapsed) = engine::call_timed(&script, &frame, &params)?;
    if output.len() != script.manifest.width {
        return Err(CoreError::with_detail(
            ErrorCode::AlgorithmScriptError,
            format!(
                "脚本算法 {} 返回 {} 字节，清单 width 为 {}",
                script.manifest.id,
                output.len(),
                script.manifest.width
            ),
            serde_json::json!({ "algorithmId": script.manifest.id }),
        ));
    }
    Ok(TestReport {
        algorithm_id: script.manifest.id.clone(),
        output_hex: encode_hex(&output),
        size: output.len(),
        elapsed_ms: elapsed.as_secs_f64() * 1_000.0,
        width: script.manifest.width,
    })
}

/// 模板脚本。
const TEMPLATE_SCRIPT: &str = r#"-- 脚本算法模板：逐字节累加和，返回 1 字节。
-- frame：二进制安全的 Lua 字符串；用 #frame 取长度，string.byte 逐字节读取。
-- params：参数表，键名来自 manifest.json 的 params 声明；本模板没有参数。
-- 返回值必须是最终上线字节，长度必须等于 manifest.json 的 width。
return function(frame, params)
    local sum = 0
    for index = 1, #frame do
        sum = (sum + string.byte(frame, index)) % 256
    end
    return string.char(sum)
end
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// 在仓库 `target/test-tmp` 下创建独立数据目录，并写入内嵌种子。
    ///
    /// 每个用例都从同样的六个默认算法开始，避免共享注册表时互相影响。
    fn temp_root(label: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!("nw-algo-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建测试目录");
        seeds::seed_if_empty(&root).expect("写入种子");
        root
    }

    #[test]
    fn template_round_trip_is_loadable_and_testable() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("template");
        let info = create_algorithm(&root, "demo-sum8", Some("示例累加和")).expect("创建模板");
        assert_eq!(info.id, "demo-sum8");
        assert_eq!(info.width, 1);
        assert!(info.available);

        let report = test_algorithm("demo-sum8", "010203", None).expect("自测");
        assert_eq!(report.output_hex, "06");
        assert_eq!(report.size, 1);
    }

    #[test]
    fn create_rejects_invalid_and_duplicate_ids() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("conflict");
        assert_eq!(
            create_algorithm(&root, "SUM8", None)
                .expect_err("大写 id 非法")
                .code,
            ErrorCode::AlgorithmInvalid
        );
        create_algorithm(&root, "demo-one", None).expect("第一次创建");
        assert_eq!(
            create_algorithm(&root, "demo-one", None)
                .expect_err("重复创建")
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn removed_seed_does_not_resurrect_and_restore_brings_it_back() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("resurrect");
        load_from(&root).expect("加载种子");
        assert!(test_algorithm("xor", "0102", None).is_ok());

        remove_algorithm(&root, "xor").expect("删除默认算法");
        assert!(registry::script_of("xor").is_none(), "删除后不应再注册");
        assert!(ensure_seed(&root).expect("再次启动").is_empty());
        load_from(&root).expect("重启加载");
        assert!(registry::script_of("xor").is_none(), "重启不得复活");

        let restored = restore_default_algorithms(&root).expect("恢复默认");
        assert_eq!(restored.restored, vec!["xor".to_string()]);
        assert!(registry::script_of("xor").is_some());
        assert!(test_algorithm("xor", "0102", None).is_ok());
    }

    #[test]
    fn remove_refuses_algorithm_referenced_by_pack() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("referenced");
        load_from(&root).expect("加载种子");
        let packs_dir = root.join(crate::pack::store::PACKS_DIR);
        std::fs::create_dir_all(&packs_dir).expect("创建协议包目录");
        let mut pack = crate::pack::model::ProtocolPack::empty("ref-pack", "引用包");
        pack.checksums.push(crate::checksum::ChecksumDef {
            name: "tail".to_string(),
            algorithm: "SUM8".to_string(),
            range_from: 0,
            range_to: -2,
            write_offset: -1,
            write_bytes: 1,
            endian: crate::pack::model::Endian::None,
            params: None,
        });
        std::fs::write(
            packs_dir.join(format!("ref-pack{}", crate::pack::store::PACK_SUFFIX)),
            serde_json::to_vec_pretty(&pack).expect("序列化协议包"),
        )
        .expect("写入协议包");

        let error = remove_algorithm(&root, "sum8").expect_err("被引用时拒绝删除");
        assert_eq!(error.code, ErrorCode::AlgorithmConflict);
        assert!(error.message.contains("ref-pack"), "错误里应列出包名");
        assert!(root.join(ALGORITHMS_DIR).join("sum8").is_dir());

        std::fs::remove_file(
            packs_dir.join(format!("ref-pack{}", crate::pack::store::PACK_SUFFIX)),
        )
        .expect("删除引用包");
        remove_algorithm(&root, "sum8").expect("解除引用后可删除");
    }

    #[test]
    fn restore_does_not_overwrite_existing_algorithm() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("restore");
        let script = root.join(ALGORITHMS_DIR).join("xor").join("main.lua");
        let changed = "return function(frame, params) return string.char(0x42) end";
        std::fs::write(&script, changed.as_bytes()).expect("改脚本");

        let report = restore_default_algorithms(&root).expect("恢复默认");
        assert!(report.restored.is_empty(), "六个算法都在，不应补写");
        assert_eq!(
            std::fs::read_to_string(&script).expect("读脚本"),
            changed,
            "已存在的算法不得覆盖"
        );
    }

    #[test]
    fn list_contains_seed_algorithms_with_variable_and_system_params() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = temp_root("list");
        load_from(&root).expect("加载种子");
        let infos = list_algorithms(&root);
        assert!(infos.iter().any(|info| info.id == "xor" && info.available));
        let crc = infos
            .iter()
            .find(|info| info.id == "crc16_modbus")
            .expect("CRC16 应存在");
        assert!(crc.params.iter().any(|param| {
            param.name == "endian" && param.source == "system" && !param.required
        }));
        assert!(crc.script_path.is_some(), "脚本路径应可见");
    }
}
