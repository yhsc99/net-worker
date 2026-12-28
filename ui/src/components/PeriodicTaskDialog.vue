<script setup lang="ts">
/** 发送区快速定时：只针对当前消息创建、更新或停止定时任务。 */
import { computed, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDialog,
  ElInputNumber,
  ElOption,
  ElSelect,
} from "element-plus";
import { usePeriodicTasks } from "../composables/usePeriodicTasks";
import type { Peer, PeriodicTask } from "../types";
import { canonicalJson } from "../utils/json";

const props = defineProps<{
  modelValue: boolean;
  connectionId: string | null;
  baseTask: PeriodicTask | null;
  summary: string;
  isServer: boolean;
  peers: Peer[];
  requiresSinglePeer?: boolean;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  manage: [];
}>();

const { tasks, saving, refresh, save, setEnabled } = usePeriodicTasks();

const defaultTargetLabel = computed(() => {
  if (!props.isServer) {
    return "默认目标";
  }
  return props.requiresSinglePeer
    ? "默认目标（仅单设备自动）"
    : "默认目标（自动 / 广播）";
});

const intervalSec = ref<number | undefined>(1);
const targetPeerId = ref("");
const localError = ref("");
let edited = false;

/** 任务内容签名：用于判断当前消息是否已有相同内容的定时任务。 */
function taskSignature(task: PeriodicTask): string {
  if (task.manual) {
    return `manual|${task.manual.mode}|${task.manual.content}`;
  }
  return `template|${task.templateId}|${canonicalJson(task.values ?? null)}|${canonicalJson(task.vars ?? null)}`;
}

/** 当前连接中与当前消息内容相同的已有任务。 */
const existingTask = computed(() => {
  const base = props.baseTask;
  const connectionId = props.connectionId;
  if (!base || !connectionId) {
    return null;
  }
  const signature = taskSignature(base);
  return (
    tasks.value.find(
      (item) =>
        item.connectionId === connectionId && taskSignature(item) === signature,
    ) ?? null
  );
});
const existingTaskFailed = computed(
  () =>
    Boolean(existingTask.value?.enabled) &&
    !existingTask.value?.running &&
    Boolean(existingTask.value?.lastError),
);

function applyDefaults(): void {
  const existing = existingTask.value;
  const base = props.baseTask;
  edited = false;
  if (existing) {
    intervalSec.value = Math.max(1, Math.round(existing.intervalMs / 1_000));
    targetPeerId.value = existing.target ?? "";
    return;
  }
  intervalSec.value = base
    ? Math.max(1, Math.round((base.intervalMs || 1_000) / 1_000))
    : 1;
  targetPeerId.value = base?.target ?? "";
}

watch(
  () => props.modelValue,
  (visible) => {
    if (!visible) {
      return;
    }
    localError.value = "";
    applyDefaults();
    void refresh().then(() => {
      if (!edited) {
        applyDefaults();
      }
    });
  },
);

watch(
  () => props.peers.length,
  () => {
    if (targetPeerId.value && !props.peers.some((peer) => peer.peerId === targetPeerId.value)) {
      targetPeerId.value = "";
    }
  },
);

function close(): void {
  emit("update:modelValue", false);
}

function validateInterval(): number | null {
  const seconds = Number(intervalSec.value);
  if (!Number.isInteger(seconds) || seconds < 1) {
    localError.value = "发送间隔不能小于 1 秒";
    return null;
  }
  return seconds * 1_000;
}

async function submit(): Promise<void> {
  localError.value = "";
  if (!props.connectionId || !props.baseTask) {
    localError.value = "当前连接或发送内容不可用";
    return;
  }
  const intervalMs = validateInterval();
  if (intervalMs === null) {
    return;
  }
  const existing = existingTask.value;
  const task: PeriodicTask = {
    ...props.baseTask,
    id: existing?.id ?? "",
    enabled: true,
    intervalMs,
    target:
      props.isServer && targetPeerId.value ? targetPeerId.value : null,
    values: props.baseTask.values ?? null,
    vars: props.baseTask.vars ?? null,
    manual: props.baseTask.manual ?? null,
  };
  const saved = await save(props.connectionId, task);
  if (saved) {
    close();
  }
}

