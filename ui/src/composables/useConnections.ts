/**
 * 连接管理状态。
 *
 * 模块级单例：连接列表、当前选择、peer 列表与新建/编辑对话框状态。
 */
import { computed, ref } from "vue";
import { ElMessage } from "element-plus";
import {
  createConnection,
  deleteConnection,
  listConnections,
  listPeers,
  setPeriodicSend,
  startConnection,
  stopConnection,
  updateConnection,
} from "../api/commands";
import type {
  ConnectionFormInput,
  ConnectionStatus,
  ConnectionStats,
  ConnectionView,
  NwEvent,
  Peer,
  PeriodicSend,
} from "../types";
import { reportError } from "./useEvents";

const connections = ref<ConnectionView[]>([]);
const peers = ref<Peer[]>([]);
/** 最近一次 STATS 事件；连接列表刷新后用它补齐可能早于快照的统计。 */
const pendingStats = new Map<string, ConnectionStats>();
const selectedId = ref<string | null>(null);
const loading = ref(false);
const peersLoading = ref(false);
const saving = ref(false);
const dialogVisible = ref(false);
const editing = ref<ConnectionView | null>(null);

const CLOSED_TABS_STORAGE_KEY = "nw.openConnectionTabs.closed.v1";
const CONNECTION_ORDER_STORAGE_KEY = "nw.connectionOrder.v1";

/** 读取字符串列表偏好；损坏时回退为空。 */
function loadStoredStringList(key: string): string[] {
  if (typeof window === "undefined") {
    return [];
  }
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) {
      return [];
    }
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter((item): item is string => typeof item === "string");
  } catch {
    return [];
  }
}

const closedTabIds = ref<string[]>(loadStoredStringList(CLOSED_TABS_STORAGE_KEY));
const connectionOrder = ref<string[]>(
  loadStoredStringList(CONNECTION_ORDER_STORAGE_KEY),
);

/** 保存字符串列表偏好；本地存储不可用时只保留运行期状态。 */
function persistStoredStringList(key: string, values: string[]): void {
  if (typeof window === "undefined") {
    return;
  }
  try {
    window.localStorage.setItem(key, JSON.stringify(values));
  } catch {
    // 本地存储不可用时仅保留内存中的界面状态。
  }
}

function persistClosedTabs(): void {
  persistStoredStringList(CLOSED_TABS_STORAGE_KEY, closedTabIds.value);
}

function persistConnectionOrder(): void {
  persistStoredStringList(CONNECTION_ORDER_STORAGE_KEY, connectionOrder.value);
}

function markTabOpen(id: string): void {
  if (closedTabIds.value.includes(id)) {
    closedTabIds.value = closedTabIds.value.filter((item) => item !== id);
    persistClosedTabs();
  }
}

const selected = computed<ConnectionView | null>(
  () => connections.value.find((view) => view.config.id === selectedId.value) ?? null,
);

/** 合并后端连接与工作区顺序：已有项按保存顺序，新增项追加到末尾。 */
function applyConnectionOrder(list: ConnectionView[]): ConnectionView[] {
  const byId = new Map(list.map((view) => [view.config.id, view]));
  const ordered: ConnectionView[] = [];
  const seen = new Set<string>();
  for (const id of connectionOrder.value) {
    const view = byId.get(id);
    if (view && !seen.has(id)) {
      ordered.push(view);
      seen.add(id);
    }
  }
  for (const view of list) {
    if (!seen.has(view.config.id)) {
      ordered.push(view);
      seen.add(view.config.id);
    }
  }
  const nextOrder = ordered.map((view) => view.config.id);
  if (
    nextOrder.length !== connectionOrder.value.length ||
    nextOrder.some((id, index) => id !== connectionOrder.value[index])
  ) {
    connectionOrder.value = nextOrder;
    persistConnectionOrder();
  }
  return ordered;
}

/** 当前打开的连接标签（按工作区顺序）。 */
const openTabs = computed<ConnectionView[]>(() =>
  connections.value.filter(
    (view) => !closedTabIds.value.includes(view.config.id),
  ),
);

function mergeStats(
  current: ConnectionStats,
  incoming: ConnectionStats,
): ConnectionStats {
  return {
    rxBytes: Math.max(current.rxBytes, incoming.rxBytes),
    txBytes: Math.max(current.txBytes, incoming.txBytes),
    rxMessages: Math.max(current.rxMessages, incoming.rxMessages),
    txMessages: Math.max(current.txMessages, incoming.txMessages),
    uptimeMs: Math.max(current.uptimeMs, incoming.uptimeMs),
  };
}

function applyPendingStats(view: ConnectionView): void {
  const stats = pendingStats.get(view.config.id);
  if (stats) {
    view.stats = mergeStats(view.stats, stats);
  }
}

