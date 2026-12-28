<script setup lang="ts">
/** 顶部连接标签：可滚动、可从溢出下拉切换，并可只关闭标签不断开连接。 */
import { nextTick, ref, watch } from "vue";
import {
  ElDropdown,
  ElDropdownItem,
  ElDropdownMenu,
} from "element-plus";
import { useConnections } from "../composables/useConnections";
import type { ConnectionState } from "../types";

const { connections, openTabs, selectedId, select, closeTab } = useConnections();

const scrollRef = ref<HTMLElement | null>(null);

const STATE_LABELS: Record<ConnectionState, string> = {
  IDLE: "空闲",
  CONNECTING: "连接中",
  CONNECTED: "已连接",
  LISTENING: "监听中",
  FAILED: "失败",
  CLOSING: "关闭中",
  CLOSED: "已关闭",
};

function stateLabel(state: ConnectionState): string {
  return STATE_LABELS[state] ?? state;
}

function onWheel(event: WheelEvent): void {
  const el = scrollRef.value;
  if (!el || el.scrollWidth <= el.clientWidth) {
    return;
  }
  if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
    el.scrollLeft += event.deltaY;
    event.preventDefault();
  }
}

function onCommand(command: string | number | object): void {
  if (typeof command === "string") {
    void select(command);
  }
}

watch(
  [selectedId, () => openTabs.value.length],
  async ([id]) => {
    await nextTick();
    if (!id) {
      return;
    }
    const target = scrollRef.value?.querySelector<HTMLElement>(
      `[data-tab-id="${id}"]`,
    );
    target?.scrollIntoView({ block: "nearest", inline: "nearest" });
  },
  { immediate: true },
);
</script>

<template>
  <div class="connection-tabs">
    <div ref="scrollRef" class="connection-tabs__scroll" @wheel="onWheel">
      <div v-if="openTabs.length === 0" class="connection-tabs__empty">
        {{
          connections.length === 0
            ? "未选择连接"
            : "暂无打开的标签，请从左侧选择连接"
        }}
      </div>
      <div v-else class="connection-tabs__items">
        <div
          v-for="view in openTabs"
          :key="view.config.id"
          class="connection-tab"
          :class="{ 'connection-tab--active': view.config.id === selectedId }"
          :data-tab-id="view.config.id"
          role="button"
          tabindex="0"
          @click="select(view.config.id)"
          @keydown.enter.prevent="select(view.config.id)"
        >
          <span class="connection-tab__name" :title="view.config.name">
            {{ view.config.name }}
          </span>
          <span
            class="connection-tab__state"
            :class="{
              'connection-tab__state--ok':
                view.status.state === 'CONNECTED' ||
                view.status.state === 'LISTENING',
            }"
          >
            {{ stateLabel(view.status.state) }}
          </span>
          <button
            type="button"
            class="connection-tab__close"
            title="关闭标签（不断开连接）"
            aria-label="关闭标签"
            @click.stop="closeTab(view.config.id)"
          >
            ×
          </button>
        </div>
      </div>
    </div>
    <ElDropdown
      v-if="openTabs.length > 0"
      trigger="click"
      class="connection-tabs__overflow"
      @command="onCommand"
    >
      <button
        type="button"
        class="connection-tabs__overflow-btn"
        title="查看全部已打开的标签并切换"
      >
        全部（{{ openTabs.length }}）
      </button>
      <template #dropdown>
        <ElDropdownMenu>
          <ElDropdownItem
            v-for="view in openTabs"
            :key="view.config.id"
            :command="view.config.id"
            :disabled="view.config.id === selectedId"
          >
            {{ view.config.name }}
          </ElDropdownItem>
        </ElDropdownMenu>
      </template>
    </ElDropdown>
  </div>
</template>

<style scoped>
.connection-tabs {
  flex: none;
  border-bottom: 1px solid var(--nw-border);
  background: var(--nw-bg-surface);
  height: 42px;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 8px;
  min-width: 0;
}

.connection-tabs__scroll {
  flex: 1;
  min-width: 0;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: thin;
}

.connection-tabs__scroll::-webkit-scrollbar {
  height: 6px;
}

.connection-tabs__scroll::-webkit-scrollbar-thumb {
  background: #d7dde8;
  border-radius: 999px;
}

.connection-tabs__empty {
  color: var(--nw-text-disabled);
  font-size: 13px;
  padding: 0 8px;
  line-height: 40px;
  white-space: nowrap;
}

.connection-tabs__items {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 4px;
  white-space: nowrap;
  width: max-content;
}

.connection-tab {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  max-width: 180px;
  height: 30px;
  padding: 0 6px 0 10px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 13px;
  cursor: pointer;
  flex: none;
}

.connection-tab:hover {
  background: #f3f6fb;
}

.connection-tab:focus-visible {
  outline: 2px solid var(--nw-color-primary);
  outline-offset: 1px;
}

.connection-tab--active {
  border-color: var(--nw-border);
  background: var(--nw-bg-surface);
  color: var(--nw-text-primary);
  box-shadow: 0 1px 2px rgb(15 23 42 / 8%);
}

.connection-tab__name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.connection-tab__state {
  flex: none;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.connection-tab__state--ok {
  color: var(--nw-color-success);
}

.connection-tab__close {
  flex: none;
  width: 18px;
  height: 18px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--nw-text-disabled);
  font-size: 14px;
  line-height: 18px;
  cursor: pointer;
}

.connection-tab__close:hover {
  background: #e8edf5;
  color: var(--nw-color-danger);
}

.connection-tabs__overflow {
  flex: none;
}

.connection-tabs__overflow-btn {
  height: 26px;
  padding: 0 8px;
  border: 1px solid var(--nw-border);
  border-radius: 5px;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 12px;
  cursor: pointer;
  white-space: nowrap;
}

.connection-tabs__overflow-btn:hover {
  background: #f3f6fb;
  color: var(--nw-text-primary);
}
</style>
