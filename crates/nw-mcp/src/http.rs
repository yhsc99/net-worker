//! 本机 Streamable HTTP 传输。
//!
//! 仅绑定 `127.0.0.1`，无口令。HTTP 层只负责报文收发与会话路由，
//! MCP 生命周期、工具路由与资源读取全部交给 rmcp 的 `serve_server`。
//!
//! 实现说明：DESIGN 第 14 节白名单只允许 rmcp 自带 feature，未引入
//! axum / hyper 等额外 HTTP 框架，因此这里用 tokio 实现最小的 HTTP/1.1
//! 解析，并把 JSON-RPC 消息接入 rmcp 的通道传输。

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nw_core::error::{CoreError, ErrorCode};
use rmcp::model::{ClientJsonRpcMessage, JsonRpcMessage, RequestId, ServerJsonRpcMessage};
use rmcp::service::RoleServer;
use rmcp::transport::Transport;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::JoinHandle;

use crate::server::NwMcpServer;
use crate::McpBackend;

/// MCP HTTP 只绑定的回环地址。
pub const BIND_ADDRESS: &str = "127.0.0.1";
/// MCP 端点路径。
pub const MCP_PATH: &str = "/mcp";
/// 健康检查路径。
pub const HEALTH_PATH: &str = "/health";
/// HTTP 头部大小上限。
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// 请求体大小上限。
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
/// 单个 JSON-RPC 请求等待响应的上限。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);
/// 会话 ID 计数器。
static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 本机 MCP HTTP 服务句柄。
pub struct McpHttpServer {
    shutdown: watch::Sender<bool>,
    task: JoinHandle<()>,
    sessions: Sessions,
    port_value: u16,
}

impl McpHttpServer {
    /// 停止监听并终止全部会话。
    pub fn stop(&self) {
        let _ = self.shutdown.send(true);
        self.task.abort();
        if let Ok(mut sessions) = self.sessions.try_lock() {
            for (_, session) in sessions.drain() {
                session.task.abort();
            }
        }
    }

    /// 当前监听端口。
    pub fn port(&self) -> u16 {
        self.port_value
    }
}

impl Drop for McpHttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 共享会话表。
type Sessions = Arc<Mutex<HashMap<String, Arc<Session>>>>;

/// 绑定 `127.0.0.1:<port>` 并启动服务。
///
/// 端口占用返回 `PORT_IN_USE`；其他绑定失败返回 `CONNECTION_FAILED`。
pub async fn start(backend: Arc<dyn McpBackend>, port: u16) -> Result<McpHttpServer, CoreError> {
    let listener = TcpListener::bind((BIND_ADDRESS, port))
        .await
        .map_err(|error| bind_error(port, error))?;
    let local_port = listener
        .local_addr()
        .map(|address| address.port())
        .unwrap_or(port);
    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    let (shutdown, mut shutdown_rx) = watch::channel(false);
    let accept_sessions = Arc::clone(&sessions);
    let accept_backend = Arc::clone(&backend);

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => break,
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _peer)) => {
                            let sessions = Arc::clone(&accept_sessions);
                            let backend = Arc::clone(&accept_backend);
                            tokio::spawn(async move {
                                if let Err(error) = handle_connection(stream, backend, sessions).await {
                                    tracing::debug!(%error, "MCP HTTP 连接处理结束");
                                }
                            });
                        }
                        Err(error) => {
                            tracing::warn!(%error, "MCP HTTP 接受连接失败");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }
    });

    tracing::info!(address = %format!("{BIND_ADDRESS}:{local_port}"), "MCP HTTP 已启动");
    Ok(McpHttpServer {
        shutdown,
        task,
        sessions,
        port_value: local_port,
    })
}

