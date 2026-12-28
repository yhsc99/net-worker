//! 连接管理器与收发管线。
//!
//! 每个连接持有独立传输、分帧器与消息缓冲。入站路径为
//! 传输 → 分帧 → 消息 → 环形缓冲 → 事件；出站路径为
//! 编码 → 传输 → 消息 → 环形缓冲 → 事件。连接配置持久化到
//! `data/connections.json`。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;

use crate::error::{CoreError, ErrorCode};
use crate::event::{EventBus, EventKind};
use crate::framing::{create_framer, Framer, FramingConfig};
use crate::ids;
use crate::layout::{self, BuildOptions};
use crate::message::now_ms;
use crate::message::{Direction, Message, MessageBuffer, MessageOrigin, MessagePage, MessageQuery};
use crate::pack::store::PackStore;
use crate::rule::RuleEngine;
use crate::settings::Settings;
use crate::storage::JsonStore;
use crate::transport::{self, ConnectionState, Peer, SendTarget, Transport, TransportSink};
use crate::vars::{ConnectionRole, VarRuntime};

use super::config::{
    ConnectionConfig, ConnectionDraft, PeriodicSend, PeriodicTask, MIN_PERIODIC_INTERVAL_MS,
};
use super::pipeline::{
    InboundFrame, InboundOutcome, OutboundFrame, OutboundOutcome, PipelineHooks, RulePipelineHooks,
    SendRequest,
};
use super::view::{
    ConnectionStats, ConnectionStatus, ConnectionView, DisconnectReason, PeriodicTaskState,
    PeriodicTaskView,
};

/// 连接配置文件。
pub const CONNECTIONS_FILE: &str = "connections.json";

/// 连接管理器。
///
/// 可克隆共享；内部状态以 `Arc` 持有，所有公开方法均返回 [`CoreError`]。
#[derive(Clone)]
pub struct ConnectionManager {
    inner: Arc<ManagerInner>,
}

impl ConnectionManager {
    /// 使用默认的协议包拆解与规则管线创建管理器，并从存储加载已有连接配置。
    ///
    /// 协议包从数据根目录的 `packs/` 读取，入站帧按连接的协议包绑定拆解，
    /// `aiManaged=false` 时执行自动回复规则。
    pub fn new(store: JsonStore, events: EventBus, settings: &Settings) -> Result<Self, CoreError> {
        let engine = Arc::new(RuleEngine::new());
        let hooks: Arc<dyn PipelineHooks> = Arc::new(RulePipelineHooks::new(
            PackStore::new(store.root()),
            Arc::clone(&engine),
        ));
        Self::assemble(store, events, settings, hooks, Some(engine))
    }

    /// 使用指定管线钩子创建管理器，并从存储加载已有连接配置。
    ///
    /// 单条配置非法时记录警告并跳过，不影响其余连接。
    pub fn with_hooks(
        store: JsonStore,
        events: EventBus,
        settings: &Settings,
        hooks: Arc<dyn PipelineHooks>,
    ) -> Result<Self, CoreError> {
        Self::assemble(store, events, settings, hooks, None)
    }

    /// 组装管理器内部状态。
    fn assemble(
        store: JsonStore,
        events: EventBus,
        settings: &Settings,
        hooks: Arc<dyn PipelineHooks>,
        rule_engine: Option<Arc<RuleEngine>>,
    ) -> Result<Self, CoreError> {
        let loaded: Vec<ConnectionConfig> = store.load(CONNECTIONS_FILE)?.unwrap_or_default();
        let packs = PackStore::new(store.root());
        let mut entries = HashMap::new();
        for mut config in loaded {
            config.normalize_periodic();
            let id = config.id.clone();
            match ConnectionEntry::new(
                config,
                events.clone(),
                Arc::clone(&hooks),
                packs.clone(),
                settings.message_buffer_size,
                settings.max_frame_bytes,
            ) {
                Ok(entry) => {
                    if entries.insert(id.clone(), entry).is_some() {
                        tracing::warn!(connection_id = %id, "连接 ID 重复，已忽略后一条配置");
                    }
                }
                Err(error) => {
                    tracing::warn!(connection_id = %id, %error, "连接配置非法，已跳过")
                }
            }
        }

        Ok(Self {
            inner: Arc::new(ManagerInner {
                store,
                events,
                hooks,
                rule_engine,
                packs,
                message_buffer_size: settings.message_buffer_size,
                max_frame_bytes: settings.max_frame_bytes,
                entries: RwLock::new(entries),
            }),
        })
    }

    /// 创建连接（不自动启动）。
    pub async fn create(&self, draft: ConnectionDraft) -> Result<ConnectionView, CoreError> {
        let mut id = ids::next_connection_id();
        {
            let entries = self.read_entries()?;
            while entries.contains_key(&id) {
                id = ids::next_connection_id();
            }
        }

        let mut config = draft.into_config(id, now_ms());
        config.normalize_periodic();
        config.validate()?;
        validate_connection_vars_for(&config, &self.inner.packs)?;
        validate_periodic_send_for(&config, &self.inner.packs)?;
        validate_periodic_tasks_for(&config, &self.inner.packs)?;
        validate_transport(&config)?;

        let entry = ConnectionEntry::new(
            config,
            self.inner.events.clone(),
            Arc::clone(&self.inner.hooks),
            self.inner.packs.clone(),
            self.inner.message_buffer_size,
            self.inner.max_frame_bytes,
        )?;
        {
            let mut entries = self.write_entries()?;
            if entries.contains_key(&entry.id) {
                return Err(CoreError::invalid_argument(format!(
                    "连接 ID 已存在：{}",
                    entry.id
                )));
            }
            entries.insert(entry.id.clone(), Arc::clone(&entry));
        }

        if let Err(error) = self.persist().await {
            self.write_entries()?.remove(&entry.id);
            return Err(error);
        }
        entry.view()
    }

    /// 更新连接配置；运行中的连接需先停止。
    pub async fn update(
        &self,
        connection_id: &str,
        mut config: ConnectionConfig,
    ) -> Result<ConnectionView, CoreError> {
        if config.id != connection_id {
            return Err(CoreError::invalid_argument("连接 ID 与配置不一致"));
        }
        config.normalize_periodic();
        config.validate()?;
        validate_connection_vars_for(&config, &self.inner.packs)?;
        validate_periodic_send_for(&config, &self.inner.packs)?;
        validate_periodic_tasks_for(&config, &self.inner.packs)?;
        validate_transport(&config)?;

        let entry = self.entry(connection_id)?;
        if entry.is_active()? {
            return Err(CoreError::invalid_argument("连接运行中，请先停止再修改"));
        }
        entry.replace_config(config)?;
        self.persist().await?;
        entry.view()
    }

    /// 列出全部连接的定时任务与运行状态。
    pub fn list_periodic_tasks(&self) -> Result<Vec<PeriodicTaskView>, CoreError> {
        let entries = self.read_entries()?;
        let mut ordered: Vec<Arc<ConnectionEntry>> = entries.values().cloned().collect();
        ordered.sort_by(|left, right| {
            let left_key = left
                .config_snapshot()
                .map(|config| (config.created_at, config.id))
                .unwrap_or((0, String::new()));
            let right_key = right
                .config_snapshot()
                .map(|config| (config.created_at, config.id))
                .unwrap_or((0, String::new()));
            left_key.cmp(&right_key)
        });
        let mut views = Vec::new();
        for entry in ordered {
            let config = entry.config_snapshot()?;
            let states = lock(&entry.periodic_states)?.clone();
            for task in &config.periodic_tasks {
                let state = states.get(&task.id).cloned().unwrap_or_default();
                views.push(PeriodicTaskView::new(
                    &config.id,
                    &config.name,
                    task,
                    state,
                ));
            }
        }
        Ok(views)
    }

    /// 新建或更新定时任务；更新时任务 ID 必须已存在。
    ///
    /// 任务 ID 为空表示新建并由 `ids` 生成；修改运行中的连接只重启受影响任务。
    pub async fn save_periodic_task(
        &self,
        connection_id: &str,
        mut task: PeriodicTask,
    ) -> Result<PeriodicTaskView, CoreError> {
        let entry = self.entry(connection_id)?;
        let mut config = entry.config_snapshot()?;
        let existing_index = if task.id.trim().is_empty() {
            task.id = config.next_task_id();
            None
        } else {
            match config
                .periodic_tasks
                .iter()
                .position(|item| item.id == task.id)
            {
                Some(index) => Some(index),
                None => {
                    return Err(CoreError::not_found(format!(
                        "定时任务不存在：{}",
                        task.id
                    )))
                }
            }
        };
        task.validate()?;
        match existing_index {
            Some(index) => config.periodic_tasks[index] = task.clone(),
            None => config.periodic_tasks.push(task.clone()),
        }
        config.normalize_periodic();
        config.validate()?;
        validate_periodic_send_for(&config, &self.inner.packs)?;
        validate_periodic_tasks_for(&config, &self.inner.packs)?;

        let previous = entry.config_snapshot()?;
        entry.replace_config(config)?;
        if let Err(error) = self.persist().await {
            let _ = entry.replace_config(previous);
            return Err(error);
        }
        entry.refresh_periodic_task(&task.id).await;
        entry.periodic_task_view(&task.id)
    }

    /// 删除指定定时任务；运行中的任务立即停止。
    pub async fn delete_periodic_task(
        &self,
        connection_id: &str,
        task_id: &str,
    ) -> Result<(), CoreError> {
        let entry = self.entry(connection_id)?;
        let mut config = entry.config_snapshot()?;
        let index = config
            .periodic_tasks
            .iter()
            .position(|task| task.id == task_id)
            .ok_or_else(|| CoreError::not_found(format!("定时任务不存在：{task_id}")))?;
        config.periodic_tasks.remove(index);
        // 显式清空旧版镜像，避免删除唯一任务后被兼容迁移逻辑重新生成。
        config.periodic_send = None;
        config.normalize_periodic();
        let previous = entry.config_snapshot()?;
        entry.replace_config(config)?;
        if let Err(error) = self.persist().await {
            let _ = entry.replace_config(previous);
            return Err(error);
        }
        entry.stop_periodic_task(task_id).await;
        entry.clear_periodic_runtime(task_id);
        Ok(())
    }

    /// 启用或停用指定定时任务；运行中的连接无需停止。
    pub async fn set_periodic_task_enabled(
        &self,
        connection_id: &str,
        task_id: &str,
        enabled: bool,
    ) -> Result<PeriodicTaskView, CoreError> {
        let entry = self.entry(connection_id)?;
        let mut config = entry.config_snapshot()?;
        let task = config
            .periodic_tasks
            .iter_mut()
            .find(|task| task.id == task_id)
            .ok_or_else(|| CoreError::not_found(format!("定时任务不存在：{task_id}")))?;
        task.enabled = enabled;
        config.normalize_periodic();
        config.validate()?;
        validate_periodic_send_for(&config, &self.inner.packs)?;
        validate_periodic_tasks_for(&config, &self.inner.packs)?;
        let previous = entry.config_snapshot()?;
        entry.replace_config(config)?;
        if let Err(error) = self.persist().await {
            let _ = entry.replace_config(previous);
            return Err(error);
        }
        entry.refresh_periodic_task(task_id).await;
        entry.periodic_task_view(task_id)
    }

    /// 兼容旧版单条定时发送入口：映射到第一条兼容任务。
    pub async fn set_periodic_send(
        &self,
        connection_id: &str,
        periodic: Option<PeriodicSend>,
    ) -> Result<ConnectionView, CoreError> {
        let entry = self.entry(connection_id)?;
        let mut config = entry.config_snapshot()?;
        let before_ids: Vec<String> = config
            .periodic_tasks
            .iter()
            .map(|task| task.id.clone())
            .collect();
        match periodic {
            Some(legacy) => config.apply_legacy_periodic_send(legacy),
            None => config.clear_legacy_periodic_send(),
        }
        config.normalize_periodic();
        config.validate()?;
        validate_connection_vars_for(&config, &self.inner.packs)?;
        validate_periodic_send_for(&config, &self.inner.packs)?;
        validate_periodic_tasks_for(&config, &self.inner.packs)?;
        let previous = entry.config_snapshot()?;
        entry.replace_config(config.clone())?;
        if let Err(error) = self.persist().await {
            let _ = entry.replace_config(previous);
            return Err(error);
        }
        for task_id in before_ids {
            if !config.periodic_tasks.iter().any(|task| task.id == task_id) {
                entry.stop_periodic_task(&task_id).await;
                entry.clear_periodic_runtime(&task_id);
            }
        }
        if let Some(first) = config.periodic_tasks.first() {
            entry.refresh_periodic_task(&first.id).await;
        }
        entry.view()
    }

    /// 删除连接；运行中的连接会先停止。
    pub async fn delete(&self, connection_id: &str) -> Result<(), CoreError> {
        let entry = self.entry(connection_id)?;
        entry.stop().await?;
        self.write_entries()?.remove(connection_id);
        self.persist().await
    }

    /// 启动连接。
    pub async fn start(&self, connection_id: &str) -> Result<ConnectionView, CoreError> {
        let entry = self.entry(connection_id)?;
        entry.start().await?;
        entry.view()
    }

    /// 停止连接；未启动时也会把状态置为 `CLOSED`。
    pub async fn stop(&self, connection_id: &str) -> Result<ConnectionView, CoreError> {
        let entry = self.entry(connection_id)?;
        entry.stop().await?;
        entry.view()
    }

    /// 返回连接视图。
    pub fn get(&self, connection_id: &str) -> Result<ConnectionView, CoreError> {
        self.entry(connection_id)?.view()
    }

    /// 返回全部连接视图，按创建时间升序。
    pub fn list(&self) -> Result<Vec<ConnectionView>, CoreError> {
        let entries = self.read_entries()?;
        let mut views = Vec::with_capacity(entries.len());
        for entry in entries.values() {
            views.push(entry.view()?);
        }
        views.sort_by(|left, right| {
            left.config
                .created_at
                .cmp(&right.config.created_at)
                .then_with(|| left.config.id.cmp(&right.config.id))
        });
        Ok(views)
    }

    /// 返回连接当前 peer 列表。
    pub fn peers(&self, connection_id: &str) -> Result<Vec<Peer>, CoreError> {
        let entry = self.entry(connection_id)?;
        let peers = lock(&entry.peers)?.clone();
        Ok(peers)
    }

