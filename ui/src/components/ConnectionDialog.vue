<script setup lang="ts">
/** 连接新建 / 编辑对话框。 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElCollapse,
  ElCollapseItem,
  ElDialog,
  ElForm,
  ElFormItem,
  ElInput,
  ElOption,
  ElSelect,
  ElSwitch,
  ElTag,
} from "element-plus";
import { getPack } from "../api/commands";
import type {
  ConnectionFormInput,
  ConnectionView,
  FramingConfig,
  PackSummary,
  VariableDef,
} from "../types";

const props = defineProps<{
  modelValue: boolean;
  editing: ConnectionView | null;
  packs: PackSummary[];
  saving: boolean;
}>();

const emit = defineEmits<{
  (event: "update:modelValue", value: boolean): void;
  (
    event: "submit",
    value: ConnectionFormInput,
    options?: { stopFirst?: boolean },
  ): void;
}>();

const visible = computed({
  get: () => props.modelValue,
  set: (value: boolean) => emit("update:modelValue", value),
});

const isEdit = computed(() => props.editing !== null);

const RUNNING_STATES = new Set([
  "CONNECTED",
  "LISTENING",
  "CONNECTING",
  "CLOSING",
]);
const isRunning = computed(
  () =>
    props.editing !== null && RUNNING_STATES.has(props.editing.status.state),
);

const PROTOCOLS = [
  { value: "tcp_client", label: "TCP 客户端" },
  { value: "tcp_server", label: "TCP 服务端" },
  { value: "udp_client", label: "UDP 客户端" },
  { value: "udp_server", label: "UDP 服务端" },
];

const FRAMINGS = [
  { value: "", label: "默认（跟随协议包）" },
  { value: "RAW", label: "RAW（按读取块）" },
  { value: "LENGTH_PREFIX", label: "长度前缀" },
  { value: "LINE", label: "行分隔符" },
];

const name = ref("");
const protocol = ref("tcp_client");
const host = ref("127.0.0.1");
const port = ref("9000");
const localAddress = ref("");
const localPort = ref("");
const bindAddress = ref("0.0.0.0");
const packId = ref("");
const framingKind = ref("");
const headerHex = ref("");
const lengthOffset = ref("0");
const lengthBytes = ref("2");
const lengthEndian = ref("BE");
const lengthIncludesHeader = ref(true);
const lengthIncludesLengthField = ref(true);
const lengthAdjust = ref("0");
const maxFrameBytes = ref("1048576");
const delimiterHex = ref("0d0a");
const keepDelimiter = ref(false);
const autoReconnect = ref(false);
const reconnectDelayMs = ref("3000");
const aiManaged = ref(false);
const formError = ref("");
const advancedOpen = ref<string[]>([]);
const scrollNeeded = ref(false);
const errorRef = ref<HTMLElement | null>(null);
const nameInvalid = ref(false);
let scrollFrame = 0;

/** 根据内容实际高度决定是否允许弹窗主体滚动，避免内容没超出也一直显示滚动条。 */
async function refreshScrollNeed(): Promise<void> {
  await nextTick();
  if (!props.modelValue) {
    scrollNeeded.value = false;
    return;
  }
  const body = document.querySelector<HTMLElement>(
    ".connection-dialog .el-dialog__body",
  );
  if (!body) {
    return;
  }
  scrollNeeded.value = body.scrollHeight > body.clientHeight + 2;
}

function scheduleScrollCheck(): void {
  if (scrollFrame) {
    window.cancelAnimationFrame(scrollFrame);
  }
  scrollFrame = window.requestAnimationFrame(() => {
    scrollFrame = 0;
    void refreshScrollNeed();
  });
}

watch(formError, async (value) => {
  if (!value) {
    return;
  }
  await nextTick();
  errorRef.value?.scrollIntoView({ block: "nearest" });
  scheduleScrollCheck();
});

watch(name, (value) => {
  if (value.trim()) {
    nameInvalid.value = false;
  }
});

