//! 布局与字段模型。
//!
//! 字段名与 DESIGN 6.8 一致；`FieldKind` 的序列化名称严格使用
//! `U16BE` 这类无下划线形式。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::checksum::ChecksumDef;
use crate::message::Direction;
use crate::pack::model::Endian;

/// 布局。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// 布局 ID。
    pub id: String,
    /// 布局名称。
    pub name: String,
    /// 匹配条件。
    pub matcher: LayoutMatcher,
    /// 字段列表。
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
    /// 布局级校验定义，覆盖协议包级定义。
    #[serde(default)]
    pub checksums: Option<Vec<ChecksumDef>>,
}

/// 布局匹配条件；未给出的条件不参与匹配。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutMatcher {
    /// 方向。
    #[serde(default)]
    pub direction: Option<Direction>,
    /// 命令码。
    #[serde(default)]
    pub command_code: Option<String>,
    /// 帧首 HEX 前缀。
    #[serde(default)]
    pub prefix_hex: Option<String>,
    /// 偏移整数条件。
    #[serde(default)]
    pub offset_int: Option<OffsetIntMatch>,
    /// 闭区间帧长下限；缺省不限制。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_min: Option<usize>,
    /// 闭区间帧长上限；缺省不限制。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_max: Option<usize>,
}

/// 偏移整数匹配条件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OffsetIntMatch {
    /// 偏移。
    pub offset: usize,
    /// 字节数。
    pub bytes: usize,
    /// 字节序。
    pub endian: Endian,
    /// 期望值。
    pub equals: i64,
}

/// 字段定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSpec {
    /// 英文字段名，变量引用使用。
    pub name: String,
    /// 中文字段名。
    pub name_zh: String,
    /// 字段类型。
    pub kind: FieldKind,
    /// 绝对偏移；缺省紧接上一字段末尾。
    #[serde(default)]
    pub offset: Option<usize>,
    /// 定长字段长度。
    #[serde(default)]
    pub length: Option<usize>,
    /// 长度取自已解析字段。
    #[serde(default)]
    pub length_from: Option<String>,
    /// 取剩余全部字节。
    #[serde(default)]
    pub rest: Option<bool>,
    /// 枚举映射：原始值文本到含义。
    #[serde(default)]
    pub enum_map: Option<BTreeMap<String, String>>,
    /// 缩放系数。
    #[serde(default)]
    pub scale: Option<f64>,
    /// 缩放偏移；显示值 = 原始值 × `scale` + `scaleOffset`，缺省按 0 处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_offset: Option<f64>,
    /// 单位。
    #[serde(default)]
    pub unit: Option<String>,
    /// 说明。
    #[serde(default)]
    pub description: Option<String>,
    /// 位域定义。
    #[serde(default)]
    pub bitfields: Option<Vec<BitfieldSpec>>,
    /// `REPEAT` 重复次数取自已解析字段。
    #[serde(default)]
    pub count_from: Option<String>,
    /// `REPEAT` 子字段。
    #[serde(default)]
    pub fields: Option<Vec<FieldSpec>>,
    /// 组装时自动计算长度值；缺省时行为不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_length: Option<AutoLength>,
}

/// 长度字段的自动计算口径。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoLength {
    /// 计算值是否包含字段自身宽度。
    #[serde(default)]
    pub include_self: bool,
    /// 追加到计算值上的调整量。
    #[serde(default)]
    pub adjust: i64,
}

impl FieldSpec {
    /// 返回字段的固定长度；仅当 `length` 明确给出时返回。
    pub fn fixed_length(&self) -> Option<usize> {
        self.length
    }
}

/// 位域定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BitfieldSpec {
    /// 英文字段名。
    pub name: String,
    /// 中文字段名。
    pub name_zh: String,
    /// 位偏移，从字段首字节最高位开始计数。
    pub bit_offset: u8,
    /// 位长度。
    pub bit_length: u8,
    /// 枚举映射。
    #[serde(default)]
    pub enum_map: Option<BTreeMap<String, String>>,
}

