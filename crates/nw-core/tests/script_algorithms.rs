//! 脚本算法端到端回归：加载、清单校验、参数绑定、拆解与组装。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use nw_core::algo::{self, hash};
use nw_core::checksum::{self, ChecksumDef};
use nw_core::error::ErrorCode;
use nw_core::layout::{self, BuildOptions};
use nw_core::message::ParseStatus;
use nw_core::pack::model::{Endian, ProtocolPack};
use nw_core::vars::VarRuntime;
use serde_json::{json, Value};

/// 全局注册表在用例之间共享，串行执行。
static TEST_LOCK: Mutex<()> = Mutex::new(());

/// 独立临时数据目录，测试结束时自动删除。
struct TempRoot(PathBuf);

impl std::ops::Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 独立临时数据目录。
fn temp_root(label: &str) -> TempRoot {
    let root = std::env::temp_dir().join(format!("nw-d1-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("创建临时目录");
    algo::ensure_seed(&root).expect("写入默认算法种子");
    TempRoot(root)
}

/// 写一个合法的脚本算法。
#[allow(clippy::too_many_arguments)]
fn write_script(
    data_root: &Path,
    id: &str,
    source: &str,
    width: usize,
    params: Value,
    timeout_ms: u64,
    memory_limit: usize,
    max_output: usize,
) {
    let directory = data_root.join("algorithms").join(id);
    std::fs::create_dir_all(&directory).expect("创建算法目录");
    std::fs::write(directory.join("main.lua"), source.as_bytes()).expect("写入脚本");
    let manifest = json!({
        "schemaVersion": 1,
        "id": id,
        "name": id,
        "version": "1.0.0",
        "apiVersion": 1,
        "entry": "main.lua",
        "function": "process",
        "kind": "checksum",
        "width": width,
        "timeoutMs": timeout_ms,
        "memoryLimitBytes": memory_limit,
        "maxOutputBytes": max_output,
        "allowedLibs": ["string", "table", "math", "utf8"],
        "params": params,
        "scriptSha256": hash::hex_digest(source.as_bytes()),
        "deterministic": true,
    });
    write_manifest(&directory, &manifest);
}

/// 写出任意清单，用于构造无效用例。
fn write_manifest(directory: &Path, manifest: &Value) {
    let text = serde_json::to_string_pretty(manifest).expect("序列化清单");
    std::fs::write(directory.join("manifest.json"), text.as_bytes()).expect("写入清单");
}

/// 原始脚本：逐字节累加和。
const SUM8_SCRIPT: &str = r#"
return function(frame, params)
    local sum = 0
    for index = 1, #frame do
        sum = (sum + string.byte(frame, index)) % 256
    end
    return string.char(sum)
end
"#;

/// CRC-16/MODBUS，返回 2 字节小端。
const CRC16_SCRIPT: &str = r#"
return function(frame, params)
    local byte = string.byte
    local crc = params.init
    for index = 1, #frame do
        crc = crc ~ byte(frame, index)
        for _ = 1, 8 do
            if crc & 1 ~= 0 then
                crc = (crc >> 1) ~ params.poly
            else
                crc = crc >> 1
            end
        end
    end
    crc = crc & params.mask
    return string.char(crc & 0xFF, (crc >> 8) & 0xFF)
end
"#;

/// 8 位累加和（对应 Java CheckSumUtil：cmd 4 字节大端 + 数据）。
const SUM8_CMD_SCRIPT: &str = r#"
return function(frame, params)
    local cmd = params.cmd
    local sum = 0
    sum = sum + ((cmd >> 24) & 0xFF)
    sum = sum + ((cmd >> 16) & 0xFF)
    sum = sum + ((cmd >> 8) & 0xFF)
    sum = sum + (cmd & 0xFF)
    for index = 1, #frame do
        sum = sum + string.byte(frame, index)
    end
    return string.char(sum & 0xFF)
end
"#;

/// 装载常用脚本。
fn install_common(root: &Path) {
    write_script(
        root,
        "lua_sum8",
        SUM8_SCRIPT,
        1,
        json!([]),
        50,
        4 * 1024 * 1024,
        4096,
    );
    write_script(
        root,
        "lua_crc16",
        CRC16_SCRIPT,
        2,
        json!([
            {"name": "poly", "type": "integer", "required": true, "secret": false},
            {"name": "init", "type": "integer", "required": true, "secret": false},
            {"name": "mask", "type": "integer", "required": true, "secret": false}
        ]),
        50,
        4 * 1024 * 1024,
        4096,
    );
    write_script(
        root,
        "lua_sum8_cmd",
        SUM8_CMD_SCRIPT,
        1,
        json!([{"name": "cmd", "type": "integer", "required": true, "secret": false}]),
        50,
        4 * 1024 * 1024,
        4096,
    );
}

/// 脚本 CRC 协议包。
fn crc_pack(algorithm: &str, endian: &str, params: Option<Value>) -> ProtocolPack {
    let mut checksum = json!({
        "name": "crc",
        "algorithm": algorithm,
        "rangeFrom": 0,
        "rangeTo": -3,
        "writeOffset": -2,
        "writeBytes": 2,
        "endian": endian,
    });
    if let Some(params) = params {
        checksum["params"] = params;
    }
    let pack = json!({
        "schemaVersion": "1.0",
        "kind": "net-worker-protocol-pack",
        "id": "script-crc",
        "name": "脚本 CRC",
        "version": "1.0.0",
        "protocol": "TEST",
        "guide": "script-crc.md",
        "layouts": [{
            "id": "main",
            "name": "主布局",
            "matcher": {},
            "fields": [
                {"name": "body", "nameZh": "负载", "kind": "HEX", "length": 4},
                {"name": "tail", "nameZh": "校验", "kind": "HEX", "length": 2}
            ]
        }],
        "variables": [
            {"name": "poly", "kind": "CONSTANT", "value": 40961},
            {"name": "init", "kind": "CONSTANT", "value": 65535},
            {"name": "mask", "kind": "CONSTANT", "value": 65535}
        ],
        "checksums": [checksum]
    });
    serde_json::from_value(pack).expect("解析协议包")
}

/// 组装一个布局；`tail` 为校验字段的占位字节。
fn build(
    pack: &ProtocolPack,
    body: &str,
    tail: &str,
) -> (String, nw_core::layout::BuiltFrame) {
    let values: serde_json::Map<String, Value> = json!({"body": body, "tail": tail})
        .as_object()
        .cloned()
        .unwrap_or_default();
    let options = BuildOptions {
        layout_id: Some("main"),
        template_id: None,
        values: Some(&values),
        variable_values: None,
        conn_vars: None,
        connection_name: None,
        zero_fill_missing: false,
    };
    let mut runtime = VarRuntime::new();
    let built = layout::build_frame(pack, &options, None, &mut runtime).expect("组装");
    (built.data_hex.clone(), built)
}

#[test]
fn script_crc_matches_builtin_and_reports_unverified_for_input_variables() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("crc");
    install_common(&root);
    algo::load_from(&root).expect("加载算法");

    let script_pack = crc_pack(
        "lua_crc16",
        "NONE",
        Some(json!({"poly": "poly", "init": "init", "mask": "mask"})),
    );
    nw_core::pack::validate(&script_pack).expect("脚本协议包应通过校验");

    let builtin_pack = crc_pack("CRC16_MODBUS", "LE", None);
    let (script_hex, script_built) = build(&script_pack, "31323334", "0000");
    let (builtin_hex, _) = build(&builtin_pack, "31323334", "0000");
    assert_eq!(script_hex, builtin_hex, "脚本与内置 CRC 应逐字节一致");
    assert_eq!(script_built.parse.status, ParseStatus::Ok);
    let result = &script_built.parse.checksums[0];
    assert!(result.verified);
    assert!(result.passed);

    let corrupted = format!("{}ff", &script_hex[..script_hex.len() - 2]);
    let parsed = layout::parse_frame(
        &script_pack,
        &nw_core::framing::decode_hex(&corrupted).expect("HEX"),
        nw_core::message::Direction::Rx,
    );
    assert!(!parsed.checksums[0].passed);

    // 同一布局改用输入变量：拆解只接受常量，标记未校验而不是失败。
    let mut dynamic = script_pack.clone();
    dynamic.variables[0].kind = nw_core::vars::VariableKind::Input;
    if let Some(params) = dynamic.checksums[0].params.as_mut() {
        params.insert("poly".to_string(), "poly".to_string());
    }
    let parsed = layout::parse_frame(
        &dynamic,
        &nw_core::framing::decode_hex(&script_hex).expect("HEX"),
        nw_core::message::Direction::Rx,
    );
    assert_eq!(parsed.status, ParseStatus::Ok);
    assert!(!parsed.checksums[0].verified);
    assert!(parsed.checksums[0].note.is_some());

    // 连接变量绑定：按连接取值校验；缺值时标未校验，帧状态不降级。
    let mut connected = script_pack.clone();
    connected.variables.push(nw_core::vars::VariableDef {
        name: "secret".to_string(),
        name_zh: Some("密钥".to_string()),
        kind: nw_core::vars::VariableKind::Connection,
        value: None,
        initial: None,
        wrap: None,
        prompt: None,
        description: None,
        scope: None,
    });
    if let Some(params) = connected.checksums[0].params.as_mut() {
        params.insert("poly".to_string(), "secret".to_string());
    }
    let conn_vars = std::collections::BTreeMap::from([(
        "secret".to_string(),
        "40961".to_string(),
    )]);
    let conn = nw_core::vars::ConnVarContext {
        values: &conn_vars,
        connection_name: "一号枪",
    };
    let parsed = layout::parse_frame_with_connection(
        &connected,
        &nw_core::framing::decode_hex(&script_hex).expect("HEX"),
        nw_core::message::Direction::Rx,
        Some(&conn),
    );
    assert_eq!(parsed.status, ParseStatus::Ok);
    assert!(parsed.checksums[0].verified);
    assert!(parsed.checksums[0].passed);

    let empty = std::collections::BTreeMap::new();
    let missing = nw_core::vars::ConnVarContext {
        values: &empty,
        connection_name: "二号枪",
    };
    let parsed = layout::parse_frame_with_connection(
        &connected,
        &nw_core::framing::decode_hex(&script_hex).expect("HEX"),
        nw_core::message::Direction::Rx,
        Some(&missing),
    );
    assert_eq!(parsed.status, ParseStatus::Ok);
    assert!(!parsed.checksums[0].verified);
    let note = parsed.checksums[0].note.as_deref().unwrap_or("");
    assert!(note.contains("密钥"));
    assert!(note.contains("二号枪"));
}

#[test]
fn sum8_script_matches_builtin_and_java_vectors() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("vectors");
    install_common(&root);
    algo::load_from(&root).expect("加载算法");

    let script_pack = json!({
        "schemaVersion": "1.0",
        "kind": "net-worker-protocol-pack",
        "id": "script-sum8",
        "name": "脚本累加和",
        "version": "1.0.0",
        "protocol": "TEST",
        "guide": "script-sum8.md",
        "layouts": [{
            "id": "main",
            "name": "主布局",
            "matcher": {},
            "fields": [
                {"name": "body", "nameZh": "负载", "kind": "HEX", "length": 6},
                {"name": "tail", "nameZh": "校验", "kind": "HEX", "length": 1}
            ]
        }],
        "checksums": [{
            "name": "sum",
            "algorithm": "lua_sum8",
            "rangeFrom": 0,
            "rangeTo": -2,
            "writeOffset": -1,
            "writeBytes": 1,
            "endian": "NONE"
        }]
    });
    let script_pack: ProtocolPack = serde_json::from_value(script_pack).expect("脚本包");
    let mut builtin_pack = script_pack.clone();
    builtin_pack.checksums[0].algorithm = "SUM8".to_string();
    nw_core::pack::validate(&script_pack).expect("脚本包校验");

    let (script_hex, built) = build(&script_pack, "010203040506", "00");
    let (builtin_hex, _) = build(&builtin_pack, "010203040506", "00");
    assert_eq!(script_hex, builtin_hex);
    assert!(built.parse.checksums[0].passed);

    // Java CheckSumUtil 黄金向量（spike 报告 5.2）。
    let vectors = [
        (0x0000_0001u32, "", "01"),
        (0x1234_5678, "010203FE", "18"),
        (0x0000_0003, "DEADBEEF", "3B"),
        (0x7FFF_FFFF, "00FF", "7B"),
    ];
    for (cmd, input, expected) in vectors {
        let report = algo::test_algorithm(
            "lua_sum8_cmd",
            input,
            Some(&json!({"cmd": cmd}).as_object().cloned().unwrap_or_default()),
        )
        .expect("自测");
        assert_eq!(report.output_hex, expected.to_ascii_lowercase());
    }

    let crc_vectors = [
        ("", "ffff"),
        ("313233343536373839", "374b"),
        ("00010203040506070809", "7445"),
        ("010300000001840A", "0000"),
        ("E4BA91E5BFABE58585312E38", "2fa1"),
        ("DEADBEEF00112233445566778899AABB", "569f"),
    ];
    for (input, expected) in crc_vectors {
        let report = algo::test_algorithm(
            "lua_crc16",
            input,
            Some(
                &json!({"poly": 40961, "init": 65535, "mask": 65535})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            ),
        )
        .expect("自测");
        assert_eq!(report.output_hex, expected, "输入 {input}");
    }
}

