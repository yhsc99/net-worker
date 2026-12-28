<script setup lang="ts">
/** 消息流：搜索跳转、分页加载、清空与展开联动。 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElEmpty,
  ElInput,
  ElMessageBox,
  ElOption,
  ElSelect,
} from "element-plus";
import MessageRow from "./MessageRow.vue";
import { useConnections } from "../composables/useConnections";
import { useMessages } from "../composables/useMessages";
import type { Message, ParsedField } from "../types";

const props = defineProps<{
  connectionId: string | null;
}>();

const {
  messages,
  total,
  hasMore,
  loading,
  keyword,
  directionFilter,
  originFilter,
  commandFilter,
  hasFilter,
  activeField,
  resetFilters,
  load,
  loadOlder,
  clearAll,
  select,
  setActiveField,
  notice,
  dismissNotice,
} = useMessages();
const { selected } = useConnections();

/** 服务端连接展示来源/目标设备标签，客户端连接保持简洁。 */
const isServerConnection = computed(() =>
  ["tcp_server", "udp_server"].includes(
    selected.value?.config.protocol ?? "",
  ),
);

const searchText = ref(keyword.value);
const expandedId = ref<string | null>(null);
const jumpIndex = ref(0);
const listRef = ref<HTMLElement | null>(null);
const filtersExpanded = ref(false);
let searchTimer: number | undefined;
let commandTimer: number | undefined;
let skipNextSearchWatch = false;

/** 连续相同的定时发送（系统发出）折叠成一行，避免每秒刷屏。 */
interface StreamItem {
  key: string;
  message: Message;
  count: number;
  firstTimestamp: number;
}

const streamItems = computed<StreamItem[]>(() => {
  const items: StreamItem[] = [];
  for (const message of messages.value) {
    const last = items[items.length - 1];
    const canGroup =
      !!last &&
      last.message.direction === "TX" &&
      last.message.origin === "SYSTEM" &&
      message.direction === "TX" &&
      message.origin === "SYSTEM" &&
      message.dataHex === last.message.dataHex &&
      message.size === last.message.size &&
      message.destination === last.message.destination &&
      message.peerId === last.message.peerId;
    if (canGroup && last) {
      last.count += 1;
      last.firstTimestamp = message.timestamp;
      // 以组内最早一条的 ID 作为稳定键：新帧持续到达时展开状态不变。
      last.key = message.messageId;
      continue;
    }
    items.push({
      key: message.messageId,
      message,
      count: 1,
      firstTimestamp: message.timestamp,
    });
  }
  return items;
});

/** 顶部提示只在所属连接且尚无消息时出现，发出第一条消息后自动隐藏。 */
const visibleNotice = computed(() => {
  const current = notice.value;
  if (!current || !props.connectionId || messages.value.length > 0) {
    return "";
  }
  if (current.connectionId && current.connectionId !== props.connectionId) {
    return "";
  }
  return current.text;
});

/** 当前已生效的筛选条件数量（关键词、方向、来源、命令码）。 */
const activeFilterCount = computed(
  () =>
    [
      keyword.value.trim() !== "",
      Boolean(directionFilter.value),
      Boolean(originFilter.value),
      commandFilter.value.trim() !== "",
    ].filter(Boolean).length,
);

function onKeydown(event: KeyboardEvent): void {
  if (event.key === "Escape" && filtersExpanded.value) {
    filtersExpanded.value = false;
  }
}

function clearSearchTimer(): void {
  if (searchTimer !== undefined) {
    window.clearTimeout(searchTimer);
    searchTimer = undefined;
  }
}

function clearCommandTimer(): void {
  if (commandTimer !== undefined) {
    window.clearTimeout(commandTimer);
    commandTimer = undefined;
  }
}

/** 过滤条件变化后回到第一页并保持展开状态清空。 */
function applyFilters(): void {
  jumpIndex.value = 0;
  expandedId.value = null;
  void load(props.connectionId);
}

/** 方向、来源下拉变化立即刷新。 */
function onSelectFilterChange(): void {
  applyFilters();
}