function replaceView(view: ConnectionView): void {
  applyPendingStats(view);
  const index = connections.value.findIndex(
    (item) => item.config.id === view.config.id,
  );
  if (index >= 0) {
    connections.value[index] = view;
  } else {
    connections.value.push(view);
  }
}

let inFlightRefresh: Promise<void> | null = null;

function refresh(preferredId?: string): Promise<void> {
  if (inFlightRefresh) {
    return inFlightRefresh;
  }
  inFlightRefresh = doRefresh(preferredId).finally(() => {
    inFlightRefresh = null;
  });
  return inFlightRefresh;
}

async function doRefresh(preferredId?: string): Promise<void> {
  loading.value = true;
  try {
    const list = await listConnections();
    for (const view of list) {
      applyPendingStats(view);
    }
    const orderedList = applyConnectionOrder(list);
    connections.value = orderedList;
    const present = new Set(orderedList.map((item) => item.config.id));
    if (closedTabIds.value.some((id) => !present.has(id))) {
      closedTabIds.value = closedTabIds.value.filter((id) => present.has(id));
      persistClosedTabs();
    }
    const openList = orderedList.filter(
      (item) => !closedTabIds.value.includes(item.config.id),
    );
    const wanted = preferredId ?? selectedId.value;
    if (
      !wanted ||
      !present.has(wanted) ||
      closedTabIds.value.includes(wanted)
    ) {
      selectedId.value = openList[0]?.config.id ?? null;
    }
    await refreshPeers();
  } catch (error) {
    reportError(error);
  } finally {
    loading.value = false;
  }
}

async function refreshPeers(): Promise<void> {
  const id = selectedId.value;
  if (!id) {
    peers.value = [];
    return;
  }
  peersLoading.value = true;
  try {
    peers.value = await listPeers(id);
  } catch (error) {
    peers.value = [];
    reportError(error);
  } finally {
    peersLoading.value = false;
  }
}

async function select(id: string): Promise<void> {
  markTabOpen(id);
  if (selectedId.value === id) {
    return;
  }
  selectedId.value = id;
  await refreshPeers();
}

/** 关闭连接标签：只关闭视图，不断开或删除连接；关闭当前标签自动切到相邻标签。 */
function closeTab(id: string): void {
  if (closedTabIds.value.includes(id)) {
    return;
  }
  const orderedIds = openTabs.value.map((view) => view.config.id);
  const index = orderedIds.indexOf(id);
  if (index < 0) {
    return;
  }
  closedTabIds.value = [...closedTabIds.value, id];
  persistClosedTabs();
  if (selectedId.value === id) {
    const remaining = orderedIds.filter((item) => item !== id);
    selectedId.value = remaining[index] ?? remaining[index - 1] ?? null;
    void refreshPeers();
  }
}

/** 把连接移动到目标下标，并同步保存工作区顺序。 */
function moveConnection(id: string, targetIndex: number): void {
  const currentIndex = connections.value.findIndex(
    (view) => view.config.id === id,
  );
  if (currentIndex < 0 || !Number.isInteger(targetIndex)) {
    return;
  }
  const boundedTarget = Math.max(
    0,
    Math.min(targetIndex, connections.value.length - 1),
  );
  if (boundedTarget === currentIndex) {
    return;
  }
  const nextConnections = [...connections.value];
  const [moved] = nextConnections.splice(currentIndex, 1);
  nextConnections.splice(boundedTarget, 0, moved);
  connections.value = nextConnections;
  connectionOrder.value = nextConnections.map((view) => view.config.id);
  persistConnectionOrder();
}

function openCreate(): void {
  editing.value = null;
  dialogVisible.value = true;
}

function openEdit(view: ConnectionView): void {
  editing.value = view;
  dialogVisible.value = true;
}

function closeDialog(): void {
  dialogVisible.value = false;
  editing.value = null;
}

const RUNNING_STATES = new Set([
  "CONNECTED",
  "LISTENING",
  "CONNECTING",
  "CLOSING",
]);

async function save(
  input: ConnectionFormInput,
  options?: { stopFirst?: boolean },
): Promise<boolean> {
  saving.value = true;
  try {
    const current = editing.value;
    let stopped = false;
    if (
      current &&
      options?.stopFirst &&
      RUNNING_STATES.has(current.status.state)
    ) {
      const stoppedView = await stopConnection(current.config.id);
      replaceView(stoppedView);
      stopped = true;
    }
    const view = current
      ? await updateConnection(current.config.id, input)
      : await createConnection(input);
    replaceView(view);
    markTabOpen(view.config.id);
    selectedId.value = view.config.id;
    dialogVisible.value = false;
    editing.value = null;
    await refreshPeers();
    if (stopped) {
      ElMessage.success("已停止连接并保存修改，请回到工作区重新启动");
    }
    return true;
  } catch (error) {
    reportError(error);
    return false;
  } finally {
    saving.value = false;
  }
}