#[test]
fn invalid_manifests_are_skipped_individually() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("invalid");
    install_common(&root);
    let algorithms = root.join("algorithms");

    // 哈希不符。
    let bad_hash = algorithms.join("bad-hash");
    std::fs::create_dir_all(&bad_hash).expect("目录");
    std::fs::write(bad_hash.join("main.lua"), SUM8_SCRIPT.as_bytes()).expect("脚本");
    write_manifest(
        &bad_hash,
        &json!({
            "schemaVersion": 1, "id": "bad-hash", "version": "1.0.0", "apiVersion": 1,
            "entry": "main.lua", "function": "process", "kind": "checksum", "width": 1,
            "timeoutMs": 50, "memoryLimitBytes": 4194304, "maxOutputBytes": 16,
            "allowedLibs": ["string"], "params": [],
            "scriptSha256": "0".repeat(64), "deterministic": true
        }),
    );

    // id 与目录不一致。
    let bad_id = algorithms.join("bad-id");
    std::fs::create_dir_all(&bad_id).expect("目录");
    std::fs::write(bad_id.join("main.lua"), SUM8_SCRIPT.as_bytes()).expect("脚本");
    write_manifest(
        &bad_id,
        &json!({
            "schemaVersion": 1, "id": "other-id", "version": "1.0.0", "apiVersion": 1,
            "entry": "main.lua", "function": "process", "kind": "checksum", "width": 1,
            "timeoutMs": 50, "memoryLimitBytes": 4194304, "maxOutputBytes": 16,
            "allowedLibs": ["string"], "params": [],
            "scriptSha256": hash::hex_digest(SUM8_SCRIPT.as_bytes()), "deterministic": true
        }),
    );

    // apiVersion 不兼容。
    let bad_api = algorithms.join("bad-api");
    std::fs::create_dir_all(&bad_api).expect("目录");
    std::fs::write(bad_api.join("main.lua"), SUM8_SCRIPT.as_bytes()).expect("脚本");
    write_manifest(
        &bad_api,
        &json!({
            "schemaVersion": 1, "id": "bad-api", "version": "1.0.0", "apiVersion": 2,
            "entry": "main.lua", "function": "process", "kind": "checksum", "width": 1,
            "timeoutMs": 50, "memoryLimitBytes": 4194304, "maxOutputBytes": 16,
            "allowedLibs": ["string"], "params": [],
            "scriptSha256": hash::hex_digest(SUM8_SCRIPT.as_bytes()), "deterministic": true
        }),
    );

    // width 超范围。
    let wide = algorithms.join("wide");
    std::fs::create_dir_all(&wide).expect("目录");
    std::fs::write(wide.join("main.lua"), SUM8_SCRIPT.as_bytes()).expect("脚本");
    write_manifest(
        &wide,
        &json!({
            "schemaVersion": 1, "id": "wide", "version": "1.0.0", "apiVersion": 1,
            "entry": "main.lua", "function": "process", "kind": "checksum", "width": 9,
            "timeoutMs": 50, "memoryLimitBytes": 4194304, "maxOutputBytes": 16,
            "allowedLibs": ["string"], "params": [],
            "scriptSha256": hash::hex_digest(SUM8_SCRIPT.as_bytes()), "deterministic": true
        }),
    );

    // 库白名单外。
    let bad_libs = algorithms.join("bad-libs");
    std::fs::create_dir_all(&bad_libs).expect("目录");
    std::fs::write(bad_libs.join("main.lua"), SUM8_SCRIPT.as_bytes()).expect("脚本");
    write_manifest(
        &bad_libs,
        &json!({
            "schemaVersion": 1, "id": "bad-libs", "version": "1.0.0", "apiVersion": 1,
            "entry": "main.lua", "function": "process", "kind": "checksum", "width": 1,
            "timeoutMs": 50, "memoryLimitBytes": 4194304, "maxOutputBytes": 16,
            "allowedLibs": ["os"], "params": [],
            "scriptSha256": hash::hex_digest(SUM8_SCRIPT.as_bytes()), "deterministic": true
        }),
    );

    // 与内置算法同名不再是冲突：内置算法本身就是脚本，重名由目录名与
    // 清单 id 唯一性保证。

    let report = algo::load_from(&root).expect("加载不受影响");
    assert!(report.loaded.contains(&"lua_sum8".to_string()));
    let skipped: Vec<&str> = report
        .skipped
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    for expected in ["bad-hash", "bad-id", "bad-api", "wide", "bad-libs"] {
        assert!(skipped.contains(&expected), "缺少跳过项 {expected}");
    }
    assert!(report.skipped.iter().all(|item| !item.reason.is_empty()));
    assert!(checksum::is_supported("SUM8"));
    assert_eq!(
        algo::test_algorithm("bad-hash", "", None)
            .expect_err("清单无效")
            .code,
        ErrorCode::AlgorithmInvalid
    );
}

