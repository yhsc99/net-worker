<script setup lang="ts">
/**
 * 应用外壳：五区工作区 + 协议包 / 设置视图切换。
 *
 * 左连接列表、上连接标签、中消息流、右连接信息与 peer、底发送区。
 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { ElEmpty, ElTag } from "element-plus";
import ConnectionList from "./components/ConnectionList.vue";
import ConnectionTabs from "./components/ConnectionTabs.vue";
import ConnectionInfo from "./components/ConnectionInfo.vue";
import ConnectionDialog from "./components/ConnectionDialog.vue";
import ErrorNotice from "./components/ErrorNotice.vue";
import MessageStream from "./components/MessageStream.vue";
import PeerPanel from "./components/PeerPanel.vue";
import QuickStart from "./components/QuickStart.vue";
import SendPanel from "./components/SendPanel.vue";
import SplitHandle from "./components/SplitHandle.vue";
import PacksView from "./views/PacksView.vue";
import SettingsView from "./views/SettingsView.vue";
import { VIEW_LABELS, useRouter, type AppView } from "./router";
import { listPacks, isTauriRuntime } from "./api/commands";
import { onDataChanged, onNwEvent, type DataChangedPayload } from "./api/events";
import { useConnections } from "./composables/useConnections";
import { useEvents } from "./composables/useEvents";
import { useMessages } from "./composables/useMessages";
import { usePacks } from "./composables/usePacks";
import { useWorkspaceLayout } from "./composables/useWorkspaceLayout";
import { refreshAlgorithmOptions } from "./wizard/algorithms";
import type {
  BootstrapInfo,
  ConnectionFormInput,
  NwEvent,
  PackSummary,
} from "./types";

const bootstrap = (window as Window & { __NW_BOOTSTRAP__?: BootstrapInfo })
  .__NW_BOOTSTRAP__;

const {
  connections,
  dialogVisible,
  editing,
  saving,
  selectedId,
  selected,
  openTabs,
  peers,
  refresh,
  save,
  handleEvent: handleConnectionEvent,
} = useConnections();
const events = useEvents();
const messages = useMessages();
const { refreshFromEvent: refreshPacksFromEvent } = usePacks();
const { currentView, navigate: switchView } = useRouter();
const packsViewRef = ref<{ confirmLeave: () => Promise<boolean> } | null>(null);
const {
  layout,
  clampToViewport,
  setLeftWidth,
  setRightWidth,
  setSendHeight,
  togglePanel,
  resetLeftWidth,
  resetRightWidth,
  resetSendHeight,
} = useWorkspaceLayout();

let leftStartWidth = 0;
let rightStartWidth = 0;
let sendStartHeight = 0;

function beginLeftDrag(): void {
  leftStartWidth = layout.value.leftWidth;
}

function onLeftDrag(dx: number): void {
  setLeftWidth(leftStartWidth + dx);
}

function beginRightDrag(): void {
  rightStartWidth = layout.value.rightWidth;
}

function onRightDrag(dx: number): void {
  setRightWidth(rightStartWidth - dx);
}

function beginSendDrag(): void {
  sendStartHeight = layout.value.sendHeight;
}

function onSendDrag(_dx: number, dy: number): void {
  setSendHeight(sendStartHeight - dy);
}

function handleWindowResize(): void {
  clampToViewport();
}

function resetLayoutSizes(): void {
  resetLeftWidth();
  resetRightWidth();
  resetSendHeight();
}

async function navigate(view: AppView): Promise<void> {
  if (view === currentView.value) {
    return;
  }
  if (currentView.value === "packs" && packsViewRef.value) {
    const allowed = await packsViewRef.value.confirmLeave();
    if (!allowed) {
      return;
    }
  }
  switchView(view);
}

const views: AppView[] = ["workspace", "packs", "settings"];

const packs = ref<PackSummary[]>([]);
const hasConnections = computed(() => connections.value.length > 0);
const appVersion = computed(() => bootstrap?.appVersion ?? "0.1.0");
const mcpPort = computed(() => bootstrap?.mcpPort ?? 17890);

async function loadPacks(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  try {
    packs.value = await listPacks();
  } catch (error) {
    events.reportError(error);
  }
}

function handleEvent(event: NwEvent): void {
  handleConnectionEvent(event);
  messages.handleEvent(event);
  if (event.kind === "PACK_CHANGED") {
    void loadPacks();
  }
}

/** 待刷新的数据类别；多个 MCP 写入合并成一次刷新。 */
const pendingCategories = new Set<DataChangedPayload["category"]>();
let dataTimer: number | undefined;

