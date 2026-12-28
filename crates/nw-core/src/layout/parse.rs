//! 布局拆解。
//!
//! 按 DESIGN 9 的语义逐字段解析：绝对偏移、相对上一字段、`lengthFrom`、
//! `rest`、位域、`REPEAT`、枚举、缩放与校验判定。单个字段失败只标记该
//! 字段，其余字段继续。

use std::collections::BTreeMap;

use crate::checksum::{self, ChecksumDef};
use crate::framing::encode_hex;
use crate::layout::model::{BitfieldSpec, FieldKind, FieldSpec, Layout};
use crate::message::{ChecksumResult, FieldStatus, ParseStatus, ParsedField, ParsedFrame};
use crate::pack::model::Endian;
use crate::vars::{format_datetime, parse_datetime, ConnVarContext, VariableDef};

/// `REPEAT` 单次拆解允许的最大重复次数，防止畸形报文导致内存膨胀。
pub const MAX_REPEAT_COUNT: usize = 10_000;

/// 拆解一个已选定布局的帧。
///
/// `pack_checksums` 在布局未覆盖校验定义时使用。返回值始终带布局信息；
/// 字段越界或类型非法时对应字段标记 `FAILED`，整体状态按失败比例给出。
pub fn parse_layout(
    layout: &Layout,
    data: &[u8],
    command_code: Option<String>,
    command_name: Option<String>,
    pack_checksums: Option<&[ChecksumDef]>,
) -> ParsedFrame {
    parse_layout_with_variables(
        layout,
        data,
        command_code,
        command_name,
        pack_checksums,
        &[],
    )
}

/// 拆解一个已选定布局的帧，并用协议包变量解析脚本算法参数。
///
/// 脚本参数只接受 `CONSTANT` 变量；其它类型标记为「未校验」，不降低帧状态。
pub fn parse_layout_with_variables(
    layout: &Layout,
    data: &[u8],
    command_code: Option<String>,
    command_name: Option<String>,
    pack_checksums: Option<&[ChecksumDef]>,
    variables: &[VariableDef],
) -> ParsedFrame {
    parse_layout_with_connection(
        layout,
        data,
        command_code,
        command_name,
        pack_checksums,
        variables,
        None,
    )
}

/// 拆解一个已选定布局的帧，并带上当前连接上下文。
///
/// 脚本参数可以绑定连接变量；连接值为空时按包默认值，再没有就标记
/// 「未校验」，不把帧判成失败。
pub fn parse_layout_with_connection(
    layout: &Layout,
    data: &[u8],
    command_code: Option<String>,
    command_name: Option<String>,
    pack_checksums: Option<&[ChecksumDef]>,
    variables: &[VariableDef],
    conn: Option<&ConnVarContext<'_>>,
) -> ParsedFrame {
    let mut state = ParseState {
        data,
        numbers: BTreeMap::new(),
    };
    let mut fields = Vec::with_capacity(layout.fields.len());
    let mut cursor = 0usize;
    for (index, spec) in layout.fields.iter().enumerate() {
        let (field, next) = parse_field(spec, index, cursor, &mut state);
        cursor = next;
        fields.push(field);
    }

    let total = fields.len();
    let failed = fields
        .iter()
        .filter(|field| field.status == FieldStatus::Failed)
        .count();
    let child_failed = fields.iter().any(has_failed_child);
    let mut status = if total > 0 && failed == total {
        ParseStatus::Failed
    } else if failed > 0 || child_failed {
        ParseStatus::Partial
    } else {
        ParseStatus::Ok
    };

    let defs = layout
        .checksums
        .as_deref()
        .or(pack_checksums)
        .unwrap_or(&[]);
    let mut checksums = Vec::with_capacity(defs.len());
    let mut checksum_failed = false;
    for def in defs {
        match checksum::verify_with_variables(def, data, variables, conn) {
            Ok(checksum::VerifyOutcome::Verified(result)) => {
                if !result.passed {
                    checksum_failed = true;
                }
                checksums.push(result);
            }
            Ok(checksum::VerifyOutcome::Unverified(reason)) => {
                let offset = def.resolved_write_offset(data.len()).ok();
                let expected_hex = offset
                    .and_then(|offset| {
                        let end = offset.checked_add(def.write_bytes)?;
                        data.get(offset..end)
                    })
                    .map(encode_hex)
                    .unwrap_or_default();
                checksums.push(ChecksumResult {
                    name: def.name.clone(),
                    algorithm: def.algorithm.clone(),
                    expected_hex,
                    actual_hex: String::new(),
                    passed: false,
                    verified: false,
                    note: Some(reason),
                });
            }
            Err(_) => {
                checksum_failed = true;
                checksums.push(ChecksumResult {
                    name: def.name.clone(),
                    algorithm: def.algorithm.clone(),
                    expected_hex: String::new(),
                    actual_hex: String::new(),
                    passed: false,
                    verified: true,
                    note: None,
                });
            }
        }
    }
    if checksum_failed && status == ParseStatus::Ok {
        status = ParseStatus::Partial;
    }

    let error = match status {
        ParseStatus::Ok => None,
        ParseStatus::Partial => Some("部分字段或校验未通过".to_string()),
        ParseStatus::Failed => Some("布局解析失败".to_string()),
        ParseStatus::Unmatched => Some("未匹配到布局".to_string()),
    };

    let consumed_end = fields
        .iter()
        .map(|field| field.offset.saturating_add(field.length))
        .max()
        .unwrap_or(0);
    let trailing_bytes = data.len().saturating_sub(consumed_end);

    ParsedFrame {
        status,
        size: data.len(),
        layout_id: Some(layout.id.clone()),
        layout_name: Some(layout.name.clone()),
        command_code,
        command_name,
        fields,
        checksums,
        trailing_bytes,
        error,
    }
}

