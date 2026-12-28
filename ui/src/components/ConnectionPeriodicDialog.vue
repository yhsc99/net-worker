<script setup lang="ts">
/** 连接定时任务弹窗：查看与管理当前连接下的全部定时任务。 */
import { computed, onUnmounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDialog,
  ElEmpty,
  ElInputNumber,
  ElMessageBox,
  ElOption,
  ElSelect,
  ElTable,
  ElTableColumn,
  ElTag,
} from "element-plus";
import { listPeers, listTemplates } from "../api/commands";
import { onDataChanged, onNwEvent } from "../api/events";
import { useConnections } from "../composables/useConnections";
import { usePeriodicTasks } from "../composables/usePeriodicTasks";
import type { Peer, PeriodicTask, PeriodicTaskView, TemplateInfo } from "../types";
import { hexByteLength } from "../utils/hex";

const props = defineProps<{
  modelValue: boolean;
  connectionId: string | null;
  connectionName: string;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
}>();

const SERVER_PROTOCOLS = new Set(["tcp_server", "udp_server"]);
const ACTIVE_CONNECTION_STATES = new Set([
  "CONNECTING",
  "CONNECTED",
  "LISTENING",
  "CLOSING",
]);

const { tasks, loading, saving, refresh, save, setEnabled, remove } =
  usePeriodicTasks();
const { connections, refresh: refreshConnections } = useConnections();

const templates = ref<TemplateInfo[]>([]);

const connection = computed(
  () => connections.value.find((view) => view.config.id === props.connectionId) ?? null,
);
const connectionTasks = computed(() =>
  tasks.value.filter((task) => task.connectionId === props.connectionId),
);
const isServer = computed(() =>
  SERVER_PROTOCOLS.has(connection.value?.config.protocol ?? ""),
);

async function loadTemplates(): Promise<void> {
  const view = connection.value;
  const packId = view?.packId ?? view?.config.protocolPackId ?? null;
  if (!packId) {
    templates.value = [];
    return;
  }
  try {
    templates.value = await listTemplates(packId);
  } catch {
    templates.value = [];
  }
}

async function refreshAll(): Promise<void> {
  await Promise.all([refresh({ force: true }), refreshConnections()]);
  await loadTemplates();
}

function contentSummary(task: PeriodicTaskView): string {
  if (task.manual) {
    const bytes =
      task.manual.mode === "HEX"
        ? (hexByteLength(task.manual.content) ?? 0)
        : new TextEncoder().encode(task.manual.content).length;
    const modeLabel = task.manual.mode === "TEXT" ? "文本" : task.manual.mode;
    const raw = task.manual.content.trim();
    const preview =
      task.manual.mode === "HEX"
        ? raw.replace(/\s+/g, " ").slice(0, 40)
        : raw.slice(0, 24);
    const suffix = preview ? `：${preview}${raw.length > preview.length ? "…" : ""}` : "";
    return `手工内容（${modeLabel}，${bytes} 字节）${suffix}`;
  }
  const template = templates.value.find((item) => item.id === task.templateId);
  return `模板「${template?.name ?? task.templateId}」`;
}

function intervalText(ms: number): string {
  const seconds = Math.max(1, Math.round(ms / 1_000));
  return `每 ${seconds} 秒`;
}

function targetText(task: PeriodicTaskView): string {
  if (task.target) {
    return `指定 Peer（${task.target}）`;
  }
  return isServer.value ? "默认目标（自动 / 广播）" : "默认目标";
}

function statusText(task: PeriodicTaskView): string {
  if (task.running) {
    return "运行中";
  }
  if (task.lastError) {
    return "出错已停止";
  }
  if (task.enabled) {
    return "已启用";
  }
  return "已停止";
}

function statusType(task: PeriodicTaskView): "success" | "danger" | "info" {
  if (task.running) {
    return "success";
  }
  if (task.lastError) {
    return "danger";
  }
  return "info";
}

function taskNeedsRetry(task: PeriodicTaskView): boolean {
  return (
    ACTIVE_CONNECTION_STATES.has(connection.value?.status.state ?? "") &&
    task.enabled &&
    !task.running &&
    Boolean(task.lastError)
  );
}

function formatTime(ms: number | null): string {
  if (!ms) {
    return "—";
  }
  return new Date(ms).toLocaleTimeString("zh-CN");
}

function rowTask(row: unknown): PeriodicTaskView {
  return row as PeriodicTaskView;
}

const editVisible = ref(false);
const editingTask = ref<PeriodicTaskView | null>(null);
const editIntervalSec = ref<number | undefined>(1);
const editTarget = ref("");
const editPeers = ref<Peer[]>([]);
const editPeersLoading = ref(false);
const editError = ref("");
const editDefaultTargetLabel = computed(() =>
  isServer.value ? "默认目标（自动 / 广播）" : "默认目标",
);

