//! 现有协议包的读入再序列化回归：新增字段不得改变既有语义。

use std::path::PathBuf;

use nw_core::pack::model::ProtocolPack;

fn pack_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packs")
        .join(name)
}

/// 读入、序列化、再读入，模型与再次序列化结果必须完全一致。
fn assert_roundtrip(name: &str) {
    let path = pack_path(name);
    let bytes = std::fs::read(&path).expect("读取协议包");
    let pack: ProtocolPack = serde_json::from_slice(&bytes).expect("解析协议包");
    let serialized = serde_json::to_vec(&pack).expect("序列化协议包");
    let again: ProtocolPack = serde_json::from_slice(&serialized).expect("再次解析协议包");
    assert_eq!(pack, again, "{name} 读入再序列化语义不等价");
    assert_eq!(
        serde_json::to_vec(&again).expect("再次序列化协议包"),
        serialized,
        "{name} 往返序列化结果不稳定"
    );
    for layout in &pack.layouts {
        for field in &layout.fields {
            assert!(
                field.auto_length.is_none(),
                "{name} 的 {} 不应带 autoLength",
                field.name
            );
            assert!(
                field.scale_offset.is_none(),
                "{name} 的 {} 不应带 scaleOffset",
                field.name
            );
        }
    }
    let text = String::from_utf8(serialized).expect("UTF-8");
    assert!(
        !text.contains("autoLength"),
        "{name} 写入了未使用的 autoLength 键"
    );
    assert!(
        !text.contains("scaleOffset"),
        "{name} 写入了未使用的 scaleOffset 键"
    );
    assert!(
        !text.contains("lengthMin") && !text.contains("lengthMax"),
        "{name} 写入了未使用的帧长范围键"
    );
    for definition in &pack.checksums {
        assert!(
            definition.params.is_none(),
            "{name} 的校验 {} 不应带 params",
            definition.name
        );
    }
    for layout in &pack.layouts {
        for definition in layout.checksums.as_deref().unwrap_or(&[]) {
            assert!(
                definition.params.is_none(),
                "{name} 的布局校验 {} 不应带 params",
                definition.name
            );
        }
    }
}

#[test]
fn existing_packs_roundtrip_without_semantic_drift() {
    for name in ["demo-fictional.nwpkg.json"] {
        assert_roundtrip(name);
    }
}

#[test]
fn existing_packs_still_validate() {
    // 校验算法来自数据目录下的脚本；这里写入内嵌种子并加载注册表。
    let root = std::env::temp_dir().join(format!(
        "nw-pack-roundtrip-algo-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("创建算法临时目录");
    nw_core::algo::ensure_seed(&root).expect("写入默认算法");
    nw_core::algo::load_from(&root).expect("加载默认算法");
    for name in ["demo-fictional.nwpkg.json"] {
        let (pack, guide) = nw_core::pack::validate::validate_file_with_guide(pack_path(name))
            .unwrap_or_else(|error| panic!("{name} 校验失败：{error}"));
        assert!(!pack.guide.trim().is_empty());
        assert!(!guide.trim().is_empty(), "{name} 的说明正文不能为空");
    }
}

#[test]
fn auto_length_roundtrips_through_json() {
    let mut pack = ProtocolPack::empty("auto", "自动长度");
    let mut layout = nw_core::layout::model::Layout {
        id: "auto.main".to_string(),
        name: "自动长度布局".to_string(),
        matcher: nw_core::layout::model::LayoutMatcher {
            command_code: Some("1".to_string()),
            ..Default::default()
        },
        fields: Vec::new(),
        checksums: None,
    };
    layout.fields.push(nw_core::layout::model::FieldSpec {
        name: "len".to_string(),
        name_zh: "长度".to_string(),
        kind: nw_core::layout::model::FieldKind::U8,
        offset: None,
        length: Some(1),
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
        auto_length: Some(nw_core::layout::model::AutoLength {
            include_self: true,
            adjust: -1,
        }),
    });
    pack.layouts.push(layout);

    let bytes = serde_json::to_vec(&pack).expect("序列化");
    assert!(String::from_utf8_lossy(&bytes).contains("autoLength"));
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析");
    assert_eq!(pack, again);
}

#[test]
fn scale_offset_roundtrips_through_json() {
    let mut pack = ProtocolPack::empty("scale", "字段缩放");
    let mut layout = nw_core::layout::model::Layout {
        id: "scale.main".to_string(),
        name: "字段缩放布局".to_string(),
        matcher: nw_core::layout::model::LayoutMatcher {
            command_code: Some("1".to_string()),
            ..Default::default()
        },
        fields: Vec::new(),
        checksums: None,
    };
    layout.fields.push(nw_core::layout::model::FieldSpec {
        name: "temp".to_string(),
        name_zh: "温度".to_string(),
        kind: nw_core::layout::model::FieldKind::U8,
        offset: None,
        length: Some(1),
        length_from: None,
        rest: None,
        enum_map: None,
        scale: Some(1.0),
        scale_offset: Some(-50.0),
        unit: None,
        description: None,
        bitfields: None,
        count_from: None,
        fields: None,
        auto_length: None,
    });
    pack.layouts.push(layout);

    let bytes = serde_json::to_vec(&pack).expect("序列化");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"scaleOffset\":-50.0"), "序列化结果：{text}");
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析");
    assert_eq!(pack, again);
}

