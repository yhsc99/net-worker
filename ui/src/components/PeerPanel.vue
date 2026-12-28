<script setup lang="ts">
/** 右侧 peer 列表：服务端连接展示并可编辑各 peer 的客户端参数。 */
import { computed, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDialog,
  ElEmpty,
  ElForm,
  ElFormItem,
  ElInput,
  ElTable,
  ElTableColumn,
} from "element-plus";
import { getPack, setPeerVars } from "../api/commands";
import { reportError } from "../composables/useEvents";
import { useConnections } from "../composables/useConnections";
import type { Peer, VariableDef } from "../types";

const { peers, peersLoading, selected } = useConnections();

const SERVER_PROTOCOLS = new Set(["tcp_server", "udp_server"]);

/** 当前连接是否为服务端连接。 */
const isServerConnection = computed(() =>
  SERVER_PROTOCOLS.has(selected.value?.config.protocol ?? ""),
);

/** 协议包中客户端适用端的「每条连接填写」变量定义。 */
const clientVariables = ref<VariableDef[]>([]);
let packRequest = 0;

/** 变量是否适用于客户端（含两端）。 */
function appliesToClient(variable: VariableDef): boolean {
  const scope = variable.scope ?? "CLIENT";
  return scope === "CLIENT" || scope === "BOTH";
}

/** 变量展示名：优先中文名，缺省回退声明名称。 */
function variableLabel(variable: VariableDef): string {
  return variable.nameZh?.trim() || variable.name;
}

watch(
  () => [
    selected.value?.config.id ?? "",
    selected.value?.config.protocolPackId ?? "",
    isServerConnection.value,
  ],
  async ([, packId, server]) => {
    const token = ++packRequest;
    clientVariables.value = [];
    if (!server || !packId) {
      return;
    }
    try {
      const pack = await getPack(packId as string);
      if (token !== packRequest) {
        return;
      }
      clientVariables.value = (pack.variables ?? []).filter(
        (variable) =>
          variable.kind === "CONNECTION" &&
          variable.name.trim() !== "" &&
          appliesToClient(variable),
      );
    } catch {
      if (token === packRequest) {
        clientVariables.value = [];
      }
    }
  },
  { immediate: true },
);

/** 表格行转为 peer 对象。 */
function rowPeer(row: unknown): Peer {
  return row as Peer;
}

/** 单个 peer 的客户端参数展示行。 */
function peerParams(peer: Peer): Array<{
  name: string;
  label: string;
  value: string;
  missing: boolean;
}> {
  return clientVariables.value.map((variable) => {
    const value = peer.vars?.[variable.name]?.trim() ?? "";
    return {
      name: variable.name,
      label: variableLabel(variable),
      value: value || "尚未填写",
      missing: value === "",
    };
  });
}

const editVisible = ref(false);
const editingPeer = ref<Peer | null>(null);
const editValues = ref<Record<string, string>>({});
const editSaving = ref(false);
const editError = ref("");

/** 打开指定 peer 的参数编辑弹窗。 */
function openEdit(peer: Peer): void {
  editingPeer.value = peer;
  const values: Record<string, string> = {};
  for (const variable of clientVariables.value) {
    values[variable.name] = peer.vars?.[variable.name] ?? "";
  }
  editValues.value = values;
  editError.value = "";
  editVisible.value = true;
}

async function saveEdit(): Promise<void> {
  const view = selected.value;
  const peer = editingPeer.value;
  if (!view || !peer) {
    return;
  }
  const vars: Record<string, string> = {};
  for (const variable of clientVariables.value) {
    const text = (editValues.value[variable.name] ?? "").trim();
    if (text) {
      vars[variable.name] = text;
    }
  }
  editSaving.value = true;
  editError.value = "";
  try {
    const updated = await setPeerVars(view.config.id, peer.peerId, vars);
    peers.value = peers.value.map((item) =>
      item.peerId === updated.peerId ? updated : item,
    );
    editVisible.value = false;
    editingPeer.value = null;
  } catch (error) {
    const message =
      typeof (error as { message?: unknown })?.message === "string"
        ? (error as { message: string }).message
        : "保存失败";
    editError.value = message;
    reportError(error);
  } finally {
    editSaving.value = false;
  }
}