    /// 设置服务端连接指定 peer 的客户端参数；仅服务端连接可用。
    ///
    /// 参数只保存在运行期内存，不写入连接配置；成功后推送 `PEER_LIST`。
    pub fn set_peer_vars(
        &self,
        connection_id: &str,
        peer_id: &str,
        vars: BTreeMap<String, String>,
    ) -> Result<Peer, CoreError> {
        self.entry(connection_id)?.set_peer_vars(peer_id, vars)
    }

    /// 解析服务端连接模板预览目标 peer 的运行期参数。
    ///
    /// 非服务端连接返回空表；服务端连接指定 `peer_id` 时取对应 peer，未指定时
    /// 仅在唯一 peer 时自动选中，多个或没有 peer 时返回明确错误。
    pub fn template_peer_vars(
        &self,
        connection_id: &str,
        peer_id: Option<&str>,
    ) -> Result<BTreeMap<String, String>, CoreError> {
        let entry = self.entry(connection_id)?;
        let config = entry.config_snapshot()?;
        entry.template_peer_vars_for(&config, peer_id)
    }

    /// 按发送目标解析服务端连接模板适用的 peer 运行期参数。
    ///
    /// 非服务端连接返回空表；服务端连接按 peer / 地址目标取对应 peer，
    /// 默认目标按「唯一 peer 自动选中、多 peer 报错」处理。
    pub fn template_peer_vars_for_target(
        &self,
        connection_id: &str,
        target: &SendTarget,
    ) -> Result<BTreeMap<String, String>, CoreError> {
        match target {
            SendTarget::Peer { peer_id } => self.template_peer_vars(connection_id, Some(peer_id)),
            SendTarget::Address { address } => {
                let entry = self.entry(connection_id)?;
                let config = entry.config_snapshot()?;
                if ConnectionRole::from_protocol(&config.protocol) != Some(ConnectionRole::Server)
                {
                    return Ok(BTreeMap::new());
                }
                let peers = lock(&entry.peers)?;
                let peer = peers
                    .iter()
                    .find(|peer| peer.remote_address == *address)
                    .ok_or_else(|| {
                        CoreError::not_found(format!("目标地址没有已接入的设备：{address}"))
                    })?;
                Ok(peer.vars.clone())
            }
            SendTarget::Default | SendTarget::Custom(_) => {
                self.template_peer_vars(connection_id, None)
            }
        }
    }

    /// 发送消息；`origin` 仅允许 `MANUAL` 或 `AI`，HEX 非法返回 `INVALID_HEX`。
    pub async fn send_message(
        &self,
        connection_id: &str,
        request: SendRequest,
    ) -> Result<Message, CoreError> {
        if !matches!(request.origin, MessageOrigin::Manual | MessageOrigin::Ai) {
            return Err(CoreError::invalid_argument("发送来源仅允许 MANUAL 或 AI"));
        }
        let data = request.encode()?;
        if data.is_empty() {
            return Err(CoreError::invalid_argument("发送内容不能为空"));
        }
        let entry = self.entry(connection_id)?;
        entry
            .send_internal(&data, &request.target, request.origin)
            .await
    }

    /// 分页查询消息。
    pub fn messages(
        &self,
        connection_id: &str,
        query: &MessageQuery,
    ) -> Result<MessagePage, CoreError> {
        let entry = self.entry(connection_id)?;
        let buffer = lock(&entry.buffer)?;
        let page = buffer.query(query);
        Ok(page)
    }

    /// 获取单条消息；不存在返回 `NOT_FOUND`。
    pub fn message(&self, connection_id: &str, message_id: &str) -> Result<Message, CoreError> {
        let entry = self.entry(connection_id)?;
        let buffer = lock(&entry.buffer)?;
        let message = buffer
            .get(message_id)
            .cloned()
            .ok_or_else(|| CoreError::not_found(format!("消息不存在：{message_id}")))?;
        Ok(message)
    }

    /// 清空消息缓冲。
    pub fn clear_messages(&self, connection_id: &str) -> Result<(), CoreError> {
        let entry = self.entry(connection_id)?;
        lock(&entry.buffer)?.clear();
        Ok(())
    }

    /// 返回连接统计快照。
    pub fn stats(&self, connection_id: &str) -> Result<ConnectionStats, CoreError> {
        self.entry(connection_id)?.stats_snapshot()
    }

    /// 返回连接状态快照。
    pub fn status(&self, connection_id: &str) -> Result<ConnectionStatus, CoreError> {
        self.entry(connection_id)?.status_snapshot()
    }

    /// 返回共享规则引擎；使用自定义管线钩子创建时可能为 `None`。
    pub fn rule_engine(&self) -> Option<Arc<RuleEngine>> {
        self.inner.rule_engine.clone()
    }

    /// 设置连接级规则启用覆盖并持久化。
    ///
    /// 运行中的连接下一帧即生效；规则 ID 为空返回 `INVALID_ARGUMENT`。
    pub async fn set_rule_enabled(
        &self,
        connection_id: &str,
        rule_id: &str,
        enabled: bool,
    ) -> Result<(), CoreError> {
        if rule_id.trim().is_empty() {
            return Err(CoreError::invalid_argument("规则 ID 不能为空"));
        }
        let entry = self.entry(connection_id)?;
        {
            let mut config = entry
                .config
                .write()
                .map_err(|_| CoreError::new(ErrorCode::Internal, "连接配置锁已中毒"))?;
            config
                .rule_overrides
                .entry(rule_id.to_string())
                .or_default()
                .enabled = Some(enabled);
        }
        self.persist().await
    }

    /// 按 ID 查找连接。
    fn entry(&self, connection_id: &str) -> Result<Arc<ConnectionEntry>, CoreError> {
        self.read_entries()?
            .get(connection_id)
            .cloned()
            .ok_or_else(|| CoreError::not_found(format!("连接不存在：{connection_id}")))
    }

    /// 持久化全部连接配置。
    async fn persist(&self) -> Result<(), CoreError> {
        let configs = {
            let entries = self.read_entries()?;
            let mut configs = Vec::with_capacity(entries.len());
            for entry in entries.values() {
                configs.push(entry.config_snapshot()?);
            }
            configs.sort_by(|left, right| {
                left.created_at
                    .cmp(&right.created_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            configs
        };
        let store = self.inner.store.clone();
        tokio::task::spawn_blocking(move || store.save(CONNECTIONS_FILE, &configs))
            .await
            .map_err(|error| {
                CoreError::new(
                    ErrorCode::Internal,
                    format!("保存连接配置任务失败：{error}"),
                )
            })??;
        Ok(())
    }

    /// 获取连接表读锁。
    fn read_entries(
        &self,
    ) -> Result<RwLockReadGuard<'_, HashMap<String, Arc<ConnectionEntry>>>, CoreError> {
        self.inner
            .entries
            .read()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "连接表读锁已中毒"))
    }

    /// 获取连接表写锁。
    fn write_entries(
        &self,
    ) -> Result<RwLockWriteGuard<'_, HashMap<String, Arc<ConnectionEntry>>>, CoreError> {
        self.inner
            .entries
            .write()
            .map_err(|_| CoreError::new(ErrorCode::Internal, "连接表写锁已中毒"))
    }
}

/// 管理器内部共享状态。
struct ManagerInner {
    store: JsonStore,
    events: EventBus,
    hooks: Arc<dyn PipelineHooks>,
    rule_engine: Option<Arc<RuleEngine>>,
    packs: PackStore,
    message_buffer_size: usize,
    max_frame_bytes: usize,
    entries: RwLock<HashMap<String, Arc<ConnectionEntry>>>,
}

/// 单个连接的运行状态。
struct ConnectionEntry {
    id: String,
    config: RwLock<ConnectionConfig>,
    status: Mutex<ConnectionStatus>,
    stats: Mutex<StatsState>,
    peers: Mutex<Vec<Peer>>,
    /// 服务端连接各 peer 的运行期客户端参数：peer ID → 变量表。
    peer_vars: Mutex<HashMap<String, BTreeMap<String, String>>>,
    buffer: Mutex<MessageBuffer>,
    framer: Mutex<Box<dyn Framer>>,
    transport: AsyncMutex<Option<Arc<dyn Transport>>>,
    reconnect_task: AsyncMutex<Option<JoinHandle<()>>>,
    /// 定时任务运行句柄：任务 ID → 停止信号与任务句柄。
    periodic_tasks: AsyncMutex<HashMap<String, RunningPeriodicTask>>,
    /// 定时任务运行状态：任务 ID → 状态快照。
    periodic_states: Mutex<HashMap<String, PeriodicTaskState>>,
    /// 定时任务变量运行时：任务 ID → 变量运行时。
    periodic_runtimes: Mutex<HashMap<String, VarRuntime>>,
    op_lock: AsyncMutex<()>,
    inbound_lock: AsyncMutex<()>,
    user_stopped: AtomicBool,
    send_failed: AtomicBool,
    reconnect_pending: AtomicBool,
    events: EventBus,
    hooks: Arc<dyn PipelineHooks>,
    packs: PackStore,
}

/// 可累计统计。
#[derive(Default)]
struct StatsState {
    rx_bytes: u64,
    tx_bytes: u64,
    rx_messages: u64,
    tx_messages: u64,
    started_at: Option<Instant>,
}

/// 正在运行的定时任务句柄。
struct RunningPeriodicTask {
    stop: tokio::sync::watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl ConnectionEntry {
    /// 创建连接条目并初始化分帧器。
    fn new(
        config: ConnectionConfig,
        events: EventBus,
        hooks: Arc<dyn PipelineHooks>,
        packs: PackStore,
        message_buffer_size: usize,
        max_frame_bytes: usize,
    ) -> Result<Arc<Self>, CoreError> {
        config.validate()?;
        let id = config.id.clone();
        let framer = config_framer(&config, &packs)?;
        Ok(Arc::new(Self {
            id,
            config: RwLock::new(config),
            status: Mutex::new(ConnectionStatus::default()),
            stats: Mutex::new(StatsState::default()),
            peers: Mutex::new(Vec::new()),
            peer_vars: Mutex::new(HashMap::new()),
            buffer: Mutex::new(MessageBuffer::new(message_buffer_size, max_frame_bytes)),
            framer: Mutex::new(framer),
            transport: AsyncMutex::new(None),
            reconnect_task: AsyncMutex::new(None),
            periodic_tasks: AsyncMutex::new(HashMap::new()),
            periodic_states: Mutex::new(HashMap::new()),
            periodic_runtimes: Mutex::new(HashMap::new()),
            op_lock: AsyncMutex::new(()),
            inbound_lock: AsyncMutex::new(()),
            user_stopped: AtomicBool::new(false),
            send_failed: AtomicBool::new(false),
            reconnect_pending: AtomicBool::new(false),
            events,
            hooks,
            packs,
        }))
    }

    /// 协议包是否声明了客户端适用的连接变量；没有声明时模板不依赖 peer 参数。
    fn pack_requires_peer_vars(&self, config: &ConnectionConfig) -> bool {
        let Some(pack_id) = config
            .protocol_pack_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return false;
        };
        match self.packs.load(pack_id) {
            Ok(pack) => pack.variables.iter().any(|variable| {
                variable.is_connection()
                    && variable.applies_to_role(Some(ConnectionRole::Client))
            }),
            // 协议包加载失败时保持原有校验，让后续流程给出具体协议包错误。
            Err(_) => true,
        }
    }

    /// 按角色解析目标 peer 的运行期参数；非服务端连接返回空表。
    fn template_peer_vars_for(
        &self,
        config: &ConnectionConfig,
        peer_id: Option<&str>,
    ) -> Result<BTreeMap<String, String>, CoreError> {
        if ConnectionRole::from_protocol(&config.protocol) != Some(ConnectionRole::Server) {
            return Ok(BTreeMap::new());
        }
        if !self.pack_requires_peer_vars(config) {
            return Ok(BTreeMap::new());
        }
        let peers = lock(&self.peers)?;
        let selected = match peer_id.filter(|value| !value.trim().is_empty()) {
            Some(peer_id) => peers
                .iter()
                .find(|peer| peer.peer_id == peer_id)
                .ok_or_else(|| CoreError::not_found(format!("peer 不存在：{peer_id}")))?,
            None => match peers.as_slice() {
                [only] => only,
                [] => {
                    return Err(CoreError::invalid_argument(
                        "当前没有设备接入，模板发送需要先让设备接入",
                    ))
                }
                _ => {
                    return Err(CoreError::invalid_argument(format!(
                        "当前有 {} 个设备在线，请先指定发送目标",
                        peers.len()
                    )))
                }
            },
        };
        Ok(selected.vars.clone())
    }

