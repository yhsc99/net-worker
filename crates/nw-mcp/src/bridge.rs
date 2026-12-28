//! `--mcp-stdio` 桥接。
//!
//! 桥接进程不创建窗口、不持有连接或消息状态，只把 stdin 上的 MCP JSON-RPC
//! 报文转发到运行中实例的 `http://127.0.0.1:<mcpPort>/mcp`，再把响应写回
//! stdout。检测不到运行实例时返回明确错误，由调用方以非 0 退出。

use std::time::Duration;

use nw_core::error::{CoreError, ErrorCode};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::http::BIND_ADDRESS;

/// stdio 桥接命令行开关。
pub const MCP_STDIO_FLAG: &str = "--mcp-stdio";
/// 无运行实例时的退出码。
pub const BRIDGE_EXIT_CODE: u8 = 2;
/// 单次转发超时。
const FORWARD_TIMEOUT: Duration = Duration::from_secs(600);

/// 判断命令行参数是否启用 stdio 桥接。
pub fn is_stdio_bridge_arg<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == MCP_STDIO_FLAG)
}

/// 无运行实例时的错误文案。
pub fn missing_instance_message(port: u16) -> String {
    format!(
        "未检测到运行中的 net-worker 实例（{BIND_ADDRESS}:{port}）。\
         请先启动 net-worker 主程序，或通过 NW_MCP_PORT 指定正确端口。"
    )
}

/// 无运行实例时的错误。
pub fn missing_instance_error(port: u16) -> CoreError {
    CoreError::new(ErrorCode::ConnectionFailed, missing_instance_message(port))
}

/// 运行桥接；检测不到实例时返回 `CONNECTION_FAILED`。
///
/// 桥接只保存 MCP 会话 ID（传输层需要），不保存连接、消息或协议包状态。
pub async fn run(port: u16) -> Result<(), CoreError> {
    let probe = tokio::time::timeout(
        Duration::from_secs(3),
        TcpStream::connect((BIND_ADDRESS, port)),
    )
    .await
    .map_err(|_| missing_instance_error(port))?
    .map_err(|_| missing_instance_error(port))?;
    drop(probe);

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut session_id: Option<String> = None;
    let mut stdout = tokio::io::stdout();

    loop {
        let line = lines.next_line().await.map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("读取 stdin 失败：{error}"))
        })?;
        let Some(line) = line else {
            return Ok(());
        };
        if line.trim().is_empty() {
            continue;
        }
        let reply = post_json(port, session_id.as_deref(), line.as_bytes()).await?;
        if let Some(id) = reply.session_id {
            session_id = Some(id);
        }
        if reply.body.is_empty() || reply.status == 202 {
            continue;
        }
        for payload in response_payloads(&reply.body) {
            stdout
                .write_all(payload.as_bytes())
                .await
                .map_err(|error| {
                    CoreError::new(ErrorCode::Internal, format!("写 stdout 失败：{error}"))
                })?;
            stdout.write_all(b"\n").await.map_err(|error| {
                CoreError::new(ErrorCode::Internal, format!("写 stdout 失败：{error}"))
            })?;
        }
        stdout.flush().await.map_err(|error| {
            CoreError::new(ErrorCode::Internal, format!("刷新 stdout 失败：{error}"))
        })?;
    }
}

/// 单次 HTTP 响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应中的 `Mcp-Session-Id`。
    pub session_id: Option<String>,
    /// 响应体。
    pub body: String,
}

/// 向本机 MCP 端点 POST 一行 JSON-RPC。
pub async fn post_json(
    port: u16,
    session_id: Option<&str>,
    body: &[u8],
) -> Result<HttpReply, CoreError> {
    let exchange = async {
        let mut stream = TcpStream::connect((BIND_ADDRESS, port))
            .await
            .map_err(|_| missing_instance_error(port))?;
        let mut request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {BIND_ADDRESS}:{port}\r\n\
             Content-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\n\
             Content-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(session_id) = session_id {
            request.push_str("Mcp-Session-Id: ");
            request.push_str(session_id);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(io_error)?;
        stream.write_all(body).await.map_err(io_error)?;
        stream.flush().await.map_err(io_error)?;

        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.map_err(io_error)?;
        parse_http_response(&response)
    };

    tokio::time::timeout(FORWARD_TIMEOUT, exchange)
        .await
        .map_err(|_| {
            CoreError::new(
                ErrorCode::Internal,
                format!("MCP 转发超时（{BIND_ADDRESS}:{port}）"),
            )
        })?
}

/// 解析最小 HTTP/1.1 响应。
pub fn parse_http_response(bytes: &[u8]) -> Result<HttpReply, CoreError> {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| CoreError::new(ErrorCode::Internal, "MCP HTTP 响应缺少头部结束符"))?;
    let head = String::from_utf8_lossy(&bytes[..split]);
    let body = String::from_utf8_lossy(&bytes[split + 4..]).to_string();
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| CoreError::new(ErrorCode::Internal, "MCP HTTP 响应缺少状态行"))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| CoreError::new(ErrorCode::Internal, "MCP HTTP 响应状态码非法"))?;
    let mut session_id = None;
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case("mcp-session-id") {
                session_id = Some(value.trim().to_string());
            }
        }
    }
    Ok(HttpReply {
        status,
        session_id,
        body,
    })
}

/// 从 JSON 或 SSE 响应体中提取要写回 stdout 的报文。
fn response_payloads(body: &str) -> Vec<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return vec![trimmed.to_string()];
    }
    trimmed
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .filter(|payload| !payload.is_empty())
        .map(str::to_string)
        .collect()
}

/// 把 IO 错误映射为内部错误。
fn io_error(error: std::io::Error) -> CoreError {
    CoreError::new(ErrorCode::Internal, format!("MCP 转发 IO 失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_detection_is_exact() {
        assert!(is_stdio_bridge_arg(["--mcp-stdio"]));
        assert!(is_stdio_bridge_arg(["--other", "--mcp-stdio"]));
        assert!(!is_stdio_bridge_arg(["--mcp-stdio=false"]));
        assert!(!is_stdio_bridge_arg(Vec::<String>::new()));
    }

    #[test]
    fn missing_instance_message_is_explicit_and_exit_is_non_zero() {
        let message = missing_instance_message(17_890);
        assert!(message.contains("未检测到运行中的 net-worker 实例"));
        assert!(message.contains("17890"));
        assert_ne!(BRIDGE_EXIT_CODE, 0);
        assert_eq!(
            missing_instance_error(17_890).code,
            ErrorCode::ConnectionFailed
        );
    }

    #[test]
    fn http_response_parser_reads_status_session_and_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
Mcp-Session-Id: nw-abc\r\nContent-Length: 2\r\n\r\n{}";
        let reply = parse_http_response(raw).expect("解析响应");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.session_id.as_deref(), Some("nw-abc"));
        assert_eq!(reply.body, "{}");
    }

    #[test]
    fn sse_payloads_are_extracted() {
        let body = "data: {\"jsonrpc\":\"2.0\",\"id\":1}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":2}\n";
        assert_eq!(response_payloads(body).len(), 2);
        assert_eq!(
            response_payloads("{\"a\":1}"),
            vec!["{\"a\":1}".to_string()]
        );
    }
}
