//! 校验算法注册表。
//!
//! 所有算法（包括随程序分发的六个默认算法）都是 `data/algorithms/<id>/`
//! 下的 Lua 脚本；启动或重载时扫描并注册。注册表不再保留任何 Rust 侧
//! 校验实现，算法正确性由种子脚本与测试向量保证。

use std::sync::{Arc, OnceLock, RwLock};

use crate::algo::engine;
use crate::algo::manifest::{ScriptAlgorithm, SkippedAlgorithm};
use crate::algo::params::AlgorithmParams;
use crate::error::{CoreError, ErrorCode};
use crate::pack::model::Endian;

/// 算法来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlgorithmSource {
    /// 历史兼容值；当前所有算法都以脚本形式注册。
    Builtin,
    /// `data/algorithms/` 下的 Lua 脚本。
    Script,
}

impl AlgorithmSource {
    /// 对外文本。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "BUILTIN",
            Self::Script => "SCRIPT",
        }
    }
}

/// 算法注册项。
#[derive(Debug, Clone)]
pub struct AlgorithmSpec {
    /// 对外名称。
    pub name: String,
    /// 结果字节宽度。
    pub width: usize,
    /// 来源。
    pub source: AlgorithmSource,
    /// 脚本算法元数据。
    script: Option<Arc<ScriptAlgorithm>>,
}

impl AlgorithmSpec {
    /// 脚本算法元数据。
    pub fn script(&self) -> Option<&Arc<ScriptAlgorithm>> {
        self.script.as_ref()
    }
}

/// 脚本注册表状态。
#[derive(Default)]
struct ScriptRegistry {
    specs: Vec<AlgorithmSpec>,
    names: Vec<&'static str>,
    skipped: Vec<SkippedAlgorithm>,
    installed: bool,
}

static SCRIPTS: OnceLock<RwLock<ScriptRegistry>> = OnceLock::new();

/// 取得脚本注册表；锁中毒时继续使用内部数据，避免进程崩溃。
fn registry() -> &'static RwLock<ScriptRegistry> {
    SCRIPTS.get_or_init(|| RwLock::new(ScriptRegistry::default()))
}

/// 读取脚本注册表。
fn read_registry() -> std::sync::RwLockReadGuard<'static, ScriptRegistry> {
    registry().read().unwrap_or_else(|error| error.into_inner())
}

/// 写入脚本注册表。
fn write_registry() -> std::sync::RwLockWriteGuard<'static, ScriptRegistry> {
    registry().write().unwrap_or_else(|error| error.into_inner())
}

/// 单元测试未显式加载算法时，用内嵌种子提供默认算法。
///
/// 生产构建不含此回退：启动扫描一定会安装一次注册表，删除的算法不会复活。
#[cfg(test)]
fn ensure_test_defaults() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if read_registry().installed {
            return;
        }
        if let Ok(scripts) = crate::algo::seeds::embedded_algorithms() {
            install_inner(scripts, Vec::new(), false);
        }
    });
}

/// 需要校验算法的单元测试共用这把锁。
///
/// 注册表是进程级全局状态；拿到锁后重新装入内嵌种子，测试之间不会互相
/// 看到对方删除或新增的算法。集成测试不编译 `cfg(test)`，各自显式播种。
#[cfg(test)]
pub(crate) fn test_registry_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    if let Ok(scripts) = crate::algo::seeds::embedded_algorithms() {
        install_inner(scripts, Vec::new(), false);
    }
    guard
}

/// 安装一次扫描结果。
///
/// 脚本名称会被登记为 `'static`，便于 `algorithms()` 继续返回
/// `Vec<&'static str>`；重载只替换表项，不改变既有调用方。
pub fn install_scripts(loaded: Vec<ScriptAlgorithm>, skipped: Vec<SkippedAlgorithm>) {
    install_inner(loaded, skipped, true);
}

/// 安装扫描结果，并记录注册表是否已经由真实目录扫描初始化。
fn install_inner(
    loaded: Vec<ScriptAlgorithm>,
    skipped: Vec<SkippedAlgorithm>,
    installed: bool,
) {
    let mut specs = Vec::with_capacity(loaded.len());
    let mut names = Vec::with_capacity(loaded.len());
    for script in loaded {
        let name: &'static str = Box::leak(script.manifest.id.clone().into_boxed_str());
        names.push(name);
        specs.push(AlgorithmSpec {
            name: script.manifest.id.clone(),
            width: script.manifest.width,
            source: AlgorithmSource::Script,
            script: Some(Arc::new(script)),
        });
    }
    specs.sort_by(|left, right| left.name.cmp(&right.name));
    names.sort_unstable();
    let mut registry = write_registry();
    registry.specs = specs;
    registry.names = names;
    registry.skipped = skipped;
    registry.installed = installed;
}

/// 返回最近一次扫描被跳过的脚本算法。
pub fn skipped_scripts() -> Vec<SkippedAlgorithm> {
    read_registry().skipped.clone()
}

