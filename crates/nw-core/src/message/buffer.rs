//! 每连接有界消息环形缓冲。
//!
//! 容量默认 10,000 条；单条消息超过 `max_message_bytes` 时截断并置
//! `truncated=true`。查询按时间从新到旧返回，支持方向、关键字、时间窗、
//! 命令码过滤与游标分页。

use std::collections::VecDeque;

use crate::settings::{DEFAULT_MAX_FRAME_BYTES, DEFAULT_MESSAGE_BUFFER_SIZE};

use super::{Message, MessagePage, MessageQuery};

/// 有界环形消息缓冲。
#[derive(Debug, Clone)]
pub struct MessageBuffer {
    capacity: usize,
    max_message_bytes: usize,
    items: VecDeque<Message>,
}

impl MessageBuffer {
    /// 创建缓冲；容量或单条上限为 0 时回退默认值。
    pub fn new(capacity: usize, max_message_bytes: usize) -> Self {
        Self {
            capacity: if capacity == 0 {
                DEFAULT_MESSAGE_BUFFER_SIZE
            } else {
                capacity
            },
            max_message_bytes: if max_message_bytes == 0 {
                DEFAULT_MAX_FRAME_BYTES
            } else {
                max_message_bytes
            },
            items: VecDeque::new(),
        }
    }

    /// 使用 DESIGN 默认值创建缓冲。
    pub fn with_defaults() -> Self {
        Self::new(DEFAULT_MESSAGE_BUFFER_SIZE, DEFAULT_MAX_FRAME_BYTES)
    }

    /// 缓冲容量。
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// 单条消息字节上限。
    pub fn max_message_bytes(&self) -> usize {
        self.max_message_bytes
    }

    /// 当前条数。
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 写入一条消息；超限时截断。返回是否淘汰了最旧消息。
    pub fn push(&mut self, mut message: Message) -> bool {
        message.enforce_size_limit(self.max_message_bytes);
        self.items.push_back(message);
        let mut evicted = false;
        while self.items.len() > self.capacity {
            self.items.pop_front();
            evicted = true;
        }
        evicted
    }

    /// 按消息 ID 获取引用。
    pub fn get(&self, message_id: &str) -> Option<&Message> {
        self.items
            .iter()
            .find(|message| message.message_id == message_id)
    }

    /// 清空缓冲。
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// 返回缓冲中仍保留的最旧消息 ID。
    pub fn oldest_message_id(&self) -> Option<String> {
        self.items.front().map(|message| message.message_id.clone())
    }

    /// 按条件查询并分页。
    ///
    /// `items` 按时间从新到旧排列；`before_message_id` 指定后只返回更旧的消息。
    /// `total` 为满足过滤条件的总数（不扣减游标与分页限制）。
    pub fn query(&self, query: &MessageQuery) -> MessagePage {
        let limit = query.effective_limit();
        let total = self
            .items
            .iter()
            .filter(|message| message.matches(query))
            .count();
        let end = query
            .before_message_id
            .as_ref()
            .and_then(|cursor| {
                self.items
                    .iter()
                    .position(|message| &message.message_id == cursor)
            })
            .unwrap_or(self.items.len());

        let mut items = Vec::with_capacity(limit.min(end));
        let mut has_more = false;
        for message in self.items.iter().take(end).rev() {
            if !message.matches(query) {
                continue;
            }
            if items.len() >= limit {
                has_more = true;
                break;
            }
            items.push(message.clone());
        }

        MessagePage {
            items,
            total,
            has_more,
            oldest_message_id: self.oldest_message_id(),
        }
    }
}

impl Default for MessageBuffer {
    fn default() -> Self {
        Self::with_defaults()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Direction, MessageOrigin};

    fn message(data: &[u8], direction: Direction) -> Message {
        Message::from_bytes(
            "conn_1",
            None,
            direction,
            MessageOrigin::System,
            data,
            None,
            None,
        )
    }

    #[test]
    fn capacity_evicts_oldest() {
        let mut buffer = MessageBuffer::new(3, 1_024);
        let first = message(b"one", Direction::Rx);
        let first_id = first.message_id.clone();
        let second = message(b"two", Direction::Rx);
        let second_id = second.message_id.clone();

        assert!(!buffer.push(first));
        assert!(!buffer.push(second));
        assert!(!buffer.push(message(b"three", Direction::Rx)));
        assert!(buffer.push(message(b"four", Direction::Rx)));

        assert_eq!(buffer.len(), 3);
        assert!(buffer.get(&first_id).is_none());
        assert!(buffer.get(&second_id).is_some());
        assert_eq!(buffer.oldest_message_id(), Some(second_id));
    }