/// 拆解状态机。
struct ParseState<'a> {
    data: &'a [u8],
    numbers: BTreeMap<String, i128>,
}

/// 单个字段的拆解结果与下一字段光标。
fn parse_field(
    spec: &FieldSpec,
    index: usize,
    cursor: usize,
    state: &mut ParseState<'_>,
) -> (ParsedField, usize) {
    match spec.kind {
        FieldKind::REPEAT => parse_repeat(spec, index, cursor, state),
        FieldKind::BITFIELD => parse_bitfield(spec, index, cursor, state),
        _ => parse_scalar(spec, index, cursor, state),
    }
}

/// 解析定长/变长标量字段。
fn parse_scalar(
    spec: &FieldSpec,
    index: usize,
    cursor: usize,
    state: &mut ParseState<'_>,
) -> (ParsedField, usize) {
    let offset = spec.offset.unwrap_or(cursor);
    let length = match resolve_length(spec, offset, state) {
        Ok(length) => length,
        Err(error) => {
            return (
                failed_field(spec, index, offset, 0, state.data, &error),
                offset,
            )
        }
    };
    let end = match offset.checked_add(length) {
        Some(end) => end,
        None => {
            return (
                failed_field(spec, index, offset, 0, state.data, "字段长度溢出"),
                offset,
            )
        }
    };
    if end > state.data.len() {
        let available = state.data.len().saturating_sub(offset);
        let error = format!(
            "字段越界：偏移 {offset} 长度 {length} 超出帧长 {}",
            state.data.len()
        );
        return (
            failed_field(spec, index, offset, available, state.data, &error),
            end,
        );
    }

    let bytes = &state.data[offset..end];
    match decode_scalar(spec, bytes) {
        Ok(decoded) => {
            if let Some(value) = decoded.numeric {
                state.numbers.insert(spec.name.clone(), value);
            }
            let field = ParsedField {
                index,
                name: spec.name.clone(),
                name_zh: spec.name_zh.clone(),
                offset,
                length,
                raw_hex: encode_hex(bytes),
                display: decoded.display,
                enum_label: decoded.enum_label,
                unit: spec.unit.clone(),
                description: spec.description.clone(),
                status: FieldStatus::Ok,
                error: None,
                children: Vec::new(),
            };
            (field, end)
        }
        Err(error) => (
            failed_field(spec, index, offset, length, state.data, &error),
            end,
        ),
    }
}

