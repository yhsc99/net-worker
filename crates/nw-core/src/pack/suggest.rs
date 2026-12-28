//! 从样例帧反推协议包草稿。
//!
//! 算法只做确定性推断：命令码位置、按命令码分组、逐字节常量 / 变化切分。
//! 校验、变量、规则、模板一律不猜；草稿返回前先过 [`validate`]，调用方
//! 必须由人审阅后再保存，本模块不写任何文件。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, ErrorCode};
use crate::framing;
use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
use crate::message::Direction;
use crate::pack::model::{
    CommandDef, CommandExtractor, Endian, IntKind, ProtocolPack, SCHEMA_VERSION,
};
use crate::pack::validate::validate;

/// 自动定位命令码的偏移上限。
const MAX_AUTO_OFFSET: usize = 16;
/// 自动定位命令码允许的字节数。
const AUTO_COMMAND_WIDTHS: [usize; 3] = [1, 2, 4];
/// 草稿未指定 ID 时使用的默认值。
const DEFAULT_PACK_ID: &str = "sample-draft";
/// 草稿未指定名称时使用的默认值。
const DEFAULT_PACK_NAME: &str = "样例反推草稿";

/// 一帧样例。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleFrame {
    /// 帧内容 HEX。
    pub hex: String,
    /// 可选方向；用于推导布局方向。
    #[serde(default)]
    pub direction: Option<Direction>,
}

/// 命令清单项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleCommand {
    /// 命令码，十进制或 `0x` 前缀十六进制文本。
    pub code: String,
    /// 中文名称。
    pub name_zh: String,
    /// 可选方向。
    #[serde(default)]
    pub direction: Option<Direction>,
}

/// 反推提示。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestHints {
    /// 草稿协议包 ID。
    #[serde(default)]
    pub pack_id: Option<String>,
    /// 草稿显示名称。
    #[serde(default)]
    pub name: Option<String>,
    /// 命令码起始偏移。
    #[serde(default)]
    pub command_offset: Option<usize>,
    /// 命令码字节数，只允许 1 / 2 / 4。
    #[serde(default)]
    pub command_bytes: Option<usize>,
    /// 命令码字节序。
    #[serde(default)]
    pub command_endian: Option<Endian>,
    /// 帧首前缀；给出时只保留匹配该前缀的样例。
    #[serde(default)]
    pub header_hex: Option<String>,
}

/// 反推入参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestRequest {
    /// 样例帧。
    pub samples: Vec<SampleFrame>,
    /// 命令清单。
    pub commands: Vec<SampleCommand>,
    /// 可选提示。
    #[serde(default)]
    pub hints: Option<SuggestHints>,
}

/// 已生成布局的命令摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedCommand {
    /// 命令码（十进制文本）。
    pub code: String,
    /// 中文名称。
    pub name_zh: String,
    /// 布局方向。
    #[serde(default)]
    pub direction: Option<Direction>,
    /// 参与布局推导的样例数。
    pub sample_count: usize,
    /// 生成的布局 ID。
    pub layout_id: String,
}

/// 反推结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestOutcome {
    /// 草稿协议包；未落盘。
    pub draft: ProtocolPack,
    /// 按反推结构生成的基础说明正文草稿，保存前须补全。
    pub guide_draft: String,
    /// 推断过程中的提示。
    pub warnings: Vec<String>,
    /// 已生成布局的命令。
    pub matched_commands: Vec<MatchedCommand>,
    /// 未能归入任何命令的样例 HEX。
    pub unmatched_samples: Vec<String>,
}

/// 命令码定位结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommandPosition {
    offset: usize,
    width: usize,
    endian: Endian,
}

/// 逐字节分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteClass {
    Constant,
    Variable,
}

/// 一帧已解析样例。
#[derive(Debug, Clone)]
struct ParsedSample {
    original_hex: String,
    data: Vec<u8>,
    direction: Option<Direction>,
}

