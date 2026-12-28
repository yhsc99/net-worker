<script setup lang="ts">
/** 左侧连接列表：选择、启停、新建与拖动排序入口。 */
import { computed, ref } from "vue";
import { ElButton, ElEmpty, ElScrollbar } from "element-plus";
import { useConnections } from "../composables/useConnections";
import type {
  ConnectionState,
  ConnectionView,
  DisconnectReason,
} from "../types";

const {
  connections,
  selectedId,
  loading,
  openCreate,
  select,
  start,
  stop,
  moveConnection,
} = useConnections();

type DropPlacement = "before" | "after";

interface ConnectionDropTarget {
  id: string;
  placement: DropPlacement;
  targetIndex: number;
}

const DRAG_SCROLL_EDGE_PX = 44;
const DRAG_SCROLL_STEP_PX = 18;
const DRAG_IMAGE_OFFSET_X = 24;
const DRAG_IMAGE_OFFSET_Y = 24;

const draggingId = ref<string | null>(null);
const dropTarget = ref<ConnectionDropTarget | null>(null);
const canReorder = computed(() => connections.value.length > 1);

const PROTOCOL_LABELS: Record<string, string> = {
  tcp_client: "TCP 客户端",
  tcp_server: "TCP 服务端",
  udp_client: "UDP 客户端",
  udp_server: "UDP 服务端",
};

const STATE_LABELS: Record<ConnectionState, string> = {
  IDLE: "空闲",
  CONNECTING: "连接中",
  CONNECTED: "已连接",
  LISTENING: "监听中",
  FAILED: "失败",
  CLOSING: "关闭中",
  CLOSED: "已关闭",
};

const DISCONNECT_LABELS: Record<DisconnectReason, string> = {
  LOCAL_CLOSE: "本端关闭",
  REMOTE_CLOSE: "对端关闭",
  SEND_FAILED: "发送失败",
  CONNECT_FAILED: "连接失败",
};

function stateLabel(state: ConnectionState): string {
  return STATE_LABELS[state] ?? state;
}

/** 最近断开摘要：原因 + 时间，方便不点开详情也能一眼看出怎么断的。 */
function disconnectText(view: ConnectionView): string {
  const { disconnectReason, lastDisconnectedAt } = view.status;
  if (!disconnectReason && !lastDisconnectedAt) {
    return "";
  }
  const reason = disconnectReason
    ? DISCONNECT_LABELS[disconnectReason] ?? disconnectReason
    : "未知原因";
  if (!lastDisconnectedAt) {
    return reason;
  }
  return `${reason} · ${new Date(lastDisconnectedAt).toLocaleString("zh-CN")}`;
}

function stateClass(state: ConnectionState): string {
  return `state-dot state-dot--${state.toLowerCase()}`;
}

function canStart(state: ConnectionState): boolean {
  return state === "IDLE" || state === "CLOSED" || state === "FAILED";
}

function addressOf(view: ConnectionView): string {
  const params = view.config.params;
  const host = params.host ?? params.bindAddress ?? "";
  const port = params.port ?? "";
  if (!host && !port) {
    return "未配置地址";
  }
  return `${String(host)}:${String(port)}`;
}

function clearDragState(): void {
  draggingId.value = null;
  dropTarget.value = null;
}

function resolveDropIndex(
  sourceIndex: number,
  targetIndex: number,
  placement: DropPlacement,
): number {
  if (placement === "before") {
    return sourceIndex < targetIndex ? targetIndex - 1 : targetIndex;
  }
  return sourceIndex < targetIndex ? targetIndex : targetIndex + 1;
}