/// 处理一个 TCP 连接；HTTP/1.1 每个连接只处理一次请求后关闭。
async fn handle_connection(
    mut stream: TcpStream,
    backend: Arc<dyn McpBackend>,
    sessions: Sessions,
) -> io::Result<()> {
    let request = match read_request(&mut stream).await {
        Ok(request) => request,
        Err(error) => {
            write_text(&mut stream, 400, "Bad Request", &error.to_string()).await?;
            return Ok(());
        }
    };

    let path = request.path.split('?').next().unwrap_or("");
    if request.method == "GET" && path == HEALTH_PATH {
        let body = serde_json::to_vec(&serde_json::json!({ "status": "ok" }))
            .unwrap_or_else(|_| b"{\"status\":\"ok\"}".to_vec());
        return write_json(&mut stream, 200, None, body).await;
    }

    if path != MCP_PATH {
        write_text(&mut stream, 404, "Not Found", "未知 MCP 路径").await?;
        return Ok(());
    }

    match request.method.as_str() {
        "POST" => handle_post(&mut stream, backend, sessions, &request).await,
        "DELETE" => handle_delete(&mut stream, sessions, &request).await,
        "GET" => {
            let mut headers = vec![("Allow".to_string(), "POST, DELETE".to_string())];
            write_response(
                &mut stream,
                405,
                "Method Not Allowed",
                &mut headers,
                "GET stream 未启用；本服务只提供 POST 请求响应"
                    .as_bytes()
                    .to_vec(),
            )
            .await
        }
        _ => {
            let mut headers = vec![("Allow".to_string(), "POST, DELETE".to_string())];
            write_response(
                &mut stream,
                405,
                "Method Not Allowed",
                &mut headers,
                b"Method Not Allowed".to_vec(),
            )
            .await
        }
    }
}

/// 处理 POST /mcp。
async fn handle_post(
    stream: &mut TcpStream,
    backend: Arc<dyn McpBackend>,
    sessions: Sessions,
    request: &HttpRequest,
) -> io::Result<()> {
    let value: serde_json::Value = match serde_json::from_slice(&request.body) {
        Ok(value) => value,
        Err(error) => {
            let body = jsonrpc_error(None, -32700, &format!("Parse error: {error}"));
            return write_json(stream, 400, None, body).await;
        }
    };
    let message: ClientJsonRpcMessage = match serde_json::from_value(value.clone()) {
        Ok(message) => message,
        Err(error) => {
            let body = jsonrpc_error(
                value.get("id").cloned(),
                -32600,
                &format!("Invalid Request: {error}"),
            );
            return write_json(stream, 400, None, body).await;
        }
    };

    let is_initialize =
        value.get("method").and_then(|method| method.as_str()) == Some("initialize");
    let header_session = request.header("mcp-session-id").map(str::to_string);

    if is_initialize {
        return initialize_session(stream, backend, sessions, message).await;
    }

    let Some(session_id) = header_session else {
        let body = jsonrpc_error(
            request_id_value(&value),
            -32600,
            "缺少 Mcp-Session-Id；请先发送 initialize",
        );
        return write_json(stream, 400, None, body).await;
    };
    let session = {
        let table = sessions.lock().await;
        table.get(&session_id).cloned()
    };
    let Some(session) = session else {
        let body = jsonrpc_error(
            request_id_value(&value),
            -32600,
            "Mcp-Session-Id 不存在或已过期；请重新 initialize",
        );
        return write_json(stream, 404, None, body).await;
    };

    let request_id = match &message {
        JsonRpcMessage::Request(request) => Some(request.id.clone()),
        _ => None,
    };
    session
        .incoming
        .send(message)
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "MCP 会话已关闭"))?;

    let Some(request_id) = request_id else {
        return write_response(
            stream,
            202,
            "Accepted",
            &mut vec![("Mcp-Session-Id".to_string(), session_id)],
            Vec::new(),
        )
        .await;
    };

    match session.wait_response(request_id, REQUEST_TIMEOUT).await {
        Ok(response) => {
            let body = serde_json::to_vec(&response).unwrap_or_else(|_| b"{}".to_vec());
            write_json(stream, 200, Some(&session_id), body).await
        }
        Err(error) => {
            let body = jsonrpc_error(
                value.get("id").cloned(),
                -32603,
                &format!("请求处理失败：{error}"),
            );
            write_json(stream, 200, Some(&session_id), body).await
        }
    }
}

/// 创建会话并完成 initialize 握手。
async fn initialize_session(
    stream: &mut TcpStream,
    backend: Arc<dyn McpBackend>,
    sessions: Sessions,
    message: ClientJsonRpcMessage,
) -> io::Result<()> {
    let request_id = match &message {
        JsonRpcMessage::Request(request) => request.id.clone(),
        _ => {
            let body = jsonrpc_error(None, -32600, "initialize 必须是请求");
            return write_json(stream, 400, None, body).await;
        }
    };
    let session = match Session::start(Arc::clone(&backend)) {
        Ok(session) => session,
        Err(error) => {
            let body = jsonrpc_error(None, -32603, &format!("创建 MCP 会话失败：{error}"));
            return write_json(stream, 500, None, body).await;
        }
    };
    let session_id = new_session_id();

    if session.incoming.send(message).is_err() {
        let body = jsonrpc_error(None, -32603, "MCP 会话已关闭");
        return write_json(stream, 500, None, body).await;
    }
    let response = match session.wait_response(request_id, REQUEST_TIMEOUT).await {
        Ok(response) => response,
        Err(error) => {
            session.task.abort();
            let body = jsonrpc_error(None, -32603, &format!("initialize 失败：{error}"));
            return write_json(stream, 500, None, body).await;
        }
    };

    sessions
        .lock()
        .await
        .insert(session_id.clone(), Arc::new(session));
    let body = serde_json::to_vec(&response).unwrap_or_else(|_| b"{}".to_vec());
    write_json(stream, 200, Some(&session_id), body).await
}