#[test]
fn pack_validation_rejects_bad_script_params() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("params");
    install_common(&root);
    algo::load_from(&root).expect("加载算法");

    let missing = crc_pack(
        "lua_crc16",
        "NONE",
        Some(json!({"poly": "poly", "mask": "mask"})),
    );
    assert_eq!(
        nw_core::pack::validate(&missing).expect_err("缺必填参数").code,
        ErrorCode::PackInvalid
    );

    let unknown_variable = crc_pack(
        "lua_crc16",
        "NONE",
        Some(json!({"poly": "missing", "init": "init", "mask": "mask"})),
    );
    assert_eq!(
        nw_core::pack::validate(&unknown_variable)
            .expect_err("变量不存在")
            .code,
        ErrorCode::PackInvalid
    );

    let undeclared = crc_pack(
        "lua_crc16",
        "NONE",
        Some(json!({"poly": "poly", "init": "init", "mask": "mask", "extra": "poly"})),
    );
    assert_eq!(
        nw_core::pack::validate(&undeclared)
            .expect_err("参数未声明")
            .code,
        ErrorCode::PackInvalid
    );

    let builtin_with_params = crc_pack(
        "CRC16_MODBUS",
        "LE",
        Some(json!({"poly": "poly"})),
    );
    assert_eq!(
        nw_core::pack::validate(&builtin_with_params)
            .expect_err("内置带 params")
            .code,
        ErrorCode::PackInvalid
    );

    let wrong_endian = crc_pack(
        "lua_crc16",
        "LE",
        Some(json!({"poly": "poly", "init": "init", "mask": "mask"})),
    );
    assert_eq!(
        nw_core::pack::validate(&wrong_endian)
            .expect_err("脚本字节序")
            .code,
        ErrorCode::PackInvalid
    );

    let mut wrong_width = crc_pack(
        "lua_crc16",
        "NONE",
        Some(json!({"poly": "poly", "init": "init", "mask": "mask"})),
    );
    wrong_width.checksums[0].write_bytes = 1;
    assert_eq!(
        nw_core::pack::validate(&wrong_width)
            .expect_err("写入宽度")
            .code,
        ErrorCode::PackInvalid
    );
}

