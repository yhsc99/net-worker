//! 条件树求值。
//!
//! 实现 DESIGN 6.10 的 `all` / `any` / `not` 组合与 v1 全部条件类型。
//! 条件树深度上限复用协议包校验常量 [`MAX_CONDITION_DEPTH`]；正则在运行时
//! 再次检查 [`MAX_REGEX_PATTERN_LENGTH`]，避免绕过导入校验直接调用引擎。

use std::net::{IpAddr, SocketAddr};

use regex::Regex;
use serde_json::Value;

use crate::checksum::{self, ChecksumDef};
use crate::error::{CoreError, ErrorCode};
use crate::framing;
use crate::pack::model::{Condition, ConditionNode, ConditionOperator, ConditionType, Endian};
use crate::pack::validate::MAX_CONDITION_DEPTH;
use crate::vars::{ConnVarContext, VariableDef};

/// 正则表达式文本长度上限（字符数）。
pub const MAX_REGEX_PATTERN_LENGTH: usize = 1_024;
/// 整数条件允许的最大字节数。
const MAX_INTEGER_BYTES: usize = 8;

/// 条件求值上下文。
#[derive(Debug, Clone, Copy)]
pub struct ConditionContext<'a> {
    /// 完整帧字节。
    pub data: &'a [u8],
    /// 来源地址，通常为 `host:port`。
    pub source: Option<&'a str>,
    /// 当前可用校验定义，用于 `CHECKSUM_MATCH`。
    pub checksums: &'a [ChecksumDef],
    /// 协议包变量，用于解析脚本算法参数。
    pub variables: &'a [VariableDef],
    /// 当前连接变量上下文，用于解析绑定连接变量的脚本参数。
    pub conn: Option<&'a ConnVarContext<'a>>,
}

/// 构造 `RULE_FAILED` 错误。
pub fn rule_failed(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::RuleFailed, message)
}

/// 求值条件树；根节点深度按 1 计算。
///
/// 深度超过 [`MAX_CONDITION_DEPTH`]、条件参数缺失或非法时返回 `RULE_FAILED`。
pub fn evaluate_node(
    node: &ConditionNode,
    context: &ConditionContext<'_>,
) -> Result<bool, CoreError> {
    evaluate_node_at(node, context, 1)
}