function scheduleDataRefresh(): void {
  if (dataTimer !== undefined) {
    window.clearTimeout(dataTimer);
  }
  dataTimer = window.setTimeout(() => {
    dataTimer = undefined;
    const categories = [...pendingCategories];
    pendingCategories.clear();
    for (const category of categories) {
      if (category === "packs") {
        void Promise.all([loadPacks(), refreshPacksFromEvent()]);
      } else if (category === "connections") {
        void refresh();
      } else if (category === "algorithms") {
        void refreshAlgorithmOptions().catch((error) => events.reportError(error));
      }
    }
  }, 80);
}

/** 只处理外部（MCP）写入；界面自身写入已由各操作就地刷新。 */
function handleDataChanged(payload: DataChangedPayload): void {
  if (payload.source !== "mcp") {
    return;
  }
  pendingCategories.add(payload.category);
  scheduleDataRefresh();
}

async function submitConnection(
  input: ConnectionFormInput,
  options?: { stopFirst?: boolean },
): Promise<void> {
  await save(input, options);
}

const stopListening = onNwEvent(handleEvent);
const stopDataListening = onDataChanged(handleDataChanged);

watch(currentView, (view) => {
  if (view === "workspace") {
    void loadPacks();
  }
});

onMounted(async () => {
  clampToViewport();
  window.addEventListener("resize", handleWindowResize);
  if (!isTauriRuntime()) {
    return;
  }
  events.start();
  try {
    await refreshAlgorithmOptions();
  } catch (error) {
    events.reportError(error);
  }
  await refresh();
  await loadPacks();
});

onUnmounted(() => {
  stopListening();
  stopDataListening();
  window.removeEventListener("resize", handleWindowResize);
  if (dataTimer !== undefined) {
    window.clearTimeout(dataTimer);
  }
});
</script>

