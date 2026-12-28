//! 协议包数据模型。
//!
//! 字段名与 DESIGN 6.7 保持一致；JSON 使用 `camelCase`，枚举使用
//! `SCREAMING_SNAKE_CASE`。布局、校验与变量定义分别复用 `layout`、
//! `checksum`、`vars` 模块的公共类型，避免重复定义。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::checksum::ChecksumDef;
use crate::layout::Layout;
use crate::message::{Direction, SendMode};
use crate::vars::VariableDef;

/// 协议包文件格式版本。
pub const SCHEMA_VERSION: &str = "1.0";
/// 协议包类型标识。
pub const PACK_KIND: &str = "net-worker-protocol-pack";

/// 字节序；`NONE` 表示算法本身与字节序无关，多字节输出按大端处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Endian {
    /// 与字节序无关。
    #[default]
    None,
    /// 小端。
    Le,
    /// 大端。
    Be,
}

impl Endian {
    /// 按字节序读取 1..=8 字节无符号整数；空或超长返回 `None`。
    pub fn read_u64(self, bytes: &[u8]) -> Option<u64> {
        if bytes.is_empty() || bytes.len() > 8 {
            return None;
        }
        let mut value = 0u64;
        match self {
            Self::Le => {
                for (index, byte) in bytes.iter().enumerate() {
                    value |= u64::from(*byte) << (index * 8);
                }
            }
            Self::Be | Self::None => {
                for byte in bytes {
                    value = (value << 8) | u64::from(*byte);
                }
            }
        }
        Some(value)
    }

    /// 按字节序把无符号整数编码为指定宽度；宽度为 0 或超过 8 返回空。
    pub fn write_u64(self, value: u64, width: usize) -> Vec<u8> {
        if width == 0 || width > 8 {
            return Vec::new();
        }
        let be = value.to_be_bytes();
        let le = value.to_le_bytes();
        match self {
            Self::Le => le[..width].to_vec(),
            Self::Be | Self::None => be[8 - width..].to_vec(),
        }
    }
}

/// 命令码整数类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IntKind {
    /// 1 字节无符号。
    U8,
    /// 2 字节无符号。
    U16,
    /// 4 字节无符号。
    U32,
    /// 8 字节无符号。
    U64,
}

impl IntKind {
    /// 返回该类型的字节宽度。
    pub const fn width(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::U32 => 4,
            Self::U64 => 8,
        }
    }
}

/// 协议包。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolPack {
    /// 格式版本，当前为 `1.0`。
    pub schema_version: String,
    /// 固定为 `net-worker-protocol-pack`。
    pub kind: String,
    /// 协议包 ID，同时用作文件名。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 协议包版本。
    pub version: String,
    /// 协议名，仅作标识。
    pub protocol: String,
    /// 说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 使用说明文件名，固定为 `<id>.md`，与协议包同目录单独存放。
    #[serde(default)]
    pub guide: String,
    /// 连接默认值。
    #[serde(default)]
    pub connection: Option<PackConnectionDefaults>,
    /// 分帧配置。
    #[serde(default)]
    pub framing: Option<crate::framing::FramingConfig>,
    /// 命令码提取器。
    #[serde(default)]
    pub command: Option<CommandExtractor>,
    /// 命令字典。
    #[serde(default)]
    pub commands: Vec<CommandDef>,
    /// 布局列表。
    #[serde(default)]
    pub layouts: Vec<Layout>,
    /// 发送模板。
    #[serde(default)]
    pub templates: Vec<Template>,
    /// 协议包变量。
    #[serde(default)]
    pub variables: Vec<VariableDef>,
    /// 校验定义。
    #[serde(default)]
    pub checksums: Vec<ChecksumDef>,
    /// 自动回复规则。
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// 自定义元数据。
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

impl ProtocolPack {
    /// 构造一个只含必填字段的空协议包。
    pub fn empty(id: impl Into<String>, name: impl Into<String>) -> Self {
        let id = id.into();
        let guide = guide_file_name(&id);
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            kind: PACK_KIND.to_string(),
            id,
            name: name.into(),
            version: "1.0.0".to_string(),
            protocol: "CUSTOM".to_string(),
            description: None,
            guide,
            connection: None,
            framing: None,
            command: None,
            commands: Vec::new(),
            layouts: Vec::new(),
            templates: Vec::new(),
            variables: Vec::new(),
            checksums: Vec::new(),
            rules: Vec::new(),
            metadata: Map::new(),
        }
    }

    /// 按 ID 查找命令定义。
    pub fn find_command(&self, code: &str) -> Option<&CommandDef> {
        self.commands.iter().find(|command| command.code == code)
    }

    /// 按 ID 查找布局。
    pub fn find_layout(&self, layout_id: &str) -> Option<&Layout> {
        self.layouts.iter().find(|layout| layout.id == layout_id)
    }

    /// 按 ID 查找模板。
    pub fn find_template(&self, template_id: &str) -> Option<&Template> {
        self.templates
            .iter()
            .find(|template| template.id == template_id)
    }

    /// 按名称查找变量定义。
    pub fn find_variable(&self, name: &str) -> Option<&VariableDef> {
        self.variables.iter().find(|variable| variable.name == name)
    }

    /// 遍历需要每条连接填写的变量。
    pub fn connection_variables(&self) -> impl Iterator<Item = &VariableDef> {
        self.variables.iter().filter(|variable| variable.is_connection())
    }

    /// 遍历指定连接角色可填写的变量；角色未知时保留全部「每条连接填写」变量。
    pub fn connection_variables_for(
        &self,
        role: Option<crate::vars::ConnectionRole>,
    ) -> impl Iterator<Item = &VariableDef> {
        self.connection_variables()
            .filter(move |variable| variable.applies_to_role(role))
    }
}

