//! 命令码提取与命令字典查询。

use crate::pack::model::{CommandDef, ProtocolPack};

/// 按协议包的命令提取器读取命令码，输出十进制字符串。
///
/// 未配置提取器、偏移越界或类型与长度不匹配时返回 `None`。
pub fn extract_command(pack: &ProtocolPack, frame: &[u8]) -> Option<String> {
    let extractor = pack.command.as_ref()?;
    if extractor.length == 0 || extractor.length > 8 {
        return None;
    }
    if extractor.kind.width() != extractor.length {
        return None;
    }
    let end = extractor.offset.checked_add(extractor.length)?;
    let bytes = frame.get(extractor.offset..end)?;
    let value = extractor.endian.read_u64(bytes)?;
    Some(value.to_string())
}

/// 获取命令码对应的显示名称。
pub fn command_name<'a>(pack: &'a ProtocolPack, code: &str) -> Option<&'a str> {
    pack.find_command(code).map(|def| def.name_zh.as_str())
}

/// 查找命令定义。
pub fn find<'a>(pack: &'a ProtocolPack, code: &str) -> Option<&'a CommandDef> {
    pack.find_command(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::model::{CommandExtractor, Endian, IntKind};

    #[test]
    fn extract_command_respects_endian_and_kind() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.command = Some(CommandExtractor {
            offset: 1,
            length: 2,
            endian: Endian::Be,
            kind: IntKind::U16,
        });
        assert_eq!(
            extract_command(&pack, &[0x00, 0x01, 0x02]),
            Some("258".to_string())
        );

        pack.command = Some(CommandExtractor {
            offset: 1,
            length: 2,
            endian: Endian::Le,
            kind: IntKind::U16,
        });
        assert_eq!(
            extract_command(&pack, &[0x00, 0x01, 0x02]),
            Some("513".to_string())
        );

        pack.command = Some(CommandExtractor {
            offset: 2,
            length: 2,
            endian: Endian::Be,
            kind: IntKind::U16,
        });
        assert_eq!(extract_command(&pack, &[0x00, 0x01, 0x02]), None);
    }

    #[test]
    fn command_dictionary_lookup_works() {
        let mut pack = ProtocolPack::empty("p", "包");
        pack.commands.push(CommandDef {
            code: "102".to_string(),
            name_zh: "心跳上报".to_string(),
            name_en: Some("Heartbeat".to_string()),
            direction: None,
        });
        assert_eq!(command_name(&pack, "102"), Some("心跳上报"));
        assert!(find(&pack, "102").is_some());
        assert!(find(&pack, "999").is_none());
    }
}
