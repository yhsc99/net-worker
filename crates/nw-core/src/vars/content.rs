//! 内容渲染：变量与校验占位符混合。
//!
//! DESIGN 6.9 与 6.10 要求字段值与规则回复内容支持「混合文本 + 校验
//! 占位符」。本模块提供可复用的内容解析/渲染 API：
//!
//! - [`render_content_parts`]：解析变量并渲染内容，校验占位符按
//!   `writeBytes` 留出零字节，占位位置记录在 [`ChecksumPlaceholder`]；
//! - [`render_content`]：在留位结果上按 `rangeFrom`/`rangeTo` 计算校验，
//!   并写入 `writeOffset`，供规则回复等整帧内容直接使用。
//!
//! HEX 模式按字节拼接；TEXT 与 BASE64 无法在字节层面定位占位符，含校验
//! 占位符时统一返回 `BUILD_FAILED` 并在 `detail` 中说明模式。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::checksum::{self, ChecksumDef};
use crate::error::{CoreError, ErrorCode};
use crate::framing::{decode_hex, encode_hex};
use crate::message::SendMode;
use crate::settings::DEFAULT_MAX_FRAME_BYTES;
use crate::vars::resolver::{build_failed, resolve, ResolveContext};

/// 校验占位符在渲染结果中的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumPlaceholder {
    /// 校验名称，对应 `ChecksumDef.name`。
    pub name: String,
    /// 占位起始字节偏移。
    pub offset: usize,
    /// 占位字节数，等于 `ChecksumDef.writeBytes`。
    pub length: usize,
}

/// 内容渲染结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedContent {
    /// 渲染后的字节；校验占位符位置在留位阶段为零。
    pub bytes: Vec<u8>,
    /// 内容中出现的校验占位符，按出现顺序。
    pub placeholders: Vec<ChecksumPlaceholder>,
    /// 已计算并写入的校验值，名称为键、值为小写 HEX。
    pub checksums: BTreeMap<String, String>,
}

/// 判断文本是否包含校验占位符。
pub fn contains_checksum_placeholder(text: &str) -> bool {
    text.contains("${checksum:")
}

/// 渲染内容并计算其中引用的全部校验。
///
/// `mode` 为 `HEX` 时按字节拼接并回填校验；`TEXT`、`BASE64` 含校验占位符时
/// 返回 `BUILD_FAILED`。未知校验名同样返回 `BUILD_FAILED`。
pub fn render_content(
    content: &str,
    mode: SendMode,
    defs: &[ChecksumDef],
    ctx: &mut ResolveContext<'_>,
) -> Result<RenderedContent, CoreError> {
    let mut rendered = render_content_parts(content, mode, defs, ctx)?;
    rendered.checksums = apply_checksums(&mut rendered.bytes, defs, &rendered.placeholders, ctx)?;
    Ok(rendered)
}

/// 渲染内容，校验占位符只按 `writeBytes` 留位，不计算校验。
///
/// 供布局组装使用：字段先按占位宽度拼接出完整帧，待整帧字节确定后再由
/// 组装器统一按区间计算并写入 `writeOffset`。
pub fn render_content_parts(
    content: &str,
    mode: SendMode,
    defs: &[ChecksumDef],
    ctx: &mut ResolveContext<'_>,
) -> Result<RenderedContent, CoreError> {
    let pieces = tokenize(content, ctx)?;
    match mode {
        SendMode::Text => render_text(pieces),
        SendMode::Hex => render_hex(pieces, defs),
        SendMode::Base64 => render_base64(pieces),
    }
}

/// 内容片段。
enum Piece {
    /// 已解析变量的文本或原始文本。
    Text(String),
    /// 校验占位符名称。
    Checksum(String),
}

/// 按 `${...}` 切分内容并解析普通变量。
fn tokenize(content: &str, ctx: &mut ResolveContext<'_>) -> Result<Vec<Piece>, CoreError> {
    let mut pieces = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("${") {
        push_text(&mut pieces, &rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            push_text(&mut pieces, &rest[start..]);
            return Ok(pieces);
        };
        let token = &after[..end];
        if let Some(name) = token.strip_prefix("checksum:") {
            let name = name.trim();
            if name.is_empty() {
                return Err(build_failed("校验占位符缺少名称"));
            }
            pieces.push(Piece::Checksum(name.to_string()));
        } else {
            let resolved = resolve(&format!("${{{token}}}"), ctx)?;
            push_text(&mut pieces, &resolved);
        }
        rest = &after[end + 1..];
    }
    push_text(&mut pieces, rest);
    Ok(pieces)
}

