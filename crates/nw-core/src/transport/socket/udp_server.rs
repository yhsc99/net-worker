//! UDP 服务端传输。
//!
//! 参数：`bindAddress`、`port`。按来源地址维护 peer；`Default` 目标为广播，
//! 也支持按 `Peer` 或 `Address` 单播。

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
use tokio::net::UdpSocket;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::error::CoreError;
use crate::ids;
use crate::transport::{
    ConnectionState, Peer, ProtocolSpec, SendTarget, Transport, TransportFactory, TransportSink,
};

use super::{map_bind_error, now_ms, required_ip, required_port, READ_BUFFER_BYTES};

/// 协议 id。
pub const PROTOCOL_ID: &str = "udp_server";

/// 协议能力描述。
pub static UDP_SERVER_SPEC: ProtocolSpec = ProtocolSpec {
    id: PROTOCOL_ID,
    display_name: "UDP 服务端",
    supports_listen: true,
    supports_multi_peer: true,
    supports_address_target: true,
    supports_topic: false,
    param_schema: r#"{"type":"object","required":["bindAddress","port"],"properties":{"bindAddress":{"type":"string"},"port":{"type":"integer","minimum":1,"maximum":65535}}}"#,
};

/// UDP 服务端工厂。
pub struct UdpServerFactory;

impl TransportFactory for UdpServerFactory {
    fn spec(&self) -> &'static ProtocolSpec {
        &UDP_SERVER_SPEC
    }

    fn create(&self, params: &Map<String, Value>) -> Result<Box<dyn Transport>, CoreError> {
        Ok(Box::new(UdpServerTransport {
            bind_address: required_ip(params, "bindAddress")?,
            port: required_port(params, "port")?,
            state: Arc::new(ServerState::default()),
        }))
    }
}

/// UDP 服务端传输实例。
pub struct UdpServerTransport {
    bind_address: std::net::IpAddr,
    port: u16,
    state: Arc<ServerState>,
}

/// 按来源地址维护的 peer。
struct PeerHandle {
    peer: Peer,
    address: SocketAddr,
}

/// UDP 服务端运行状态。
#[derive(Default)]
struct ServerState {
    sink: Mutex<Option<Arc<dyn TransportSink>>>,
    socket: Mutex<Option<Arc<UdpSocket>>>,
    peers: Mutex<BTreeMap<SocketAddr, PeerHandle>>,
    task: Mutex<Option<JoinHandle<()>>>,
    running: AtomicBool,
    closing: AtomicBool,
}

impl ServerState {
    /// 返回当前 peer 列表。
    async fn peer_list(&self) -> Vec<Peer> {
        self.peers
            .lock()
            .await
            .values()
            .map(|handle| handle.peer.clone())
            .collect()
    }

    /// 累加 peer 发送字节数。
    async fn add_tx(&self, peer_id: &str, bytes: usize) {
        for handle in self.peers.lock().await.values_mut() {
            if handle.peer.peer_id == peer_id {
                handle.peer.tx_bytes = handle.peer.tx_bytes.saturating_add(bytes as u64);
                break;
            }
        }
    }
}

#[async_trait]
impl Transport for UdpServerTransport {
    async fn start(&self, sink: Arc<dyn TransportSink>) -> Result<(), CoreError> {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return Err(CoreError::invalid_argument("UDP 服务端已启动"));
        }
        self.state.closing.store(false, Ordering::SeqCst);
        *self.state.sink.lock().await = Some(Arc::clone(&sink));

        let address = SocketAddr::new(self.bind_address, self.port);
        let socket = match UdpSocket::bind(address).await {
            Ok(socket) => Arc::new(socket),
            Err(error) => {
                let error = map_bind_error(error);
                self.state.running.store(false, Ordering::SeqCst);
                sink.on_state(ConnectionState::Failed, Some(error.clone()))
                    .await;
                return Err(error);
            }
        };
        *self.state.socket.lock().await = Some(Arc::clone(&socket));

        let task = tokio::spawn(recv_loop(
            socket,
            Arc::clone(&self.state),
            Arc::clone(&sink),
        ));
        *self.state.task.lock().await = Some(task);