/// 反推协议包草稿。
pub fn suggest_from_samples(request: &SuggestRequest) -> Result<SuggestOutcome, CoreError> {
    if request.samples.is_empty() {
        return Err(CoreError::invalid_argument("samples 不能为空"));
    }
    if request.commands.is_empty() {
        return Err(CoreError::invalid_argument("commands 不能为空"));
    }

    let commands = normalize_commands(&request.commands)?;
    let hints = request.hints.clone().unwrap_or_default();
    let mut warnings = Vec::new();
    let mut unmatched_samples = Vec::new();

    let header = match hints.header_hex.as_deref() {
        Some(text) => Some(framing::decode_hex(text).map_err(|reason| {
            CoreError::with_detail(
                ErrorCode::InvalidArgument,
                "headerHex 非法",
                serde_json::json!({ "reason": reason }),
            )
        })?),
        None => None,
    };
    if header.as_deref().is_some_and(|bytes| bytes.is_empty()) {
        return Err(CoreError::invalid_argument("headerHex 不能为空"));
    }

    let mut parsed = Vec::with_capacity(request.samples.len());
    for sample in &request.samples {
        let data = framing::decode_hex(&sample.hex).map_err(|reason| {
            CoreError::with_detail(
                ErrorCode::InvalidArgument,
                format!("样例 HEX 非法：{}", sample.hex),
                serde_json::json!({ "reason": reason }),
            )
        })?;
        if data.is_empty() {
            return Err(CoreError::invalid_argument("样例帧不能为空"));
        }
        if let Some(header) = header.as_deref() {
            if !data.starts_with(header) {
                warnings.push(format!("样例 {} 不以给定帧首前缀开头，已跳过", sample.hex));
                unmatched_samples.push(sample.hex.clone());
                continue;
            }
        }
        parsed.push(ParsedSample {
            original_hex: sample.hex.clone(),
            data,
            direction: sample.direction,
        });
    }
    if parsed.is_empty() {
        return Err(CoreError::invalid_argument(
            "没有可用于推断的样例帧；请检查 samples 与 hints.headerHex",
        ));
    }

    let position = locate_command(&parsed, &commands, &hints)?;

    let mut groups: BTreeMap<String, Vec<&ParsedSample>> = BTreeMap::new();
    for sample in &parsed {
        let Some(code) = read_code(sample, position) else {
            warnings.push(format!(
                "样例 {} 长度不足以读取命令码，已跳过",
                sample.original_hex
            ));
            unmatched_samples.push(sample.original_hex.clone());
            continue;
        };
        if !commands.contains_key(&code) {
            warnings.push(format!(
                "样例 {} 的命令码 {code} 不在命令清单中，已跳过",
                sample.original_hex
            ));
            unmatched_samples.push(sample.original_hex.clone());
            continue;
        }
        groups.entry(code).or_default().push(sample);
    }
    if groups.is_empty() {
        return Err(CoreError::invalid_argument(
            "没有样例能定位到命令清单中的命令码；请检查样例帧长度与 hints 命令码位置，或确认命令清单包含样例中的命令码",
        ));
    }

    let pack_id = hints
        .pack_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_PACK_ID)
        .to_string();
    let pack_name = hints
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_PACK_NAME)
        .to_string();

    let mut draft = ProtocolPack::empty(pack_id.clone(), pack_name);
    draft.schema_version = SCHEMA_VERSION.to_string();
    draft.guide = crate::pack::model::guide_file_name(&pack_id);
    draft.protocol = "SAMPLE".to_string();
    draft.description = Some("由样例帧反推生成，需人工审阅后保存".to_string());
    draft.command = Some(CommandExtractor {
        offset: position.offset,
        length: position.width,
        endian: position.endian,
        kind: integer_kind(position.width)?,
    });
    draft.commands = commands
        .values()
        .map(|command| CommandDef {
            code: command.code.clone(),
            name_zh: command.name_zh.clone(),
            name_en: None,
            direction: command.direction,
        })
        .collect();

    let mut matched_commands = Vec::new();
    for (code, samples) in &groups {
        let command = commands
            .get(code)
            .ok_or_else(|| CoreError::invalid_argument(format!("命令码 {code} 不在命令清单中")))?;
        let length = mode_length(samples, code, &mut warnings);
        let used: Vec<&ParsedSample> = samples
            .iter()
            .copied()
            .filter(|sample| sample.data.len() == length)
            .collect();
        if used.is_empty() {
            warnings.push(format!("命令码 {code} 没有长度一致的样例，已跳过"));
            continue;
        }
        let direction = resolve_direction(command.direction, &used, code, &mut warnings);
        let layout_id = format!("{}.{}.{}", pack_id, direction_token(direction), code);
        let layout = build_layout(
            &layout_id,
            code,
            &command.name_zh,
            direction,
            position,
            &used,
        );
        matched_commands.push(MatchedCommand {
            code: code.clone(),
            name_zh: command.name_zh.clone(),
            direction,
            sample_count: used.len(),
            layout_id,
        });
        draft.layouts.push(layout);
    }

    for code in commands.keys() {
        if !groups.contains_key(code) {
            warnings.push(format!("命令码 {code} 没有匹配样例，未生成布局"));
        }
    }
    warnings.push("未推断校验、变量、规则与模板；草稿仅供人工审阅后保存。".to_string());

    let mut metadata = Map::new();
    metadata.insert(
        "sourceMode".to_string(),
        Value::String("SAMPLE_INFERENCE".to_string()),
    );
    metadata.insert(
        "sampleCount".to_string(),
        Value::Number(serde_json::Number::from(request.samples.len())),
    );
    draft.metadata = metadata;

    validate(&draft).map_err(|error| {
        CoreError::with_detail(
            error.code,
            format!("反推草稿未通过校验：{}", error.message),
            serde_json::json!({ "validation": error }),
        )
    })?;

    let guide_draft = build_guide_draft(&draft, position);

    Ok(SuggestOutcome {
        draft,
        guide_draft,
        warnings,
        matched_commands,
        unmatched_samples,
    })
}

