//! 布局匹配、拆解与组装。
//!
//! 拆解结果模型（`ParsedFrame`、`ParsedField`、`ChecksumResult`、
//! `ParseStatus`、`FieldStatus`）复用 `message` 模块的公共定义，本模块
//! 只做重导出，禁止重复定义。

use crate::error::CoreError;
use crate::message::Direction;
use crate::pack::model::ProtocolPack;

pub mod encode;
pub mod r#match;
pub mod model;
pub mod parse;

pub use crate::message::{ChecksumResult, FieldStatus, ParseStatus, ParsedField, ParsedFrame};
pub use encode::{build_frame, BuildOptions, BuiltFrame};
pub use model::{BitfieldSpec, FieldKind, FieldSpec, Layout, LayoutMatcher, OffsetIntMatch};
pub use parse::parse_layout;
pub use parse::parse_layout_with_connection;
pub use parse::parse_layout_with_variables;

/// 按协议包配置拆解任意帧。
///
/// 先提取命令码并查命令名，再收集全部命中布局。只有一个命中时直接按该
/// 布局拆解；多个命中时逐个拆解，取消费字节最多者，并列取声明顺序靠前
/// 者，解析失败的布局不参与择优。没有布局命中时返回 `UNMATCHED`，只保
/// 留命令码与错误提示。
pub fn parse_frame(pack: &ProtocolPack, data: &[u8], direction: Direction) -> ParsedFrame {
    parse_frame_with_connection(pack, data, direction, None)
}

