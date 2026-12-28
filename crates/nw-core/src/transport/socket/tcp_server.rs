//! TCP 服务端传输。
//!
//! 参数：`bindAddress`、`port`。维护多 peer 列表，`Default` 目标为广播，
//! 也支持按 `Peer` 或远端 `Address` 单播。

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpSocket};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::error::CoreError;
use crate::ids;
use crate::transport::{
    ConnectionState, Peer, ProtocolSpec, SendTarget, Transport, TransportFactory, TransportSink,
};

use super::{
    map_bind_error, now_ms, required_ip, required_port, LISTEN_BACKLOG, READ_BUFFER_BYTES,
};

/// 协议 id。
pub const PROTOCOL_ID: &str = "tcp_server";

/// 协议能力描述。
pub static TCP_SERVER_SPEC: ProtocolSpec = ProtocolSpec {
    id: PROTOCOL_ID,
    display_name: "TCP 服务端",
    supports_listen: true,
    supports_multi_peer: true,
    supports_address_target: true,
    supports_topic: false,
    param_schema: r#"{"type":"object","required":["bindAddress","port"],"properties":{"bindAddress":{"type":"string"},"port":{"type":"integer","minimum":1,"maximum":65535}}}"#,
};

/// TCP 服务端工厂。
pub struct TcpServerFactory;

impl TransportFactory for TcpServerFactory {
    fn spec(&self) -> &'static ProtocolSpec {
        &TCP_SERVER_SPEC
    }

    fn create(&self, params: &Map<String, Value>) -> Result<Box<dyn Transport>, CoreError> {
        Ok(Box::new(TcpServerTransport {
            bind_address: required_ip(params, "bindAddress")?,
            port: required_port(params, "port")?,
            state: Arc::new(ServerState::default()),
        }))
    }
}

/// TCP 服务端传输实例。
pub struct TcpServerTransport {
    bind_address: std::net::IpAddr,
    port: u16,
    state: Arc<ServerState>,
}

/// 已接入 peer 的写端与读任务。
struct PeerHandle {
    peer: Peer,
    writer: Arc<Mutex<OwnedWriteHalf>>,
    task: JoinHandle<()>,
}

/// TCP 服务端运行状态。
#[derive(Default)]
struct ServerState {
    sink: Mutex<Option<Arc<dyn TransportSink>>>,
    peers: Mutex<BTreeMap<String, PeerHandle>>,
    accept_task: Mutex<Option<JoinHandle<()>>>,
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

    /// 累加 peer 接收字节数。
    async fn add_rx(&self, peer_id: &str, bytes: usize) {
        if let Some(handle) = self.peers.lock().await.get_mut(peer_id) {
            handle.peer.rx_bytes = handle.peer.rx_bytes.saturating_add(bytes as u64);
        }
    }

    /// 累加 peer 发送字节数。
    async fn add_tx(&self, peer_id: &str, bytes: usize) {
        if let Some(handle) = self.peers.lock().await.get_mut(peer_id) {
            handle.peer.tx_bytes = handle.peer.tx_bytes.saturating_add(bytes as u64);
        }
    }

    /// 移除断开 peer 并通知最新列表。
    async fn remove_peer(&self, peer_id: &str, sink: &Arc<dyn TransportSink>) {
        let snapshot = {
            let mut peers = self.peers.lock().await;
            peers.remove(peer_id);
            peers
                .values()
                .map(|handle| handle.peer.clone())
                .collect::<Vec<_>>()
        };
        sink.on_peers(snapshot).await;
    }
}

#[async_trait]
impl Transport for TcpServerTransport {
    async fn start(&self, sink: Arc<dyn TransportSink>) -> Result<(), CoreError> {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return Err(CoreError::invalid_argument("TCP 服务端已启动"));
        }
        self.state.closing.store(false, Ordering::SeqCst);
        *self.state.sink.lock().await = Some(Arc::clone(&sink));

        let address = SocketAddr::new(self.bind_address, self.port);
        let listener = match bind_listener(address) {
            Ok(listener) => listener,
            Err(error) => {
                self.state.running.store(false, Ordering::SeqCst);
                sink.on_state(ConnectionState::Failed, Some(error.clone()))
                    .await;
                return Err(error);
            }
        };

