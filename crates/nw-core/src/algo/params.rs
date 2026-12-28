//! 脚本算法参数解析。
//!
//! 协议包里的 `ChecksumDef.params` 只保存「算法参数名 → 协议包变量名」，
//! 不保存参数字面值。组装方向按变量解析后的取值调用脚本；拆解与
//! `CHECKSUM_MATCH` 方向只接受 `CONSTANT` 变量，其余类型返回「未校验」。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::checksum::ChecksumDef;
use crate::error::{CoreError, ErrorCode};
use crate::framing::decode_hex;
use crate::pack::model::Endian;
use crate::vars::resolver::json_to_text;
use crate::vars::{
    connection_var_value, ConnVarContext, ResolveContext, VariableDef, VariableKind,
};

use super::manifest::{ParamDecl, ParamSource, ParamType, ScriptAlgorithm, SYSTEM_ENDIAN_PARAM};

/// 传给脚本的单个参数值。
#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    /// 整数。
    Integer(i64),
    /// 文本。
    Text(String),
    /// 字节串。
    Bytes(Vec<u8>),
    /// 布尔值。
    Boolean(bool),
}

/// 一次脚本调用的参数表。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlgorithmParams {
    values: BTreeMap<String, ParamValue>,
}

impl AlgorithmParams {
    /// 创建空参数表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 写入一个参数。
    pub fn insert(&mut self, name: impl Into<String>, value: ParamValue) {
        self.values.insert(name.into(), value);
    }

    /// 读取一个参数。
    pub fn get(&self, name: &str) -> Option<&ParamValue> {
        self.values.get(name)
    }

    /// 参数个数。
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// 是否没有参数。
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// 按清单声明构造只含系统参数默认值的参数表。
    ///
    /// 用于没有协议包上下文的自测与整数计算入口；协议包变量参数由调用方
    /// 继续绑定。
    pub fn with_system_defaults(
        manifest: &super::manifest::Manifest,
        endian: Endian,
    ) -> Result<Self, CoreError> {
        let mut params = Self::new();
        apply_system_params(manifest, endian, &mut params);
        Ok(params)
    }

    /// 按声明顺序遍历参数。
    pub fn iter(&self) -> impl Iterator<Item = (&String, &ParamValue)> {
        self.values.iter()
    }

    /// 由调用方直接给出的 JSON 取值构造参数表（自测与 MCP `test_algorithm`）。
    ///
    /// 缺少必填参数、出现未声明星的参数或类型不匹配返回 `INVALID_ARGUMENT`。
    pub fn from_json(
        manifest: &super::manifest::Manifest,
        values: &serde_json::Map<String, Value>,
    ) -> Result<Self, CoreError> {
        let mut params = Self::new();
        for (name, _value) in values {
            if manifest.param(name).is_none() {
                return Err(CoreError::invalid_argument(format!(
                    "算法 {} 未声明参数 {name}",
                    manifest.id
                )));
            }
        }
        for decl in &manifest.params {
            if decl.source == ParamSource::System {
                let text = match values.get(&decl.name) {
                    Some(value) => parse_endian_json(value)?,
                    None => Endian::None,
                };
                params.insert(decl.name.clone(), ParamValue::Text(endian_text(text).to_string()));
                continue;
            }
            match values.get(&decl.name) {
                Some(value) => {
                    let parsed = parse_json_value(decl, value)?;
                    params.insert(decl.name.clone(), parsed);
                }
                None if decl.required => {
                    return Err(CoreError::invalid_argument(format!(
                        "缺少必填参数：{}",
                        decl.name
                    )))
                }
                None => {}
            }
        }
        Ok(params)
    }
}

/// 参数可用性：拆解方向可能因变量不是常量而无法校验。
#[derive(Debug, Clone, PartialEq)]
pub enum ParamReadiness {
    /// 参数齐全，可以调用脚本。
    Ready(AlgorithmParams),
    /// 无法校验收敛，原因用于展示。
    Unverified(String),
}

/// 校验必填变量参数是否都已绑定。
pub fn ensure_required(
    manifest: &super::manifest::Manifest,
    params: &AlgorithmParams,
) -> Result<(), CoreError> {
    for decl in manifest.variable_params() {
        if decl.required && params.get(&decl.name).is_none() {
            return Err(CoreError::with_detail(
                ErrorCode::PackInvalid,
                format!("脚本算法 {} 缺少参数绑定：{}", manifest.id, decl.name),
                serde_json::json!({ "algorithmId": manifest.id }),
            ));
        }
    }
    Ok(())
}

/// 协议包字节序的脚本文本。
pub const fn endian_text(endian: Endian) -> &'static str {
    match endian {
        Endian::None => "NONE",
        Endian::Le => "LE",
        Endian::Be => "BE",
    }
}