/// 按协议包配置拆解任意帧，并带上当前连接上下文。
pub fn parse_frame_with_connection(
    pack: &ProtocolPack,
    data: &[u8],
    direction: Direction,
    conn: Option<&crate::vars::ConnVarContext<'_>>,
) -> ParsedFrame {
    let command_code = crate::pack::command::extract_command(pack, data);
    let command_name = command_code
        .as_deref()
        .and_then(|code| pack.find_command(code))
        .map(|def| def.name_zh.clone());

    let matched: Vec<&Layout> = pack
        .layouts
        .iter()
        .filter(|layout| r#match::matches(layout, data, Some(direction), command_code.as_deref()))
        .collect();

    if matched.len() == 1 {
        return parse_layout_with_connection(
            matched[0],
            data,
            command_code,
            command_name,
            Some(&pack.checksums),
            &pack.variables,
            conn,
        );
    }

    if !matched.is_empty() {
        let mut best: Option<ParsedFrame> = None;
        let mut best_consumed = 0usize;
        for layout in &matched {
            let parsed = parse_layout_with_connection(
                layout,
                data,
                command_code.clone(),
                command_name.clone(),
                Some(&pack.checksums),
                &pack.variables,
                conn,
            );
            if parsed.status == ParseStatus::Failed {
                continue;
            }
            let consumed = data.len().saturating_sub(parsed.trailing_bytes);
            if best.is_none() || consumed > best_consumed {
                best = Some(parsed);
                best_consumed = consumed;
            }
        }
        if let Some(parsed) = best {
            return parsed;
        }
        return parse_layout_with_connection(
            matched[0],
            data,
            command_code,
            command_name,
            Some(&pack.checksums),
            &pack.variables,
            conn,
        );
    }

    ParsedFrame {
        status: ParseStatus::Unmatched,
        size: data.len(),
        layout_id: None,
        layout_name: None,
        command_code,
        command_name,
        fields: Vec::new(),
        checksums: Vec::new(),
        trailing_bytes: 0,
        error: Some("未匹配到布局".to_string()),
    }
}

/// 按显式布局 ID 拆解。
pub fn parse_with_layout(
    pack: &ProtocolPack,
    layout_id: &str,
    data: &[u8],
) -> Result<ParsedFrame, CoreError> {
    parse_with_layout_with_connection(pack, layout_id, data, None)
}

/// 按显式布局 ID 拆解，并带上当前连接上下文。
pub fn parse_with_layout_with_connection(
    pack: &ProtocolPack,
    layout_id: &str,
    data: &[u8],
    conn: Option<&crate::vars::ConnVarContext<'_>>,
) -> Result<ParsedFrame, CoreError> {
    let layout = pack
        .find_layout(layout_id)
        .ok_or_else(|| CoreError::not_found(format!("布局不存在：{layout_id}")))?;
    let command_code = crate::pack::command::extract_command(pack, data);
    let command_name = command_code
        .as_deref()
        .and_then(|code| pack.find_command(code))
        .map(|def| def.name_zh.clone());
    Ok(parse_layout_with_connection(
        layout,
        data,
        command_code,
        command_name,
        Some(&pack.checksums),
        &pack.variables,
        conn,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{FieldSpec, LayoutMatcher};
    use crate::pack::model::{CommandDef, CommandExtractor, Endian, IntKind};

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

    fn layout(id: &str, matcher: LayoutMatcher) -> Layout {
        Layout {
            id: id.to_string(),
            name: id.to_string(),
            matcher,
            fields: vec![field("value", FieldKind::U8, Some(0), Some(1))],
            checksums: None,
        }
    }

    fn range_layout(id: &str, min: usize, max: usize, length: usize) -> Layout {
        Layout {
            id: id.to_string(),
            name: id.to_string(),
            matcher: LayoutMatcher {
                command_code: Some("1".to_string()),
                length_min: Some(min),
                length_max: Some(max),
                ..LayoutMatcher::default()
            },
            fields: vec![field("body", FieldKind::HEX, Some(0), Some(length))],
            checksums: None,
        }
    }

    fn pack_with(layouts: Vec<Layout>) -> ProtocolPack {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.command = Some(CommandExtractor {
            offset: 0,
            length: 1,
            endian: Endian::None,
            kind: IntKind::U8,
        });
        pack.commands.push(CommandDef {
            code: "1".to_string(),
            name_zh: "命令".to_string(),
            name_en: None,
            direction: None,
        });
        pack.layouts = layouts;
        pack
    }

    #[test]
    fn parse_frame_uses_first_matching_layout() {
        let pack = pack_with(vec![
            layout(
                "first",
                LayoutMatcher {
                    command_code: Some("1".to_string()),
                    ..LayoutMatcher::default()
                },
            ),
            layout(
                "second",
                LayoutMatcher {
                    command_code: Some("1".to_string()),
                    ..LayoutMatcher::default()
                },
            ),
        ]);

        let parsed = parse_frame(&pack, &[0x01], Direction::Rx);
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.size, 1);
        assert_eq!(parsed.layout_id.as_deref(), Some("first"));
        assert_eq!(parsed.command_code.as_deref(), Some("1"));
        assert_eq!(parsed.command_name.as_deref(), Some("命令"));
        assert_eq!(parsed.trailing_bytes, 0);
    }

    #[test]
    fn length_range_dispatches_short_and_long_frames() {
        let pack = pack_with(vec![
            range_layout("short", 2, 2, 2),
            range_layout("long", 4, 4, 4),
        ]);

        let short = parse_frame(&pack, &[0x01, 0xaa], Direction::Rx);
        assert_eq!(short.layout_id.as_deref(), Some("short"));
        assert_eq!(short.trailing_bytes, 0);

        let long = parse_frame(&pack, &[0x01, 0xaa, 0xbb, 0xcc], Direction::Rx);
        assert_eq!(long.layout_id.as_deref(), Some("long"));
        assert_eq!(long.trailing_bytes, 0);
    }

    #[test]
    fn more_consumed_bytes_wins_without_ranges() {
        let pack = pack_with(vec![
            range_layout("short", 1, 1, 1),
            range_layout("long", 1, 4, 4),
        ]);
        let mut short = pack.layouts[0].clone();
        short.matcher.length_min = None;
        short.matcher.length_max = None;
        let mut long = pack.layouts[1].clone();
        long.matcher.length_min = None;
        long.matcher.length_max = None;
        let pack = pack_with(vec![short, long]);

        let parsed = parse_frame(&pack, &[0x01, 0xaa, 0xbb, 0xcc], Direction::Rx);
        assert_eq!(parsed.layout_id.as_deref(), Some("long"));
        assert_eq!(parsed.trailing_bytes, 0);
    }

    #[test]
    fn tie_keeps_declaration_order() {
        let pack = pack_with(vec![
            range_layout("first", 1, 1, 1),
            range_layout("second", 1, 1, 1),
        ]);
        let parsed = parse_frame(&pack, &[0x01], Direction::Rx);
        assert_eq!(parsed.layout_id.as_deref(), Some("first"));
    }

    #[test]
    fn variable_length_layout_consumes_whole_frame() {
        let mut variable = range_layout("variable", 1, 4, 0);
        variable.fields = vec![field("count", FieldKind::U8, Some(1), Some(1)), {
            let mut payload = field("payload", FieldKind::HEX, None, None);
            payload.length_from = Some("count".to_string());
            payload
        }];
        let pack = pack_with(vec![range_layout("fixed", 1, 1, 1), variable]);

        let parsed = parse_frame(&pack, &[0x01, 0x02, 0xaa, 0xbb], Direction::Rx);
        assert_eq!(parsed.layout_id.as_deref(), Some("variable"));
        assert_eq!(parsed.trailing_bytes, 0);
    }

    #[test]
    fn failed_layout_does_not_win() {
        let mut broken = range_layout("broken", 1, 4, 1);
        broken.fields = vec![field("missing", FieldKind::HEX, Some(5), Some(1))];
        let pack = pack_with(vec![broken, range_layout("good", 1, 4, 2)]);

        let parsed = parse_frame(&pack, &[0x01, 0xaa, 0xbb, 0xcc], Direction::Rx);
        assert_eq!(parsed.status, ParseStatus::Ok);
        assert_eq!(parsed.layout_id.as_deref(), Some("good"));
    }

    #[test]
    fn trailing_bytes_reports_unconsumed_tail() {
        let pack = pack_with(vec![range_layout("one", 1, 4, 1)]);
        let parsed = parse_frame(&pack, &[0x01, 0xaa, 0xbb, 0xcc], Direction::Rx);
        assert_eq!(parsed.layout_id.as_deref(), Some("one"));
        assert_eq!(parsed.trailing_bytes, 3);
    }

    #[test]
    fn unmatched_frame_keeps_command_info() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.command = Some(CommandExtractor {
            offset: 0,
            length: 1,
            endian: Endian::None,
            kind: IntKind::U8,
        });
        pack.layouts.push(layout(
            "only",
            LayoutMatcher {
                direction: Some(Direction::Tx),
                ..LayoutMatcher::default()
            },
        ));
        let parsed = parse_frame(&pack, &[0x02], Direction::Rx);
        assert_eq!(parsed.status, ParseStatus::Unmatched);
        assert_eq!(parsed.size, 1);
        assert!(parsed.layout_id.is_none());
        assert_eq!(parsed.command_code.as_deref(), Some("2"));
        assert_eq!(parsed.trailing_bytes, 0);
    }
}
