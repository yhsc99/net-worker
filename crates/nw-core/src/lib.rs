//! net-worker 核心库。
//!
//! 纯逻辑实现：传输抽象、连接管理、消息缓冲、分帧、协议包、事件总线与存储。
//! 不依赖任何外壳（Tauri、MCP），可独立测试与运行。

pub mod algo;
pub mod checksum;
pub mod connection;
pub mod error;
pub mod event;
pub mod framing;
pub mod ids;
pub mod layout;
pub mod message;
pub mod pack;
pub mod rule;
pub mod settings;
pub mod storage;
pub mod transport;
pub mod vars;
