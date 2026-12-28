//! socket 传输实现：TCP 客户端/服务端、UDP 客户端/服务端。
//!
//! 四个实现共享参数解析、地址解析与错误映射；所有监听型传输在停止时显式
//! 关闭监听器与全部 peer 套接字，保证端口可立即重新绑定。

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use tokio::net::lookup_host;

use crate::error::CoreError;

pub mod tcp_client;
pub mod tcp_server;
pub mod udp_client;
pub mod udp_server;

use super::ProtocolSpec;
use super::TransportFactory;

/// 单次读取缓冲区大小。
pub(crate) const READ_BUFFER_BYTES: usize = 64 * 1024;
/// TCP 监听 backlog。
pub(crate) const LISTEN_BACKLOG: u32 = 1_024;

/// 创建四个内置 socket 工厂。
pub fn builtin_factories() -> Vec<Box<dyn TransportFactory>> {
    vec![
        Box::new(tcp_client::TcpClientFactory),
        Box::new(tcp_server::TcpServerFactory),
        Box::new(udp_client::UdpClientFactory),
        Box::new(udp_server::UdpServerFactory),
    ]
}

/// 返回四个内置协议的能力描述。
pub fn builtin_specs() -> Vec<&'static ProtocolSpec> {
    vec![
        &tcp_client::TCP_CLIENT_SPEC,
        &tcp_server::TCP_SERVER_SPEC,
        &udp_client::UDP_CLIENT_SPEC,
        &udp_server::UDP_SERVER_SPEC,
    ]
}

/// 读取必填字符串参数。
pub(crate) fn required_string(params: &Map<String, Value>, key: &str) -> Result<String, CoreError> {
    match params.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        Some(Value::String(_)) | Some(Value::Null) | None => Err(CoreError::invalid_argument(
            format!("缺少参数或参数为空：{key}"),
        )),
        Some(_) => Err(CoreError::invalid_argument(format!(
            "参数类型错误，应为字符串：{key}"
        ))),
    }
}

/// 读取可选字符串参数。
pub(crate) fn optional_string(
    params: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, CoreError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.trim().is_empty() => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim().to_string())),
        Some(_) => Err(CoreError::invalid_argument(format!(
            "参数类型错误，应为字符串：{key}"
        ))),
    }
}

/// 读取必填端口参数；0 与超过 65535 均视为越界。
pub(crate) fn required_port(params: &Map<String, Value>, key: &str) -> Result<u16, CoreError> {
    match params.get(key) {
        Some(value) => parse_port(key, value),
        None => Err(CoreError::invalid_argument(format!("缺少参数：{key}"))),
    }
}

/// 读取可选端口参数。
pub(crate) fn optional_port(
    params: &Map<String, Value>,
    key: &str,
) -> Result<Option<u16>, CoreError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse_port(key, value).map(Some),
    }
}

/// 解析端口值并做范围校验。
fn parse_port(key: &str, value: &Value) -> Result<u16, CoreError> {
    let number = value
        .as_u64()
        .ok_or_else(|| CoreError::invalid_argument(format!("端口必须为整数：{key}")))?;
    if number == 0 || number > u16::MAX as u64 {
        return Err(CoreError::invalid_argument(format!(
            "端口越界（1-65535）：{key}={number}"
        )));
    }
    Ok(number as u16)
}

/// 读取必填 IP 地址参数。
pub(crate) fn required_ip(params: &Map<String, Value>, key: &str) -> Result<IpAddr, CoreError> {
    let value = required_string(params, key)?;
    IpAddr::from_str(&value)
        .map_err(|_| CoreError::invalid_argument(format!("非法地址：{key}={value}")))
}

/// 读取可选 IP 地址参数。
pub(crate) fn optional_ip(
    params: &Map<String, Value>,
    key: &str,
) -> Result<Option<IpAddr>, CoreError> {
    match optional_string(params, key)? {
        Some(value) => IpAddr::from_str(&value)
            .map(Some)
            .map_err(|_| CoreError::invalid_argument(format!("非法地址：{key}={value}"))),
        None => Ok(None),
    }
}

/// 解析远端地址；支持 IP 与主机名。
pub(crate) async fn resolve_remote(host: &str, port: u16) -> Result<Vec<SocketAddr>, CoreError> {
    let addresses: Vec<_> = lookup_host((host, port))
        .await
        .map_err(|error| {
            CoreError::invalid_argument(format!("无法解析地址 {host}:{port}：{error}"))
        })?
        .collect();
    if addresses.is_empty() {
        return Err(CoreError::invalid_argument(format!(
            "地址无可用结果：{host}:{port}"
        )));
    }
    Ok(addresses)
}

/// 把绑定阶段的 socket IO 错误映射为 `PORT_IN_USE`。
pub(crate) fn map_bind_error(error: std::io::Error) -> CoreError {
    if error.kind() == std::io::ErrorKind::AddrInUse {
        CoreError::port_in_use("端口已被占用，请修改端口或先停止占用该端口的连接")
    } else {
        CoreError::port_in_use(format!("绑定端口失败：{error}"))
    }
}