/// 生成确定性的基础说明正文草稿。
fn build_guide_draft(draft: &ProtocolPack, position: CommandPosition) -> String {
    let mut text = String::new();
    text.push_str(&format!("# {} 使用说明草稿\n\n", draft.name));
    text.push_str("## 协议概述\n\n");
    text.push_str(&format!("- 协议包 ID：{}\n", draft.id));
    text.push_str(&format!("- 协议标识：{}\n", draft.protocol));
    let lengths: Vec<usize> = draft
        .layouts
        .iter()
        .map(layout_byte_length)
        .filter(|length| *length > 0)
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .collect();
    if lengths.is_empty() {
        text.push_str("- 帧长：待补充\n");
    } else {
        let list = lengths
            .iter()
            .map(|length| format!("{length} 字节"))
            .collect::<Vec<_>>()
            .join("、");
        text.push_str(&format!("- 样例帧长：{list}\n"));
    }
    text.push_str(&format!(
        "- 命令码位置：偏移 {}，长度 {} 字节，字节序 {}，类型 {}\n",
        position.offset,
        position.width,
        endian_text(position.endian),
        integer_kind(position.width)
            .map(|kind| format!("{kind:?}"))
            .unwrap_or_else(|_| "未知".to_string())
    ));
    text.push_str("\n## 连接\n\n");
    text.push_str("- 待补充：连接协议、角色、默认地址与端口、分帧方式。\n");
    text.push_str("\n## 模板与命令流程\n\n");
    text.push_str("已识别命令与布局：\n");
    for command in &draft.commands {
        text.push_str(&format!(
            "- 命令码 {}：{}",
            command.code, command.name_zh
        ));
        if let Some(direction) = command.direction {
            text.push_str(&format!("（{}）", direction_text(direction)));
        }
        text.push('\n');
    }
    for layout in &draft.layouts {
        let length = layout_byte_length(layout);
        let command_code = layout
            .matcher
            .command_code
            .as_deref()
            .unwrap_or("未指定");
        text.push_str(&format!(
            "  - 布局 {}：名称「{}」，匹配命令码 {}，帧长 {} 字节\n",
            layout.id, layout.name, command_code, length
        ));
    }
    text.push_str("- 待补充：各模板 ID 与用途、推荐发送顺序。\n");
    text.push_str("\n## 变量\n\n");
    text.push_str("- 待补充：变量含义、默认值、每条连接变量的填写与修改方式。\n");
    text.push_str("\n## 定时任务\n\n");
    text.push_str("- 待补充：需要周期发送的模板、周期与配置方式。\n");
    text.push_str("\n## 自动回复规则\n\n");
    text.push_str("- 待补充：自动回复条件与回复内容。\n");
    text.push_str("\n## 注意事项\n\n");
    text.push_str("- 本说明由样例帧反推生成，校验、变量、规则与模板均未推断，保存前须人工补全并核对。\n");
    text.push_str("- 待补充：已知限制、只读字段与未校验字段说明。\n");
    text.push_str("\n## MCP 调用示例\n\n");
    text.push_str("- 待补充：一段可直接照抄的 MCP 工具调用步骤。\n");
    text
}