    /// 连接配置快照。
    fn config_snapshot(&self) -> Result<ConnectionConfig, CoreError> {
        self.config
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| CoreError::new(ErrorCode::Internal, "连接配置锁已中毒"))
    }

    /// 连接状态快照。
    fn status_snapshot(&self) -> Result<ConnectionStatus, CoreError> {
        Ok(lock(&self.status)?.clone())
    }

    /// 统计快照，`uptime_ms` 按本次连接建立时间计算。
    fn stats_snapshot(&self) -> Result<ConnectionStats, CoreError> {
        let stats = lock(&self.stats)?;
        Ok(ConnectionStats {
            rx_bytes: stats.rx_bytes,
            tx_bytes: stats.tx_bytes,
            rx_messages: stats.rx_messages,
            tx_messages: stats.tx_messages,
            uptime_ms: stats
                .started_at
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0),
        })
    }

    /// 组装连接视图。
    fn view(&self) -> Result<ConnectionView, CoreError> {
        let config = self.config_snapshot()?;
        let role = ConnectionRole::from_protocol(&config.protocol);
        let (pack_name, connection_variables) = match config.protocol_pack_id.as_deref() {
            Some(pack_id) => match self.packs.load(pack_id) {
                Ok(pack) => (
                    Some(pack.name.clone()),
                    pack.connection_variables_for(role).cloned().collect(),
                ),
                Err(error) => {
                    tracing::warn!(connection_id = %self.id, pack_id, %error, "读取协议包变量失败");
                    (None, Vec::new())
                }
            },
            None => (None, Vec::new()),
        };
        Ok(
            ConnectionView::new(config, self.status_snapshot()?, self.stats_snapshot()?)
                .with_pack(pack_name, connection_variables),
        )
    }

    /// 发布当前统计快照，供前端与 MCP 实时更新。
    fn publish_stats(&self) {
        if let Ok(stats) = self.stats_snapshot() {
            let _ = self.events.publish(
                EventKind::Stats,
                Some(self.id.clone()),
                json!({ "stats": stats }),
            );
        }
    }

    /// 是否处于运行状态。
    fn is_active(&self) -> Result<bool, CoreError> {
        let state = self.status_snapshot()?.state;
        Ok(matches!(
            state,
            ConnectionState::Connecting
                | ConnectionState::Connected
                | ConnectionState::Listening
                | ConnectionState::Closing
        ))
    }

    /// 替换配置并重建分帧器；调用方保证连接已停止。
    fn replace_config(&self, config: ConnectionConfig) -> Result<(), CoreError> {
        let framer = config_framer(&config, &self.packs)?;
        {
            let mut guard = self
                .config
                .write()
                .map_err(|_| CoreError::new(ErrorCode::Internal, "连接配置锁已中毒"))?;
            *guard = config;
        }
        *lock(&self.framer)? = framer;
        Ok(())
    }

    /// 启动连接；替换可能残留的旧传输。
    async fn start(self: &Arc<Self>) -> Result<(), CoreError> {
        self.cancel_reconnect().await;
        self.begin_start().await
    }

    /// 实际启动流程；自动重连直接调用，避免取消自身任务。
    async fn begin_start(self: &Arc<Self>) -> Result<(), CoreError> {
        let _operation = self.op_lock.lock().await;
        if self.is_active()? {
            return Err(CoreError::invalid_argument("连接已启动"));
        }

        self.user_stopped.store(true, Ordering::SeqCst);
        if let Some(transport) = self.transport.lock().await.take() {
            let _ = transport.stop().await;
        }
        self.user_stopped.store(false, Ordering::SeqCst);
        self.send_failed.store(false, Ordering::SeqCst);

        let config = self.config_snapshot()?;
        let factory = transport::get(&config.protocol).ok_or_else(|| {
            CoreError::invalid_argument(format!("未注册的协议：{}", config.protocol))
        })?;
        let transport: Arc<dyn Transport> = Arc::from(factory.create(&config.params)?);
        let sink: Arc<dyn TransportSink> = Arc::new(ConnectionSink {
            entry: Arc::downgrade(self),
        });

        *self.transport.lock().await = Some(Arc::clone(&transport));
        if let Err(error) = transport.start(sink).await {
            *self.transport.lock().await = None;
            return Err(error);
        }
        Ok(())
    }

    /// 停止连接并取消自动重连。
    async fn stop(self: &Arc<Self>) -> Result<(), CoreError> {
        let _operation = self.op_lock.lock().await;
        self.user_stopped.store(true, Ordering::SeqCst);
        self.cancel_reconnect().await;
        self.stop_all_periodic().await;

        let transport = self.transport.lock().await.take();
        let result = match transport {
            Some(transport) => transport.stop().await,
            None => Ok(()),
        };
        if self.status_snapshot()?.state != ConnectionState::Closed {
            self.apply_state(ConnectionState::Closed, None);
        }
        result
    }

    /// 取消待执行的重连任务。
    async fn cancel_reconnect(&self) {
        self.reconnect_pending.store(false, Ordering::SeqCst);
        if let Some(task) = self.reconnect_task.lock().await.take() {
            task.abort();
        }
    }

    /// 读取指定任务的运行状态快照。
    fn periodic_state_snapshot(&self, task_id: &str) -> PeriodicTaskState {
        match lock(&self.periodic_states) {
            Ok(states) => states.get(task_id).cloned().unwrap_or_default(),
            Err(_) => PeriodicTaskState::default(),
        }
    }

    /// 组装指定任务的全局视图。
    fn periodic_task_view(&self, task_id: &str) -> Result<PeriodicTaskView, CoreError> {
        let config = self.config_snapshot()?;
        let task = config
            .periodic_tasks
            .iter()
            .find(|task| task.id == task_id)
            .ok_or_else(|| CoreError::not_found(format!("定时任务不存在：{task_id}")))?;
        Ok(PeriodicTaskView::new(
            &config.id,
            &config.name,
            task,
            self.periodic_state_snapshot(task_id),
        ))
    }

    /// 清理任务的运行状态与变量运行时。
    fn clear_periodic_runtime(&self, task_id: &str) {
        if let Ok(mut states) = lock(&self.periodic_states) {
            states.remove(task_id);
        }
        if let Ok(mut runtimes) = lock(&self.periodic_runtimes) {
            runtimes.remove(task_id);
        }
    }

    /// 停止单个定时任务并标记为未运行。
    async fn stop_periodic_task(&self, task_id: &str) {
        let running = self.periodic_tasks.lock().await.remove(task_id);
        if let Some(running) = running {
            let _ = running.stop.send(true);
            let _ = running.task.await;
        }
        if let Ok(mut states) = lock(&self.periodic_states) {
            if let Some(state) = states.get_mut(task_id) {
                state.running = false;
                state.waiting_for_peer = false;
            }
        }
    }

    /// 停止全部定时任务并标记为未运行。
    async fn stop_all_periodic(&self) {
        let running = {
            let mut guard = self.periodic_tasks.lock().await;
            std::mem::take(&mut *guard)
        };
        for (_, task) in running {
            let _ = task.stop.send(true);
            let _ = task.task.await;
        }
        if let Ok(mut states) = lock(&self.periodic_states) {
            for state in states.values_mut() {
                state.running = false;
                state.waiting_for_peer = false;
            }
        }
    }

    /// 连接进入运行状态时启动全部启用任务。
    async fn start_all_periodic_tasks(self: &Arc<Self>) {
        self.stop_all_periodic().await;
        let config = match self.config_snapshot() {
            Ok(config) => config,
            Err(_) => return,
        };
        for task in config.periodic_tasks.iter().filter(|task| task.enabled) {
            self.start_periodic_task(task).await;
        }
    }

    /// 启动单个定时任务；未启用或连接未运行时不启动。
    async fn start_periodic_task(self: &Arc<Self>, task: &PeriodicTask) {
        if !task.enabled || !self.is_active().unwrap_or(false) {
            return;
        }
        self.stop_periodic_task(&task.id).await;
        let interval = task.interval_ms.max(MIN_PERIODIC_INTERVAL_MS);
        let task_id = task.id.clone();
        let no_peers = self
            .peers
            .lock()
            .map(|peers| peers.is_empty())
            .unwrap_or(false);
        if let Ok(mut states) = lock(&self.periodic_states) {
            let state = states.entry(task_id.clone()).or_default();
            state.running = true;
            state.waiting_for_peer = no_peers;
            state.last_error = None;
        }
        let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
        let weak = Arc::downgrade(self);
        let loop_task_id = task_id.clone();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(interval)) => {}
                    _ = stop_rx.changed() => return,
                }
                let Some(entry) = weak.upgrade() else {
                    return;
                };
                if !entry.periodic_task_is_active(&loop_task_id) {
                    return;
                }
                match entry.send_periodic_task(&loop_task_id).await {
                    Ok(sent) => {
                        if let Ok(mut states) = lock(&entry.periodic_states) {
                            if let Some(state) = states.get_mut(&loop_task_id) {
                                state.running = true;
                                state.last_error = None;
                                if sent {
                                    state.waiting_for_peer = false;
                                    state.last_sent_at = Some(now_ms());
                                } else {
                                    state.waiting_for_peer = true;
                                }
                            }
                        }
                    }
                    Err(error) => {
                        if entry.periodic_task_is_active(&loop_task_id) {
                            let _ = entry.events.publish(
                                EventKind::Error,
                                Some(entry.id.clone()),
                                json!({ "error": error }),
                            );
                        }
                        if let Ok(mut states) = lock(&entry.periodic_states) {
                            if let Some(state) = states.get_mut(&loop_task_id) {
                                state.running = false;
                                state.waiting_for_peer = false;
                                state.last_error = Some(error);
                            }
                        }
                        return;
                    }
                }
            }
        });
        self.periodic_tasks.lock().await.insert(
            task_id,
            RunningPeriodicTask {
                stop: stop_tx,
                task: handle,
            },
        );
    }

    /// 配置变化后刷新单个任务：只重启受影响任务，不影响其他任务。
    async fn refresh_periodic_task(self: &Arc<Self>, task_id: &str) {
        self.stop_periodic_task(task_id).await;
        if !self.is_active().unwrap_or(false) {
            return;
        }
        let task = self
            .config_snapshot()
            .ok()
            .and_then(|config| config.periodic_tasks.into_iter().find(|task| task.id == task_id));
        if let Some(task) = task.filter(|task| task.enabled) {
            self.start_periodic_task(&task).await;
        }
    }

    /// 定时任务是否仍然有效：连接运行中且任务仍存在并启用。
    fn periodic_task_is_active(&self, task_id: &str) -> bool {
        if !self.is_active().unwrap_or(false) {
            return false;
        }
        self.config_snapshot()
            .map(|config| {
                config
                    .periodic_tasks
                    .iter()
                    .any(|task| task.id == task_id && task.enabled)
            })
            .unwrap_or(false)
    }

    /// 按任务配置的模板或手工内容发送一帧定时报文；返回是否实际发送。
    async fn send_periodic_task(self: &Arc<Self>, task_id: &str) -> Result<bool, CoreError> {
        let config = self.config_snapshot()?;
        let task = config
            .periodic_tasks
            .iter()
            .find(|task| task.id == task_id)
            .filter(|task| task.enabled)
            .cloned()
            .ok_or_else(|| CoreError::invalid_argument("定时任务已停用或不存在"))?;
        if self.peers.lock().map(|peers| peers.is_empty()).unwrap_or(true) {
            // 服务端尚未接入设备时静默等待，避免每个间隔都报错。
            return Ok(false);
        }
        let target = match task.target.as_deref().filter(|value| !value.trim().is_empty()) {
            Some(peer_id) => SendTarget::Peer {
                peer_id: peer_id.to_string(),
            },
            None => SendTarget::Default,
        };

        let data = if let Some(manual) = task.manual.clone() {
            let request = SendRequest {
                mode: manual.mode,
                content: manual.content,
                target: target.clone(),
                origin: MessageOrigin::System,
            };
            let data = request.encode()?;
            if data.is_empty() {
                return Err(CoreError::invalid_argument("定时发送内容不能为空"));
            }
            data
        } else {
            let pack_id = config
                .protocol_pack_id
                .clone()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::PackNotFound,
                        format!("连接「{}」还没有绑定协议包，无法定时发送", config.name),
                    )
                })?;
            let mut effective_vars = config.vars.clone();
            effective_vars.extend(
                self.template_peer_vars_for(&config, task.target.as_deref())?,
            );
            let runtime = {
                let guard = lock(&self.periodic_runtimes)?;
                guard.get(task_id).cloned().unwrap_or_default()
            };
            let store = self.packs.clone();
            let template_id = task.template_id.clone();
            let values = task.values.clone();
            let variable_values = task.vars.clone();
            let connection_name = config.name.clone();
            let (data_hex, runtime) = tokio::task::spawn_blocking(
                move || -> Result<(String, VarRuntime), CoreError> {
                    let pack = store.load(&pack_id)?;
                    if pack.find_template(&template_id).is_none() {
                        return Err(CoreError::not_found(format!(
                            "定时发送选用的模板不存在：{template_id}"
                        )));
                    }
                    let options = BuildOptions {
                        layout_id: None,
                        template_id: Some(&template_id),
                        values: values.as_ref(),
                        variable_values: variable_values.as_ref(),
                        conn_vars: Some(&effective_vars),
                        connection_name: Some(&connection_name),
                        zero_fill_missing: false,
                    };
                    let mut runtime = runtime;
                    let built = layout::build_frame(&pack, &options, None, &mut runtime)?;
                    Ok((built.data_hex, runtime))
                },
            )
            .await
            .map_err(|error| {
                CoreError::new(ErrorCode::Internal, format!("定时发送组装任务失败：{error}"))
            })??;

            if let Ok(mut runtimes) = lock(&self.periodic_runtimes) {
                runtimes.insert(task_id.to_string(), runtime);
            }
            let data = crate::framing::decode_hex(&data_hex)
                .map_err(|reason| CoreError::new(ErrorCode::BuildFailed, reason))?;
            if data.is_empty() {
                return Err(CoreError::invalid_argument(
                    "定时发送模板组装出的报文为空",
                ));
            }
            data
        };
        self.send_internal(&data, &target, MessageOrigin::System)
            .await?;
        Ok(true)
    }

    /// 按 `autoReconnect` 与 `reconnectDelayMs` 安排一次重连。
    async fn schedule_reconnect(self: &Arc<Self>) {
        if self.reconnect_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let delay = match self.config_snapshot() {
            Ok(config) => config.reconnect_delay_ms,
            Err(_) => {
                self.reconnect_pending.store(false, Ordering::SeqCst);
                return;
            }
        };
        let weak = Arc::downgrade(self);
        let task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay.max(1))).await;
            if let Some(entry) = weak.upgrade() {
                entry.reconnect_pending.store(false, Ordering::SeqCst);
                if entry.user_stopped.load(Ordering::SeqCst) {
                    return;
                }
                if let Err(error) = entry.begin_start().await {
                    tracing::warn!(connection_id = %entry.id, %error, "自动重连失败");
                }
            }
        });
        *self.reconnect_task.lock().await = Some(task);
    }

    /// 更新状态并发布 `CONNECTION_STATE` 事件；错误同时发布 `ERROR` 事件。
    fn apply_state(&self, state: ConnectionState, error: Option<CoreError>) {
        let status = match lock(&self.status) {
            Ok(mut status) => {
                let previous = status.state;
                let was_active = matches!(
                    previous,
                    ConnectionState::Connecting
                        | ConnectionState::Connected
                        | ConnectionState::Listening
                        | ConnectionState::Closing
                );
                let was_connected = status.connected_at.is_some()
                    || matches!(
                        previous,
                        ConnectionState::Connected
                            | ConnectionState::Listening
                            | ConnectionState::Closing
                    );
                let user_stopped = self.user_stopped.load(Ordering::SeqCst);
                let send_failed = self.send_failed.load(Ordering::SeqCst);
                match state {
                    ConnectionState::Connected | ConnectionState::Listening => {
                        status.last_error = None;
                        status.connected_at = Some(now_ms());
                        self.send_failed.store(false, Ordering::SeqCst);
                    }
                    ConnectionState::Failed => {
                        status.connected_at = None;
                        if was_active && user_stopped {
                            // 主动停止过程中传输报错，按本端关闭记录。
                            status.disconnect_reason = Some(DisconnectReason::LocalClose);
                            status.last_disconnected_at = Some(now_ms());
                            status.last_error = None;
                        } else if was_active && send_failed {
                            // 发送失败导致的断开，保留发送错误而不是被后续读错误覆盖。
                            status.disconnect_reason = Some(DisconnectReason::SendFailed);
                            status.last_disconnected_at = Some(now_ms());
                            if let Some(err) = error.clone() {
                                status.last_error = Some(err);
                            }
                        } else if was_active && was_connected {
                            status.disconnect_reason = Some(DisconnectReason::RemoteClose);
                            status.last_disconnected_at = Some(now_ms());
                            status.last_error = Some(
                                error
                                    .clone()
                                    .unwrap_or_else(|| CoreError::connection_failed("连接已被对端关闭")),
                            );
                        } else {
                            // 连接尚未建立成功：保留失败原因与时间，方便稍后回看。
                            status.last_error = error.clone();
                            if error.is_some() {
                                status.disconnect_reason =
                                    Some(DisconnectReason::ConnectFailed);
                                status.last_disconnected_at = Some(now_ms());
                            }
                        }
                    }
                    ConnectionState::Closed => {
                        status.connected_at = None;
                        if was_active {
                            if user_stopped {
                                status.disconnect_reason = Some(DisconnectReason::LocalClose);
                                status.last_error = None;
                            } else if send_failed {
                                status.disconnect_reason = Some(DisconnectReason::SendFailed);
                                if status.last_error.is_none() {
                                    status.last_error = Some(CoreError::connection_failed(
                                        "发送失败，连接已断开",
                                    ));
                                }
                            } else {
                                status.disconnect_reason = Some(DisconnectReason::RemoteClose);
                                status.last_error = Some(CoreError::connection_failed(
                                    "连接已被对端关闭",
                                ));
                            }
                            status.last_disconnected_at = Some(now_ms());
                        }
                    }
                    ConnectionState::Idle => {
                        status.connected_at = None;
                    }
                    ConnectionState::Connecting => {
                        self.send_failed.store(false, Ordering::SeqCst);
                    }
                    ConnectionState::Closing => {}
                }
                status.state = state;
                status.clone()
            }
            Err(_) => return,
        };

        if let Ok(mut stats) = lock(&self.stats) {
            match state {
                ConnectionState::Connected | ConnectionState::Listening => {
                    if stats.started_at.is_none() {
                        stats.started_at = Some(Instant::now());
                    }
                }
                ConnectionState::Idle | ConnectionState::Failed | ConnectionState::Closed => {
                    stats.started_at = None;
                }
                ConnectionState::Connecting | ConnectionState::Closing => {}
            }
        }

        let _ = self.events.publish(
            EventKind::ConnectionState,
            Some(self.id.clone()),
            json!({ "status": status }),
        );
        if let Some(error) = error {
            let _ = self.events.publish(
                EventKind::Error,
                Some(self.id.clone()),
                json!({ "error": error }),
            );
        }
    }

    /// 更新 peer 列表并发布 `PEER_LIST` 事件；保留仍在线的 peer 运行期参数。
    fn update_peers(&self, mut peers: Vec<Peer>) {
        if let Ok(mut runtime) = lock(&self.peer_vars) {
            runtime.retain(|peer_id, _| peers.iter().any(|peer| peer.peer_id == *peer_id));
            for peer in &mut peers {
                if let Some(vars) = runtime.get(&peer.peer_id) {
                    peer.vars = vars.clone();
                }
            }
        }
        let remote = peers.first().map(|peer| peer.remote_address.clone());
        if let Ok(mut guard) = lock(&self.peers) {
            *guard = peers.clone();
        }
        if let Ok(mut status) = lock(&self.status) {
            status.remote_address = remote;
        }
        let _ = self.events.publish(
            EventKind::PeerList,
            Some(self.id.clone()),
            json!({ "peers": peers }),
        );
    }

    /// 读取指定 peer 的运行期参数快照。
    fn peer_vars_snapshot(&self, peer_id: Option<&str>) -> BTreeMap<String, String> {
        let Some(peer_id) = peer_id else {
            return BTreeMap::new();
        };
        match lock(&self.peer_vars) {
            Ok(guard) => guard.get(peer_id).cloned().unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        }
    }

    /// 写入提取得到的 peer 参数并更新 peer 列表与事件。
    fn apply_peer_vars(&self, peer_id: &str, vars: BTreeMap<String, String>) {
        let changed = match lock(&self.peer_vars) {
            Ok(mut runtime) => {
                let changed = runtime.get(peer_id) != Some(&vars);
                if changed {
                    runtime.insert(peer_id.to_string(), vars.clone());
                }
                changed
            }
            Err(_) => return,
        };
        if !changed {
            return;
        }
        let list = match lock(&self.peers) {
            Ok(mut peers) => match peers.iter_mut().find(|peer| peer.peer_id == peer_id) {
                Some(peer) => {
                    peer.vars = vars;
                    Some(peers.clone())
                }
                None => None,
            },
            Err(_) => None,
        };
        if let Some(peers) = list {
            let _ = self.events.publish(
                EventKind::PeerList,
                Some(self.id.clone()),
                json!({ "peers": peers }),
            );
        }
    }

    /// 设置指定 peer 的客户端参数；仅服务端连接可用。
    fn set_peer_vars(
        &self,
        peer_id: &str,
        vars: BTreeMap<String, String>,
    ) -> Result<Peer, CoreError> {
        let config = self.config_snapshot()?;
        let role = ConnectionRole::from_protocol(&config.protocol);
        if role != Some(ConnectionRole::Server) {
            return Err(CoreError::invalid_argument(
                "只有服务端连接可以设置 peer 参数",
            ));
        }
        let pack = match config.protocol_pack_id.as_deref() {
            Some(pack_id) => Some(self.packs.load(pack_id)?),
            None => None,
        };
        super::vars::validate_peer_vars(&vars, pack.as_ref())?;

        let (updated, peers) = {
            let mut guard = lock(&self.peers)?;
            let peer = guard
                .iter_mut()
                .find(|peer| peer.peer_id == peer_id)
                .ok_or_else(|| CoreError::not_found(format!("peer 不存在：{peer_id}")))?;
            peer.vars = vars.clone();
            (peer.clone(), guard.clone())
        };
        *lock(&self.peer_vars)?
            .entry(peer_id.to_string())
            .or_default() = vars;
        let _ = self.events.publish(
            EventKind::PeerList,
            Some(self.id.clone()),
            json!({ "peers": peers }),
        );
        Ok(updated)
    }

    /// 入站数据处理：分帧 → 钩子 → 消息 → 缓冲 → 事件。
    ///
    /// 同一连接的入站处理串行执行，保证规则回复顺序与报文顺序一致。
    async fn handle_data(
        self: &Arc<Self>,
        peer_id: Option<&str>,
        source: Option<&str>,
        data: &[u8],
    ) {
        let _inbound = self.inbound_lock.lock().await;
        let frames = {
            let mut framer = match lock(&self.framer) {
                Ok(guard) => guard,
                Err(_) => return,
            };
            match framer.feed(data) {
                Ok(frames) => frames,
                Err(error) => {
                    let _ = self.events.publish(
                        EventKind::Error,
                        Some(self.id.clone()),
                        json!({ "error": error }),
                    );
                    return;
                }
            }
        };

        if let Ok(mut stats) = lock(&self.stats) {
            stats.rx_bytes = stats.rx_bytes.saturating_add(data.len() as u64);
        }
        self.bump_peer_bytes(peer_id, data.len() as u64, 0);

        let config = match self.config_snapshot() {
            Ok(config) => config,
            Err(error) => {
                let _ = self.events.publish(
                    EventKind::Error,
                    Some(self.id.clone()),
                    json!({ "error": error }),
                );
                return;
            }
        };

        let role = ConnectionRole::from_protocol(&config.protocol);
        for frame in frames {
            let peer_vars = if role == Some(ConnectionRole::Server) {
                self.peer_vars_snapshot(peer_id)
            } else {
                BTreeMap::new()
            };
            let outcome = self
                .hooks
                .on_inbound(InboundFrame {
                    connection_id: &self.id,
                    peer_id,
                    source,
                    data: &frame,
                    protocol_pack_id: config.protocol_pack_id.as_deref(),
                    ai_managed: config.ai_managed,
                    rule_overrides: &config.rule_overrides,
                    conn_vars: &config.vars,
                    connection_name: &config.name,
                    connection_role: role,
                    peer_vars: &peer_vars,
                })
                .await
                .unwrap_or_else(|error| {
                    let _ = self.events.publish(
                        EventKind::Error,
                        Some(self.id.clone()),
                        json!({ "error": error }),
                    );
                    InboundOutcome::default()
                });

            let InboundOutcome {
                command_code,
                command_name,
                layout_id,
                parse,
                replies,
                failures,
                updated_peer_vars,
            } = outcome;

            if let (Some(peer_id), Some(vars)) = (peer_id, updated_peer_vars) {
                self.apply_peer_vars(peer_id, vars);
            }

            if let Ok(mut stats) = lock(&self.stats) {
                stats.rx_messages = stats.rx_messages.saturating_add(1);
            }

            let mut message = Message::from_bytes(
                self.id.clone(),
                peer_id.map(ToString::to_string),
                Direction::Rx,
                MessageOrigin::System,
                &frame,
                source.map(ToString::to_string),
                None,
            );
            message.command_code = command_code;
            message.command_name = command_name;
            message.layout_id = layout_id;
            message.parse = parse;
            let inbound = self.record_message(message);

            for failure in failures {
                let _ = self.events.publish(
                    EventKind::Error,
                    Some(self.id.clone()),
                    json!({
                        "ruleId": failure.rule_id,
                        "ruleName": failure.rule_name,
                        "error": failure.error,
                    }),
                );
            }

            for reply in replies {
                if reply.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(reply.delay_ms)).await;
                }
                match self
                    .send_internal(&reply.data, &reply.target, MessageOrigin::Rule)
                    .await
                {
                    Ok(reply_message) => {
                        let _ = self.events.publish(
                            EventKind::RuleHit,
                            Some(self.id.clone()),
                            json!({
                                "ruleId": reply.rule_id,
                                "ruleName": reply.rule_name,
                                "messageId": inbound.message_id,
                                "replyMessageId": reply_message.message_id,
                            }),
                        );
                    }
                    Err(error) => {
                        let _ = self.events.publish(
                            EventKind::Error,
                            Some(self.id.clone()),
                            json!({ "error": error }),
                        );
                    }
                }
            }
        }
        self.publish_stats();
    }

    /// 出站发送：传输 → 消息 → 缓冲 → 事件。
    async fn send_internal(
        &self,
        data: &[u8],
        target: &SendTarget,
        origin: MessageOrigin,
    ) -> Result<Message, CoreError> {
        let (peer_id, destination) = self.resolve_target(target);
        let transport = self
            .transport
            .lock()
            .await
            .clone()
            .ok_or_else(|| CoreError::connection_failed("连接未启动，无法发送"))?;
        let config = self.config_snapshot()?;
        let empty_server_broadcast = ConnectionRole::from_protocol(&config.protocol)
            == Some(ConnectionRole::Server)
            && matches!(target, SendTarget::Default)
            && self
                .peers
                .lock()
                .map(|peers| peers.is_empty())
                .unwrap_or(false);
        if empty_server_broadcast {
            return Err(CoreError::send_failed("当前没有已接入的设备，无法发送"));
        }
        if let Err(error) = transport.send(target, data).await {
            // 目标设备/地址不存在属于本次发送参数问题，不得把整个连接标记为失败。
            if matches!(
                error.code,
                ErrorCode::NotFound | ErrorCode::InvalidArgument
            ) {
                return Err(error);
            }
            self.send_failed.store(true, Ordering::SeqCst);
            self.apply_state(ConnectionState::Failed, Some(error.clone()));
            return Err(error);
        }

        // 出站拆解只用于展示，失败不得影响已完成的发送。
        let outbound = match self.config_snapshot() {
            Ok(config) => self
                .hooks
                .on_outbound(OutboundFrame {
                    connection_id: &self.id,
                    peer_id: peer_id.as_deref(),
                    data,
                    protocol_pack_id: config.protocol_pack_id.as_deref(),
                })
                .await
                .unwrap_or_else(|error| {
                    let _ = self.events.publish(
                        EventKind::Error,
                        Some(self.id.clone()),
                        json!({ "error": error }),
                    );
                    OutboundOutcome::default()
                }),
            Err(error) => {
                let _ = self.events.publish(
                    EventKind::Error,
                    Some(self.id.clone()),
                    json!({ "error": error }),
                );
                OutboundOutcome::default()
            }
        };

        let mut message = Message::from_bytes(
            self.id.clone(),
            peer_id.clone(),
            Direction::Tx,
            origin,
            data,
            None,
            destination,
        );
        message.command_code = outbound.command_code;
        message.command_name = outbound.command_name;
        message.layout_id = outbound.layout_id;
        message.parse = outbound.parse;
        let stored = self.record_message(message);
        if let Ok(mut stats) = lock(&self.stats) {
            stats.tx_bytes = stats.tx_bytes.saturating_add(data.len() as u64);
            stats.tx_messages = stats.tx_messages.saturating_add(1);
        }
        self.bump_peer_bytes(peer_id.as_deref(), 0, data.len() as u64);
        self.publish_stats();
        Ok(stored)
    }

    /// 解析发送目标对应的 peer 与目标地址。
    fn resolve_target(&self, target: &SendTarget) -> (Option<String>, Option<String>) {
        let peers = self
            .peers
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        match target {
            SendTarget::Default => match peers.as_slice() {
                // 单个 peer 时默认目标即该设备；多个 peer 时默认目标是广播，
                // 不虚构为其中某一个设备。
                [only] => (
                    Some(only.peer_id.clone()),
                    Some(only.remote_address.clone()),
                ),
                _ => (None, None),
            },
            SendTarget::Peer { peer_id } => {
                let remote = peers
                    .iter()
                    .find(|peer| peer.peer_id == *peer_id)
                    .map(|peer| peer.remote_address.clone());
                (Some(peer_id.clone()), remote)
            }
            SendTarget::Address { address } => (None, Some(address.clone())),
            SendTarget::Custom(_) => (None, None),
        }
    }

    /// 将消息写入环形缓冲并发布 `MESSAGE` 事件，返回实际存储的副本。
    fn record_message(&self, message: Message) -> Message {
        let fallback = message.clone();
        let stored = match lock(&self.buffer) {
            Ok(mut buffer) => {
                let message_id = message.message_id.clone();
                buffer.push(message);
                buffer.get(&message_id).cloned()
            }
            Err(_) => None,
        }
        .unwrap_or(fallback);
        let _ = self.events.publish(
            EventKind::Message,
            Some(self.id.clone()),
            json!({ "message": stored }),
        );
        stored
    }

    /// 累加 peer 收发字节。
    fn bump_peer_bytes(&self, peer_id: Option<&str>, rx: u64, tx: u64) {
        let Some(peer_id) = peer_id else {
            return;
        };
        if let Ok(mut peers) = lock(&self.peers) {
            if let Some(peer) = peers.iter_mut().find(|peer| peer.peer_id == peer_id) {
                peer.rx_bytes = peer.rx_bytes.saturating_add(rx);
                peer.tx_bytes = peer.tx_bytes.saturating_add(tx);
            }
        }
    }

    /// 传输状态回调：更新状态并按需安排自动重连。
    async fn handle_state(self: &Arc<Self>, state: ConnectionState, error: Option<CoreError>) {
        self.apply_state(state, error);
        if matches!(state, ConnectionState::Connected | ConnectionState::Listening) {
            self.start_all_periodic_tasks().await;
        } else {
            self.stop_all_periodic().await;
        }
        if !matches!(state, ConnectionState::Failed | ConnectionState::Closed) {
            return;
        }
        let auto_reconnect = self
            .config_snapshot()
            .map(|config| config.auto_reconnect)
            .unwrap_or(false);
        if auto_reconnect && !self.user_stopped.load(Ordering::SeqCst) {
            self.schedule_reconnect().await;
        }
    }
}

