<script setup lang="ts">
/** 快速开始的简化连接表单：只问名称、协议、地址或端口、协议包。 */
import { computed, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDialog,
  ElForm,
  ElFormItem,
  ElInput,
  ElOption,
  ElSelect,
} from "element-plus";
import type { ConnectionFormInput, PackSummary } from "../types";

const props = defineProps<{
  modelValue: boolean;
  mode: "device" | "listen";
  packs: PackSummary[];
  saving: boolean;
  errorMessage: string;
}>();

const emit = defineEmits<{
  (event: "update:modelValue", value: boolean): void;
  (event: "submit", value: ConnectionFormInput): void;
}>();

const visible = computed({
  get: () => props.modelValue,
  set: (value: boolean) => emit("update:modelValue", value),
});

const isDevice = computed(() => props.mode === "device");

const DEVICE_PROTOCOLS = [
  { value: "tcp_client", label: "TCP 客户端" },
  { value: "udp_client", label: "UDP 客户端" },
];

const LISTEN_PROTOCOLS = [
  { value: "tcp_server", label: "TCP 服务端" },
  { value: "udp_server", label: "UDP 服务端" },
];

const protocols = computed(() =>
  isDevice.value ? DEVICE_PROTOCOLS : LISTEN_PROTOCOLS,
);

const name = ref("");
const protocol = ref("tcp_client");
const address = ref("127.0.0.1:9000");
const port = ref("9000");
const packId = ref("");
const formError = ref("");

watch(
  () => props.modelValue,
  (open) => {
    if (!open) {
      return;
    }
    formError.value = "";
    name.value = "";
    packId.value = "";
    if (props.mode === "device") {
      protocol.value = "tcp_client";
      address.value = "127.0.0.1:9000";
    } else {
      protocol.value = "tcp_server";
      port.value = "9000";
    }
  },
);

function parsePort(text: string, label: string): number | string {
  const value = Number(text);
  if (!Number.isInteger(value) || value < 1 || value > 65535) {
    return `${label}必须是 1-65535 的整数`;
  }
  return value;
}

function parseAddress(text: string): { host: string; port: number } | string {
  const value = text.trim();
  if (!value) {
    return "请填写地址";
  }
  let host = "";
  let portText = "";
  if (value.startsWith("[")) {
    const end = value.indexOf("]");
    if (end < 0) {
      return "IPv6 地址格式应为 [::1]:9000";
    }
    host = value.slice(1, end);
    portText = value.slice(end + 1).replace(/^:/, "");
  } else {
    const index = value.lastIndexOf(":");
    if (index <= 0) {
      return "地址格式应为 IP:端口，例如 127.0.0.1:9000";
    }
    host = value.slice(0, index);
    portText = value.slice(index + 1);
  }
  if (!host.trim()) {
    return "地址格式应为 IP:端口，例如 127.0.0.1:9000";
  }
  const portValue = parsePort(portText, "端口");
  if (typeof portValue === "string") {
    return portValue;
  }
  return { host: host.trim(), port: portValue };
}

function submit(): void {
  formError.value = "";
  if (!name.value.trim()) {
    formError.value = "请填写名称";
    return;
  }
  const params: Record<string, unknown> = {};
  if (isDevice.value) {
    const parsed = parseAddress(address.value);
    if (typeof parsed === "string") {
      formError.value = parsed;
      return;
    }
    params.host = parsed.host;
    params.port = parsed.port;
  } else {
    const portValue = parsePort(port.value, "端口");
    if (typeof portValue === "string") {
      formError.value = portValue;
      return;
    }
    params.bindAddress = "0.0.0.0";
    params.port = portValue;
  }

  emit("submit", {
    name: name.value.trim(),
    protocol: protocol.value,
    params,
    protocolPackId: packId.value || null,
    framing: null,
    autoReconnect: false,
    reconnectDelayMs: 3000,
    aiManaged: false,
  });
}
</script>

<template>
  <ElDialog
    v-model="visible"
    :title="isDevice ? '连接设备' : '监听端口'"
    width="480px"
  >
    <ElForm label-width="72px" label-position="right">
      <ElFormItem label="名称" required>
        <ElInput
          v-model="name"
          maxlength="64"
          :placeholder="isDevice ? '例如：设备 A' : '例如：本机监听'"
        />
      </ElFormItem>
      <ElFormItem v-if="isDevice" label="协议" required>
        <ElSelect v-model="protocol" class="full-width">
          <ElOption
            v-for="item in protocols"
            :key="item.value"
            :label="item.label"
            :value="item.value"
          />
        </ElSelect>
      </ElFormItem>
      <ElFormItem v-if="isDevice" label="地址" required>
        <ElInput v-model="address" placeholder="IP:端口，例如 127.0.0.1:9000" />
      </ElFormItem>
      <ElFormItem v-else label="端口" required>
        <ElInput v-model="port" placeholder="1-65535，例如 9000" />
        <div class="form-hint">
          默认监听所有网卡（0.0.0.0），局域网设备可接入。
        </div>
      </ElFormItem>
      <ElFormItem v-if="isDevice" label="协议包">
        <ElSelect v-model="packId" clearable class="full-width" placeholder="不解析">
          <ElOption
            v-for="pack in packs"
            :key="pack.id"
            :label="`${pack.name}（${pack.id}）`"
            :value="pack.id"
          />
        </ElSelect>
        <div class="form-hint">可选，默认不解析；分帧与编码使用默认值。</div>
      </ElFormItem>

      <ElAlert
        v-if="formError || errorMessage"
        :title="formError || errorMessage"
        type="error"
        show-icon
        :closable="false"
      />
    </ElForm>

    <template #footer>
      <ElButton @click="visible = false">取消</ElButton>
      <ElButton type="primary" :loading="saving" @click="submit">
        创建并启动
      </ElButton>
    </template>
  </ElDialog>
</template>

<style scoped>
.full-width {
  width: 100%;
}

.form-hint {
  margin-top: 4px;
  font-size: 12px;
  color: var(--nw-text-secondary);
  line-height: 1.4;
}
</style>
