//! 变量解析器。
//!
//! 支持 DESIGN 6.9 的全部变量形式；解析结果长度上限 1 MiB，嵌套深度
//! 上限 8。未知变量、越界读取或深度超限统一返回 `BUILD_FAILED`。

use std::collections::BTreeMap;

use serde_json::Value;
use uuid::Uuid;

use crate::error::{CoreError, ErrorCode};
use crate::framing::encode_hex;
use crate::vars::registry::RxReadKind;
use crate::vars::{
    connection_var_value, format_datetime, format_time_bcd8_hex, VariableDef, VariableKind,
};

/// 解析结果字节上限（1 MiB）。
pub const MAX_RESOLVE_BYTES: usize = 1_048_576;
/// 变量嵌套深度上限。
pub const MAX_NESTING_DEPTH: usize = 8;

/// 接收帧上下文。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RxContext {
    /// 接收帧原始字节。
    pub data: Vec<u8>,
    /// 已拆解字段的展示文本，按字段名索引。
    pub fields: BTreeMap<String, String>,
}

impl RxContext {
    /// 由原始字节创建上下文。
    pub fn new(data: impl Into<Vec<u8>>) -> Self {
        Self {
            data: data.into(),
            fields: BTreeMap::new(),
        }
    }

    /// 追加一个已拆解字段。
    pub fn with_field(mut self, name: impl Into<String>, display: impl Into<String>) -> Self {
        self.fields.insert(name.into(), display.into());
        self
    }
}

/// 变量运行时状态：内置序号与协议包自增变量。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VarRuntime {
    sequence: u64,
    auto_seq: BTreeMap<String, i64>,
}

impl VarRuntime {
    /// 创建空运行时。
    pub fn new() -> Self {
        Self::default()
    }

    /// 取得下一个内置序号，从 1 开始。
    pub fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    /// 读取自增变量当前值而不推进，用于组装回读等只读场景。
    pub fn peek_auto_seq(&self, name: &str) -> Option<i64> {
        self.auto_seq.get(name).copied()
    }

    /// 推进自增变量并返回本次取值。
    fn next_auto_seq(&mut self, def: &VariableDef) -> i64 {
        let initial = def.initial.unwrap_or(1);
        let current = self
            .auto_seq
            .entry(def.name.clone())
            .or_insert(initial)
            .to_owned();
        let wrap = def.wrap.filter(|wrap| *wrap > 0);
        let next = match wrap {
            Some(wrap) if current >= wrap => initial,
            Some(_) => current + 1,
            None => current + 1,
        };
        self.auto_seq.insert(def.name.clone(), next);
        current
    }
}

/// 变量解析上下文。
pub struct ResolveContext<'a> {
    /// 协议包变量定义。
    pub variables: &'a [VariableDef],
    /// 接收帧上下文。
    pub rx: Option<&'a RxContext>,
    /// 变量输入值覆盖。
    pub overrides: &'a BTreeMap<String, Value>,
    /// 已计算校验值，名称为键、值为小写 HEX。
    pub checksums: &'a BTreeMap<String, String>,
    /// 运行时状态。
    pub runtime: &'a mut VarRuntime,
    /// 连接填写的值：名称 → 文本值，仅「每条连接填写」变量使用。
    pub conn_vars: Option<&'a BTreeMap<String, String>>,
    /// 当前连接名称，用于变量缺失时的错误提示。
    pub connection_name: Option<&'a str>,
    /// 当前毫秒时间戳，便于测试固定时间。
    pub now_ms: i64,
}

/// 解析字符串中的全部变量占位符。
///
/// 参数：`input` 为含 `${...}` 的原始文本；`ctx` 提供变量定义、接收帧、
/// 覆盖值与校验值。输出超过 1 MiB、嵌套超过 8 层或变量未知时返回
/// `BUILD_FAILED`。
pub fn resolve(input: &str, ctx: &mut ResolveContext<'_>) -> Result<String, CoreError> {
    let output = resolve_inner(input, ctx, 0)?;
    if output.len() > MAX_RESOLVE_BYTES {
        return Err(build_failed("变量解析结果超过 1 MiB 上限"));
    }
    Ok(output)
}

