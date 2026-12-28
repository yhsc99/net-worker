//! 事件总线。
//!
//! 提供广播订阅、有界环形缓冲、游标续读与按条件等待。
//! `eventId` 全局严格递增；缓冲淘汰后旧游标返回 `NOT_FOUND`，并提示最新游标。

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::error::{CoreError, ErrorCode};

/// 事件缓冲默认容量。
pub const DEFAULT_EVENT_BUFFER_SIZE: usize = 10_000;
/// 广播通道容量；慢订阅者会收到 `Lagged`，可凭游标补读。
const BROADCAST_CAPACITY: usize = 1_024;
/// 等待游标过期时返回的错误明细键。
const LATEST_CURSOR_KEY: &str = "latestCursor";

/// 事件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EventKind {
    /// 连接状态变化。
    ConnectionState,
    /// peer 列表变化。
    PeerList,
    /// 收发消息。
    Message,
    /// 规则命中。
    RuleHit,
    /// 连接统计更新。
    Stats,
    /// 运行期错误。
    Error,
    /// 协议包变化。
    PackChanged,
    /// 设置变化。
    SettingsChanged,
}

/// 事件实体。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// 全局递增事件 ID。
    pub event_id: u64,
    /// 事件产生时间（毫秒时间戳）。
    pub event_time: i64,
    /// 事件类型。
    pub kind: EventKind,
    /// 关联连接 ID。
    pub connection_id: Option<String>,
    /// 事件载荷，结构由 `kind` 决定。
    pub payload: Value,
}

/// 事件等待过滤条件。
///
/// 两个字段均为空时匹配全部事件；同时存在时需同时满足。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventFilter {
    /// 只接收这些类型的事件。
    pub kinds: Option<Vec<EventKind>>,
    /// 只接收这些连接的事件。
    pub connection_ids: Option<Vec<String>>,
}

impl EventFilter {
    /// 判断事件是否满足过滤条件。
    pub fn matches(&self, event: &Event) -> bool {
        let kind_matches = self
            .kinds
            .as_ref()
            .is_none_or(|kinds| kinds.contains(&event.kind));
        let connection_matches = self.connection_ids.as_ref().is_none_or(|ids| {
            event
                .connection_id
                .as_ref()
                .is_some_and(|connection_id| ids.contains(connection_id))
        });
        kind_matches && connection_matches
    }
}

/// 等待结果。
#[derive(Debug, Clone, PartialEq)]
pub struct WaitResult {
    /// 满足条件的事件；超时为空。
    pub events: Vec<Event>,
    /// 已消费到的最新游标，可直接用于下一次等待。
    pub cursor: u64,
}

/// 事件总线内部状态。
struct BusState {
    events: VecDeque<Event>,
    capacity: usize,
    next_id: u64,
}

/// 事件总线。
///
/// 可克隆共享；内部使用广播通道通知等待者，并用有界缓冲支持游标补读。
#[derive(Clone)]
pub struct EventBus {
    state: std::sync::Arc<Mutex<BusState>>,
    sender: broadcast::Sender<Event>,
}

impl EventBus {
    /// 创建事件总线；容量为 0 时回退默认容量。
    pub fn new(capacity: usize) -> Self {
        let capacity = if capacity == 0 {
            DEFAULT_EVENT_BUFFER_SIZE
        } else {
            capacity
        };
        let (sender, _receiver) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            state: std::sync::Arc::new(Mutex::new(BusState {
                events: VecDeque::with_capacity(capacity.min(1_024)),
                capacity,
                next_id: 1,
            })),
            sender,
        }
    }

    /// 创建使用默认容量的事件总线。
    pub fn with_default_capacity() -> Self {
        Self::new(DEFAULT_EVENT_BUFFER_SIZE)
    }

    /// 订阅后续事件；订阅者只收到订阅之后发布的事件。
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }

    /// 发布事件并返回已分配 ID 的事件实体。
    pub fn publish(
        &self,
        kind: EventKind,
        connection_id: Option<String>,
        payload: Value,
    ) -> Result<Event, CoreError> {
        let mut state = self.lock()?;
        let event = Event {
            event_id: state.next_id,
            event_time: now_ms(),
            kind,
            connection_id,
            payload,
        };
        state.next_id = state.next_id.saturating_add(1);
        state.events.push_back(event.clone());
        while state.events.len() > state.capacity {
            state.events.pop_front();
        }
        drop(state);
        // 无订阅者时发送失败是正常情况，事件仍保留在环形缓冲中。
        let _ = self.sender.send(event.clone());
        Ok(event)
    }

    /// 返回当前最新事件 ID；尚无事件时为 0。
    pub fn latest_cursor(&self) -> Result<u64, CoreError> {
        let state = self.lock()?;
        Ok(state.next_id.saturating_sub(1))
    }

    /// 读取游标之后的事件。
    ///
    /// 游标已被缓冲淘汰时返回 `NOT_FOUND`，`detail.latestCursor` 给出最新游标。
    pub fn since(&self, cursor: u64) -> Result<Vec<Event>, CoreError> {
        let state = self.lock()?;
        let latest = state.next_id.saturating_sub(1);
        if cursor > latest {
            return Ok(Vec::new());
        }
        if let Some(oldest) = state.events.front().map(|event| event.event_id) {
            if cursor.saturating_add(1) < oldest {
                return Err(CoreError::with_detail(
                    ErrorCode::NotFound,
                    "事件游标已过期，请从最新游标继续",
                    serde_json::json!({ LATEST_CURSOR_KEY: latest }),
                ));
            }
        }
        Ok(state
            .events
            .iter()
            .filter(|event| event.event_id > cursor)
            .cloned()
            .collect())
    }

    /// 等待游标之后满足条件的事件。
    ///
    /// `timeout` 到期时返回空事件列表与最新游标；游标过期返回 `NOT_FOUND`。
    pub async fn wait(
        &self,
        cursor: u64,
        filter: &EventFilter,
        timeout: Duration,
    ) -> Result<WaitResult, CoreError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut receiver = self.subscribe();
        let mut current = cursor;

        loop {
            let batch = self.since(current)?;
            let mut matched = Vec::new();
            for event in batch {
                current = event.event_id;
                if filter.matches(&event) {
                    matched.push(event);
                }
            }
            if !matched.is_empty() {
                return Ok(WaitResult {
                    events: matched,
                    cursor: current,
                });
            }

            match tokio::time::timeout_at(deadline, receiver.recv()).await {
                Ok(Ok(_)) => continue,
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    return Ok(WaitResult {
                        events: Vec::new(),
                        cursor: self.latest_cursor()?,
                    });
                }
                Err(_) => {
                    return Ok(WaitResult {
                        events: Vec::new(),
                        cursor: self.latest_cursor()?,
                    });
                }
            }
        }
    }

    /// 获取状态锁，锁中毒映射为内部错误。
    fn lock(&self) -> Result<MutexGuard<'_, BusState>, CoreError> {
        self.state
            .lock()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "事件总线状态锁已中毒"))
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::with_default_capacity()
    }
}

