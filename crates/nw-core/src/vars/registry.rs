//! 变量注册信息与接收帧取值。
//!
//! 内置变量名称、接收帧数值读取方式集中在此，供解析器查询与界面展示。

use crate::pack::model::Endian;

/// 无参数内置变量。
pub const BUILTIN_VARIABLES: &[&str] = &["seq", "timestamp", "timestampSec", "datetime", "uuid"];

/// 接收帧数值变量读取方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxReadKind {
    /// 无符号 1 字节。
    U8,
    /// 无符号 2 字节大端。
    U16Be,
    /// 无符号 2 字节小端。
    U16Le,
    /// 有符号 4 字节大端。
    I32Be,
    /// 有符号 4 字节小端。
    I32Le,
}

impl RxReadKind {
    /// 按变量名解析读取方式，例如 `u16be`。
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "u8" => Some(Self::U8),
            "u16be" => Some(Self::U16Be),
            "u16le" => Some(Self::U16Le),
            "i32be" => Some(Self::I32Be),
            "i32le" => Some(Self::I32Le),
            _ => None,
        }
    }

    /// 在给定偏移读取数值；越界返回 `None`。
    pub fn read(self, data: &[u8], offset: usize) -> Option<i64> {
        match self {
            Self::U8 => data.get(offset).map(|byte| i64::from(*byte)),
            Self::U16Be => {
                let bytes = data.get(offset..offset + 2)?;
                Endian::Be
                    .read_u64(bytes)
                    .map(|value| i64::from(value as u16))
            }
            Self::U16Le => {
                let bytes = data.get(offset..offset + 2)?;
                Endian::Le
                    .read_u64(bytes)
                    .map(|value| i64::from(value as u16))
            }
            Self::I32Be => {
                let bytes = data.get(offset..offset + 4)?;
                Endian::Be
                    .read_u64(bytes)
                    .map(|value| i64::from(value as u32 as i32))
            }
            Self::I32Le => {
                let bytes = data.get(offset..offset + 4)?;
                Endian::Le
                    .read_u64(bytes)
                    .map(|value| i64::from(value as u32 as i32))
            }
        }
    }
}

/// 判断是否为无参数内置变量。
pub fn is_builtin(name: &str) -> bool {
    BUILTIN_VARIABLES.contains(&name)
}
