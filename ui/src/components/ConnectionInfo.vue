<script setup lang="ts">
/** 右侧连接信息：状态、统计、协议包与操作入口。 */
import { computed, onMounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDescriptions,
  ElDescriptionsItem,
  ElEmpty,
  ElMessageBox,
  ElTag,
} from "element-plus";
import { getPack } from "../api/commands";
import { useConnections } from "../composables/useConnections";
import { usePeriodicTasks } from "../composables/usePeriodicTasks";
import ConnectionPeriodicDialog from "./ConnectionPeriodicDialog.vue";
import type {
  ConnectionState,
  DisconnectReason,
  FramingConfig,
} from "../types";

const { selected, peers, openEdit, duplicate, remove, start, stop } =
  useConnections();
const { tasks: periodicTasks, refresh: refreshPeriodicTasks } = usePeriodicTasks();

const periodicVisible = ref(false);
const periodicCount = computed(
  () => periodicTasks.value.filter((task) => task.connectionId === selected.value?.config.id).length,
);

onMounted(() => {
  void refreshPeriodicTasks();
});

const PROTOCOL_LABELS: Record<string, string> = {
  tcp_client: "TCP 客户端",
  tcp_server: "TCP 服务端",
  udp_client: "UDP 客户端",
  udp_server: "UDP 服务端",
};

const SERVER_PROTOCOLS = new Set(["tcp_server", "udp_server"]);

const STATE_LABELS: Record<ConnectionState, string> = {
  IDLE: "空闲",
  CONNECTING: "连接中",
  CONNECTED: "已连接",
  LISTENING: "监听中",
  FAILED: "失败",
  CLOSING: "关闭中",
  CLOSED: "已关闭",
};

const STATE_TYPES: Record<
  ConnectionState,
  "info" | "success" | "warning" | "danger"
> = {
  IDLE: "info",
  CONNECTING: "warning",
  CONNECTED: "success",
  LISTENING: "success",
  FAILED: "danger",
  CLOSING: "info",
  CLOSED: "info",
};

const DISCONNECT_LABELS: Record<DisconnectReason, string> = {
  LOCAL_CLOSE: "本端关闭",
  REMOTE_CLOSE: "对端关闭",
  SEND_FAILED: "发送失败",
  CONNECT_FAILED: "连接失败",
};

const state = computed<ConnectionState>(() => selected.value?.status.state ?? "IDLE");
const disconnectReasonLabel = computed(() => {
  const reason = selected.value?.status.disconnectReason;
  return reason ? DISCONNECT_LABELS[reason] ?? reason : "—";
});
const canStart = computed(
  () => state.value === "IDLE" || state.value === "CLOSED" || state.value === "FAILED",
);

/** 默认值的展示文本。 */
function defaultText(value: unknown): string {
  if (value === undefined || value === null) {
    return "";
  }
  return String(value).trim();
}

/** 本地地址展示：服务端取监听配置，客户端取显式本地绑定，否则说明由系统分配。 */
const localAddressText = computed(() => {
  const view = selected.value;
  if (!view) {
    return "—";
  }
  if (view.status.localAddress) {
    return view.status.localAddress;
  }
  const params = view.config.params ?? {};
  if (view.config.protocol === "tcp_server" || view.config.protocol === "udp_server") {
    const host = String(params.bindAddress ?? "0.0.0.0");
    const port = String(params.port ?? "");
    return port ? `${host}:${port}` : host;
  }
  const host = String(params.localAddress ?? "").trim();
  const port = String(params.localPort ?? "").trim();
  if (host || port) {
    return `${host}:${port}`;
  }
  return canStart.value ? "—" : "由系统自动分配";
});

const isListeningState = computed(
  () => state.value === "LISTENING" || state.value === "CONNECTED",
);

const protocolText = computed(() => {
  const protocol = selected.value?.config.protocol ?? "";
  const label = PROTOCOL_LABELS[protocol];
  return label ? `${label}（${protocol}）` : protocol || "—";
});

