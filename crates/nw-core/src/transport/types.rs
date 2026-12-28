//! 传输层公共类型与 trait。
//!
//! 签名与 DESIGN 6.3 节保持一致：协议描述、工厂、传输实现、数据回调与发送目标。

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreError;

/// 协议能力描述。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolSpec {
    /// 注册表键，例如 `tcp_client`。
    pub id: &'static str,
    /// 面向界面的显示名称。
    pub display_name: &'static str,
    /// 是否支持监听模式。
    pub supports_listen: bool,
    /// 是否支持多个 peer。
    pub supports_multi_peer: bool,
    /// 是否支持按地址定向发送。
    pub supports_address_target: bool,
    /// 是否支持主题（为 MQTT 等后续协议预留）。
    pub supports_topic: bool,
    /// 参数 JSON Schema 文本。
    pub param_schema: &'static str,
}

/// 传输工厂。
pub trait TransportFactory: Send + Sync {
    /// 返回协议能力描述。
    fn spec(&self) -> &'static ProtocolSpec;
    /// 校验参数并创建传输实例。
    fn create(
        &self,
        params: &serde_json::Map<String, Value>,
    ) -> Result<Box<dyn Transport>, CoreError>;
}

/// 传输实现。
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    /// 启动传输，并把数据、peer 与状态回调投递给 `sink`。
    async fn start(&self, sink: Arc<dyn TransportSink>) -> Result<(), CoreError>;
    /// 停止传输并显式关闭全部资源。
    async fn stop(&self) -> Result<(), CoreError>;
    /// 向指定目标发送原始字节。
    async fn send(&self, target: &SendTarget, data: &[u8]) -> Result<(), CoreError>;
    /// 返回当前 peer 快照。
    fn peers(&self) -> Vec<Peer>;
}

/// 传输回调。
#[async_trait::async_trait]
pub trait TransportSink: Send + Sync {
    /// 收到数据；`peer_id` 与服务端 peer 对应，`source` 为来源地址。
    async fn on_data(&self, peer_id: Option<&str>, source: Option<&str>, data: &[u8]);
    /// peer 列表变化。
    async fn on_peers(&self, peers: Vec<Peer>);
    /// 连接状态变化。
    async fn on_state(&self, state: ConnectionState, error: Option<CoreError>);
}

/// 发送目标。
#[derive(Debug, Clone, PartialEq)]
pub enum SendTarget {
    /// 默认目标：客户端为唯一对端，服务端为广播。
    Default,
    /// 指定 peer。
    Peer {
        /// peer ID。
        peer_id: String,
    },
    /// 指定远端地址。
    Address {
        /// `host:port` 形式的地址。
        address: String,
    },
    /// 为后续协议（如 MQTT topic）预留。
    Custom(Value),
}

/// 连接状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConnectionState {
    /// 空闲。
    Idle,
    /// 正在建立连接。
    Connecting,
    /// 已连接。
    Connected,
    /// 正在监听。
    Listening,
    /// 失败。
    Failed,
    /// 正在关闭。
    Closing,
    /// 已关闭。
    Closed,
}

/// peer 信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    /// peer ID。
    pub peer_id: String,
    /// 远端地址。
    pub remote_address: String,
    /// 接入时间（毫秒时间戳）。
    pub connected_at: i64,
    /// 接收字节数。
    pub rx_bytes: u64,
    /// 发送字节数。
    pub tx_bytes: u64,
    /// 运行期客户端参数：变量名 → 文本值；仅服务端连接维护。
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
}

impl Peer {
    /// 创建零统计的 peer。
    pub fn new(peer_id: String, remote_address: String, connected_at: i64) -> Self {
        Self {
            peer_id,
            remote_address,
            connected_at,
            rx_bytes: 0,
            tx_bytes: 0,
            vars: BTreeMap::new(),
        }
    }
}
