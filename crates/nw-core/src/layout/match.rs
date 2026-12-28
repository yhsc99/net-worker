//! 布局匹配。
//!
//! 按 DESIGN 9 的规则：方向、命令码、前缀、偏移整数条件与帧长范围全部
//! 满足才算命中；命中多个布局时由调用方按消费字节择优。

use crate::framing::decode_hex;
use crate::layout::model::{Layout, LayoutMatcher, OffsetIntMatch};
use crate::message::Direction;
use crate::pack::model::Endian;

/// 判断布局是否匹配当前帧。
pub fn matches(
    layout: &Layout,
    frame: &[u8],
    direction: Option<Direction>,
    command_code: Option<&str>,
) -> bool {
    matcher_matches(&layout.matcher, frame, direction, command_code)
}

/// 判断匹配条件是否全部成立。
pub fn matcher_matches(
    matcher: &LayoutMatcher,
    frame: &[u8],
    direction: Option<Direction>,
    command_code: Option<&str>,
) -> bool {
    if let Some(expected) = matcher.direction {
        if direction != Some(expected) {
            return false;
        }
    }
    if let Some(expected) = matcher.command_code.as_deref() {
        if command_code != Some(expected) {
            return false;
        }
    }
    if let Some(prefix) = matcher.prefix_hex.as_deref() {
        let Ok(bytes) = decode_hex(prefix) else {
            return false;
        };
        if !frame.starts_with(&bytes) {
            return false;
        }
    }
    if !length_in_range(matcher, frame.len()) {
        return false;
    }
    if let Some(condition) = &matcher.offset_int {
        if !offset_int_matches(condition, frame) {
            return false;
        }
    }
    true
}

/// 帧长是否落在可选闭区间内；未配置边界的一侧不限制。
fn length_in_range(matcher: &LayoutMatcher, length: usize) -> bool {
    if let Some(min) = matcher.length_min {
        if length < min {
            return false;
        }
    }
    if let Some(max) = matcher.length_max {
        if length > max {
            return false;
        }
    }
    true
}

/// 判断偏移整数条件是否成立。
fn offset_int_matches(condition: &OffsetIntMatch, frame: &[u8]) -> bool {
    if condition.bytes == 0 || condition.bytes > 8 {
        return false;
    }
    let Some(bytes) = frame.get(condition.offset..condition.offset + condition.bytes) else {
        return false;
    };
    // 偏移整数按无符号读取；与有符号期望值比较时统一转换为 i64。
    let Some(value) = condition.endian.read_u64(bytes) else {
        return false;
    };
    if condition.equals < 0 {
        false
    } else {
        value == condition.equals as u64
    }
}

/// 判断字节序是否可用于多字节整数。
pub fn endian_supported(endian: Endian) -> bool {
    matches!(endian, Endian::Le | Endian::Be | Endian::None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::LayoutMatcher;

    fn layout(matcher: LayoutMatcher) -> Layout {
        Layout {
            id: "l".to_string(),
            name: "布局".to_string(),
            matcher,
            fields: Vec::new(),
            checksums: None,
        }
    }

    #[test]
    fn empty_matcher_matches_everything() {
        let layout = layout(LayoutMatcher::default());
        assert!(matches(&layout, b"anything", Some(Direction::Rx), None));
    }

    #[test]
    fn direction_and_command_are_required() {
        let layout = layout(LayoutMatcher {
            direction: Some(Direction::Rx),
            command_code: Some("102".to_string()),
            ..LayoutMatcher::default()
        });
        assert!(matches(&layout, b"data", Some(Direction::Rx), Some("102")));
        assert!(!matches(&layout, b"data", Some(Direction::Tx), Some("102")));
        assert!(!matches(&layout, b"data", Some(Direction::Rx), Some("103")));
    }

    #[test]
    fn prefix_and_offset_int_are_checked() {
        let layout = layout(LayoutMatcher {
            prefix_hex: Some("aa55".to_string()),
            offset_int: Some(OffsetIntMatch {
                offset: 2,
                bytes: 2,
                endian: Endian::Be,
                equals: 0x0066,
            }),
            ..LayoutMatcher::default()
        });
        assert!(matches(&layout, &[0xaa, 0x55, 0x00, 0x66], None, None));
        assert!(!matches(&layout, &[0xaa, 0x55, 0x00, 0x67], None, None));
        assert!(!matches(&layout, &[0xaa], None, None));
    }

    #[test]
    fn length_range_is_inclusive() {
        let layout = layout(LayoutMatcher {
            length_min: Some(4),
            length_max: Some(6),
            ..LayoutMatcher::default()
        });
        assert!(!matches(&layout, &[0; 3], None, None));
        assert!(matches(&layout, &[0; 4], None, None));
        assert!(matches(&layout, &[0; 6], None, None));
        assert!(!matches(&layout, &[0; 7], None, None));
    }
}