/// 带深度保护的递归求值。
fn evaluate_node_at(
    node: &ConditionNode,
    context: &ConditionContext<'_>,
    depth: usize,
) -> Result<bool, CoreError> {
    if depth > MAX_CONDITION_DEPTH {
        return Err(rule_failed(format!(
            "条件树深度超过 {MAX_CONDITION_DEPTH} 层上限"
        )));
    }
    match node {
        ConditionNode::All(children) => {
            for child in children {
                if !evaluate_node_at(child, context, depth + 1)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        ConditionNode::Any(children) => {
            for child in children {
                if evaluate_node_at(child, context, depth + 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        ConditionNode::Not(child) => Ok(!evaluate_node_at(child, context, depth + 1)?),
        ConditionNode::Leaf(condition) => evaluate_condition(condition, context),
    }
}

/// 求值单个叶子条件。
///
/// 未给出的运算符按条件类型取默认值；不支持的运算符返回 `RULE_FAILED`。
pub fn evaluate_condition(
    condition: &Condition,
    context: &ConditionContext<'_>,
) -> Result<bool, CoreError> {
    match condition.kind {
        ConditionType::PrefixHex => {
            let expected = hex_value(condition)?;
            let actual = context.data.starts_with(&expected);
            apply_bool_operator(actual, condition.operator, condition.kind)
        }
        ConditionType::SuffixHex => {
            let expected = hex_value(condition)?;
            let actual = context.data.ends_with(&expected);
            apply_bool_operator(actual, condition.operator, condition.kind)
        }
        ConditionType::ContainsHex => {
            let expected = hex_value(condition)?;
            let actual = contains_bytes(context.data, &expected);
            apply_bool_operator(actual, condition.operator, condition.kind)
        }
        ConditionType::ExactHex => {
            let expected = hex_value(condition)?;
            apply_bool_operator(context.data == expected, condition.operator, condition.kind)
        }
        ConditionType::OffsetInt => {
            let actual = read_integer(condition, context.data)?;
            let expected = integer_value(condition.value.as_ref())
                .ok_or_else(|| rule_failed("OFFSET_INT 缺少整数比较值"))?;
            compare_integer(actual, expected, condition.operator, condition.kind)
        }
        ConditionType::MaskEq => {
            let actual = read_integer(condition, context.data)?;
            let mask = condition
                .mask
                .ok_or_else(|| rule_failed("MASK_EQ 缺少 mask"))? as u64;
            let expected = integer_value(condition.value.as_ref())
                .ok_or_else(|| rule_failed("MASK_EQ 缺少比较值"))?
                as u64;
            let matched = (actual & mask) == expected;
            apply_bool_operator(matched, condition.operator, condition.kind)
        }
        ConditionType::LengthRange => {
            let length = context.data.len() as i128;
            let min = condition.min.map(i128::from).unwrap_or(0);
            let max = condition.max.map(i128::from).unwrap_or(i128::MAX);
            if min > max {
                return Err(rule_failed("LENGTH_RANGE 的 min 大于 max"));
            }
            let actual = length >= min && length <= max;
            apply_bool_operator(actual, condition.operator, condition.kind)
        }
        ConditionType::Regex => evaluate_regex(condition, context),
        ConditionType::SourceCidr => evaluate_source_cidr(condition, context),
        ConditionType::ChecksumMatch => evaluate_checksum(condition, context),
    }
}

/// 解析 HEX 条件值。
fn hex_value(condition: &Condition) -> Result<Vec<u8>, CoreError> {
    let text = condition
        .value
        .as_ref()
        .and_then(Value::as_str)
        .ok_or_else(|| rule_failed(format!("{} 缺少 HEX 值", kind_name(condition.kind))))?;
    framing::decode_hex(text).map_err(|reason| {
        rule_failed(format!(
            "{} 的 HEX 值非法：{reason}",
            kind_name(condition.kind)
        ))
    })
}

/// 判断 `haystack` 是否包含 `needle`。
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// 按条件参数读取无符号整数。
fn read_integer(condition: &Condition, data: &[u8]) -> Result<u64, CoreError> {
    let offset = condition.offset.unwrap_or(0);
    let bytes = condition.bytes.unwrap_or(1);
    if bytes == 0 || bytes > MAX_INTEGER_BYTES {
        return Err(rule_failed("条件读取字节数必须在 1..=8"));
    }
    let end = offset
        .checked_add(bytes)
        .ok_or_else(|| rule_failed("条件读取区间溢出"))?;
    let slice = data.get(offset..end).ok_or_else(|| {
        rule_failed(format!(
            "{} 读取区间 [{offset}, {end}) 超出帧长 {}",
            kind_name(condition.kind),
            data.len()
        ))
    })?;
    let endian = condition.endian.unwrap_or(Endian::None);
    endian
        .read_u64(slice)
        .ok_or_else(|| rule_failed("条件读取字节数超出整数宽度"))
}

/// 把 JSON 值转换为整数；支持十进制与 `0x` 前缀的十六进制字符串。
fn integer_value(value: Option<&Value>) -> Option<i128> {
    match value? {
        Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from)),
        Value::String(text) => parse_integer_text(text),
        _ => None,
    }
}

/// 解析整数字符串。
fn parse_integer_text(text: &str) -> Option<i128> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        return u128::from_str_radix(hex, 16)
            .ok()
            .and_then(|value| i128::try_from(value).ok());
    }
    text.parse::<i128>().ok()
}

/// 按运算符比较两个整数。
fn compare_integer(
    actual: u64,
    expected: i128,
    operator: Option<ConditionOperator>,
    kind: ConditionType,
) -> Result<bool, CoreError> {
    let actual = i128::from(actual);
    match operator.unwrap_or(ConditionOperator::Eq) {
        ConditionOperator::Eq => Ok(actual == expected),
        ConditionOperator::Ne => Ok(actual != expected),
        ConditionOperator::Gt => Ok(actual > expected),
        ConditionOperator::Gte => Ok(actual >= expected),
        ConditionOperator::Lt => Ok(actual < expected),
        ConditionOperator::Lte => Ok(actual <= expected),
        ConditionOperator::Contains | ConditionOperator::Exists => Err(rule_failed(format!(
            "{} 不支持运算符 {:?}",
            kind_name(kind),
            operator.unwrap_or(ConditionOperator::Eq)
        ))),
    }
}

/// 把布尔结果按运算符处理；顺序运算符对布尔条件非法。
fn apply_bool_operator(
    actual: bool,
    operator: Option<ConditionOperator>,
    kind: ConditionType,
) -> Result<bool, CoreError> {
    match operator.unwrap_or(default_operator(kind)) {
        ConditionOperator::Eq | ConditionOperator::Contains | ConditionOperator::Exists => {
            Ok(actual)
        }
        ConditionOperator::Ne => Ok(!actual),
        other => Err(rule_failed(format!(
            "{} 不支持运算符 {other:?}",
            kind_name(kind)
        ))),
    }
}

/// 条件类型的默认运算符。
fn default_operator(kind: ConditionType) -> ConditionOperator {
    match kind {
        ConditionType::ContainsHex
        | ConditionType::Regex
        | ConditionType::SourceCidr
        | ConditionType::ChecksumMatch => ConditionOperator::Contains,
        _ => ConditionOperator::Eq,
    }
}

/// 求值正则条件。
fn evaluate_regex(
    condition: &Condition,
    context: &ConditionContext<'_>,
) -> Result<bool, CoreError> {
    let pattern = condition
        .pattern
        .as_deref()
        .or_else(|| condition.value.as_ref().and_then(Value::as_str))
        .ok_or_else(|| rule_failed("REGEX 缺少 pattern"))?;
    if pattern.chars().count() > MAX_REGEX_PATTERN_LENGTH {
        return Err(rule_failed(format!(
            "正则文本超过 {MAX_REGEX_PATTERN_LENGTH} 字符上限"
        )));
    }
    let regex =
        Regex::new(pattern).map_err(|error| rule_failed(format!("正则不可编译：{error}")))?;
    let text = String::from_utf8_lossy(context.data);
    apply_bool_operator(regex.is_match(&text), condition.operator, condition.kind)
}

/// 求值来源地址段条件。
fn evaluate_source_cidr(
    condition: &Condition,
    context: &ConditionContext<'_>,
) -> Result<bool, CoreError> {
    let cidr = condition
        .value
        .as_ref()
        .and_then(Value::as_str)
        .ok_or_else(|| rule_failed("SOURCE_CIDR 缺少地址段"))?;
    let operator = condition.operator.unwrap_or(ConditionOperator::Contains);
    if operator == ConditionOperator::Exists {
        return Ok(context.source.is_some());
    }
    let Some(source) = context.source else {
        return apply_bool_operator(false, condition.operator, condition.kind);
    };
    let matched = source_in_cidr(source, cidr)?;
    apply_bool_operator(matched, condition.operator, condition.kind)
}

/// 判断来源地址是否落在 CIDR 内。
fn source_in_cidr(source: &str, cidr: &str) -> Result<bool, CoreError> {
    let address = parse_source_ip(source)
        .ok_or_else(|| rule_failed(format!("来源地址无法解析为 IP：{source}")))?;
    let (network, prefix) = parse_cidr(cidr)?;
    Ok(ip_matches_prefix(address, network, prefix))
}

/// 从 `host:port` 或纯 IP 文本中解析 IP。
fn parse_source_ip(source: &str) -> Option<IpAddr> {
    if let Ok(address) = source.parse::<SocketAddr>() {
        return Some(address.ip());
    }
    if let Ok(address) = source.parse::<IpAddr>() {
        return Some(address);
    }
    let (host, _) = source.rsplit_once(':')?;
    host.trim_matches(['[', ']']).parse::<IpAddr>().ok()
}

/// 解析 CIDR；缺少 `/` 时视为单主机。
fn parse_cidr(cidr: &str) -> Result<(IpAddr, u8), CoreError> {
    match cidr.split_once('/') {
        Some((network, prefix)) => {
            let network = network
                .trim()
                .parse::<IpAddr>()
                .map_err(|_| rule_failed(format!("CIDR 网络地址非法：{cidr}")))?;
            let prefix = prefix
                .trim()
                .parse::<u8>()
                .map_err(|_| rule_failed(format!("CIDR 前缀长度非法：{cidr}")))?;
            Ok((network, prefix))
        }
        None => {
            let network = cidr
                .trim()
                .parse::<IpAddr>()
                .map_err(|_| rule_failed(format!("CIDR 地址非法：{cidr}")))?;
            Ok((network, host_bits(network)))
        }
    }
}

/// 返回地址族的总位数。
fn host_bits(address: IpAddr) -> u8 {
    match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

/// 比较 IP 是否匹配网络前缀。
fn ip_matches_prefix(address: IpAddr, network: IpAddr, prefix: u8) -> bool {
    match (address, network) {
        (IpAddr::V4(address), IpAddr::V4(network)) => {
            if prefix > 32 {
                return false;
            }
            let mask = prefix_mask(32, prefix) as u32;
            (u32::from(address) & mask) == (u32::from(network) & mask)
        }
        (IpAddr::V6(address), IpAddr::V6(network)) => {
            if prefix > 128 {
                return false;
            }
            let mask = prefix_mask(128, prefix);
            (u128::from(address) & mask) == (u128::from(network) & mask)
        }
        _ => false,
    }
}

/// 构造指定总位数与前缀长度的掩码。
fn prefix_mask(total_bits: u8, prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (u32::from(total_bits) - u32::from(prefix))
    }
}

/// 求值校验匹配条件。
fn evaluate_checksum(
    condition: &Condition,
    context: &ConditionContext<'_>,
) -> Result<bool, CoreError> {
    let name = condition
        .checksum
        .as_deref()
        .or_else(|| condition.value.as_ref().and_then(Value::as_str))
        .ok_or_else(|| rule_failed("CHECKSUM_MATCH 缺少校验名称"))?;
    let definition = context
        .checksums
        .iter()
        .find(|definition| definition.name == name)
        .ok_or_else(|| rule_failed(format!("校验不存在：{name}")))?;
    let outcome =
        checksum::verify_with_variables(definition, context.data, context.variables, context.conn)
        .map_err(|error| rule_failed(format!("校验 {name} 验证失败：{}", error.message)))?;
    match outcome {
        checksum::VerifyOutcome::Verified(result) => {
            apply_bool_operator(result.passed, condition.operator, condition.kind)
        }
        // 脚本参数不是常量时无法校验：按「不匹配」处理，不产生规则失败。
        checksum::VerifyOutcome::Unverified(_) => Ok(false),
    }
}

/// 条件类型名称，用于错误信息。
fn kind_name(kind: ConditionType) -> &'static str {
    match kind {
        ConditionType::PrefixHex => "PREFIX_HEX",
        ConditionType::SuffixHex => "SUFFIX_HEX",
        ConditionType::ContainsHex => "CONTAINS_HEX",
        ConditionType::ExactHex => "EXACT_HEX",
        ConditionType::OffsetInt => "OFFSET_INT",
        ConditionType::MaskEq => "MASK_EQ",
        ConditionType::LengthRange => "LENGTH_RANGE",
        ConditionType::Regex => "REGEX",
        ConditionType::SourceCidr => "SOURCE_CIDR",
        ConditionType::ChecksumMatch => "CHECKSUM_MATCH",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::model::Condition;

    /// 构造只带类型与值的叶子条件。
    fn leaf(kind: ConditionType, value: Value) -> Condition {
        Condition {
            kind,
            operator: None,
            value: Some(value),
            offset: None,
            bytes: None,
            endian: None,
            mask: None,
            min: None,
            max: None,
            pattern: None,
            checksum: None,
            extra: serde_json::Map::new(),
        }
    }

    /// 求值单条条件。
    fn check(condition: &Condition, data: &[u8], source: Option<&str>) -> bool {
        let checksums = Vec::new();
        let context = ConditionContext {
            data,
            source,
            checksums: &checksums,
            variables: &[],
            conn: None,
        };
        evaluate_condition(condition, &context).expect("条件求值")
    }

    #[test]
    fn hex_conditions_cover_prefix_suffix_contains_and_exact() {
        assert!(check(
            &leaf(ConditionType::PrefixHex, Value::String("0102".to_string())),
            &[0x01, 0x02, 0x03],
            None
        ));
        assert!(check(
            &leaf(ConditionType::SuffixHex, Value::String("0203".to_string())),
            &[0x01, 0x02, 0x03],
            None
        ));
        assert!(check(
            &leaf(
                ConditionType::ContainsHex,
                Value::String("0203".to_string())
            ),
            &[0x01, 0x02, 0x03],
            None
        ));
        assert!(check(
            &leaf(ConditionType::ExactHex, Value::String("010203".to_string())),
            &[0x01, 0x02, 0x03],
            None
        ));
        assert!(!check(
            &leaf(ConditionType::ExactHex, Value::String("0102".to_string())),
            &[0x01, 0x02, 0x03],
            None
        ));
    }

    #[test]
    fn integer_and_mask_conditions_compare_by_offset() {
        let mut offset = leaf(ConditionType::OffsetInt, Value::from(2));
        offset.offset = Some(1);
        offset.bytes = Some(1);
        assert!(check(&offset, &[0x00, 0x02], None));

        let mut mask = leaf(ConditionType::MaskEq, Value::from(0x03));
        mask.offset = Some(1);
        mask.bytes = Some(1);
        mask.mask = Some(0x0f);
        assert!(check(&mask, &[0x00, 0x13], None));

        let mut greater = leaf(ConditionType::OffsetInt, Value::from(1));
        greater.offset = Some(1);
        greater.operator = Some(ConditionOperator::Gt);
        assert!(check(&greater, &[0x00, 0x02], None));
    }

    #[test]
    fn length_regex_and_source_conditions_match() {
        let mut length = leaf(ConditionType::LengthRange, Value::Null);
        length.min = Some(2);
        length.max = Some(2);
        assert!(check(&length, &[0x01, 0x02], None));

        let mut regex = leaf(ConditionType::Regex, Value::Null);
        regex.pattern = Some("^AB".to_string());
        assert!(check(&regex, b"ABC", None));

        assert!(check(
            &leaf(
                ConditionType::SourceCidr,
                Value::String("192.168.1.0/24".to_string())
            ),
            &[],
            Some("192.168.1.5:1234")
        ));
        assert!(!check(
            &leaf(
                ConditionType::SourceCidr,
                Value::String("10.0.0.0/8".to_string())
            ),
            &[],
            Some("192.168.1.5:1234")
        ));
    }

    #[test]
    fn checksum_match_uses_available_definitions() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let checksums = vec![ChecksumDef {
            name: "sum".to_string(),
            algorithm: "SUM8".to_string(),
            range_from: 0,
            range_to: -2,
            write_offset: -1,
            write_bytes: 1,
            endian: Endian::None,
            params: None,
        }];
        let mut checksum = leaf(ConditionType::ChecksumMatch, Value::Null);
        checksum.checksum = Some("sum".to_string());
        let context = ConditionContext {
            data: &[0x01, 0x02, 0x03],
            source: None,
            checksums: &checksums,
            variables: &[],
            conn: None,
        };
        assert!(evaluate_condition(&checksum, &context).expect("校验条件"));

        let context = ConditionContext {
            data: &[0x01, 0x02, 0x04],
            source: None,
            checksums: &checksums,
            variables: &[],
            conn: None,
        };
        assert!(!evaluate_condition(&checksum, &context).expect("校验条件"));
    }

    #[test]
    fn tree_depth_limit_is_enforced_at_runtime() {
        let mut node = ConditionNode::Leaf(leaf(
            ConditionType::PrefixHex,
            Value::String("01".to_string()),
        ));
        for _ in 0..MAX_CONDITION_DEPTH {
            node = ConditionNode::Not(Box::new(node));
        }
        let context = ConditionContext {
            data: &[0x01],
            source: None,
            checksums: &[],
            variables: &[],
            conn: None,
        };
        let error = evaluate_node(&node, &context).expect_err("深度超限");
        assert_eq!(error.code, ErrorCode::RuleFailed);
    }

    #[test]
    fn regex_length_limit_and_invalid_parameters_are_rejected() {
        let mut regex = leaf(ConditionType::Regex, Value::Null);
        regex.pattern = Some("a".repeat(MAX_REGEX_PATTERN_LENGTH + 1));
        let context = ConditionContext {
            data: b"aaa",
            source: None,
            checksums: &[],
            variables: &[],
            conn: None,
        };
        assert_eq!(
            evaluate_condition(&regex, &context)
                .expect_err("超长正则")
                .code,
            ErrorCode::RuleFailed
        );

        let missing_mask = leaf(ConditionType::MaskEq, Value::from(1));
        assert_eq!(
            evaluate_condition(&missing_mask, &context)
                .expect_err("缺少掩码")
                .code,
            ErrorCode::RuleFailed
        );
    }

    #[test]
    fn any_all_and_not_compose() {
        let context = ConditionContext {
            data: &[0x01, 0x02],
            source: None,
            checksums: &[],
            variables: &[],
            conn: None,
        };
        let prefix = ConditionNode::Leaf(leaf(
            ConditionType::PrefixHex,
            Value::String("01".to_string()),
        ));
        let suffix = ConditionNode::Leaf(leaf(
            ConditionType::SuffixHex,
            Value::String("02".to_string()),
        ));
        let missing = ConditionNode::Leaf(leaf(
            ConditionType::ExactHex,
            Value::String("ff".to_string()),
        ));
        assert!(
            evaluate_node(&ConditionNode::All(vec![prefix.clone(), suffix]), &context)
                .expect("all")
        );
        assert!(evaluate_node(
            &ConditionNode::Any(vec![missing.clone(), prefix.clone()]),
            &context
        )
        .expect("any"));
        assert!(evaluate_node(&ConditionNode::Not(Box::new(missing)), &context).expect("not"));
    }
}