#[test]
fn runtime_failures_have_distinct_codes_and_secrets_stay_hidden() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("failures");
    write_script(
        &root,
        "lua_timeout",
        "return function(frame, params) while true do end end",
        1,
        json!([]),
        10,
        4 * 1024 * 1024,
        16,
    );
    write_script(
        &root,
        "lua_memory",
        "return function(frame, params) return string.rep('x', 8 * 1024 * 1024) end",
        1,
        json!([]),
        50,
        1024 * 1024,
        16,
    );
    write_script(
        &root,
        "lua_error",
        "return function(frame, params) error('boom') end",
        1,
        json!([]),
        50,
        4 * 1024 * 1024,
        16,
    );
    write_script(
        &root,
        "lua_output",
        "return function(frame, params) return string.rep('z', 100) end",
        1,
        json!([]),
        50,
        4 * 1024 * 1024,
        8,
    );
    write_script(
        &root,
        "lua_secret",
        "return function(frame, params) error('boom ' .. params.key) end",
        1,
        json!([{"name": "key", "type": "string", "required": true, "secret": true}]),
        50,
        4 * 1024 * 1024,
        16,
    );
    let report = algo::load_from(&root).expect("加载");
    assert_eq!(report.loaded.len(), 11, "六个默认算法加五个自测脚本");

    assert_eq!(
        algo::test_algorithm("lua_timeout", "", None)
            .expect_err("超时")
            .code,
        ErrorCode::AlgorithmTimeout
    );
    assert_eq!(
        algo::test_algorithm("lua_memory", "", None)
            .expect_err("内存")
            .code,
        ErrorCode::AlgorithmMemoryLimit
    );
    assert_eq!(
        algo::test_algorithm("lua_error", "", None)
            .expect_err("脚本错误")
            .code,
        ErrorCode::AlgorithmScriptError
    );
    assert_eq!(
        algo::test_algorithm("lua_output", "", None)
            .expect_err("输出超限")
            .code,
        ErrorCode::AlgorithmOutputTooLarge
    );

    let error = algo::test_algorithm(
        "lua_secret",
        "",
        Some(&json!({"key": "TOPSECRET"}).as_object().cloned().unwrap_or_default()),
    )
    .expect_err("脚本错误");
    assert_eq!(error.code, ErrorCode::AlgorithmScriptError);
    assert!(!error.message.contains("TOPSECRET"));
    assert!(!format!("{error:?}").contains("TOPSECRET"));

    assert_eq!(
        algo::test_algorithm("lua_sum8", "", None)
            .expect_err("未知")
            .code,
        ErrorCode::NotFound
    );
}

