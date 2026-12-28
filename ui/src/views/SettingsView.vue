<script setup lang="ts">
/** 设置视图：左侧分组导航 + 右侧行式设置内容。 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { ElAlert, ElButton, ElInputNumber, ElSwitch } from "element-plus";
import AlgorithmManager from "../components/AlgorithmManager.vue";
import { getSettings, pickDataDir, updateSettings } from "../api/commands";
import { onDataChanged } from "../api/events";
import { useEvents } from "../composables/useEvents";
import type { BootstrapInfo, Settings } from "../types";
import { formatBytes } from "../utils/format";

type SettingsSection = "data-dir" | "mcp" | "buffers" | "algorithms";

interface NavItem {
  id: SettingsSection;
  label: string;
  iconPaths: string[];
}

const navGroups: { label: string; items: NavItem[] }[] = [
  {
    label: "连接与数据",
    items: [
      {
        id: "data-dir",
        label: "通用设置",
        iconPaths: [
          "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z",
        ],
      },
    ],
  },
  {
    label: "AI 辅助",
    items: [
      {
        id: "mcp",
        label: "MCP 服务",
        iconPaths: [
          "M4 5.5h16v5H4z",
          "M4 13.5h16v5H4z",
          "M7 8h.01",
          "M7 16h.01",
        ],
      },
    ],
  },
  {
    label: "性能与缓冲",
    items: [
      {
        id: "buffers",
        label: "消息与缓冲",
        iconPaths: [
          "M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3Z",
          "M4 6v6c0 1.7 3.6 3 8 3s8-1.3 8-3V6",
          "M4 12v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6",
        ],
      },
    ],
  },
  {
    label: "算法",
    items: [
      {
        id: "algorithms",
        label: "自定义脚本",
        iconPaths: ["m9 8-4 4 4 4", "m15 8 4 4-4 4"],
      },
    ],
  },
];

const activeSection = ref<SettingsSection>("data-dir");

const { reportError } = useEvents();

const bootstrap = (window as Window & { __NW_BOOTSTRAP__?: BootstrapInfo })
  .__NW_BOOTSTRAP__;

const draft = ref<Settings | null>(null);
const loading = ref(false);
const saving = ref(false);
const savedTip = ref("");
const localError = ref("");

/** 当前显示的数据目录：已保存的设置优先，否则用本次启动实际使用的目录。 */
const displayDataDir = computed(
  () => draft.value?.dataDir?.trim() || bootstrap?.dataDir || "未知",
);

/** 本次进程实际监听的 MCP 端口（启动参数/环境变量可能覆盖设置值）。 */
const actualMcpPort = computed(() => bootstrap?.mcpPort ?? null);

/** 「重新加载」「保存」只属于 MCP 服务与消息与缓冲两个条目。 */
const showSectionActions = computed(
  () => activeSection.value === "mcp" || activeSection.value === "buffers",
);

const toolbarHint = computed(() =>
  activeSection.value === "mcp"
    ? "让 AI 客户端通过本机 MCP 端点调用协议包与连接工具。"
    : "只影响界面保留的历史条数与单帧读取上限，不确定就保持默认。",
);

async function load(): Promise<void> {
  loading.value = true;
  savedTip.value = "";
  try {
    draft.value = await getSettings();
  } catch (error) {
    reportError(error);
  } finally {
    loading.value = false;
  }
}

onMounted(() => {
  void load();
});

const stopDataListening = onDataChanged((payload) => {
  if (payload.source === "mcp" && payload.category === "settings") {
    void load();
  }
});

onUnmounted(stopDataListening);

watch(activeSection, () => {
  savedTip.value = "";
  localError.value = "";
});

function validate(): string {
  const settings = draft.value;
  if (!settings) {
    return "设置尚未加载";
  }
  if (!Number.isInteger(settings.messageBufferSize) || settings.messageBufferSize <= 0) {
    return "消息缓冲上限必须是正整数";
  }
  if (!Number.isInteger(settings.eventBufferSize) || settings.eventBufferSize <= 0) {
    return "事件缓冲上限必须是正整数";
  }
  if (!Number.isInteger(settings.maxFrameBytes) || settings.maxFrameBytes <= 0) {
    return "单条报文上限必须是正整数";
  }
  if (!Number.isInteger(settings.mcpPort) || settings.mcpPort < 1 || settings.mcpPort > 65535) {
    return "MCP 端口必须是 1-65535 的整数";
  }
  return "";
}

async function save(): Promise<void> {
  localError.value = "";
  savedTip.value = "";
  const message = validate();
  if (message) {
    localError.value = message;
    return;
  }
  if (!draft.value) {
    return;
  }
  const payload: Settings = {
    ...draft.value,
    theme: "light",
    dataDir: draft.value.dataDir?.trim() ? draft.value.dataDir.trim() : null,
  };
  saving.value = true;
  try {
    draft.value = await updateSettings(payload);
    savedTip.value =
      activeSection.value === "mcp"
        ? "MCP 设置已保存，下次启动后生效。"
        : "消息与缓冲设置已保存，下次启动后生效。";
  } catch (error) {
    reportError(error);
  } finally {
    saving.value = false;
  }
}

