//! 分帧注册表。
//!
//! [`create_framer`] 是 DESIGN 6.4 约定的注册表入口，按 `kind` 分发到内置实现。
//! `kind` 不区分大小写，未知类型返回 `INVALID_ARGUMENT`。

use crate::error::CoreError;

use super::length_prefix::LengthPrefixFramer;
use super::line::LineFramer;
use super::raw::RawFramer;
use super::{Framer, FramingConfig};

/// 内置分帧类型列表。
pub const KINDS: [&str; 3] = ["RAW", "LENGTH_PREFIX", "LINE"];

/// 按配置创建分帧器。
///
/// `kind` 未知或 `params` 非法时返回 `INVALID_ARGUMENT`。
pub fn create_framer(config: &FramingConfig) -> Result<Box<dyn Framer>, CoreError> {
    let kind = config.kind.trim().to_ascii_uppercase();
    match kind.as_str() {
        "RAW" => Ok(Box::new(RawFramer)),
        "LENGTH_PREFIX" => LengthPrefixFramer::from_params(&config.params),
        "LINE" => LineFramer::from_params(&config.params),
        other => Err(CoreError::invalid_argument(format!(
            "未知分帧类型：{other}（支持 {}）",
            KINDS.join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use serde_json::json;

    #[test]
    fn raw_is_created_by_default_entry() {
        let framer = create_framer(&FramingConfig::raw()).expect("创建 RAW");
        let mut framer = framer;
        assert_eq!(
            framer.feed(b"abc").expect("RAW 分帧"),
            vec![b"abc".to_vec()]
        );
    }

    #[test]
    fn kind_is_case_insensitive() {
        let config = FramingConfig {
            kind: "line".to_string(),
            params: json!({ "delimiterHex": "0A", "maxFrameBytes": 16 }),
        };
        assert!(create_framer(&config).is_ok());
    }

    #[test]
    fn unknown_kind_returns_invalid_argument() {
        let config = FramingConfig {
            kind: "FIXED".to_string(),
            params: json!({}),
        };
        let error = create_framer(&config).err().expect("未知类型应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }
}