function formatTime(ms: number): string {
  if (!ms) {
    return "—";
  }
  return new Date(ms).toLocaleTimeString("zh-CN");
}
</script>

<template>
  <section class="peer-panel">
    <header class="peer-panel__header">
      <span class="peer-panel__title">接入设备</span>
      <span class="peer-panel__count">{{ peers.length }} 个</span>
    </header>
    <ElEmpty
      v-if="!peersLoading && peers.length === 0"
      description="暂无已接入设备"
      :image-size="56"
    />
    <ElTable
      v-else
      :data="peers"
      size="small"
      :max-height="220"
      row-key="peerId"
      empty-text="暂无已接入设备"
    >
      <ElTableColumn prop="peerId" label="ID" min-width="90" show-overflow-tooltip />
      <ElTableColumn
        prop="remoteAddress"
        label="远端地址"
        min-width="120"
        show-overflow-tooltip
      />
      <ElTableColumn label="接入时间" width="100">
        <template #default="{ row }">
          {{ formatTime(row.connectedAt) }}
        </template>
      </ElTableColumn>
      <ElTableColumn
        v-if="isServerConnection && clientVariables.length > 0"
        label="设备参数"
        min-width="170"
      >
        <template #default="{ row }">
          <div v-if="clientVariables.length" class="peer-panel__vars">
            <span
              v-for="item in peerParams(rowPeer(row))"
              :key="item.name"
              class="peer-panel__var"
            >
              <span class="peer-panel__var-label">{{ item.label }}</span>
              <span :class="{ 'peer-panel__missing': item.missing }">
                {{ item.value }}
              </span>
            </span>
          </div>
          <span v-else class="peer-panel__missing">尚未填写</span>
        </template>
      </ElTableColumn>
      <ElTableColumn
        v-if="isServerConnection && clientVariables.length > 0"
        label="操作"
        width="96"
      >
        <template #default="{ row }">
          <ElButton link type="primary" size="small" @click="openEdit(rowPeer(row))">
            编辑参数
          </ElButton>
        </template>
      </ElTableColumn>
    </ElTable>
    <div
      v-if="isServerConnection && clientVariables.length > 0"
      class="peer-panel__vars-hint"
    >
      设备参数来自设备上行报文中与协议包客户端变量同名的字段，收到首帧后自动出现；可点「编辑参数」手动覆盖
    </div>

    <ElDialog
      v-model="editVisible"
      title="编辑设备参数"
      width="420px"
      :close-on-click-modal="!editSaving"
      :show-close="!editSaving"
      @closed="editingPeer = null"
    >
      <ElForm label-width="96px" size="small" @submit.prevent>
        <ElFormItem
          v-for="variable in clientVariables"
          :key="variable.name"
          :label="variableLabel(variable)"
        >
          <ElInput
            v-model="editValues[variable.name]"
            placeholder="填写参数值"
            clearable
          />
        </ElFormItem>
        <div v-if="!clientVariables.length" class="peer-panel__empty-vars">
          协议包没有客户端参数
        </div>
        <ElAlert
          v-if="editError"
          :title="editError"
          type="error"
          :closable="false"
          show-icon
        />
        <div class="peer-panel__hint">留空表示尚未填写，可随时修改。</div>
      </ElForm>
      <template #footer>
        <ElButton size="small" :disabled="editSaving" @click="editVisible = false">
          取消
        </ElButton>
        <ElButton size="small" type="primary" :loading="editSaving" @click="saveEdit">
          保存
        </ElButton>
      </template>
    </ElDialog>
  </section>
</template>

<style scoped>
.peer-panel {
  border-top: 1px solid var(--nw-border);
  padding: 10px 12px 12px;
}

.peer-panel__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
}

.peer-panel__title {
  font-weight: 600;
  font-size: 13px;
}

.peer-panel__count {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.peer-panel__vars {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
}

.peer-panel__var {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.peer-panel__var-label {
  color: var(--nw-text-secondary);
}

.peer-panel__missing {
  color: var(--nw-color-danger);
}

.peer-panel__empty-vars {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.peer-panel__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
  margin-top: 4px;
}

.peer-panel__vars-hint {
  margin-top: 6px;
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}
</style>
