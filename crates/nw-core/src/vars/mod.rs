//! 变量定义与解析。
//!
//! 变量语法与 DESIGN 6.9 一致：内置变量、接收帧变量、协议包变量与校验
//! 占位符。解析失败统一返回 `BUILD_FAILED`，不得截断后继续发送。

use std::collections::BTreeMap;

use chrono::{Datelike, Local, LocalResult, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod content;
pub mod registry;
pub mod resolver;

pub use content::{
    contains_checksum_placeholder, render_content, render_content_parts, ChecksumPlaceholder,
    RenderedContent,
};

/// 单个协议包最多声明的「每条连接填写」变量数量。
pub const MAX_CONNECTION_VARIABLES: usize = 64;
/// 单个连接变量值的字符数上限。
pub const MAX_CONNECTION_VAR_VALUE_CHARS: usize = 256;

/// 协议包变量定义。
///
/// 变量只有一种：声明在协议包「变量」面板。取值方式由 `kind` 决定，
/// 其中 `CONNECTION` 表示每条连接各填一份值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableDef {
    /// 变量名，`${var:名称}` 引用。
    pub name: String,
    /// 中文名，界面展示用；缺省回退英文名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_zh: Option<String>,
    /// 变量类型。
    pub kind: VariableKind,
    /// 常量值、输入默认值或「每条连接填写」的包默认值。
    #[serde(default)]
    pub value: Option<Value>,
    /// 自增起始值。
    #[serde(default)]
    pub initial: Option<i64>,
    /// 自增回绕上限。
    #[serde(default)]
    pub wrap: Option<i64>,
    /// 输入提示。
    #[serde(default)]
    pub prompt: Option<String>,
    /// 填写说明；「每条连接填写」时显示在连接对话框。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 适用端；仅「每条连接填写」有效，缺省按客户端处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<VariableScope>,
}

impl VariableDef {
    /// 界面展示名：优先中文名，缺省回退英文名。
    pub fn display_name(&self) -> &str {
        self.name_zh
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.name)
    }

    /// 是否为「每条连接填写」变量。
    pub fn is_connection(&self) -> bool {
        matches!(self.kind, VariableKind::Connection)
    }

    /// 包默认值文本；空值视为没有默认值。
    pub fn default_text(&self) -> Option<String> {
        self.value
            .as_ref()
            .map(resolver::json_to_text)
            .filter(|text| !text.trim().is_empty())
    }

    /// 是否必填：有默认值就是选填，没有默认值就是必填。
    pub fn requires_connection_value(&self) -> bool {
        self.is_connection() && self.default_text().is_none()
    }

    /// 适用端；旧数据缺省按客户端处理。
    pub fn connection_scope(&self) -> VariableScope {
        self.scope.unwrap_or_default()
    }

    /// 是否适用于指定连接角色；角色未知时视为适用，避免误挡新协议。
    pub fn applies_to_role(&self, role: Option<ConnectionRole>) -> bool {
        self.connection_scope().applies_to(role)
    }
}

/// 连接角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionRole {
    /// 主动连接的对端（tcp_client / udp_client）。
    Client,
    /// 监听连接的对端（tcp_server / udp_server）。
    Server,
}

impl ConnectionRole {
    /// 按连接协议判断角色；非内置协议返回 `None`。
    pub fn from_protocol(protocol: &str) -> Option<Self> {
        match protocol.trim().to_ascii_lowercase().as_str() {
            "tcp_client" | "udp_client" => Some(Self::Client),
            "tcp_server" | "udp_server" => Some(Self::Server),
            _ => None,
        }
    }

    /// 角色中文名。
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Client => "客户端",
            Self::Server => "服务端",
        }
    }
}

/// 「每条连接填写」变量的适用端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VariableScope {
    /// 仅客户端连接填写。
    #[default]
    Client,
    /// 仅服务端连接填写。
    Server,
    /// 客户端与服务端连接都填写。
    Both,
}

impl VariableScope {
    /// 是否适用于指定连接角色；角色未知时视为适用。
    pub fn applies_to(self, role: Option<ConnectionRole>) -> bool {
        match role {
            None => true,
            Some(role) => matches!(
                (self, role),
                (Self::Both, _) | (Self::Client, ConnectionRole::Client) | (Self::Server, ConnectionRole::Server)
            ),
        }
    }