async function chooseDataDir(): Promise<void> {
  localError.value = "";
  savedTip.value = "";
  if (!draft.value) {
    return;
  }
  try {
    const picked = await pickDataDir();
    if (!picked) {
      return;
    }
    saving.value = true;
    draft.value = await updateSettings({
      ...draft.value,
      theme: "light",
      dataDir: picked,
    });
    savedTip.value = "数据目录已保存，下次启动后生效。";
  } catch (error) {
    reportError(error);
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <section class="settings-view">
    <header class="settings-view__head">
      <span class="settings-view__title">设置</span>
    </header>

    <div class="settings-view__body">
      <nav class="settings-nav" aria-label="设置导航">
        <div v-for="group in navGroups" :key="group.label" class="settings-nav__group">
          <div class="settings-nav__group-label">{{ group.label }}</div>
          <button
            v-for="item in group.items"
            :key="item.id"
            type="button"
            class="settings-nav__item"
            :class="{ 'settings-nav__item--active': activeSection === item.id }"
            :aria-current="activeSection === item.id ? 'page' : undefined"
            @click="activeSection = item.id"
          >
            <svg
              class="settings-nav__icon"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="1.7"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path v-for="path in item.iconPaths" :key="path" :d="path" />
            </svg>
            <span class="settings-nav__label">{{ item.label }}</span>
          </button>
        </div>
      </nav>

      <div
        class="settings-content"
        :class="{ 'settings-content--fill': activeSection === 'algorithms' }"
      >
        <ElAlert
          v-if="savedTip"
          class="settings-content__alert"
          :title="savedTip"
          type="success"
          show-icon
          :closable="false"
        />
        <ElAlert
          v-if="localError"
          class="settings-content__alert"
          :title="localError"
          type="error"
          show-icon
          :closable="false"
        />

        <div v-if="!draft" class="settings-view__empty">正在加载设置…</div>

        <template v-else>
          <div v-if="showSectionActions" class="settings-toolbar">
            <span class="settings-toolbar__hint">{{ toolbarHint }}</span>
            <ElButton size="small" :loading="loading" @click="load">重新加载</ElButton>
            <ElButton size="small" type="primary" :loading="saving" @click="save">
              保存
            </ElButton>
          </div>

          <section v-if="activeSection === 'data-dir'" class="settings-card">
            <div class="settings-row settings-row--data-dir">
              <div class="settings-row__label">
                <span class="settings-row__name">当前数据目录</span>
              </div>
              <div class="settings-row__control settings-row__control--stack">
                <span class="settings-row__path" :title="displayDataDir">
                  {{ displayDataDir }}
                </span>
                <div class="settings-row__action">
                  <span class="settings-row__hint">选择后立即保存，下次启动生效。</span>
                  <ElButton size="small" :loading="saving" @click="chooseDataDir">
                    修改
                  </ElButton>
                </div>
              </div>
            </div>
          </section>

          <section v-else-if="activeSection === 'mcp'" class="settings-card">
            <div class="settings-card__body">
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">启用 MCP</span>
                  <span class="settings-row__desc">
                    关闭后本机 HTTP 与 stdio 桥接的 MCP 调用返回 MCP_DISABLED。
                  </span>
                </div>
                <div class="settings-row__control">
                  <ElSwitch v-model="draft.mcpEnabled" aria-label="启用 MCP" />
                </div>
              </div>
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">MCP 端口</span>
                  <span class="settings-row__desc">
                    本机 HTTP 端点使用的端口，范围 1-65535；保存后下次启动生效。
                  </span>
                </div>
                <div class="settings-row__control">
                  <ElInputNumber
                    v-model="draft.mcpPort"
                    :min="1"
                    :max="65535"
                    controls-position="right"
                    aria-label="MCP 端口"
                  />
                </div>
              </div>
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">本机端点</span>
                  <span class="settings-row__desc">
                    只绑定回环地址，不对局域网开放；供本机 AI 客户端连接。
                  </span>
                </div>
                <div class="settings-row__control">
                  <span class="settings-row__text settings-row__text--mono">
                    http://127.0.0.1:{{ draft.mcpPort }}/mcp
                  </span>
                  <span
                    v-if="actualMcpPort && draft && actualMcpPort !== draft.mcpPort"
                    class="settings-row__desc"
                  >
                    当前进程实际监听 http://127.0.0.1:{{ actualMcpPort }}/mcp（启动参数或环境变量覆盖，修改端口需重启生效）
                  </span>
                </div>
              </div>
            </div>
          </section>

          <section v-else-if="activeSection === 'buffers'" class="settings-card">
            <div class="settings-card__body">
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">每连接消息上限</span>
                  <span class="settings-row__desc">
                    条（环形缓冲）；改小会减少内存占用，也会更早丢弃旧消息。
                  </span>
                </div>
                <div class="settings-row__control">
                  <ElInputNumber
                    v-model="draft.messageBufferSize"
                    :min="1"
                    :step="100"
                    controls-position="right"
                    aria-label="每连接消息上限"
                  />
                </div>
              </div>
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">事件缓冲上限</span>
                  <span class="settings-row__desc">
                    条；保存事件日志用，改小会减少可回看的事件数量。
                  </span>
                </div>
                <div class="settings-row__control">
                  <ElInputNumber
                    v-model="draft.eventBufferSize"
                    :min="1"
                    :step="100"
                    controls-position="right"
                    aria-label="事件缓冲上限"
                  />
                </div>
              </div>
              <div class="settings-row">
                <div class="settings-row__label">
                  <span class="settings-row__name">单条报文上限</span>
                  <span class="settings-row__desc">
                    {{ formatBytes(draft.maxFrameBytes) }}；超限截断并标记 truncated，不确定就保持默认。
                  </span>
                </div>
                <div class="settings-row__control">
                  <ElInputNumber
                    v-model="draft.maxFrameBytes"
                    :min="1"
                    :step="1024"
                    controls-position="right"
                    aria-label="单条报文上限"
                  />
                </div>
              </div>
            </div>
          </section>

          <section v-else class="settings-card settings-card--algo">
            <div class="settings-card__body settings-card__body--algo">
              <AlgorithmManager />
            </div>
          </section>
        </template>
      </div>
    </div>
  </section>
</template>

<style scoped>
.settings-view {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  overflow: hidden;
}

.settings-view__head {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  height: 48px;
  padding: 0 16px;
  background: var(--nw-bg-surface);
  border-bottom: 1px solid var(--nw-border);
}

.settings-view__title {
  font-size: 15px;
  font-weight: 600;
}

.settings-view__body {
  flex: 1;
  min-height: 0;
  display: flex;
}

.settings-nav {
  flex: none;
  width: 200px;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 8px;
  background: #f8fafc;
  border-right: 1px solid var(--nw-border);
}

.settings-nav__group + .settings-nav__group {
  margin-top: 10px;
}

.settings-nav__group-label {
  padding: 0 10px 4px;
  font-size: 11px;
  color: var(--nw-text-disabled);
  letter-spacing: 0.4px;
}

.settings-nav__item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 34px;
  padding: 0 10px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--nw-text-secondary);
  font: inherit;
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}

