//! 进程内自增 ID 生成。
//!
//! 消息不落盘，重启后重新计数；ID 前缀固定为 `conn_`、`msg_`、`peer_`。

use std::sync::atomic::{AtomicU64, Ordering};

/// 连接 ID 计数器。
static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
/// 消息 ID 计数器。
static NEXT_MESSAGE_ID: AtomicU64 = AtomicU64::new(1);
/// peer ID 计数器。
static NEXT_PEER_ID: AtomicU64 = AtomicU64::new(1);
/// 定时任务 ID 计数器。
static NEXT_PERIODIC_TASK_ID: AtomicU64 = AtomicU64::new(1);

/// 生成下一个连接 ID，形如 `conn_1`。
pub fn next_connection_id() -> String {
    next_id(&NEXT_CONNECTION_ID, "conn_")
}

/// 生成下一个消息 ID，形如 `msg_1`。
pub fn next_message_id() -> String {
    next_id(&NEXT_MESSAGE_ID, "msg_")
}

/// 生成下一个 peer ID，形如 `peer_1`。
pub fn next_peer_id() -> String {
    next_id(&NEXT_PEER_ID, "peer_")
}

/// 生成下一个定时任务 ID，形如 `task_1`。
pub fn next_periodic_task_id() -> String {
    next_id(&NEXT_PERIODIC_TASK_ID, "task_")
}

/// 从计数器取值并拼接前缀。
fn next_id(counter: &AtomicU64, prefix: &str) -> String {
    let value = counter.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}{value}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_prefixed_and_strictly_increasing() {
        let first = next_connection_id();
        let second = next_connection_id();
        assert!(first.starts_with("conn_"));
        assert!(second.starts_with("conn_"));

        let first_number: u64 = first["conn_".len()..].parse().expect("解析连接序号");
        let second_number: u64 = second["conn_".len()..].parse().expect("解析连接序号");
        assert!(second_number > first_number);
    }

    #[test]
    fn message_and_peer_ids_use_their_own_prefix() {
        assert!(next_message_id().starts_with("msg_"));
        assert!(next_peer_id().starts_with("peer_"));
        assert!(next_periodic_task_id().starts_with("task_"));
    }
}