/// 递归解析；`depth` 从 0 开始。
fn resolve_inner(
    input: &str,
    ctx: &mut ResolveContext<'_>,
    depth: usize,
) -> Result<String, CoreError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(build_failed(format!(
            "变量嵌套深度超过 {MAX_NESTING_DEPTH} 层上限"
        )));
    }

    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            output.push_str(&rest[start..]);
            return Ok(output);
        };
        let token = &after[..end];
        let (value, literal) = eval_token(token, ctx)?;
        let resolved = if literal {
            value
        } else {
            resolve_inner(&value, ctx, depth + 1)?
        };
        output.push_str(&resolved);
        if output.len() > MAX_RESOLVE_BYTES {
            return Err(build_failed("变量解析结果超过 1 MiB 上限"));
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Ok(output)
}

/// 计算单个 `${...}` 内的表达式；返回文本与是否按字面量使用。
fn eval_token(
    token: &str,
    ctx: &mut ResolveContext<'_>,
) -> Result<(String, bool), CoreError> {
    let plain = |text: String| Ok((text, false));
    match token {
        "seq" => plain(ctx.runtime.next_sequence().to_string()),
        "timestamp" => plain(ctx.now_ms.to_string()),
        "timestampSec" => plain((ctx.now_ms / 1_000).to_string()),
        "datetime" => plain(format_datetime(ctx.now_ms)),
        "now:bcd8" => plain(format_time_bcd8_hex(ctx.now_ms)),
        "uuid" => plain(Uuid::new_v4().to_string()),
        "rx.hex" => ctx
            .rx
            .map(|rx| encode_hex(&rx.data))
            .map(plain)
            .ok_or_else(|| build_failed("没有可用的接收帧"))?,
        "rx.ascii" => ctx
            .rx
            .map(|rx| String::from_utf8_lossy(&rx.data).into_owned())
            .map(plain)
            .ok_or_else(|| build_failed("没有可用的接收帧"))?,
        "rx.length" => ctx
            .rx
            .map(|rx| rx.data.len().to_string())
            .map(plain)
            .ok_or_else(|| build_failed("没有可用的接收帧"))?,
        _ => {
            if let Some(range) = token.strip_prefix("random:") {
                return random_value(range).map(|value| (value, false));
            }
            if let Some(rest) = token.strip_prefix("rx.") {
                return rx_value(rest, ctx).map(|value| (value, false));
            }
            if let Some(rest) = token.strip_prefix("var:") {
                return variable_value(rest, ctx);
            }
            if let Some(rest) = token.strip_prefix("checksum:") {
                return ctx
                    .checksums
                    .get(rest)
                    .cloned()
                    .map(|value| (value, false))
                    .ok_or_else(|| {
                        build_failed(format!("校验占位符 ${{checksum:{rest}}} 尚未计算"))
                    });
            }
            Err(build_failed(format!("未知变量 ${{{token}}}")))
        }
    }
}

/// 解析 `${random:min:max}`。
fn random_value(range: &str) -> Result<String, CoreError> {
    let mut parts = range.split(':');
    let min = parts
        .next()
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or_else(|| build_failed("random 变量缺少最小值"))?;
    let max = parts
        .next()
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or_else(|| build_failed("random 变量缺少最大值"))?;
    if parts.next().is_some() {
        return Err(build_failed("random 变量格式应为 ${random:min:max}"));
    }
    if max < min {
        return Err(build_failed("random 变量最大值小于最小值"));
    }
    let span = (max as i128 - min as i128 + 1) as u128;
    let bytes = Uuid::new_v4().into_bytes();
    let mut seed = 0u128;
    for byte in bytes {
        seed = (seed << 8) | u128::from(byte);
    }
    let value = min as i128 + (seed % span) as i128;
    Ok(value.to_string())
}

/// 解析 `${rx.*}` 的剩余部分。
fn rx_value(rest: &str, ctx: &ResolveContext<'_>) -> Result<String, CoreError> {
    let rx = ctx.rx.ok_or_else(|| build_failed("没有可用的接收帧"))?;
    if let Some(name) = rest.strip_prefix("field:") {
        if let Some(value) = rx.fields.get(name) {
            return Ok(value.clone());
        }
        if let Some((field_name, delta)) = split_field_offset(name)? {
            let text = rx
                .fields
                .get(field_name)
                .ok_or_else(|| build_failed(format!("接收帧字段不存在：{field_name}")))?;
            let value = text.trim().parse::<i128>().map_err(|_| {
                build_failed(format!("接收帧字段 {field_name} 的显示值不是整数：{text}"))
            })?;
            return Ok((value + delta).to_string());
        }
        return Err(build_failed(format!("接收帧字段不存在：{name}")));
    }
    let (kind, offset) = rest
        .split_once(':')
        .ok_or_else(|| build_failed(format!("接收帧变量格式非法：rx.{rest}")))?;
    let read = RxReadKind::parse(kind)
        .ok_or_else(|| build_failed(format!("未知接收帧变量：rx.{kind}")))?;
    let offset = offset
        .parse::<usize>()
        .map_err(|_| build_failed(format!("接收帧变量偏移非法：{offset}")))?;
    read.read(&rx.data, offset)
        .map(|value| value.to_string())
        .ok_or_else(|| build_failed(format!("接收帧变量 rx.{rest} 读取越界")))
}