/// 返回协议包使用说明的固定文件名 `<packId>.md`。
pub fn guide_file_name(pack_id: &str) -> String {
    format!("{pack_id}.md")
}

/// 协议包携带的连接默认值。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackConnectionDefaults {
    /// 默认协议。
    #[serde(default)]
    pub protocol: Option<String>,
    /// 默认协议参数。
    #[serde(default)]
    pub params: Map<String, Value>,
    /// 默认发送方式。
    #[serde(default)]
    pub default_send_mode: Option<SendMode>,
}

/// 从帧中提取命令码。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandExtractor {
    /// 命令码起始偏移。
    pub offset: usize,
    /// 命令码字节数。
    pub length: usize,
    /// 字节序。
    pub endian: Endian,
    /// 整数类型。
    pub kind: IntKind,
}

/// 命令字典项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandDef {
    /// 命令码文本，按十进制字符串保存。
    pub code: String,
    /// 中文名称。
    pub name_zh: String,
    /// 英文名称。
    #[serde(default)]
    pub name_en: Option<String>,
    /// 方向。
    #[serde(default)]
    pub direction: Option<Direction>,
}

/// 发送模板。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    /// 模板 ID。
    pub id: String,
    /// 模板名称。
    pub name: String,
    /// 关联布局 ID。
    pub layout_id: String,
    /// 预置字段取值。
    #[serde(default)]
    pub values: Map<String, Value>,
}

/// 模板信息；在模板字段基础上追加接收帧依赖标记。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateInfo {
    /// 模板 ID。
    pub id: String,
    /// 模板名称。
    pub name: String,
    /// 关联布局 ID。
    pub layout_id: String,
    /// 预置字段取值。
    pub values: Map<String, Value>,
    /// 是否引用了 `${rx.*}` 接收帧占位符；为 `true` 时只能用于规则回复。
    pub requires_rx: bool,
}

impl Template {
    /// 模板取值是否引用了 `${rx.*}` 接收帧占位符。
    pub fn requires_rx(&self) -> bool {
        self.values.values().any(value_requires_rx)
    }
}

/// 递归判断取值中是否包含 `${rx.*}` 接收帧占位符。
fn value_requires_rx(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("${rx."),
        Value::Array(items) => items.iter().any(value_requires_rx),
        Value::Object(map) => map.values().any(value_requires_rx),
        _ => false,
    }
}

/// 返回协议包内全部模板信息（含 `requiresRx`）。
pub fn template_infos(pack: &ProtocolPack) -> Vec<TemplateInfo> {
    pack.templates
        .iter()
        .map(|template| TemplateInfo {
            id: template.id.clone(),
            name: template.name.clone(),
            layout_id: template.layout_id.clone(),
            values: template.values.clone(),
            requires_rx: template.requires_rx(),
        })
        .collect()
}

/// 规则。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// 规则 ID。
    pub id: String,
    /// 规则名称。
    pub name: String,
    /// 是否启用。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 优先级，升序执行。
    #[serde(default)]
    pub priority: i32,
    /// 命中后是否停止后续规则。
    #[serde(default)]
    pub stop_on_match: bool,
    /// 条件树。
    pub matcher: ConditionNode,
    /// 回复动作。
    pub reply: ReplyAction,
}

/// 条件树节点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConditionNode {
    /// 全部子条件成立。
    #[serde(rename = "all")]
    All(Vec<ConditionNode>),
    /// 任一子条件成立。
    #[serde(rename = "any")]
    Any(Vec<ConditionNode>),
    /// 子条件不成立。
    #[serde(rename = "not")]
    Not(Box<ConditionNode>),
    /// 叶子条件。
    #[serde(rename = "leaf")]
    Leaf(Condition),
}