async function remove(id: string): Promise<boolean> {
  try {
    await deleteConnection(id);
    pendingStats.delete(id);
    closedTabIds.value = closedTabIds.value.filter((item) => item !== id);
    persistClosedTabs();
    if (selectedId.value === id) {
      selectedId.value = null;
    }
    await refresh();
    return true;
  } catch (error) {
    reportError(error);
    return false;
  }
}

async function duplicate(view: ConnectionView): Promise<void> {
  const config = view.config;
  const input: ConnectionFormInput = {
    name: `${config.name} 副本`,
    protocol: config.protocol,
    params: JSON.parse(JSON.stringify(config.params)) as Record<string, unknown>,
    protocolPackId: config.protocolPackId,
    framing: config.framing
      ? (JSON.parse(JSON.stringify(config.framing)) as ConnectionFormInput["framing"])
      : null,
    autoReconnect: config.autoReconnect,
    reconnectDelayMs: config.reconnectDelayMs,
    aiManaged: config.aiManaged,
    vars: { ...(config.vars ?? {}) },
    periodicSend: config.periodicSend
      ? { ...config.periodicSend }
      : null,
  };
  saving.value = true;
  try {
    const created = await createConnection(input);
    replaceView(created);
    markTabOpen(created.config.id);
    selectedId.value = created.config.id;
    await refreshPeers();
    ElMessage.success(`已复制为「${created.config.name}」并选中`);
  } catch (error) {
    reportError(error);
  } finally {
    saving.value = false;
  }
}

async function start(id: string): Promise<void> {
  try {
    replaceView(await startConnection(id));
  } catch (error) {
    reportError(error);
  }
}

/** 设置或清除定时发送，并把最新连接视图写回列表。 */
async function savePeriodicSend(
  id: string,
  periodicSend: PeriodicSend | null,
): Promise<boolean> {
  try {
    replaceView(await setPeriodicSend(id, periodicSend));
    return true;
  } catch (error) {
    reportError(error);
    return false;
  }
}

/** 创建连接并选中；失败时抛给调用方。 */
async function create(input: ConnectionFormInput): Promise<ConnectionView> {
  const view = await createConnection(input);
  replaceView(view);
  markTabOpen(view.config.id);
  selectedId.value = view.config.id;
  await refreshPeers();
  return view;
}

/** 启动连接并刷新视图；失败时抛给调用方。 */
async function startNow(id: string): Promise<ConnectionView> {
  const view = await startConnection(id);
  replaceView(view);
  await refreshPeers();
  return view;
}

/** 创建后立即启动，用于快速开始与一键示例。 */
async function createAndStart(input: ConnectionFormInput): Promise<ConnectionView> {
  const created = await create(input);
  return startNow(created.config.id);
}

async function stop(id: string): Promise<void> {
  try {
    replaceView(await stopConnection(id));
  } catch (error) {
    reportError(error);
  }
}

/** 处理连接相关事件。 */
function handleEvent(event: NwEvent): void {
  const id = event.connectionId;
  const view = id
    ? connections.value.find((item) => item.config.id === id)
    : undefined;
  switch (event.kind) {
    case "CONNECTION_STATE": {
      const status = event.payload?.status as ConnectionStatus | undefined;
      if (view && status) {
        view.status = status;
      } else if (id && !view) {
        void refresh();
      }
      break;
    }
    case "PEER_LIST": {
      const list = event.payload?.peers as Peer[] | undefined;
      if (view && list && id === selectedId.value) {
        peers.value = list;
      }
      break;
    }
    case "STATS": {
      const stats = event.payload?.stats as ConnectionStats | undefined;
      if (!id || !stats) {
        break;
      }
      pendingStats.set(id, stats);
      if (view) {
        view.stats = mergeStats(view.stats, stats);
      } else {
        void refresh();
      }
      break;
    }
    default:
      break;
  }
}

/** 连接管理状态；组件可多次调用。 */
export function useConnections() {
  return {
    connections,
    peers,
    selectedId,
    selected,
    openTabs,
    loading,
    peersLoading,
    saving,
    dialogVisible,
    editing,
    refresh,
    refreshPeers,
    select,
    closeTab,
    moveConnection,
    openCreate,
    openEdit,
    closeDialog,
    save,
    remove,
    duplicate,
    start,
    stop,
    savePeriodicSend,
    create,
    startNow,
    createAndStart,
    handleEvent,
  };
}