/** 命令码输入防抖刷新，避免每敲一个字符都请求后端。 */
function onCommandInput(): void {
  clearCommandTimer();
  commandTimer = window.setTimeout(() => {
    commandTimer = undefined;
    applyFilters();
  }, 300);
}

/** 一次清空关键词、方向、来源与命令码。 */
function onResetFilters(): void {
  clearSearchTimer();
  clearCommandTimer();
  if (searchText.value !== "") {
    skipNextSearchWatch = true;
    searchText.value = "";
  }
  resetFilters();
  applyFilters();
}

function onToggle(key: string, messageId: string): void {
  const next = expandedId.value === key ? null : key;
  expandedId.value = next;
  select(next ? messageId : null);
  setActiveField(null);
}

function onSelectField(field: ParsedField): void {
  setActiveField(field);
}

function scrollToMessage(messageId: string): void {
  void nextTick(() => {
    const element = listRef.value?.querySelector<HTMLElement>(
      `[data-message-id="${messageId}"]`,
    );
    element?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  });
}

function jump(delta: number): void {
  const list = streamItems.value;
  if (list.length === 0) {
    return;
  }
  const next = (jumpIndex.value + delta + list.length) % list.length;
  jumpIndex.value = next;
  const message = list[next].message;
  expandedId.value = list[next].key;
  select(message.messageId);
  setActiveField(null);
  scrollToMessage(message.messageId);
}

async function onLoadOlder(): Promise<void> {
  await loadOlder();
}

async function onClear(): Promise<void> {
  try {
    await ElMessageBox.confirm("确定清空当前连接的全部消息吗？", "清空消息", {
      type: "warning",
      confirmButtonText: "清空",
      cancelButtonText: "取消",
    });
  } catch {
    return;
  }
  await clearAll();
  expandedId.value = null;
}

watch(
  () => props.connectionId,
  async (connectionId) => {
    clearSearchTimer();
    clearCommandTimer();
    if (searchText.value !== "") {
      skipNextSearchWatch = true;
      searchText.value = "";
    }
    resetFilters();
    expandedId.value = null;
    jumpIndex.value = 0;
    await load(connectionId);
  },
  { immediate: true },
);

watch(searchText, (value) => {
  if (skipNextSearchWatch) {
    skipNextSearchWatch = false;
    return;
  }
  clearSearchTimer();
  searchTimer = window.setTimeout(() => {
    searchTimer = undefined;
    keyword.value = value.trim();
    applyFilters();
  }, 300);
});

onMounted(() => {
  window.addEventListener("keydown", onKeydown);
});

onUnmounted(() => {
  clearSearchTimer();
  clearCommandTimer();
  window.removeEventListener("keydown", onKeydown);
});
</script>

