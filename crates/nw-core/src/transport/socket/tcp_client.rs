//! TCP 客户端传输。
//!
//! 参数：`host`、`port`、可选 `localAddress`、`localPort`。
//! 启动时建立连接并持续读取；停止时关闭读写半端并等待读任务退出。

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpSocket, TcpStream};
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
pub const PROTOCOL_ID: &str = "tcp_client";

/// 协议能力描述。
pub static TCP_CLIENT_SPEC: ProtocolSpec = ProtocolSpec {
    id: PROTOCOL_ID,
    display_name: "TCP 客户端",
    supports_listen: false,
    supports_multi_peer: false,
    supports_address_target: false,
    supports_topic: false,
    param_schema: r#"{"type":"object","required":["host","port"],"properties":{"host":{"type":"string","minLength":1},"port":{"type":"integer","minimum":1,"maximum":65535},"localAddress":{"type":"string"},"localPort":{"type":"integer","minimum":1,"maximum":65535}}}"#,
};

/// TCP 客户端工厂。
pub struct TcpClientFactory;

impl TransportFactory for TcpClientFactory {
    fn spec(&self) -> &'static ProtocolSpec {
        &TCP_CLIENT_SPEC
    }

    fn create(&self, params: &Map<String, Value>) -> Result<Box<dyn Transport>, CoreError> {
        let host = required_string(params, "host")?;
        let port = required_port(params, "port")?;
        let local_address = optional_ip(params, "localAddress")?;
        let local_port = optional_port(params, "localPort")?;

        Ok(Box::new(TcpClientTransport {
            host,
            port,
            local_address,
            local_port,
            state: Arc::new(ClientState::default()),
        }))
    }
}

/// TCP 客户端传输实例。
pub struct TcpClientTransport {
    host: String,
    port: u16,
    local_address: Option<IpAddr>,
    local_port: Option<u16>,
    state: Arc<ClientState>,
}

/// TCP 客户端运行状态。
#[derive(Default)]
struct ClientState {
    sink: Mutex<Option<Arc<dyn TransportSink>>>,
    writer: Mutex<Option<OwnedWriteHalf>>,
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
        *self.peer.lock().await = None;
        *self.writer.lock().await = None;
        // 当前任务即将结束，丢弃自身句柄即可。
        let _ = self.task.lock().await.take();
        sink.on_peers(Vec::new()).await;
        match error {
            Some(error) => sink.on_state(ConnectionState::Failed, Some(error)).await,
            None => sink.on_state(ConnectionState::Closed, None).await,
        }
    }
}

#[async_trait]
impl Transport for TcpClientTransport {
    async fn start(&self, sink: Arc<dyn TransportSink>) -> Result<(), CoreError> {
        if self.state.running.swap(true, Ordering::SeqCst) {
            return Err(CoreError::invalid_argument("TCP 客户端已启动"));
        }
        self.state.closing.store(false, Ordering::SeqCst);
        *self.state.sink.lock().await = Some(Arc::clone(&sink));
        sink.on_state(ConnectionState::Connecting, None).await;

        let stream = match self.connect().await {
            Ok(stream) => stream,
            Err(error) => {
                self.state.running.store(false, Ordering::SeqCst);
                sink.on_state(ConnectionState::Failed, Some(error.clone()))
                    .await;
                return Err(error);
            }
        };

        let remote = stream
            .peer_addr()
            .map_err(|error| CoreError::connection_failed(format!("读取远端地址失败：{error}")))?;
        let peer = Peer::new(ids::next_peer_id(), remote.to_string(), now_ms());
        let (reader, writer) = stream.into_split();
        *self.state.writer.lock().await = Some(writer);
        *self.state.peer.lock().await = Some(peer.clone());

        let task = tokio::spawn(read_loop(
            reader,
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

        if let Some(mut writer) = self.state.writer.lock().await.take() {
            let _ = writer.shutdown().await;
        }
        if let Some(task) = self.state.task.lock().await.take() {
            task.abort();
            let _ = task.await;
        }
        *self.state.peer.lock().await = None;

        if let Some(sink) = &sink {
            sink.on_peers(Vec::new()).await;
            sink.on_state(ConnectionState::Closed, None).await;
        }
        Ok(())
    }

    async fn send(&self, target: &SendTarget, data: &[u8]) -> Result<(), CoreError> {
        if !self.state.running.load(Ordering::SeqCst) {
            return Err(CoreError::connection_failed("TCP 客户端未连接"));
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
                    "TCP 客户端不支持按地址或自定义目标发送",
                ));
            }
        }