#[test]
fn params_are_typed_and_required_before_script_runs() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("typed");
    write_script(
        &root,
        "lua_typed",
        "return function(frame, params) return string.char(#params.tag) end",
        1,
        json!([{"name": "tag", "type": "bytes", "required": true, "secret": false}]),
        50,
        4 * 1024 * 1024,
        16,
    );
    algo::load_from(&root).expect("加载");

    let report = algo::test_algorithm(
        "lua_typed",
        "00",
        Some(&json!({"tag": "DEADBEEF"}).as_object().cloned().unwrap_or_default()),
    )
    .expect("自测");
    assert_eq!(report.output_hex, "04");

    let error = algo::test_algorithm(
        "lua_typed",
        "00",
        Some(&json!({"tag": "zz"}).as_object().cloned().unwrap_or_default()),
    )
    .expect_err("非法 HEX");
    assert_eq!(error.code, ErrorCode::InvalidArgument);

    let error = algo::test_algorithm("lua_typed", "00", None).expect_err("缺参数");
    assert_eq!(error.code, ErrorCode::InvalidArgument);
}

/// 改写指定脚本算法的入口文件，保持清单指纹不变以模拟用户改脚本。
fn rewrite_entry(root: &Path, id: &str, source: &str) -> PathBuf {
    let path = root.join("algorithms").join(id).join("main.lua");
    std::fs::write(&path, source.as_bytes()).expect("改脚本");
    path
}

