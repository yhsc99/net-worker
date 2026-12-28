//! 协议包模型、校验、存储与命令字典。
//!
//! 模块边界与 DESIGN 第 4 节一致：`model` 定义协议包结构，`validate`
//! 负责导入前校验，`store` 负责 `data/packs/` 原子读写，`command` 负责
//! 命令码提取与字典查询。

pub mod builtin;
pub mod command;
pub mod model;
pub mod store;
pub mod suggest;
pub mod validate;

pub use builtin::{
    demo_pack, demo_pack_guide, ensure_builtin, DEMO_PACK_ID, DEMO_PACK_JSON,
};
pub use command::{command_name, extract_command, find as find_command_def};
pub use model::{
    guide_file_name, template_infos, CommandDef, CommandExtractor, Condition, ConditionNode,
    ConditionOperator, ConditionType, Endian, IntKind, PackConnectionDefaults, ProtocolPack,
    ReplyAction, ReplyTarget, Rule, Template, TemplateInfo, PACK_KIND, SCHEMA_VERSION,
};
pub use store::{ConflictPolicy, PackStore, PackSummary};
pub use suggest::{
    suggest_from_samples, MatchedCommand, SampleCommand, SampleFrame, SuggestHints, SuggestOutcome,
    SuggestRequest,
};
pub use validate::{
    guide_warnings, validate, validate_bytes, validate_file, validate_file_with_guide,
    validate_guide_text, validate_with_guide, warnings,
};

pub use crate::checksum::ChecksumDef;
pub use crate::layout::{FieldKind, FieldSpec, Layout, LayoutMatcher};
pub use crate::vars::{VariableDef, VariableKind};
