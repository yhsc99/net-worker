//! 报文组装。
//!
//! 按 DESIGN 9 的语义：取值优先级为显式入参 > 模板默认值 > 字段缺省值；
//! 先解析变量，再校验类型与长度，最后计算并写入校验，返回 `dataHex`、
//! `size` 与回读拆解结果。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use crate::checksum::{self, ChecksumDef};
use crate::error::{CoreError, ErrorCode};
use crate::framing::{decode_hex, encode_hex};
use crate::layout::model::{BitfieldSpec, FieldKind, FieldSpec, Layout};
use crate::layout::parse::{self, MAX_REPEAT_COUNT};
use crate::message::{ParseStatus, ParsedFrame, SendMode};
use crate::pack::command;
use crate::pack::model::{ProtocolPack, Template};
use crate::vars::{
    contains_checksum_placeholder, local_datetime_parts, render_content_parts, resolve,
    ConnVarContext, ResolveContext, RxContext, VarRuntime, VariableDef,
};

/// 组装入参。
#[derive(Debug, Clone, Copy, Default)]
pub struct BuildOptions<'a> {
    /// 布局 ID；给出模板时可缺省。
    pub layout_id: Option<&'a str>,
    /// 模板 ID；与 `layout_id` 至少给出一个。
    pub template_id: Option<&'a str>,
    /// 字段显式取值。
    pub values: Option<&'a Map<String, Value>>,
    /// 协议包变量输入值。
    pub variable_values: Option<&'a BTreeMap<String, Value>>,
    /// 连接级变量：名称 → 文本值；缺省表示没有连接上下文。
    pub conn_vars: Option<&'a BTreeMap<String, String>>,
    /// 当前连接名称，用于连接变量缺失时的错误提示。
    pub connection_name: Option<&'a str>,
    /// 缺失的定长 HEX 字段按目标长度补零并产出提示；默认 `false` 保持严格校验。
    pub zero_fill_missing: bool,
}

/// 组装结果。
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltFrame {
    /// 小写 HEX 报文。
    pub data_hex: String,
    /// 字节数。
    pub size: usize,
    /// 回读拆解结果。
    pub parse: ParsedFrame,
    /// 自检提示。
    pub warnings: Vec<String>,
}

/// 组装报文。
///
/// 参数：`pack` 提供布局、模板与变量；`options` 指定布局/模板与取值；
/// `rx` 用于 `${rx.*}`；`runtime` 保存自增变量与内置序号状态。
/// 非法取值、未知模板、变量或校验引用均返回 `BUILD_FAILED`。
pub fn build_frame(
    pack: &ProtocolPack,
    options: &BuildOptions<'_>,
    rx: Option<&RxContext>,
    runtime: &mut VarRuntime,
) -> Result<BuiltFrame, CoreError> {
    let mut context = BuildErrorContext {
        template_id: options.template_id.map(str::to_string),
        layout_id: options.layout_id.map(str::to_string),
        ..BuildErrorContext::default()
    };
    build_frame_with_context(pack, options, rx, runtime, &mut context)
        .map_err(|error| attach_build_context(error, &context))
}

/// 组装错误上下文，随 `BUILD_FAILED` 的 `detail` 返回。
#[derive(Debug, Default, Clone)]
struct BuildErrorContext {
    template_id: Option<String>,
    layout_id: Option<String>,
    field: Option<String>,
    expected_length: Option<usize>,
    actual_length: Option<usize>,
}

/// 实际组装流程；失败时由调用方补充上下文。
fn build_frame_with_context(
    pack: &ProtocolPack,
    options: &BuildOptions<'_>,
    rx: Option<&RxContext>,
    runtime: &mut VarRuntime,
    context: &mut BuildErrorContext,
) -> Result<BuiltFrame, CoreError> {
    let template = match options.template_id {
        Some(id) => Some(
            pack.find_template(id)
                .ok_or_else(|| build_failed(format!("模板不存在：{id}")))?,
        ),
        None => None,
    };
    if let Some(template) = template {
        context.template_id = Some(template.id.clone());
    }
    let layout_id = match (options.layout_id, template) {
        (Some(layout_id), Some(template)) if template.layout_id != layout_id => {
            return Err(build_failed(format!(
                "模板 {} 关联布局 {}，与入参布局 {layout_id} 不一致",
                template.id, template.layout_id
            )));
        }
        (Some(layout_id), _) => layout_id,
        (None, Some(template)) => template.layout_id.as_str(),
        (None, None) => {
            return Err(build_failed("组装需要 layoutId 或 templateId"));
        }
    };
    context.layout_id = Some(layout_id.to_string());
    let layout = pack
        .find_layout(layout_id)
        .ok_or_else(|| build_failed(format!("布局不存在：{layout_id}")))?;

    let mut values = Map::new();
    if let Some(template) = template {
        merge_values(&mut values, &template.values);
    }
    if let Some(explicit) = options.values {
        merge_values(&mut values, explicit);
    }

    let checksums: &[ChecksumDef] = layout.checksums.as_deref().unwrap_or(&pack.checksums);
    let empty_variables = BTreeMap::new();
    let variable_values = options.variable_values.unwrap_or(&empty_variables);

    let mut builder = FrameBuilder {
        variables: &pack.variables,
        checksums,
        variable_values,
        conn_vars: options.conn_vars,
        connection_name: options.connection_name,
        zero_fill_missing: options.zero_fill_missing,
        runtime,
        rx,
        now_ms: crate::message::now_ms(),
        buffer: Vec::new(),
        numbers: BTreeMap::new(),
        checksum_hex: checksums
            .iter()
            .map(|def| (def.name.clone(), "00".repeat(def.write_bytes)))
            .collect(),
        patches: Vec::new(),
        auto_lengths: Vec::new(),
        auto_pending: BTreeSet::new(),
        warnings: Vec::new(),
        context: std::mem::take(context),
    };
    let built = builder.build(layout, &values);
    *context = builder.context.clone();
    built?;

    let data_hex = encode_hex(&builder.buffer);
    let size = builder.buffer.len();
    let command_code = command::extract_command(pack, &builder.buffer);
    let command_name = command_code
        .as_deref()
        .and_then(|code| pack.find_command(code))
        .map(|def| def.name_zh.clone());
    let empty_conn_vars = BTreeMap::new();
    let conn_context = ConnVarContext {
        values: options.conn_vars.unwrap_or(&empty_conn_vars),
        connection_name: options.connection_name.unwrap_or(""),
    };
    let parsed = parse::parse_layout_with_connection(
        layout,
        &builder.buffer,
        command_code,
        command_name,
        Some(&pack.checksums),
        &pack.variables,
        Some(&conn_context),
    );
    let mut warnings = std::mem::take(&mut builder.warnings);
    if parsed.status != ParseStatus::Ok {
        warnings.push("组装后回读拆解未完全通过".to_string());
    }

    Ok(BuiltFrame {
        data_hex,
        size,
        parse: parsed,
        warnings,
    })
}

/// 合并字段取值；后者覆盖前者。
fn merge_values(target: &mut Map<String, Value>, source: &Map<String, Value>) {
    for (key, value) in source {
        target.insert(key.clone(), value.clone());
    }
}