        let task = tokio::spawn(accept_loop(
            listener,
            Arc::clone(&self.state),
            Arc::clone(&sink),
        ));
        *self.state.accept_task.lock().await = Some(task);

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

        // 先停止接受新连接，监听套接字随任务结束释放。
        if let Some(task) = self.state.accept_task.lock().await.take() {
            task.abort();
            let _ = task.await;
        }

        let handles: Vec<PeerHandle> = {
            let mut peers = self.state.peers.lock().await;
            std::mem::take(&mut *peers).into_values().collect()
        };
        for handle in handles {
            handle.task.abort();
            let _ = handle.task.await;
            let mut writer = handle.writer.lock().await;
            let _ = writer.shutdown().await;
        }

        if let Some(sink) = &sink {
            sink.on_peers(Vec::new()).await;
            sink.on_state(ConnectionState::Closed, None).await;
        }
        Ok(())
    }

    async fn send(&self, target: &SendTarget, data: &[u8]) -> Result<(), CoreError> {
        if !self.state.running.load(Ordering::SeqCst) {
            return Err(CoreError::connection_failed("TCP 服务端未启动"));
        }

        let targets: Vec<(String, Arc<Mutex<OwnedWriteHalf>>)> = match target {
            SendTarget::Default => self
                .state
                .peers
                .lock()
                .await
                .values()
                .map(|handle| (handle.peer.peer_id.clone(), Arc::clone(&handle.writer)))
                .collect(),
            SendTarget::Peer { peer_id } => {
                let peers = self.state.peers.lock().await;
                let handle = peers
                    .get(peer_id)
                    .ok_or_else(|| CoreError::not_found(format!("peer 不存在：{peer_id}")))?;
                vec![(peer_id.clone(), Arc::clone(&handle.writer))]
            }
            SendTarget::Address { address } => {
                let peers = self.state.peers.lock().await;
                let handle = peers
                    .values()
                    .find(|handle| handle.peer.remote_address == *address)
                    .ok_or_else(|| CoreError::not_found(format!("目标地址没有已接入的设备：{address}")))?;
                vec![(handle.peer.peer_id.clone(), Arc::clone(&handle.writer))]
            }
            SendTarget::Custom(_) => {
                return Err(CoreError::invalid_argument(
                    "TCP 服务端不支持自定义发送目标",
                ));
            }
        };

        if targets.is_empty() {
            return Err(CoreError::send_failed("当前没有已接入的设备，无法发送"));
        }

        for (peer_id, writer) in targets {
            let mut guard = writer.lock().await;
            guard.write_all(data).await.map_err(|error| {
                CoreError::send_failed(format!("TCP 发送到 {peer_id} 失败：{error}"))
            })?;
            self.state.add_tx(&peer_id, data.len()).await;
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

/// 创建并绑定 TCP 监听器。
///
/// 监听端口不允许地址复用：同一端口被其他连接占用时必须明确报端口占用，
/// 不能出现两个“监听中”但流量只进其中一个的假监听。
fn bind_listener(address: SocketAddr) -> Result<TcpListener, CoreError> {
    let socket = if address.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    }
    .map_err(|error| CoreError::connection_failed(format!("创建 TCP socket 失败：{error}")))?;
    socket.bind(address).map_err(map_bind_error)?;
    socket.listen(LISTEN_BACKLOG).map_err(map_bind_error)
}

/// 接受新连接并维护 peer 列表。
async fn accept_loop(listener: TcpListener, state: Arc<ServerState>, sink: Arc<dyn TransportSink>) {
    loop {
        let (stream, remote) = match listener.accept().await {
            Ok(value) => value,
            Err(error) => {
                if !state.closing.load(Ordering::SeqCst) {
                    state.running.store(false, Ordering::SeqCst);
                    sink.on_state(
                        ConnectionState::Failed,
                        Some(CoreError::connection_failed(format!(
                            "TCP 接受连接失败：{error}"
                        ))),
                    )
                    .await;
                }
                return;
            }
        };

        let peer = Peer::new(ids::next_peer_id(), remote.to_string(), now_ms());
        let (reader, writer) = stream.into_split();
        let writer = Arc::new(Mutex::new(writer));
        let task = tokio::spawn(peer_read_loop(
            reader,
            peer.clone(),
            Arc::clone(&state),
            Arc::clone(&sink),
        ));
        {
            let mut peers = state.peers.lock().await;
            peers.insert(
                peer.peer_id.clone(),
                PeerHandle {
                    peer: peer.clone(),
                    writer,
                    task,
                },
            );
        }
        sink.on_peers(state.peer_list().await).await;
    }
}

/// 读取单个 peer 的数据，断开后从列表移除。
async fn peer_read_loop(
    mut reader: OwnedReadHalf,
    peer: Peer,
    state: Arc<ServerState>,
    sink: Arc<dyn TransportSink>,
) {
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => break,
            Ok(size) => {
                state.add_rx(&peer.peer_id, size).await;
                sink.on_data(
                    Some(peer.peer_id.as_str()),
                    Some(peer.remote_address.as_str()),
                    &buffer[..size],
                )
                .await;
            }
            Err(error) => {
                tracing::debug!(peer = %peer.remote_address, %error, "TCP peer 读取失败");
                break;
            }
        }
    }
    state.remove_peer(&peer.peer_id, &sink).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::transport::socket::test_support::{free_tcp_port, recording_sink, wait_until};
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpStream;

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
    async fn tcp_server_multi_peer_unicast_broadcast_and_rebind() {
        let port = free_tcp_port();
        let factory = TcpServerFactory;
        let transport = factory.create(&params(port)).expect("创建 TCP 服务端");
        let sink = recording_sink();
        transport
            .start(sink.clone())
            .await
            .expect("启动 TCP 服务端");

        let first = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("连接客户端 1");
        let second = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("连接客户端 2");
        let mut clients = vec![first, second];

        let peers = sink.wait_for_peer_count(2).await;
        assert_eq!(peers.len(), 2);

        transport
            .send(&SendTarget::Default, b"broadcast")
            .await
            .expect("广播");
        for client in clients.iter_mut() {
            let mut buffer = [0u8; 9];
            tokio::time::timeout(Duration::from_secs(3), client.read_exact(&mut buffer))
                .await
                .expect("等待广播数据")
                .expect("读取广播");
            assert_eq!(&buffer, b"broadcast");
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
                b"unicast-peer",
            )
            .await
            .expect("按 peer 单播");
        let mut target_buffer = [0u8; 12];
        tokio::time::timeout(
            Duration::from_secs(3),
            clients[target_index].read_exact(&mut target_buffer),
        )
        .await
        .expect("等待单播数据")
        .expect("读取单播");
        assert_eq!(&target_buffer, b"unicast-peer");

        let other_index = (target_index + 1) % clients.len();
        let mut other_probe = [0u8; 1];
        let other_read = tokio::time::timeout(
            Duration::from_millis(150),
            clients[other_index].read(&mut other_probe),
        )
        .await;
        assert!(other_read.is_err(), "非目标 peer 不应收到单播数据");

        let address_target = peers[1].remote_address.clone();
        transport
            .send(
                &SendTarget::Address {
                    address: address_target.clone(),
                },
                b"unicast-address",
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
        let mut address_buffer = [0u8; 15];
        tokio::time::timeout(
            Duration::from_secs(3),
            clients[address_index].read_exact(&mut address_buffer),
        )
        .await
        .expect("等待按地址单播")
        .expect("读取按地址单播");
        assert_eq!(&address_buffer, b"unicast-address");

        // 客户端先断开，避免服务端端口进入 TIME_WAIT。
        drop(clients);
        wait_until("peer 列表清空", || sink.peers().is_empty()).await;

        transport.stop().await.expect("停止 TCP 服务端");
        let rebound = std::net::TcpListener::bind(("127.0.0.1", port));
        assert!(rebound.is_ok(), "停止后监听端口应立即可重新绑定");
    }

    #[tokio::test]
    async fn tcp_server_bind_conflict_maps_to_port_in_use() {
        let port = free_tcp_port();
        let occupied = std::net::TcpListener::bind(("127.0.0.1", port)).expect("占用端口");

        let factory = TcpServerFactory;
        let transport = factory.create(&params(port)).expect("创建 TCP 服务端");
        let error = transport
            .start(recording_sink())
            .await
            .expect_err("端口占用应失败");

        assert_eq!(error.code, ErrorCode::PortInUse);
        drop(occupied);
    }
}
