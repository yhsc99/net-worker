//! 算法插件：Lua 脚本、清单与注册表接入。
//!
//! 目录结构 `data/algorithms/<id>/{manifest.json,main.lua}`。脚本只能通过
//! `params` 取参数，返回最终上线字节；沙箱与超时约束见 [`engine`]。
//! 六个默认算法以同样的脚本形式内嵌在 [`seeds`] 中，首次启动写入数据目录。

pub mod engine;
pub mod hash;
pub mod manage;
pub mod manifest;
pub mod params;
pub mod seeds;

pub use manage::{
    algorithms_root, create_algorithm, ensure_seed, list_algorithms, load_from, reload_from,
    remove_algorithm, restore_default_algorithms, test_algorithm, AlgorithmInfo, LoadReport,
    RestoreReport, TestReport, ALGORITHMS_DIR,
};
pub use manifest::{
    Manifest, ParamDecl, ParamSource, ParamType, ScriptAlgorithm, SkippedAlgorithm, ALLOWED_LIBS,
    MANIFEST_API_VERSION, MANIFEST_SCHEMA_VERSION, SYSTEM_ENDIAN_PARAM,
};
pub use params::{AlgorithmParams, ParamReadiness, ParamValue};
pub use seeds::{embedded_algorithms, restore_missing as restore_default_seeds, seed_if_empty};
