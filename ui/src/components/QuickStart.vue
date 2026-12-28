<script setup lang="ts">
/**
 * 工作区空态快速开始。
 *
 * 三张卡片分别覆盖连接设备、监听端口与发送一帧引导，并提供一键示例：
 * 自动创建一对本机互连的 TCP 服务端与客户端并启动。
 */
import { reactive, ref } from "vue";
import { ElAlert, ElButton } from "element-plus";
import QuickStartDialog from "./QuickStartDialog.vue";
import { normalizeError } from "../api/commands";
import { useConnections } from "../composables/useConnections";
import { useMessages } from "../composables/useMessages";
import type {
  ConnectionFormInput,
  ErrorPayload,
  PackSummary,
} from "../types";

defineProps<{ packs: PackSummary[] }>();

/**
 * 一键示例状态放在模块级：示例创建出第一个连接后工作区会切到消息流，
 * 快速开始组件随之卸载，失败原因需要在重新挂载后仍可见。
 */
const exampleState = reactive<{ busy: boolean; error: ErrorPayload | null }>({
  busy: false,
  error: null,
});

const {
  selectedId,
  create,
  startNow,
  createAndStart,
  remove,
} = useConnections();
const { setNotice } = useMessages();

const dialogVisible = ref(false);
const dialogMode = ref<"device" | "listen">("device");
const formSaving = ref(false);
const dialogError = ref("");

function openDevice(): void {
  dialogMode.value = "device";
  dialogError.value = "";
  dialogVisible.value = true;
}

function openListen(): void {
  dialogMode.value = "listen";
  dialogError.value = "";
  dialogVisible.value = true;
}

async function onCreate(input: ConnectionFormInput): Promise<void> {
  formSaving.value = true;
  dialogError.value = "";
  try {
    await createAndStart(input);
    dialogVisible.value = false;
  } catch (error) {
    dialogError.value = normalizeError(error).message;
  } finally {
    formSaving.value = false;
  }
}

function exampleInputs(port: number): {
  server: ConnectionFormInput;
  client: ConnectionFormInput;
} {
  const base = {
    protocolPackId: null,
    framing: null,
    autoReconnect: false,
    reconnectDelayMs: 3000,
    aiManaged: false,
  };
  return {
    server: {
      ...base,
      name: "示例服务端",
      protocol: "tcp_server",
      params: { bindAddress: "127.0.0.1", port },
    },
    client: {
      ...base,
      name: "示例客户端",
      protocol: "tcp_client",
      params: { host: "127.0.0.1", port },
    },
  };
}

async function runExample(): Promise<void> {
  if (exampleState.busy) {
    return;
  }
  exampleState.busy = true;
  exampleState.error = null;
  const createdIds: string[] = [];
  try {
    const port = 20000 + Math.floor(Math.random() * 20001);
    const inputs = exampleInputs(port);
    const server = await create(inputs.server);
    createdIds.push(server.config.id);
    await startNow(server.config.id);
    const client = await create(inputs.client);
    createdIds.push(client.config.id);
    await startNow(client.config.id);
    // create() 已选中客户端；这里再明确一次，避免事件刷新改变选择。
    selectedId.value = client.config.id;
    setNotice("示例已就绪，在发送区粘贴 HEX 发送", client.config.id);
  } catch (error) {
    exampleState.error = normalizeError(error);
    for (const id of [...createdIds].reverse()) {
      await remove(id);
    }
  } finally {
    exampleState.busy = false;
  }
}
</script>

<template>
  <section class="quick-start">
    <div class="quick-start__inner">
      <header class="quick-start__head">
        <h2 class="quick-start__title">快速开始</h2>
        <p class="quick-start__subtitle">
          三步跑通收发：连设备、开监听、发一帧。默认值已配好，不需要改高级设置。
        </p>
      </header>

      <div class="quick-start__cards">
        <button type="button" class="quick-card" @click="openDevice">
          <span class="quick-card__index">1</span>
          <span class="quick-card__title">连接设备</span>
          <span class="quick-card__desc">填 IP:端口，创建后自动启动</span>
          <span class="quick-card__action">开始连接</span>
        </button>
        <button type="button" class="quick-card" @click="openListen">
          <span class="quick-card__index">2</span>
          <span class="quick-card__title">监听端口</span>
          <span class="quick-card__desc">默认监听所有网卡，局域网设备可接入</span>
          <span class="quick-card__action">开始监听</span>
        </button>
        <button type="button" class="quick-card" @click="openDevice">
          <span class="quick-card__index">3</span>
          <span class="quick-card__title">发送一帧</span>
          <span class="quick-card__desc">创建连接后，在下方发送区粘贴 HEX 发送</span>
          <span class="quick-card__action">先创建连接</span>
        </button>
      </div>

      <div class="quick-start__example">
        <ElButton
          type="primary"
          size="large"
          :loading="exampleState.busy"
          @click="runExample"
        >
          一键示例
        </ElButton>
        <span class="quick-start__example-hint">
          自动建好一对本机 TCP 服务端与客户端，随机高端口，立即体验收发
        </span>
      </div>

      <ElAlert
        v-if="exampleState.error"
        class="quick-start__error"
        :title="`示例启动失败：${exampleState.error.message}`"
        type="error"
        show-icon
        :closable="false"
      />
    </div>

    <QuickStartDialog
      v-model="dialogVisible"
      :mode="dialogMode"
      :packs="packs"
      :saving="formSaving"
      :error-message="dialogError"
      @submit="onCreate"
    />
  </section>
</template>

<style scoped>
.quick-start {
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
  overflow: auto;
  display: flex;
  justify-content: center;
  align-items: flex-start;
  padding: 48px 24px 32px;
  background: var(--nw-bg-app);
}

.quick-start__inner {
  width: 100%;
  max-width: 860px;
  display: flex;
  flex-direction: column;
  gap: 22px;
}

.quick-start__head {
  text-align: center;
}

.quick-start__title {
  margin: 0;
  font-size: 24px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.quick-start__subtitle {
  margin: 8px 0 0;
  font-size: 13px;
  color: var(--nw-text-secondary);
}

.quick-start__cards {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 14px;
}

.quick-card {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 8px;
  min-height: 168px;
  padding: 18px 18px 16px;
  border: 1px solid var(--nw-border);
  border-radius: 10px;
  background: var(--nw-bg-surface);
  text-align: left;
  cursor: pointer;
  transition: border-color 0.15s ease, box-shadow 0.15s ease, transform 0.15s ease;
}

button.quick-card:hover {
  border-color: var(--nw-color-primary);
  box-shadow: 0 6px 18px rgb(15 23 42 / 10%);
  transform: translateY(-1px);
}

.quick-card__index {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border-radius: 50%;
  background: #eff5fe;
  color: var(--nw-color-primary);
  font-size: 13px;
  font-weight: 600;
}

.quick-card__title {
  font-size: 16px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.quick-card__desc {
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.quick-card__action {
  margin-top: auto;
  font-size: 13px;
  font-weight: 500;
  color: var(--nw-color-primary);
}

.quick-start__example {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
}

.quick-start__example-hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.quick-start__error {
  margin: 0;
}
</style>
