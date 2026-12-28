//! 事件批量推送。
//!
//! 订阅 `nw-core` 事件总线，通过固定事件名 `nw://event` 推送到前端：
//! `MESSAGE` 事件按 50ms 聚合为数组后推送，其余事件立即推送。
//! 聚合逻辑独立为 [`MessageAggregator`]，便于单测批量大小与到点 flush。

use std::time::Duration;

use nw_core::event::{Event, EventBus, EventKind};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::time::Instant;

/// 前端订阅的固定事件名。
pub const EVENT_NAME: &str = "nw://event";
/// 数据写入后的独立通知事件名；不进入 `nw://event` 缓冲，避免改变 MCP 游标契约。
pub const DATA_CHANGED_EVENT: &str = "nw://data-changed";
/// `MESSAGE` 事件聚合窗口。
pub const MESSAGE_BATCH_INTERVAL: Duration = Duration::from_millis(50);
/// 单批最大事件数；达到后立即 flush，避免一次推送过大。
pub const MESSAGE_BATCH_MAX: usize = 100;

/// 数据变更类别。
pub mod data_category {
    /// 协议包。
    pub const PACKS: &str = "packs";
    /// 脚本算法。
    pub const ALGORITHMS: &str = "algorithms";
    /// 连接配置。
    pub const CONNECTIONS: &str = "connections";
    /// 设置。
    pub const SETTINGS: &str = "settings";
}

/// 数据变更操作。
pub mod data_action {
    /// 新增。
    pub const CREATED: &str = "created";
    /// 修改 / 覆盖保存。
    pub const UPDATED: &str = "updated";
    /// 删除。
    pub const DELETED: &str = "deleted";
    /// 导入。
    pub const IMPORTED: &str = "imported";
    /// 重新加载。
    pub const RELOADED: &str = "reloaded";
    /// 恢复默认。
    pub const RESTORED: &str = "restored";
}

/// 数据变更来源。
pub mod data_source {
    /// 界面命令。
    pub const UI: &str = "ui";
    /// MCP 工具。
    pub const MCP: &str = "mcp";
}

/// `nw://data-changed` 事件载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataChanged {
    /// 变更类别：`packs` / `algorithms` / `connections` / `settings`。
    pub category: &'static str,
    /// 变更操作：`created` / `updated` / `deleted` / `imported` / `reloaded` / `restored`。
    pub action: &'static str,
    /// 来源：`ui` / `mcp`。
    pub source: &'static str,
    /// 受影响的协议包 / 连接 / 算法 id；批量操作可为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// 推送一条数据变更通知；推送失败只记录日志，不影响写入结果。
pub fn emit_data_changed(
    handle: &AppHandle,
    category: &'static str,
    action: &'static str,
    source: &'static str,
    id: Option<String>,
) {
    let payload = DataChanged {
        category,
        action,
        source,
        id,
    };
    if let Err(error) = handle.emit(DATA_CHANGED_EVENT, payload) {
        tracing::warn!(%error, category, action, "推送数据变更通知失败");
    }
}

/// `MESSAGE` 事件聚合器。
///
/// 仅聚合消息事件；调用方把非消息事件直接推送。`push` 在达到批量上限时
/// 返回整批，`flush_if_due` 在超过时间窗口时返回整批。
pub struct MessageAggregator {
    interval: Duration,
    max_batch: usize,
    opened_at: Option<Instant>,
    pending: Vec<Event>,
}

impl MessageAggregator {
    /// 以指定聚合窗口与批量上限创建聚合器。
    pub fn new(interval: Duration, max_batch: usize) -> Self {
        Self {
            interval,
            max_batch,
            opened_at: None,
            pending: Vec::new(),
        }
    }

    /// 使用默认 50ms / 100 条配置创建聚合器。
    pub fn with_defaults() -> Self {
        Self::new(MESSAGE_BATCH_INTERVAL, MESSAGE_BATCH_MAX)
    }

    /// 加入一条消息事件；达到批量上限时返回整批。
    pub fn push(&mut self, event: Event, now: Instant) -> Option<Vec<Event>> {
        if self.pending.is_empty() {
            self.opened_at = Some(now);
        }
        self.pending.push(event);
        if self.max_batch > 0 && self.pending.len() >= self.max_batch {
            return self.take();
        }
        None
    }

    /// 当前时间已到聚合窗口时返回整批；未到或为空时返回 `None`。
    pub fn flush_if_due(&mut self, now: Instant) -> Option<Vec<Event>> {
        let due = self
            .opened_at
            .is_some_and(|opened| now.duration_since(opened) >= self.interval);
        if due {
            self.take()
        } else {
            None
        }
    }