/** 远端地址：客户端取传输回报；服务端按当前接入设备汇总。 */
const remoteAddressText = computed(() => {
  const view = selected.value;
  if (!view) {
    return "—";
  }
  if (view.status.remoteAddress) {
    return view.status.remoteAddress;
  }
  if (!SERVER_PROTOCOLS.has(view.config.protocol)) {
    return "—";
  }
  const list = peers.value;
  if (list.length === 0) {
    return "—";
  }
  if (list.length === 1) {
    return list[0].remoteAddress;
  }
  return `${list.length} 个设备（见下方列表）`;
});

/** 实际生效分帧：连接显式配置优先，其次跟随绑定协议包，否则 RAW。 */
const packFraming = ref<FramingConfig | null>(null);
let framingRequest = 0;

watch(
  () => selected.value?.packId ?? selected.value?.config.protocolPackId ?? null,
  async (packId) => {
    const token = ++framingRequest;
    packFraming.value = null;
    if (!packId) {
      return;
    }
    try {
      const pack = await getPack(packId);
      if (token === framingRequest) {
        packFraming.value = pack.framing ?? null;
      }
    } catch {
      if (token === framingRequest) {
        packFraming.value = null;
      }
    }
  },
  { immediate: true },
);

function framingLabel(framing: FramingConfig): string {
  switch (framing.kind) {
    case "RAW":
      return "RAW（按读取块）";
    case "LENGTH_PREFIX": {
      const params = framing.params ?? {};
      const offset = String(params.lengthOffset ?? "0");
      const bytes = String(params.lengthBytes ?? "?");
      const endian = String(params.lengthEndian ?? "BE");
      const adjust = Number(params.lengthAdjust ?? 0);
      const adjustText = adjust ? `，长度补偿 ${adjust}` : "";
      return `长度前缀（偏移 ${offset}，${bytes} 字节 ${endian}${adjustText}）`;
    }
    case "LINE": {
      const delimiter = String(framing.params?.delimiterHex ?? "");
      return delimiter ? `行分隔符（${delimiter.toUpperCase()}）` : "行分隔符";
    }
    default:
      return framing.kind;
  }
}

const effectiveFramingText = computed(() => {
  const view = selected.value;
  if (!view) {
    return "—";
  }
  if (view.config.framing) {
    return `${framingLabel(view.config.framing)}（连接单独配置）`;
  }
  if (packFraming.value) {
    return `${framingLabel(packFraming.value)}（来自协议包）`;
  }
  if (view.packId ?? view.config.protocolPackId) {
    return "RAW（协议包未配置分帧）";
  }
  return "RAW（未绑定协议包）";
});

/** 当前连接适用端的参数列表：显示连接值与包默认值，未填时明确标出。 */
const connectionVariableRows = computed(() => {
  const view = selected.value;
  if (!view) {
    return [];
  }
  return (view.connectionVariables ?? []).map((variable) => {
    const filled = view.config.vars?.[variable.name]?.trim() ?? "";
    const defaultValue = defaultText(variable.value);
    const value = filled || defaultValue;
    return {
      label: variable.nameZh?.trim() || variable.name,
      name: variable.name,
      value: value || "未填",
      missing: value === "",
      fromDefault: !filled && value !== "",
    };
  });
});