<template>
  <section class="message-stream">
    <header class="message-stream__toolbar">
      <ElButton
        size="small"
        :plain="!filtersExpanded && activeFilterCount === 0"
        :class="{
          'message-stream__filter-toggle--active':
            !filtersExpanded && activeFilterCount > 0,
        }"
        @click="filtersExpanded = !filtersExpanded"
      >
        {{
          filtersExpanded
            ? "收起筛选"
            : activeFilterCount > 0
              ? `搜索筛选（已生效 ${activeFilterCount} 项）`
              : "搜索筛选"
        }}
      </ElButton>
      <ElButton
        v-if="!filtersExpanded && activeFilterCount > 0"
        size="small"
        @click="onResetFilters"
      >
        清除筛选
      </ElButton>
      <ElButton size="small" :disabled="messages.length === 0" @click="jump(-1)">
        上一条
      </ElButton>
      <ElButton size="small" :disabled="messages.length === 0" @click="jump(1)">
        下一条
      </ElButton>
      <span class="message-stream__count">
        匹配 {{ total }} 条 · 已加载 {{ messages.length }} 条
      </span>
      <span class="message-stream__spacer" />
      <ElButton size="small" :disabled="!hasMore" :loading="loading" @click="onLoadOlder">
        加载更早
      </ElButton>
      <ElButton size="small" type="danger" plain @click="onClear">清空</ElButton>
    </header>

    <div v-if="filtersExpanded" class="message-stream__filters">
      <ElInput
        v-model="searchText"
        class="message-stream__search"
        size="small"
        placeholder="搜索 HEX / 文本 / 命令名"
        title="HEX 支持空格或冒号分隔（如 0f 00 99）；文本与命令名按原文匹配"
        clearable
      />
      <ElSelect
        v-model="directionFilter"
        size="small"
        class="filter-select"
        placeholder="全部方向"
        clearable
        @change="onSelectFilterChange"
      >
        <ElOption label="接收 RX" value="RX" />
        <ElOption label="发送 TX" value="TX" />
        <ElOption label="系统 SYSTEM" value="SYSTEM" />
      </ElSelect>
      <ElSelect
        v-model="originFilter"
        size="small"
        class="filter-select"
        placeholder="全部来源"
        title="本端规则发出＝本端规则自动回复；系统记录＝接收的系统帧与定时发送"
        clearable
        @change="onSelectFilterChange"
      >
        <ElOption label="人工发送" value="MANUAL" />
        <ElOption label="本端规则发出" value="RULE" />
        <ElOption label="AI 发起" value="AI" />
        <ElOption label="系统记录" value="SYSTEM" />
      </ElSelect>
      <ElInput
        v-model="commandFilter"
        size="small"
        class="filter-command"
        placeholder="命令码：102 或 0x66（精确匹配）"
        clearable
        @input="onCommandInput"
        @clear="onCommandInput"
        @keyup.enter="clearCommandTimer(); applyFilters()"
      />
      <ElButton size="small" :disabled="!hasFilter" @click="onResetFilters">
        重置筛选
      </ElButton>
      <span class="message-stream__filter-hint">同时过滤历史与实时消息</span>
    </div>

    <div ref="listRef" class="message-stream__list">
      <ElAlert
        v-if="visibleNotice"
        class="message-stream__notice"
        :title="visibleNotice"
        type="success"
        show-icon
        closable
        @close="dismissNotice"
      />
      <ElEmpty
        v-if="!connectionId"
        description="请选择左侧连接"
        :image-size="80"
      />
      <ElEmpty
        v-else-if="!loading && messages.length === 0"
        :description="hasFilter ? '没有匹配的消息' : '暂无消息，发送或等待接收'"
        :image-size="80"
      />
      <MessageRow
        v-for="item in streamItems"
        :key="item.key"
        :message="item.message"
        :show-route="isServerConnection"
        :group-count="item.count"
        :group-first-timestamp="item.firstTimestamp"
        :expanded="expandedId === item.key"
        :active-field="expandedId === item.key ? activeField : null"
        @toggle="onToggle(item.key, item.message.messageId)"
        @select-field="onSelectField"
      />
      <div v-if="messages.length > 0" class="message-stream__footer">
        <span v-if="hasMore">已加载 {{ messages.length }} / {{ total }} 条，可继续加载更早消息</span>
        <span v-else>已加载全部 {{ total }} 条消息（最新在上）</span>
      </div>
    </div>
  </section>
</template>

<style scoped>
.message-stream {
  display: flex;
  flex-direction: column;
  flex: 1 1 auto;
  min-width: 0;
  height: 100%;
  min-height: 0;
}

.message-stream__toolbar {
  flex: none;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 8px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--nw-border);
  background: var(--nw-bg-surface);
}

.message-stream__search {
  flex: 0 1 240px;
  min-width: 120px;
}

.message-stream__filter-toggle--active {
  color: var(--nw-color-warning);
  border-color: #f0d39b;
}

.message-stream__filters {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  border-bottom: 1px solid var(--nw-border);
  background: var(--nw-bg-surface);
}

.filter-select {
  width: 120px;
  flex: none;
}

.filter-command {
  width: 200px;
  flex: none;
}

.message-stream__filter-hint {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: right;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.message-stream__count {
  font-size: 12px;
  color: var(--nw-text-secondary);
  white-space: nowrap;
}

.message-stream__spacer {
  flex: 1;
}

.message-stream__list {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 10px 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.message-stream__footer {
  flex: none;
  padding: 6px 2px;
  text-align: center;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.message-stream__notice {
  flex: none;
  margin: 0;
}
</style>