/// 解析位域字段，位偏移从字段首字节最高位开始。
fn parse_bitfield(
    spec: &FieldSpec,
    index: usize,
    cursor: usize,
    state: &mut ParseState<'_>,
) -> (ParsedField, usize) {
    let offset = spec.offset.unwrap_or(cursor);
    let Some(length) = spec.length else {
        return (
            failed_field(spec, index, offset, 0, state.data, "位域字段缺少 length"),
            offset,
        );
    };
    let end = match offset.checked_add(length) {
        Some(end) => end,
        None => {
            return (
                failed_field(spec, index, offset, 0, state.data, "位域字段长度溢出"),
                offset,
            )
        }
    };
    if length == 0 || length > 8 || end > state.data.len() {
        return (
            failed_field(spec, index, offset, 0, state.data, "位域字段长度非法或越界"),
            end,
        );
    }

    let bytes = &state.data[offset..end];
    let Some(value) = Endian::Be.read_u64(bytes) else {
        return (
            failed_field(spec, index, offset, length, state.data, "位域字段读取失败"),
            end,
        );
    };
    let total_bits = length * 8;
    let mut children = Vec::new();
    let bitfields = spec.bitfields.as_deref().unwrap_or(&[]);
    for (child_index, bitfield) in bitfields.iter().enumerate() {
        let bit_length = usize::from(bitfield.bit_length);
        let bit_offset = usize::from(bitfield.bit_offset);
        if bit_length == 0 || bit_offset + bit_length > total_bits {
            children.push(failed_child(
                bitfield,
                child_index,
                offset,
                &format!("位域 {} 超出字段位宽", bitfield.name),
            ));
            continue;
        }
        let shift = total_bits - (bit_offset + bit_length);
        let mask = bit_mask(bit_length);
        let raw = (value >> shift) & mask;
        let display = raw.to_string();
        let enum_label = bitfield
            .enum_map
            .as_ref()
            .and_then(|map| map.get(&display).cloned());
        let start_byte = bit_offset / 8;
        let end_byte = (bit_offset + bit_length).div_ceil(8);
        let child_bytes = state
            .data
            .get(offset + start_byte..offset + end_byte)
            .unwrap_or(&[]);
        children.push(ParsedField {
            index: child_index,
            name: bitfield.name.clone(),
            name_zh: bitfield.name_zh.clone(),
            offset: offset + start_byte,
            length: end_byte - start_byte,
            raw_hex: encode_hex(child_bytes),
            display,
            enum_label,
            unit: None,
            description: None,
            status: FieldStatus::Ok,
            error: None,
            children: Vec::new(),
        });
    }

    let failed = children
        .iter()
        .any(|child| child.status == FieldStatus::Failed);
    let field = ParsedField {
        index,
        name: spec.name.clone(),
        name_zh: spec.name_zh.clone(),
        offset,
        length,
        raw_hex: encode_hex(bytes),
        display: encode_hex(bytes),
        enum_label: None,
        unit: spec.unit.clone(),
        description: spec.description.clone(),
        status: if failed {
            FieldStatus::Failed
        } else {
            FieldStatus::Ok
        },
        error: failed.then(|| "部分位域解析失败".to_string()),
        children,
    };
    (field, end)
}