async function toggleTask(task: PeriodicTaskView): Promise<void> {
  await setEnabled(task.connectionId, task.id, !task.enabled);
}

async function retryTask(task: PeriodicTaskView): Promise<void> {
  await setEnabled(task.connectionId, task.id, true);
}

async function openEdit(task: PeriodicTaskView): Promise<void> {
  editingTask.value = task;
  editIntervalSec.value = Math.max(1, Math.round(task.intervalMs / 1_000));
  editTarget.value = task.target ?? "";
  editError.value = "";
  editPeers.value = [];
  editVisible.value = true;
  if (!isServer.value) {
    return;
  }
  editPeersLoading.value = true;
  try {
    editPeers.value = await listPeers(task.connectionId);
  } catch {
    editPeers.value = [];
  } finally {
    editPeersLoading.value = false;
  }
}

async function submitEdit(): Promise<void> {
  const task = editingTask.value;
  if (!task) {
    return;
  }
  const seconds = Number(editIntervalSec.value);
  if (!Number.isInteger(seconds) || seconds < 1) {
    editError.value = "发送间隔不能小于 1 秒";
    return;
  }
  editError.value = "";
  const payload: PeriodicTask = {
    id: task.id,
    enabled: task.enabled,
    intervalMs: seconds * 1_000,
    templateId: task.templateId,
    values: task.values ?? null,
    vars: task.vars ?? null,
    manual: task.manual ?? null,
    target: isServer.value && editTarget.value ? editTarget.value : null,
  };
  const saved = await save(task.connectionId, payload);
  if (saved) {
    editVisible.value = false;
    editingTask.value = null;
  }
}