/// 返回已注册的脚本算法元数据。
pub fn script_specs() -> Vec<AlgorithmSpec> {
    #[cfg(test)]
    ensure_test_defaults();
    read_registry().specs.clone()
}

/// 按名称查找脚本算法元数据。
pub fn script_of(name: &str) -> Option<Arc<ScriptAlgorithm>> {
    #[cfg(test)]
    ensure_test_defaults();
    read_registry()
        .specs
        .iter()
        .find(|spec| spec.name.eq_ignore_ascii_case(name))
        .and_then(|spec| spec.script.clone())
}

/// 返回全部算法名称，按 id 排序。
pub fn algorithms() -> Vec<&'static str> {
    #[cfg(test)]
    ensure_test_defaults();
    read_registry().names.clone()
}

/// 按名称查找算法（忽略大小写）。
pub fn find(name: &str) -> Option<AlgorithmSpec> {
    script_of(name).map(|script| AlgorithmSpec {
        name: script.manifest.id.clone(),
        width: script.manifest.width,
        source: AlgorithmSource::Script,
        script: Some(script),
    })
}

/// 判断算法是否受支持。
pub fn is_supported(name: &str) -> bool {
    find(name).is_some()
}

/// 返回算法结果字节数。
pub fn width(name: &str) -> Option<usize> {
    find(name).map(|spec| spec.width)
}

/// 返回算法来源。
pub fn source(name: &str) -> Option<AlgorithmSource> {
    find(name).map(|spec| spec.source)
}

/// 用默认参数（字节序 `NONE`）计算校验值，按大端解析为无符号整数。
///
/// 保留此入口供内部回归与旧调用方使用；需要字节序时请使用
/// [`compute_bytes`] 或 [`ChecksumDef::computed_bytes_with`](crate::checksum::ChecksumDef::computed_bytes_with)。
pub fn compute(name: &str, data: &[u8]) -> Result<u64, CoreError> {
    let script = script_of(name).ok_or_else(|| {
        CoreError::new(ErrorCode::PackInvalid, format!("不支持的校验算法：{name}"))
    })?;
    let params = AlgorithmParams::with_system_defaults(&script.manifest, Endian::None)?;
    crate::algo::params::ensure_required(&script.manifest, &params)?;
    let bytes = compute_for_script(&script, data, &params)?;
    if bytes.len() > 8 {
        return Err(CoreError::new(
            ErrorCode::Internal,
            format!("算法 {} 宽度超过 8 字节", script.manifest.id),
        ));
    }
    Ok(Endian::Be.read_u64(&bytes).unwrap_or(0))
}

/// 按字节调用算法。
///
/// 返回脚本产出的最终上线字节。
pub fn compute_bytes(
    name: &str,
    data: &[u8],
    params: Option<&AlgorithmParams>,
) -> Result<Vec<u8>, CoreError> {
    let script = script_of(name).ok_or_else(|| {
        CoreError::new(ErrorCode::PackInvalid, format!("不支持的校验算法：{name}"))
    })?;
    let defaults;
    let params = match params {
        Some(params) => params,
        None => {
            defaults = AlgorithmParams::with_system_defaults(&script.manifest, Endian::None)?;
            &defaults
        }
    };
    compute_for_script(&script, data, params)
}

/// 调用脚本并校验输出宽度。
fn compute_for_script(
    script: &ScriptAlgorithm,
    data: &[u8],
    params: &AlgorithmParams,
) -> Result<Vec<u8>, CoreError> {
    let output = engine::call(script, data, params)?;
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
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_lists_seed_algorithms() {
        let _guard = test_registry_lock();
        let names = algorithms();
        assert_eq!(
            names,
            vec![
                "crc16_ccitt_false",
                "crc16_modbus",
                "crc32",
                "lrc",
                "sum8",
                "xor"
            ]
        );
        assert_eq!(width("CRC32"), Some(4));
        assert_eq!(width("sum8"), Some(1));
        assert!(is_supported("Crc16_Modbus"));
        assert!(!is_supported("MD5"));
    }

    #[test]
    fn compute_dispatches_to_script() {
        let _guard = test_registry_lock();
        assert_eq!(compute("XOR", b"123456789").expect("XOR"), 0x31);
        assert_eq!(compute("CRC16_MODBUS", b"123456789").expect("CRC"), 0x4b37);
        assert_eq!(
            compute("MD5", b"x").expect_err("未知算法").code,
            ErrorCode::PackInvalid
        );
    }

    #[test]
    fn byte_entry_matches_endian_none() {
        let _guard = test_registry_lock();
        assert_eq!(
            compute_bytes("CRC16_MODBUS", b"123456789", None).expect("CRC"),
            vec![0x4b, 0x37]
        );
        assert_eq!(source("SUM8"), Some(AlgorithmSource::Script));
        assert_eq!(
            compute_bytes("MD5", b"x", None).expect_err("未知算法").code,
            ErrorCode::PackInvalid
        );
    }
}