function resolveDropTarget(
  event: DragEvent,
  list: HTMLElement,
): ConnectionDropTarget | null {
  const sourceId = draggingId.value;
  if (!sourceId) {
    return null;
  }
  const items = Array.from(
    list.querySelectorAll<HTMLElement>(":scope > [data-connection-id]"),
  );
  let targetElement: HTMLElement | undefined;
  let placement: DropPlacement = "before";
  for (const item of items) {
    const bounds = item.getBoundingClientRect();
    if (event.clientY < bounds.top + bounds.height / 2) {
      targetElement = item;
      break;
    }
  }
  if (!targetElement) {
    targetElement = items[items.length - 1];
    placement = "after";
  }
  const targetId = targetElement?.dataset.connectionId;
  if (!targetId) {
    return null;
  }
  const sourceIndex = connections.value.findIndex(
    (view) => view.config.id === sourceId,
  );
  const targetListIndex = connections.value.findIndex(
    (view) => view.config.id === targetId,
  );
  if (sourceIndex < 0 || targetListIndex < 0) {
    return null;
  }
  const targetIndex = resolveDropIndex(
    sourceIndex,
    targetListIndex,
    placement,
  );
  if (targetIndex === sourceIndex) {
    return null;
  }
  return { id: targetId, placement, targetIndex };
}

function scrollListDuringDrag(event: DragEvent, list: HTMLElement): void {
  const scroller = list.closest<HTMLElement>(".el-scrollbar__wrap");
  if (!scroller) {
    return;
  }
  const bounds = scroller.getBoundingClientRect();
  if (event.clientY < bounds.top + DRAG_SCROLL_EDGE_PX) {
    scroller.scrollTop -= DRAG_SCROLL_STEP_PX;
  } else if (event.clientY > bounds.bottom - DRAG_SCROLL_EDGE_PX) {
    scroller.scrollTop += DRAG_SCROLL_STEP_PX;
  }
}

function onDragStart(event: DragEvent, id: string): void {
  if (!canReorder.value) {
    event.preventDefault();
    return;
  }
  draggingId.value = id;
  dropTarget.value = null;
  const transfer = event.dataTransfer;
  if (!transfer) {
    return;
  }
  transfer.effectAllowed = "move";
  transfer.setData("text/plain", id);
  const item = (event.currentTarget as HTMLElement).closest<HTMLElement>(
    "[data-connection-id]",
  );
  if (item) {
    transfer.setDragImage(
      item,
      DRAG_IMAGE_OFFSET_X,
      DRAG_IMAGE_OFFSET_Y,
    );
  }
}

function onListDragOver(event: DragEvent): void {
  if (!draggingId.value) {
    return;
  }
  const list = event.currentTarget as HTMLElement;
  if (event.dataTransfer) {
    event.dataTransfer.dropEffect = "move";
  }
  scrollListDuringDrag(event, list);
  dropTarget.value = resolveDropTarget(event, list);
}

function onListDragLeave(event: DragEvent): void {
  const list = event.currentTarget as HTMLElement;
  const related = event.relatedTarget;
  if (related instanceof Node && list.contains(related)) {
    return;
  }
  dropTarget.value = null;
}

function onListDrop(event: DragEvent): void {
  const sourceId = draggingId.value;
  if (!sourceId) {
    return;
  }
  const list = event.currentTarget as HTMLElement;
  const target = resolveDropTarget(event, list);
  clearDragState();
  if (target) {
    moveConnection(sourceId, target.targetIndex);
  }
}

function onDragEnd(): void {
  clearDragState();
}
</script>

