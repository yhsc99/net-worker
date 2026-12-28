//! 连接管理与收发管线。
//!
//! 提供连接配置、状态与统计视图、[`ConnectionManager`] 以及 M2 扩展点
//! [`PipelineHooks`]。`ConnectionState` 与 `Peer` 直接复用传输层定义。

pub mod config;
pub mod manager;
pub mod pipeline;
pub mod vars;
pub mod view;

pub use config::{
    legacy_periodic_task_id, ConnectionConfig, ConnectionDraft, PeriodicManual, PeriodicSend,
    PeriodicTask, RuleOverride, DEFAULT_RECONNECT_DELAY_MS, MIN_PERIODIC_INTERVAL_MS,
};
pub use vars::validate as validate_connection_vars;
pub use manager::{ConnectionManager, CONNECTIONS_FILE};
pub use pipeline::{
    InboundFrame, InboundOutcome, NoopPipelineHooks, OutboundFrame, OutboundOutcome, PipelineHooks,
    RuleReply, SendRequest,
};
pub use view::{
    ConnectionStats, ConnectionStatus, ConnectionView, DisconnectReason, PeriodicTaskState,
    PeriodicTaskView,
};

pub use crate::transport::{ConnectionState, Peer};