#[test]
fn reload_updates_stale_script_fingerprint() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("reload-update");
    install_common(&root);
    algo::load_from(&root).expect("首次加载");

    let changed = "return function(frame, params) return string.char(0x42) end";
    rewrite_entry(&root, "lua_sum8", changed);

    let report = algo::reload_from(&root).expect("重新加载");
    assert!(report.updated.contains(&"lua_sum8".to_string()));
    assert!(report.loaded.contains(&"lua_sum8".to_string()));

    let manifest_text = std::fs::read_to_string(
        root.join("algorithms").join("lua_sum8").join("manifest.json"),
    )
    .expect("读清单");
    assert!(
        manifest_text.contains(&hash::hex_digest(changed.as_bytes())),
        "清单指纹应已更新：{manifest_text}"
    );

    let result = algo::test_algorithm("lua_sum8", "0102", None).expect("自测新脚本");
    assert_eq!(result.output_hex, "42");
}

#[test]
fn startup_scan_is_read_only_on_fingerprint_mismatch() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("startup-readonly");
    install_common(&root);
    let manifest_path = root.join("algorithms").join("lua_sum8").join("manifest.json");
    let before = std::fs::read(&manifest_path).expect("读清单");

    rewrite_entry(
        &root,
        "lua_sum8",
        "return function(frame, params) return string.char(0x42) end",
    );

    let report = algo::load_from(&root).expect("启动扫描");
    assert!(report.updated.is_empty(), "启动扫描不得写回指纹");
    let skipped = report
        .skipped
        .iter()
        .find(|item| item.id == "lua_sum8")
        .expect("指纹不一致应被跳过");
    assert!(skipped.reason.contains("scriptSha256"), "原因：{}", skipped.reason);

    let after = std::fs::read(&manifest_path).expect("读清单");
    assert_eq!(before, after, "启动扫描不得改写清单");
    assert_eq!(
        algo::test_algorithm("lua_sum8", "", None)
            .expect_err("未加载")
            .code,
        ErrorCode::AlgorithmInvalid
    );
}