<template>
  <section class="connection-list">
    <header class="connection-list__header">
      <span class="connection-list__title">连接</span>
      <ElButton size="small" type="primary" @click="openCreate">新建</ElButton>
    </header>

    <ElScrollbar class="connection-list__body">
      <ElEmpty
        v-if="!loading && connections.length === 0"
        description="暂无连接"
        :image-size="64"
      />
      <ul
        v-else
        class="connection-list__items"
        @dragover.prevent="onListDragOver"
        @dragleave="onListDragLeave"
        @drop.prevent="onListDrop"
      >
        <li
          v-for="(view, index) in connections"
          :key="view.config.id"
          class="connection-item"
          :class="{
            'connection-item--active': view.config.id === selectedId,
            'connection-item--dragging': draggingId === view.config.id,
            'connection-item--drop-before':
              dropTarget?.id === view.config.id &&
              dropTarget.placement === 'before',
            'connection-item--drop-after':
              dropTarget?.id === view.config.id &&
              dropTarget.placement === 'after',
          }"
          :data-connection-id="view.config.id"
          @click="select(view.config.id)"
        >
          <span
            class="connection-item__drag-handle"
            draggable="true"
            role="img"
            aria-label="拖动调整连接顺序"
            title="拖动调整顺序"
            @dragstart="onDragStart($event, view.config.id)"
            @dragend="onDragEnd"
            @click.stop
          >
            <svg viewBox="0 0 10 16" aria-hidden="true">
              <circle cx="3" cy="3" r="1.25" />
              <circle cx="7" cy="3" r="1.25" />
              <circle cx="3" cy="8" r="1.25" />
              <circle cx="7" cy="8" r="1.25" />
              <circle cx="3" cy="13" r="1.25" />
              <circle cx="7" cy="13" r="1.25" />
            </svg>
          </span>
          <div class="connection-item__row connection-item__row--top">
            <span :class="stateClass(view.status.state)" />
            <span class="connection-item__name" :title="view.config.name">
              {{ view.config.name }}
            </span>
            <span class="connection-item__state">
              {{ stateLabel(view.status.state) }}
            </span>
          </div>
          <div class="connection-item__row connection-item__row--bottom">
            <div class="connection-item__meta">
              <span class="connection-item__protocol">
                {{ PROTOCOL_LABELS[view.config.protocol] ?? view.config.protocol }}
              </span>
              <span class="connection-item__address" :title="addressOf(view)">
                {{ addressOf(view) }}
              </span>
            </div>
            <div class="connection-item__controls" @click.stop>
              <div
                v-if="canReorder"
                class="connection-item__order"
                role="group"
                :aria-label="`调整「${view.config.name}」顺序`"
              >
                <button
                  type="button"
                  class="connection-item__order-btn"
                  :disabled="index === 0"
                  :title="index === 0 ? '已在最上方' : '上移'"
                  :aria-label="`上移连接 ${view.config.name}`"
                  @click="moveConnection(view.config.id, index - 1)"
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M4 10l4-4 4 4" />
                  </svg>
                </button>
                <button
                  type="button"
                  class="connection-item__order-btn"
                  :disabled="index === connections.length - 1"
                  :title="
                    index === connections.length - 1 ? '已在最下方' : '下移'
                  "
                  :aria-label="`下移连接 ${view.config.name}`"
                  @click="moveConnection(view.config.id, index + 1)"
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path d="M4 6l4 4 4-4" />
                  </svg>
                </button>
              </div>
              <div class="connection-item__actions">
                <ElButton
                  v-if="canStart(view.status.state)"
                  size="small"
                  text
                  type="primary"
                  @click="start(view.config.id)"
                >
                  启动
                </ElButton>
                <ElButton
                  v-else
                  size="small"
                  text
                  type="danger"
                  @click="stop(view.config.id)"
                >
                  停止
                </ElButton>
              </div>
            </div>
          </div>
          <div
            v-if="disconnectText(view)"
            class="connection-item__disconnect"
            :title="disconnectText(view)"
          >
            最近断开：{{ disconnectText(view) }}
          </div>
        </li>
      </ul>
    </ElScrollbar>
  </section>
</template>

<style scoped>
.connection-list {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--nw-bg-surface);
  border-right: 1px solid var(--nw-border);
}

.connection-list__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 12px 12px 8px;
  border-bottom: 1px solid var(--nw-border);
}

.connection-list__title {
  font-size: 14px;
  font-weight: 600;
}

.connection-list__body {
  flex: 1;
  min-height: 0;
}

