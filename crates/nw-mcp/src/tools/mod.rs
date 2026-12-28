//! MCP 工具参数模型与执行入口。
//!
//! 每个子模块对应 DESIGN 第 11 节的一类工具；参数结构只用于协议层
//! schema 与 JSON 编解码，核心数据模型一律复用 `nw-core`。

use nw_core::error::{CoreError, ErrorCode};
use serde::Serialize;
use serde_json::Value;

pub mod algorithms;
pub mod connection;
pub mod message;
pub mod pack;
pub mod parse;
pub mod rule;
pub mod state;

/// 把工具参数序列化为 camelCase JSON 对象。
pub(crate) fn to_params<T: Serialize>(value: T) -> Result<Value, CoreError> {
    serde_json::to_value(value).map_err(|error| {
        CoreError::new(ErrorCode::Internal, format!("序列化工具参数失败：{error}"))
    })
}