/// 解析重复组。
fn parse_repeat(
    spec: &FieldSpec,
    index: usize,
    cursor: usize,
    state: &mut ParseState<'_>,
) -> (ParsedField, usize) {
    let offset = spec.offset.unwrap_or(cursor);
    let Some(count_from) = spec.count_from.as_deref() else {
        return (
            failed_field(spec, index, offset, 0, state.data, "重复组缺少 countFrom"),
            offset,
        );
    };
    let Some(count) = state.numbers.get(count_from).copied() else {
        return (
            failed_field(
                spec,
                index,
                offset,
                0,
                state.data,
                &format!("重复组次数引用不存在：{count_from}"),
            ),
            offset,
        );
    };
    if !(0..=MAX_REPEAT_COUNT as i128).contains(&count) {
        return (
            failed_field(spec, index, offset, 0, state.data, "重复次数超出范围"),
            offset,
        );
    }
    let count = count as usize;
    let subfields = spec.fields.as_deref().unwrap_or(&[]);
    if subfields.is_empty() {
        return (
            failed_field(spec, index, offset, 0, state.data, "重复组缺少子字段"),
            offset,
        );
    }

    let mut child_cursor = offset;
    let mut children = Vec::new();
    let mut child_index = 0usize;
    for _ in 0..count {
        for subfield in subfields {
            let (child, next) = parse_field(subfield, child_index, child_cursor, state);
            child_cursor = next;
            child_index += 1;
            children.push(child);
        }
    }

    let length = child_cursor.saturating_sub(offset);
    let raw_end = offset.saturating_add(length).min(state.data.len());
    let raw = state.data.get(offset..raw_end).unwrap_or(&[]);
    let failed = children
        .iter()
        .any(|child| child.status == FieldStatus::Failed);
    let field = ParsedField {
        index,
        name: spec.name.clone(),
        name_zh: spec.name_zh.clone(),
        offset,
        length,
        raw_hex: encode_hex(raw),
        display: format!("{count} 组"),
        enum_label: None,
        unit: spec.unit.clone(),
        description: spec.description.clone(),
        status: if failed {
            FieldStatus::Failed
        } else {
            FieldStatus::Ok
        },
        error: failed.then(|| "部分重复组字段解析失败".to_string()),
        children,
    };
    (field, child_cursor)
}

/// 确定字段长度。
fn resolve_length(
    spec: &FieldSpec,
    offset: usize,
    state: &ParseState<'_>,
) -> Result<usize, String> {
    if spec.rest == Some(true) {
        return state
            .data
            .len()
            .checked_sub(offset)
            .ok_or_else(|| "字段偏移超出帧长".to_string());
    }
    if let Some(name) = spec.length_from.as_deref() {
        let value = state
            .numbers
            .get(name)
            .copied()
            .ok_or_else(|| format!("长度引用不存在：{name}"))?;
        if value < 0 {
            return Err(format!("长度引用 {name} 为负数"));
        }
        return usize::try_from(value).map_err(|_| "长度引用超出范围".to_string());
    }
    if let Some(width) = spec.kind.integer_width() {
        return Ok(width);
    }
    match spec.kind {
        FieldKind::TimeBcd8 => Ok(8),
        FieldKind::TimeUnix => Ok(spec.length.unwrap_or(4)),
        _ => spec
            .length
            .ok_or_else(|| "字段缺少 length 或 lengthFrom".to_string()),
    }
}

/// 标量字段的解码结果。
struct Decoded {
    display: String,
    enum_label: Option<String>,
    numeric: Option<i128>,
}

/// 按字段类型解码字节。
fn decode_scalar(spec: &FieldSpec, bytes: &[u8]) -> Result<Decoded, String> {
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
        | FieldKind::I64LE => decode_integer(spec, bytes),
        FieldKind::ASCII | FieldKind::UTF8 => {
            let text = String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_string();
            let enum_label = spec
                .enum_map
                .as_ref()
                .and_then(|map| map.get(&text).cloned());
            Ok(Decoded {
                display: text,
                enum_label,
                numeric: None,
            })
        }
        FieldKind::BCD => {
            let digits = decode_bcd(bytes)?;
            let enum_label = spec
                .enum_map
                .as_ref()
                .and_then(|map| map.get(&digits).cloned());
            Ok(Decoded {
                display: digits,
                enum_label,
                numeric: None,
            })
        }
        FieldKind::TimeBcd8 => Ok(Decoded {
            display: decode_time_bcd8(bytes)?,
            enum_label: None,
            numeric: None,
        }),
        FieldKind::TimeUnix => {
            let seconds = decode_time_unix(bytes)?;
            let display = format_datetime(seconds * 1_000);
            Ok(Decoded {
                display,
                enum_label: None,
                numeric: Some(i128::from(seconds)),
            })
        }
        FieldKind::HEX => {
            let text = encode_hex(bytes);
            let enum_label = spec
                .enum_map
                .as_ref()
                .and_then(|map| map.get(&text).cloned());
            Ok(Decoded {
                display: text,
                enum_label,
                numeric: None,
            })
        }
        FieldKind::BITFIELD | FieldKind::REPEAT => Err("位域或重复组不能按标量解码".to_string()),
    }
}

