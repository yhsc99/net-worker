//! UDP 客户端传输。
//!
//! 参数：`host`、`port`、可选 `localAddress`、`localPort`。
//! 使用已连接 UDP socket，只与配置的远端通信。

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
use tokio::net::UdpSocket;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::error::{CoreError, ErrorCode};
use crate::ids;
use crate::transport::{
    ConnectionState, Peer, ProtocolSpec, SendTarget, Transport, TransportFactory, TransportSink,
};

use super::{
    map_bind_error, now_ms, optional_ip, optional_port, required_port, required_string,
    resolve_remote, unspecified_for, READ_BUFFER_BYTES,
};

/// 协议 id。
pub const PROTOCOL_ID: &str = "udp_client";

/// 协议能力描述。
pub static UDP_CLIENT_SPEC: ProtocolSpec = ProtocolSpec {
    id: PROTOCOL_ID,
    display_name: "UDP 客户端",
    supports_listen: false,
    supports_multi_peer: false,
    supports_address_target: false,
    supports_topic: false,
    param_schema: r#"{"type":"object","required":["host","port"],"properties":{"host":{"type":"string","minLength":1},"port":{"type":"integer","minimum":1,"maximum":65535},"localAddress":{"type":"string"},"localPort":{"type":"integer","minimum":1,"maximum":65535}}}"#,
};

/// UDP 客户端工厂。
pub struct UdpClientFactory;

impl TransportFactory for UdpClientFactory {
    fn spec(&self) -> &'static ProtocolSpec {
        &UDP_CLIENT_SPEC
    }

    fn create(&self, params: &Map<String, Value>) -> Result<Box<dyn Transport>, CoreError> {
        Ok(Box::new(UdpClientTransport {
            host: required_string(params, "host")?,
            port: required_port(params, "port")?,
            local_address: optional_ip(params, "localAddress")?,
            local_port: optional_port(params, "localPort")?,
            state: Arc::new(ClientState::default()),
        }))
    }
}

/// UDP 客户端传输实例。
pub struct UdpClientTransport {
    host: String,
    port: u16,
    local_address: Option<IpAddr>,
    local_port: Option<u16>,
    state: Arc<ClientState>,
}

/// UDP 客户端运行状态。
#[derive(Default)]
struct ClientState {
    sink: Mutex<Option<Arc<dyn TransportSink>>>,
    socket: Mutex<Option<Arc<UdpSocket>>>,
    peer: Mutex<Option<Peer>>,
    task: Mutex<Option<JoinHandle<()>>>,
    running: AtomicBool,
    closing: AtomicBool,
}

impl ClientState {
    /// 读取结束后的清理；不会中止当前读任务。
    async fn on_disconnect(&self, sink: &Arc<dyn TransportSink>, error: Option<CoreError>) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        self.running.store(false, Ordering::SeqCst);
        *self.socket.lock().await = None;
        *self.peer.lock().await = None;
        let _ = self.task.lock().await.take();
        sink.on_peers(Vec::new()).await;
        match error {
            Some(error) => sink.on_state(ConnectionState::Failed, Some(error)).await,
            None => sink.on_state(ConnectionState::Closed, None).await,
        }
    }
}

#[async_trait]
impl Transport for UdpClientTransport {
    async fn start(&self, sink: Arc<dyn TransportSink>) -> Result<(), CoreError> {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return Err(CoreError::invalid_argument("UDP 客户端已启动"));
        }
        self.state.closing.store(false, Ordering::SeqCst);
        *self.state.sink.lock().await = Some(Arc::clone(&sink));
        sink.on_state(ConnectionState::Connecting, None).await;

        let result = self.connect().await;
        let (socket, peer) = match result {
            Ok(value) => value,
            Err(error) => {
                self.state.running.store(false, Ordering::SeqCst);
                sink.on_state(ConnectionState::Failed, Some(error.clone()))
                    .await;
                return Err(error);
            }
        };

        *self.state.socket.lock().await = Some(Arc::clone(&socket));
        *self.state.peer.lock().await = Some(peer.clone());
        let task = tokio::spawn(read_loop(
            socket,
            Arc::clone(&self.state),
            Arc::clone(&sink),
            peer.clone(),
        ));
        *self.state.task.lock().await = Some(task);

        sink.on_peers(vec![peer]).await;
        sink.on_state(ConnectionState::Connected, None).await;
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
        *self.state.peer.lock().await = None;

        if let Some(sink) = &sink {
            sink.on_peers(Vec::new()).await;
            sink.on_state(ConnectionState::Closed, None).await;
        }
        Ok(())
    }

    async fn send(&self, target: &SendTarget, data: &[u8]) -> Result<(), CoreError> {
        if !self.state.running.load(Ordering::SeqCst) {
            return Err(CoreError::connection_failed("UDP 客户端未启动"));
        }
        match target {
            SendTarget::Default => {}
            SendTarget::Peer { peer_id } => {
                let matches = self
                    .state
                    .peer
                    .lock()
                    .await
                    .as_ref()
                    .is_some_and(|peer| peer.peer_id == *peer_id);
                if !matches {
                    return Err(CoreError::not_found(format!("peer 不存在：{peer_id}")));
                }
            }
            SendTarget::Address { .. } | SendTarget::Custom(_) => {
                return Err(CoreError::invalid_argument(
                    "UDP 客户端不支持按地址或自定义目标发送",
                ));
            }
        }

        let socket = self
            .state
            .socket
            .lock()
            .await
            .clone()
            .ok_or_else(|| CoreError::connection_failed("UDP 客户端未启动"))?;
        socket
            .send(data)
            .await
            .map(|_| ())
            .map_err(|error| CoreError::send_failed(format!("UDP 发送失败：{error}")))
    }

    fn peers(&self) -> Vec<Peer> {
        self.state
            .peer
            .try_lock()
            .ok()
            .and_then(|guard| guard.clone())
            .into_iter()
            .collect()
    }
}