    #[test]
    fn query_pages_newest_first_with_cursor() {
        let mut buffer = MessageBuffer::new(10, 1_024);
        for index in 0..5 {
            buffer.push(message(format!("m{index}").as_bytes(), Direction::Rx));
        }
        let all_ids: Vec<String> = buffer.items.iter().map(|m| m.message_id.clone()).collect();

        let first_page = buffer.query(&MessageQuery {
            limit: 2,
            ..MessageQuery::default()
        });
        assert_eq!(first_page.total, 5);
        assert!(first_page.has_more);
        assert_eq!(first_page.items.len(), 2);
        assert_eq!(first_page.items[0].message_id, all_ids[4]);
        assert_eq!(first_page.items[1].message_id, all_ids[3]);

        let second_page = buffer.query(&MessageQuery {
            limit: 2,
            before_message_id: Some(all_ids[3].clone()),
            ..MessageQuery::default()
        });
        assert!(second_page.has_more);
        assert_eq!(second_page.items[0].message_id, all_ids[2]);
        assert_eq!(second_page.items[1].message_id, all_ids[1]);

        let last_page = buffer.query(&MessageQuery {
            limit: 2,
            before_message_id: Some(all_ids[1].clone()),
            ..MessageQuery::default()
        });
        assert!(!last_page.has_more);
        assert_eq!(last_page.items.len(), 1);
        assert_eq!(last_page.items[0].message_id, all_ids[0]);
    }

    #[test]
    fn filters_combine_direction_keyword_time_and_command() {
        let mut buffer = MessageBuffer::new(10, 1_024);
        let mut rx = message(b"alpha", Direction::Rx);
        rx.command_code = Some("01".to_string());
        rx.command_name = Some("Ping".to_string());
        rx.timestamp = 1_000;
        let mut tx = message(b"beta", Direction::Tx);
        tx.command_code = Some("02".to_string());
        tx.timestamp = 2_000;
        let mut text = message(b"gamma", Direction::Rx);
        text.text = Some("中文内容".to_string());
        text.timestamp = 3_000;
        buffer.push(rx);
        buffer.push(tx);
        buffer.push(text);

        assert_eq!(
            buffer
                .query(&MessageQuery {
                    direction: Some(Direction::Rx),
                    ..MessageQuery::default()
                })
                .total,
            2
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    keyword: Some("PING".to_string()),
                    ..MessageQuery::default()
                })
                .total,
            1
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    keyword: Some("中文".to_string()),
                    ..MessageQuery::default()
                })
                .total,
            1
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    command_code: Some("02".to_string()),
                    ..MessageQuery::default()
                })
                .total,
            1
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    from_time: Some(1_500),
                    to_time: Some(3_000),
                    ..MessageQuery::default()
                })
                .total,
            2
        );
    }

    #[test]
    fn origin_filter_matches_message_origin() {
        let mut buffer = MessageBuffer::new(10, 1_024);
        let mut ai = message(b"ai", Direction::Tx);
        ai.origin = MessageOrigin::Ai;
        let mut rule = message(b"rule", Direction::Tx);
        rule.origin = MessageOrigin::Rule;
        buffer.push(ai);
        buffer.push(rule);

        assert_eq!(
            buffer
                .query(&MessageQuery {
                    origin: Some(MessageOrigin::Ai),
                    ..MessageQuery::default()
                })
                .total,
            1
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    origin: Some(MessageOrigin::Manual),
                    ..MessageQuery::default()
                })
                .total,
            0
        );
        assert_eq!(
            buffer
                .query(&MessageQuery {
                    origin: Some(MessageOrigin::Rule),
                    ..MessageQuery::default()
                })
                .total,
            1
        );
    }

    #[test]
    fn oversize_message_is_truncated() {
        let mut buffer = MessageBuffer::new(10, 4);
        buffer.push(message(b"0123456789", Direction::Rx));

        let stored = buffer.items.front().expect("缓冲中应有消息");
        assert!(stored.truncated);
        assert_eq!(stored.size, 4);
        assert_eq!(stored.data_hex, "30313233");
    }

    #[test]
    fn clear_removes_all_messages() {
        let mut buffer = MessageBuffer::new(10, 1_024);
        buffer.push(message(b"one", Direction::Rx));
        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(buffer.oldest_message_id(), None);
    }
}