/// 追加非空文本片段。
fn push_text(pieces: &mut Vec<Piece>, text: &str) {
    if !text.is_empty() {
        pieces.push(Piece::Text(text.to_string()));
    }
}

/// 渲染 TEXT 内容。
fn render_text(pieces: Vec<Piece>) -> Result<RenderedContent, CoreError> {
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(value) => text.push_str(&value),
            Piece::Checksum(name) => return Err(unsupported_mode("TEXT", &name)),
        }
    }
    if text.len() > DEFAULT_MAX_FRAME_BYTES {
        return Err(build_failed("内容解析结果超过单帧字节上限"));
    }
    Ok(RenderedContent {
        bytes: text.into_bytes(),
        placeholders: Vec::new(),
        checksums: BTreeMap::new(),
    })
}

/// 渲染 HEX 内容：按字节拼接并给校验占位符留位。
fn render_hex(pieces: Vec<Piece>, defs: &[ChecksumDef]) -> Result<RenderedContent, CoreError> {
    let mut bytes = Vec::new();
    let mut pending = String::new();
    let mut placeholders = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Text(value) => pending.push_str(&value),
            Piece::Checksum(name) => {
                let decoded = decode_hex(&pending).map_err(build_failed)?;
                bytes.extend_from_slice(&decoded);
                pending.clear();
                let def = find_definition(defs, &name)?;
                let length = reserved_length(def)?;
                placeholders.push(ChecksumPlaceholder {
                    name,
                    offset: bytes.len(),
                    length,
                });
                bytes.resize(bytes.len() + length, 0);
            }
        }
    }
    bytes.extend(decode_hex(&pending).map_err(build_failed)?);
    ensure_frame_limit(bytes.len())?;
    Ok(RenderedContent {
        bytes,
        placeholders,
        checksums: BTreeMap::new(),
    })
}

/// 渲染 BASE64 内容。
fn render_base64(pieces: Vec<Piece>) -> Result<RenderedContent, CoreError> {
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(value) => text.push_str(&value),
            Piece::Checksum(name) => return Err(unsupported_mode("BASE64", &name)),
        }
    }
    let bytes = decode_base64(&text)?;
    ensure_frame_limit(bytes.len())?;
    Ok(RenderedContent {
        bytes,
        placeholders: Vec::new(),
        checksums: BTreeMap::new(),
    })
}

/// 构造模式不支持的错误，`detail` 标注模式与占位符名称。
fn unsupported_mode(mode: &str, name: &str) -> CoreError {
    CoreError::with_detail(
        ErrorCode::BuildFailed,
        format!("{mode} 模式无法按字节定位校验占位符 ${{checksum:{name}}}"),
        json!({ "mode": mode, "checksum": name }),
    )
}

/// 按名称查找校验定义。
fn find_definition<'a>(defs: &'a [ChecksumDef], name: &str) -> Result<&'a ChecksumDef, CoreError> {
    defs.iter()
        .find(|def| def.name == name)
        .ok_or_else(|| build_failed(format!("校验不存在：{name}")))
}

/// 校验定义的占位宽度。
fn reserved_length(def: &ChecksumDef) -> Result<usize, CoreError> {
    if def.write_bytes == 0 || def.write_bytes > 8 {
        return Err(build_failed(format!(
            "校验 {} 的 writeBytes 必须在 1..=8 之间",
            def.name
        )));
    }
    let width = checksum::width(&def.algorithm).ok_or_else(|| {
        build_failed(format!(
            "校验 {} 的算法不受支持：{}",
            def.name, def.algorithm
        ))
    })?;
    if def.write_bytes > width {
        return Err(build_failed(format!(
            "校验 {} 的算法 {} 只有 {width} 字节，不能写入 {} 字节",
            def.name, def.algorithm, def.write_bytes
        )));
    }
    Ok(def.write_bytes)
}