/// 当前毫秒时间戳。
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 选择与远端地址同族的未指定本地地址。
pub(crate) fn unspecified_for(remote: SocketAddr) -> IpAddr {
    match remote {
        SocketAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::transport::{get, specs};

    #[test]
    fn four_builtin_protocols_are_registered() {
        let expected = ["tcp_client", "tcp_server", "udp_client", "udp_server"];
        for id in expected {
            assert!(get(id).is_some(), "缺少内置协议：{id}");
        }
        let registered = specs();
        for id in expected {
            assert!(
                registered.iter().any(|spec| spec.id == id),
                "能力列表缺少：{id}"
            );
        }
        assert_eq!(builtin_specs().len(), 4);
    }

    #[test]
    fn builtin_factories_reject_missing_required_params() {
        let empty = Map::new();
        for factory in builtin_factories() {
            let error = factory.create(&empty).err().expect("缺少必填参数应失败");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! 回环单测共享的记录型 sink 与等待工具。

    use std::collections::HashSet;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use async_trait::async_trait;

    use crate::error::{CoreError, ErrorCode};
    use crate::transport::{ConnectionState, Peer, TransportSink};

    /// 单条记录的数据回调。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RecordedData {
        /// peer ID。
        pub peer_id: Option<String>,
        /// 来源地址。
        pub source: Option<String>,
        /// 数据内容。
        pub data: Vec<u8>,
    }

    /// 记录全部回调的 sink。
    #[derive(Default)]
    pub struct RecordingSink {
        data: Mutex<Vec<RecordedData>>,
        peers: Mutex<Vec<Peer>>,
        states: Mutex<Vec<(ConnectionState, Option<ErrorCode>)>>,
    }

    #[async_trait]
    impl TransportSink for RecordingSink {
        async fn on_data(&self, peer_id: Option<&str>, source: Option<&str>, data: &[u8]) {
            let mut guard = self
                .data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.push(RecordedData {
                peer_id: peer_id.map(ToString::to_string),
                source: source.map(ToString::to_string),
                data: data.to_vec(),
            });
        }

        async fn on_peers(&self, peers: Vec<Peer>) {
            *self
                .peers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = peers;
        }

        async fn on_state(&self, state: ConnectionState, error: Option<CoreError>) {
            self.states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((state, error.map(|value| value.code)));
        }
    }

    impl RecordingSink {
        /// 返回数据回调快照。
        pub fn data(&self) -> Vec<RecordedData> {
            self.data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// 返回 peer 快照。
        pub fn peers(&self) -> Vec<Peer> {
            self.peers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// 返回状态回调快照。
        pub fn states(&self) -> Vec<(ConnectionState, Option<ErrorCode>)> {
            self.states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// 等待收到与期望内容一致的数据。
        pub async fn wait_for_data(&self, expected: &[u8]) -> RecordedData {
            wait_until("收到期望数据", || {
                self.data().iter().any(|item| item.data == expected)
            })
            .await;
            self.data()
                .into_iter()
                .find(|item| item.data == expected)
                .expect("等待条件已满足")
        }

        /// 等待 peer 数量达到期望值。
        pub async fn wait_for_peer_count(&self, expected: usize) -> Vec<Peer> {
            wait_until("peer 数量达到期望", || self.peers().len() == expected).await;
            self.peers()
        }

        /// 等待出现指定状态。
        pub async fn wait_for_state(&self, expected: ConnectionState) {
            wait_until("出现期望状态", || {
                self.states().iter().any(|(state, _)| *state == expected)
            })
            .await;
        }
    }

    /// 在超时前反复检查条件。
    pub async fn wait_until(message: &str, mut predicate: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if predicate() {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("等待超时：{message}");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// 已分配给测试的 TCP 端口，避免并行测试拿到同一端口。
    static RESERVED_TCP_PORTS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    /// 已分配给测试的 UDP 端口。
    static RESERVED_UDP_PORTS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();

    /// 申请一个当前测试进程内唯一的空闲 TCP 端口（绑定后立即释放）。
    pub fn free_tcp_port() -> u16 {
        let reserved = RESERVED_TCP_PORTS.get_or_init(|| Mutex::new(HashSet::new()));
        let mut guard = reserved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("申请空闲 TCP 端口");
            let port = listener.local_addr().expect("读取本地地址").port();
            drop(listener);
            if guard.insert(port) {
                return port;
            }
        }
    }

    /// 申请一个当前测试进程内唯一的空闲 UDP 端口（绑定后立即释放）。
    pub fn free_udp_port() -> u16 {
        let reserved = RESERVED_UDP_PORTS.get_or_init(|| Mutex::new(HashSet::new()));
        let mut guard = reserved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("申请空闲 UDP 端口");
            let port = socket.local_addr().expect("读取本地地址").port();
            drop(socket);
            if guard.insert(port) {
                return port;
            }
        }
    }

    /// 构造回环测试 sink。
    pub fn recording_sink() -> Arc<RecordingSink> {
        Arc::new(RecordingSink::default())
    }
}