/// 传输回调桥接；只持有弱引用，避免连接与传输互相持有形成环。
struct ConnectionSink {
    entry: Weak<ConnectionEntry>,
}

#[async_trait]
impl TransportSink for ConnectionSink {
    async fn on_data(&self, peer_id: Option<&str>, source: Option<&str>, data: &[u8]) {
        if let Some(entry) = self.entry.upgrade() {
            entry.handle_data(peer_id, source, data).await;
        }
    }

    async fn on_peers(&self, peers: Vec<Peer>) {
        if let Some(entry) = self.entry.upgrade() {
            entry.update_peers(peers);
        }
    }

    async fn on_state(&self, state: ConnectionState, error: Option<CoreError>) {
        if let Some(entry) = self.entry.upgrade() {
            entry.handle_state(state, error).await;
        }
    }
}

/// 按连接配置创建分帧器。
///
/// 显式 `framing` 优先；缺省时取绑定协议包的分帧配置，协议包不存在、
/// 无法读取或未定义 framing 时回退 RAW。
fn config_framer(
    config: &ConnectionConfig,
    packs: &PackStore,
) -> Result<Box<dyn Framer>, CoreError> {
    if let Some(framing) = &config.framing {
        return create_framer(framing);
    }
    if let Some(pack_id) = config.protocol_pack_id.as_deref() {
        match packs.load(pack_id) {
            Ok(pack) => {
                if let Some(framing) = &pack.framing {
                    return create_framer(framing);
                }
            }
            Err(error) => {
                tracing::warn!(
                    connection_id = %config.id,
                    pack_id,
                    %error,
                    "读取协议包分帧配置失败，回退 RAW"
                );
            }
        }
    }
    create_framer(&FramingConfig::raw())
}