/// 按占位符引用的校验名计算并写入校验值。
///
/// 先对完整字节快照计算全部校验值，再统一写入，避免写入顺序影响区间计算。
fn apply_checksums(
    bytes: &mut [u8],
    defs: &[ChecksumDef],
    placeholders: &[ChecksumPlaceholder],
    ctx: &mut ResolveContext<'_>,
) -> Result<BTreeMap<String, String>, CoreError> {
    let names: BTreeSet<&str> = placeholders.iter().map(|item| item.name.as_str()).collect();
    let mut computed = Vec::with_capacity(names.len());
    for name in names {
        let def = find_definition(defs, name)?;
        let params = crate::algo::params::resolve_for_build(def, ctx)?;
        let value = def
            .computed_bytes_with(bytes, params.as_ref())
            .map_err(|error| build_failed(error.message))?;
        computed.push((def, value));
    }

    let mut checksums = BTreeMap::new();
    for (def, value) in computed {
        let offset = def
            .resolved_write_offset(bytes.len())
            .map_err(|error| build_failed(error.message))?;
        let end = offset
            .checked_add(value.len())
            .ok_or_else(|| build_failed("校验写入区间溢出"))?;
        if end > bytes.len() {
            return Err(build_failed(format!(
                "校验 {} 写入区间 [{offset}, {end}) 超出内容长度 {}",
                def.name,
                bytes.len()
            )));
        }
        bytes[offset..end].copy_from_slice(&value);
        checksums.insert(def.name.clone(), encode_hex(&value));
    }
    Ok(checksums)
}

/// 校验渲染结果不超过单帧上限。
fn ensure_frame_limit(length: usize) -> Result<(), CoreError> {
    if length > DEFAULT_MAX_FRAME_BYTES {
        return Err(build_failed(format!(
            "内容解析结果超过单帧 {DEFAULT_MAX_FRAME_BYTES} 字节上限"
        )));
    }
    Ok(())
}

/// 解码标准 BASE64（忽略空白，容忍缺少填充符）。
fn decode_base64(text: &str) -> Result<Vec<u8>, CoreError> {
    let cleaned: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 == 1 {
        return Err(build_failed("BASE64 长度非法"));
    }

    let group_count = cleaned.len().div_ceil(4);
    let mut output = Vec::with_capacity(group_count * 3);
    for (index, group) in cleaned.chunks(4).enumerate() {
        let is_last = index + 1 == group_count;
        let mut values = [0u8; 4];
        let mut padding = 0usize;
        for (position, value) in values.iter_mut().enumerate() {
            let byte = group.get(position).copied().unwrap_or(b'=');
            if byte == b'=' {
                padding += 1;
                *value = 0;
            } else {
                if padding > 0 {
                    return Err(build_failed("BASE64 填充符位置非法"));
                }
                *value = base64_value(byte)?;
            }
        }
        if padding > 2 {
            return Err(build_failed("BASE64 填充符过多"));
        }
        if padding > 0 && !is_last {
            return Err(build_failed("BASE64 填充符只能出现在末尾"));
        }

        output.push((values[0] << 2) | (values[1] >> 4));
        if padding < 2 {
            output.push(((values[1] & 0x0f) << 4) | (values[2] >> 2));
        }
        if padding < 1 {
            output.push(((values[2] & 0x03) << 6) | values[3]);
        }
    }
    Ok(output)
}