        sink.on_state(ConnectionState::Listening, None).await;
        sink.on_peers(Vec::new()).await;
        Ok(())
    }

    async fn stop(&self) -> Result<(), CoreError> {
        self.state.closing.store(true, Ordering::SeqCst);
        self.state.running.store(false, Ordering::SeqCst);

        let sink = self.state.sink.lock().await.clone();
        if let Some(sink) = &sink {
            sink.on_state(ConnectionState::Closing, None).await;
        }
        if let Some(task) = self.state.task.lock().await.take() {
            task.abort();
            let _ = task.await;
        }
        *self.state.socket.lock().await = None;
        self.state.peers.lock().await.clear();

        if let Some(sink) = &sink {
            sink.on_peers(Vec::new()).await;
            sink.on_state(ConnectionState::Closed, None).await;
        }
        Ok(())
    }

    async fn send(&self, target: &SendTarget, data: &[u8]) -> Result<(), CoreError> {
        if !self.state.running.load(Ordering::SeqCst) {
            return Err(CoreError::connection_failed("UDP 服务端未启动"));
        }

        let targets: Vec<(Option<String>, SocketAddr)> = match target {
            SendTarget::Default => self
                .state
                .peers
                .lock()
                .await
                .values()
                .map(|handle| (Some(handle.peer.peer_id.clone()), handle.address))
                .collect(),
            SendTarget::Peer { peer_id } => {
                let peers = self.state.peers.lock().await;
                let handle = peers
                    .values()
                    .find(|handle| handle.peer.peer_id == *peer_id)
                    .ok_or_else(|| CoreError::not_found(format!("peer 不存在：{peer_id}")))?;
                vec![(Some(peer_id.clone()), handle.address)]
            }
            SendTarget::Address { address } => {
                let address = SocketAddr::from_str(address)
                    .map_err(|_| CoreError::invalid_argument(format!("非法地址：{address}")))?;
                let peer_id = self
                    .state
                    .peers
                    .lock()
                    .await
                    .iter()
                    .find(|(key, _)| **key == address)
                    .map(|(_, handle)| handle.peer.peer_id.clone());
                vec![(peer_id, address)]
            }
            SendTarget::Custom(_) => {
                return Err(CoreError::invalid_argument(
                    "UDP 服务端不支持自定义发送目标",
                ));
            }
        };

        if targets.is_empty() {
            return Err(CoreError::send_failed("当前没有已接入的设备，无法发送"));
        }

        let socket = self
            .state
            .socket
            .lock()
            .await
            .clone()
            .ok_or_else(|| CoreError::connection_failed("UDP 服务端未启动"))?;
        for (peer_id, address) in targets {
            socket.send_to(data, address).await.map_err(|error| {
                CoreError::send_failed(format!("UDP 发送到 {address} 失败：{error}"))
            })?;
            if let Some(peer_id) = peer_id {
                self.state.add_tx(&peer_id, data.len()).await;
            }
        }
        Ok(())
    }

    fn peers(&self) -> Vec<Peer> {
        self.state
            .peers
            .try_lock()
            .map(|peers| peers.values().map(|handle| handle.peer.clone()).collect())
            .unwrap_or_default()
    }
}