.settings-nav__item:hover {
  background: #f1f5f9;
}

.settings-nav__item--active {
  background: #eff5fe;
  color: var(--nw-color-primary);
  font-weight: 500;
  box-shadow: inset 2px 0 0 var(--nw-color-primary);
}

.settings-nav__icon {
  flex: none;
  width: 16px;
  height: 16px;
}

.settings-nav__label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.settings-content {
  flex: 1;
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  padding: 16px 20px 20px;
}

.settings-content--fill {
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.settings-content__alert {
  margin-bottom: 10px;
}

.settings-view__empty {
  padding: 24px;
  text-align: center;
  color: var(--nw-text-disabled);
}

.settings-toolbar {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}

.settings-toolbar__hint {
  flex: 1;
  min-width: 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.settings-toolbar :deep(.el-button + .el-button) {
  margin-left: 0;
}

.settings-card {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  background: var(--nw-bg-surface);
  overflow: hidden;
}

.settings-card--algo {
  flex: 1;
  min-height: 0;
}

.settings-card__body {
  display: flex;
  flex-direction: column;
}

.settings-card__body--algo {
  flex: 1;
  min-height: 0;
  padding: 10px 12px 12px;
}

.settings-row {
  display: grid;
  grid-template-columns: minmax(240px, 1fr) minmax(0, 420px);
  gap: 24px;
  align-items: center;
  padding: 12px 16px;
}

.settings-row + .settings-row {
  border-top: 1px solid var(--nw-border);
}

.settings-row__label {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.settings-row__name {
  font-size: 13px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.settings-row__desc {
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.settings-row__control {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  min-width: 0;
  width: 100%;
}

.settings-row__control.settings-row__control--stack {
  flex-direction: column;
  align-items: flex-end;
  gap: 6px;
}

.settings-row__action {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.settings-row__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
  white-space: nowrap;
}

.settings-row__control :deep(.el-input) {
  width: 100%;
}

.settings-row__control :deep(.el-input-number) {
  flex: none;
  width: 180px;
}

.settings-row__text {
  max-width: 100%;
  font-size: 12px;
  color: var(--nw-text-secondary);
  text-align: right;
}

.settings-row__text--mono {
  font-family: Consolas, monospace;
}

.settings-row__path {
  display: block;
  max-width: 100%;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: Consolas, monospace;
  font-size: 12px;
  color: var(--nw-text-secondary);
  text-align: right;
}

@media (max-width: 1100px) {
  .settings-row {
    grid-template-columns: minmax(220px, 1fr) minmax(0, 360px);
    gap: 16px;
  }
}
</style>
