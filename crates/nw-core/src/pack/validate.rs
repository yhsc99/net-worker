//! 协议包校验。
//!
//! 覆盖 DESIGN 6.7 要求的结构、版本、引用完整性、偏移与长度、算法支持、
//! 正则可编译、条件树深度与文件大小；任一失败整包拒绝。

use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;

use crate::checksum;
use crate::error::{CoreError, ErrorCode};
use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
use crate::message::Direction;
use crate::pack::model::{
    condition_depth, guide_file_name, Condition, ConditionNode, ConditionOperator, ConditionType,
    Endian, ProtocolPack, ReplyAction, Rule, Template, PACK_KIND, SCHEMA_VERSION,
};
use crate::vars::{VariableDef, MAX_CONNECTION_VARIABLES};

/// 协议包文件大小上限（5 MiB）。
pub const MAX_PACK_BYTES: usize = 5 * 1024 * 1024;
/// 条件树深度上限。
pub const MAX_CONDITION_DEPTH: usize = 16;
/// 字段长度上限（1 MiB）。
pub const MAX_FIELD_BYTES: usize = 1_048_576;
/// 使用说明中用于标出未完成内容的显式占位标记。
const GUIDE_PLACEHOLDER_MARKERS: [&str; 3] = ["TODO", "待补充", "待填写"];

/// 校验协议包。
pub fn validate(pack: &ProtocolPack) -> Result<(), CoreError> {
    if pack.schema_version != SCHEMA_VERSION {
        return Err(invalid(
            "schemaVersion",
            format!("仅支持 {SCHEMA_VERSION}，实际 {}", pack.schema_version),
        ));
    }
    if pack.kind != PACK_KIND {
        return Err(invalid("kind", format!("kind 必须是 {PACK_KIND}")));
    }
    for (path, value) in [
        ("id", pack.id.as_str()),
        ("name", pack.name.as_str()),
        ("version", pack.version.as_str()),
        ("protocol", pack.protocol.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(invalid(path, format!("{path} 不能为空")));
        }
    }
    if pack.id.contains('/') || pack.id.contains('\\') || pack.id == "." || pack.id == ".." {
        return Err(invalid("id", "id 不能包含路径分隔符"));
    }
    let expected_guide = guide_file_name(&pack.id);
    if pack.guide != expected_guide {
        return Err(invalid(
            "guide",
            format!(
                "guide 必须是 <id>.md（即 {expected_guide}），实际 {}",
                pack.guide
            ),
        ));
    }
    if let Some(framing) = &pack.framing {
        crate::framing::create_framer(framing)
            .map_err(|error| invalid("framing", error.message))?;
    }
    if let Some(extractor) = &pack.command {
        if extractor.length == 0 || extractor.length > 8 {
            return Err(invalid("command.length", "命令码长度必须在 1..=8"));
        }
        if extractor.kind.width() != extractor.length {
            return Err(invalid(
                "command.length",
                format!(
                    "命令码长度 {} 与类型宽度 {} 不一致",
                    extractor.length,
                    extractor.kind.width()
                ),
            ));
        }
        let end = extractor
            .offset
            .checked_add(extractor.length)
            .ok_or_else(|| invalid("command.offset", "命令码区间溢出"))?;
        if end > MAX_FIELD_BYTES {
            return Err(invalid("command.offset", "命令码区间超过 1 MiB"));
        }
    }

    validate_commands(pack)?;
    validate_variables(pack)?;
    let mut checksum_names = validate_checksums("checksums", &pack.checksums, &pack.variables)?;
    validate_layouts(pack, &mut checksum_names)?;
    validate_templates(pack)?;
    validate_rules(pack, &checksum_names)?;
    validate_variable_references(pack)?;
    Ok(())
}

/// 收集不影响校验结果的提示。
///
/// 「每条连接填写」变量没有默认值、但被模板或规则引用时给出提示：
/// 连接未填就会发送失败。
pub fn warnings(pack: &ProtocolPack) -> Vec<String> {
    let referenced = referenced_variables(pack);
    let mut warnings: Vec<String> = pack
        .variables
        .iter()
        .filter(|variable| {
            variable.is_connection()
                && variable.default_text().is_none()
                && referenced.contains(&variable.name)
        })
        .map(|variable| {
            format!(
                "变量「{}」需要每条连接填写，协议包没有默认值；连接未填时发送会失败",
                variable.display_name()
            )
        })
        .collect();
    warnings.extend(rule_rx_field_warnings(pack));
    warnings
}

/// 收集使用说明中不阻断保存的提示。
///
/// 只识别明确的草稿占位标记，不按标题或关键词推断章节是否完整，
/// 避免误伤不同写法的正式说明。
pub fn guide_warnings(guide: &str) -> Vec<String> {
    let markers: Vec<&str> = GUIDE_PLACEHOLDER_MARKERS
        .into_iter()
        .filter(|marker| guide.contains(*marker))
        .collect();
    if markers.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "使用说明仍包含占位标记（{}），请补齐后再交付",
        markers.join("、")
    )]
}

/// 检查规则回复里引用的接收帧字段（`${rx.field:名称}`）能否由可匹配的接收布局提供。
fn rule_rx_field_warnings(pack: &ProtocolPack) -> Vec<String> {
    let rx_layouts: Vec<&Layout> = pack
        .layouts
        .iter()
        .filter(|layout| layout.matcher.direction != Some(Direction::Tx))
        .collect();
    let mut warnings = Vec::new();
    for rule in &pack.rules {
        if !rule.enabled {
            continue;
        }
        let mut fields = BTreeSet::new();
        if let Some(content) = rule.reply.content.as_deref() {
            collect_rx_fields_from_str(content, &mut fields);
        }
        if let Some(template_id) = rule.reply.template_id.as_deref() {
            if let Some(template) = pack.templates.iter().find(|item| item.id == template_id) {
                for value in template.values.values() {
                    collect_rx_fields(value, &mut fields);
                }
            }
        }
        if let Some(values) = &rule.reply.values {
            for value in values.values() {
                collect_rx_fields(value, &mut fields);
            }
        }
        if fields.is_empty() {
            continue;
        }
        let implied_code = implied_command_code(pack, &rule.matcher);
        let candidates: Vec<&Layout> = match implied_code.as_deref() {
            Some(code) => rx_layouts
                .iter()
                .copied()
                .filter(|layout| {
                    layout
                        .matcher
                        .command_code
                        .as_deref()
                        .map_or(true, |layout_code| layout_code == code)
                })
                .collect(),
            None => rx_layouts.clone(),
        };
        if candidates.is_empty() {
            let field_list = fields
                .iter()
                .map(|field| format!("${{rx.field:{field}}}"))
                .collect::<Vec<_>>()
                .join("、");
            match implied_code.as_deref() {
                Some(code) => warnings.push(format!(
                    "规则「{}」匹配命令码 {code}，但协议包没有对应的接收布局；回复引用的 {field_list} 运行期会失败（RULE_FAILED）",
                    rule.name
                )),
                None => warnings.push(format!(
                    "规则「{}」回复引用的接收字段 {field_list} 在协议包任何接收布局中都不存在，运行期会失败（RULE_FAILED）",
                    rule.name
                )),
            }
            continue;
        }
        for field in &fields {
            let providers: Vec<&Layout> = candidates
                .iter()
                .copied()
                .filter(|layout| layout_has_field(layout, field))
                .collect();
            if providers.is_empty() {
                warnings.push(format!(
                    "规则「{}」回复引用的接收字段「{field}」在可匹配的接收布局中都不存在，运行期会失败（RULE_FAILED）",
                    rule.name
                ));
            } else if providers.len() < candidates.len() {
                let missing = candidates
                    .iter()
                    .filter(|layout| !layout_has_field(layout, field))
                    .map(|layout| layout.name.as_str())
                    .collect::<Vec<_>>()
                    .join("、");
                warnings.push(format!(
                    "规则「{}」回复引用的接收字段「{field}」并非所有可匹配接收布局都提供（缺少：{missing}），匹配到这些布局时运行期会失败（RULE_FAILED）",
                    rule.name
                ));
            }
        }
    }
    warnings
}