/// 组装状态。
struct FrameBuilder<'a> {
    variables: &'a [VariableDef],
    checksums: &'a [ChecksumDef],
    variable_values: &'a BTreeMap<String, Value>,
    conn_vars: Option<&'a BTreeMap<String, String>>,
    connection_name: Option<&'a str>,
    zero_fill_missing: bool,
    runtime: &'a mut VarRuntime,
    rx: Option<&'a RxContext>,
    now_ms: i64,
    buffer: Vec<u8>,
    numbers: BTreeMap<String, i128>,
    checksum_hex: BTreeMap<String, String>,
    patches: Vec<Patch>,
    /// 待回填的自动长度字段。
    auto_lengths: Vec<AutoLengthPatch>,
    /// 尚未回填的自动长度字段名；其 `lengthFrom` 引用按自然长度编码。
    auto_pending: BTreeSet<String>,
    /// 补零等组装提示。
    warnings: Vec<String>,
    context: BuildErrorContext,
}

/// 校验占位符字段，待校验计算完成后回填。
struct Patch {
    offset: usize,
    name: String,
    length: usize,
}

/// 自动长度字段的占位信息，待全部字段编码完成后回填。
struct AutoLengthPatch {
    offset: usize,
    name: String,
    kind: FieldKind,
    include_self: bool,
    adjust: i64,
}