/// 布局顶层字段覆盖的帧长（字节）。
fn layout_byte_length(layout: &Layout) -> usize {
    layout
        .fields
        .iter()
        .filter_map(|field| {
            let offset = field.offset.unwrap_or(0);
            let length = field.length?;
            Some(offset.saturating_add(length))
        })
        .max()
        .unwrap_or(0)
}

fn endian_text(endian: Endian) -> &'static str {
    match endian {
        Endian::None => "NONE",
        Endian::Le => "LE",
        Endian::Be => "BE",
    }
}

fn direction_text(direction: Direction) -> &'static str {
    match direction {
        Direction::Rx => "RX",
        Direction::Tx => "TX",
        Direction::System => "SYSTEM",
    }
}

/// 规范化命令清单并检查重复。
fn normalize_commands(
    commands: &[SampleCommand],
) -> Result<BTreeMap<String, SampleCommand>, CoreError> {
    let mut result = BTreeMap::new();
    for command in commands {
        let code = normalize_code(&command.code)?;
        if command.name_zh.trim().is_empty() {
            return Err(CoreError::invalid_argument(format!(
                "命令码 {code} 缺少中文名称"
            )));
        }
        if result.contains_key(&code) {
            return Err(CoreError::invalid_argument(format!("命令码重复：{code}")));
        }
        result.insert(
            code.clone(),
            SampleCommand {
                code,
                name_zh: command.name_zh.trim().to_string(),
                direction: command.direction,
            },
        );
    }
    Ok(result)
}

/// 把十进制或 `0x` 前缀的命令码规范化为十进制文本。
fn normalize_code(raw: &str) -> Result<String, CoreError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(CoreError::invalid_argument("命令码不能为空"));
    }
    let (radix, digits) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(digits) => (16, digits),
        None => (10, text),
    };
    if digits.is_empty() {
        return Err(CoreError::invalid_argument(format!("命令码非法：{raw}")));
    }
    let value = u64::from_str_radix(digits, radix)
        .map_err(|_| CoreError::invalid_argument(format!("命令码非法：{raw}")))?;
    Ok(value.to_string())
}