    /// 无条件取出当前批次。
    pub fn flush(&mut self) -> Option<Vec<Event>> {
        self.take()
    }

    /// 当前待推送事件数。
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// 是否没有待推送事件。
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// 取出批次并重置窗口。
    fn take(&mut self) -> Option<Vec<Event>> {
        if self.pending.is_empty() {
            return None;
        }
        self.opened_at = None;
        Some(std::mem::take(&mut self.pending))
    }
}

impl Default for MessageAggregator {
    fn default() -> Self {
        Self::with_defaults()
    }
}

/// 启动事件推送任务并返回任务句柄。
///
/// 任务持有广播订阅；中止任务即退订。慢订阅者收到 `Lagged` 时记录警告后继续。
pub fn spawn_event_forwarder(
    handle: AppHandle,
    events: &EventBus,
) -> tauri::async_runtime::JoinHandle<()> {
    let mut receiver = events.subscribe();
    let mut aggregator = MessageAggregator::with_defaults();
    let mut ticker = tokio::time::interval(MESSAGE_BATCH_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                received = receiver.recv() => match received {
                    Ok(event) => {
                        if event.kind == EventKind::Message {
                            if let Some(batch) = aggregator.push(event, Instant::now()) {
                                emit_batch(&handle, batch);
                            }
                        } else if let Err(error) = handle.emit(EVENT_NAME, &event) {
                            tracing::warn!(%error, "推送事件失败");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "事件订阅落后，部分事件被丢弃");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = ticker.tick() => {
                    if let Some(batch) = aggregator.flush_if_due(Instant::now()) {
                        emit_batch(&handle, batch);
                    }
                }
            }
        }
        if let Some(batch) = aggregator.flush() {
            emit_batch(&handle, batch);
        }
    })
}

/// 推送一批消息事件。
fn emit_batch(handle: &AppHandle, batch: Vec<Event>) {
    if let Err(error) = handle.emit(EVENT_NAME, batch) {
        tracing::warn!(%error, "推送消息事件批次失败");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 构造测试事件。
    fn message_event(index: u64) -> Event {
        Event {
            event_id: index,
            event_time: index as i64,
            kind: EventKind::Message,
            connection_id: Some("conn_1".to_string()),
            payload: json!({ "message": { "messageId": format!("msg_{index}") } }),
        }
    }

    #[test]
    fn batch_flushes_when_reaching_max_size() {
        let mut aggregator = MessageAggregator::new(Duration::from_millis(50), 3);
        let now = Instant::now();

        assert!(aggregator.push(message_event(1), now).is_none());
        assert!(aggregator.push(message_event(2), now).is_none());
        let batch = aggregator
            .push(message_event(3), now)
            .expect("达到上限应立即 flush");
        assert_eq!(batch.len(), 3);
        assert_eq!(batch[2].event_id, 3);
        assert!(aggregator.is_empty());
    }

    #[test]
    fn batch_flushes_after_interval() {
        let mut aggregator = MessageAggregator::new(Duration::from_millis(50), 100);
        let start = Instant::now();

        aggregator.push(message_event(1), start);
        assert!(aggregator
            .flush_if_due(start + Duration::from_millis(49))
            .is_none());
        assert_eq!(aggregator.len(), 1);

        let batch = aggregator
            .flush_if_due(start + Duration::from_millis(50))
            .expect("到点应 flush");
        assert_eq!(batch.len(), 1);
        assert!(aggregator.is_empty());
    }

    #[test]
    fn empty_aggregator_never_flushes() {
        let mut aggregator = MessageAggregator::with_defaults();
        let now = Instant::now();
        assert!(aggregator.flush_if_due(now).is_none());
        assert!(aggregator.flush().is_none());
        assert_eq!(aggregator.len(), 0);
    }

    #[test]
    fn data_changed_payload_serializes_camel_case() {
        let payload = DataChanged {
            category: data_category::PACKS,
            action: data_action::UPDATED,
            source: data_source::MCP,
            id: Some("demo".to_string()),
        };
        let value = serde_json::to_value(&payload).expect("序列化数据变更通知");
        assert_eq!(value["category"], "packs");
        assert_eq!(value["action"], "updated");
        assert_eq!(value["source"], "mcp");
        assert_eq!(value["id"], "demo");

        let without_id = DataChanged {
            id: None,
            ..payload
        };
        let value = serde_json::to_value(&without_id).expect("序列化无 id 通知");
        assert!(value.get("id").is_none());
    }
}