/// 递归收集 JSON 值里的 `${rx.field:名称}`。
fn collect_rx_fields(value: &serde_json::Value, fields: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => collect_rx_fields_from_str(text, fields),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_rx_fields(item, fields);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                collect_rx_fields(item, fields);
            }
        }
        _ => {}
    }
}

/// 从文本中抽取 `${rx.field:名称}`，忽略字段名后的偏移后缀。
fn collect_rx_fields_from_str(text: &str, fields: &mut BTreeSet<String>) {
    const PREFIX: &str = "${rx.field:";
    let mut rest = text;
    while let Some(start) = rest.find(PREFIX) {
        let after = &rest[start + PREFIX.len()..];
        let Some(end) = after.find('}') else {
            break;
        };
        let raw = after[..end].trim();
        let name = raw.split(':').next().unwrap_or("").trim();
        if !name.is_empty() {
            fields.insert(name.to_string());
        }
        rest = &after[end + 1..];
    }
}

/// 布局（含嵌套字段与位域）是否提供指定字段。
fn layout_has_field(layout: &Layout, name: &str) -> bool {
    fn collect(fields: &[FieldSpec], name: &str) -> bool {
        for field in fields {
            if field.name == name {
                return true;
            }
            if let Some(bitfields) = &field.bitfields {
                if bitfields.iter().any(|bitfield| bitfield.name == name) {
                    return true;
                }
            }
            if let Some(children) = &field.fields {
                if collect(children, name) {
                    return true;
                }
            }
        }
        false
    }
    collect(&layout.fields, name)
}

/// 从规则条件里推断匹配的命令码；条件未显式比较命令码时返回 None。
fn implied_command_code(pack: &ProtocolPack, node: &ConditionNode) -> Option<String> {
    match node {
        ConditionNode::Leaf(condition) => leaf_implied_command(pack, condition),
        ConditionNode::All(children) => children
            .iter()
            .find_map(|child| implied_command_code(pack, child)),
        ConditionNode::Any(children) => {
            let mut codes = children.iter().map(|child| implied_command_code(pack, child));
            let first = codes.next()??;
            if codes.all(|code| code.as_deref() == Some(first.as_str())) {
                Some(first)
            } else {
                None
            }
        }
        ConditionNode::Not(_) => None,
    }
}

/// 单个叶子条件是否等价于“命令码等于某值”。
fn leaf_implied_command(pack: &ProtocolPack, condition: &Condition) -> Option<String> {
    if condition.kind != ConditionType::OffsetInt {
        return None;
    }
    if !matches!(condition.operator, None | Some(ConditionOperator::Eq)) {
        return None;
    }
    let extractor = pack.command.as_ref()?;
    let offset = condition.offset.unwrap_or(0);
    let bytes = condition.bytes.unwrap_or(1);
    if offset != extractor.offset || bytes != extractor.length {
        return None;
    }
    if bytes > 1 && condition.endian != Some(extractor.endian) {
        return None;
    }
    let value = match condition.value.as_ref()? {
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from)),
        serde_json::Value::String(text) => {
            let text = text.trim();
            if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                u128::from_str_radix(hex, 16)
                    .ok()
                    .and_then(|value| i128::try_from(value).ok())
            } else {
                text.parse::<i128>().ok()
            }
        }
        _ => None,
    }?;
    Some(value.to_string())
}