onMounted(() => {
  window.addEventListener("resize", scheduleScrollCheck);
});

onBeforeUnmount(() => {
  window.removeEventListener("resize", scheduleScrollCheck);
  if (scrollFrame) {
    window.cancelAnimationFrame(scrollFrame);
    scrollFrame = 0;
  }
});

/** 连接变量输入行；名称与说明来自协议包变量面板。 */
interface ConnVarRow {
  variable: VariableDef;
  value: string;
}

const connVarRows = ref<ConnVarRow[]>([]);
const connVarsLoading = ref(false);
const packNotices = ref<string[]>([]);
const staleValues = ref<Array<{ name: string; label: string; value: string }>>(
  [],
);
const missingNames = ref<Set<string>>(new Set());
const varsSection = ref<HTMLElement | null>(null);
const packVariables = ref<VariableDef[]>([]);

watch(
  [
    advancedOpen,
    packId,
    connVarsLoading,
    () => connVarRows.value.length,
    () => staleValues.value.length,
    formError,
  ],
  () => scheduleScrollCheck(),
  { deep: true, flush: "post" },
);

const hasPack = computed(() => packId.value.trim() !== "");
const hasNetworkAddress = computed(
  () => protocol.value === "tcp_client" || protocol.value === "udp_client",
);
const connectionRole = computed<"CLIENT" | "SERVER">(() =>
  hasNetworkAddress.value ? "CLIENT" : "SERVER",
);
const isServerProtocol = computed(
  () => protocol.value === "tcp_server" || protocol.value === "udp_server",
);
const roleLabel = computed(() =>
  connectionRole.value === "CLIENT" ? "客户端" : "服务端",
);

/** 变量是否适用于指定连接端；缺省按客户端处理。 */
function appliesToRole(
  variable: VariableDef,
  role: "CLIENT" | "SERVER",
): boolean {
  const scope = variable.scope ?? "CLIENT";
  return scope === "BOTH" || scope === role;
}

const visibleVariables = computed(() =>
  packVariables.value.filter(
    (item) =>
      item.kind === "CONNECTION" &&
      item.name.trim() !== "" &&
      appliesToRole(item, connectionRole.value),
  ),
);

function variableLabel(variable: VariableDef): string {
  return variable.nameZh?.trim() || variable.name;
}

/** 包默认值文本；没有默认值就是必填。 */
function defaultText(variable: VariableDef): string {
  if (variable.value === undefined || variable.value === null) {
    return "";
  }
  return String(variable.value).trim();
}

function isRequired(variable: VariableDef): boolean {
  return defaultText(variable) === "";
}

async function loadPackVariables(packIdValue: string): Promise<VariableDef[]> {
  if (!packIdValue.trim()) {
    return [];
  }
  try {
    const pack = await getPack(packIdValue);
    return pack.variables ?? [];
  } catch {
    return [];
  }
}

/** 按变量清单重建输入行，保留仍适用的旧值。 */
function buildRows(
  variables: VariableDef[],
  values: Record<string, string>,
  role: "CLIENT" | "SERVER",
): {
  rows: ConnVarRow[];
  dropped: Array<{ name: string; label: string; value: string }>;
} {
  const rows = variables
    .filter((variable) => variable.kind === "CONNECTION")
    .filter((variable) => variable.name.trim() !== "")
    .filter((variable) => appliesToRole(variable, role))
    .map((variable) => ({
      variable,
      value: values[variable.name] ?? "",
    }));
  const declared = new Set(rows.map((row) => row.variable.name));
  const dropped = Object.keys(values)
    .filter((name) => !declared.has(name))
    .map((name) => ({
      name,
      label:
        variables.find((variable) => variable.name === name)?.nameZh?.trim() ||
        name,
      value: values[name] ?? "",
    }));
  return { rows, dropped };
}

function asString(value: unknown, fallback = ""): string {
  if (typeof value === "string") {
    return value;
  }
  if (typeof value === "number") {
    return String(value);
  }
  return fallback;
}