impl UdpClientTransport {
    /// 解析远端、绑定本地并连接默认对端。
    async fn connect(&self) -> Result<(Arc<UdpSocket>, Peer), CoreError> {
        let addresses = resolve_remote(&self.host, self.port).await?;
        let remote = addresses[0];
        let local_ip = self
            .local_address
            .unwrap_or_else(|| unspecified_for(remote));
        if local_ip.is_ipv4() != remote.is_ipv4() {
            return Err(CoreError::invalid_argument(
                "localAddress 与远端地址 IP 版本不一致",
            ));
        }
        let local = SocketAddr::new(local_ip, self.local_port.unwrap_or(0));
        let socket = UdpSocket::bind(local).await.map_err(map_bind_error)?;
        socket
            .connect(remote)
            .await
            .map_err(|error| CoreError::connection_failed(format!("UDP 连接失败：{error}")))?;
        let peer_address = socket.peer_addr().unwrap_or(remote);
        let peer = Peer::new(ids::next_peer_id(), peer_address.to_string(), now_ms());
        Ok((Arc::new(socket), peer))
    }
}

/// 持续读取数据报。
async fn read_loop(
    socket: Arc<UdpSocket>,
    state: Arc<ClientState>,
    sink: Arc<dyn TransportSink>,
    peer: Peer,
) {
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    loop {
        match socket.recv(&mut buffer).await {
            Ok(size) => {
                sink.on_data(
                    Some(peer.peer_id.as_str()),
                    Some(peer.remote_address.as_str()),
                    &buffer[..size],
                )
                .await;
            }
            Err(error) => {
                let error = CoreError::new(
                    ErrorCode::ConnectionFailed,
                    format!("UDP 读取失败：{error}"),
                );
                state.on_disconnect(&sink, Some(error)).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::socket::test_support::{free_udp_port, recording_sink, wait_until};
    use std::time::Duration;

    fn params(port: u16, local_port: u16) -> Map<String, Value> {
        let mut params = Map::new();
        params.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        params.insert("port".to_string(), Value::from(port));
        params.insert(
            "localAddress".to_string(),
            Value::String("127.0.0.1".to_string()),
        );
        params.insert("localPort".to_string(), Value::from(local_port));
        params
    }

    #[tokio::test]
    async fn udp_client_round_trip_and_rebind_after_stop() {
        let server = UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("绑定 UDP 服务端");
        let server_address = server.local_addr().expect("服务端地址");
        let local_port = free_udp_port();

        let factory = UdpClientFactory;
        let transport = factory
            .create(&params(server_address.port(), local_port))
            .expect("创建 UDP 客户端");
        let sink = recording_sink();
        transport
            .start(sink.clone())
            .await
            .expect("启动 UDP 客户端");

        transport
            .send(&SendTarget::Default, b"ping-udp")
            .await
            .expect("发送数据报");
        let mut buffer = [0u8; 64];
        let (size, source) =
            tokio::time::timeout(Duration::from_secs(3), server.recv_from(&mut buffer))
                .await
                .expect("等待服务端接收")
                .expect("接收数据报");
        assert_eq!(&buffer[..size], b"ping-udp");
        assert_eq!(source.port(), local_port);

        server
            .send_to(b"pong-udp", source)
            .await
            .expect("服务端回写");
        let received = sink.wait_for_data(b"pong-udp").await;
        assert_eq!(received.data, b"pong-udp");
        assert!(received.peer_id.is_some());

        let peers = sink.peers();
        assert_eq!(peers.len(), 1);
        transport
            .send(
                &SendTarget::Peer {
                    peer_id: peers[0].peer_id.clone(),
                },
                b"peer-udp",
            )
            .await
            .expect("按 peer 发送");
        let (size, _) = tokio::time::timeout(Duration::from_secs(3), server.recv_from(&mut buffer))
            .await
            .expect("等待第二次接收")
            .expect("接收第二次");
        assert_eq!(&buffer[..size], b"peer-udp");

        transport.stop().await.expect("停止 UDP 客户端");
        let rebound = std::net::UdpSocket::bind(("127.0.0.1", local_port));
        assert!(rebound.is_ok(), "停止后本地 UDP 端口应可重新绑定");
    }

    #[tokio::test]
    async fn udp_client_rejects_invalid_params() {
        let factory = UdpClientFactory;
        let mut params = Map::new();
        params.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        let error = factory.create(&params).err().expect("缺少端口应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);

        params.insert("port".to_string(), Value::from(0));
        let error = factory.create(&params).err().expect("端口 0 应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[tokio::test]
    async fn udp_client_stop_state_is_closed() {
        let server = UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("绑定 UDP 服务端");
        let port = server.local_addr().expect("服务端地址").port();
        let factory = UdpClientFactory;
        let transport = factory
            .create(&params(port, free_udp_port()))
            .expect("创建 UDP 客户端");
        let sink = recording_sink();
        transport
            .start(sink.clone())
            .await
            .expect("启动 UDP 客户端");
        transport.stop().await.expect("停止 UDP 客户端");

        wait_until("出现 CLOSED 状态", || {
            sink.states()
                .iter()
                .any(|(state, _)| *state == ConnectionState::Closed)
        })
        .await;
    }
}