/// 处理 DELETE /mcp：终止会话。
async fn handle_delete(
    stream: &mut TcpStream,
    sessions: Sessions,
    request: &HttpRequest,
) -> io::Result<()> {
    let Some(session_id) = request.header("mcp-session-id") else {
        return write_text(stream, 400, "Bad Request", "缺少 Mcp-Session-Id").await;
    };
    let session = sessions.lock().await.remove(session_id);
    if let Some(session) = session {
        session.task.abort();
    }
    write_response(stream, 200, "OK", &mut Vec::new(), Vec::new()).await
}

/// 生成新的会话 ID。
fn new_session_id() -> String {
    let sequence = SESSION_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    format!("nw-{millis:x}-{sequence:x}")
}

/// rmcp 通道传输。
struct ChannelTransport {
    incoming: mpsc::UnboundedReceiver<ClientJsonRpcMessage>,
    outgoing: mpsc::UnboundedSender<ServerJsonRpcMessage>,
}

impl Transport<RoleServer> for ChannelTransport {
    type Error = io::Error;

    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        let sender = self.outgoing.clone();
        async move {
            sender
                .send(item)
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "MCP 输出通道已关闭"))
        }
    }

    fn receive(
        &mut self,
    ) -> impl std::future::Future<Output = Option<ClientJsonRpcMessage>> + Send {
        self.incoming.recv()
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// 单个 MCP 会话。
struct Session {
    incoming: mpsc::UnboundedSender<ClientJsonRpcMessage>,
    exchange: Mutex<Exchange>,
    task: JoinHandle<()>,
}

/// 会话响应接收状态。
struct Exchange {
    outgoing: mpsc::UnboundedReceiver<ServerJsonRpcMessage>,
}

impl Session {
    /// 启动 rmcp 服务循环；initialize 之后继续处理同一会话的请求。
    fn start(backend: Arc<dyn McpBackend>) -> Result<Self, io::Error> {
        let (incoming_tx, incoming_rx) = mpsc::unbounded_channel();
        let (outgoing_tx, outgoing_rx) = mpsc::unbounded_channel();
        let transport = ChannelTransport {
            incoming: incoming_rx,
            outgoing: outgoing_tx,
        };
        let task = tokio::spawn(async move {
            match rmcp::serve_server(NwMcpServer::new(backend), transport).await {
                Ok(running) => {
                    if let Err(error) = running.waiting().await {
                        tracing::debug!(%error, "MCP HTTP 会话结束");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "MCP HTTP 会话初始化失败");
                }
            }
        });
        Ok(Self {
            incoming: incoming_tx,
            exchange: Mutex::new(Exchange {
                outgoing: outgoing_rx,
            }),
            task,
        })
    }

    /// 等待指定请求的响应；期间收到的通知暂存后丢弃。
    async fn wait_response(
        &self,
        request_id: RequestId,
        timeout: Duration,
    ) -> Result<ServerJsonRpcMessage, CoreError> {
        let mut exchange = self.exchange.lock().await;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let received = tokio::time::timeout_at(deadline, exchange.outgoing.recv())
                .await
                .map_err(|_| CoreError::new(ErrorCode::Internal, "等待 MCP 响应超时"))?;
            let Some(message) = received else {
                return Err(CoreError::new(ErrorCode::Internal, "MCP 会话已关闭"));
            };
            if response_matches(&message, &request_id) {
                return Ok(message);
            }
            tracing::debug!(?request_id, "忽略会话内通知或非目标响应");
        }
    }
}

/// 判断消息是否为指定请求的响应。
fn response_matches(message: &ServerJsonRpcMessage, request_id: &RequestId) -> bool {
    match message {
        JsonRpcMessage::Response(response) => &response.id == request_id,
        JsonRpcMessage::Error(error) => error.id.as_ref() == Some(request_id),
        _ => false,
    }
}

/// 从原始 JSON 中读取请求 ID。
fn request_id_value(value: &serde_json::Value) -> Option<serde_json::Value> {
    value.get("id").cloned().filter(|id| !id.is_null())
}