function asBool(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function readFraming(framing: FramingConfig | null): void {
  if (!framing) {
    framingKind.value = "";
    return;
  }
  framingKind.value = framing.kind;
  const params = framing.params ?? {};
  if (framing.kind === "LENGTH_PREFIX") {
    headerHex.value = asString(params.headerHex);
    lengthOffset.value = asString(params.lengthOffset, "0");
    lengthBytes.value = asString(params.lengthBytes, "2");
    lengthEndian.value = asString(params.lengthEndian, "BE");
    lengthIncludesHeader.value = asBool(params.lengthIncludesHeader, true);
    lengthIncludesLengthField.value = asBool(
      params.lengthIncludesLengthField,
      true,
    );
    lengthAdjust.value = asString(params.lengthAdjust, "0");
    maxFrameBytes.value = asString(params.maxFrameBytes, "1048576");
  } else if (framing.kind === "LINE") {
    delimiterHex.value = asString(params.delimiterHex, "0d0a");
    keepDelimiter.value = asBool(params.keepDelimiter, false);
    maxFrameBytes.value = asString(params.maxFrameBytes, "1048576");
  }
}

async function reset(): Promise<void> {
  formError.value = "";
  advancedOpen.value = [];
  nameInvalid.value = false;
  packNotices.value = [];
  staleValues.value = [];
  missingNames.value = new Set();
  const view = props.editing;
  const config = view?.config;
  name.value = config?.name ?? "";
  protocol.value = config?.protocol ?? "tcp_client";
  const params = config?.params ?? {};
  host.value = asString(params.host, "127.0.0.1");
  port.value = asString(params.port, "9000");
  localAddress.value = asString(params.localAddress);
  localPort.value = asString(params.localPort);
  bindAddress.value = asString(params.bindAddress, "0.0.0.0");
  packId.value = config?.protocolPackId ?? "";
  readFraming(config?.framing ?? null);
  autoReconnect.value = config?.autoReconnect ?? false;
  reconnectDelayMs.value = asString(config?.reconnectDelayMs, "3000");
  aiManaged.value = config?.aiManaged ?? false;

  connVarsLoading.value = true;
  try {
    const variables = await loadPackVariables(packId.value);
    const values = { ...(config?.vars ?? {}) };
    packVariables.value = variables;
    const built = buildRows(variables, values, connectionRole.value);
    connVarRows.value = built.rows;
    staleValues.value = built.dropped;
  } finally {
    connVarsLoading.value = false;
  }
}

/** 换包：清单整体替换，新包用不到的值自动清除并告知。 */
async function onPackChange(nextPackId: string): Promise<void> {
  formError.value = "";
  packNotices.value = [];
  missingNames.value = new Set();
  const previousValues: Record<string, string> = {};
  for (const row of connVarRows.value) {
    previousValues[row.variable.name] = row.value;
  }
  const previousLabels = new Map(
    connVarRows.value.map((row) => [
      row.variable.name,
      variableLabel(row.variable),
    ]),
  );
  for (const stale of staleValues.value) {
    previousValues[stale.name] = stale.value;
    if (!previousLabels.has(stale.name)) {
      previousLabels.set(stale.name, stale.label);
    }
  }

  connVarsLoading.value = true;
  try {
    const variables = await loadPackVariables(nextPackId);
    packVariables.value = variables;
    const built = buildRows(variables, previousValues, connectionRole.value);
    connVarRows.value = built.rows;
    staleValues.value = [];
    const notices: string[] = [];
    for (const dropped of built.dropped) {
      notices.push(
        `已清除新协议包用不到的变量「${
          previousLabels.get(dropped.name) || dropped.name
        }」`,
      );
    }
    if (nextPackId.trim() === "" && Object.keys(previousValues).length > 0) {
      notices.push("未选择协议包，连接变量已全部清除");
    }
    packNotices.value = notices;
  } finally {
    connVarsLoading.value = false;
  }
}

/** 切换协议端：按新连接角色重建变量清单，不适用的旧值自动清除并告知。 */
function onProtocolChange(): void {
  formError.value = "";
  packNotices.value = [];
  missingNames.value = new Set();
  if (!hasPack.value) {
    connVarRows.value = [];
    staleValues.value = [];
    return;
  }
  const previousValues: Record<string, string> = {};
  const previousLabels = new Map<string, string>();
  for (const row of connVarRows.value) {
    previousValues[row.variable.name] = row.value;
    previousLabels.set(row.variable.name, variableLabel(row.variable));
  }
  for (const stale of staleValues.value) {
    previousValues[stale.name] = stale.value;
    if (!previousLabels.has(stale.name)) {
      previousLabels.set(stale.name, stale.label);
    }
  }
  const built = buildRows(packVariables.value, previousValues, connectionRole.value);
  connVarRows.value = built.rows;
  staleValues.value = [];
  packNotices.value = built.dropped.map(
    (dropped) =>
      `切换为${roleLabel.value}后，已清除不适用此端的变量「${
        previousLabels.get(dropped.name) || dropped.name
      }」`,
  );
}

/** 一键清理协议包已不再需要的旧值。 */
function clearStaleValues(): void {
  if (staleValues.value.length === 0) {
    return;
  }
  const names = staleValues.value.map((item) => item.label || item.name);
  staleValues.value = [];
  packNotices.value = [`已清理协议包不再需要的变量：${names.join("、")}`];
}

watch(
  () => props.modelValue,
  (open) => {
    if (open) {
      void reset().then(() => {
        window.setTimeout(scheduleScrollCheck, 40);
      });
    }
  },
);

function isHex(text: string): boolean {
  const clean = text.replace(/\s+/g, "");
  return clean.length % 2 === 0 && /^[0-9a-fA-F]*$/.test(clean);
}

function parsePort(text: string, label: string): number | string {
  const value = Number(text);
  if (!Number.isInteger(value) || value < 1 || value > 65535) {
    return `${label}必须是 1-65535 的整数`;
  }
  return value;
}

function buildFraming(): FramingConfig | null | string {
  if (!framingKind.value) {
    return null;
  }
  if (framingKind.value === "RAW") {
    return { kind: "RAW", params: {} };
  }
  if (framingKind.value === "LENGTH_PREFIX") {
    if (headerHex.value.trim() && !isHex(headerHex.value)) {
      return "长度前缀帧头必须是合法 HEX";
    }
    const offset = Number(lengthOffset.value);
    const bytes = Number(lengthBytes.value);
    const adjust = Number(lengthAdjust.value);
    const max = Number(maxFrameBytes.value);
    if (!Number.isInteger(offset) || offset < 0) {
      return "长度字段偏移必须是不小于 0 的整数";
    }
    if (!Number.isInteger(bytes) || bytes < 1 || bytes > 8) {
      return "长度字段字节数必须是 1-8";
    }
    if (!Number.isInteger(adjust)) {
      return "长度补偿必须为整数";
    }
    if (!Number.isInteger(max) || max <= 0) {
      return "最大帧长必须是正整数";
    }
    const params: Record<string, unknown> = {
      lengthOffset: offset,
      lengthBytes: bytes,
      lengthEndian: lengthEndian.value,
      lengthIncludesHeader: lengthIncludesHeader.value,
      lengthIncludesLengthField: lengthIncludesLengthField.value,
      lengthAdjust: adjust,
      maxFrameBytes: max,
    };
    const header = headerHex.value.replace(/\s+/g, "");
    if (header) {
      params.headerHex = header;
    }
    return { kind: "LENGTH_PREFIX", params };
  }
  if (!isHex(delimiterHex.value) || !delimiterHex.value.trim()) {
    return "行分隔符必须是合法且非空的 HEX";
  }
  const max = Number(maxFrameBytes.value);
  if (!Number.isInteger(max) || max <= 0) {
    return "最大帧长必须是正整数";
  }
  return {
    kind: "LINE",
    params: {
      delimiterHex: delimiterHex.value.replace(/\s+/g, ""),
      keepDelimiter: keepDelimiter.value,
      maxFrameBytes: max,
    },
  };
}

function submit(): void {
  formError.value = "";
  if (!name.value.trim()) {
    nameInvalid.value = true;
    formError.value = "请填写连接名称";
    return;
  }
  nameInvalid.value = false;
  const params: Record<string, unknown> = {};
  const portValue = parsePort(port.value, "端口");
  if (typeof portValue === "string") {
    formError.value = portValue;
    return;
  }
  if (hasNetworkAddress.value) {
    if (!host.value.trim()) {
      formError.value = "请填写目标地址";
      return;
    }
    params.host = host.value.trim();
    params.port = portValue;
    if (localAddress.value.trim()) {
      params.localAddress = localAddress.value.trim();
    }
    if (localPort.value.trim()) {
      const local = parsePort(localPort.value, "本地端口");
      if (typeof local === "string") {
        formError.value = local;
        return;
      }
      params.localPort = local;
    }
  } else {
    if (!bindAddress.value.trim()) {
      formError.value = "请填写监听地址";
      return;
    }
    params.bindAddress = bindAddress.value.trim();
    params.port = portValue;
  }

  const framing = buildFraming();
  if (typeof framing === "string") {
    formError.value = framing;
    return;
  }
  const delay = Number(reconnectDelayMs.value);
  if (!Number.isInteger(delay) || delay < 0) {
    formError.value = "重连间隔必须是不小于 0 的整数毫秒数";
    return;
  }

  const vars: Record<string, string> = {};
  const missing: string[] = [];
  missingNames.value = new Set();
  for (const row of connVarRows.value) {
    const variable = row.variable;
    const label = variableLabel(variable);
    const raw = row.value;
    const text = raw.trim();
    if (!text) {
      if (isRequired(variable)) {
        missing.push(label);
        missingNames.value.add(variable.name);
      }
      continue;
    }
    if (text.includes("${")) {
      formError.value = `「${label}」的值不能包含占位符，请直接填写实际内容`;
      return;
    }
    if (text.length > 256) {
      formError.value = `「${label}」的值不能超过 256 个字符`;
      return;
    }
    vars[variable.name] = raw;
  }
  if (missing.length > 0) {
    formError.value = `请先填写必填项：${missing.join("、")}`;
    void nextTick(() => {
      const target = varsSection.value?.querySelector<HTMLElement>(
        '[data-missing="true"]',
      );
      target?.scrollIntoView({ block: "center" });
    });
    return;
  }

  emit(
    "submit",
    {
      name: name.value.trim(),
      protocol: protocol.value,
      params,
      protocolPackId: packId.value || null,
      framing,
      autoReconnect: autoReconnect.value,
      reconnectDelayMs: delay,
      aiManaged: aiManaged.value,
      vars,
    },
    { stopFirst: isRunning.value },
  );
}
</script>

<template>
  <ElDialog
    v-model="visible"
    :title="isEdit ? '编辑连接' : '新建连接'"
    width="900px"
    top="5vh"
    :class="[
      'connection-dialog',
      { 'connection-dialog--scroll': scrollNeeded },
    ]"
  >
    <ElForm label-width="84px" label-position="right">
      <ElAlert
        v-if="isRunning"
        class="connection-dialog__running-alert"
        title="连接正在运行，修改配置需先停止连接"
        type="warning"
        show-icon
        :closable="false"
      />
      <div class="form-grid">
        <ElFormItem
          label="名称"
          required
          :class="{ 'is-invalid': nameInvalid }"
        >
          <ElInput v-model="name" maxlength="64" placeholder="例如：设备心跳" />
        </ElFormItem>
        <ElFormItem label="协议" required>
          <ElSelect
            v-model="protocol"
            class="full-width"
            @change="onProtocolChange"
          >
            <ElOption
              v-for="item in PROTOCOLS"
              :key="item.value"
              :label="item.label"
              :value="item.value"
            />
          </ElSelect>
        </ElFormItem>

        <template v-if="hasNetworkAddress">
          <ElFormItem label="目标地址" required>
            <ElInput v-model="host" placeholder="主机名或 IP" />
          </ElFormItem>
          <ElFormItem label="目标端口" required>
            <ElInput v-model="port" placeholder="1-65535" />
          </ElFormItem>
        </template>
        <template v-else>
          <ElFormItem label="监听地址" required>
            <ElInput v-model="bindAddress" placeholder="0.0.0.0" />
          </ElFormItem>
          <ElFormItem label="监听端口" required>
            <ElInput v-model="port" placeholder="1-65535" />
          </ElFormItem>
        </template>

        <ElFormItem label="协议包" class="form-grid__full">
          <ElSelect
            v-model="packId"
            clearable
            class="full-width"
            placeholder="不解析"
            @change="(value: string) => void onPackChange(value ?? '')"
          >
            <ElOption
              v-for="pack in packs"
              :key="pack.id"
              :label="`${pack.name}（${pack.id}）`"
              :value="pack.id"
            />
          </ElSelect>
          <div class="form-hint">
            协议包决定连接可以填哪些变量；换包或切换协议时变量清单会跟着替换。
          </div>
        </ElFormItem>
      </div>

      <div
        v-if="hasPack && (packNotices.length > 0 || staleValues.length > 0)"
        class="conn-vars conn-vars--notice"
      >
        <ElAlert
          v-for="notice in packNotices"
          :key="notice"
          class="conn-vars__notice"
          :title="notice"
          type="warning"
          :closable="false"
          show-icon
        />
        <ElAlert
          v-if="staleValues.length > 0"
          class="conn-vars__notice"
          type="warning"
          :closable="false"
          show-icon
        >
          <div>
            协议包已不再需要
            {{ staleValues.map((item) => `「${item.label}」`).join("、") }}
            这些旧值。
          </div>
          <ElButton size="small" type="warning" plain @click="clearStaleValues">
            一键清理
          </ElButton>
        </ElAlert>
      </div>

      <div
        v-if="hasPack && (connVarsLoading || visibleVariables.length > 0)"
        ref="varsSection"
        class="conn-vars"
      >
        <div class="conn-vars__head">
          <div class="conn-vars__heading">
            <span class="conn-vars__title">{{ roleLabel }}参数</span>
            <span class="conn-vars__pack">
              来自协议包「{{ packs.find((pack) => pack.id === packId)?.name ?? packId }}」
            </span>
          </div>
        </div>
        <div class="conn-vars__hint">
          变量在协议包的「变量」面板里声明，这里只填本连接的值；同一个协议包用于多台设备时，各连接填各自的值。
          <template v-if="isServerProtocol">
            服务端连接的设备参数会自动取上行报文中同名字段；若上下行同名字段格式不同（如 U8 与 BCD），请在协议包中拆成不同变量名，避免发送时报格式错误。
          </template>
        </div>
        <div v-if="connVarsLoading" class="conn-vars__empty">
          正在读取协议包变量…
        </div>
        <table v-else class="conn-vars__table">
          <thead>
            <tr>
              <th class="conn-vars__col-name">变量</th>
              <th class="conn-vars__col-required">必填</th>
              <th class="conn-vars__col-value">填写值</th>
              <th class="conn-vars__col-desc">说明</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="(row, index) in connVarRows"
              :key="row.variable.name"
              :class="{
                'conn-vars__row--missing': missingNames.has(row.variable.name),
              }"
              :data-missing="missingNames.has(row.variable.name)"
            >
              <td class="conn-vars__col-name">
                <div class="conn-vars__name-main">
                  {{ variableLabel(row.variable) }}
                </div>
                <div
                  v-if="row.variable.nameZh"
                  class="conn-vars__name-code"
                >
                  {{ row.variable.name }}
                </div>
              </td>
              <td class="conn-vars__col-required">
                <ElTag
                  size="small"
                  :type="isRequired(row.variable) ? 'danger' : 'info'"
                >
                  {{ isRequired(row.variable) ? "必填" : "选填" }}
                </ElTag>
              </td>
              <td class="conn-vars__col-value">
                <ElInput
                  v-model="row.value"
                  size="small"
                  class="conn-vars__value"
                  :placeholder="
                    defaultText(row.variable)
                      ? `默认：${defaultText(row.variable)}`
                      : `请填写${variableLabel(row.variable)}`
                  "
                  :aria-label="`连接变量 ${variableLabel(row.variable)}`"
                  :data-var-index="index"
                  @input="missingNames.delete(row.variable.name)"
                />
                <div
                  v-if="missingNames.has(row.variable.name)"
                  class="conn-vars__missing"
                >
                  必填，请填写
                </div>
              </td>
              <td class="conn-vars__col-desc">
                {{ row.variable.description || "—" }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <ElCollapse v-model="advancedOpen" class="advanced">
        <ElCollapseItem title="高级设置" name="advanced">
          <template v-if="hasNetworkAddress">
            <ElFormItem label="本地地址">
              <ElInput v-model="localAddress" placeholder="可选，留空由系统分配" />
            </ElFormItem>
            <ElFormItem label="本地端口">
              <ElInput v-model="localPort" placeholder="可选" />
            </ElFormItem>
          </template>

          <ElFormItem label="分帧">
            <ElSelect v-model="framingKind" class="full-width">
              <ElOption
                v-for="item in FRAMINGS"
                :key="item.value"
                :label="item.label"
                :value="item.value"
              />
            </ElSelect>
          </ElFormItem>

          <template v-if="framingKind === 'LENGTH_PREFIX'">
            <ElFormItem label="长度偏移">
              <ElInput v-model="lengthOffset" placeholder="0" />
            </ElFormItem>
            <ElFormItem label="长度字节数">
              <ElInput v-model="lengthBytes" placeholder="1-8" />
            </ElFormItem>
            <ElFormItem label="长度字节序">
              <ElSelect v-model="lengthEndian" class="full-width">
                <ElOption label="大端 BE" value="BE" />
                <ElOption label="小端 LE" value="LE" />
              </ElSelect>
            </ElFormItem>
            <ElFormItem label="帧头 HEX">
              <ElInput v-model="headerHex" placeholder="可选，例如 aa55" />
            </ElFormItem>
            <ElFormItem label="长度含帧头">
              <ElSwitch v-model="lengthIncludesHeader" />
            </ElFormItem>
            <ElFormItem label="长度含长度字段">
              <ElSwitch v-model="lengthIncludesLengthField" />
            </ElFormItem>
            <ElFormItem label="长度补偿">
              <ElInput v-model="lengthAdjust" placeholder="可为负数，默认 0" />
            </ElFormItem>
            <ElFormItem label="最大帧长">
              <ElInput v-model="maxFrameBytes" placeholder="1048576" />
            </ElFormItem>
          </template>

          <template v-if="framingKind === 'LINE'">
            <ElFormItem label="分隔符 HEX" required>
              <ElInput v-model="delimiterHex" placeholder="例如 0d0a" />
            </ElFormItem>
            <ElFormItem label="保留分隔符">
              <ElSwitch v-model="keepDelimiter" />
            </ElFormItem>
            <ElFormItem label="最大帧长">
              <ElInput v-model="maxFrameBytes" placeholder="1048576" />
            </ElFormItem>
          </template>

          <ElFormItem label="自动重连">
            <ElSwitch v-model="autoReconnect" />
          </ElFormItem>
          <ElFormItem v-if="autoReconnect" label="重连间隔">
            <ElInput v-model="reconnectDelayMs" placeholder="毫秒，默认 3000" />
          </ElFormItem>
          <ElFormItem label="AI 托管">
            <ElSwitch v-model="aiManaged" />
            <span class="form-hint form-hint--inline">
              托管期间不触发自动回复规则。
            </span>
          </ElFormItem>
        </ElCollapseItem>
      </ElCollapse>

      <div v-if="formError" ref="errorRef" class="dialog-error">
        <ElAlert :title="formError" type="error" show-icon :closable="false" />
      </div>
    </ElForm>

    <template #footer>
      <ElButton @click="visible = false">取消</ElButton>
      <ElButton type="primary" :loading="saving" @click="submit">
        {{ isRunning ? "停止并保存" : isEdit ? "保存" : "创建" }}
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

.form-hint--inline {
  margin-top: 0;
  margin-left: 8px;
}

.connection-dialog__running-alert {
  margin-bottom: 12px;
}

.form-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  column-gap: 18px;
}