function formatTime(ms: number | null): string {
  if (!ms) {
    return "—";
  }
  return new Date(ms).toLocaleString("zh-CN");
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / 1024 / 1024).toFixed(2)} MiB`;
}

function formatUptime(ms: number): string {
  if (ms <= 0) {
    return "—";
  }
  const total = Math.floor(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return hours > 0
    ? `${hours} 时 ${minutes} 分 ${seconds} 秒`
    : `${minutes} 分 ${seconds} 秒`;
}

async function confirmDelete(): Promise<void> {
  const view = selected.value;
  if (!view) {
    return;
  }
  try {
    await ElMessageBox.confirm(
      `确定删除连接「${view.config.name}」吗？运行中的连接会先停止。`,
      "删除连接",
      { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" },
    );
  } catch {
    return;
  }
  await remove(view.config.id);
}
</script>

<template>
  <section class="connection-info">
    <ElEmpty
      v-if="!selected"
      description="选择左侧连接查看详情"
      :image-size="72"
    />
    <template v-else>
      <header class="connection-info__header">
        <div class="connection-info__title" :title="selected.config.name">
          {{ selected.config.name }}
        </div>
        <ElTag :type="STATE_TYPES[state]" size="small">
          {{ STATE_LABELS[state] }}
        </ElTag>
      </header>

      <div class="connection-info__actions">
        <ElButton
          v-if="canStart"
          size="small"
          type="primary"
          @click="start(selected.config.id)"
        >
          启动
        </ElButton>
        <ElButton v-else size="small" type="warning" @click="stop(selected.config.id)">
          停止
        </ElButton>
        <ElButton size="small" @click="openEdit(selected)">编辑</ElButton>
        <ElButton size="small" @click="periodicVisible = true">
          定时任务{{ periodicCount > 0 ? `（${periodicCount}）` : "" }}
        </ElButton>
        <ElButton size="small" @click="duplicate(selected)">复制</ElButton>
        <ElButton size="small" type="danger" text @click="confirmDelete">删除</ElButton>
      </div>

      <ElAlert
        v-if="selected.status.lastError"
        class="connection-info__error"
        :title="selected.status.lastError.message"
        type="error"
        :closable="false"
        show-icon
      />

      <ElDescriptions :column="1" size="small" border>
        <ElDescriptionsItem label="协议">
          {{ protocolText }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="本地地址">
          {{ localAddressText }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="远端地址">
          {{ remoteAddressText }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="连接时间">
          {{ formatTime(selected.status.connectedAt) }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="最近断开时间">
          {{ formatTime(selected.status.lastDisconnectedAt) }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="断开原因">
          {{ disconnectReasonLabel }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="协议包">
          {{ selected.packName ?? selected.packId ?? "未绑定" }}
        </ElDescriptionsItem>
        <ElDescriptionsItem
          v-for="variable in connectionVariableRows"
          :key="variable.name"
          :label="variable.label"
        >
          <span :class="{ 'connection-info__missing': variable.missing }">
            {{ variable.value }}
          </span>
          <span v-if="variable.fromDefault" class="connection-info__hint">
            （协议包默认值）
          </span>
        </ElDescriptionsItem>
        <ElDescriptionsItem label="分帧">
          {{ effectiveFramingText }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="AI 托管">
          {{ selected.config.aiManaged ? "已开启" : "关闭" }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="自动重连">
          {{ selected.config.autoReconnect ? `是（${selected.config.reconnectDelayMs} ms）` : "否" }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="收发字节">
          收 {{ formatBytes(selected.stats.rxBytes) }} / 发 {{ formatBytes(selected.stats.txBytes) }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="收发消息">
          收 {{ selected.stats.rxMessages }} / 发 {{ selected.stats.txMessages }}
        </ElDescriptionsItem>
        <ElDescriptionsItem label="运行时长">
          {{ isListeningState ? formatUptime(selected.stats.uptimeMs) : "—" }}
        </ElDescriptionsItem>
      </ElDescriptions>
    </template>

    <ConnectionPeriodicDialog
      v-model="periodicVisible"
      :connection-id="selected?.config.id ?? null"
      :connection-name="selected?.config.name ?? ''"
    />
  </section>
</template>

<style scoped>
.connection-info {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px;
}

.connection-info__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.connection-info__title {
  font-size: 15px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.connection-info__actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.connection-info__actions :deep(.el-button + .el-button) {
  margin-left: 0;
}

.connection-info__error {
  margin: 0;
}

.connection-info__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.connection-info__missing {
  color: var(--nw-color-danger);
}
</style>