/// 按最后一个冒号切分字段名与可选的 `±N` 增量。
///
/// 只有后缀以 `+` / `-` 开头时才视为增量；字段名本身可以含冒号。
/// 增量必须是十进制整数且绝对值不超过 1e9。
fn split_field_offset(name: &str) -> Result<Option<(&str, i128)>, CoreError> {
    let Some((field_name, suffix)) = name.rsplit_once(':') else {
        return Ok(None);
    };
    if !suffix.starts_with('+') && !suffix.starts_with('-') {
        return Ok(None);
    }
    if field_name.is_empty() {
        return Err(build_failed("接收帧字段名为空"));
    }
    let digits = &suffix[1..];
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(build_failed(format!(
            "接收帧字段增量必须是十进制整数：{suffix}"
        )));
    }
    let magnitude = digits
        .parse::<i128>()
        .map_err(|_| build_failed(format!("接收帧字段增量超出范围：{suffix}")))?;
    if magnitude > 1_000_000_000 {
        return Err(build_failed(format!(
            "接收帧字段增量绝对值不能超过 1e9：{suffix}"
        )));
    }
    let delta = if suffix.starts_with('-') {
        -magnitude
    } else {
        magnitude
    };
    Ok(Some((field_name, delta)))
}

/// 解析 `${var:名称}`；返回文本与是否按字面量使用。
///
/// 统一变量只有一套写法。「每条连接填写」变量的优先级为
/// 显式入参 > 连接值 > 包默认值，都没有时返回 `BUILD_FAILED`，
/// 错误信息带中文名与连接名；取值按字面量使用，不参与嵌套解析。
fn variable_value(
    name: &str,
    ctx: &mut ResolveContext<'_>,
) -> Result<(String, bool), CoreError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(build_failed("变量缺少名称"));
    }
    let def = ctx
        .variables
        .iter()
        .find(|def| def.name == name)
        .ok_or_else(|| build_failed(format!("协议包变量不存在：{name}")))?;
    match def.kind {
        VariableKind::AutoSeq => Ok((ctx.runtime.next_auto_seq(def).to_string(), false)),
        VariableKind::Constant => def
            .value
            .as_ref()
            .map(|value| (json_to_text(value), false))
            .ok_or_else(|| build_failed(format!("常量变量缺少 value：{name}"))),
        VariableKind::Input => {
            if let Some(value) = ctx.overrides.get(name) {
                return Ok((json_to_text(value), false));
            }
            def.value
                .as_ref()
                .map(|value| (json_to_text(value), false))
                .ok_or_else(|| build_failed(format!("输入变量未提供取值：{name}")))
        }
        VariableKind::Connection => {
            if let Some(value) = ctx.overrides.get(name) {
                return Ok((json_to_text(value), true));
            }
            connection_var_value(def, ctx.conn_vars, ctx.connection_name)
                .map(|value| (value, true))
                .map_err(build_failed)
        }
    }
}

/// 把 JSON 值转换为变量文本。
pub fn json_to_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// 构造 `BUILD_FAILED` 错误。
pub fn build_failed(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::BuildFailed, message)
}