        let mut guard = self.state.writer.lock().await;
        let writer = guard
            .as_mut()
            .ok_or_else(|| CoreError::connection_failed("TCP 客户端未连接"))?;
        writer
            .write_all(data)
            .await
            .map_err(|error| CoreError::send_failed(format!("TCP 发送失败：{error}")))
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

impl TcpClientTransport {
    /// 解析远端并建立连接；可选绑定本地地址。
    async fn connect(&self) -> Result<TcpStream, CoreError> {
        let addresses = resolve_remote(&self.host, self.port).await?;
        let mut last_error = None;

        for remote in addresses {
            match self.connect_one(remote).await {
                Ok(stream) => return Ok(stream),
                Err(error) => last_error = Some(error),
            }
        }

        Err(last_error.unwrap_or_else(|| {
            CoreError::connection_failed(format!("无法连接 {}:{}", self.host, self.port))
        }))
    }

    /// 对单个远端地址尝试连接。
    async fn connect_one(&self, remote: SocketAddr) -> Result<TcpStream, CoreError> {
        let builder = if remote.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|error| CoreError::connection_failed(format!("创建 TCP socket 失败：{error}")))?;
        builder.set_reuseaddr(true).map_err(|error| {
            CoreError::connection_failed(format!("设置 SO_REUSEADDR 失败：{error}"))
        })?;

        if let Some(local) = self.local_bind(remote)? {
            builder.bind(local).map_err(map_bind_error)?;
        }

        builder.connect(remote).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::AddrInUse {
                CoreError::port_in_use(format!("本地端口已被占用：{error}"))
            } else {
                CoreError::connection_failed(format!("连接 {remote} 失败：{error}"))
            }
        })
    }

    /// 计算本地绑定地址。
    fn local_bind(&self, remote: SocketAddr) -> Result<Option<SocketAddr>, CoreError> {
        if self.local_address.is_none() && self.local_port.is_none() {
            return Ok(None);
        }
        let address = self
            .local_address
            .unwrap_or_else(|| unspecified_for(remote));
        if address.is_ipv4() != remote.is_ipv4() {
            return Err(CoreError::invalid_argument(
                "localAddress 与远端地址 IP 版本不一致",
            ));
        }
        Ok(Some(SocketAddr::new(address, self.local_port.unwrap_or(0))))
    }
}

/// 持续读取连接数据。
async fn read_loop(
    mut reader: OwnedReadHalf,
    state: Arc<ClientState>,
    sink: Arc<dyn TransportSink>,
    peer: Peer,
) {
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => {
                state.on_disconnect(&sink, None).await;
                return;
            }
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
                    format!("TCP 读取失败：{error}"),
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
    use crate::transport::socket::test_support::{free_tcp_port, recording_sink};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn params(port: u16, local_port: Option<u16>) -> Map<String, Value> {
        let mut params = Map::new();
        params.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        params.insert("port".to_string(), Value::from(port));
        if let Some(local_port) = local_port {
            params.insert(
                "localAddress".to_string(),
                Value::String("127.0.0.1".to_string()),
            );
            params.insert("localPort".to_string(), Value::from(local_port));
        }
        params
    }

    #[tokio::test]
    async fn tcp_client_round_trip_and_rebind_after_stop() {
        let server = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let server_address = server.local_addr().expect("服务端地址");
        let local_port = free_tcp_port();

        let factory = TcpClientFactory;
        let transport = factory
            .create(&params(server_address.port(), Some(local_port)))
            .expect("创建 TCP 客户端");
        let sink = recording_sink();
        transport
            .start(sink.clone())
            .await
            .expect("启动 TCP 客户端");

        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(3), server.accept())
            .await
            .expect("等待客户端接入")
            .expect("接受连接");

        transport
            .send(&SendTarget::Default, b"ping")
            .await
            .expect("发送 ping");
        let mut buffer = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut buffer))
            .await
            .expect("等待服务端读取")
            .expect("读取 ping");
        assert_eq!(&buffer, b"ping");

        stream.write_all(b"pong").await.expect("服务端回写");
        let received = sink.wait_for_data(b"pong").await;
        assert_eq!(received.data, b"pong");
        assert!(received.peer_id.is_some());
        assert!(received.source.is_some());

        // 先让服务端关闭，避免客户端本地端口进入 TIME_WAIT。
        drop(stream);
        sink.wait_for_state(ConnectionState::Closed).await;

        transport.stop().await.expect("停止 TCP 客户端");
        let rebound = std::net::TcpListener::bind(("127.0.0.1", local_port));
        assert!(rebound.is_ok(), "停止后本地端口应可重新绑定");
    }

    #[tokio::test]
    async fn tcp_client_rejects_invalid_params() {
        let factory = TcpClientFactory;
        let mut missing_port = Map::new();
        missing_port.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        let error = factory.create(&missing_port).err().expect("缺少端口应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);

        let mut overflow = Map::new();
        overflow.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        overflow.insert("port".to_string(), Value::from(70_000_u64));
        let error = factory.create(&overflow).err().expect("端口越界应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);

        let mut bad_address = params(1, None);
        bad_address.insert(
            "localAddress".to_string(),
            Value::String("not-an-ip".to_string()),
        );
        let error = factory
            .create(&bad_address)
            .err()
            .expect("非法本地地址应失败");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }
}