/// 单个 BASE64 字符的 6 位值。
fn base64_value(byte: u8) -> Result<u8, CoreError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        other => Err(build_failed(format!(
            "非法 BASE64 字符：{}",
            char::from(other)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::model::Endian;
    use crate::vars::resolver::VarRuntime;
    use crate::vars::VariableDef;

    fn definition(
        name: &str,
        algorithm: &str,
        range_from: i64,
        range_to: i64,
        write_offset: i64,
        write_bytes: usize,
    ) -> ChecksumDef {
        ChecksumDef {
            name: name.to_string(),
            algorithm: algorithm.to_string(),
            range_from,
            range_to,
            write_offset,
            write_bytes,
            endian: Endian::None,
            params: None,
        }
    }

    fn render(
        content: &str,
        mode: SendMode,
        defs: &[ChecksumDef],
    ) -> Result<RenderedContent, CoreError> {
        let variables: Vec<VariableDef> = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut runtime = VarRuntime::new();
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: None,
            overrides: &overrides,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: None,
            connection_name: None,
            now_ms: 0,
        };
        render_content(content, mode, defs, &mut ctx)
    }

    #[test]
    fn hex_content_mixes_literal_and_checksum_placeholder() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let defs = vec![definition("tailSum", "SUM8", 0, -2, -1, 1)];
        let rendered = render("AAF5${checksum:tailSum}", SendMode::Hex, &defs).expect("渲染");
        assert_eq!(encode_hex(&rendered.bytes), "aaf59f");
        assert_eq!(
            rendered.placeholders,
            vec![ChecksumPlaceholder {
                name: "tailSum".to_string(),
                offset: 2,
                length: 1,
            }]
        );
        assert_eq!(
            rendered.checksums.get("tailSum").map(String::as_str),
            Some("9f")
        );
    }

    #[test]
    fn hex_content_mixes_variables_and_checksum_placeholder() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let defs = vec![definition("tail", "SUM8", 0, -2, -1, 1)];
        let variables = vec![VariableDef {
            name: "n".to_string(),
            name_zh: None,
            kind: crate::vars::VariableKind::Constant,
            value: Some(serde_json::json!("BB")),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        }];
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut runtime = VarRuntime::new();
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: None,
            overrides: &overrides,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: None,
            connection_name: None,
            now_ms: 0,
        };
        let rendered = render_content("AA${var:n}${checksum:tail}", SendMode::Hex, &defs, &mut ctx)
            .expect("渲染");
        assert_eq!(encode_hex(&rendered.bytes), "aabb65");
        assert_eq!(rendered.placeholders[0].offset, 2);
    }

    #[test]
    fn multiple_placeholders_are_reserved_and_written_independently() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let defs = vec![
            definition("head", "CRC16_MODBUS", 0, -2, 0, 2),
            definition("tail", "SUM8", 0, -2, -1, 1),
        ];
        let rendered =
            render("${checksum:head}AA${checksum:tail}", SendMode::Hex, &defs).expect("渲染");
        assert_eq!(rendered.bytes.len(), 4);
        assert_eq!(
            rendered.placeholders,
            vec![
                ChecksumPlaceholder {
                    name: "head".to_string(),
                    offset: 0,
                    length: 2,
                },
                ChecksumPlaceholder {
                    name: "tail".to_string(),
                    offset: 3,
                    length: 1,
                },
            ]
        );
        let expected = checksum::compute("CRC16_MODBUS", &[0x00, 0x00, 0xaa]).expect("CRC");
        assert_eq!(&rendered.bytes[0..2], &(expected as u16).to_be_bytes());
        assert_eq!(rendered.bytes[3], 0xaa);
    }

    #[test]
    fn negative_range_and_write_offset_are_used() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let defs = vec![definition("mid", "XOR", -3, -3, -2, 1)];
        let rendered = render("AABBCC${checksum:mid}DD", SendMode::Hex, &defs).expect("渲染");
        assert_eq!(encode_hex(&rendered.bytes), "aabbccccdd");
        assert_eq!(rendered.placeholders[0].offset, 3);
        assert_eq!(
            rendered.checksums.get("mid").map(String::as_str),
            Some("cc")
        );
    }

    #[test]
    fn unknown_checksum_name_returns_build_failed() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let error = render("AA${checksum:missing}", SendMode::Hex, &[]).expect_err("未知校验");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.message.contains("missing"));
    }

    #[test]
    fn text_and_base64_with_placeholder_return_build_failed_with_detail() {
        let defs = vec![definition("tail", "SUM8", 0, -2, -1, 1)];
        for mode in [SendMode::Text, SendMode::Base64] {
            let error = render("AA${checksum:tail}", mode, &defs).expect_err("模式不支持");
            assert_eq!(error.code, ErrorCode::BuildFailed);
            assert!(error.detail.is_some());
        }
    }

    #[test]
    fn plain_content_still_renders_in_all_modes() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let text = render(" hello ", SendMode::Text, &[]).expect("TEXT");
        assert_eq!(text.bytes, b" hello ".to_vec());

        let hex = render("41 42", SendMode::Hex, &[]).expect("HEX");
        assert_eq!(hex.bytes, vec![0x41, 0x42]);

        let base64 = render("aGVsbG8=", SendMode::Base64, &[]).expect("BASE64");
        assert_eq!(base64.bytes, b"hello".to_vec());
    }

    #[test]
    fn placeholder_must_start_at_byte_boundary() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let defs = vec![definition("tail", "SUM8", 0, -2, -1, 1)];
        let error = render("A${checksum:tail}", SendMode::Hex, &defs).expect_err("半字节");
        assert_eq!(error.code, ErrorCode::BuildFailed);
    }
}