#[test]
fn reload_skips_when_manifest_cannot_be_written() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("reload-readonly");
    install_common(&root);
    algo::load_from(&root).expect("首次加载");
    let manifest_path = root.join("algorithms").join("lua_sum8").join("manifest.json");
    let before = std::fs::read(&manifest_path).expect("读清单");

    rewrite_entry(
        &root,
        "lua_sum8",
        "return function(frame, params) return string.char(0x42) end",
    );

    let mut permissions = std::fs::metadata(&manifest_path)
        .expect("清单元数据")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&manifest_path, permissions).expect("设为只读");

    let report = algo::reload_from(&root).expect("写回失败不应中断重载");
    let skipped = report
        .skipped
        .iter()
        .find(|item| item.id == "lua_sum8")
        .expect("只读清单应被跳过");
    assert!(
        skipped.reason.contains("无法写回"),
        "原因应可读：{}",
        skipped.reason
    );
    assert!(!report.updated.contains(&"lua_sum8".to_string()));

    let after = std::fs::read(&manifest_path).expect("读清单");
    assert_eq!(before, after, "写回失败时清单必须保持原样");

    let mut permissions = std::fs::metadata(&manifest_path)
        .expect("清单元数据")
        .permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(&manifest_path, permissions).expect("恢复可写");
}