impl FrameBuilder<'_> {
    /// 组装全部字段并写入校验。
    fn build(&mut self, layout: &Layout, values: &Map<String, Value>) -> Result<(), CoreError> {
        let mut cursor = 0usize;
        for spec in &layout.fields {
            let value = values.get(&spec.name).unwrap_or(&Value::Null);
            cursor = self.encode_field(spec, value, cursor)?;
        }
        let _ = cursor;

        self.fill_auto_lengths()?;

        for _ in 0..3 {
            let previous = self.buffer.clone();
            self.write_checksums()?;
            self.apply_patches()?;
            if self.buffer == previous {
                break;
            }
        }
        Ok(())
    }

    /// 回填自动长度字段：值为其后全部字段的实际占用字节数。
    fn fill_auto_lengths(&mut self) -> Result<(), CoreError> {
        let patches = std::mem::take(&mut self.auto_lengths);
        if patches.is_empty() {
            return Ok(());
        }
        let total = self.buffer.len();
        for patch in patches {
            let width = patch_width(patch.kind)?;
            let end = patch
                .offset
                .checked_add(width)
                .ok_or_else(|| build_failed("自动长度字段区间溢出"))?;
            let after = total.checked_sub(end).ok_or_else(|| {
                build_failed(format!("自动长度字段 {} 区间超出缓冲区", patch.name))
            })?;
            let mut value = after as i128 + i128::from(patch.adjust);
            if patch.include_self {
                value += width as i128;
            }
            let (min, max) = integer_range(width, patch.kind.is_signed());
            if value < min || value > max {
                return Err(build_failed(format!(
                    "自动长度字段 {} 计算结果 {value} 超出 {width} 字节字段范围 [{min}, {max}]",
                    patch.name
                )));
            }
            let encoded = encode_integer(patch.kind, value);
            self.buffer[patch.offset..end].copy_from_slice(&encoded);
            self.numbers.insert(patch.name, value);
        }
        self.auto_pending.clear();
        Ok(())
    }

    /// 编码一个字段，返回下一字段光标。
    fn encode_field(
        &mut self,
        spec: &FieldSpec,
        value: &Value,
        cursor: usize,
    ) -> Result<usize, CoreError> {
        self.context.field = Some(spec.name.clone());
        self.context.expected_length = None;
        self.context.actual_length = None;
        match spec.kind {
            FieldKind::REPEAT => self.encode_repeat(spec, value, cursor),
            FieldKind::BITFIELD => self.encode_bitfield(spec, value, cursor),
            _ => self.encode_scalar(spec, value, cursor),
        }
    }

    /// 编码标量字段。
    fn encode_scalar(
        &mut self,
        spec: &FieldSpec,
        value: &Value,
        cursor: usize,
    ) -> Result<usize, CoreError> {
        let offset = spec.offset.unwrap_or(cursor);
        if let Some(auto) = spec.auto_length {
            if !has_explicit_value(value) {
                let width = patch_width(spec.kind)?;
                let placeholder = vec![0u8; width];
                self.write_at(offset, &placeholder)?;
                self.auto_lengths.push(AutoLengthPatch {
                    offset,
                    name: spec.name.clone(),
                    kind: spec.kind,
                    include_self: auto.include_self,
                    adjust: auto.adjust,
                });
                self.auto_pending.insert(spec.name.clone());
                self.numbers.insert(spec.name.clone(), 0);
                return Ok(offset + width);
            }
        }
        if self.zero_fill_missing && spec.kind == FieldKind::HEX && !has_explicit_value(value) {
            if let Some(target) = self.zero_fill_length(spec) {
                let bytes = vec![0u8; target];
                self.write_at(offset, &bytes)?;
                self.warnings.push(format!(
                    "字段 {} 未提供，已按 {target} 字节补零",
                    spec.name
                ));
                return Ok(offset + target);
            }
        }
        let placeholder = exact_checksum_token(value);
        let mut bytes = if let Some(name) = placeholder.as_deref() {
            if spec.kind.is_text() {
                return Err(build_failed(format!(
                    "校验占位符不能用于文本字段：{}",
                    spec.name
                )));
            }
            let width = self
                .checksums
                .iter()
                .find(|def| def.name == name)
                .map(|def| def.write_bytes)
                .ok_or_else(|| build_failed(format!("校验不存在：{name}")))?;
            vec![0u8; width]
        } else if let Some(text) = mixed_checksum_text(value) {
            if spec.kind != FieldKind::HEX {
                return Err(mixed_placeholder_unsupported(spec));
            }
            self.render_mixed_hex(text)?
        } else {
            let text = self.resolve_value_text(value)?;
            let (bytes, numeric) = encode_text(spec, &text, self.now_ms)?;
            if let Some(numeric) = numeric {
                self.numbers.insert(spec.name.clone(), numeric);
            }
            bytes
        };
        let target = self.target_length(spec, bytes.len())?;
        if target != bytes.len() {
            if spec.kind.is_text() && bytes.len() < target {
                bytes.resize(target, 0);
            } else {
                self.context.expected_length = Some(target);
                self.context.actual_length = Some(bytes.len());
                return Err(build_failed(format!(
                    "字段 {} 长度不符：期望 {target} 字节，实际 {} 字节",
                    spec.name,
                    bytes.len()
                )));
            }
        }
        self.write_at(offset, &bytes)?;
        if let Some(name) = placeholder {
            self.patches.push(Patch {
                offset,
                name,
                length: bytes.len(),
            });
        }
        Ok(offset + bytes.len())
    }

    /// 编码重复组。
    fn encode_repeat(
        &mut self,
        spec: &FieldSpec,
        value: &Value,
        cursor: usize,
    ) -> Result<usize, CoreError> {
        let offset = spec.offset.unwrap_or(cursor);
        let items: Vec<&Value> = match value {
            Value::Array(items) => items.iter().collect(),
            Value::Null => Vec::new(),
            _ => {
                return Err(build_failed(format!(
                    "重复组 {} 的取值必须是数组",
                    spec.name
                )))
            }
        };
        let count = if let Some(name) = spec.count_from.as_deref() {
            let value = self
                .numbers
                .get(name)
                .copied()
                .ok_or_else(|| build_failed(format!("重复组次数引用不存在：{name}")))?;
            if !(0..=MAX_REPEAT_COUNT as i128).contains(&value) {
                return Err(build_failed(format!("重复组 {} 次数超出范围", spec.name)));
            }
            value as usize
        } else {
            items.len()
        };
        if !items.is_empty() && items.len() != count {
            return Err(build_failed(format!(
                "重复组 {} 取值数量 {} 与 countFrom {count} 不一致",
                spec.name,
                items.len()
            )));
        }
        let subfields = spec
            .fields
            .as_deref()
            .filter(|fields| !fields.is_empty())
            .ok_or_else(|| build_failed(format!("重复组 {} 缺少子字段", spec.name)))?;
        let empty = Map::new();
        let mut child_cursor = offset;
        for index in 0..count {
            let object = match items.get(index) {
                Some(Value::Object(object)) => object,
                Some(_) => {
                    return Err(build_failed(format!(
                        "重复组 {} 第 {} 项必须是对象",
                        spec.name, index
                    )))
                }
                None => &empty,
            };
            for subfield in subfields {
                let value = object.get(&subfield.name).unwrap_or(&Value::Null);
                child_cursor = self.encode_field(subfield, value, child_cursor)?;
            }
        }
        Ok(child_cursor)
    }

    /// 编码位域字段。
    fn encode_bitfield(
        &mut self,
        spec: &FieldSpec,
        value: &Value,
        cursor: usize,
    ) -> Result<usize, CoreError> {
        let offset = spec.offset.unwrap_or(cursor);
        let length = spec
            .length
            .ok_or_else(|| build_failed(format!("位域字段 {} 缺少 length", spec.name)))?;
        if length == 0 || length > 8 {
            return Err(build_failed(format!(
                "位域字段 {} 的 length 必须在 1..=8",
                spec.name
            )));
        }
        let total_bits = length * 8;
        let mut combined = 0u64;
        if let Value::Object(object) = value {
            for bitfield in spec.bitfields.as_deref().unwrap_or(&[]) {
                let raw = bitfield_value(bitfield, object.get(&bitfield.name))?;
                let bit_length = usize::from(bitfield.bit_length);
                let bit_offset = usize::from(bitfield.bit_offset);
                if bit_length == 0 || bit_offset + bit_length > total_bits {
                    return Err(build_failed(format!("位域 {} 超出字段位宽", bitfield.name)));
                }
                if bit_length < 64 && raw >= (1u64 << bit_length) {
                    return Err(build_failed(format!(
                        "位域 {} 取值 {raw} 超出 {bit_length} 位",
                        bitfield.name
                    )));
                }
                let shift = total_bits - (bit_offset + bit_length);
                combined |= (raw & bit_mask(bit_length)) << shift;
            }
        } else if !value.is_null() {
            return Err(build_failed(format!(
                "位域字段 {} 的取值必须是对象",
                spec.name
            )));
        }
        let bytes = combined.to_be_bytes()[8 - length..].to_vec();
        self.write_at(offset, &bytes)?;
        Ok(offset + length)
    }

    /// 返回缺失 HEX 字段可补零的目标长度；`rest` 或无法确定长度时返回 `None`。
    fn zero_fill_length(&self, spec: &FieldSpec) -> Option<usize> {
        if spec.rest == Some(true) {
            return None;
        }
        if let Some(name) = spec.length_from.as_deref() {
            if self.auto_pending.contains(name) {
                return None;
            }
            let value = self.numbers.get(name).copied()?;
            if value < 0 {
                return None;
            }
            return usize::try_from(value).ok();
        }
        spec.length
    }

    /// 计算字段目标长度。
    fn target_length(&self, spec: &FieldSpec, natural: usize) -> Result<usize, CoreError> {
        if spec.rest == Some(true) {
            return Ok(natural);
        }
        if let Some(name) = spec.length_from.as_deref() {
            if self.auto_pending.contains(name) {
                return Ok(natural);
            }
            let value = self
                .numbers
                .get(name)
                .copied()
                .ok_or_else(|| build_failed(format!("长度引用不存在：{name}")))?;
            if value < 0 {
                return Err(build_failed(format!("长度引用 {name} 为负数")));
            }
            return usize::try_from(value)
                .map_err(|_| build_failed(format!("长度引用 {name} 超出范围")));
        }
        Ok(spec.length.unwrap_or(natural))
    }

    /// 解析字段取值中的变量。
    fn resolve_value_text(&mut self, value: &Value) -> Result<String, CoreError> {
        match value {
            Value::String(text) => {
                if text.contains("${checksum:") {
                    return Err(build_failed(format!(
                        "字段取值中的校验占位符必须作为完整取值：{text}"
                    )));
                }
                let mut ctx = ResolveContext {
                    variables: self.variables,
                    rx: self.rx,
                    overrides: self.variable_values,
                    checksums: &self.checksum_hex,
                    runtime: &mut *self.runtime,
                    conn_vars: self.conn_vars,
                    connection_name: self.connection_name,
                    now_ms: self.now_ms,
                };
                resolve(text, &mut ctx)
            }
            Value::Null => Ok(String::new()),
            Value::Number(number) => Ok(number.to_string()),
            Value::Bool(boolean) => Ok(boolean.to_string()),
            other => Err(build_failed(format!(
                "字段取值必须是字符串、数字或布尔，实际 {other}"
            ))),
        }
    }

    /// 渲染 HEX 字段中的混合内容。
    ///
    /// 校验占位符先按 `writeBytes` 留零，整帧组装完成后由
    /// [`FrameBuilder::write_checksums`] 统一按区间计算并写入 `writeOffset`。
    fn render_mixed_hex(&mut self, text: &str) -> Result<Vec<u8>, CoreError> {
        let mut ctx = ResolveContext {
            variables: self.variables,
            rx: self.rx,
            overrides: self.variable_values,
            checksums: &self.checksum_hex,
            runtime: &mut *self.runtime,
            conn_vars: self.conn_vars,
            connection_name: self.connection_name,
            now_ms: self.now_ms,
        };
        let rendered = render_content_parts(text, SendMode::Hex, self.checksums, &mut ctx)?;
        Ok(rendered.bytes)
    }

    /// 写出字节并在需要时扩展缓冲区。
    fn write_at(&mut self, offset: usize, bytes: &[u8]) -> Result<(), CoreError> {
        let end = offset
            .checked_add(bytes.len())
            .ok_or_else(|| build_failed("字段写入区间溢出"))?;
        if end > crate::settings::DEFAULT_MAX_FRAME_BYTES {
            return Err(build_failed(format!(
                "组装结果超过单帧 {} 字节上限",
                crate::settings::DEFAULT_MAX_FRAME_BYTES
            )));
        }
        if offset > self.buffer.len() {
            self.buffer.resize(offset, 0);
        }
        if end > self.buffer.len() {
            self.buffer.resize(end, 0);
        }
        self.buffer[offset..end].copy_from_slice(bytes);
        Ok(())
    }

    /// 计算并写入全部校验值。
    fn write_checksums(&mut self) -> Result<(), CoreError> {
        let mut values = BTreeMap::new();
        let defs = self.checksums.to_vec();
        for def in &defs {
            let params = self.resolve_checksum_params(def)?;
            let bytes = def.computed_bytes_with(&self.buffer, params.as_ref())?;
            checksum::write_with_bytes(def, &mut self.buffer, &bytes)
                .map_err(|error| CoreError::new(ErrorCode::BuildFailed, error.message))?;
            values.insert(def.name.clone(), encode_hex(&bytes));
        }
        self.checksum_hex = values;
        Ok(())
    }

    /// 解析当前校验定义的脚本参数。
    fn resolve_checksum_params(
        &mut self,
        def: &ChecksumDef,
    ) -> Result<Option<crate::algo::AlgorithmParams>, CoreError> {
        let mut context = ResolveContext {
            variables: self.variables,
            rx: self.rx,
            overrides: self.variable_values,
            checksums: &self.checksum_hex,
            runtime: &mut *self.runtime,
            conn_vars: self.conn_vars,
            connection_name: self.connection_name,
            now_ms: self.now_ms,
        };
        crate::algo::params::resolve_for_build(def, &mut context)
    }

    /// 回填字段中的校验占位符。
    fn apply_patches(&mut self) -> Result<(), CoreError> {
        let patches = std::mem::take(&mut self.patches);
        for patch in patches {
            let def = self
                .checksums
                .iter()
                .find(|def| def.name == patch.name)
                .cloned()
                .ok_or_else(|| build_failed(format!("校验不存在：{}", patch.name)))?;
            let params = self.resolve_checksum_params(&def)?;
            let bytes = def.computed_bytes_with(&self.buffer, params.as_ref())?;
            let encoded = bytes;
            if encoded.len() != patch.length {
                return Err(build_failed(format!(
                    "校验占位符 {} 长度不符：期望 {} 字节，实际 {} 字节",
                    patch.name,
                    patch.length,
                    encoded.len()
                )));
            }
            let end = patch.offset + encoded.len();
            if end > self.buffer.len() {
                return Err(build_failed("校验占位符回填越界"));
            }
            self.buffer[patch.offset..end].copy_from_slice(&encoded);
        }
        Ok(())
    }
}