/// 把清单声明的系统参数写入参数表。
///
/// 系统参数不经过协议包变量解析；目前只有 `endian`，取值来自
/// `ChecksumDef.endian`。
pub fn apply_system_params(
    manifest: &super::manifest::Manifest,
    endian: Endian,
    params: &mut AlgorithmParams,
) {
    for decl in &manifest.params {
        if decl.source == ParamSource::System && decl.name == SYSTEM_ENDIAN_PARAM {
            params.insert(
                decl.name.clone(),
                ParamValue::Text(endian_text(endian).to_string()),
            );
        }
    }
}

/// 解析自测参数里的字节序取值。
fn parse_endian_json(value: &Value) -> Result<Endian, CoreError> {
    match value {
        Value::String(text) => match text.trim().to_ascii_uppercase().as_str() {
            "NONE" => Ok(Endian::None),
            "LE" => Ok(Endian::Le),
            "BE" => Ok(Endian::Be),
            _ => Err(CoreError::invalid_argument(
                "endian 只能是 NONE、BE 或 LE",
            )),
        },
        _ => Err(CoreError::invalid_argument("endian 必须是字符串")),
    }
}

/// 组装方向解析脚本参数。
pub fn resolve_for_build(
    def: &ChecksumDef,
    ctx: &ResolveContext<'_>,
) -> Result<Option<AlgorithmParams>, CoreError> {
    let Some(script) = crate::checksum::registry::script_of(&def.algorithm) else {
        return Ok(None);
    };
    let mapping = def.params.clone().unwrap_or_default();
    let mut params = AlgorithmParams::with_system_defaults(&script.manifest, def.endian)?;
    for decl in script.manifest.variable_params() {
        let Some(variable_name) = mapping.get(&decl.name) else {
            continue;
        };
        let text = build_variable_text(variable_name, ctx)?;
        let value = convert_text(decl, &text)?;
        params.insert(decl.name.clone(), value);
    }
    Ok(Some(params))
}

/// 拆解 / `CHECKSUM_MATCH` 方向解析脚本参数。
///
/// 系统参数（字节序）直接来自校验定义；变量参数绑定的变量不是 `CONSTANT`
/// 时返回 `Unverified`，由调用方标记「未校验」而不是判失败。
pub fn resolve_for_verify(
    def: &ChecksumDef,
    variables: &[VariableDef],
    conn: Option<&ConnVarContext<'_>>,
) -> Result<ParamReadiness, CoreError> {
    let Some(script) = crate::checksum::registry::script_of(&def.algorithm) else {
        return Ok(ParamReadiness::Ready(AlgorithmParams::new()));
    };
    let mapping = def.params.clone().unwrap_or_default();
    let mut params = AlgorithmParams::with_system_defaults(&script.manifest, def.endian)?;
    for decl in script.manifest.variable_params() {
        let Some(variable_name) = mapping.get(&decl.name) else {
            continue;
        };
        let Some(variable) = variables.iter().find(|item| item.name == *variable_name) else {
            return Ok(ParamReadiness::Unverified(format!(
                "参数 {} 绑定的变量 {variable_name} 不存在",
                decl.name
            )));
        };
        let text = match variable.kind {
            VariableKind::Constant => {
                let Some(value) = variable.value.as_ref() else {
                    return Ok(ParamReadiness::Unverified(format!(
                        "参数 {} 绑定的常量 {variable_name} 缺少取值",
                        decl.name
                    )));
                };
                json_to_text(value)
            }
            VariableKind::Connection => {
                let values = conn.map(|context| context.values);
                let connection_name = conn.map(|context| context.connection_name);
                match connection_var_value(variable, values, connection_name) {
                    Ok(value) => value,
                    Err(reason) => {
                        return Ok(ParamReadiness::Unverified(format!(
                            "参数 {} 无法取到变量「{}」：{reason}",
                            decl.name,
                            variable.display_name()
                        )))
                    }
                }
            }
            _ => {
                return Ok(ParamReadiness::Unverified(format!(
                    "参数 {} 绑定的变量「{}」不是常量或每条连接填写，无法校验",
                    decl.name,
                    variable.display_name()
                )))
            }
        };
        match convert_text(decl, &text) {
            Ok(parsed) => params.insert(decl.name.clone(), parsed),
            Err(_) => {
                return Ok(ParamReadiness::Unverified(format!(
                    "参数 {} 的取值无法按 {} 类型解析",
                    decl.name,
                    decl.kind.as_str()
                )))
            }
        }
    }
    Ok(ParamReadiness::Ready(params))
}