<template>
  <div class="nw-app">
    <header class="nw-topbar">
      <div class="nw-topbar__brand">
        <span class="nw-topbar__title">net-worker</span>
        <ElTag size="small" type="info">v{{ appVersion }}</ElTag>
      </div>
      <nav class="nw-nav">
        <button
          v-for="view in views"
          :key="view"
          type="button"
          class="nw-nav__item"
          :class="{ 'nw-nav__item--active': currentView === view }"
          @click="navigate(view)"
        >
          {{ VIEW_LABELS[view] }}
        </button>
      </nav>
      <div class="nw-topbar__meta">
        <div v-if="currentView === 'workspace'" class="nw-layout-toggles">
          <button
            type="button"
            class="nw-layout-toggle"
            :class="{ 'nw-layout-toggle--active': layout.leftVisible }"
            :title="layout.leftVisible ? '隐藏连接栏' : '显示连接栏'"
            @click="togglePanel('left')"
          >
            连接栏
          </button>
          <button
            type="button"
            class="nw-layout-toggle"
            :class="{ 'nw-layout-toggle--active': layout.rightVisible }"
            :title="layout.rightVisible ? '隐藏详情栏' : '显示详情栏'"
            @click="togglePanel('right')"
          >
            详情栏
          </button>
          <button
            type="button"
            class="nw-layout-toggle"
            :class="{ 'nw-layout-toggle--active': layout.sendVisible }"
            :title="layout.sendVisible ? '隐藏发送区' : '显示发送区'"
            @click="togglePanel('send')"
          >
            发送区
          </button>
          <button
            type="button"
            class="nw-layout-toggle"
            title="恢复连接栏、详情栏与发送区的默认尺寸"
            @click="resetLayoutSizes"
          >
            重置尺寸
          </button>
        </div>
        <span>MCP 127.0.0.1:{{ mcpPort }}</span>
      </div>
    </header>

    <main v-if="currentView === 'workspace'" class="nw-main">
      <aside
        v-if="layout.leftVisible"
        class="nw-left"
        :style="{ width: `${layout.leftWidth}px` }"
      >
        <ConnectionList />
      </aside>
      <SplitHandle
        v-if="layout.leftVisible"
        direction="vertical"
        label="拖动调整连接栏宽度，双击恢复默认"
        @drag-start="beginLeftDrag"
        @drag="onLeftDrag"
        @reset="resetLeftWidth"
      />

      <section class="nw-center">
        <ConnectionTabs v-if="hasConnections" />
        <div class="nw-center__body">
          <QuickStart v-if="!hasConnections" :packs="packs" />
          <ElEmpty
            v-else-if="openTabs.length === 0"
            description="从左侧选择连接打开"
            :image-size="80"
          />
          <MessageStream v-else :connection-id="selectedId" />
        </div>
        <SplitHandle
          v-if="hasConnections && openTabs.length > 0 && layout.sendVisible"
          direction="horizontal"
          label="拖动调整发送区高度，双击恢复默认"
          @drag-start="beginSendDrag"
          @drag="onSendDrag"
          @reset="resetSendHeight"
        />
        <SendPanel
          v-if="hasConnections && openTabs.length > 0 && layout.sendVisible"
          :connection-id="selectedId"
          :pack-id="selected?.packId ?? selected?.config.protocolPackId ?? null"
          :peers="peers"
          :style="{
            height: `${layout.sendHeight}px`,
            maxHeight: `${layout.sendHeight}px`,
          }"
        />
      </section>

      <SplitHandle
        v-if="layout.rightVisible"
        direction="vertical"
        label="拖动调整详情栏宽度，双击恢复默认"
        @drag-start="beginRightDrag"
        @drag="onRightDrag"
        @reset="resetRightWidth"
      />
      <aside
        v-if="layout.rightVisible"
        class="nw-right"
        :style="{ width: `${layout.rightWidth}px` }"
      >
        <ConnectionInfo />
        <PeerPanel />
      </aside>
    </main>

    <main v-else class="nw-page">
      <PacksView v-if="currentView === 'packs'" ref="packsViewRef" />
      <SettingsView v-else />
    </main>

    <ConnectionDialog
      v-model="dialogVisible"
      :editing="editing"
      :packs="packs"
      :saving="saving"
      @submit="submitConnection"
    />
    <ErrorNotice />
  </div>
</template>

<style scoped>
.nw-app {
  height: 100vh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--nw-bg-app);
}

.nw-topbar {
  height: 48px;
  flex: none;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
  align-items: center;
  gap: 16px;
  padding: 0 16px;
  background: var(--nw-bg-surface);
  border-bottom: 1px solid var(--nw-border);
}

.nw-topbar__brand {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.nw-topbar__title {
  font-size: 16px;
  font-weight: 600;
  letter-spacing: 0.2px;
}

.nw-topbar__meta {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 12px;
  min-width: 0;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.nw-layout-toggles {
  display: flex;
  align-items: center;
  gap: 4px;
}

.nw-layout-toggle {
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--nw-border);
  border-radius: 5px;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.nw-layout-toggle:hover {
  background: #f3f6fb;
}

.nw-layout-toggle--active {
  background: #eff5fe;
  border-color: #cfe0fc;
  color: var(--nw-color-primary);
}

.nw-nav {
  display: flex;
  align-items: center;
  justify-self: center;
  gap: 2px;
  height: 100%;
}

.nw-nav__item {
  height: 30px;
  padding: 0 14px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 13px;
  cursor: pointer;
}

.nw-nav__item:hover {
  background: #f3f6fb;
}

.nw-nav__item--active {
  background: #eff5fe;
  color: var(--nw-color-primary);
  font-weight: 500;
}

.nw-page {
  flex: 1;
  min-height: 0;
  overflow: hidden;
  background: var(--nw-bg-app);
}

.nw-main {
  flex: 1;
  min-height: 0;
  display: flex;
  min-width: 0;
}

.nw-left {
  flex: none;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.nw-center {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  background: var(--nw-bg-app);
}

.nw-center__body {
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
}

.nw-right {
  flex: none;
  min-width: 0;
  min-height: 0;
  overflow: auto;
  background: var(--nw-bg-surface);
  border-left: 1px solid var(--nw-border);
}
</style>