/// 定位命令码位置：提示优先，否则在有限组合中自动查找。
fn locate_command(
    samples: &[ParsedSample],
    commands: &BTreeMap<String, SampleCommand>,
    hints: &SuggestHints,
) -> Result<CommandPosition, CoreError> {
    if let Some(offset) = hints.command_offset {
        let width = hints.command_bytes.unwrap_or(1);
        if !AUTO_COMMAND_WIDTHS.contains(&width) {
            return Err(CoreError::invalid_argument(
                "hints.commandBytes 只允许 1、2 或 4",
            ));
        }
        let endian = match (width, hints.command_endian) {
            (1, _) => Endian::None,
            (_, Some(endian)) if endian != Endian::None => endian,
            (_, Some(_)) => {
                return Err(CoreError::invalid_argument(
                    "多字节命令码必须指定 hints.commandEndian 为 BE 或 LE",
                ))
            }
            (_, None) => {
                return Err(CoreError::invalid_argument(
                    "多字节命令码必须指定 hints.commandEndian 为 BE 或 LE",
                ))
            }
        };
        return Ok(CommandPosition {
            offset,
            width,
            endian,
        });
    }

    let min_len = samples
        .iter()
        .map(|sample| sample.data.len())
        .min()
        .unwrap_or(0);
    let max_offset = MAX_AUTO_OFFSET.min(min_len.saturating_sub(1));
    for offset in 0..=max_offset {
        for width in AUTO_COMMAND_WIDTHS {
            if offset + width > min_len {
                continue;
            }
            for endian in command_endians(width).iter().copied() {
                if samples.iter().all(|sample| {
                    read_u64(&sample.data, offset, width, endian)
                        .map(|value| commands.contains_key(&value.to_string()))
                        .unwrap_or(false)
                }) {
                    return Ok(CommandPosition {
                        offset,
                        width,
                        endian,
                    });
                }
            }
        }
    }

    Err(CoreError::invalid_argument(
        "无法从样例中定位命令码：请补充 hints.commandOffset / commandBytes / commandEndian，并确认命令清单包含样例中的命令码",
    ))
}

/// 读取样例在指定位置的命令码文本。
fn read_code(sample: &ParsedSample, position: CommandPosition) -> Option<String> {
    read_u64(
        &sample.data,
        position.offset,
        position.width,
        position.endian,
    )
    .map(|value| value.to_string())
}

/// 命令码字节序候选；1 字节与字节序无关。
fn command_endians(width: usize) -> &'static [Endian] {
    if width == 1 {
        &[Endian::None]
    } else {
        &[Endian::Be, Endian::Le]
    }
}

/// 按字节序读取指定宽度的无符号整数。
fn read_u64(data: &[u8], offset: usize, width: usize, endian: Endian) -> Option<u64> {
    let end = offset.checked_add(width)?;
    endian.read_u64(data.get(offset..end)?)
}

/// 由字节数与字节序得到命令码整数类型。
fn integer_kind(width: usize) -> Result<IntKind, CoreError> {
    match width {
        1 => Ok(IntKind::U8),
        2 => Ok(IntKind::U16),
        4 => Ok(IntKind::U32),
        _ => Err(CoreError::invalid_argument("命令码字节数只允许 1、2 或 4")),
    }
}

/// 取组内众数帧长；并列时取较小值，保证确定性。
fn mode_length(samples: &[&ParsedSample], code: &str, warnings: &mut Vec<String>) -> usize {
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    for sample in samples {
        *counts.entry(sample.data.len()).or_insert(0) += 1;
    }
    let mut best_length = 0usize;
    let mut best_count = 0usize;
    for (length, count) in &counts {
        if *count > best_count {
            best_length = *length;
            best_count = *count;
        }
    }
    for (length, count) in &counts {
        if *length != best_length {
            warnings.push(format!(
                "命令码 {code} 的样例帧长不一致：{length} 字节出现 {count} 次，按众数 {best_length} 字节生成布局"
            ));
        }
    }
    best_length
}

/// 解析布局方向：命令方向优先，其次样例方向。
fn resolve_direction(
    command_direction: Option<Direction>,
    samples: &[&ParsedSample],
    code: &str,
    warnings: &mut Vec<String>,
) -> Option<Direction> {
    let mut sample_directions: Vec<Direction> = Vec::new();
    for direction in samples.iter().filter_map(|sample| sample.direction) {
        if !sample_directions.contains(&direction) {
            sample_directions.push(direction);
        }
    }
    if sample_directions.len() > 1 {
        warnings.push(format!(
            "命令码 {code} 的样例方向不一致，布局方向按命令清单处理"
        ));
    }
    command_direction.or_else(|| sample_directions.first().copied())
}

