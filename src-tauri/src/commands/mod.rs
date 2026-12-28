//! Tauri 命令层。
//!
//! 按 DESIGN 第 10 节划分连接、消息、协议包、拆解、规则与状态命令；错误统一由
//! `nw_core::error::CoreError` 序列化为 `{ code, message, detail }`。

use nw_core::error::CoreError;
use nw_core::pack::{PackStore, ProtocolPack};

use crate::state::AppState;

pub mod algorithms;
pub mod connection;
pub mod message;
pub mod pack;
pub mod parse;
pub mod rule;
pub mod state;

/// 取出必填参数；缺失时返回 `INVALID_ARGUMENT`。
pub(crate) fn required<T>(value: Option<T>, field: &str) -> Result<T, CoreError> {
    value.ok_or_else(|| CoreError::invalid_argument(format!("缺少参数：{field}")))
}

/// 以应用数据目录创建协议包仓库。
pub(crate) fn pack_store(state: &AppState) -> PackStore {
    PackStore::new(state.store.root())
}

/// 读取协议包；不存在时由仓库返回 `PACK_NOT_FOUND`。
pub(crate) fn load_pack(state: &AppState, pack_id: &str) -> Result<ProtocolPack, CoreError> {
    pack_store(state).load(pack_id)
}