/// 校验协议包里的变量引用都已声明。
fn validate_variable_references(pack: &ProtocolPack) -> Result<(), CoreError> {
    let declared: BTreeSet<&str> = pack
        .variables
        .iter()
        .map(|variable| variable.name.as_str())
        .collect();
    for template in &pack.templates {
        for (field, value) in &template.values {
            for name in var_placeholders(value) {
                if !declared.contains(name.as_str()) {
                    return Err(invalid(
                        format!("templates.{}", template.id),
                        format!(
                            "模板「{}」的字段 {field} 引用了未声明的变量「{name}」",
                            template.name
                        ),
                    ));
                }
            }
        }
    }
    for rule in &pack.rules {
        if let Some(content) = rule.reply.content.as_deref() {
            for name in var_placeholders(&serde_json::Value::String(content.to_string())) {
                if !declared.contains(name.as_str()) {
                    return Err(invalid(
                        format!("rules.{}", rule.id),
                        format!(
                            "规则「{}」的回复内容引用了未声明的变量「{name}」",
                            rule.name
                        ),
                    ));
                }
            }
        }
        if let Some(values) = &rule.reply.values {
            for (field, value) in values {
                for name in var_placeholders(value) {
                    if !declared.contains(name.as_str()) {
                        return Err(invalid(
                            format!("rules.{}", rule.id),
                            format!(
                                "规则「{}」的回复字段 {field} 引用了未声明的变量「{name}」",
                                rule.name
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// 收集协议包内实际引用到的变量名。
fn referenced_variables(pack: &ProtocolPack) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for template in &pack.templates {
        for value in template.values.values() {
            names.extend(var_placeholders(value));
        }
    }
    for rule in &pack.rules {
        if let Some(content) = rule.reply.content.as_deref() {
            names.extend(var_placeholders(&serde_json::Value::String(
                content.to_string(),
            )));
        }
        if let Some(values) = &rule.reply.values {
            for value in values.values() {
                names.extend(var_placeholders(value));
            }
        }
    }
    for def in &pack.checksums {
        if let Some(params) = &def.params {
            names.extend(params.values().cloned());
        }
    }
    for layout in &pack.layouts {
        if let Some(defs) = &layout.checksums {
            for def in defs {
                if let Some(params) = &def.params {
                    names.extend(params.values().cloned());
                }
            }
        }
    }
    names
}

/// 抽取 JSON 字符串中的 `${var:名称}`。
fn var_placeholders(value: &serde_json::Value) -> Vec<String> {
    let Some(text) = value.as_str() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${var:") {
        let after = &rest[start + "${var:".len()..];
        let Some(end) = after.find('}') else {
            break;
        };
        let name = after[..end].trim();
        if !name.is_empty() {
            names.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    names
}

/// 解析并校验 JSON 字节；超过 5 MiB 直接拒绝。
pub fn validate_bytes(bytes: &[u8]) -> Result<ProtocolPack, CoreError> {
    if bytes.len() > MAX_PACK_BYTES {
        return Err(invalid(
            "",
            format!("协议包文件超过 5 MiB 上限（{} 字节）", bytes.len()),
        ));
    }
    let pack: ProtocolPack = serde_json::from_slice(bytes)
        .map_err(|error| invalid("", format!("协议包 JSON 解析失败：{error}")))?;
    validate(&pack)?;
    Ok(pack)
}

/// 旧包可能早于 `guide` 字段出现或值为空；读取文件时仅在内存中规范化为 `<id>.md`。
pub(crate) fn normalize_legacy_guide(pack: &mut ProtocolPack) {
    if pack.guide.trim().is_empty() && crate::pack::store::is_safe_pack_id(&pack.id) {
        pack.guide = guide_file_name(&pack.id);
    }
}

/// 读取并校验协议包文件。
pub fn validate_file(path: impl AsRef<Path>) -> Result<ProtocolPack, CoreError> {
    let path = path.as_ref();
    let metadata = std::fs::metadata(path).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("读取协议包文件失败：{error}"),
        )
    })?;
    if metadata.len() > MAX_PACK_BYTES as u64 {
        return Err(invalid(
            "",
            format!("协议包文件超过 5 MiB 上限（{} 字节）", metadata.len()),
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| {
        CoreError::new(
            ErrorCode::StorageFailed,
            format!("读取协议包文件失败：{error}"),
        )
    })?;
    if bytes.len() > MAX_PACK_BYTES {
        return Err(invalid(
            "",
            format!("协议包文件超过 5 MiB 上限（{} 字节）", bytes.len()),
        ));
    }
    let mut pack: ProtocolPack = serde_json::from_slice(&bytes)
        .map_err(|error| invalid("", format!("协议包 JSON 解析失败：{error}")))?;
    normalize_legacy_guide(&mut pack);
    validate(&pack)?;
    Ok(pack)
}

/// 校验协议包使用说明正文：trim 后非空即可，不设长度上限。
pub fn validate_guide_text(guide: &str) -> Result<(), CoreError> {
    if guide.trim().is_empty() {
        return Err(invalid("guide", "协议包使用说明正文不能为空"));
    }
    Ok(())
}

/// 校验协议包结构以及配套使用说明正文。
pub fn validate_with_guide(pack: &ProtocolPack, guide: &str) -> Result<(), CoreError> {
    validate(pack)?;
    validate_guide_text(guide)
}

/// 读取并校验协议包文件及其同目录说明文件。
///
/// `validate_file` 仍只做 JSON 结构校验；本函数在返回协议包的同时按
/// `pack.guide` 读取同目录说明，文件缺失或为空返回 `PACK_INVALID`。
pub fn validate_file_with_guide(
    path: impl AsRef<Path>,
) -> Result<(ProtocolPack, String), CoreError> {
    let path = path.as_ref();
    let pack = validate_file(path)?;
    let guide_path = path.with_file_name(&pack.guide);
    let guide = match std::fs::read_to_string(&guide_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(invalid(
                "guide",
                format!(
                    "协议包缺少配套说明文件：{}；请在协议包页补齐后保存，或重新导入同目录 JSON 与说明文件",
                    pack.guide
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
    validate_guide_text(&guide)?;
    Ok((pack, guide))
}

/// 校验命令字典。
fn validate_commands(pack: &ProtocolPack) -> Result<(), CoreError> {
    let mut codes = BTreeSet::new();
    for (index, command) in pack.commands.iter().enumerate() {
        let path = format!("commands[{index}]");
        if command.code.trim().is_empty() {
            return Err(invalid(format!("{path}.code"), "命令码不能为空"));
        }
        if command.name_zh.trim().is_empty() {
            return Err(invalid(format!("{path}.nameZh"), "命令名称不能为空"));
        }
        if !codes.insert(command.code.as_str()) {
            return Err(invalid(
                format!("{path}.code"),
                format!("命令码重复：{}", command.code),
            ));
        }
    }
    Ok(())
}

/// 校验协议包变量。
fn validate_variables(pack: &ProtocolPack) -> Result<(), CoreError> {
    let connection_count = pack.connection_variables().count();
    if connection_count > MAX_CONNECTION_VARIABLES {
        return Err(invalid(
            "variables",
            format!(
                "每条连接填写的变量最多 {MAX_CONNECTION_VARIABLES} 个，实际 {connection_count} 个"
            ),
        ));
    }
    let mut names = BTreeSet::new();
    for (index, variable) in pack.variables.iter().enumerate() {
        let path = format!("variables[{index}]");
        if variable.name.trim().is_empty() {
            return Err(invalid(format!("{path}.name"), "变量名不能为空"));
        }
        if !names.insert(variable.name.as_str()) {
            return Err(invalid(
                format!("{path}.name"),
                format!("变量名重复：{}", variable.name),
            ));
        }
        match variable.kind {
            crate::vars::VariableKind::Constant if variable.value.is_none() => {
                return Err(invalid(format!("{path}.value"), "常量变量必须提供 value"));
            }
            crate::vars::VariableKind::AutoSeq => {
                if let Some(wrap) = variable.wrap {
                    if wrap <= 0 {
                        return Err(invalid(format!("{path}.wrap"), "自增回绕上限必须大于 0"));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// 校验校验定义并返回名称集合。
fn validate_checksums(
    path: &str,
    defs: &[crate::checksum::ChecksumDef],
    variables: &[VariableDef],
) -> Result<BTreeSet<String>, CoreError> {
    let variable_names: BTreeSet<&str> = variables.iter().map(|item| item.name.as_str()).collect();
    let mut names = BTreeSet::new();
    for (index, def) in defs.iter().enumerate() {
        let item = format!("{path}[{index}]");
        if def.name.trim().is_empty() {
            return Err(invalid(format!("{item}.name"), "校验名不能为空"));
        }
        if !names.insert(def.name.clone()) {
            return Err(invalid(
                format!("{item}.name"),
                format!("校验名重复：{}", def.name),
            ));
        }
        let spec = checksum::registry::find(&def.algorithm).ok_or_else(|| {
            invalid(
                format!("{item}.algorithm"),
                format!("不支持的校验算法：{}", def.algorithm),
            )
        })?;
        let width = spec.width;
        if def.write_bytes != width {
            return Err(invalid(
                format!("{item}.writeBytes"),
                format!(
                    "算法 {} 结果为 {width} 字节，writeBytes 为 {}",
                    def.algorithm, def.write_bytes
                ),
            ));
        }
        let script = spec.script().ok_or_else(|| {
            invalid(
                format!("{item}.algorithm"),
                format!("脚本算法 {} 缺少元数据", def.algorithm),
            )
        })?;
        if !script.manifest.has_system_endian() && def.endian != Endian::None {
            return Err(invalid(
                format!("{item}.endian"),
                format!(
                    "脚本算法 {} 未声明 endian 系统参数，字节序必须为 NONE",
                    def.algorithm
                ),
            ));
        }
        let mapping = def.params.clone().unwrap_or_default();
        for (name, variable) in &mapping {
            let Some(decl) = script.manifest.param(name) else {
                return Err(invalid(
                    format!("{item}.params.{name}"),
                    format!("脚本算法 {} 未声明参数 {name}", def.algorithm),
                ));
            };
            if decl.source == crate::algo::ParamSource::System {
                return Err(invalid(
                    format!("{item}.params.{name}"),
                    format!(
                        "系统参数 {name} 由宿主提供，不得绑定协议包变量"
                    ),
                ));
            }
            if !variable_names.contains(variable.as_str()) {
                return Err(invalid(
                    format!("{item}.params.{name}"),
                    format!("参数 {name} 引用的变量不存在：{variable}"),
                ));
            }
        }
        for decl in script.manifest.variable_params() {
            if decl.required && !mapping.contains_key(&decl.name) {
                return Err(invalid(
                    format!("{item}.params.{}", decl.name),
                    format!("脚本算法 {} 缺少必填参数 {}", def.algorithm, decl.name),
                ));
            }
        }
        def.resolved_range(MAX_FIELD_BYTES)
            .map_err(|error| invalid(format!("{item}.range"), error.message))?;
        let write_offset = def
            .resolved_write_offset(MAX_FIELD_BYTES)
            .map_err(|error| invalid(format!("{item}.writeOffset"), error.message))?;
        if write_offset + def.write_bytes > MAX_FIELD_BYTES {
            return Err(invalid(
                format!("{item}.writeOffset"),
                "校验写入区间超过 1 MiB",
            ));
        }
    }
    Ok(names)
}

/// 校验布局与字段。
fn validate_layouts(
    pack: &ProtocolPack,
    checksum_names: &mut BTreeSet<String>,
) -> Result<(), CoreError> {
    let mut layout_ids = BTreeSet::new();
    for (index, layout) in pack.layouts.iter().enumerate() {
        let path = format!("layouts[{index}]");
        if layout.id.trim().is_empty() {
            return Err(invalid(format!("{path}.id"), "布局 ID 不能为空"));
        }
        if layout.name.trim().is_empty() {
            return Err(invalid(format!("{path}.name"), "布局名称不能为空"));
        }
        if !layout_ids.insert(layout.id.as_str()) {
            return Err(invalid(
                format!("{path}.id"),
                format!("布局 ID 重复：{}", layout.id),
            ));
        }
        validate_matcher(&format!("{path}.matcher"), &layout.matcher)?;
        let mut declared = BTreeSet::new();
        validate_fields(&format!("{path}.fields"), &layout.fields, &mut declared)?;
        if let Some(defs) = &layout.checksums {
            let names = validate_checksums(
                &format!("{path}.checksums"),
                defs,
                &pack.variables,
            )?;
            checksum_names.extend(names);
        }
    }
    Ok(())
}

/// 校验布局匹配条件。
fn validate_matcher(path: &str, matcher: &LayoutMatcher) -> Result<(), CoreError> {
    if let Some(prefix) = matcher.prefix_hex.as_deref() {
        crate::framing::decode_hex(prefix)
            .map_err(|reason| invalid(format!("{path}.prefixHex"), reason))?;
    }
    if let (Some(min), Some(max)) = (matcher.length_min, matcher.length_max) {
        if min > max {
            return Err(invalid(
                format!("{path}.lengthMin"),
                "帧长范围下限不能大于上限",
            ));
        }
    }
    for (key, value) in [
        ("lengthMin", matcher.length_min),
        ("lengthMax", matcher.length_max),
    ] {
        if value.is_some_and(|length| length > MAX_FIELD_BYTES) {
            return Err(invalid(format!("{path}.{key}"), "帧长范围超过 1 MiB"));
        }
    }
    if let Some(condition) = &matcher.offset_int {
        if condition.bytes == 0 || condition.bytes > 8 {
            return Err(invalid(
                format!("{path}.offsetInt.bytes"),
                "偏移整数长度必须在 1..=8",
            ));
        }
        let end = condition
            .offset
            .checked_add(condition.bytes)
            .ok_or_else(|| invalid(format!("{path}.offsetInt.offset"), "偏移区间溢出"))?;
        if end > MAX_FIELD_BYTES {
            return Err(invalid(
                format!("{path}.offsetInt.offset"),
                "偏移整数区间超过 1 MiB",
            ));
        }
    }
    Ok(())
}

/// 递归校验字段列表；`declared` 保存此前已声明、可供引用的字段名。
fn validate_fields(
    path: &str,
    fields: &[FieldSpec],
    declared: &mut BTreeSet<String>,
) -> Result<(), CoreError> {
    let mut local = BTreeSet::new();
    for (index, field) in fields.iter().enumerate() {
        let item = format!("{path}[{index}]");
        if field.name.trim().is_empty() {
            return Err(invalid(format!("{item}.name"), "字段名不能为空"));
        }
        if !local.insert(field.name.as_str()) {
            return Err(invalid(
                format!("{item}.name"),
                format!("同层字段名重复：{}", field.name),
            ));
        }
        if let Some(name) = field.length_from.as_deref() {
            if !declared.contains(name) {
                return Err(invalid(
                    format!("{item}.lengthFrom"),
                    format!("lengthFrom 引用的字段不存在或未在前面声明：{name}"),
                ));
            }
        }
        if let Some(name) = field.count_from.as_deref() {
            if !declared.contains(name) {
                return Err(invalid(
                    format!("{item}.countFrom"),
                    format!("countFrom 引用的字段不存在或未在前面声明：{name}"),
                ));
            }
        }
        validate_kind(&item, field)?;
        validate_offsets(&item, field)?;
        validate_auto_length(&item, field)?;
        match field.kind {
            FieldKind::BITFIELD => validate_bitfields(&item, field)?,
            FieldKind::REPEAT => {
                let children = field.fields.as_deref().unwrap_or(&[]);
                if children.is_empty() {
                    return Err(invalid(format!("{item}.fields"), "重复组必须包含子字段"));
                }
                validate_fields(&format!("{item}.fields"), children, declared)?;
            }
            _ => {}
        }
        declared.insert(field.name.clone());
    }
    Ok(())
}

/// 校验字段类型相关的长度约束。
fn validate_kind(path: &str, field: &FieldSpec) -> Result<(), CoreError> {
    match field.kind {
        FieldKind::BITFIELD => {
            let Some(length) = field.length else {
                return Err(invalid(format!("{path}.length"), "位域字段必须提供 length"));
            };
            if length == 0 || length > 8 {
                return Err(invalid(
                    format!("{path}.length"),
                    "位域字段长度必须在 1..=8",
                ));
            }
        }
        FieldKind::REPEAT => {
            if field.count_from.is_none() {
                return Err(invalid(
                    format!("{path}.countFrom"),
                    "重复组必须提供 countFrom",
                ));
            }
        }
        FieldKind::TimeBcd8 => {
            if field.length.is_some_and(|length| length != 8) {
                return Err(invalid(format!("{path}.length"), "TIME_BCD8 长度必须为 8"));
            }
        }
        FieldKind::TimeUnix => {
            if field
                .length
                .is_some_and(|length| length != 4 && length != 8)
            {
                return Err(invalid(
                    format!("{path}.length"),
                    "TIME_UNIX 长度只能为 4 或 8",
                ));
            }
        }
        kind if kind.is_integer() => {
            if let (Some(length), Some(width)) = (field.length, kind.integer_width()) {
                if length != width {
                    return Err(invalid(
                        format!("{path}.length"),
                        format!("{} 的长度必须为 {width}", type_name(kind)),
                    ));
                }
            }
        }
        _ => {
            let needs_length =
                !field.kind.is_text() || (field.length.is_none() && field.length_from.is_none());
            let has_length =
                field.length.is_some() || field.length_from.is_some() || field.rest == Some(true);
            if needs_length && !has_length {
                return Err(invalid(
                    format!("{path}.length"),
                    "字段缺少 length、lengthFrom 或 rest",
                ));
            }
        }
    }
    if let Some(length) = field.length {
        if length == 0 {
            return Err(invalid(format!("{path}.length"), "字段长度必须大于 0"));
        }
        if length > MAX_FIELD_BYTES {
            return Err(invalid(format!("{path}.length"), "字段长度超过 1 MiB"));
        }
    }
    Ok(())
}

/// 校验自动长度配置。
fn validate_auto_length(path: &str, field: &FieldSpec) -> Result<(), CoreError> {
    let Some(auto) = field.auto_length else {
        return Ok(());
    };
    if field.kind.integer_width().is_none() {
        return Err(invalid(
            format!("{path}.autoLength"),
            "自动长度字段必须是定长整数类型",
        ));
    }
    let limit = MAX_FIELD_BYTES as i64;
    if auto.adjust < -limit || auto.adjust > limit {
        return Err(invalid(
            format!("{path}.autoLength.adjust"),
            "自动长度调整值绝对值不能超过 1 MiB",
        ));
    }
    Ok(())
}

/// 校验偏移与长度的合法范围。
fn validate_offsets(path: &str, field: &FieldSpec) -> Result<(), CoreError> {
    if let Some(offset) = field.offset {
        if offset > MAX_FIELD_BYTES {
            return Err(invalid(format!("{path}.offset"), "字段偏移超过 1 MiB"));
        }
    }
    if let (Some(offset), Some(length)) = (field.offset, field.length) {
        let end = offset
            .checked_add(length)
            .ok_or_else(|| invalid(format!("{path}.offset"), "字段区间溢出"))?;
        if end > MAX_FIELD_BYTES {
            return Err(invalid(format!("{path}.offset"), "字段区间超过 1 MiB"));
        }
    }
    Ok(())
}

/// 校验位域定义。
fn validate_bitfields(path: &str, field: &FieldSpec) -> Result<(), CoreError> {
    let length = field.length.unwrap_or(0);
    let total_bits = length * 8;
    let bitfields = field.bitfields.as_deref().unwrap_or(&[]);
    if bitfields.is_empty() {
        return Err(invalid(
            format!("{path}.bitfields"),
            "位域字段必须提供 bitfields",
        ));
    }
    let mut names = BTreeSet::new();
    for (index, bitfield) in bitfields.iter().enumerate() {
        let item = format!("{path}.bitfields[{index}]");
        if bitfield.name.trim().is_empty() {
            return Err(invalid(format!("{item}.name"), "位域名不能为空"));
        }
        if !names.insert(bitfield.name.as_str()) {
            return Err(invalid(
                format!("{item}.name"),
                format!("位域名重复：{}", bitfield.name),
            ));
        }
        if bitfield.bit_length == 0 || bitfield.bit_length > 64 {
            return Err(invalid(format!("{item}.bitLength"), "位长度必须在 1..=64"));
        }
        let end = usize::from(bitfield.bit_offset) + usize::from(bitfield.bit_length);
        if end > total_bits {
            return Err(invalid(
                format!("{item}.bitOffset"),
                format!("位域超出字段 {total_bits} 位宽度"),
            ));
        }
    }
    Ok(())
}

/// 校验模板。
fn validate_templates(pack: &ProtocolPack) -> Result<(), CoreError> {
    let mut ids = BTreeSet::new();
    for (index, template) in pack.templates.iter().enumerate() {
        let path = format!("templates[{index}]");
        validate_template(pack, &path, template, &mut ids)?;
    }
    Ok(())
}

/// 校验单个模板。
fn validate_template(
    pack: &ProtocolPack,
    path: &str,
    template: &Template,
    ids: &mut BTreeSet<String>,
) -> Result<(), CoreError> {
    if template.id.trim().is_empty() {
        return Err(invalid(format!("{path}.id"), "模板 ID 不能为空"));
    }
    if template.name.trim().is_empty() {
        return Err(invalid(format!("{path}.name"), "模板名称不能为空"));
    }
    if !ids.insert(template.id.clone()) {
        return Err(invalid(
            format!("{path}.id"),
            format!("模板 ID 重复：{}", template.id),
        ));
    }
    if pack.find_layout(&template.layout_id).is_none() {
        return Err(invalid(
            format!("{path}.layoutId"),
            format!("模板引用的布局不存在：{}", template.layout_id),
        ));
    }
    Ok(())
}

/// 校验规则。
fn validate_rules(pack: &ProtocolPack, checksum_names: &BTreeSet<String>) -> Result<(), CoreError> {
    let mut ids = BTreeSet::new();
    for (index, rule) in pack.rules.iter().enumerate() {
        let path = format!("rules[{index}]");
        validate_rule(pack, &path, rule, checksum_names, &mut ids)?;
    }
    Ok(())
}

/// 校验单条规则。
fn validate_rule(
    pack: &ProtocolPack,
    path: &str,
    rule: &Rule,
    checksum_names: &BTreeSet<String>,
    ids: &mut BTreeSet<String>,
) -> Result<(), CoreError> {
    if rule.id.trim().is_empty() {
        return Err(invalid(format!("{path}.id"), "规则 ID 不能为空"));
    }
    if rule.name.trim().is_empty() {
        return Err(invalid(format!("{path}.name"), "规则名称不能为空"));
    }
    if !ids.insert(rule.id.clone()) {
        return Err(invalid(
            format!("{path}.id"),
            format!("规则 ID 重复：{}", rule.id),
        ));
    }
    if condition_depth(&rule.matcher) > MAX_CONDITION_DEPTH {
        return Err(invalid(
            format!("{path}.matcher"),
            format!("条件树深度超过 {MAX_CONDITION_DEPTH} 层上限"),
        ));
    }
    validate_condition(&format!("{path}.matcher"), &rule.matcher, 1, checksum_names)?;
    validate_reply(pack, &format!("{path}.reply"), &rule.reply, checksum_names)
}

/// 递归校验条件树。
fn validate_condition(
    path: &str,
    node: &ConditionNode,
    depth: usize,
    checksum_names: &BTreeSet<String>,
) -> Result<(), CoreError> {
    if depth > MAX_CONDITION_DEPTH {
        return Err(invalid(path, "条件树深度超限"));
    }
    match node {
        ConditionNode::All(children) | ConditionNode::Any(children) => {
            for (index, child) in children.iter().enumerate() {
                validate_condition(
                    &format!("{path}[{index}]"),
                    child,
                    depth + 1,
                    checksum_names,
                )?;
            }
            Ok(())
        }
        ConditionNode::Not(child) => {
            validate_condition(&format!("{path}.not"), child, depth + 1, checksum_names)
        }
        ConditionNode::Leaf(condition) => validate_leaf(path, condition, checksum_names),
    }
}

/// 校验叶子条件。
fn validate_leaf(
    path: &str,
    condition: &Condition,
    checksum_names: &BTreeSet<String>,
) -> Result<(), CoreError> {
    if let Some(bytes) = condition.bytes {
        if bytes == 0 || bytes > 8 {
            return Err(invalid(format!("{path}.bytes"), "条件字节数必须在 1..=8"));
        }
    }
    match condition.kind {
        ConditionType::Regex => {
            let pattern = condition
                .pattern
                .as_deref()
                .or_else(|| condition.value.as_ref().and_then(|value| value.as_str()))
                .ok_or_else(|| invalid(format!("{path}.pattern"), "正则条件缺少 pattern"))?;
            Regex::new(pattern).map_err(|error| {
                invalid(format!("{path}.pattern"), format!("正则不可编译：{error}"))
            })?;
        }
        ConditionType::ChecksumMatch => {
            let name = condition
                .checksum
                .as_deref()
                .or_else(|| condition.value.as_ref().and_then(|value| value.as_str()))
                .ok_or_else(|| invalid(format!("{path}.checksum"), "校验条件缺少 checksum"))?;
            if !checksum_names.contains(name) {
                return Err(invalid(
                    format!("{path}.checksum"),
                    format!("规则引用的校验不存在：{name}"),
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 校验回复动作。
fn validate_reply(
    pack: &ProtocolPack,
    path: &str,
    reply: &ReplyAction,
    checksum_names: &BTreeSet<String>,
) -> Result<(), CoreError> {
    match (&reply.content, &reply.template_id) {
        (Some(_), Some(_)) => return Err(invalid(path, "回复内容与模板 ID 只能二选一")),
        (None, None) => return Err(invalid(path, "回复内容或模板 ID 必须给出一个")),
        _ => {}
    }
    if let Some(template_id) = &reply.template_id {
        if pack.find_template(template_id).is_none() {
            return Err(invalid(
                format!("{path}.templateId"),
                format!("规则引用的模板不存在：{template_id}"),
            ));
        }
    }
    if let Some(content) = &reply.content {
        for name in checksum_placeholders(content) {
            if !checksum_names.contains(&name) {
                return Err(invalid(
                    format!("{path}.content"),
                    format!("回复内容引用的校验不存在：{name}"),
                ));
            }
        }
    }
    Ok(())
}

/// 抽取文本中的 `${checksum:名称}`。
fn checksum_placeholders(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${checksum:") {
        let after = &rest[start + "${checksum:".len()..];
        let Some(end) = after.find('}') else {
            break;
        };
        let name = &after[..end];
        if !name.is_empty() {
            names.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    names
}

/// 返回字段类型的展示名称。
fn type_name(kind: FieldKind) -> String {
    format!("{kind:?}")
}

/// 构造 `PACK_INVALID` 错误。
fn invalid(path: impl AsRef<str>, message: impl Into<String>) -> CoreError {
    let path = path.as_ref();
    CoreError::with_detail(
        ErrorCode::PackInvalid,
        message.into(),
        serde_json::json!({ "path": path }),
    )
}

/// 统计布局顶层字段数与含嵌套的总字段数。
pub fn layout_summary(layout: &Layout) -> (usize, usize) {
    let mut field_count = 0usize;
    let mut stack: Vec<&FieldSpec> = layout.fields.iter().collect();
    while let Some(field) = stack.pop() {
        field_count += 1;
        if let Some(children) = &field.fields {
            stack.extend(children.iter());
        }
    }
    (layout.fields.len(), field_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn valid_json() -> serde_json::Value {
        json!({
            "schemaVersion": "1.0",
            "kind": "net-worker-protocol-pack",
            "id": "demo",
            "name": "示例",
            "version": "1.0.0",
            "protocol": "DEMO",
            "guide": "demo.md",
            "command": { "offset": 0, "length": 1, "endian": "NONE", "kind": "U8" },
            "commands": [ { "code": "1", "nameZh": "命令" } ],
            "layouts": [
                {
                    "id": "main",
                    "name": "主布局",
                    "matcher": { "direction": "RX", "commandCode": "1" },
                    "fields": [
                        { "name": "commandCode", "nameZh": "命令码", "kind": "U8", "offset": 0, "length": 1 },
                        { "name": "payload", "nameZh": "负载", "kind": "HEX", "length": 1 }
                    ]
                }
            ],
            "templates": [ { "id": "t", "name": "模板", "layoutId": "main", "values": { "payload": "00" } } ],
            "variables": [ { "name": "seq", "kind": "AUTO_SEQ", "initial": 1, "wrap": 100 } ],
            "checksums": [ { "name": "sum", "algorithm": "SUM8", "rangeFrom": 0, "rangeTo": -2, "writeOffset": -1, "writeBytes": 1, "endian": "NONE" } ],
            "rules": [
                {
                    "id": "r",
                    "name": "规则",
                    "enabled": true,
                    "priority": 0,
                    "stopOnMatch": false,
                    "matcher": { "leaf": { "type": "PREFIX_HEX", "value": "01" } },
                    "reply": { "mode": "HEX", "content": "01${checksum:sum}", "target": "SOURCE", "delayMs": 0 }
                }
            ]
        })
    }

    fn validate_value(value: serde_json::Value) -> Result<ProtocolPack, CoreError> {
        validate_bytes(&serde_json::to_vec(&value).expect("序列化"))
    }

    #[test]
    fn valid_pack_passes() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = validate_value(valid_json()).expect("合法包");
        assert_eq!(pack.id, "demo");
        assert_eq!(pack.layouts.len(), 1);
        assert_eq!(pack.rules.len(), 1);
    }

    #[test]
    fn missing_required_field_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value.as_object_mut().expect("对象").remove("name");
        let error = validate_value(value).expect_err("缺少名称");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn template_missing_layout_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["templates"][0]["layoutId"] = json!("missing");
        let error = validate_value(value).expect_err("模板引用缺失");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn rule_missing_template_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["rules"][0]["reply"] = json!({
            "mode": "HEX",
            "templateId": "missing",
            "target": "SOURCE",
            "delayMs": 0
        });
        let error = validate_value(value).expect_err("规则引用缺失");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    fn connection_variable(name: &str, name_zh: &str, default: Option<&str>) -> serde_json::Value {
        json!({
            "name": name,
            "nameZh": name_zh,
            "kind": "CONNECTION",
            "value": default,
        })
    }

    #[test]
    fn variable_reference_requires_declaration() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["templates"][0]["values"]["payload"] = json!("${var:pileNo}");
        let error = validate_value(value).expect_err("未声明的变量应报错");
        assert_eq!(error.code, ErrorCode::PackInvalid);
        assert!(error.message.contains("pileNo"));
    }

    #[test]
    fn connection_variable_without_default_is_a_hint() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["variables"] = json!([connection_variable("pileNo", "枪号", Some("A1"))]);
        value["templates"][0]["values"]["payload"] = json!("${var:pileNo}");
        let pack = validate_value(value).expect("有默认值");
        assert!(warnings(&pack).is_empty());

        let mut no_default = valid_json();
        no_default["variables"] = json!([connection_variable("pileNo", "枪号", None)]);
        no_default["templates"][0]["values"]["payload"] = json!("${var:pileNo}");
        let pack = validate_value(no_default).expect("无默认值仍合法");
        let hints = warnings(&pack);
        assert_eq!(hints.len(), 1);
        assert!(hints[0].contains("枪号"));
        assert!(hints[0].contains("每条连接填写"));
    }

    #[test]
    fn rule_rx_field_missing_layout_field_is_a_hint() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["rules"][0]["matcher"] = json!({
            "leaf": {
                "type": "OFFSET_INT",
                "offset": 0,
                "bytes": 1,
                "endian": "NONE",
                "value": 1,
                "operator": "EQ"
            }
        });
        value["rules"][0]["reply"] = json!({
            "mode": "HEX",
            "content": "${rx.field:payload}",
            "target": "SOURCE",
            "delayMs": 0
        });
        let pack = validate_value(value.clone()).expect("合法包");
        assert!(warnings(&pack).is_empty(), "布局提供了 payload 字段");

        value["layouts"][0]["matcher"]["commandCode"] = json!("2");
        let pack = validate_value(value).expect("引用缺失仅提示");
        let hints = warnings(&pack);
        assert_eq!(hints.len(), 1);
        assert!(hints[0].contains("规则"));
        assert!(hints[0].contains("payload"));
        assert!(hints[0].contains("RULE_FAILED"));
    }

    #[test]
    fn too_many_connection_variables_are_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["variables"] = json!(
            (0..MAX_CONNECTION_VARIABLES + 1)
                .map(|index| connection_variable(&format!("var{index}"), "变量", None))
                .collect::<Vec<_>>()
        );
        assert!(validate_value(value)
            .expect_err("超上限")
            .message
            .contains("最多"));
    }

    #[test]
    fn old_variable_shape_round_trips_without_new_keys() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = validate_value(valid_json()).expect("旧包");
        let variables = serde_json::to_value(&pack).expect("序列化")["variables"].clone();
        assert!(variables[0].get("nameZh").is_none());
        assert!(variables[0].get("description").is_none());

        let mut with_new = serde_json::to_value(&pack).expect("序列化");
        with_new["variables"] = json!([connection_variable("pileNo", "枪号", None)]);
        with_new["variables"][0]["description"] = json!("设备枪号");
        let text = serde_json::to_string(&with_new).expect("JSON");
        let restored: ProtocolPack = serde_json::from_str(&text).expect("反序列化");
        assert_eq!(restored.variables.len(), 1);
        assert_eq!(restored.variables[0].name, "pileNo");
        assert_eq!(restored.variables[0].name_zh.as_deref(), Some("枪号"));
        assert_eq!(restored.variables[0].kind, crate::vars::VariableKind::Connection);
        let again = serde_json::to_string(&restored).expect("再序列化");
        let second: ProtocolPack = serde_json::from_str(&again).expect("再反序列化");
        assert_eq!(restored, second);
    }

    #[test]
    fn checksum_param_variable_binding_is_recognized() {
        let pack = {
            let mut pack = ProtocolPack::empty("p", "包");
            pack.variables.push(VariableDef {
                name: "secret".to_string(),
                name_zh: Some("密钥".to_string()),
                kind: crate::vars::VariableKind::Connection,
                value: None,
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            });
            pack.checksums.push(crate::checksum::ChecksumDef {
                name: "sum".to_string(),
                algorithm: "SUM8".to_string(),
                range_from: 0,
                range_to: -2,
                write_offset: -1,
                write_bytes: 1,
                endian: Endian::None,
                params: Some(BTreeMap::from([(
                    "key".to_string(),
                    "secret".to_string(),
                )])),
            });
            pack
        };
        let referenced = referenced_variables(&pack);
        assert!(referenced.contains("secret"));
    }

    #[test]
    fn oversized_file_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let bytes = vec![b' '; MAX_PACK_BYTES + 1];
        let error = validate_bytes(&bytes).expect_err("超大文件");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn unsupported_algorithm_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["checksums"][0]["algorithm"] = json!("MD5");
        let error = validate_value(value).expect_err("未知算法");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn guide_field_must_match_id_file_name() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["guide"] = json!("other.md");
        let error = validate_value(value).expect_err("guide 字段错误");
        assert_eq!(error.code, ErrorCode::PackInvalid);
        assert!(error.message.contains("demo.md"));

        let mut missing = valid_json();
        missing.as_object_mut().expect("对象").remove("guide");
        let error = validate_value(missing).expect_err("缺少 guide 字段");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn empty_guide_text_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = validate_value(valid_json()).expect("合法包");
        for text in ["", "   ", "\n\t "] {
            let error = validate_with_guide(&pack, text).expect_err("空说明");
            assert_eq!(error.code, ErrorCode::PackInvalid);
        }
        validate_with_guide(&pack, "# 说明\n正文").expect("非空说明通过");
    }

    #[test]
    fn guide_placeholder_markers_only_produce_non_blocking_warnings() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = validate_value(valid_json()).expect("合法包");
        let draft = "# 说明\n\n- 变量填写方式：待补充。\n";
        validate_with_guide(&pack, draft).expect("占位说明仍不阻断校验");
        let warnings = guide_warnings(draft);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("待补充"));

        assert!(guide_warnings("# 说明\n\n不得留空或写占位符。").is_empty());
        assert!(guide_warnings("# 说明\n\n- TODO: 补充调用示例\n")[0].contains("TODO"));
    }

    #[test]
    fn validate_file_with_guide_requires_and_reads_markdown() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = std::env::temp_dir().join(format!(
            "nw-pack-guide-file-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建临时目录");
        let json_path = root.join("demo.nwpkg.json");
        std::fs::write(
            &json_path,
            serde_json::to_vec(&valid_json()).expect("序列化"),
        )
        .expect("写入协议包");

        let error = validate_file_with_guide(&json_path).expect_err("缺少说明文件");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        let md_path = root.join("demo.md");
        std::fs::write(&md_path, "   \n").expect("写入空说明");
        let error = validate_file_with_guide(&json_path).expect_err("空说明文件");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        std::fs::write(&md_path, "# 示例使用说明\n\n正文内容").expect("写入说明");
        let (pack, guide) = validate_file_with_guide(&json_path).expect("校验通过");
        assert_eq!(pack.id, "demo");
        assert_eq!(guide, "# 示例使用说明\n\n正文内容");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_file_with_guide_normalizes_legacy_missing_guide_in_memory() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let root = std::env::temp_dir().join(format!(
            "nw-pack-legacy-guide-file-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("创建临时目录");
        let mut value = valid_json();
        value
            .as_object_mut()
            .expect("协议包对象")
            .remove("guide");
        let json_path = root.join("demo.nwpkg.json");
        let original = serde_json::to_vec_pretty(&value).expect("序列化旧包");
        std::fs::write(&json_path, &original).expect("写入旧包");
        std::fs::write(root.join("demo.md"), "# 旧包说明\n\n正文").expect("写入说明");

        let (pack, guide) = validate_file_with_guide(&json_path).expect("旧包文件校验通过");
        assert_eq!(pack.guide, "demo.md");
        assert_eq!(guide, "# 旧包说明\n\n正文");
        assert_eq!(
            std::fs::read(&json_path).expect("读取旧包文件"),
            original,
            "只读校验不应改写旧包文件"
        );

        let mut invalid = value;
        invalid["guide"] = json!("other.md");
        std::fs::write(
            &json_path,
            serde_json::to_vec_pretty(&invalid).expect("序列化错误 guide"),
        )
        .expect("写入错误 guide");
        let error = validate_file_with_guide(&json_path).expect_err("错误 guide 仍应失败");
        assert_eq!(error.code, ErrorCode::PackInvalid);
        assert!(error.message.contains("demo.md"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn very_long_guide_text_is_accepted_without_truncation() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = validate_value(valid_json()).expect("合法包");
        let long = format!("# 长说明\n{}", "说明内容".repeat(50_000));
        assert!(long.chars().count() > 200_000);
        validate_with_guide(&pack, &long).expect("长说明通过");
        assert_eq!(long.chars().count(), 6 + 4 * 50_000);
    }

    #[test]
    fn auto_length_must_be_integer_and_bounded() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["layouts"][0]["fields"][0]["autoLength"] =
            json!({ "includeSelf": true, "adjust": -2 });
        validate_value(value).expect("整数字段可以自动计算长度");

        let mut value = valid_json();
        value["layouts"][0]["fields"][1]["autoLength"] = json!({ "adjust": 0 });
        let error = validate_value(value).expect_err("非整数字段");
        assert_eq!(error.code, ErrorCode::PackInvalid);

        let mut value = valid_json();
        value["layouts"][0]["fields"][0]["autoLength"] =
            json!({ "adjust": MAX_FIELD_BYTES as i64 + 1 });
        let error = validate_value(value).expect_err("调整值超限");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn forward_length_reference_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["layouts"][0]["fields"][1] = json!({
            "name": "payload",
            "nameZh": "负载",
            "kind": "HEX",
            "lengthFrom": "later"
        });
        value["layouts"][0]["fields"]
            .as_array_mut()
            .expect("字段")
            .push(json!({
                "name": "later",
                "nameZh": "后置",
                "kind": "U8",
                "length": 1
            }));
        let error = validate_value(value).expect_err("前向引用");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn deep_condition_tree_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut node = json!({ "leaf": { "type": "PREFIX_HEX", "value": "01" } });
        for _ in 0..MAX_CONDITION_DEPTH {
            node = json!({ "not": node });
        }
        let mut value = valid_json();
        value["rules"][0]["matcher"] = node;
        let error = validate_value(value).expect_err("深度超限");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn invalid_regex_is_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["rules"][0]["matcher"] = json!({ "leaf": { "type": "REGEX", "pattern": "[" } });
        let error = validate_value(value).expect_err("正则非法");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }

    #[test]
    fn checksum_placeholder_must_exist() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut value = valid_json();
        value["rules"][0]["reply"]["content"] = json!("${checksum:missing}");
        let error = validate_value(value).expect_err("校验引用缺失");
        assert_eq!(error.code, ErrorCode::PackInvalid);
    }
}