/// 解码整数并应用枚举与缩放。
fn decode_integer(spec: &FieldSpec, bytes: &[u8]) -> Result<Decoded, String> {
    let value = read_integer(spec.kind, bytes)
        .ok_or_else(|| format!("无法按 {:?} 读取 {} 字节", spec.kind, bytes.len()))?;
    let raw_text = value.to_string();
    let enum_label = spec
        .enum_map
        .as_ref()
        .and_then(|map| map.get(&raw_text).cloned());
    let scale = spec.scale.unwrap_or(1.0);
    let offset = spec.scale_offset.unwrap_or(0.0);
    let display = if scale == 1.0 && offset == 0.0 {
        raw_text
    } else {
        format_scaled(value as f64 * scale + offset)
    };
    Ok(Decoded {
        display,
        enum_label,
        numeric: Some(value),
    })
}

/// 按字段类型读取有符号/无符号整数。
pub fn read_integer(kind: FieldKind, bytes: &[u8]) -> Option<i128> {
    let width = kind.integer_width()?;
    if bytes.len() != width {
        return None;
    }
    let endian = if kind.is_little_endian() {
        Endian::Le
    } else {
        Endian::Be
    };
    let value = u128::from(endian.read_u64(bytes)?);
    if kind.is_signed() {
        let bits = width * 8;
        if bits >= 128 {
            Some(value as i128)
        } else if value & (1u128 << (bits - 1)) != 0 {
            Some((value | (!0u128 << bits)) as i128)
        } else {
            Some(value as i128)
        }
    } else {
        Some(value as i128)
    }
}

/// 解码 BCD 数字串。
pub fn decode_bcd(bytes: &[u8]) -> Result<String, String> {
    let mut digits = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let high = byte >> 4;
        let low = byte & 0x0f;
        if high > 9 || low > 9 {
            return Err(format!("非法 BCD 字节：0x{byte:02x}"));
        }
        digits.push(char::from(b'0' + high));
        digits.push(char::from(b'0' + low));
    }
    Ok(digits)
}

/// 解码 8 字节 BCD 时间：`YYYYMMDDhhmmss` 七字节 + 星期字节。
pub fn decode_time_bcd8(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() != 8 {
        return Err(format!("TIME_BCD8 需要 8 字节，实际 {}", bytes.len()));
    }
    let mut values = [0u32; 8];
    for (index, byte) in bytes.iter().enumerate() {
        values[index] = u32::from(bcd_byte(*byte)?);
    }
    let year = values[0] * 100 + values[1];
    let month = values[2];
    let day = values[3];
    let hour = values[4];
    let minute = values[5];
    let second = values[6];
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
        || values[7] > 7
    {
        return Err("TIME_BCD8 时间分量非法".to_string());
    }
    Ok(format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
    ))
}

/// 解码单个 BCD 字节。
fn bcd_byte(byte: u8) -> Result<u8, String> {
    let high = byte >> 4;
    let low = byte & 0x0f;
    if high > 9 || low > 9 {
        return Err(format!("非法 BCD 时间字节：0x{byte:02x}"));
    }
    Ok(high * 10 + low)
}

/// 解码 Unix 时间戳（4 或 8 字节大端）。
pub fn decode_time_unix(bytes: &[u8]) -> Result<i64, String> {
    match bytes.len() {
        4 => Ok(i64::from(u32::from_be_bytes(
            bytes.try_into().map_err(|_| "长度错误")?,
        ))),
        8 => Ok(i64::from_be_bytes(
            bytes.try_into().map_err(|_| "长度错误")?,
        )),
        other => Err(format!("TIME_UNIX 只支持 4 或 8 字节，实际 {other}")),
    }
}