.connection-list__items {
  list-style: none;
  margin: 0;
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.connection-item {
  position: relative;
  border: 1px solid transparent;
  border-radius: 8px;
  padding: 8px 10px 8px 28px;
  cursor: pointer;
  transition:
    background 0.15s ease,
    border-color 0.15s ease,
    opacity 0.15s ease;
}

.connection-item:hover {
  background: #f3f6fb;
}

.connection-item--active {
  border-color: var(--nw-color-primary);
  background: #eff5fe;
}

.connection-item--dragging {
  opacity: 0.42;
  background: #f7f9fc;
}

.connection-item--drop-before::before,
.connection-item--drop-after::after {
  content: "";
  position: absolute;
  left: 7px;
  right: 7px;
  height: 2px;
  border-radius: 999px;
  background: var(--nw-color-primary);
  box-shadow: 0 0 0 3px rgb(37 99 235 / 12%);
  pointer-events: none;
  z-index: 1;
}

.connection-item--drop-before::before {
  top: -4px;
}

.connection-item--drop-after::after {
  bottom: -4px;
}

.connection-item__drag-handle {
  position: absolute;
  top: 50%;
  left: 5px;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  height: 38px;
  border-radius: 5px;
  color: #7f8a99;
  cursor: grab;
  transform: translateY(-50%);
  transition:
    color 0.15s ease,
    background 0.15s ease;
  user-select: none;
}

.connection-item__drag-handle:hover {
  color: var(--nw-color-primary);
  background: rgb(37 99 235 / 8%);
}

.connection-item__drag-handle:active,
.connection-item--dragging .connection-item__drag-handle {
  cursor: grabbing;
}

.connection-item__drag-handle svg {
  width: 10px;
  height: 16px;
  fill: currentColor;
  pointer-events: none;
}

.connection-item__row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.connection-item__row--bottom {
  gap: 8px;
  margin-top: 4px;
  padding-left: 14px;
}

.connection-item__name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 500;
}

.connection-item__state {
  flex: none;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.connection-item__meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 2px 6px;
  flex: 1;
  min-width: 0;
  overflow: visible;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.connection-item__protocol {
  flex: none;
}

.connection-item__address {
  flex: 0 0 auto;
  max-width: 100%;
  white-space: normal;
  overflow-wrap: anywhere;
}

.connection-item__disconnect {
  margin-top: 3px;
  padding-left: 14px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.connection-item__controls {
  display: flex;
  align-items: center;
  gap: 4px;
  flex: none;
  margin-left: auto;
}

.connection-item__order {
  display: flex;
  align-items: center;
  gap: 1px;
}

.connection-item__order-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: #7f8a99;
  cursor: pointer;
  transition:
    color 0.15s ease,
    background 0.15s ease;
}

.connection-item__order-btn svg {
  width: 13px;
  height: 13px;
  fill: none;
  stroke: currentColor;
  stroke-linecap: round;
  stroke-linejoin: round;
  stroke-width: 1.8;
}

.connection-item:hover .connection-item__order-btn:not(:disabled),
.connection-item--active .connection-item__order-btn:not(:disabled) {
  color: var(--nw-text-secondary);
}

.connection-item__order-btn:hover:not(:disabled) {
  color: var(--nw-color-primary);
  background: rgb(37 99 235 / 8%);
}

.connection-item__order-btn:focus-visible {
  outline: 2px solid var(--nw-color-primary);
  outline-offset: 1px;
}

.connection-item__order-btn:disabled {
  opacity: 0.28;
  cursor: default;
}

.connection-item__actions {
  opacity: 0;
  transition: opacity 0.15s ease;
}

.connection-item:hover .connection-item__actions,
.connection-item--active .connection-item__actions,
.connection-item:focus-within .connection-item__actions {
  opacity: 1;
}

.state-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex: none;
  background: var(--nw-text-disabled);
}

.state-dot--connected,
.state-dot--listening {
  background: var(--nw-color-success);
}

.state-dot--connecting {
  background: var(--nw-color-warning);
}

.state-dot--failed {
  background: var(--nw-color-danger);
}

.state-dot--closing,
.state-dot--closed {
  background: var(--nw-text-disabled);
}
</style>