/// 方向在布局 ID 中的文本。
fn direction_token(direction: Option<Direction>) -> &'static str {
    match direction {
        Some(Direction::Rx) => "rx",
        Some(Direction::Tx) => "tx",
        Some(Direction::System) => "system",
        None => "any",
    }
}

/// 按命令码位置与逐字节常量 / 变化切分生成布局。
fn build_layout(
    layout_id: &str,
    code: &str,
    name_zh: &str,
    direction: Option<Direction>,
    position: CommandPosition,
    samples: &[&ParsedSample],
) -> Layout {
    let length = samples[0].data.len();
    let command_end = position.offset + position.width;
    let mut fields = Vec::new();
    let mut const_index = 0usize;
    let mut var_index = 0usize;

    if position.offset > 0 {
        push_range_fields(
            &mut fields,
            0,
            position.offset,
            samples,
            &mut const_index,
            &mut var_index,
        );
    }
    fields.push(FieldSpec {
        name: "command".to_string(),
        name_zh: "命令码".to_string(),
        kind: match position.width {
            1 => FieldKind::U8,
            2 if position.endian == Endian::Le => FieldKind::U16LE,
            2 => FieldKind::U16BE,
            4 if position.endian == Endian::Le => FieldKind::U32LE,
            4 => FieldKind::U32BE,
            _ => FieldKind::U8,
        },
        offset: Some(position.offset),
        length: Some(position.width),
        length_from: None,
        rest: None,
        enum_map: None,
        scale: None,
        scale_offset: None,
        unit: None,
        description: Some("从样例中定位到的命令码字节".to_string()),
        bitfields: None,
        count_from: None,
        fields: None,
        auto_length: None,
    });
    if command_end < length {
        push_range_fields(
            &mut fields,
            command_end,
            length,
            samples,
            &mut const_index,
            &mut var_index,
        );
    }

    Layout {
        id: layout_id.to_string(),
        name: format!("{code} {name_zh}"),
        matcher: LayoutMatcher {
            direction,
            command_code: Some(code.to_string()),
            prefix_hex: None,
            offset_int: None,
            length_min: None,
            length_max: None,
        },
        fields,
        checksums: None,
    }
}

/// 把一段非命令码字节按常量 / 变化连续段切分并追加字段。
fn push_range_fields(
    fields: &mut Vec<FieldSpec>,
    start: usize,
    end: usize,
    samples: &[&ParsedSample],
    const_index: &mut usize,
    var_index: &mut usize,
) {
    let mut index = start;
    while index < end {
        let class = byte_class(samples, index);
        let mut next = index + 1;
        while next < end && byte_class(samples, next) == class {
            next += 1;
        }
        let (name, name_zh) = match class {
            ByteClass::Constant => {
                let name = format!("const{const_index}");
                *const_index += 1;
                (name, format!("固定字节{}", *const_index - 1))
            }
            ByteClass::Variable => {
                let name = format!("var{var_index}");
                *var_index += 1;
                (name, format!("变化字节{}", *var_index - 1))
            }
        };
        fields.push(FieldSpec {
            name,
            name_zh,
            kind: FieldKind::HEX,
            offset: Some(index),
            length: Some(next - index),
            length_from: None,
            rest: None,
            enum_map: None,
            scale: None,
            scale_offset: None,
            unit: None,
            description: Some(match class {
                ByteClass::Constant => "样例中始终相同的字节".to_string(),
                ByteClass::Variable => "样例中取值有变化的字节".to_string(),
            }),
            bitfields: None,
            count_from: None,
            fields: None,
            auto_length: None,
        });
        index = next;
    }
}