    /// 适用端中文名。
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Client => "客户端",
            Self::Server => "服务端",
            Self::Both => "两端",
        }
    }
}

/// 变量类型（取值方式）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VariableKind {
    /// 自动递增。
    AutoSeq,
    /// 常量。
    Constant,
    /// 发送时输入。
    Input,
    /// 每条连接填写。
    Connection,
}

impl VariableKind {
    /// 取值方式的中文名。
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::AutoSeq => "自增序号",
            Self::Constant => "常量",
            Self::Input => "发送时输入",
            Self::Connection => "每条连接填写",
        }
    }
}

/// 当前连接的变量上下文：连接值与连接名。
#[derive(Debug, Clone, Copy)]
pub struct ConnVarContext<'a> {
    /// 连接填写的值。
    pub values: &'a BTreeMap<String, String>,
    /// 连接名称，用于错误提示。
    pub connection_name: &'a str,
}

/// 按「连接值 > 包默认值」取「每条连接填写」变量；都没有时返回可展示的原因。
pub fn connection_var_value(
    variable: &VariableDef,
    conn_vars: Option<&BTreeMap<String, String>>,
    connection_name: Option<&str>,
) -> Result<String, String> {
    if !variable.is_connection() {
        return Err(format!(
            "变量「{}」（{}）不是每条连接填写的变量",
            variable.display_name(),
            variable.name
        ));
    }
    if let Some(value) = conn_vars
        .and_then(|vars| vars.get(&variable.name))
        .filter(|value| !value.trim().is_empty())
    {
        return Ok(value.clone());
    }
    if let Some(default) = variable.default_text() {
        return Ok(default);
    }
    match connection_name.filter(|name| !name.trim().is_empty()) {
        Some(connection) => Err(format!(
            "连接「{connection}」还没有填写「{}」，协议包也没有默认值",
            variable.display_name()
        )),
        None => Err(format!(
            "缺少连接变量「{}」：请指定连接，或直接提供该变量的值",
            variable.display_name()
        )),
    }
}
pub use resolver::{
    resolve, ResolveContext, RxContext, VarRuntime, MAX_NESTING_DEPTH, MAX_RESOLVE_BYTES,
};

/// 本机本地时间分量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTimeParts {
    /// 年。
    pub year: i32,
    /// 月（1..=12）。
    pub month: u32,
    /// 日（1..=31）。
    pub day: u32,
    /// 时（0..=23）。
    pub hour: u32,
    /// 分（0..=59）。
    pub minute: u32,
    /// 秒（0..=59）。
    pub second: u32,
    /// 毫秒（0..=999）。
    pub millisecond: u32,
    /// ISO 星期（1=周一，7=周日）。
    pub weekday: u8,
}

/// 把毫秒时间戳转换为本机本地时间分量。
pub fn local_datetime_parts(ms: i64) -> LocalDateTimeParts {
    let utc = chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp_millis(0).expect("Unix epoch"));
    let local = utc.with_timezone(&Local);
    LocalDateTimeParts {
        year: local.year(),
        month: local.month(),
        day: local.day(),
        hour: local.hour(),
        minute: local.minute(),
        second: local.second(),
        millisecond: local.timestamp_millis().rem_euclid(1_000) as u32,
        weekday: local.weekday().number_from_monday() as u8,
    }
}

/// 把毫秒时间戳按本机本地时区格式化为 8 字节 BCD 时间的十六进制文本。
///
/// 字节顺序为年（两位 BCD）、月、日、时、分、秒、星期（1=周一），
/// 与 `TIME_BCD8` 字段一致；输出为 16 个小写十六进制字符。
pub fn format_time_bcd8_hex(ms: i64) -> String {
    let parts = local_datetime_parts(ms);
    let year = parts.year.clamp(0, 9_999) as u32;
    let components = [
        year / 100,
        year % 100,
        parts.month,
        parts.day,
        parts.hour,
        parts.minute,
        parts.second,
        u32::from(parts.weekday),
    ];
    let mut text = String::with_capacity(16);
    for part in components {
        let value = part.min(99);
        text.push(char::from(b'0' + (value / 10) as u8));
        text.push(char::from(b'0' + (value % 10) as u8));
    }
    text
}