/// 格式化缩放后的数值，去掉多余的尾随零。
pub fn format_scaled(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        return (value as i64).to_string();
    }
    let mut text = format!("{value:.6}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// 判断字段或子字段是否失败。
fn has_failed_child(field: &ParsedField) -> bool {
    field.status == FieldStatus::Failed || field.children.iter().any(has_failed_child)
}

/// 构造失败字段。
fn failed_field(
    spec: &FieldSpec,
    index: usize,
    offset: usize,
    length: usize,
    data: &[u8],
    error: &str,
) -> ParsedField {
    let end = offset.saturating_add(length).min(data.len());
    let raw = data.get(offset..end).unwrap_or(&[]);
    ParsedField {
        index,
        name: spec.name.clone(),
        name_zh: spec.name_zh.clone(),
        offset,
        length,
        raw_hex: encode_hex(raw),
        display: String::new(),
        enum_label: None,
        unit: spec.unit.clone(),
        description: spec.description.clone(),
        status: FieldStatus::Failed,
        error: Some(error.to_string()),
        children: Vec::new(),
    }
}

/// 构造失败子字段。
fn failed_child(bitfield: &BitfieldSpec, index: usize, offset: usize, error: &str) -> ParsedField {
    ParsedField {
        index,
        name: bitfield.name.clone(),
        name_zh: bitfield.name_zh.clone(),
        offset,
        length: 0,
        raw_hex: String::new(),
        display: String::new(),
        enum_label: None,
        unit: None,
        description: None,
        status: FieldStatus::Failed,
        error: Some(error.to_string()),
        children: Vec::new(),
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

/// 解析时间文本为毫秒时间戳。
pub fn parse_time_text(text: &str) -> Result<i64, String> {
    parse_datetime(text).ok_or_else(|| format!("无法解析时间：{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::LayoutMatcher;

    fn layout(fields: Vec<FieldSpec>) -> Layout {
        Layout {
            id: "test".to_string(),
            name: "测试布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields,
            checksums: None,
        }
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

    #[test]
    fn fixed_fields_parse_with_enum_and_scale() {
        let mut status = field("status", FieldKind::U8, Some(0), Some(1));
        status.enum_map = Some(BTreeMap::from([("1".to_string(), "在线".to_string())]));
        let mut temp = field("temp", FieldKind::U16BE, Some(1), Some(2));
        temp.scale = Some(0.1);
        let parsed = parse_layout(
            &layout(vec![status, temp]),
            &[0x01, 0x04, 0xd2],
            Some("1".to_string()),
            Some("状态".to_string()),
            None,
        );
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.fields[0].display, "1");
        assert_eq!(parsed.fields[0].enum_label.as_deref(), Some("在线"));
        assert_eq!(parsed.fields[1].display, "123.4");
        assert_eq!(parsed.command_code.as_deref(), Some("1"));
    }

    #[test]
    fn scale_offset_applies_to_display_but_references_use_raw_value() {
        let mut temp = field("temp", FieldKind::U8, Some(0), Some(1));
        temp.scale = Some(1.0);
        temp.scale_offset = Some(-50.0);
        let mut count = field("count", FieldKind::U8, Some(1), Some(1));
        count.scale = Some(2.0);
        count.scale_offset = Some(10.0);
        count.enum_map = Some(BTreeMap::from([("3".to_string(), "三条".to_string())]));
        let mut payload = field("payload", FieldKind::HEX, Some(2), None);
        payload.length_from = Some("count".to_string());
        let parsed = parse_layout(
            &layout(vec![temp, count, payload]),
            &[0x4b, 0x03, 0xaa, 0xbb, 0xcc],
            None,
            None,
            None,
        );
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.fields[0].display, "25");
        assert_eq!(parsed.fields[1].display, "16");
        assert_eq!(parsed.fields[1].enum_label.as_deref(), Some("三条"));
        assert_eq!(parsed.fields[2].length, 3);
        assert_eq!(parsed.fields[2].display, "aabbcc");
    }

    #[test]
    fn variable_length_and_rest_fields_parse() {
        let count = field("count", FieldKind::U8, Some(0), Some(1));
        let mut payload = field("payload", FieldKind::HEX, Some(1), None);
        payload.length_from = Some("count".to_string());
        let mut rest = field("rest", FieldKind::HEX, None, None);
        rest.rest = Some(true);
        let parsed = parse_layout(
            &layout(vec![count, payload, rest]),
            &[0x02, 0xaa, 0xbb, 0xcc],
            None,
            None,
            None,
        );
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.fields[1].display, "aabb");
        assert_eq!(parsed.fields[2].display, "cc");
        assert_eq!(parsed.trailing_bytes, 0);
    }

    #[test]
    fn trailing_bytes_counts_bytes_after_consumed_fields() {
        let one = field("one", FieldKind::U8, Some(0), Some(1));
        let parsed = parse_layout(&layout(vec![one]), &[0x01, 0xaa, 0xbb], None, None, None);
        assert_eq!(parsed.fields[0].display, "1");
        assert_eq!(parsed.trailing_bytes, 2);
    }

    #[test]
    fn repeat_and_bitfield_expand_children() {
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
        let counter = field("count", FieldKind::U8, Some(1), Some(1));
        let mut repeat = field("items", FieldKind::REPEAT, Some(2), None);
        repeat.count_from = Some("count".to_string());
        repeat.fields = Some(vec![field("item", FieldKind::U16BE, None, Some(2))]);
        let parsed = parse_layout(
            &layout(vec![bits, counter, repeat]),
            &[0x5a, 0x02, 0x00, 0x01, 0x00, 0x02],
            None,
            None,
            None,
        );
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.fields[0].children[0].display, "5");
        assert_eq!(parsed.fields[0].children[1].display, "10");
        assert_eq!(parsed.fields[2].children.len(), 2);
        assert_eq!(parsed.fields[2].children[1].display, "2");
    }

    #[test]
    fn bcd_and_time_fields_parse() {
        let bcd = field("bcd", FieldKind::BCD, Some(0), Some(2));
        let time = field("time", FieldKind::TimeBcd8, Some(2), Some(8));
        let unix = field("unix", FieldKind::TimeUnix, Some(10), Some(4));
        let local_seconds = (parse_datetime("2026-12-10 08:30:15").expect("构造本地时间") / 1_000) as u32;
        let mut data = vec![0x12, 0x34];
        data.extend_from_slice(&[0x20, 0x26, 0x12, 0x10, 0x08, 0x30, 0x15, 0x04]);
        data.extend_from_slice(&local_seconds.to_be_bytes());
        let parsed = parse_layout(&layout(vec![bcd, time, unix]), &data, None, None, None);
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.fields[0].display, "1234");
        assert_eq!(parsed.fields[1].display, "2026-12-10 08:30:15");
        assert_eq!(parsed.fields[2].display, "2026-12-10 08:30:15");
    }

    #[test]
    fn short_frame_marks_field_failed_and_continues() {
        let short = field("short", FieldKind::HEX, Some(0), Some(4));
        let ok = field("ok", FieldKind::U8, Some(0), Some(1));
        let parsed = parse_layout(&layout(vec![short, ok]), &[0x01, 0x02], None, None, None);
        assert_eq!(parsed.status, ParseStatus::Partial);
        assert_eq!(parsed.fields[0].status, FieldStatus::Failed);
        assert!(parsed.fields[0].error.is_some());
        assert_eq!(parsed.fields[1].status, FieldStatus::Ok);
    }

    #[test]
    fn all_fields_failed_yields_failed_status() {
        let broken = field("broken", FieldKind::HEX, Some(0), Some(4));
        let parsed = parse_layout(&layout(vec![broken]), &[0x01], None, None, None);
        assert_eq!(parsed.status, ParseStatus::Failed);
        assert!(parsed.fields[0].error.is_some());
    }

    #[test]
    fn checksum_pass_and_fail_affect_status() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let def = ChecksumDef {
            name: "sum".to_string(),
            algorithm: "SUM8".to_string(),
            range_from: 0,
            range_to: -2,
            write_offset: -1,
            write_bytes: 1,
            endian: Endian::None,
            params: None,
        };
        let fields = vec![field("a", FieldKind::U8, Some(0), Some(1))];
        let mut layout = layout(fields);
        layout.checksums = Some(vec![def]);

        let good = parse_layout(&layout, &[0x01, 0x01], None, None, None);
        assert_eq!(good.status, ParseStatus::Ok);
        assert!(good.checksums[0].passed);

        let bad = parse_layout(&layout, &[0x01, 0x02], None, None, None);
        assert_eq!(bad.status, ParseStatus::Partial);
        assert!(!bad.checksums[0].passed);
    }
}