async function stopExisting(): Promise<void> {
  const existing = existingTask.value;
  if (!props.connectionId || !existing) {
    return;
  }
  const stopped = await setEnabled(props.connectionId, existing.id, false);
  if (stopped) {
    close();
  }
}

function manageAll(): void {
  close();
  emit("manage");
}
</script>

<template>
  <ElDialog
    :model-value="modelValue"
    title="定时发送当前消息"
    width="460px"
    :close-on-click-modal="!saving"
    :show-close="!saving"
    @update:model-value="emit('update:modelValue', $event)"
  >
    <div class="periodic-dialog">
      <div class="periodic-dialog__row">
        <span class="periodic-dialog__label">发送内容</span>
        <span class="periodic-dialog__value">{{ summary || "—" }}</span>
      </div>
      <div class="periodic-dialog__row">
        <span class="periodic-dialog__label">发送间隔</span>
        <div class="periodic-dialog__interval">
          <ElInputNumber
            v-model="intervalSec"
            size="small"
            :min="1"
            :max="86400"
            :precision="0"
            :step="1"
            controls-position="right"
            @update:model-value="edited = true"
          />
          <span>秒</span>
        </div>
      </div>
      <div v-if="isServer" class="periodic-dialog__row">
        <span class="periodic-dialog__label">目标</span>
        <ElSelect
          v-model="targetPeerId"
          size="small"
          class="periodic-dialog__target"
          :placeholder="defaultTargetLabel"
          @change="edited = true"
        >
          <ElOption :label="defaultTargetLabel" value="" />
          <ElOption
            v-for="peer in peers"
            :key="peer.peerId"
            :label="`${peer.remoteAddress}（${peer.peerId}）`"
            :value="peer.peerId"
          />
        </ElSelect>
      </div>
      <div v-if="isServer && peers.length === 0" class="periodic-dialog__hint">
        当前没有设备接入：可先保持默认目标，设备接入后按间隔开始发送。
      </div>
      <ElAlert
        v-if="existingTask"
        :title="
          existingTaskFailed
            ? '当前连接已有相同内容的定时任务，但任务已出错停止；保存将更新并重新启用。'
            : existingTask.enabled
              ? '当前连接已有相同内容的定时任务，保存将更新这条任务。'
              : '当前连接已有相同内容的定时任务（已停止），保存将重新启用并更新。'
        "
        :type="existingTask.enabled ? 'info' : 'warning'"
        :closable="false"
        show-icon
      />
      <ElAlert
        v-else
        title="保存后立即生效；连接启动期间按间隔自动发送，停止连接时暂停。"
        type="info"
        :closable="false"
        show-icon
      />
      <ElAlert
        v-if="localError"
        :title="localError"
        type="error"
        :closable="false"
        show-icon
      />
      <button type="button" class="periodic-dialog__manage" @click="manageAll">
        管理此连接的定时任务
      </button>
    </div>
    <template #footer>
      <ElButton size="small" :disabled="saving" @click="close">取消</ElButton>
      <ElButton
        v-if="existingTask && existingTask.enabled"
        size="small"
        type="danger"
        plain
        :loading="saving"
        @click="stopExisting"
      >
        停止定时任务
      </ElButton>
      <ElButton
        size="small"
        type="primary"
        :loading="saving"
        @click="submit"
      >
        {{ existingTask ? "更新定时任务" : "开始定时发送" }}
      </ElButton>
    </template>
  </ElDialog>
</template>

<style scoped>
.periodic-dialog {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.periodic-dialog__row {
  display: flex;
  align-items: center;
  gap: 12px;
}

.periodic-dialog__label {
  flex: none;
  width: 64px;
  font-size: 13px;
  color: var(--nw-text-secondary);
}

.periodic-dialog__value {
  font-size: 13px;
  font-weight: 500;
  color: var(--nw-text-primary);
  word-break: break-word;
}

.periodic-dialog__interval {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  color: var(--nw-text-secondary);
}

.periodic-dialog__target {
  flex: 1;
  min-width: 0;
}

.periodic-dialog__hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.periodic-dialog__manage {
  align-self: flex-start;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--nw-color-primary);
  font-size: 12px;
  cursor: pointer;
}

.periodic-dialog__manage:hover {
  text-decoration: underline;
}
</style>