#[test]
fn connection_variables_roundtrip_through_json() {
    let mut pack = ProtocolPack::empty("connvars", "连接变量");
    pack.variables = vec![
        nw_core::vars::VariableDef {
            name: "pileNo".to_string(),
            name_zh: Some("枪号".to_string()),
            kind: nw_core::vars::VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: Some("设备铭牌上的枪号".to_string()),
            scope: None,
        },
        nw_core::vars::VariableDef {
            name: "count".to_string(),
            name_zh: Some("数量".to_string()),
            kind: nw_core::vars::VariableKind::Connection,
            value: Some(serde_json::json!("12")),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        },
    ];
    let bytes = serde_json::to_vec(&pack).expect("序列化");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"kind\":\"CONNECTION\""));
    assert!(text.contains("\"nameZh\":\"枪号\""));
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析");
    assert_eq!(pack, again);
    assert_eq!(
        again.variables[1].kind,
        nw_core::vars::VariableKind::Connection
    );
}

#[test]
fn variable_scope_roundtrips_and_old_pack_has_no_scope_key() {
    let mut old_pack = ProtocolPack::empty("old-conn", "旧连接变量");
    old_pack.variables.push(nw_core::vars::VariableDef {
        name: "pileNo".to_string(),
        name_zh: Some("枪号".to_string()),
        kind: nw_core::vars::VariableKind::Connection,
        value: None,
        initial: None,
        wrap: None,
        prompt: None,
        description: None,
        scope: None,
    });
    let old_bytes = serde_json::to_vec(&old_pack).expect("序列化旧包");
    let old_text = String::from_utf8_lossy(&old_bytes);
    assert!(!old_text.contains("\"scope\""));
    let old_again: ProtocolPack = serde_json::from_slice(&old_bytes).expect("解析旧包");
    assert_eq!(old_again.variables[0].connection_scope(), nw_core::vars::VariableScope::Client);

    let mut scoped = ProtocolPack::empty("scoped-conn", "分端变量");
    scoped.variables.push(nw_core::vars::VariableDef {
        name: "platformNo".to_string(),
        name_zh: Some("平台号".to_string()),
        kind: nw_core::vars::VariableKind::Connection,
        value: None,
        initial: None,
        wrap: None,
        prompt: None,
        description: None,
        scope: Some(nw_core::vars::VariableScope::Server),
    });
    let bytes = serde_json::to_vec(&scoped).expect("序列化分端包");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"scope\":\"SERVER\""));
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析分端包");
    assert_eq!(scoped, again);

    let invalid = serde_json::from_value::<nw_core::vars::VariableDef>(serde_json::json!({
        "name": "bad",
        "kind": "CONNECTION",
        "scope": "NOPE"
    }));
    assert!(invalid.is_err(), "非法适用端必须被拒绝");
}

#[test]
fn old_pack_without_new_variable_fields_keeps_json_shape() {
    let pack = ProtocolPack::empty("old", "旧包");
    let bytes = serde_json::to_vec(&pack).expect("序列化");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("\"nameZh\""));
    assert!(text.contains("\"variables\":[]"));
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析");
    assert!(again.variables.is_empty());
    assert_eq!(pack, again);
}

#[test]
fn length_range_roundtrips_through_json() {
    let mut pack = ProtocolPack::empty("range", "帧长范围");
    let layout = nw_core::layout::model::Layout {
        id: "range.main".to_string(),
        name: "帧长范围布局".to_string(),
        matcher: nw_core::layout::model::LayoutMatcher {
            command_code: Some("1".to_string()),
            length_min: Some(4),
            length_max: Some(8),
            ..Default::default()
        },
        fields: Vec::new(),
        checksums: None,
    };
    pack.layouts.push(layout);

    let bytes = serde_json::to_vec(&pack).expect("序列化");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"lengthMin\":4"));
    assert!(text.contains("\"lengthMax\":8"));
    let again: ProtocolPack = serde_json::from_slice(&bytes).expect("解析");
    assert_eq!(pack, again);
}