/// 判断文本是否包含变量占位符。
pub fn contains_variable(text: &str) -> bool {
    text.contains("${")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::{parse_datetime, VariableDef};
    use serde_json::json;

    fn runtime() -> VarRuntime {
        VarRuntime::new()
    }

    fn context<'a>(
        runtime: &'a mut VarRuntime,
        variables: &'a [VariableDef],
        overrides: &'a BTreeMap<String, Value>,
        checksums: &'a BTreeMap<String, String>,
    ) -> ResolveContext<'a> {
        ResolveContext {
            variables,
            rx: None,
            overrides,
            checksums,
            runtime,
            conn_vars: None,
            connection_name: None,
            now_ms: 1_765_346_415_000,
        }
    }

    #[test]
    fn builtin_variables_resolve() {
        let mut runtime = runtime();
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let now_ms = parse_datetime("2026-12-10 08:30:15").expect("构造本地时间");
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);
        ctx.now_ms = now_ms;

        assert_eq!(resolve("${seq}", &mut ctx).expect("seq"), "1");
        assert_eq!(resolve("${seq}", &mut ctx).expect("seq"), "2");
        assert_eq!(
            resolve("${timestamp}", &mut ctx).expect("timestamp"),
            now_ms.to_string()
        );
        assert_eq!(
            resolve("${timestampSec}", &mut ctx).expect("timestampSec"),
            (now_ms / 1_000).to_string()
        );
        assert_eq!(
            resolve("${datetime}", &mut ctx).expect("datetime"),
            "2026-12-10 08:30:15"
        );
        assert_eq!(
            resolve("${now:bcd8}", &mut ctx).expect("now:bcd8"),
            "2026121008301504"
        );
        let uuid = resolve("${uuid}", &mut ctx).expect("uuid");
        assert_eq!(uuid.len(), 36);
    }

    #[test]
    fn rx_variables_and_fields_resolve() {
        let rx = RxContext::new(vec![0x01, 0x02, 0x03, 0x04]).with_field("status", "在线");
        let mut runtime = runtime();
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: Some(&rx),
            overrides: &overrides,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: None,
            connection_name: None,
            now_ms: 0,
        };

        assert_eq!(resolve("${rx.hex}", &mut ctx).expect("hex"), "01020304");
        assert_eq!(resolve("${rx.length}", &mut ctx).expect("length"), "4");
        assert_eq!(resolve("${rx.u16be:0}", &mut ctx).expect("u16be"), "258");
        assert_eq!(resolve("${rx.u16le:0}", &mut ctx).expect("u16le"), "513");
        assert_eq!(resolve("${rx.i32be:0}", &mut ctx).expect("i32"), "16909060");
        assert_eq!(
            resolve("${rx.field:status}", &mut ctx).expect("field"),
            "在线"
        );
        assert_eq!(
            resolve("${rx.u8:9}", &mut ctx).expect_err("越界").code,
            ErrorCode::BuildFailed
        );
    }

    #[test]
    fn rx_field_offset_supports_colons_and_limits() {
        let rx = RxContext::new(Vec::new())
            .with_field("index", "7")
            .with_field("a:b", "5")
            .with_field("decimal", "23.5");
        let mut runtime = runtime();
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: Some(&rx),
            overrides: &overrides,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: None,
            connection_name: None,
            now_ms: 0,
        };

        assert_eq!(
            resolve("${rx.field:index:+1}", &mut ctx).expect("加常量"),
            "8"
        );
        assert_eq!(
            resolve("${rx.field:index:-3}", &mut ctx).expect("减常量"),
            "4"
        );
        assert_eq!(
            resolve("${rx.field:a:b:+2}", &mut ctx).expect("字段名含冒号"),
            "7"
        );
        assert_eq!(resolve("${rx.field:a:b}", &mut ctx).expect("无后缀"), "5");
        assert_eq!(
            resolve("${rx.field:decimal:+1}", &mut ctx)
                .expect_err("非整数")
                .code,
            ErrorCode::BuildFailed
        );
        assert_eq!(
            resolve("${rx.field:index:+abc}", &mut ctx)
                .expect_err("非法增量")
                .code,
            ErrorCode::BuildFailed
        );
        assert_eq!(
            resolve("${rx.field:index:+1000000001}", &mut ctx)
                .expect_err("增量超限")
                .code,
            ErrorCode::BuildFailed
        );
    }

    #[test]
    fn pack_variables_resolve() {
        let variables = vec![
            VariableDef {
                name: "auto".to_string(),
                name_zh: None,
                kind: VariableKind::AutoSeq,
                value: None,
                initial: Some(10),
                wrap: Some(11),
                prompt: None,
                description: None,
                scope: None,
            },
            VariableDef {
                name: "fixed".to_string(),
                name_zh: None,
                kind: VariableKind::Constant,
                value: Some(json!("abc")),
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
            VariableDef {
                name: "input".to_string(),
                name_zh: None,
                kind: VariableKind::Input,
                value: Some(json!(7)),
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
        ];
        let mut overrides = BTreeMap::new();
        overrides.insert("input".to_string(), json!(42));
        let mut runtime = runtime();
        let checksums = BTreeMap::new();
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);

        assert_eq!(resolve("${var:auto}", &mut ctx).expect("auto"), "10");
        assert_eq!(resolve("${var:auto}", &mut ctx).expect("auto"), "11");
        assert_eq!(resolve("${var:auto}", &mut ctx).expect("wrap"), "10");
        assert_eq!(resolve("${var:fixed}", &mut ctx).expect("fixed"), "abc");
        assert_eq!(resolve("${var:input}", &mut ctx).expect("input"), "42");
    }

    #[test]
    fn connection_variable_priority_and_literal_use() {
        let variables = vec![
            VariableDef {
                name: "pileNo".to_string(),
                name_zh: Some("枪号".to_string()),
                kind: VariableKind::Connection,
                value: None,
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
            VariableDef {
                name: "model".to_string(),
                name_zh: Some("型号".to_string()),
                kind: VariableKind::Connection,
                value: Some(json!("DEFAULT-${seq}")),
                initial: None,
                wrap: None,
                prompt: None,
                description: None,
                scope: None,
            },
        ];
        let mut conn_vars = BTreeMap::new();
        conn_vars.insert("pileNo".to_string(), "A1".to_string());
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut runtime = runtime();
        {
            let mut ctx = ResolveContext {
                variables: &variables,
                rx: None,
                overrides: &overrides,
                checksums: &checksums,
                runtime: &mut runtime,
                conn_vars: Some(&conn_vars),
                connection_name: Some("一号枪"),
                now_ms: 0,
            };
            assert_eq!(resolve("${var:pileNo}", &mut ctx).expect("连接值"), "A1");
            assert_eq!(
                resolve("${var:model}", &mut ctx).expect("包默认值按字面量使用"),
                "DEFAULT-${seq}"
            );
        }

        let explicit = BTreeMap::from([("pileNo".to_string(), json!("X9"))]);
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: None,
            overrides: &explicit,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: Some(&conn_vars),
            connection_name: Some("一号枪"),
            now_ms: 0,
        };
        assert_eq!(
            resolve("${var:pileNo}", &mut ctx).expect("显式入参优先"),
            "X9"
        );
    }

    #[test]
    fn connection_variable_error_uses_chinese_and_connection_name() {
        let variables = vec![VariableDef {
            name: "pileNo".to_string(),
            name_zh: Some("枪号".to_string()),
            kind: VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        }];
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let empty = BTreeMap::new();
        let mut runtime = runtime();
        let mut ctx = ResolveContext {
            variables: &variables,
            rx: None,
            overrides: &overrides,
            checksums: &checksums,
            runtime: &mut runtime,
            conn_vars: Some(&empty),
            connection_name: Some("二号枪"),
            now_ms: 0,
        };
        let error = resolve("${var:pileNo}", &mut ctx).expect_err("必填未填");
        assert_eq!(error.code, ErrorCode::BuildFailed);
        assert!(error.message.contains("二号枪"));
        assert!(error.message.contains("枪号"));
        assert!(!error.message.contains("${"));
    }

    #[test]
    fn checksum_placeholder_resolves_from_map() {
        let mut checksums = BTreeMap::new();
        checksums.insert("tail".to_string(), "4b37".to_string());
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let mut runtime = runtime();
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);
        assert_eq!(
            resolve("${checksum:tail}", &mut ctx).expect("checksum"),
            "4b37"
        );
        assert_eq!(
            resolve("${checksum:missing}", &mut ctx)
                .expect_err("缺失校验")
                .code,
            ErrorCode::BuildFailed
        );
    }

    #[test]
    fn unknown_variable_and_depth_limit_are_rejected() {
        let variables = vec![VariableDef {
            name: "loop".to_string(),
            name_zh: None,
            kind: VariableKind::Constant,
            value: Some(json!("${var:loop}")),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        }];
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut runtime = runtime();
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);

        assert_eq!(
            resolve("${nope}", &mut ctx).expect_err("未知变量").code,
            ErrorCode::BuildFailed
        );
        assert_eq!(
            resolve("${var:loop}", &mut ctx).expect_err("自引用").code,
            ErrorCode::BuildFailed
        );
    }

    #[test]
    fn resolved_length_limit_is_enforced() {
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut runtime = runtime();
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);
        let input = "a".repeat(MAX_RESOLVE_BYTES + 1);
        assert_eq!(
            resolve(&input, &mut ctx).expect_err("超长").code,
            ErrorCode::BuildFailed
        );
    }

    #[test]
    fn random_variable_stays_in_range() {
        let mut runtime = runtime();
        let variables = Vec::new();
        let overrides = BTreeMap::new();
        let checksums = BTreeMap::new();
        let mut ctx = context(&mut runtime, &variables, &overrides, &checksums);
        for _ in 0..32 {
            let value = resolve("${random:5:9}", &mut ctx)
                .expect("random")
                .parse::<i64>()
                .expect("整数");
            assert!((5..=9).contains(&value));
        }
    }
}