#[test]
fn modbus_endian_is_a_system_parameter() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("endian");
    algo::load_from(&root).expect("加载种子");

    let be = algo::test_algorithm(
        "CRC16_MODBUS",
        "31323334",
        Some(&json!({ "endian": "BE" }).as_object().cloned().unwrap_or_default()),
    )
    .expect("大端自测");
    let le = algo::test_algorithm(
        "CRC16_MODBUS",
        "31323334",
        Some(&json!({ "endian": "LE" }).as_object().cloned().unwrap_or_default()),
    )
    .expect("小端自测");
    let none = algo::test_algorithm("CRC16_MODBUS", "31323334", None).expect("默认自测");
    assert_eq!(be.output_hex, "30ba");
    assert_eq!(le.output_hex, "ba30");
    assert_eq!(none.output_hex, "30ba", "NONE 与历史大端行为一致");

    let le_pack = crc_pack("CRC16_MODBUS", "LE", None);
    let be_pack = crc_pack("CRC16_MODBUS", "BE", None);
    nw_core::pack::validate(&le_pack).expect("小端协议包校验");
    nw_core::pack::validate(&be_pack).expect("大端协议包校验");
    let (le_hex, le_built) = build(&le_pack, "31323334", "0000");
    let (be_hex, be_built) = build(&be_pack, "31323334", "0000");
    assert_eq!(&le_hex[le_hex.len() - 4..], "ba30");
    assert_eq!(&be_hex[be_hex.len() - 4..], "30ba");
    assert!(le_built.parse.checksums[0].passed);
    assert!(be_built.parse.checksums[0].passed);
}

#[test]
#[ignore = "性能测量，手动运行：cargo test -p nw-core --release --test script_algorithms measure_seed_crc -- --ignored --nocapture"]
fn measure_seed_crc_1kib() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = temp_root("perf");
    algo::load_from(&root).expect("加载种子");
    let input = "00".repeat(1024);
    for id in ["crc16_modbus", "crc16_ccitt_false", "crc32", "sum8"] {
        let mut samples = Vec::new();
        for _ in 0..30 {
            let report = algo::test_algorithm(id, &input, None).expect("自测");
            samples.push(report.elapsed_ms);
        }
        samples.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
        let average = samples.iter().sum::<f64>() / samples.len() as f64;
        println!(
            "{id}: 1 KiB frame avg {average:.3} ms, median {:.3} ms, max {:.3} ms",
            samples[samples.len() / 2],
            samples[samples.len() - 1]
        );
    }
}

#[test]
fn checksum_def_params_are_optional_in_json() {
    let def: ChecksumDef = serde_json::from_value(json!({
        "name": "tail",
        "algorithm": "SUM8",
        "rangeFrom": 0,
        "rangeTo": -2,
        "writeOffset": -1,
        "writeBytes": 1,
        "endian": "NONE"
    }))
    .expect("解析");
    assert!(def.params.is_none());
    let text = serde_json::to_string(&def).expect("序列化");
    assert!(!text.contains("params"), "缺省不应写入 params 键：{text}");

    let pack: ProtocolPack = serde_json::from_value(json!({
        "schemaVersion": "1.0",
        "kind": "net-worker-protocol-pack",
        "id": "p",
        "name": "包",
        "version": "1.0.0",
        "protocol": "TEST",
        "guide": "p.md",
        "checksums": [{
            "name": "tail",
            "algorithm": "SUM8",
            "rangeFrom": 0,
            "rangeTo": -2,
            "writeOffset": -1,
            "writeBytes": 1,
            "endian": "NONE"
        }]
    }))
    .expect("解析包");
    let text = serde_json::to_string(&pack).expect("序列化包");
    assert!(!text.contains("\"checksums\":[{\"name\":\"tail\",\"algorithm\":\"SUM8\",\"rangeFrom\":0,\"rangeTo\":-2,\"writeOffset\":-1,\"writeBytes\":1,\"endian\":\"NONE\",\"params\""));
    assert_eq!(pack.checksums[0].endian, Endian::None);
}