/// 按字段类型编码文本内容，并返回可供 `lengthFrom` 引用的数值。
fn encode_text(
    spec: &FieldSpec,
    text: &str,
    now_ms: i64,
) -> Result<(Vec<u8>, Option<i128>), CoreError> {
    match spec.kind {
        FieldKind::U8
        | FieldKind::U16BE
        | FieldKind::U16LE
        | FieldKind::U32BE
        | FieldKind::U32LE
        | FieldKind::U64BE
        | FieldKind::U64LE
        | FieldKind::I8
        | FieldKind::I16BE
        | FieldKind::I16LE
        | FieldKind::I32BE
        | FieldKind::I32LE
        | FieldKind::I64BE
        | FieldKind::I64LE => {
            let value = parse_display_integer(spec, text)?;
            Ok((encode_integer(spec.kind, value), Some(value)))
        }
        FieldKind::ASCII | FieldKind::UTF8 => Ok((text.as_bytes().to_vec(), None)),
        FieldKind::BCD => Ok((encode_bcd(spec, text)?, None)),
        FieldKind::TimeBcd8 => Ok((encode_time_bcd8(text, now_ms)?, None)),
        FieldKind::TimeUnix => {
            let width = spec.length.unwrap_or(4);
            if width != 4 && width != 8 {
                return Err(build_failed("TIME_UNIX 长度只支持 4 或 8 字节"));
            }
            let seconds = parse_signed(text, "TIME_UNIX")?;
            let value = if width == 4 {
                let value = u32::try_from(seconds)
                    .map_err(|_| build_failed(format!("TIME_UNIX 取值越界：{seconds}")))?;
                value.to_be_bytes().to_vec()
            } else {
                seconds.to_be_bytes().to_vec()
            };
            Ok((value, Some(i128::from(seconds))))
        }
        FieldKind::HEX => decode_hex(text)
            .map(|bytes| (bytes, None))
            .map_err(|reason| CoreError::new(ErrorCode::BuildFailed, reason)),
        FieldKind::BITFIELD | FieldKind::REPEAT => Err(build_failed("位域或重复组不能按文本编码")),
    }
}

/// 解析整数字段文本；配置缩放时按显示值反算原始值。
///
/// 显示值 = 原始值 × `scale` + `scaleOffset`，因此
/// 原始值 = round((显示值 − `scaleOffset`) / `scale`)。
/// `scale` 与 `scaleOffset` 都缺省时保持原有整数解析行为。
fn parse_display_integer(spec: &FieldSpec, text: &str) -> Result<i128, CoreError> {
    if spec.scale.is_none() && spec.scale_offset.is_none() {
        return parse_integer(spec.kind, text);
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let display = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        i128::from_str_radix(hex, 16)
            .map(|value| value as f64)
            .map_err(|_| build_failed(format!("整数格式非法：{text}")))?
    } else {
        trimmed
            .parse::<f64>()
            .map_err(|_| build_failed(format!("整数格式非法：{text}")))?
    };
    if !display.is_finite() {
        return Err(build_failed(format!("整数格式非法：{text}")));
    }
    let scale = spec.scale.unwrap_or(1.0);
    let offset = spec.scale_offset.unwrap_or(0.0);
    if !scale.is_finite() || scale == 0.0 {
        return Err(build_failed("缩放系数不能为 0 或非有限值"));
    }
    if !offset.is_finite() {
        return Err(build_failed("缩放偏移必须为有限值"));
    }
    let raw = (display - offset) / scale;
    if !raw.is_finite() {
        return Err(build_failed("缩放反算结果不是有限值"));
    }
    let rounded = raw.round();
    let tolerance = 1.0e-6_f64.max(raw.abs() * 1.0e-12);
    if (raw - rounded).abs() > tolerance {
        return Err(build_failed(format!(
            "显示值 {text} 按缩放反算得到非整数 {raw}"
        )));
    }
    let value = rounded as i128;
    let width = spec
        .kind
        .integer_width()
        .ok_or_else(|| build_failed("字段不是整数类型"))?;
    let (min, max) = integer_range(width, spec.kind.is_signed());
    if value < min || value > max {
        return Err(build_failed(format!(
            "缩放反算结果 {value} 超出 {width} 字节字段范围 [{min}, {max}]"
        )));
    }
    Ok(value)
}

/// 解析整数文本（支持十进制与 `0x` 前缀十六进制）。
fn parse_integer(kind: FieldKind, text: &str) -> Result<i128, CoreError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let value = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        i128::from_str_radix(hex, 16).map_err(|_| build_failed(format!("整数格式非法：{text}")))?
    } else {
        trimmed
            .parse::<i128>()
            .map_err(|_| build_failed(format!("整数格式非法：{text}")))?
    };
    let width = kind
        .integer_width()
        .ok_or_else(|| build_failed("字段不是整数类型"))?;
    let (min, max) = integer_range(width, kind.is_signed());
    if value < min || value > max {
        return Err(build_failed(format!(
            "整数 {value} 超出 {width} 字节字段范围 [{min}, {max}]"
        )));
    }
    Ok(value)
}