/// 构造 JSON-RPC 错误响应体。
fn jsonrpc_error(id: Option<serde_json::Value>, code: i64, message: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }))
    .unwrap_or_else(|_| b"{}".to_vec())
}

/// 绑定错误的稳定映射。
fn bind_error(port: u16, error: io::Error) -> CoreError {
    if error.kind() == io::ErrorKind::AddrInUse {
        CoreError::with_detail(
            ErrorCode::PortInUse,
            format!("MCP 端口 {port} 已被占用，请修改 Settings.mcpPort 或 NW_MCP_PORT"),
            serde_json::json!({ "port": port }),
        )
    } else {
        CoreError::new(
            ErrorCode::ConnectionFailed,
            format!("绑定 MCP 端口 {port} 失败：{error}"),
        )
    }
}

/// 已解析的 HTTP 请求。
struct HttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpRequest {
    /// 按名称读取头部；大小写不敏感。
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// 读取一个完整的 HTTP 请求。
async fn read_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let mut buffer = Vec::with_capacity(8 * 1024);
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "HTTP 头部过大"));
        }
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "连接提前关闭"));
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "缺少请求行"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let version = parts.next().unwrap_or_default();
    if method.is_empty() || path.is_empty() || !version.starts_with("HTTP/") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "请求行非法"));
    }

    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "头部格式非法"));
        };
        headers.push((key.trim().to_string(), value.trim().to_string()));
    }

    let mut rest = buffer.split_off(header_end + 4).to_vec();
    let chunked = headers.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
    });
    let content_length = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "请求体过大"));
    }

    let body = if chunked {
        read_chunked_body(stream, &mut rest).await?
    } else {
        while rest.len() < content_length {
            let mut chunk = vec![0u8; (content_length - rest.len()).min(16 * 1024)];
            let read = stream.read(&mut chunk).await?;
            if read == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "请求体不完整"));
            }
            rest.extend_from_slice(&chunk[..read]);
        }
        rest.truncate(content_length);
        rest
    };

    Ok(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

/// 解码 chunked 请求体。
async fn read_chunked_body(stream: &mut TcpStream, rest: &mut Vec<u8>) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = loop {
            if let Some(position) = find_crlf(rest) {
                break position;
            }
            read_more(stream, rest).await?;
        };
        let line = String::from_utf8_lossy(&rest[..line_end]).to_string();
        rest.drain(..line_end + 2);
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "chunk 长度非法"))?;
        if size == 0 {
            // 丢弃 trailer，直到空行。
            loop {
                let end = loop {
                    if let Some(position) = find_crlf(rest) {
                        break position;
                    }
                    read_more(stream, rest).await?;
                };
                let empty = end == 0;
                rest.drain(..end + 2);
                if empty {
                    return Ok(body);
                }
            }
        }
        while rest.len() < size + 2 {
            read_more(stream, rest).await?;
        }
        body.extend_from_slice(&rest[..size]);
        if &rest[size..size + 2] != b"\r\n" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "chunk 结尾非法"));
        }
        rest.drain(..size + 2);
        if body.len() > MAX_BODY_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "请求体过大"));
        }
    }
}

/// 从套接字读取更多字节。
async fn read_more(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> io::Result<()> {
    let mut chunk = [0u8; 4096];
    let read = stream.read(&mut chunk).await?;
    if read == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "连接提前关闭"));
    }
    buffer.extend_from_slice(&chunk[..read]);
    Ok(())
}

/// 查找 `\r\n\r\n` 的位置。
fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// 查找 `\r\n` 的位置。
fn find_crlf(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|window| window == b"\r\n")
}

/// 写 JSON 响应。
async fn write_json(
    stream: &mut TcpStream,
    status: u16,
    session_id: Option<&str>,
    body: Vec<u8>,
) -> io::Result<()> {
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(session_id) = session_id {
        headers.push(("Mcp-Session-Id".to_string(), session_id.to_string()));
    }
    write_response(stream, status, status_text(status), &mut headers, body).await
}

/// 写文本响应。
async fn write_text(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    text: &str,
) -> io::Result<()> {
    let mut headers = vec![(
        "Content-Type".to_string(),
        "text/plain; charset=utf-8".to_string(),
    )];
    write_response(
        stream,
        status,
        reason,
        &mut headers,
        text.as_bytes().to_vec(),
    )
    .await
}