/// 接收数据报并按来源维护 peer。
async fn recv_loop(socket: Arc<UdpSocket>, state: Arc<ServerState>, sink: Arc<dyn TransportSink>) {
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    loop {
        let (size, source) = match socket.recv_from(&mut buffer).await {
            Ok(value) => value,
            Err(error) => {
                if !state.closing.load(Ordering::SeqCst) {
                    state.running.store(false, Ordering::SeqCst);
                    sink.on_state(
                        ConnectionState::Failed,
                        Some(CoreError::connection_failed(format!(
                            "UDP 接收失败：{error}"
                        ))),
                    )
                    .await;
                }
                return;
            }
        };

        let (peer_id, is_new) = {
            let mut peers = state.peers.lock().await;
            match peers.get_mut(&source) {
                Some(handle) => {
                    handle.peer.rx_bytes = handle.peer.rx_bytes.saturating_add(size as u64);
                    (handle.peer.peer_id.clone(), false)
                }
                None => {
                    let peer = Peer::new(ids::next_peer_id(), source.to_string(), now_ms());
                    let peer_id = peer.peer_id.clone();
                    peers.insert(
                        source,
                        PeerHandle {
                            peer,
                            address: source,
                        },
                    );
                    (peer_id, true)
                }
            }
        };

        if is_new {
            sink.on_peers(state.peer_list().await).await;
        }
        let source_text = source.to_string();
        sink.on_data(
            Some(peer_id.as_str()),
            Some(source_text.as_str()),
            &buffer[..size],
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::transport::socket::test_support::{free_udp_port, recording_sink, wait_until};
    use std::time::Duration;

    fn params(port: u16) -> Map<String, Value> {
        let mut params = Map::new();
        params.insert(
            "bindAddress".to_string(),
            Value::String("127.0.0.1".to_string()),
        );
        params.insert("port".to_string(), Value::from(port));
        params
    }

    #[tokio::test]
    async fn udp_server_multi_peer_unicast_broadcast_and_rebind() {
        let port = free_udp_port();
        let factory = UdpServerFactory;
        let transport = factory.create(&params(port)).expect("创建 UDP 服务端");
        let sink = recording_sink();
        transport
            .start(sink.clone())
            .await
            .expect("启动 UDP 服务端");

        let first = UdpSocket::bind("127.0.0.1:0").await.expect("绑定客户端 1");
        let second = UdpSocket::bind("127.0.0.1:0").await.expect("绑定客户端 2");
        let clients = vec![first, second];
        let server = SocketAddr::from(([127, 0, 0, 1], port));

        clients[0]
            .send_to(b"hello-1", server)
            .await
            .expect("客户端 1 发送");
        wait_until("peer 1 出现", || sink.peers().len() == 1).await;
        clients[1]
            .send_to(b"hello-2", server)
            .await
            .expect("客户端 2 发送");
        let peers = sink.wait_for_peer_count(2).await;

        transport
            .send(&SendTarget::Default, b"broadcast-udp")
            .await
            .expect("广播");
        let mut buffer = [0u8; 64];
        for client in &clients {
            let (size, _) =
                tokio::time::timeout(Duration::from_secs(3), client.recv_from(&mut buffer))
                    .await
                    .expect("等待广播数据")
                    .expect("接收广播");
            assert_eq!(&buffer[..size], b"broadcast-udp");
        }

        let target_peer = peers[0].clone();
        let target_index = clients
            .iter()
            .position(|client| {
                client
                    .local_addr()
                    .map(|address| address.to_string() == target_peer.remote_address)
                    .unwrap_or(false)
            })
            .expect("定位目标客户端");

        transport
            .send(
                &SendTarget::Peer {
                    peer_id: target_peer.peer_id.clone(),
                },
                b"peer-udp",
            )
            .await
            .expect("按 peer 单播");
        let (size, _) = tokio::time::timeout(
            Duration::from_secs(3),
            clients[target_index].recv_from(&mut buffer),
        )
        .await
        .expect("等待 peer 单播")
        .expect("接收 peer 单播");
        assert_eq!(&buffer[..size], b"peer-udp");

        let other_index = (target_index + 1) % clients.len();
        let mut probe = [0u8; 1];
        let other_read = tokio::time::timeout(
            Duration::from_millis(150),
            clients[other_index].recv_from(&mut probe),
        )
        .await;
        assert!(other_read.is_err(), "非目标 peer 不应收到单播数据");

        let address_target = peers[1].remote_address.clone();
        transport
            .send(
                &SendTarget::Address {
                    address: address_target.clone(),
                },
                b"address-udp",
            )
            .await
            .expect("按地址单播");
        let address_index = clients
            .iter()
            .position(|client| {
                client
                    .local_addr()
                    .map(|address| address.to_string() == address_target)
                    .unwrap_or(false)
            })
            .expect("定位地址目标");
        let (size, _) = tokio::time::timeout(
            Duration::from_secs(3),
            clients[address_index].recv_from(&mut buffer),
        )
        .await
        .expect("等待按地址单播")
        .expect("接收按地址单播");
        assert_eq!(&buffer[..size], b"address-udp");

        transport.stop().await.expect("停止 UDP 服务端");
        let rebound = std::net::UdpSocket::bind(("127.0.0.1", port));
        assert!(rebound.is_ok(), "停止后 UDP 端口应立即可重新绑定");
    }

    #[tokio::test]
    async fn udp_server_bind_conflict_maps_to_port_in_use() {
        let port = free_udp_port();
        let occupied = std::net::UdpSocket::bind(("127.0.0.1", port)).expect("占用端口");

        let factory = UdpServerFactory;
        let transport = factory.create(&params(port)).expect("创建 UDP 服务端");
        let error = transport
            .start(recording_sink())
            .await
            .expect_err("端口占用应失败");
        assert_eq!(error.code, ErrorCode::PortInUse);
        drop(occupied);
    }
}