/// 解析有符号十进制整数。
fn parse_signed(text: &str, label: &str) -> Result<i64, CoreError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    trimmed
        .parse::<i64>()
        .map_err(|_| build_failed(format!("{label} 取值非法：{text}")))
}

/// 自动长度字段的字节宽度。
fn patch_width(kind: FieldKind) -> Result<usize, CoreError> {
    kind.integer_width()
        .ok_or_else(|| build_failed("自动长度字段必须是定长整数类型"))
}

/// 判断取值是否为显式非空值；空值与空文本视为未给出。
fn has_explicit_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

/// 返回整数类型的取值区间。
fn integer_range(width: usize, signed: bool) -> (i128, i128) {
    let bits = width * 8;
    if signed {
        let max = (1i128 << (bits - 1)) - 1;
        (-max - 1, max)
    } else if bits >= 128 {
        (0, i128::MAX)
    } else {
        (0, (1i128 << bits) - 1)
    }
}

/// 把整数编码为字段字节。
fn encode_integer(kind: FieldKind, value: i128) -> Vec<u8> {
    let little = kind.is_little_endian();
    macro_rules! encode {
        ($ty:ty) => {{
            let value = value as $ty;
            if little {
                value.to_le_bytes().to_vec()
            } else {
                value.to_be_bytes().to_vec()
            }
        }};
    }
    match kind {
        FieldKind::U8 | FieldKind::I8 => encode!(u8),
        FieldKind::U16BE | FieldKind::U16LE | FieldKind::I16BE | FieldKind::I16LE => {
            encode!(u16)
        }
        FieldKind::U32BE | FieldKind::U32LE | FieldKind::I32BE | FieldKind::I32LE => {
            encode!(u32)
        }
        FieldKind::U64BE | FieldKind::U64LE | FieldKind::I64BE | FieldKind::I64LE => {
            encode!(u64)
        }
        _ => Vec::new(),
    }
}

/// 编码 BCD 数字串。
fn encode_bcd(spec: &FieldSpec, text: &str) -> Result<Vec<u8>, CoreError> {
    let digits = text.trim();
    if digits.is_empty() {
        let length = spec.length.unwrap_or(0);
        return Ok(vec![0u8; length]);
    }
    if !digits.chars().all(|character| character.is_ascii_digit()) {
        return Err(build_failed(format!("BCD 取值只能包含数字：{text}")));
    }
    if !digits.len().is_multiple_of(2) {
        return Err(build_failed(format!("BCD 数字位数必须为偶数：{text}")));
    }
    let mut bytes = Vec::with_capacity(digits.len() / 2);
    let raw = digits.as_bytes();
    for pair in raw.as_chunks::<2>().0 {
        let high = pair[0] - b'0';
        let low = pair[1] - b'0';
        bytes.push((high << 4) | low);
    }
    Ok(bytes)
}

/// 编码 8 字节 BCD 时间。
///
/// 支持三种取值：空文本取当前时间、Unix 秒、可读时间；另外接受已经编码好的
/// 8 字节时间（16 个十六进制字符），便于模板直接用 `${now:bcd8}` 填入。
fn encode_time_bcd8(text: &str, now_ms: i64) -> Result<Vec<u8>, CoreError> {
    let trimmed = text.trim();
    if trimmed.len() == 16 && trimmed.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let bytes = decode_hex(trimmed).map_err(build_failed)?;
        parse::decode_time_bcd8(&bytes).map_err(build_failed)?;
        return Ok(bytes);
    }
    let milliseconds = if trimmed.is_empty() {
        now_ms
    } else if let Ok(seconds) = trimmed.parse::<i64>() {
        seconds * 1_000
    } else {
        crate::vars::parse_datetime(trimmed)
            .ok_or_else(|| build_failed(format!("TIME_BCD8 时间格式非法：{text}")))?
    };
    let parts = local_datetime_parts(milliseconds);
    if !(0..=9999).contains(&parts.year) {
        return Err(build_failed(format!("TIME_BCD8 年份越界：{}", parts.year)));
    }
    Ok(vec![
        encode_bcd_byte((parts.year / 100) as u32)?,
        encode_bcd_byte((parts.year % 100) as u32)?,
        encode_bcd_byte(parts.month)?,
        encode_bcd_byte(parts.day)?,
        encode_bcd_byte(parts.hour)?,
        encode_bcd_byte(parts.minute)?,
        encode_bcd_byte(parts.second)?,
        encode_bcd_byte(u32::from(parts.weekday))?,
    ])
}

/// 把 0..=99 编码为单个 BCD 字节。
fn encode_bcd_byte(value: u32) -> Result<u8, CoreError> {
    if value > 99 {
        return Err(build_failed(format!("BCD 分量越界：{value}")));
    }
    Ok((((value / 10) as u8) << 4) | ((value % 10) as u8))
}

/// 读取位域取值：数字、十进制字符串或枚举含义。
fn bitfield_value(bitfield: &BitfieldSpec, value: Option<&Value>) -> Result<u64, CoreError> {
    let Some(value) = value else {
        return Ok(0);
    };
    match value {
        Value::Null => Ok(0),
        Value::Number(number) => number
            .as_u64()
            .ok_or_else(|| build_failed(format!("位域 {} 取值必须是非负整数", bitfield.name))),
        Value::String(text) => {
            if let Ok(value) = text.trim().parse::<u64>() {
                return Ok(value);
            }
            if let Some((raw, _)) = bitfield
                .enum_map
                .as_ref()
                .and_then(|map| map.iter().find(|(_, label)| *label == text))
            {
                return raw
                    .parse::<u64>()
                    .map_err(|_| build_failed(format!("位域 {} 枚举原始值非法", bitfield.name)));
            }
            Err(build_failed(format!(
                "位域 {} 取值非法：{text}",
                bitfield.name
            )))
        }
        _ => Err(build_failed(format!(
            "位域 {} 取值必须是数字或字符串",
            bitfield.name
        ))),
    }
}

/// 构造位掩码；位长 64 时返回全 1。
fn bit_mask(bits: usize) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

/// 判断字符串取值是否含混合校验占位符。
fn mixed_checksum_text(value: &Value) -> Option<&str> {
    let Value::String(text) = value else {
        return None;
    };
    contains_checksum_placeholder(text).then_some(text.as_str())
}

/// 构造字段类型不支持混合校验占位符的错误。
fn mixed_placeholder_unsupported(spec: &FieldSpec) -> CoreError {
    let mode = if spec.kind.is_text() {
        "TEXT"
    } else {
        "该字段类型"
    };
    CoreError::with_detail(
        ErrorCode::BuildFailed,
        format!("{mode} 模式无法按字节定位校验占位符：{}", spec.name),
        json!({ "mode": mode, "field": spec.name }),
    )
}

/// 判断取值是否为完整的 `${checksum:名称}`。
fn exact_checksum_token(value: &Value) -> Option<String> {
    let Value::String(text) = value else {
        return None;
    };
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("${checksum:")
        .and_then(|rest| rest.strip_suffix('}'))?;
    if inner.is_empty() || inner.contains('{') || inner.contains('}') {
        return None;
    }
    Some(inner.to_string())
}