/// 写完整 HTTP 响应并关闭连接。
async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    headers: &mut Vec<(String, String)>,
    body: Vec<u8>,
) -> io::Result<()> {
    headers.push(("Content-Length".to_string(), body.len().to_string()));
    headers.push(("Connection".to_string(), "close".to_string()));
    let mut head = format!("HTTP/1.1 {status} {reason}\r\n");
    for (key, value) in headers {
        head.push_str(key);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await?;
    Ok(())
}

/// 状态码文本。
fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::future::Future;
    use std::pin::Pin;

    /// 绑定测试用的空后端。
    struct StubBackend;

    impl McpBackend for StubBackend {
        fn call<'a>(
            &'a self,
            _operation: &'a str,
            _params: Value,
        ) -> Pin<Box<dyn Future<Output = Result<Value, CoreError>> + Send + 'a>> {
            Box::pin(async { Ok(Value::Null) })
        }

        fn endpoint(&self) -> String {
            format!("http://{BIND_ADDRESS}:0/mcp")
        }
    }

    #[test]
    fn bind_address_is_loopback_only() {
        assert_eq!(BIND_ADDRESS, "127.0.0.1");
        assert_ne!(BIND_ADDRESS, "0.0.0.0");
    }

    #[test]
    fn port_in_use_maps_to_stable_code() {
        let error = bind_error(17_890, io::Error::new(io::ErrorKind::AddrInUse, "in use"));
        assert_eq!(error.code, ErrorCode::PortInUse);
        assert!(error.message.contains("17890"));
        assert_eq!(error.detail.expect("明细")["port"], 17_890);
    }

    #[tokio::test]
    async fn start_binds_loopback_and_can_stop() {
        let backend: Arc<dyn McpBackend> = Arc::new(StubBackend);
        let server = start(backend, 0).await.expect("绑定回环端口");
        assert!(server.port() > 0);
        server.stop();
    }

    #[tokio::test]
    async fn get_health_returns_ok_json_and_keeps_mcp_get_disallowed() {
        let backend: Arc<dyn McpBackend> = Arc::new(StubBackend);
        let server = start(backend, 0).await.expect("绑定回环端口");
        let port = server.port();

        let health = request_text(port, "GET", HEALTH_PATH).await;
        assert!(health.starts_with("HTTP/1.1 200 OK"), "响应：{health}");
        assert!(health.contains("\"status\":\"ok\""), "响应：{health}");

        let mcp = request_text(port, "GET", MCP_PATH).await;
        assert!(mcp.starts_with("HTTP/1.1 405"), "响应：{mcp}");

        server.stop();
    }

    /// 发送一个原始 HTTP 请求并读取完整响应。
    async fn request_text(port: u16, method: &str, path: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut stream = TcpStream::connect((BIND_ADDRESS, port))
            .await
            .expect("连接测试服务");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {BIND_ADDRESS}\r\nConnection: close\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("写入请求");
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.expect("读取响应");
        String::from_utf8_lossy(&response).to_string()
    }

    #[tokio::test]
    async fn initialize_and_tools_list_round_trip_over_streamable_http() {
        let backend: Arc<dyn McpBackend> = Arc::new(StubBackend);
        let server = start(backend, 0).await.expect("绑定回环端口");
        let port = server.port();

        let initialize = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "nw-test", "version": "0.1.0" }
            }
        });
        let reply = crate::bridge::post_json(port, None, initialize.to_string().as_bytes())
            .await
            .expect("initialize");
        assert_eq!(reply.status, 200, "initialize 响应：{}", reply.body);
        let session_id = reply.session_id.expect("会话 ID");
        assert!(reply.body.contains("serverInfo"), "响应：{}", reply.body);

        let initialized = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        let reply =
            crate::bridge::post_json(port, Some(&session_id), initialized.to_string().as_bytes())
                .await
                .expect("initialized 通知");
        assert_eq!(reply.status, 202);

        let tools_list = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        });
        let reply =
            crate::bridge::post_json(port, Some(&session_id), tools_list.to_string().as_bytes())
                .await
                .expect("tools/list");
        assert_eq!(reply.status, 200, "tools/list 响应：{}", reply.body);
        for name in crate::TOOL_NAMES {
            assert!(
                reply.body.contains(name),
                "tools/list 缺少 {name}：{}",
                reply.body
            );
        }

        let call = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "list_packs", "arguments": {} }
        });
        let reply = crate::bridge::post_json(port, Some(&session_id), call.to_string().as_bytes())
            .await
            .expect("tools/call");
        assert_eq!(reply.status, 200, "tools/call 响应：{}", reply.body);
        assert!(
            reply.body.contains("\"isError\":false") || reply.body.contains("\"isError\": false"),
            "tools/call 响应：{}",
            reply.body
        );

        server.stop();
    }
}