/// 按绑定协议包校验连接变量值；未绑包时不允许有值。
fn validate_connection_vars_for(
    config: &ConnectionConfig,
    packs: &PackStore,
) -> Result<(), CoreError> {
    let pack = match config.protocol_pack_id.as_deref() {
        Some(pack_id) => Some(packs.load(pack_id)?),
        None => None,
    };
    super::vars::validate_for(
        &config.vars,
        pack.as_ref(),
        ConnectionRole::from_protocol(&config.protocol),
    )
}

/// 校验定时发送：启用时必须绑定协议包，且模板存在。
fn validate_periodic_send_for(
    config: &ConnectionConfig,
    packs: &PackStore,
) -> Result<(), CoreError> {
    let Some(periodic) = &config.periodic_send else {
        return Ok(());
    };
    if !periodic.enabled {
        return Ok(());
    }
    if periodic.manual.is_some() {
        return Ok(());
    }
    let pack_id = config
        .protocol_pack_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            CoreError::invalid_argument("定时发送需要先绑定协议包，才能选择要发送的模板")
        })?;
    let pack = packs.load(pack_id)?;
    if pack.find_template(&periodic.template_id).is_none() {
        return Err(CoreError::invalid_argument(format!(
            "定时发送选用的模板在协议包里找不到，请重新选择（原值：{}）",
            periodic.template_id
        )));
    }
    Ok(())
}

/// 校验定时任务：启用时必须绑定协议包，且模板存在。
fn validate_periodic_tasks_for(
    config: &ConnectionConfig,
    packs: &PackStore,
) -> Result<(), CoreError> {
    for task in &config.periodic_tasks {
        if !task.enabled || task.manual.is_some() {
            continue;
        }
        let pack_id = config
            .protocol_pack_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                CoreError::invalid_argument("定时发送需要先绑定协议包，才能选择要发送的模板")
            })?;
        let pack = packs.load(pack_id)?;
        if pack.find_template(&task.template_id).is_none() {
            return Err(CoreError::invalid_argument(format!(
                "定时发送选用的模板在协议包里找不到，请重新选择（原值：{}）",
                task.template_id
            )));
        }
    }
    Ok(())
}

/// 校验协议已注册且参数合法。
fn validate_transport(config: &ConnectionConfig) -> Result<(), CoreError> {
    let factory = transport::get(&config.protocol)
        .ok_or_else(|| CoreError::invalid_argument(format!("未注册的协议：{}", config.protocol)))?;
    // 仅做参数校验，不启动传输。
    factory.create(&config.params)?;
    Ok(())
}

