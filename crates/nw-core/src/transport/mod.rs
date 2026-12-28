//! 传输抽象与协议注册表。
//!
//! 传输实现通过 [`TransportFactory`] 注册，界面与 MCP 依据 [`ProtocolSpec`]
//! 渲染能力与参数。

pub mod registry;
pub mod socket;
pub mod types;

pub use registry::{ensure_builtin_registered, get, register, specs};
pub use types::{
    ConnectionState, Peer, ProtocolSpec, SendTarget, Transport, TransportFactory, TransportSink,
};