/// 叶子条件。
///
/// `type` 取值见 DESIGN 6.10；不同条件类型使用同一组可空字段表达参数，
/// 未使用的字段保持 `None`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    /// 条件类型。
    #[serde(rename = "type")]
    pub kind: ConditionType,
    /// 比较运算符。
    #[serde(default)]
    pub operator: Option<ConditionOperator>,
    /// 比较值：HEX 文本、整数或正则文本。
    #[serde(default)]
    pub value: Option<Value>,
    /// 偏移。
    #[serde(default)]
    pub offset: Option<usize>,
    /// 字节数。
    #[serde(default)]
    pub bytes: Option<usize>,
    /// 字节序。
    #[serde(default)]
    pub endian: Option<Endian>,
    /// 掩码。
    #[serde(default)]
    pub mask: Option<i64>,
    /// 长度下限。
    #[serde(default)]
    pub min: Option<i64>,
    /// 长度上限。
    #[serde(default)]
    pub max: Option<i64>,
    /// 正则文本。
    #[serde(default)]
    pub pattern: Option<String>,
    /// 校验名称。
    #[serde(default)]
    pub checksum: Option<String>,
    /// 其他条件参数。
    #[serde(default, flatten)]
    pub extra: Map<String, Value>,
}

/// 条件类型，取值与 DESIGN 6.10 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConditionType {
    /// HEX 前缀。
    PrefixHex,
    /// HEX 后缀。
    SuffixHex,
    /// HEX 包含。
    ContainsHex,
    /// HEX 精确匹配。
    ExactHex,
    /// 偏移整数比较。
    OffsetInt,
    /// 掩码比较。
    MaskEq,
    /// 长度范围。
    LengthRange,
    /// 正则匹配。
    Regex,
    /// 来源地址段。
    SourceCidr,
    /// 校验值匹配。
    ChecksumMatch,
}

/// 条件运算符，取值与 DESIGN 6.10 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConditionOperator {
    /// 等于。
    Eq,
    /// 不等于。
    Ne,
    /// 大于。
    Gt,
    /// 大于等于。
    Gte,
    /// 小于。
    Lt,
    /// 小于等于。
    Lte,
    /// 包含。
    Contains,
    /// 存在。
    Exists,
}

/// 回复动作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyAction {
    /// 回复内容编码方式。
    #[serde(default)]
    pub mode: SendMode,
    /// 回复内容，可含变量与校验占位符；与 `templateId` 二选一。
    #[serde(default)]
    pub content: Option<String>,
    /// 模板 ID；与 `content` 二选一。
    #[serde(default)]
    pub template_id: Option<String>,
    /// 模板取值。
    #[serde(default)]
    pub values: Option<Map<String, Value>>,
    /// 发送目标。
    #[serde(default)]
    pub target: ReplyTarget,
    /// 延迟毫秒数。
    #[serde(default)]
    pub delay_ms: u64,
}

/// 回复目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReplyTarget {
    /// 回复来源 peer。
    Source,
    /// 广播所有 peer。
    All,
    /// 使用连接默认目标。
    #[default]
    Default,
}

/// 内置布尔默认值。
fn default_true() -> bool {
    true
}

/// 规则条件树深度统计辅助：返回该节点及其子树的最大深度（根为 1）。
pub fn condition_depth(node: &ConditionNode) -> usize {
    match node {
        ConditionNode::All(children) | ConditionNode::Any(children) => {
            1 + children.iter().map(condition_depth).max().unwrap_or(0)
        }
        ConditionNode::Not(child) => 1 + condition_depth(child),
        ConditionNode::Leaf(_) => 1,
    }
}

/// 枚举映射：原始值文本到含义。
pub type EnumMap = BTreeMap<String, String>;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn template(id: &str, values: Map<String, Value>) -> Template {
        Template {
            id: id.to_string(),
            name: id.to_string(),
            layout_id: "main".to_string(),
            values,
        }
    }

    #[test]
    fn template_infos_detects_direct_rx_reference() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.templates
            .push(template("t", Map::from_iter([("status".to_string(), json!("${rx.u8:0}"))])));
        let infos = template_infos(&pack);
        assert_eq!(infos.len(), 1);
        assert!(infos[0].requires_rx);
        let value = serde_json::to_value(&infos[0]).expect("序列化模板信息");
        assert_eq!(value["layoutId"], "main");
        assert_eq!(value["requiresRx"], true);
    }

    #[test]
    fn template_infos_detects_nested_rx_reference() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.templates.push(template(
            "nested",
            Map::from_iter([(
                "payload".to_string(),
                json!({"items": [{"text": "值-${rx.field:temp}"}]}),
            )]),
        ));
        let infos = template_infos(&pack);
        assert!(infos[0].requires_rx);
    }

    #[test]
    fn template_infos_ignores_non_rx_placeholders() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.templates.push(template(
            "plain",
            Map::from_iter([
                ("a".to_string(), json!("${var:x}")),
                ("b".to_string(), json!("${datetime}")),
                ("c".to_string(), json!(["rx.u8:0", "${var:rx.u8:0}"])),
            ]),
        ));
        let infos = template_infos(&pack);
        assert!(!infos[0].requires_rx);
    }

    #[test]
    fn template_infos_returns_empty_without_templates() {
        let pack = ProtocolPack::empty("p", "包");
        assert!(template_infos(&pack).is_empty());
    }
}