/// 取变量在组装方向上的当前文本值。
fn build_variable_text(
    name: &str,
    ctx: &ResolveContext<'_>,
) -> Result<String, CoreError> {
    let variable = ctx
        .variables
        .iter()
        .find(|item| item.name == name)
        .ok_or_else(|| {
            CoreError::new(
                ErrorCode::BuildFailed,
                format!("脚本参数绑定的变量不存在：{name}"),
            )
        })?;
    match variable.kind {
        VariableKind::Constant => variable
            .value
            .as_ref()
            .map(json_to_text)
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::BuildFailed,
                    format!("常量变量缺少 value：{name}"),
                )
            }),
        VariableKind::Input => ctx
            .overrides
            .get(name)
            .or(variable.value.as_ref())
            .map(json_to_text)
            .ok_or_else(|| {
                CoreError::new(
                    ErrorCode::BuildFailed,
                    format!("输入变量未提供取值：{name}"),
                )
            }),
        VariableKind::Connection => {
            if let Some(value) = ctx.overrides.get(name) {
                return Ok(json_to_text(value));
            }
            connection_var_value(variable, ctx.conn_vars, ctx.connection_name)
                .map_err(|reason| CoreError::new(ErrorCode::BuildFailed, reason))
        }
        VariableKind::AutoSeq => Ok(ctx
            .runtime
            .peek_auto_seq(name)
            .or(variable.initial)
            .unwrap_or(1)
            .to_string()),
    }
}

/// 把参数文本转换为声明类型。
fn convert_text(decl: &ParamDecl, text: &str) -> Result<ParamValue, CoreError> {
    match decl.kind {
        ParamType::Integer => Ok(ParamValue::Integer(parse_integer(text).ok_or_else(
            || {
                CoreError::new(
                    ErrorCode::BuildFailed,
                    format!("参数 {} 不是整数", decl.name),
                )
            },
        )?)),
        ParamType::String => Ok(ParamValue::Text(text.to_string())),
        ParamType::Bytes => {
            let cleaned = text.trim();
            if cleaned.is_empty() {
                return Ok(ParamValue::Bytes(Vec::new()));
            }
            let bytes = decode_hex(cleaned).map_err(|_| {
                CoreError::new(
                    ErrorCode::BuildFailed,
                    format!("参数 {} 不是合法 HEX", decl.name),
                )
            })?;
            Ok(ParamValue::Bytes(bytes))
        }
        ParamType::Boolean => Ok(ParamValue::Boolean(parse_boolean(text).ok_or_else(
            || {
                CoreError::new(
                    ErrorCode::BuildFailed,
                    format!("参数 {} 不是布尔值", decl.name),
                )
            },
        )?)),
    }
}

/// 解析十进制或 `0x` 前缀十六进制整数。
fn parse_integer(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<i64>().ok()
    }
}

/// 解析布尔文本。
fn parse_boolean(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

/// 按声明类型解析直接给出的 JSON 值。
fn parse_json_value(decl: &ParamDecl, value: &Value) -> Result<ParamValue, CoreError> {
    match decl.kind {
        ParamType::Integer => {
            if let Some(number) = value.as_i64() {
                Ok(ParamValue::Integer(number))
            } else if let Some(text) = value.as_str() {
                parse_integer(text)
                    .map(ParamValue::Integer)
                    .ok_or_else(|| type_error(decl, "整数"))
            } else {
                Err(type_error(decl, "整数"))
            }
        }
        ParamType::String => value
            .as_str()
            .map(|text| ParamValue::Text(text.to_string()))
            .ok_or_else(|| type_error(decl, "字符串")),
        ParamType::Bytes => {
            let text = value.as_str().ok_or_else(|| type_error(decl, "HEX 字符串"))?;
            if text.trim().is_empty() {
                return Ok(ParamValue::Bytes(Vec::new()));
            }
            let bytes = decode_hex(text).map_err(|_| {
                CoreError::invalid_argument(format!("参数 {} 不是合法 HEX", decl.name))
            })?;
            Ok(ParamValue::Bytes(bytes))
        }
        ParamType::Boolean => value
            .as_bool()
            .map(ParamValue::Boolean)
            .ok_or_else(|| type_error(decl, "布尔值")),
    }
}

/// 构造类型错误。
fn type_error(decl: &ParamDecl, expected: &str) -> CoreError {
    CoreError::invalid_argument(format!(
        "参数 {} 必须是{expected}（声明类型 {}）",
        decl.name,
        decl.kind.as_str()
    ))
}

/// 供 `list_algorithms` 使用的参数说明。
pub fn describe_params(script: &ScriptAlgorithm) -> Vec<ParamDeclaration> {
    script
        .manifest
        .params
        .iter()
        .map(|decl| ParamDeclaration {
            name: decl.name.clone(),
            kind: decl.kind.as_str().to_string(),
            source: decl.source.as_str().to_string(),
            required: decl.required,
            secret: decl.secret,
        })
        .collect()
}

/// 参数声明的外部展示形式。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamDeclaration {
    /// 参数名。
    pub name: String,
    /// 类型文本。
    pub kind: String,
    /// 取值来源：`variable` / `system`。
    pub source: String,
    /// 是否必填。
    pub required: bool,
    /// 是否密钥类。
    pub secret: bool,
}