/// 把毫秒时间戳按本机本地时区格式化为 `YYYY-MM-DD HH:MM:SS`。
pub fn format_datetime(ms: i64) -> String {
    let parts = local_datetime_parts(ms);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second
    )
}

/// 解析 `YYYY-MM-DD HH:MM:SS`、`YYYY/MM/DD HH:MM:SS`、
/// `YYYY-MM-DDTHH:MM:SS` 或 `YYYYMMDDHHMMSS` 为本机本地时区毫秒时间戳。
///
/// 夏令时重复时段取较早的一次；不存在的本地时间返回 `None`。
pub fn parse_datetime(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().all(|character| character.is_ascii_digit()) {
        if trimmed.len() != 14 {
            return None;
        }
        let year = trimmed.get(0..4)?.parse::<i32>().ok()?;
        let month = trimmed.get(4..6)?.parse::<u32>().ok()?;
        let day = trimmed.get(6..8)?.parse::<u32>().ok()?;
        let hour = trimmed.get(8..10)?.parse::<u32>().ok()?;
        let minute = trimmed.get(10..12)?.parse::<u32>().ok()?;
        let second = trimmed.get(12..14)?.parse::<u32>().ok()?;
        return local_timestamp_ms(year, month, day, hour, minute, second);
    }

    let normalized = trimmed.replace('T', " ").replace('/', "-");
    let mut parts = normalized.split_whitespace();
    let date = parts.next()?;
    let time = parts.next().unwrap_or("00:00:00");
    let mut date_parts = date.split('-');
    let year = date_parts.next()?.parse::<i32>().ok()?;
    let month = date_parts.next()?.parse::<u32>().ok()?;
    let day = date_parts.next()?.parse::<u32>().ok()?;
    let mut time_parts = time.split(':');
    let hour = time_parts.next()?.parse::<u32>().ok()?;
    let minute = time_parts.next()?.parse::<u32>().ok()?;
    let second = time_parts
        .next()
        .map_or(Some(0), |value| value.parse::<u32>().ok())?;
    local_timestamp_ms(year, month, day, hour, minute, second)
}

/// 按本机本地时区把日期时间分量转换为毫秒时间戳。
fn local_timestamp_ms(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    match Local.with_ymd_and_hms(year, month, day, hour, minute, second) {
        LocalResult::Single(datetime) => Some(datetime.timestamp_millis()),
        LocalResult::Ambiguous(earliest, _latest) => Some(earliest.timestamp_millis()),
        LocalResult::None => None,
    }
}

/// 返回某个时间戳在本机本地时区对应的 ISO 星期（1=周一，7=周日）。
pub fn iso_weekday(ms: i64) -> u8 {
    local_datetime_parts(ms).weekday
}

/// 把日期转换为 1970-01-01 起的天数。
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 把 1970-01-01 起的天数转换为公历日期。
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 {
        month_part + 3
    } else {
        month_part - 9
    };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetime_round_trips_in_local_timezone() {
        let text = "2026-12-10 08:30:15";
        let ms = parse_datetime(text).expect("解析时间");
        let local = Local
            .with_ymd_and_hms(2026, 12, 10, 8, 30, 15)
            .earliest()
            .expect("构造本地时间");
        assert_eq!(ms, local.timestamp_millis());
        assert_eq!(format_datetime(ms), text);
        assert_eq!(parse_datetime("2026/12/10T08:30:15"), Some(ms));
        assert_eq!(parse_datetime("20261210083015"), Some(ms));
        assert_eq!(format_time_bcd8_hex(ms), "2026121008301504");
        assert_eq!(iso_weekday(ms), 4);
    }

    #[test]
    fn invalid_datetime_is_rejected() {
        assert_eq!(parse_datetime("2026-13-10 08:30:15"), None);
        assert_eq!(parse_datetime("2026-12-10 25:30:15"), None);
        assert_eq!(parse_datetime("2026-02-31 08:30:15"), None);
        assert_eq!(parse_datetime("not-a-time"), None);
    }
}