/// 获取互斥锁并把中毒映射为内部错误。
fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, CoreError> {
    mutex
        .lock()
        .map_err(|_| CoreError::new(ErrorCode::Internal, "连接状态锁已中毒"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::SendMode;
    use serde_json::Value;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// 测试临时目录序号。
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);

    /// 创建仓库 `target/test-tmp` 下的独立目录，避免写入系统盘。
    fn temp_store(label: &str) -> (JsonStore, PathBuf) {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp")
            .join(format!(
                "nw-core-connection-{label}-{}-{sequence}",
                std::process::id()
            ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建测试目录");
        (JsonStore::new(&root), root)
    }

    /// 创建使用默认设置的管理器。
    fn test_manager(label: &str) -> (ConnectionManager, EventBus, PathBuf) {
        let (store, root) = temp_store(label);
        let events = EventBus::with_default_capacity();
        let manager = ConnectionManager::new(store, events.clone(), &Settings::default())
            .expect("创建管理器");
        (manager, events, root)
    }

    /// 构造带命令字典、一个布局与一条自动回复规则的测试协议包。
    fn rule_pack() -> crate::pack::model::ProtocolPack {
        use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
        use crate::pack::model::{
            CommandDef, CommandExtractor, Condition, ConditionNode, ConditionType, Endian, IntKind,
            ProtocolPack, ReplyAction, ReplyTarget, Rule,
        };

        let mut pack = ProtocolPack::empty("demo", "测试协议包");
        pack.command = Some(CommandExtractor {
            offset: 0,
            length: 1,
            endian: Endian::None,
            kind: IntKind::U8,
        });
        pack.commands.push(CommandDef {
            code: "1".to_string(),
            name_zh: "查询".to_string(),
            name_en: None,
            direction: None,
        });
        pack.layouts.push(Layout {
            id: "main".to_string(),
            name: "主布局".to_string(),
            matcher: LayoutMatcher {
                command_code: Some("1".to_string()),
                ..LayoutMatcher::default()
            },
            fields: vec![
                FieldSpec {
                    name: "commandCode".to_string(),
                    name_zh: "命令码".to_string(),
                    kind: FieldKind::U8,
                    offset: Some(0),
                    length: Some(1),
                    length_from: None,
                    rest: None,
                    enum_map: None,
                    scale: None,
                    scale_offset: None,
                    unit: None,
                    description: None,
                    bitfields: None,
                    count_from: None,
                    fields: None,
                    auto_length: None,
                },
                FieldSpec {
                    name: "payload".to_string(),
                    name_zh: "负载".to_string(),
                    kind: FieldKind::U8,
                    offset: Some(1),
                    length: Some(1),
                    length_from: None,
                    rest: None,
                    enum_map: None,
                    scale: None,
                    scale_offset: None,
                    unit: None,
                    description: None,
                    bitfields: None,
                    count_from: None,
                    fields: None,
                    auto_length: None,
                },
            ],
            checksums: None,
        });
        pack.rules.push(Rule {
            id: "r1".to_string(),
            name: "回显规则".to_string(),
            enabled: true,
            priority: 0,
            stop_on_match: false,
            matcher: ConditionNode::Leaf(Condition {
                kind: ConditionType::PrefixHex,
                operator: None,
                value: Some(Value::String("01".to_string())),
                offset: None,
                bytes: None,
                endian: None,
                mask: None,
                min: None,
                max: None,
                pattern: None,
                checksum: None,
                extra: serde_json::Map::new(),
            }),
            reply: ReplyAction {
                mode: SendMode::Hex,
                content: Some("AA".to_string()),
                template_id: None,
                values: None,
                target: ReplyTarget::Source,
                delay_ms: 0,
            },
        });
        pack
    }

    /// 把测试协议包写入管理器数据目录。
    fn save_rule_pack(root: &PathBuf) {
        let store = PackStore::new(root);
        store
            .save(
                &rule_pack(),
                "# 测试协议包说明\n",
                crate::pack::store::ConflictPolicy::Replace,
            )
            .expect("保存测试协议包");
    }

    /// 构造按首字节声明总长的测试分帧配置。
    fn length_prefix_framing() -> FramingConfig {
        FramingConfig {
            kind: "LENGTH_PREFIX".to_string(),
            params: json!({
                "lengthOffset": 0,
                "lengthBytes": 1,
                "lengthEndian": "BE",
                "lengthIncludesHeader": false,
                "lengthIncludesLengthField": true,
                "lengthAdjust": 0,
                "maxFrameBytes": 1024
            }),
        }
    }

    /// 保存带可选分帧配置的测试协议包。
    fn save_framed_pack(root: &PathBuf, framing: Option<FramingConfig>) {
        let mut pack = rule_pack();
        pack.framing = framing;
        PackStore::new(root)
            .save(
                &pack,
                "# 测试协议包说明\n",
                crate::pack::store::ConflictPolicy::Replace,
            )
            .expect("保存带分帧的测试协议包");
    }

    /// 构造绑定测试协议包、framing 可缺省的连接配置。
    fn framing_config(framing: Option<FramingConfig>) -> ConnectionConfig {
        let mut draft = tcp_draft(9_001);
        draft.protocol_pack_id = Some("demo".to_string());
        draft.framing = framing;
        draft.into_config("conn_framing".to_string(), 1)
    }

    /// 构造 tcp_client 连接草稿。
    fn tcp_draft(port: u16) -> ConnectionDraft {
        let mut params = serde_json::Map::new();
        params.insert("host".to_string(), Value::String("127.0.0.1".to_string()));
        params.insert("port".to_string(), Value::from(port));
        ConnectionDraft {
            name: "回环连接".to_string(),
            protocol: "tcp_client".to_string(),
            params,
            ..ConnectionDraft::default()
        }
    }

    /// 等待条件成立。
    async fn wait_until(message: &str, mut predicate: impl FnMut() -> bool) {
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

    #[tokio::test]
    async fn tcp_loopback_send_receive_and_stop() {
        let (manager, events, _root) = test_manager("tcp");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");

        let echo = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            let mut buffer = [0u8; 16];
            let size = stream.read(&mut buffer).await.expect("读取请求");
            stream.write_all(&buffer[..size]).await.expect("回写请求");
            tokio::time::sleep(Duration::from_millis(200)).await;
        });

        let view = manager
            .create(tcp_draft(address.port()))
            .await
            .expect("创建连接");
        let connection_id = view.config.id.clone();
        assert_eq!(view.status.state, ConnectionState::Idle);

        manager.start(&connection_id).await.expect("启动连接");
        assert_eq!(
            manager.status(&connection_id).expect("状态").state,
            ConnectionState::Connected
        );

        let sent = manager
            .send_message(
                &connection_id,
                SendRequest {
                    mode: SendMode::Hex,
                    content: "48656c6c6f".to_string(),
                    target: SendTarget::Default,
                    origin: MessageOrigin::Manual,
                },
            )
            .await
            .expect("发送 HEX");
        assert_eq!(sent.direction, Direction::Tx);
        assert_eq!(sent.origin, MessageOrigin::Manual);
        assert_eq!(sent.size, 5);
        assert_eq!(sent.data_hex, "48656c6c6f");

        wait_until("收到回显消息", || {
            manager
                .messages(&connection_id, &MessageQuery::default())
                .map(|page| page.total >= 2)
                .unwrap_or(false)
        })
        .await;

        let page = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息");
        let received = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Rx)
            .expect("应有入站消息");
        assert_eq!(received.data_hex, "48656c6c6f");
        assert_eq!(received.size, 5);
        assert_eq!(received.origin, MessageOrigin::System);
        assert_eq!(received.peer_id, sent.peer_id);

        let stats = manager.stats(&connection_id).expect("统计");
        assert_eq!(stats.tx_messages, 1);
        assert_eq!(stats.rx_messages, 1);
        assert!(stats.tx_bytes >= 5);
        assert!(stats.rx_bytes >= 5);

        let published_stats = events
            .since(0)
            .expect("读取统计事件")
            .into_iter()
            .rfind(|event| {
                event.kind == EventKind::Stats
                    && event.connection_id.as_deref() == Some(connection_id.as_str())
            })
            .expect("收发后应发布 STATS 事件");
        assert_eq!(published_stats.payload["stats"]["txMessages"], 1);
        assert_eq!(published_stats.payload["stats"]["rxMessages"], 1);
        assert_eq!(published_stats.payload["stats"]["txBytes"], stats.tx_bytes);
        assert_eq!(published_stats.payload["stats"]["rxBytes"], stats.rx_bytes);

        manager.stop(&connection_id).await.expect("停止连接");
        assert_eq!(
            manager.status(&connection_id).expect("停止后状态").state,
            ConnectionState::Closed
        );

        let published = events.since(0).expect("读取事件");
        assert!(
            published.iter().any(|event| {
                event.kind == EventKind::ConnectionState
                    && event.connection_id.as_deref() == Some(connection_id.as_str())
                    && event.payload["status"]["state"] == "CLOSED"
            }),
            "停止后应发布 CLOSED 事件"
        );

        echo.await.expect("回显任务");
    }

    #[tokio::test]
    async fn invalid_hex_is_rejected_without_message() {
        let (manager, _events, _root) = test_manager("invalid-hex");
        let view = manager.create(tcp_draft(9)).await.expect("创建连接");
        let connection_id = view.config.id.clone();

        let error = manager
            .send_message(
                &connection_id,
                SendRequest {
                    mode: SendMode::Hex,
                    content: "zz".to_string(),
                    target: SendTarget::Default,
                    origin: MessageOrigin::Manual,
                },
            )
            .await
            .expect_err("非法 HEX 应失败");
        assert_eq!(error.code, ErrorCode::InvalidHex);
        assert_eq!(
            manager
                .messages(&connection_id, &MessageQuery::default())
                .expect("查询消息")
                .total,
            0
        );
        assert_eq!(manager.stats(&connection_id).expect("统计").tx_messages, 0);
    }

    #[tokio::test]
    async fn connection_config_survives_manager_restart() {
        let (manager, events, root) = test_manager("persist");
        let mut draft = tcp_draft(7_001);
        draft.auto_reconnect = true;
        draft.reconnect_delay_ms = 1_500;
        let view = manager.create(draft).await.expect("创建连接");
        let connection_id = view.config.id.clone();

        let reloaded = ConnectionManager::new(JsonStore::new(&root), events, &Settings::default())
            .expect("重新创建管理器");
        let view = reloaded.get(&connection_id).expect("读取持久化连接");
        assert_eq!(view.config.name, "回环连接");
        assert_eq!(view.config.protocol, "tcp_client");
        assert!(view.config.auto_reconnect);
        assert_eq!(view.config.reconnect_delay_ms, 1_500);
        assert_eq!(view.config.params["port"], Value::from(7_001_u64));
        assert_eq!(view.status.state, ConnectionState::Idle);
    }

    #[tokio::test]
    async fn deleting_connection_removes_it_from_storage() {
        let (manager, events, root) = test_manager("delete");
        let view = manager.create(tcp_draft(7_002)).await.expect("创建连接");
        let connection_id = view.config.id.clone();

        manager.delete(&connection_id).await.expect("删除连接");
        assert!(manager.get(&connection_id).is_err());

        let reloaded = ConnectionManager::new(JsonStore::new(&root), events, &Settings::default())
            .expect("重新创建管理器");
        assert!(reloaded.list().expect("列出连接").is_empty());
    }

    #[tokio::test]
    async fn bound_pack_parses_frame_and_rule_reply_uses_rule_origin() {
        let (manager, events, root) = test_manager("rule-reply");
        save_rule_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let (reply_tx, mut reply_rx) = tokio::sync::mpsc::channel(1);

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            stream.write_all(&[0x01, 0x02]).await.expect("发送入站帧");
            let mut buffer = [0u8; 16];
            let size = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
                .await
                .expect("等待规则回复")
                .expect("读取规则回复");
            reply_tx
                .send(buffer[..size].to_vec())
                .await
                .expect("发送回复内容");
        });

        let mut draft = tcp_draft(address.port());
        draft.protocol_pack_id = Some("demo".to_string());
        let view = manager.create(draft).await.expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");

        let reply = reply_rx.recv().await.expect("规则回复");
        assert_eq!(reply, vec![0xaa]);

        wait_until("入站帧完成拆解", || {
            manager
                .messages(&connection_id, &MessageQuery::default())
                .map(|page| page.total >= 2)
                .unwrap_or(false)
        })
        .await;

        let page = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息");
        let inbound = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Rx)
            .expect("应有入站消息");
        assert_eq!(inbound.command_code.as_deref(), Some("1"));
        assert_eq!(inbound.command_name.as_deref(), Some("查询"));
        assert_eq!(inbound.layout_id.as_deref(), Some("main"));
        assert_eq!(
            inbound.parse.as_ref().map(|parsed| parsed.status),
            Some(crate::message::ParseStatus::Ok)
        );

        let outbound = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Tx)
            .expect("应有规则回复");
        assert_eq!(outbound.origin, MessageOrigin::Rule);
        assert_eq!(outbound.data_hex, "aa");
        assert!(outbound.parse.is_some(), "规则回复 TX 也应拆解");

        let engine = manager.rule_engine().expect("规则引擎");
        assert_eq!(engine.stats(&connection_id, "r1").expect("统计").hits, 1);
        assert!(events.since(0).expect("事件").iter().any(|event| {
            event.kind == EventKind::RuleHit
                && event.connection_id.as_deref() == Some(connection_id.as_str())
        }));

        manager.stop(&connection_id).await.expect("停止连接");
        server.await.expect("服务端任务");
    }

    #[tokio::test]
    async fn ai_managed_connection_parses_but_skips_rules() {
        let (manager, _events, root) = test_manager("ai-managed");
        save_rule_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            stream.write_all(&[0x01, 0x02]).await.expect("发送入站帧");
            let mut buffer = [0u8; 16];
            let _ =
                tokio::time::timeout(Duration::from_millis(200), stream.read(&mut buffer)).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        });

        let mut draft = tcp_draft(address.port());
        draft.protocol_pack_id = Some("demo".to_string());
        draft.ai_managed = true;
        let view = manager.create(draft).await.expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");

        wait_until("入站帧完成拆解", || {
            manager
                .stats(&connection_id)
                .map(|stats| stats.rx_messages >= 1)
                .unwrap_or(false)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;

        let page = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息");
        let inbound = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Rx)
            .expect("应有入站消息");
        assert_eq!(inbound.command_name.as_deref(), Some("查询"));
        assert!(page
            .items
            .iter()
            .all(|message| message.origin != MessageOrigin::Rule));
        assert_eq!(manager.stats(&connection_id).expect("统计").tx_messages, 0);
        let engine = manager.rule_engine().expect("规则引擎");
        assert_eq!(engine.stats(&connection_id, "r1").expect("统计").hits, 0);

        manager.stop(&connection_id).await.expect("停止连接");
        server.await.expect("服务端任务");
    }

    #[tokio::test]
    async fn connection_without_pack_does_not_parse_or_reply() {
        let (manager, _events, root) = test_manager("no-pack");
        save_rule_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            stream.write_all(&[0x01, 0x02]).await.expect("发送入站帧");
            tokio::time::sleep(Duration::from_millis(200)).await;
        });

        let draft = tcp_draft(address.port());
        let view = manager.create(draft).await.expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");

        wait_until("收到入站帧", || {
            manager
                .stats(&connection_id)
                .map(|stats| stats.rx_messages >= 1)
                .unwrap_or(false)
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;

        let page = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息");
        let inbound = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Rx)
            .expect("应有入站消息");
        assert!(inbound.parse.is_none());
        assert!(inbound.command_name.is_none());
        assert!(page
            .items
            .iter()
            .all(|message| message.origin != MessageOrigin::Rule));
        assert_eq!(manager.stats(&connection_id).expect("统计").tx_messages, 0);

        manager.stop(&connection_id).await.expect("停止连接");
        server.await.expect("服务端任务");
    }

    #[test]
    fn config_framer_defaults_to_pack_framing() {
        let (_store, root) = temp_store("framing-pack");
        save_framed_pack(&root, Some(length_prefix_framing()));
        let config = framing_config(None);

        let mut framer = config_framer(&config, &PackStore::new(&root)).expect("使用协议包分帧");
        let frames = framer
            .feed(&[0x02, 0xaa, 0x02, 0xbb])
            .expect("按协议包分帧切帧");
        assert_eq!(frames, vec![vec![0x02, 0xaa], vec![0x02, 0xbb]]);
    }

    #[test]
    fn config_framer_uses_raw_when_pack_has_no_framing() {
        let (_store, root) = temp_store("framing-none");
        save_framed_pack(&root, None);
        let config = framing_config(None);

        let mut framer = config_framer(&config, &PackStore::new(&root)).expect("回退 RAW");
        let frames = framer.feed(&[0x02, 0xaa, 0x02, 0xbb]).expect("RAW 分帧");
        assert_eq!(frames, vec![vec![0x02, 0xaa, 0x02, 0xbb]]);
    }

    #[test]
    fn explicit_framing_overrides_pack_framing() {
        let (_store, root) = temp_store("framing-explicit");
        save_framed_pack(&root, Some(length_prefix_framing()));
        let config = framing_config(Some(FramingConfig::raw()));

        let mut framer = config_framer(&config, &PackStore::new(&root)).expect("显式 RAW 优先");
        let frames = framer
            .feed(&[0x02, 0xaa, 0x02, 0xbb])
            .expect("按显式 RAW 分帧");
        assert_eq!(frames, vec![vec![0x02, 0xaa, 0x02, 0xbb]]);
    }

    #[tokio::test]
    async fn tx_message_parse_matches_rx_for_same_frame() {
        let (manager, _events, root) = test_manager("tx-parse");
        save_rule_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            let mut buffer = [0u8; 2];
            stream.read_exact(&mut buffer).await.expect("读取发送帧");
            stream.write_all(&buffer).await.expect("回写同一帧");
            tokio::time::sleep(Duration::from_millis(100)).await;
        });

        let mut draft = tcp_draft(address.port());
        draft.protocol_pack_id = Some("demo".to_string());
        draft.ai_managed = true;
        let view = manager.create(draft).await.expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");

        let sent = manager
            .send_message(
                &connection_id,
                SendRequest {
                    mode: SendMode::Hex,
                    content: "0102".to_string(),
                    target: SendTarget::Default,
                    origin: MessageOrigin::Manual,
                },
            )
            .await
            .expect("发送手工 HEX");
        assert!(sent.parse.is_some(), "发送消息应立即带拆解结果");

        wait_until("收到同一帧回显", || {
            manager
                .messages(&connection_id, &MessageQuery::default())
                .map(|page| {
                    page.items
                        .iter()
                        .any(|message| message.direction == Direction::Rx)
                })
                .unwrap_or(false)
        })
        .await;

        let page = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息");
        let tx = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Tx && message.data_hex == "0102")
            .expect("应有 TX 消息");
        let rx = page
            .items
            .iter()
            .find(|message| message.direction == Direction::Rx && message.data_hex == "0102")
            .expect("应有同一帧 RX 消息");

        assert_eq!(tx.parse, rx.parse, "TX 与 RX 拆解应一致");
        assert_eq!(tx.command_code, rx.command_code);
        assert_eq!(tx.command_name, rx.command_name);
        assert_eq!(tx.layout_id, rx.layout_id);
        let parsed = tx.parse.as_ref().expect("TX 拆解非空");
        assert_eq!(parsed.status, crate::message::ParseStatus::Ok);
        assert_eq!(parsed.layout_id.as_deref(), Some("main"));
        assert_eq!(parsed.fields.len(), 2);

        manager.stop(&connection_id).await.expect("停止连接");
        server.await.expect("服务端任务");
    }

    /// 保存一个声明了「每条连接填写」变量的测试协议包。
    fn save_connection_var_pack(root: &PathBuf) {
        let mut pack = rule_pack();
        pack.variables.push(crate::vars::VariableDef {
            name: "pileNo".to_string(),
            name_zh: Some("枪号".to_string()),
            kind: crate::vars::VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        });
        pack.variables.push(crate::vars::VariableDef {
            name: "platformNo".to_string(),
            name_zh: Some("平台号".to_string()),
            kind: crate::vars::VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: Some(crate::vars::VariableScope::Server),
        });
        PackStore::new(root)
            .save(
                &pack,
                "# 测试协议包说明\n",
                crate::pack::store::ConflictPolicy::Replace,
            )
            .expect("保存连接变量协议包");
    }

    #[tokio::test]
    async fn connection_vars_are_validated_against_pack_declaration() {
        let (manager, _events, root) = test_manager("conn-vars");
        save_connection_var_pack(&root);

        let mut draft = tcp_draft(9_010);
        draft.protocol_pack_id = Some("demo".to_string());
        draft.vars = BTreeMap::from([("gunNo".to_string(), "02".to_string())]);
        let error = manager
            .create(draft)
            .await
            .expect_err("未声明连接变量");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("枪号"));

        let mut draft = tcp_draft(9_011);
        draft.protocol_pack_id = Some("demo".to_string());
        let error = manager.create(draft).await.expect_err("必填未填");
        assert!(error.message.contains("枪号"));

        let mut draft = tcp_draft(9_012);
        draft.protocol_pack_id = Some("demo".to_string());
        draft.vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let view = manager.create(draft).await.expect("合规连接");
        assert_eq!(view.config.vars["pileNo"], "A1");
        assert_eq!(view.connection_variables.len(), 1);
        assert_eq!(view.connection_variables[0].name, "pileNo");

        let mut draft = tcp_draft(9_013);
        draft.vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let error = manager
            .create(draft)
            .await
            .expect_err("未绑包不能有值");
        assert!(error.message.contains("没有绑定协议包"));
    }

    #[tokio::test]
    async fn server_connection_validates_server_scope_only() {
        let (manager, _events, root) = test_manager("conn-vars-server");
        save_connection_var_pack(&root);

        let server_draft = || {
            let mut params = serde_json::Map::new();
            params.insert("bindAddress".to_string(), json!("127.0.0.1"));
            params.insert("port".to_string(), json!(9_020));
            let mut draft = ConnectionDraft {
                name: "服务端".to_string(),
                protocol: "tcp_server".to_string(),
                params,
                ..ConnectionDraft::default()
            };
            draft.protocol_pack_id = Some("demo".to_string());
            draft
        };

        let mut missing_server = server_draft();
        missing_server.vars =
            BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let error = manager
            .create(missing_server)
            .await
            .expect_err("客户端变量不能用于服务端");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("服务端"));

        let mut empty_server = server_draft();
        empty_server.vars.clear();
        let error = manager
            .create(empty_server)
            .await
            .expect_err("服务端仍要求服务端参数");
        assert!(error.message.contains("平台号"));
        assert!(!error.message.contains("枪号"));

        let mut valid_server = server_draft();
        valid_server.vars =
            BTreeMap::from([("platformNo".to_string(), "P1".to_string())]);
        let view = manager.create(valid_server).await.expect("服务端参数合规");
        assert_eq!(view.connection_variables.len(), 1);
        assert_eq!(view.connection_variables[0].name, "platformNo");
    }

    /// 保存带定时发送模板的测试协议包。
    fn save_periodic_pack(root: &PathBuf) {
        let mut pack = rule_pack();
        pack.templates.push(crate::pack::model::Template {
            id: "tick".to_string(),
            name: "定时帧".to_string(),
            layout_id: "main".to_string(),
            values: serde_json::Map::from_iter([
                ("commandCode".to_string(), json!(1)),
                ("payload".to_string(), json!(0xAA)),
            ]),
        });
        PackStore::new(root)
            .save(
                &pack,
                "# 测试协议包说明\n",
                crate::pack::store::ConflictPolicy::Replace,
            )
            .expect("保存定时发送测试协议包");
    }

    /// 构造带定时发送的连接草稿。
    fn periodic_draft(port: u16, interval_ms: u64) -> ConnectionDraft {
        let mut draft = tcp_draft(port);
        draft.protocol_pack_id = Some("demo".to_string());
        draft.periodic_send = Some(super::super::config::PeriodicSend {
            template_id: "tick".to_string(),
            interval_ms,
            enabled: true,
            values: None,
            vars: None,
            manual: None,
        });
        draft
    }

    #[tokio::test]
    async fn periodic_send_repeats_and_stops_with_connection() {
        let (manager, _events, root) = test_manager("periodic-stop");
        save_periodic_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            loop {
                let mut frame = [0u8; 2];
                if stream.read_exact(&mut frame).await.is_err() {
                    break;
                }
                if tx.send(frame.to_vec()).await.is_err() {
                    break;
                }
            }
        });

        let view = manager
            .create(periodic_draft(address.port(), MIN_PERIODIC_INTERVAL_MS))
            .await
            .expect("创建定时发送连接");
        let connection_id = view.config.id.clone();
        let started = Instant::now();
        manager.start(&connection_id).await.expect("启动连接");

        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("应按间隔发出第一帧")
            .expect("收到第一帧");
        assert_eq!(first, vec![0x01, 0xaa]);
        assert!(
            started.elapsed() >= Duration::from_millis(900),
            "首帧应在间隔之后发出，而不是启动即发"
        );
        let first_at = Instant::now();
        let second = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("应按间隔继续发送")
            .expect("收到第二帧");
        assert_eq!(second, vec![0x01, 0xaa]);
        assert!(
            first_at.elapsed() >= Duration::from_millis(900),
            "两帧之间应按配置的间隔发出"
        );

        manager.stop(&connection_id).await.expect("停止连接");
        while let Ok(Some(_)) =
            tokio::time::timeout(Duration::from_millis(50), rx.recv()).await
        {}
        match tokio::time::timeout(Duration::from_millis(1_200), rx.recv()).await {
            Ok(Some(frame)) => panic!("停止连接后不应继续发送：{frame:?}"),
            Ok(None) | Err(_) => {}
        }

        let sent = manager
            .messages(&connection_id, &MessageQuery::default())
            .expect("查询消息")
            .items
            .into_iter()
            .filter(|message| {
                message.direction == Direction::Tx && message.origin == MessageOrigin::System
            })
            .count();
        assert!(sent >= 2, "定时发送应写入 TX 消息记录：{sent}");

        server.abort();
    }

    #[tokio::test]
    async fn periodic_send_resumes_after_reconnect() {
        let (manager, _events, root) = test_manager("periodic-reconnect");
        save_periodic_pack(&root);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);

        let server = tokio::spawn(async move {
            {
                let (mut stream, _) = listener.accept().await.expect("接受第一次连接");
                let mut frame = [0u8; 2];
                tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut frame))
                    .await
                    .expect("等待第一段定时帧")
                    .expect("读取第一段定时帧");
                let _ = tx.send(frame.to_vec()).await;
            }
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .expect("等待重连")
                .expect("接受重连");
            let mut frame = [0u8; 2];
            tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut frame))
                .await
                .expect("等待重连后的定时帧")
                .expect("读取重连后的定时帧");
            let _ = tx.send(frame.to_vec()).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        });

        let mut draft = periodic_draft(address.port(), MIN_PERIODIC_INTERVAL_MS);
        draft.auto_reconnect = true;
        draft.reconnect_delay_ms = 100;
        let view = manager.create(draft).await.expect("创建定时发送连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");

        let first = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("断线前应发出定时帧")
            .expect("收到断线前的定时帧");
        assert_eq!(first, vec![0x01, 0xaa]);
        let second = tokio::time::timeout(Duration::from_secs(6), rx.recv())
            .await
            .expect("重连后应恢复定时发送")
            .expect("收到重连后的定时帧");
        assert_eq!(second, vec![0x01, 0xaa]);

        wait_until("重连后连接恢复", || {
            manager
                .status(&connection_id)
                .map(|status| status.state == ConnectionState::Connected)
                .unwrap_or(false)
        })
        .await;

        manager.stop(&connection_id).await.expect("停止连接");
        server.await.expect("服务端任务");
    }

    #[tokio::test]
    async fn set_periodic_send_while_running_uses_manual_content() {
        let (manager, _events, _root) = test_manager("periodic-running-manual");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            loop {
                let mut frame = [0u8; 2];
                if stream.read_exact(&mut frame).await.is_err() {
                    break;
                }
                if tx.send(frame.to_vec()).await.is_err() {
                    break;
                }
            }
        });

        let view = manager
            .create(tcp_draft(address.port()))
            .await
            .expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");
        wait_until("连接进入已连接状态", || {
            manager
                .status(&connection_id)
                .map(|status| status.state == ConnectionState::Connected)
                .unwrap_or(false)
        })
        .await;

        manager
            .set_periodic_send(
                &connection_id,
                Some(super::super::config::PeriodicSend {
                    template_id: String::new(),
                    interval_ms: MIN_PERIODIC_INTERVAL_MS,
                    enabled: true,
                    values: None,
                    vars: None,
                    manual: Some(super::super::config::PeriodicManual {
                        mode: SendMode::Hex,
                        content: "0102".to_string(),
                    }),
                }),
            )
            .await
            .expect("运行中设置定时发送");
        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("应按间隔发出手工内容")
            .expect("收到定时帧");
        assert_eq!(first, vec![0x01, 0x02]);

        manager
            .set_periodic_send(&connection_id, None)
            .await
            .expect("清除定时发送");
        while let Ok(Some(_)) =
            tokio::time::timeout(Duration::from_millis(50), rx.recv()).await
        {}
        match tokio::time::timeout(Duration::from_millis(1_200), rx.recv()).await {
            Ok(Some(frame)) => panic!("清除后不应继续发送：{frame:?}"),
            Ok(None) | Err(_) => {}
        }

        manager.stop(&connection_id).await.expect("停止连接");
        server.abort();
    }

    /// 申请一个当前空闲的本机 TCP 端口。
    fn free_tcp_port() -> u16 {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("申请空闲 TCP 端口");
        listener.local_addr().expect("读取空闲端口").port()
    }

    /// 构造服务端多 peer 参数测试协议包：声明客户端变量枪号与服务端变量平台号。
    fn peer_reply_pack(
        target: crate::pack::model::ReplyTarget,
    ) -> crate::pack::model::ProtocolPack {
        use crate::layout::model::{FieldKind, FieldSpec, Layout, LayoutMatcher};
        use crate::pack::model::{
            Condition, ConditionNode, ConditionType, ProtocolPack, ReplyAction, Rule, Template,
        };
        use crate::vars::{VariableDef, VariableKind, VariableScope};

        let field = |name: &str, name_zh: &str, offset: usize| FieldSpec {
            name: name.to_string(),
            name_zh: name_zh.to_string(),
            kind: FieldKind::ASCII,
            offset: Some(offset),
            length: Some(2),
            length_from: None,
            rest: None,
            enum_map: None,
            scale: None,
            scale_offset: None,
            unit: None,
            description: None,
            bitfields: None,
            count_from: None,
            fields: None,
            auto_length: None,
        };

        let mut pack = ProtocolPack::empty("demo", "多枪协议包");
        pack.variables.push(VariableDef {
            name: "pileNo".to_string(),
            name_zh: Some("枪号".to_string()),
            kind: VariableKind::Connection,
            value: None,
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: None,
        });
        pack.variables.push(VariableDef {
            name: "platformNo".to_string(),
            name_zh: Some("平台号".to_string()),
            kind: VariableKind::Connection,
            value: Some(Value::String("P0".to_string())),
            initial: None,
            wrap: None,
            prompt: None,
            description: None,
            scope: Some(VariableScope::Server),
        });
        pack.layouts.push(Layout {
            id: "main".to_string(),
            name: "主布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields: vec![field("pileNo", "枪号", 1)],
            checksums: None,
        });
        pack.layouts.push(Layout {
            id: "reply".to_string(),
            name: "回复布局".to_string(),
            matcher: LayoutMatcher::default(),
            fields: vec![field("pileNo", "枪号", 0)],
            checksums: None,
        });
        pack.templates.push(Template {
            id: "t".to_string(),
            name: "回显枪号".to_string(),
            layout_id: "reply".to_string(),
            values: serde_json::Map::from_iter([(
                "pileNo".to_string(),
                Value::String("${var:pileNo}".to_string()),
            )]),
        });
        pack.rules.push(Rule {
            id: "r1".to_string(),
            name: "回显枪号".to_string(),
            enabled: true,
            priority: 0,
            stop_on_match: false,
            matcher: ConditionNode::Leaf(Condition {
                kind: ConditionType::PrefixHex,
                operator: None,
                value: Some(Value::String("01".to_string())),
                offset: None,
                bytes: None,
                endian: None,
                mask: None,
                min: None,
                max: None,
                pattern: None,
                checksum: None,
                extra: serde_json::Map::new(),
            }),
            reply: ReplyAction {
                mode: SendMode::Hex,
                content: None,
                template_id: Some("t".to_string()),
                values: None,
                target,
                delay_ms: 0,
            },
        });
        pack
    }

    /// 保存多 peer 参数测试协议包。
    fn save_peer_reply_pack(root: &PathBuf, target: crate::pack::model::ReplyTarget) {
        PackStore::new(root)
            .save(
                &peer_reply_pack(target),
                "# 测试协议包说明\n",
                crate::pack::store::ConflictPolicy::Replace,
            )
            .expect("保存多枪协议包");
    }

    /// 构造绑定多枪协议包的服务端连接草稿。
    fn server_peer_draft(port: u16) -> ConnectionDraft {
        let mut params = serde_json::Map::new();
        params.insert("bindAddress".to_string(), json!("127.0.0.1"));
        params.insert("port".to_string(), json!(port));
        let mut draft = ConnectionDraft {
            name: "多枪服务端".to_string(),
            protocol: "tcp_server".to_string(),
            params,
            ..ConnectionDraft::default()
        };
        draft.protocol_pack_id = Some("demo".to_string());
        draft
    }

    /// 从客户端读取一帧规则回复。
    async fn read_reply(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
        let mut buffer = [0u8; 16];
        let size = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
            .await
            .expect("等待规则回复")
            .expect("读取规则回复");
        buffer[..size].to_vec()
    }

    #[tokio::test]
    async fn server_peers_keep_independent_vars_and_source_replies_use_own_value() {
        use crate::pack::model::ReplyTarget;

        let (manager, events, root) = test_manager("peer-vars");
        save_peer_reply_pack(&root, ReplyTarget::Source);
        let port = free_tcp_port();
        let view = manager
            .create(server_peer_draft(port))
            .await
            .expect("创建服务端连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动服务端连接");

        let mut first = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("客户端 1 连接");
        let mut second = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("客户端 2 连接");
        let first_address = first.local_addr().expect("客户端 1 地址").to_string();
        let second_address = second.local_addr().expect("客户端 2 地址").to_string();
        wait_until("两个 peer 同时在线", || {
            manager
                .peers(&connection_id)
                .map(|peers| peers.len() == 2)
                .unwrap_or(false)
        })
        .await;

        first
            .write_all(&[0x01, b'A', b'1'])
            .await
            .expect("客户端 1 发送首帧");
        assert_eq!(read_reply(&mut first).await, b"A1");

        second
            .write_all(&[0x01, b'B', b'2'])
            .await
            .expect("客户端 2 发送首帧");
        assert_eq!(read_reply(&mut second).await, b"B2");

        let peers = manager.peers(&connection_id).expect("读取 peer 列表");
        let first_peer = peers
            .iter()
            .find(|peer| peer.remote_address == first_address)
            .expect("客户端 1 对应 peer");
        let second_peer = peers
            .iter()
            .find(|peer| peer.remote_address == second_address)
            .expect("客户端 2 对应 peer");
        assert_eq!(first_peer.vars.get("pileNo").map(String::as_str), Some("A1"));
        assert_eq!(
            second_peer.vars.get("pileNo").map(String::as_str),
            Some("B2")
        );

        // 同一 peer 后续帧更新自身参数，不影响另一个 peer。
        first
            .write_all(&[0x01, b'A', b'9'])
            .await
            .expect("客户端 1 发送后续帧");
        assert_eq!(read_reply(&mut first).await, b"A9");
        let peers = manager.peers(&connection_id).expect("读取 peer 列表");
        let first_peer = peers
            .iter()
            .find(|peer| peer.remote_address == first_address)
            .expect("客户端 1 对应 peer");
        let second_peer = peers
            .iter()
            .find(|peer| peer.remote_address == second_address)
            .expect("客户端 2 对应 peer");
        assert_eq!(first_peer.vars.get("pileNo").map(String::as_str), Some("A9"));
        assert_eq!(
            second_peer.vars.get("pileNo").map(String::as_str),
            Some("B2")
        );

        // 手动修改单个 peer 参数：返回更新后的 peer 并推送 PEER_LIST。
        let updated = manager
            .set_peer_vars(
                &connection_id,
                &first_peer.peer_id,
                BTreeMap::from([("pileNo".to_string(), "C3".to_string())]),
            )
            .expect("手动设置 peer 参数");
        assert_eq!(updated.vars.get("pileNo").map(String::as_str), Some("C3"));
        assert!(events.since(0).expect("读取事件").iter().any(|event| {
            event.kind == EventKind::PeerList
                && event.connection_id.as_deref() == Some(connection_id.as_str())
                && event.payload["peers"]
                    .as_array()
                    .map(|items| items.iter().any(|item| {
                        item["peerId"] == first_peer.peer_id
                            && item["vars"]["pileNo"] == "C3"
                    }))
                    .unwrap_or(false)
        }));

        let error = manager
            .set_peer_vars(
                &connection_id,
                "peer_missing",
                BTreeMap::new(),
            )
            .expect_err("非法 peer 应失败");
        assert_eq!(error.code, ErrorCode::NotFound);

        let error = manager
            .set_peer_vars(
                &connection_id,
                &first_peer.peer_id,
                BTreeMap::from([("platformNo".to_string(), "P1".to_string())]),
            )
            .expect_err("服务端变量不能写入 peer 参数");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("客户端参数"));

        // 客户端连接拒绝设置 peer 参数。
        let mut client_draft = tcp_draft(9_099);
        client_draft.protocol_pack_id = Some("demo".to_string());
        client_draft.vars = BTreeMap::from([("pileNo".to_string(), "A1".to_string())]);
        let client_view = manager.create(client_draft).await.expect("创建客户端连接");
        let error = manager
            .set_peer_vars(
                &client_view.config.id,
                "peer_1",
                BTreeMap::new(),
            )
            .expect_err("客户端连接不能设置 peer 参数");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("只有服务端连接"));

        // 服务端模板按目标 peer 取参数：指定不同 peer 组装出各自枪号。
        let pack = PackStore::new(&root).load("demo").expect("加载协议包");
        let mut first_vars = manager
            .get(&connection_id)
            .expect("读取连接视图")
            .config
            .vars;
        first_vars.extend(
            manager
                .template_peer_vars_for_target(
                    &connection_id,
                    &SendTarget::Peer {
                        peer_id: first_peer.peer_id.clone(),
                    },
                )
                .expect("按 peer 取参数"),
        );
        let built = layout::build_frame(
            &pack,
            &BuildOptions {
                layout_id: None,
                template_id: Some("t"),
                values: None,
                variable_values: None,
                conn_vars: Some(&first_vars),
                connection_name: None,
                zero_fill_missing: false,
            },
            None,
            &mut VarRuntime::new(),
        )
        .expect("按目标 peer 组装模板");
        assert_eq!(built.data_hex, "4333", "枪号应为 C3");

        let mut second_vars = manager
            .get(&connection_id)
            .expect("读取连接视图")
            .config
            .vars;
        second_vars.extend(
            manager
                .template_peer_vars_for_target(
                    &connection_id,
                    &SendTarget::Address {
                        address: second_address.clone(),
                    },
                )
                .expect("按地址取目标 peer 参数"),
        );
        let built = layout::build_frame(
            &pack,
            &BuildOptions {
                layout_id: None,
                template_id: Some("t"),
                values: None,
                variable_values: None,
                conn_vars: Some(&second_vars),
                connection_name: None,
                zero_fill_missing: false,
            },
            None,
            &mut VarRuntime::new(),
        )
        .expect("按地址目标组装模板");
        assert_eq!(built.data_hex, "4232", "枪号应为 B2");

        let error = manager
            .template_peer_vars_for_target(&connection_id, &SendTarget::Default)
            .expect_err("多 peer 默认目标应报错");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains("请先指定发送目标"));
        assert!(manager
            .template_peer_vars_for_target(&client_view.config.id, &SendTarget::Default)
            .expect("客户端连接无 peer 约束")
            .is_empty());

        // 只剩一个 peer 时默认目标自动选中。
        drop(second);
        wait_until("第二个 peer 已断开", || {
            manager
                .peers(&connection_id)
                .map(|peers| peers.len() == 1)
                .unwrap_or(false)
        })
        .await;
        let auto = manager
            .template_peer_vars_for_target(&connection_id, &SendTarget::Default)
            .expect("单 peer 自动选中");
        assert_eq!(auto.get("pileNo").map(String::as_str), Some("C3"));

        drop(first);
        manager.stop(&connection_id).await.expect("停止服务端连接");
    }

    #[tokio::test]
    async fn server_broadcast_reply_referencing_client_variable_fails_without_sending() {
        use crate::pack::model::ReplyTarget;

        let (manager, events, root) = test_manager("peer-broadcast");
        save_peer_reply_pack(&root, ReplyTarget::All);
        let port = free_tcp_port();
        let view = manager
            .create(server_peer_draft(port))
            .await
            .expect("创建服务端连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动服务端连接");

        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("客户端连接");
        wait_until("peer 在线", || {
            manager
                .peers(&connection_id)
                .map(|peers| peers.len() == 1)
                .unwrap_or(false)
        })
        .await;
        client
            .write_all(&[0x01, b'A', b'1'])
            .await
            .expect("发送首帧");

        wait_until("广播规则失败已上报", || {
            events.since(0).expect("读取事件").iter().any(|event| {
                event.kind == EventKind::Error
                    && event.connection_id.as_deref() == Some(connection_id.as_str())
                    && event.payload["error"]["message"]
                        .as_str()
                        .map(|message| {
                            message.contains("广播") && message.contains("枪号")
                        })
                        .unwrap_or(false)
            })
        })
        .await;

        let mut probe = [0u8; 16];
        let read = tokio::time::timeout(
            Duration::from_millis(200),
            client.read(&mut probe),
        )
        .await;
        assert!(read.is_err(), "广播失败时不应发出任何回复");
        assert_eq!(manager.stats(&connection_id).expect("统计").tx_messages, 0);

        drop(client);
        manager.stop(&connection_id).await.expect("停止服务端连接");
    }

    /// 构造手工内容的定时任务。
    fn manual_task(id: &str, content: &str, interval_ms: u64, enabled: bool) -> PeriodicTask {
        PeriodicTask {
            id: id.to_string(),
            enabled,
            interval_ms,
            template_id: String::new(),
            values: None,
            vars: None,
            manual: Some(super::super::config::PeriodicManual {
                mode: SendMode::Hex,
                content: content.to_string(),
            }),
            target: None,
        }
    }

    #[tokio::test]
    async fn periodic_tasks_run_independently_and_delete_only_affected() {
        let (manager, _events, _root) = test_manager("periodic-tasks");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(128);
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            loop {
                let mut frame = [0u8; 2];
                if stream.read_exact(&mut frame).await.is_err() {
                    break;
                }
                if tx.send(frame.to_vec()).await.is_err() {
                    break;
                }
            }
        });

        let view = manager
            .create(tcp_draft(address.port()))
            .await
            .expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");
        wait_until("连接已连接且 peer 在线", || {
            manager
                .status(&connection_id)
                .map(|status| status.state == ConnectionState::Connected)
                .unwrap_or(false)
                && manager
                    .peers(&connection_id)
                    .map(|peers| peers.len() == 1)
                    .unwrap_or(false)
        })
        .await;

        // 运行中创建两条任务，不要求停止连接。
        let first = manager
            .save_periodic_task(
                &connection_id,
                manual_task("", "0101", MIN_PERIODIC_INTERVAL_MS, true),
            )
            .await
            .expect("保存任务 1");
        assert!(first.id.starts_with("task_"));
        assert!(first.running);
        let second = manager
            .save_periodic_task(
                &connection_id,
                manual_task("", "0202", MIN_PERIODIC_INTERVAL_MS, true),
            )
            .await
            .expect("保存任务 2");
        assert_ne!(first.id, second.id);
        assert!(second.running);

        let deadline = tokio::time::Instant::now() + Duration::from_millis(3_400);
        let mut seen_first = 0usize;
        let mut seen_second = 0usize;
        while tokio::time::Instant::now() < deadline && (seen_first == 0 || seen_second == 0) {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(frame)) if frame == vec![0x01, 0x01] => seen_first += 1,
                Ok(Some(frame)) if frame == vec![0x02, 0x02] => seen_second += 1,
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        assert!(seen_first > 0, "任务 1 应按间隔发送");
        assert!(seen_second > 0, "任务 2 应按间隔发送");

        // 运行中删除任务 1，任务 2 继续发送。
        manager
            .delete_periodic_task(&connection_id, &first.id)
            .await
            .expect("删除任务 1");
        while let Ok(Some(_)) = tokio::time::timeout(Duration::from_millis(60), rx.recv()).await {}
        let mut first_after = 0usize;
        let mut second_after = 0usize;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(1_500);
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(frame)) if frame == vec![0x01, 0x01] => first_after += 1,
                Ok(Some(frame)) if frame == vec![0x02, 0x02] => second_after += 1,
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        assert_eq!(first_after, 0, "已删除任务不应继续发送");
        assert!(second_after > 0, "删除一条任务不影响另一条");

        // 停止连接后全部任务停止运行，任务列表仅剩未删除任务。
        manager.stop(&connection_id).await.expect("停止连接");
        let tasks = manager.list_periodic_tasks().expect("任务列表");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, second.id);
        assert!(!tasks[0].running);
        server.abort();
    }

    #[tokio::test]
    async fn failed_periodic_task_records_error_and_stops() {
        let (manager, events, _root) = test_manager("periodic-error");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定测试服务端");
        let address = listener.local_addr().expect("读取测试地址");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("接受连接");
            let mut buffer = [0u8; 16];
            while stream.read(&mut buffer).await.unwrap_or(0) > 0 {}
        });

        let view = manager
            .create(tcp_draft(address.port()))
            .await
            .expect("创建连接");
        let connection_id = view.config.id.clone();
        manager.start(&connection_id).await.expect("启动连接");
        wait_until("连接已连接且 peer 在线", || {
            manager
                .status(&connection_id)
                .map(|status| status.state == ConnectionState::Connected)
                .unwrap_or(false)
                && manager
                    .peers(&connection_id)
                    .map(|peers| peers.len() == 1)
                    .unwrap_or(false)
        })
        .await;

        let task = manager
            .save_periodic_task(
                &connection_id,
                manual_task("", "zz", MIN_PERIODIC_INTERVAL_MS, true),
            )
            .await
            .expect("保存非法 HEX 任务");
        wait_until("任务失败状态可见", || {
            manager
                .list_periodic_tasks()
                .map(|tasks| {
                    tasks.iter().any(|item| {
                        item.id == task.id && !item.running && item.last_error.is_some()
                    })
                })
                .unwrap_or(false)
        })
        .await;
        let tasks = manager.list_periodic_tasks().expect("任务列表");
        let item = tasks.iter().find(|item| item.id == task.id).expect("任务");
        let error = item.last_error.as_ref().expect("失败原因");
        assert_eq!(error.code, ErrorCode::InvalidHex);
        assert!(events.since(0).expect("读取事件").iter().any(|event| {
            event.kind == EventKind::Error
                && event.connection_id.as_deref() == Some(connection_id.as_str())
        }));

        // 出错后不再继续发送或重复报错。
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        assert_eq!(manager.stats(&connection_id).expect("统计").tx_messages, 0);
        let tasks = manager.list_periodic_tasks().expect("任务列表");
        let item = tasks.iter().find(|item| item.id == task.id).expect("任务");
        assert!(!item.running);
        assert!(item.last_error.is_some());

        manager.stop(&connection_id).await.expect("停止连接");
        server.abort();
    }

    #[tokio::test]
    async fn legacy_periodic_send_is_migrated_on_manager_load() {
        let (store, root) = temp_store("periodic-migrate");
        let events = EventBus::with_default_capacity();
        let mut config = tcp_draft(9_900).into_config("conn_1".to_string(), 1);
        config.periodic_send = Some(PeriodicSend {
            template_id: "tick".to_string(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            enabled: false,
            values: None,
            vars: None,
            manual: None,
        });
        assert!(config.periodic_tasks.is_empty());
        store
            .save(CONNECTIONS_FILE, &vec![config.clone()])
            .expect("写入旧配置");

        let manager =
            ConnectionManager::new(JsonStore::new(&root), events, &Settings::default())
                .expect("加载管理器");
        let view = manager.get("conn_1").expect("读取连接");
        assert_eq!(view.config.periodic_tasks.len(), 1);
        assert_eq!(
            view.config.periodic_tasks[0].id,
            super::super::config::legacy_periodic_task_id("conn_1")
        );
        assert_eq!(view.config.periodic_tasks[0].template_id, "tick");
        assert_eq!(
            view.config
                .periodic_send
                .as_ref()
                .map(|periodic| periodic.template_id.as_str()),
            Some("tick")
        );
    }

    #[tokio::test]
    async fn duplicate_server_port_is_rejected_without_fake_listening() {
        let (manager, _events, _root) = test_manager("dup-server-port");
        let port = free_tcp_port();
        let draft = |name: &str| {
            let mut params = serde_json::Map::new();
            params.insert("bindAddress".to_string(), json!("0.0.0.0"));
            params.insert("port".to_string(), json!(port));
            ConnectionDraft {
                name: name.to_string(),
                protocol: "tcp_server".to_string(),
                params,
                ..ConnectionDraft::default()
            }
        };
        let first = manager.create(draft("服务端A")).await.expect("创建 A");
        manager
            .start(&first.config.id)
            .await
            .expect("启动 A");
        assert_eq!(
            manager.get(&first.config.id).unwrap().status.state,
            ConnectionState::Listening
        );

        let second = manager.create(draft("服务端B")).await.expect("创建 B");
        let error = manager
            .start(&second.config.id)
            .await
            .expect_err("同端口第二个服务端应被拒绝");
        assert_eq!(error.code, ErrorCode::PortInUse);
        assert!(error.message.contains("端口已被占用"));
        assert_ne!(
            manager.get(&second.config.id).unwrap().status.state,
            ConnectionState::Listening,
            "未绑定成功的连接不能显示监听中"
        );
        assert_eq!(
            manager.get(&first.config.id).unwrap().status.state,
            ConnectionState::Listening,
            "原监听连接不受影响"
        );
        manager.stop(&first.config.id).await.expect("停止 A");
    }

    #[tokio::test]
    async fn deleting_only_migrated_legacy_task_stays_deleted() {
        let (store, root) = temp_store("periodic-delete-legacy");
        let events = EventBus::with_default_capacity();
        let mut config = tcp_draft(9_901).into_config("conn_1".to_string(), 1);
        config.periodic_send = Some(PeriodicSend {
            template_id: "tick".to_string(),
            interval_ms: MIN_PERIODIC_INTERVAL_MS,
            enabled: false,
            values: None,
            vars: None,
            manual: None,
        });
        store
            .save(CONNECTIONS_FILE, &vec![config.clone()])
            .expect("写入旧配置");

        let manager = ConnectionManager::new(
            JsonStore::new(&root),
            events,
            &Settings::default(),
        )
        .expect("加载管理器");
        let task_id = manager
            .get("conn_1")
            .expect("读取连接")
            .config
            .periodic_tasks[0]
            .id
            .clone();
        manager
            .delete_periodic_task("conn_1", &task_id)
            .await
            .expect("删除唯一任务");

        let view = manager.get("conn_1").expect("读取连接");
        assert!(view.config.periodic_tasks.is_empty());
        assert!(view.config.periodic_send.is_none());

        let reloaded = ConnectionManager::new(
            JsonStore::new(&root),
            EventBus::with_default_capacity(),
            &Settings::default(),
        )
        .expect("重新加载管理器");
        let view = reloaded.get("conn_1").expect("读取连接");
        assert!(
            view.config.periodic_tasks.is_empty(),
            "旧 periodicSend 镜像不得让已删除的任务复活"
        );
        assert!(view.config.periodic_send.is_none());
    }
}