/// 字段类型（v1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FieldKind {
    /// 无符号 1 字节。
    #[serde(rename = "U8")]
    U8,
    /// 无符号 2 字节大端。
    #[serde(rename = "U16BE")]
    U16BE,
    /// 无符号 2 字节小端。
    #[serde(rename = "U16LE")]
    U16LE,
    /// 无符号 4 字节大端。
    #[serde(rename = "U32BE")]
    U32BE,
    /// 无符号 4 字节小端。
    #[serde(rename = "U32LE")]
    U32LE,
    /// 无符号 8 字节大端。
    #[serde(rename = "U64BE")]
    U64BE,
    /// 无符号 8 字节小端。
    #[serde(rename = "U64LE")]
    U64LE,
    /// 有符号 1 字节。
    #[serde(rename = "I8")]
    I8,
    /// 有符号 2 字节大端。
    #[serde(rename = "I16BE")]
    I16BE,
    /// 有符号 2 字节小端。
    #[serde(rename = "I16LE")]
    I16LE,
    /// 有符号 4 字节大端。
    #[serde(rename = "I32BE")]
    I32BE,
    /// 有符号 4 字节小端。
    #[serde(rename = "I32LE")]
    I32LE,
    /// 有符号 8 字节大端。
    #[serde(rename = "I64BE")]
    I64BE,
    /// 有符号 8 字节小端。
    #[serde(rename = "I64LE")]
    I64LE,
    /// ASCII 文本。
    #[serde(rename = "ASCII")]
    ASCII,
    /// UTF-8 文本。
    #[serde(rename = "UTF8")]
    UTF8,
    /// BCD 编码。
    #[serde(rename = "BCD")]
    BCD,
    /// 8 字节 BCD 时间。
    #[serde(rename = "TIME_BCD8")]
    TimeBcd8,
    /// Unix 时间戳（秒）。
    #[serde(rename = "TIME_UNIX")]
    TimeUnix,
    /// 原始 HEX。
    #[serde(rename = "HEX")]
    HEX,
    /// 位域。
    #[serde(rename = "BITFIELD")]
    BITFIELD,
    /// 重复组。
    #[serde(rename = "REPEAT")]
    REPEAT,
}

impl FieldKind {
    /// 是否为定长整数类型。
    pub const fn is_integer(self) -> bool {
        matches!(
            self,
            Self::U8
                | Self::U16BE
                | Self::U16LE
                | Self::U32BE
                | Self::U32LE
                | Self::U64BE
                | Self::U64LE
                | Self::I8
                | Self::I16BE
                | Self::I16LE
                | Self::I32BE
                | Self::I32LE
                | Self::I64BE
                | Self::I64LE
        )
    }

    /// 整数类型的字节宽度；非整数返回 `None`。
    pub const fn integer_width(self) -> Option<usize> {
        match self {
            Self::U8 | Self::I8 => Some(1),
            Self::U16BE | Self::U16LE | Self::I16BE | Self::I16LE => Some(2),
            Self::U32BE | Self::U32LE | Self::I32BE | Self::I32LE => Some(4),
            Self::U64BE | Self::U64LE | Self::I64BE | Self::I64LE => Some(8),
            _ => None,
        }
    }

    /// 是否为有符号整数。
    pub const fn is_signed(self) -> bool {
        matches!(
            self,
            Self::I8
                | Self::I16BE
                | Self::I16LE
                | Self::I32BE
                | Self::I32LE
                | Self::I64BE
                | Self::I64LE
        )
    }

    /// 是否小端。
    pub const fn is_little_endian(self) -> bool {
        matches!(
            self,
            Self::U16LE | Self::U32LE | Self::U64LE | Self::I16LE | Self::I32LE | Self::I64LE
        )
    }

    /// 是否为文本类字段，允许按定长右侧补零。
    pub const fn is_text(self) -> bool {
        matches!(self, Self::ASCII | Self::UTF8)
    }

    /// 该类型在拆解时是否必须有明确长度。
    pub const fn requires_length(self) -> bool {
        matches!(
            self,
            Self::BCD | Self::TimeBcd8 | Self::HEX | Self::BITFIELD | Self::REPEAT
        )
    }
}