/// 构造 `BUILD_FAILED` 错误。
fn build_failed(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::BuildFailed, message)
}

/// 为 `BUILD_FAILED` 补充模板、布局、字段与长度上下文。
fn attach_build_context(mut error: CoreError, context: &BuildErrorContext) -> CoreError {
    if error.code != ErrorCode::BuildFailed {
        return error;
    }
    let mut detail = match error.detail.take() {
        Some(Value::Object(map)) => map,
        Some(other) => Map::from_iter([("cause".to_string(), other)]),
        None => Map::new(),
    };
    detail.insert(
        "templateId".to_string(),
        context
            .template_id
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    detail.insert(
        "layoutId".to_string(),
        context
            .layout_id
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    detail.insert(
        "field".to_string(),
        context
            .field
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    detail.insert(
        "expectedLength".to_string(),
        context
            .expected_length
            .map(|length| Value::from(length as u64))
            .unwrap_or(Value::Null),
    );
    detail.insert(
        "actualLength".to_string(),
        context
            .actual_length
            .map(|length| Value::from(length as u64))
            .unwrap_or(Value::Null),
    );
    error.detail = Some(Value::Object(detail));
    error
}

/// 返回模板关联的布局。
pub fn template_layout<'a>(pack: &'a ProtocolPack, template: &'a Template) -> Option<&'a Layout> {
    pack.find_layout(&template.layout_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{AutoLength, LayoutMatcher};
    use crate::pack::model::Endian;
    use crate::vars::VariableKind;
    use serde_json::json;

    fn auto_field(
        name: &str,
        kind: FieldKind,
        offset: Option<usize>,
        length: Option<usize>,
        include_self: bool,
        adjust: i64,
    ) -> FieldSpec {
        let mut spec = field(name, kind, offset, length);
        spec.auto_length = Some(AutoLength {
            include_self,
            adjust,
        });
        spec
    }

    fn field(
        name: &str,
        kind: FieldKind,
        offset: Option<usize>,
        length: Option<usize>,
    ) -> FieldSpec {
        FieldSpec {
            name: name.to_string(),
            name_zh: name.to_string(),
            kind,
            offset,
            length,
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
        }
    }

    fn pack_with(layout: Layout) -> ProtocolPack {
        let mut pack = ProtocolPack::empty("test", "测试");
        pack.layouts.push(layout);
        pack
    }

    fn layout(fields: Vec<FieldSpec>) -> Layout {
        Layout {
            id: "test".to_string(),
            name: "测试布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields,
            checksums: None,
        }
    }

    #[test]
    fn auto_length_counts_following_fields() {
        let mut payload = field("payload", FieldKind::HEX, None, None);
        payload.length_from = Some("len".to_string());
        let pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            auto_field("len", FieldKind::U8, Some(2), Some(1), false, 0),
            payload,
        ]));
        let values = Map::from_iter([
            ("header".to_string(), json!("aaf5")),
            ("payload".to_string(), json!("aabbcc")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaf503aabbcc");
        assert_eq!(built.size, 6);
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.parse.fields[1].display, "3");
        assert_eq!(built.parse.fields[2].display, "aabbcc");
    }

    #[test]
    fn auto_length_supports_include_self_and_adjust() {
        let build = |include_self: bool, adjust: i64| {
            let pack = pack_with(layout(vec![
                field("header", FieldKind::HEX, Some(0), Some(2)),
                auto_field(
                    "len",
                    FieldKind::U16BE,
                    Some(2),
                    Some(2),
                    include_self,
                    adjust,
                ),
                field("payload", FieldKind::HEX, Some(4), Some(3)),
            ]));
            let values = Map::from_iter([
                ("header".to_string(), json!("aaf5")),
                ("payload".to_string(), json!("aabbcc")),
            ]);
            let options = BuildOptions {
                layout_id: Some("test"),
                values: Some(&values),
                ..BuildOptions::default()
            };
            let mut runtime = VarRuntime::new();
            build_frame(&pack, &options, None, &mut runtime)
                .expect("组装")
                .data_hex
        };
        assert_eq!(build(false, 0), "aaf50003aabbcc");
        assert_eq!(build(true, 0), "aaf50005aabbcc");
        assert_eq!(build(true, -2), "aaf50003aabbcc");
    }

    #[test]
    fn auto_length_prefers_explicit_value() {
        let pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            auto_field("len", FieldKind::U8, Some(2), Some(1), false, 0),
            field("payload", FieldKind::HEX, Some(3), Some(3)),
        ]));
        let values = Map::from_iter([
            ("header".to_string(), json!("aaf5")),
            ("len".to_string(), json!("9")),
            ("payload".to_string(), json!("aabbcc")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaf509aabbcc");
        assert_eq!(built.parse.status, ParseStatus::Ok);
    }

    #[test]
    fn auto_length_with_length_from_uses_natural_length() {
        let mut payload = field("payload", FieldKind::HEX, Some(3), Some(5));
        payload.length_from = Some("len".to_string());
        let pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            auto_field("len", FieldKind::U8, Some(2), Some(1), false, 0),
            payload,
        ]));
        let values = Map::from_iter([
            ("header".to_string(), json!("aaf5")),
            ("payload".to_string(), json!("aabbcc")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaf503aabbcc");
    }

    #[test]
    fn auto_length_is_filled_before_checksum() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            auto_field("len", FieldKind::U8, Some(2), Some(1), false, 0),
            field("payload", FieldKind::HEX, Some(3), Some(3)),
            field("sum", FieldKind::U8, Some(6), Some(1)),
        ]));
        if let Some(layout) = pack.layouts.iter_mut().find(|layout| layout.id == "test") {
            layout.checksums = Some(vec![ChecksumDef {
                name: "sum".to_string(),
                algorithm: "SUM8".to_string(),
                range_from: 0,
                range_to: -2,
                write_offset: -1,
                write_bytes: 1,
                endian: Endian::None,
                params: None,
            }]);
        }
        let values = Map::from_iter([
            ("header".to_string(), json!("aaf5")),
            ("payload".to_string(), json!("aabbcc")),
            ("sum".to_string(), json!("${checksum:sum}")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaf504aabbccd4");
        assert!(built.parse.checksums[0].passed);
        assert_eq!(built.parse.status, ParseStatus::Ok);
    }

    #[test]
    fn build_reverses_scale_and_offset_from_display_value() {
        let mut temp = field("temp", FieldKind::U8, Some(0), Some(1));
        temp.scale = Some(1.0);
        temp.scale_offset = Some(-50.0);
        let mut tenth = field("tenth", FieldKind::U16BE, Some(1), Some(2));
        tenth.scale = Some(0.1);
        let mut combined = field("combined", FieldKind::I16BE, Some(3), Some(2));
        combined.scale = Some(0.1);
        combined.scale_offset = Some(-40.0);
        let pack = pack_with(layout(vec![temp, tenth, combined]));
        let values = Map::from_iter([
            ("temp".to_string(), json!(25)),
            ("tenth".to_string(), json!(2.3)),
            ("combined".to_string(), json!(-20)),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "4b001700c8");
        assert_eq!(built.parse.fields[0].display, "25");
        assert_eq!(built.parse.fields[1].display, "2.3");
        assert_eq!(built.parse.fields[2].display, "-20");
    }

    #[test]
    fn build_scale_rejects_non_integer_and_out_of_range_results() {
        let mut temp = field("temp", FieldKind::U8, Some(0), Some(1));
        temp.scale = Some(0.1);
        let pack = pack_with(layout(vec![temp]));

        let values = Map::from_iter([("temp".to_string(), json!(23.55))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("非整数");
        assert_eq!(error.code, ErrorCode::BuildFailed);

        let values = Map::from_iter([("temp".to_string(), json!(100))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("越界");
        assert_eq!(error.code, ErrorCode::BuildFailed);
    }

    #[test]
    fn build_length_from_uses_raw_value_not_display_value() {
        let mut count = field("count", FieldKind::U8, Some(0), Some(1));
        count.scale = Some(2.0);
        count.scale_offset = Some(10.0);
        let mut payload = field("payload", FieldKind::HEX, Some(1), None);
        payload.length_from = Some("count".to_string());
        let pack = pack_with(layout(vec![count, payload]));
        let values = Map::from_iter([
            ("count".to_string(), json!(16)),
            ("payload".to_string(), json!("aabbcc")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "03aabbcc");
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.parse.fields[0].display, "16");
    }

    #[test]
    fn build_round_trips_numeric_text_and_hex() {
        let fields = vec![
            field("id", FieldKind::U8, Some(0), Some(1)),
            field("name", FieldKind::ASCII, Some(1), Some(4)),
            field("payload", FieldKind::HEX, Some(5), Some(2)),
        ];
        let pack = pack_with(layout(fields));
        let values = Map::from_iter([
            ("id".to_string(), json!(7)),
            ("name".to_string(), json!("AB")),
            ("payload".to_string(), json!("cafe")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "0741420000cafe");
        assert_eq!(built.size, 7);
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.parse.fields[0].display, "7");
        assert_eq!(built.parse.fields[1].display, "AB");
        assert_eq!(built.parse.fields[2].display, "cafe");
    }

    #[test]
    fn build_uses_template_defaults_and_explicit_override() {
        let mut pack = pack_with(layout(vec![
            field("id", FieldKind::U8, Some(0), Some(1)),
            field("status", FieldKind::U8, Some(1), Some(1)),
        ]));
        pack.templates.push(Template {
            id: "t".to_string(),
            name: "模板".to_string(),
            layout_id: "test".to_string(),
            values: Map::from_iter([
                ("id".to_string(), json!(1)),
                ("status".to_string(), json!(2)),
            ]),
        });
        let mut values = Map::new();
        values.insert("status".to_string(), json!(9));
        let options = BuildOptions {
            template_id: Some("t"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "0109");
    }

    #[test]
    fn build_supports_variables_length_and_checksums() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut pack = pack_with(layout(vec![
            field("count", FieldKind::U8, Some(0), Some(1)),
            {
                let mut payload = field("payload", FieldKind::HEX, Some(1), None);
                payload.length_from = Some("count".to_string());
                payload
            },
            field("sum", FieldKind::U8, Some(3), Some(1)),
        ]));
        pack.variables.push(VariableDef {
            name: "n".to_string(),
            name_zh: None,
            kind: VariableKind::Constant,
            value: Some(json!(2)),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        });
        if let Some(layout) = pack.layouts.iter_mut().find(|layout| layout.id == "test") {
            layout.checksums = Some(vec![ChecksumDef {
                name: "sum".to_string(),
                algorithm: "SUM8".to_string(),
                range_from: 0,
                range_to: -2,
                write_offset: -1,
                write_bytes: 1,
                endian: Endian::None,
                params: None,
            }]);
        }
        let values = Map::from_iter([
            ("count".to_string(), json!("${var:n}")),
            ("payload".to_string(), json!("aabb")),
            ("sum".to_string(), json!("${checksum:sum}")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "02aabb67");
        assert!(built.parse.checksums[0].passed);
        assert_eq!(built.parse.status, ParseStatus::Ok);
    }

    #[test]
    fn build_supports_mixed_hex_checksum_placeholder() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut pack = pack_with(layout(vec![field(
            "payload",
            FieldKind::HEX,
            Some(0),
            Some(3),
        )]));
        if let Some(layout) = pack.layouts.iter_mut().find(|layout| layout.id == "test") {
            layout.checksums = Some(vec![ChecksumDef {
                name: "tailSum".to_string(),
                algorithm: "SUM8".to_string(),
                range_from: 0,
                range_to: -2,
                write_offset: -1,
                write_bytes: 1,
                endian: Endian::None,
                params: None,
            }]);
        }
        let values = Map::from_iter([("payload".to_string(), json!("AAF5${checksum:tailSum}"))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaf59f");
        assert_eq!(built.size, 3);
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert!(built.parse.checksums[0].passed);
        assert_eq!(built.parse.fields[0].display, "aaf59f");
    }

    #[test]
    fn mixed_placeholder_errors_are_build_failed() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let pack = pack_with(layout(vec![field(
            "payload",
            FieldKind::HEX,
            Some(0),
            Some(3),
        )]));
        let values = Map::from_iter([("payload".to_string(), json!("AA${checksum:missing}"))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("未知校验");
        assert_eq!(error.code, ErrorCode::BuildFailed);

        let pack = pack_with(layout(vec![field(
            "text",
            FieldKind::ASCII,
            Some(0),
            Some(3),
        )]));
        let values = Map::from_iter([("text".to_string(), json!("A${checksum:tail}"))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("TEXT 不支持");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.detail.is_some());
    }

    #[test]
    fn build_repeat_bitfield_bcd_and_time() {
        let mut bits = field("flags", FieldKind::BITFIELD, Some(0), Some(1));
        bits.bitfields = Some(vec![
            BitfieldSpec {
                name: "high".to_string(),
                name_zh: "高".to_string(),
                bit_offset: 0,
                bit_length: 4,
                enum_map: None,
            },
            BitfieldSpec {
                name: "low".to_string(),
                name_zh: "低".to_string(),
                bit_offset: 4,
                bit_length: 4,
                enum_map: None,
            },
        ]);
        let count = field("count", FieldKind::U8, Some(1), Some(1));
        let mut repeat = field("items", FieldKind::REPEAT, Some(2), None);
        repeat.count_from = Some("count".to_string());
        repeat.fields = Some(vec![field("item", FieldKind::U16BE, None, Some(2))]);
        let bcd = field("bcd", FieldKind::BCD, Some(6), Some(2));
        let time = field("time", FieldKind::TimeBcd8, Some(8), Some(8));

        let pack = pack_with(layout(vec![bits, count, repeat, bcd, time]));
        let values = Map::from_iter([
            ("flags".to_string(), json!({"high": 5, "low": 10})),
            ("count".to_string(), json!(2)),
            ("items".to_string(), json!([{"item": 1}, {"item": 2}])),
            ("bcd".to_string(), json!("1234")),
            ("time".to_string(), json!("2026-12-10 08:30:15")),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "5a020001000212342026121008301504");
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.parse.fields[0].children[1].display, "10");
        assert_eq!(built.parse.fields[3].display, "1234");
        assert_eq!(built.parse.fields[4].display, "2026-12-10 08:30:15");
    }

    #[test]
    fn time_bcd8_accepts_now_and_pre_encoded_hex() {
        let fixed = crate::vars::parse_datetime("2026-12-10 08:30:15").expect("本地时间");
        let bytes = encode_time_bcd8("", fixed).expect("当前时间");
        assert_eq!(encode_hex(&bytes), "2026121008301504");
        let bytes = encode_time_bcd8("2026121008301504", 0).expect("已编码时间");
        assert_eq!(encode_hex(&bytes), "2026121008301504");
        assert!(encode_time_bcd8("2026121008301599", 0).is_err());
    }

    #[test]
    fn build_supports_utf8_signed_little_endian_and_time_unix() {
        let pack = pack_with(layout(vec![
            field("little", FieldKind::U16LE, Some(0), Some(2)),
            field("signed", FieldKind::I16BE, Some(2), Some(2)),
            field("text", FieldKind::UTF8, Some(4), Some(3)),
            field("unix", FieldKind::TimeUnix, Some(7), Some(4)),
        ]));
        let local_seconds =
            (crate::vars::parse_datetime("2026-12-10 08:30:15").expect("本地时间") / 1_000) as u32;
        let values = Map::from_iter([
            ("little".to_string(), json!(0x1234)),
            ("signed".to_string(), json!(-2)),
            ("text".to_string(), json!("中")),
            ("unix".to_string(), json!(local_seconds)),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert!(built.data_hex.starts_with("3412fffe"));
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.parse.fields[0].display, "4660");
        assert_eq!(built.parse.fields[1].display, "-2");
        assert_eq!(built.parse.fields[2].display, "中");
        assert_eq!(built.parse.fields[3].display, "2026-12-10 08:30:15");
    }

    #[test]
    fn invalid_value_returns_build_failed() {
        let pack = pack_with(layout(vec![field("id", FieldKind::U8, Some(0), Some(1))]));
        let values = Map::from_iter([("id".to_string(), json!(300))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("越界");
        assert_eq!(error.code, ErrorCode::BuildFailed);

        let values = Map::from_iter([("id".to_string(), json!("zz"))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("非法");
        assert_eq!(error.code, ErrorCode::BuildFailed);
    }

    #[test]
    fn build_failure_detail_includes_template_layout_field_and_lengths() {
        let mut pack = pack_with(layout(vec![field("id", FieldKind::U8, Some(0), Some(2))]));
        pack.templates.push(Template {
            id: "t".to_string(),
            name: "模板".to_string(),
            layout_id: "test".to_string(),
            values: Map::from_iter([("id".to_string(), json!(1))]),
        });
        let options = BuildOptions {
            template_id: Some("t"),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("长度不符");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        let detail = error.detail.expect("错误明细");
        assert_eq!(detail["templateId"], "t");
        assert_eq!(detail["layoutId"], "test");
        assert_eq!(detail["field"], "id");
        assert_eq!(detail["expectedLength"], 2);
        assert_eq!(detail["actualLength"], 1);
    }

    #[test]
    fn build_uses_connection_value_then_pack_default() {
        let mut pack = pack_with(layout(vec![
            field("gunNo", FieldKind::ASCII, Some(0), Some(2)),
            field("model", FieldKind::ASCII, Some(2), Some(2)),
        ]));
        pack.variables = vec![
            crate::vars::VariableDef {
                name: "pileNo".to_string(),
                name_zh: Some("枪号".to_string()),
                kind: crate::vars::VariableKind::Connection,
                value: None,
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
            crate::vars::VariableDef {
                name: "model".to_string(),
                name_zh: Some("型号".to_string()),
                kind: crate::vars::VariableKind::Connection,
                value: Some(json!("D1")),
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
        ];
        pack.templates.push(Template {
            id: "t".to_string(),
            name: "模板".to_string(),
            layout_id: "test".to_string(),
            values: Map::from_iter([
                ("gunNo".to_string(), json!("${var:pileNo}")),
                ("model".to_string(), json!("${var:model}")),
            ]),
        });
        let conn_vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let options = BuildOptions {
            template_id: Some("t"),
            conn_vars: Some(&conn_vars),
            connection_name: Some("一号枪"),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("连接值 + 包默认值");
        assert_eq!(built.data_hex, "41314431");

        let overridden = BTreeMap::from([
            ("pileNo".to_string(), "A1".to_string()),
            ("model".to_string(), "B2".to_string()),
        ]);
        let options = BuildOptions {
            template_id: Some("t"),
            conn_vars: Some(&overridden),
            connection_name: Some("一号枪"),
            ..BuildOptions::default()
        };
        let built = build_frame(&pack, &options, None, &mut runtime).expect("连接值优先");
        assert_eq!(built.data_hex, "41314232");

        let missing = BTreeMap::new();
        let options = BuildOptions {
            template_id: Some("t"),
            conn_vars: Some(&missing),
            connection_name: Some("二号枪"),
            ..BuildOptions::default()
        };
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("必填缺值");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.message.contains("二号枪"));
        assert!(error.message.contains("枪号"));
    }

    #[test]
    fn zero_fill_missing_hex_fields_warns_when_enabled() {
        let mut payload = field("payload", FieldKind::HEX, Some(4), None);
        payload.length_from = Some("count".to_string());
        let pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            field("body", FieldKind::HEX, Some(2), Some(2)),
            field("count", FieldKind::U8, Some(4), Some(1)),
            {
                payload.offset = Some(5);
                payload
            },
        ]));
        let values = Map::from_iter([
            ("header".to_string(), json!("aaff")),
            ("body".to_string(), json!("")),
            ("count".to_string(), json!(3)),
        ]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            zero_fill_missing: true,
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let built = build_frame(&pack, &options, None, &mut runtime).expect("组装");
        assert_eq!(built.data_hex, "aaff000003000000");
        assert_eq!(built.size, 8);
        assert_eq!(built.parse.status, ParseStatus::Ok);
        assert_eq!(built.warnings.len(), 2);
        assert!(built.warnings[0].contains("body"));
        assert!(built.warnings[0].contains("2"));
        assert!(built.warnings[1].contains("payload"));
        assert!(built.warnings[1].contains("3"));
    }

    #[test]
    fn zero_fill_missing_false_keeps_strict_length_check() {
        let pack = pack_with(layout(vec![
            field("header", FieldKind::HEX, Some(0), Some(2)),
            field("body", FieldKind::HEX, Some(2), Some(2)),
        ]));
        let values = Map::from_iter([("header".to_string(), json!("aaff"))]);
        let options = BuildOptions {
            layout_id: Some("test"),
            values: Some(&values),
            ..BuildOptions::default()
        };
        let mut runtime = VarRuntime::new();
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("严格校验长度");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.message.contains("body"));
    }

    #[test]
    fn missing_layout_and_template_are_rejected() {
        let pack = pack_with(layout(Vec::new()));
        let mut runtime = VarRuntime::new();
        let error =
            build_frame(&pack, &BuildOptions::default(), None, &mut runtime).expect_err("缺少布局");
        assert_eq!(error.code, ErrorCode::BuildFailed);

        let options = BuildOptions {
            template_id: Some("missing"),
            ..BuildOptions::default()
        };
        let error = build_frame(&pack, &options, None, &mut runtime).expect_err("缺少模板");
        assert_eq!(error.code, ErrorCode::BuildFailed);
    }
}