async function confirmRemove(task: PeriodicTaskView): Promise<void> {
  try {
    await ElMessageBox.confirm(
      `确定删除连接「${props.connectionName}」的这条定时任务吗？删除后立即停止发送。`,
      "删除定时任务",
      { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" },
    );
  } catch {
    return;
  }
  await remove(task.connectionId, task.id);
}

let timer: number | undefined;
let stopDataListening: (() => void) | null = null;
let stopEventListening: (() => void) | null = null;

function stopPolling(): void {
  stopDataListening?.();
  stopDataListening = null;
  stopEventListening?.();
  stopEventListening = null;
  if (timer !== undefined) {
    window.clearInterval(timer);
    timer = undefined;
  }
}

function startPolling(): void {
  stopPolling();
  stopDataListening = onDataChanged((payload) => {
    if (payload.category === "connections") {
      void refresh({ silent: true, force: true });
    }
  });
  stopEventListening = onNwEvent((event) => {
    if (event.kind === "ERROR") {
      void refresh({ silent: true, force: true });
    }
  });
  timer = window.setInterval(() => {
    void refresh({ silent: true });
  }, 2_000);
}

watch(
  () => props.modelValue,
  (visible) => {
    if (visible) {
      void refreshAll();
      startPolling();
    } else {
      stopPolling();
    }
  },
);

watch(
  () => props.connectionId,
  () => {
    if (props.modelValue) {
      void refreshAll();
    }
  },
);

onUnmounted(stopPolling);
</script>

<template>
  <ElDialog
    :model-value="modelValue"
    :title="`定时任务 - ${connectionName}`"
    width="880px"
    top="8vh"
    @update:model-value="emit('update:modelValue', $event)"
  >
    <div class="conn-periodic">
      <p class="conn-periodic__subtitle">
        同一连接可创建多条定时任务，各自按间隔发送；连接启动时运行，停止连接时暂停。
      </p>
      <ElEmpty
        v-if="!loading && connectionTasks.length === 0"
        description="当前连接还没有定时任务。在发送区选择消息后点击「定时发送」即可创建。"
        :image-size="72"
      />
      <ElTable
        v-else
        :data="connectionTasks"
        size="small"
        max-height="420"
        row-key="id"
        empty-text="暂无定时任务"
      >
        <ElTableColumn label="发送内容" min-width="190" show-overflow-tooltip>
          <template #default="{ row }">
            {{ contentSummary(rowTask(row)) }}
          </template>
        </ElTableColumn>
        <ElTableColumn label="目标" min-width="140" show-overflow-tooltip>
          <template #default="{ row }">
            {{ targetText(rowTask(row)) }}
          </template>
        </ElTableColumn>
        <ElTableColumn label="间隔" width="90">
          <template #default="{ row }">
            {{ intervalText(rowTask(row).intervalMs) }}
          </template>
        </ElTableColumn>
        <ElTableColumn label="状态" width="130">
          <template #default="{ row }">
            <div class="conn-periodic__status">
              <ElTag :type="statusType(rowTask(row))" size="small">
                {{ statusText(rowTask(row)) }}
              </ElTag>
              <span class="conn-periodic__sent">
                {{
                  rowTask(row).running && rowTask(row).waitingForPeer
                    ? "等待设备接入，接入后按间隔发送"
                    : `最近发送：${formatTime(rowTask(row).lastSentAt)}`
                }}
              </span>
            </div>
          </template>
        </ElTableColumn>
        <ElTableColumn label="最近错误" min-width="150" show-overflow-tooltip>
          <template #default="{ row }">
            <span v-if="rowTask(row).lastError" class="conn-periodic__error">
              {{ rowTask(row).lastError?.message }}
            </span>
            <span v-else>—</span>
          </template>
        </ElTableColumn>
        <ElTableColumn label="操作" width="210" fixed="right">
          <template #default="{ row }">
            <div class="conn-periodic__row-actions">
              <ElButton
                v-if="taskNeedsRetry(rowTask(row))"
                link
                type="primary"
                size="small"
                :loading="saving"
                @click="retryTask(rowTask(row))"
              >
                重试
              </ElButton>
              <ElButton
                link
                type="primary"
                size="small"
                :loading="saving"
                @click="toggleTask(rowTask(row))"
              >
                {{ rowTask(row).enabled ? "停用" : "启用" }}
              </ElButton>
              <ElButton link type="primary" size="small" @click="openEdit(rowTask(row))">
                编辑
              </ElButton>
              <ElButton
                link
                type="danger"
                size="small"
                :loading="saving"
                @click="confirmRemove(rowTask(row))"
              >
                删除
              </ElButton>
            </div>
          </template>
        </ElTableColumn>
      </ElTable>
    </div>

    <ElDialog
      v-model="editVisible"
      title="编辑定时任务"
      width="420px"
      append-to-body
      :close-on-click-modal="!saving"
      :show-close="!saving"
    >
      <div v-if="editingTask" class="conn-periodic__dialog">
        <div class="conn-periodic__dialog-row">
          <span class="conn-periodic__dialog-label">连接</span>
          <span>{{ connectionName }}</span>
        </div>
        <div class="conn-periodic__dialog-row">
          <span class="conn-periodic__dialog-label">发送内容</span>
          <span>{{ contentSummary(editingTask) }}</span>
        </div>
        <div class="conn-periodic__dialog-row">
          <span class="conn-periodic__dialog-label">发送间隔</span>
          <div class="conn-periodic__dialog-interval">
            <ElInputNumber
              v-model="editIntervalSec"
              size="small"
              :min="1"
              :max="86400"
              :precision="0"
              :step="1"
              controls-position="right"
            />
            <span>秒</span>
            <span class="conn-periodic__dialog-hint-inline">最小 1 秒</span>
          </div>
        </div>
        <div v-if="isServer" class="conn-periodic__dialog-row">
          <span class="conn-periodic__dialog-label">目标</span>
          <ElSelect
            v-model="editTarget"
            size="small"
            class="conn-periodic__dialog-target"
            :placeholder="editDefaultTargetLabel"
            :loading="editPeersLoading"
          >
            <ElOption :label="editDefaultTargetLabel" value="" />
            <ElOption
              v-for="peer in editPeers"
              :key="peer.peerId"
              :label="`${peer.remoteAddress}（${peer.peerId}）`"
              :value="peer.peerId"
            />
          </ElSelect>
        </div>
        <div
          v-if="isServer && !editPeersLoading && editPeers.length === 0"
          class="conn-periodic__dialog-hint"
        >
          当前没有设备接入，任务会保持运行，设备接入后按间隔发送。
        </div>
        <ElAlert
          v-if="editError"
          :title="editError"
          type="error"
          :closable="false"
          show-icon
        />
        <div class="conn-periodic__dialog-hint">
          修改保存后立即生效，无需停止连接。
        </div>
      </div>
      <template #footer>
        <ElButton size="small" :disabled="saving" @click="editVisible = false">
          取消
        </ElButton>
        <ElButton size="small" type="primary" :loading="saving" @click="submitEdit">
          保存
        </ElButton>
      </template>
    </ElDialog>
  </ElDialog>
</template>

<style scoped>
.conn-periodic {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.conn-periodic__subtitle {
  margin: 0;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.conn-periodic__status {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.conn-periodic__sent {
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.conn-periodic__error {
  color: var(--nw-color-danger);
}

.conn-periodic__row-actions {
  display: flex;
  align-items: center;
  gap: 4px;
}

.conn-periodic__dialog {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.conn-periodic__dialog-row {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 13px;
}

.conn-periodic__dialog-label {
  flex: none;
  width: 64px;
  color: var(--nw-text-secondary);
}

.conn-periodic__dialog-interval {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--nw-text-secondary);
}

.conn-periodic__dialog-target {
  flex: 1;
  min-width: 0;
}

.conn-periodic__dialog-hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.conn-periodic__dialog-hint-inline {
  font-size: 11px;
  color: var(--nw-text-disabled);
}
</style>