.form-grid > * {
  min-width: 0;
}

.form-grid__full {
  grid-column: 1 / -1;
}

.form-grid .is-invalid :deep(.el-input__wrapper),
.form-grid .is-invalid :deep(.el-select__wrapper) {
  box-shadow: 0 0 0 1px var(--nw-color-danger) inset;
}

.dialog-error {
  margin-top: 4px;
}

.advanced {
  margin-top: 4px;
  border-top: 1px solid var(--nw-border);
  border-bottom: none;
}

.conn-vars {
  margin: 0 0 14px;
  padding: 10px 12px 12px;
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  background: #fbfcfd;
}

.conn-vars--notice {
  padding: 0;
  border: none;
  background: transparent;
}

.conn-vars__head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
}

.conn-vars__heading {
  display: flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.conn-vars__title {
  font-size: 13px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.conn-vars__pack {
  font-size: 11px;
  color: var(--nw-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.conn-vars__hint {
  margin-top: 4px;
  margin-bottom: 8px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.conn-vars__notice {
  margin: 6px 0;
}

.conn-vars__notice :deep(.el-alert__content) {
  display: flex;
  flex-direction: column;
  gap: 6px;
  align-items: flex-start;
}

.conn-vars__table {
  width: 100%;
  border-collapse: separate;
  border-spacing: 0;
  table-layout: fixed;
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  overflow: hidden;
  background: #fff;
}

.conn-vars__table th,
.conn-vars__table td {
  padding: 8px 10px;
  text-align: left;
  vertical-align: top;
  border-bottom: 1px solid #eef1f5;
}

.conn-vars__table th {
  background: #f5f7fa;
  font-size: 12px;
  font-weight: 500;
  color: var(--nw-text-secondary);
  vertical-align: middle;
}

.conn-vars__table tbody tr:last-child td {
  border-bottom: none;
}

.conn-vars__col-name {
  width: 150px;
}

.conn-vars__col-required {
  width: 64px;
}

.conn-vars__col-value {
  width: 280px;
}

.conn-vars__col-desc {
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
  word-break: break-word;
}

.conn-vars__row--missing td {
  background: #fff6f6;
}

.conn-vars__row--missing .conn-vars__value :deep(.el-input__wrapper) {
  box-shadow: 0 0 0 1px var(--nw-color-danger) inset;
}

.conn-vars__name-main {
  font-size: 13px;
  font-weight: 600;
  line-height: 1.4;
  color: var(--nw-text-primary);
  word-break: break-word;
}

.conn-vars__name-code {
  margin-top: 2px;
  font-family: Consolas, monospace;
  font-size: 11px;
  color: var(--nw-text-disabled);
  word-break: break-all;
}

.conn-vars__value {
  width: 100%;
}

.conn-vars__missing {
  margin-top: 3px;
  font-size: 11px;
  line-height: 1.4;
  color: var(--nw-color-danger);
}

.conn-vars__empty {
  margin-top: 2px;
  font-size: 12px;
  color: var(--nw-text-disabled);
}
</style>

<style>
.connection-dialog .el-dialog__body {
  max-height: calc(100vh - 210px);
  overflow-y: hidden;
  padding-bottom: 8px;
}

.connection-dialog--scroll .el-dialog__body {
  overflow-y: auto;
}

.connection-dialog .el-form-item {
  margin-bottom: 14px;
}
</style>