/// 当前毫秒时间戳；系统时钟异常时回退 0。
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn event_ids_are_strictly_increasing() {
        let bus = EventBus::new(8);
        let first = bus
            .publish(EventKind::Stats, None, serde_json::json!({}))
            .expect("发布事件");
        let second = bus
            .publish(EventKind::Stats, None, serde_json::json!({}))
            .expect("发布事件");

        assert_eq!(first.event_id, 1);
        assert_eq!(second.event_id, 2);
        assert_eq!(bus.latest_cursor().expect("最新游标"), 2);
    }

    #[tokio::test]
    async fn since_reads_events_after_cursor() {
        let bus = EventBus::new(8);
        for index in 0..3 {
            bus.publish(
                EventKind::Message,
                Some(format!("conn_{index}")),
                serde_json::json!({ "index": index }),
            )
            .expect("发布事件");
        }

        let events = bus.since(1).expect("续读事件");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_id, 2);
        assert_eq!(events[1].event_id, 3);
        assert!(bus.since(3).expect("无新事件").is_empty());
    }

    #[tokio::test]
    async fn since_rejects_evicted_cursor_with_latest_cursor_detail() {
        let bus = EventBus::new(3);
        for _ in 0..5 {
            bus.publish(EventKind::Stats, None, serde_json::json!({}))
                .expect("发布事件");
        }

        let error = bus.since(0).expect_err("旧游标应失败");
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(
            error.detail.as_ref().expect("错误明细")[LATEST_CURSOR_KEY],
            5
        );

        let events = bus.since(2).expect("有效游标续读");
        assert_eq!(events.len(), 3);
        assert_eq!(events.first().map(|event| event.event_id), Some(3));
    }

    #[tokio::test]
    async fn wait_returns_matching_event_and_advances_cursor() {
        let bus = EventBus::new(8);
        let waiting_bus = bus.clone();
        let handle = tokio::spawn(async move {
            let filter = EventFilter {
                kinds: Some(vec![EventKind::Message]),
                connection_ids: Some(vec!["conn_1".to_string()]),
            };
            waiting_bus
                .wait(0, &filter, Duration::from_secs(2))
                .await
                .expect("等待事件")
        });

        tokio::task::yield_now().await;
        bus.publish(
            EventKind::Stats,
            Some("conn_1".to_string()),
            serde_json::json!({}),
        )
        .expect("发布无关事件");
        let event = bus
            .publish(
                EventKind::Message,
                Some("conn_1".to_string()),
                serde_json::json!({ "messageId": "msg_1" }),
            )
            .expect("发布目标事件");

        let result = handle.await.expect("等待任务");
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].event_id, event.event_id);
        assert_eq!(result.cursor, event.event_id);
    }

    #[tokio::test]
    async fn wait_times_out_with_empty_events_and_latest_cursor() {
        let bus = EventBus::new(8);
        bus.publish(EventKind::Stats, None, serde_json::json!({}))
            .expect("发布事件");

        let cursor = bus.latest_cursor().expect("最新游标");
        let result = bus
            .wait(cursor, &EventFilter::default(), Duration::from_millis(20))
            .await
            .expect("等待超时");

        assert!(result.events.is_empty());
        assert_eq!(result.cursor, 1);
    }
}