/// 判断某字节位置的全部样例是否相同。
fn byte_class(samples: &[&ParsedSample], index: usize) -> ByteClass {
    let Some(first) = samples.first().and_then(|sample| sample.data.get(index)) else {
        return ByteClass::Constant;
    };
    if samples
        .iter()
        .all(|sample| sample.data.get(index) == Some(first))
    {
        ByteClass::Constant
    } else {
        ByteClass::Variable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(hex: &str) -> SampleFrame {
        SampleFrame {
            hex: hex.to_string(),
            direction: None,
        }
    }

    fn command(code: &str, name_zh: &str) -> SampleCommand {
        SampleCommand {
            code: code.to_string(),
            name_zh: name_zh.to_string(),
            direction: None,
        }
    }

    fn request(samples: Vec<SampleFrame>, commands: Vec<SampleCommand>) -> SuggestRequest {
        SuggestRequest {
            samples,
            commands,
            hints: None,
        }
    }

    #[test]
    fn auto_locates_command_and_splits_constant_and_variable_bytes() {
        // 帧首 AA AA，命令码在偏移 2（1 字节），随后固定 01，再后变化 2 字节。
        let outcome = suggest_from_samples(&request(
            vec![
                sample("AAAA66 010102"),
                sample("AAAA66 01 0203"),
                sample("AAAA68 01 0304"),
                sample("AAAA68 01 0506"),
            ],
            vec![command("102", "心跳上报"), command("104", "状态上报")],
        ))
        .expect("反推成功");

        assert_eq!(outcome.draft.layouts.len(), 2);
        assert!(outcome.unmatched_samples.is_empty());
        assert_eq!(outcome.matched_commands.len(), 2);
        let heart = outcome
            .draft
            .layouts
            .iter()
            .find(|layout| layout.matcher.command_code.as_deref() == Some("102"))
            .expect("102 布局");
        assert_eq!(heart.matcher.direction, None);
        assert_eq!(heart.fields[1].name, "command");
        assert_eq!(heart.fields[1].kind, FieldKind::U8);
        assert_eq!(heart.fields[1].offset, Some(2));
        assert_eq!(heart.fields[0].name, "const0");
        assert_eq!(heart.fields[0].length, Some(2));
        assert_eq!(heart.fields[2].name, "const1");
        assert_eq!(heart.fields[2].offset, Some(3));
        assert_eq!(heart.fields[3].name, "var0");
        assert_eq!(heart.fields[3].length, Some(2));
        assert_eq!(outcome.draft.command.as_ref().map(|c| c.offset), Some(2));
        assert_eq!(
            outcome.draft.metadata.get("sourceMode"),
            Some(&Value::String("SAMPLE_INFERENCE".to_string()))
        );
        validate(&outcome.draft).expect("草稿可校验");
        assert_eq!(outcome.draft.guide, "sample-draft.md");
        for heading in [
            "## 协议概述",
            "## 连接",
            "## 模板与命令流程",
            "## 变量",
            "## 定时任务",
            "## 自动回复规则",
            "## 注意事项",
            "## MCP 调用示例",
        ] {
            assert!(outcome.guide_draft.contains(heading), "缺少 {heading}");
        }
        assert!(outcome.guide_draft.contains("sample-draft"));
        assert!(outcome.guide_draft.contains("偏移 2"));
        assert!(outcome.guide_draft.contains("6 字节"));
        assert!(outcome.guide_draft.contains("心跳上报"));
        assert!(outcome.guide_draft.contains("sample-draft.any.102"));
        assert!(outcome.guide_draft.contains("待补充"));
        let value = serde_json::to_value(&outcome).expect("序列化结果");
        assert_eq!(
            value.get("guideDraft").and_then(|draft| draft.as_str()),
            Some(outcome.guide_draft.as_str())
        );
    }

    #[test]
    fn guide_draft_uses_requested_pack_id_file_name() {
        let mut request = request(
            vec![sample("AA66 01"), sample("AA66 02")],
            vec![command("102", "心跳")],
        );
        request.hints = Some(SuggestHints {
            pack_id: Some("my-protocol".to_string()),
            ..SuggestHints::default()
        });
        let outcome = suggest_from_samples(&request).expect("反推成功");
        assert_eq!(outcome.draft.guide, "my-protocol.md");
        assert!(outcome.guide_draft.contains("my-protocol"));
        assert!(outcome.guide_draft.contains("my-protocol.any.102"));
        validate(&outcome.draft).expect("草稿可校验");
    }

    #[test]
    fn hints_drive_command_position_and_report_unknown_samples() {
        let mut request = request(
            vec![
                sample("AA0066 01"),
                sample("AA0066 02"),
                sample("AA0099 03"),
            ],
            vec![command("0x66", "心跳上报")],
        );
        request.hints = Some(SuggestHints {
            command_offset: Some(2),
            command_bytes: Some(1),
            ..SuggestHints::default()
        });
        let outcome = suggest_from_samples(&request).expect("提示可用");
        assert_eq!(outcome.draft.layouts.len(), 1);
        assert_eq!(outcome.matched_commands[0].sample_count, 2);
        assert_eq!(outcome.unmatched_samples, vec!["AA0099 03".to_string()]);
        assert!(outcome
            .warnings
            .iter()
            .any(|warning| warning.contains("99") && warning.contains("不在命令清单")));
        validate(&outcome.draft).expect("草稿可校验");
    }

    #[test]
    fn two_byte_little_endian_command_is_supported() {
        let mut request = request(
            vec![sample("66 00 AA"), sample("66 00 BB")],
            vec![command("0x0066", "小端命令")],
        );
        request.hints = Some(SuggestHints {
            command_offset: Some(0),
            command_bytes: Some(2),
            command_endian: Some(Endian::Le),
            ..SuggestHints::default()
        });
        let outcome = suggest_from_samples(&request).expect("小端命令");
        assert_eq!(
            outcome.draft.command.as_ref().map(|c| (c.length, c.endian)),
            Some((2, Endian::Le))
        );
        assert_eq!(outcome.draft.layouts[0].fields[0].kind, FieldKind::U16LE);
        assert_eq!(outcome.draft.layouts[0].fields[1].name, "var0");
    }

    #[test]
    fn inconsistent_frame_lengths_use_mode_and_warn() {
        let outcome = suggest_from_samples(&request(
            vec![
                sample("AA66 0101"),
                sample("AA66 0202"),
                sample("AA66 0303"),
                sample("AA66 040405"),
            ],
            vec![command("102", "心跳")],
        ))
        .expect("按众数生成");
        assert_eq!(outcome.draft.layouts.len(), 1);
        assert_eq!(outcome.matched_commands[0].sample_count, 3);
        assert!(outcome
            .warnings
            .iter()
            .any(|warning| warning.contains("帧长不一致") && warning.contains("5 字节")));
    }

    #[test]
    fn unlocatable_command_returns_invalid_argument() {
        let error = suggest_from_samples(&request(
            vec![sample("AA0102"), sample("BB0304")],
            vec![command("9", "不存在")],
        ))
        .expect_err("无法定位");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("无法从样例中定位命令码"));
    }

    #[test]
    fn header_hint_filters_samples() {
        let mut request = request(
            vec![sample("AA66 01"), sample("BB66 02"), sample("AA66 03")],
            vec![command("102", "心跳")],
        );
        request.hints = Some(SuggestHints {
            header_hex: Some("AA".to_string()),
            ..SuggestHints::default()
        });
        let outcome = suggest_from_samples(&request).expect("前缀过滤");
        assert_eq!(outcome.unmatched_samples, vec!["BB66 02".to_string()]);
        assert_eq!(outcome.matched_commands[0].sample_count, 2);
    }

    #[test]
    fn duplicate_command_codes_are_rejected() {
        let error = suggest_from_samples(&request(
            vec![sample("AA66 01")],
            vec![command("102", "甲"), command("0x66", "乙")],
        ))
        .expect_err("重复命令码");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }
}
