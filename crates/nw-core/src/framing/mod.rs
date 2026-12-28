//! 分帧器。
//!
//! 按 DESIGN 6.4 提供 [`FramingConfig`]、[`Framer`] 与注册表入口
//! [`create_framer`]。内置 `RAW`、`LENGTH_PREFIX`、`LINE` 三种实现：
//! 流式喂入字节、输出完整帧，并处理半包、粘包与超限。
//!
//! 本模块同时提供 HEX 编解码工具，供消息模型与连接管理器复用。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreError;

pub mod length_prefix;
pub mod line;
pub mod raw;
pub mod registry;

pub use registry::create_framer;

/// 单帧默认上限（1 MiB），与设置模型保持一致。
pub const DEFAULT_MAX_FRAME_BYTES: usize = crate::settings::DEFAULT_MAX_FRAME_BYTES;

/// 分帧配置。
///
/// `kind` 取值为 `RAW`、`LENGTH_PREFIX`、`LINE`，`params` 结构由 `kind` 决定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FramingConfig {
    /// 分帧类型。
    pub kind: String,
    /// 类型专属参数。
    #[serde(default)]
    pub params: Value,
}

impl FramingConfig {
    /// 构造无参数的 RAW 分帧配置。
    pub fn raw() -> Self {
        Self {
            kind: "RAW".to_string(),
            params: Value::Null,
        }
    }

    /// 判断是否为 RAW 分帧。
    pub fn is_raw(&self) -> bool {
        self.kind.trim().eq_ignore_ascii_case("RAW")
    }
}

/// 流式分帧器。
///
/// 调用方按读取顺序持续调用 [`Framer::feed`]，每次返回本次可组成的完整帧；
/// 连接重建或需要丢弃残留半包时调用 [`Framer::reset`]。
pub trait Framer: Send {
    /// 喂入一段字节，返回新组成的完整帧列表。
    ///
    /// 参数非法或单帧超过 `maxFrameBytes` 时返回 `PARSE_FAILED`。
    fn feed(&mut self, data: &[u8]) -> Result<Vec<Vec<u8>>, CoreError>;

    /// 清空内部残留的半包缓冲。
    fn reset(&mut self);
}

/// 把字节编码为小写 HEX 字符串。
pub fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = Vec::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[(byte >> 4) as usize]);
        encoded.push(DIGITS[(byte & 0x0f) as usize]);
    }
    String::from_utf8(encoded).unwrap_or_default()
}

/// 解析 HEX 字符串。
///
/// 忽略空白字符，允许大小写混排；长度为奇数或含非法字符时返回 `Err(原因)`，
/// 由调用方映射为 `INVALID_ARGUMENT` 或 `INVALID_HEX`。
pub fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let mut digits = Vec::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_whitespace() {
            continue;
        }
        let digit = character
            .to_digit(16)
            .ok_or_else(|| format!("非法 HEX 字符：{character}"))?;
        digits.push(digit as u8);
    }
    if digits.len() % 2 != 0 {
        return Err("HEX 字符串长度必须为偶数".to_string());
    }
    Ok(digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (pair[0] << 4) | pair[1])
        .collect())
}

/// 在字节序列中查找子序列首次出现的位置。
pub(crate) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_is_lowercase() {
        let encoded = encode_hex(&[0x00, 0xab, 0xff]);
        assert_eq!(encoded, "00abff");
        assert_eq!(
            decode_hex("00 AB ff").expect("解析带空格 HEX"),
            vec![0x00, 0xab, 0xff]
        );
    }

    #[test]
    fn invalid_hex_is_rejected() {
        assert!(decode_hex("abc").is_err());
        assert!(decode_hex("zz").is_err());
    }

    #[test]
    fn find_subslice_reports_first_match() {
        assert_eq!(find_subslice(b"xxabyyab", b"ab"), Some(2));
        assert_eq!(find_subslice(b"xx", b"ab"), None);
    }
}
