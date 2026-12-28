<script setup lang="ts">
/** 发送区：手工内容与模板两种来源、目标选择与非法 HEX 前端拦截。 */
import { computed, onBeforeUnmount, onMounted, onUnmounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElInput,
  ElInputNumber,
  ElOption,
  ElRadioButton,
  ElRadioGroup,
  ElSelect,
  ElTag,
} from "element-plus";
import {
  buildFrame,
  getPack,
  listTemplates,
  normalizeError,
  sendMessage,
} from "../api/commands";
import { onDataChanged } from "../api/events";
import { useConnections } from "../composables/useConnections";
import { useEvents } from "../composables/useEvents";
import { usePeriodicTasks } from "../composables/usePeriodicTasks";
import {
  getSendDraft,
  saveSendDraft,
  type SendDraft,
} from "../composables/useSendDrafts";
import PeriodicTaskDialog from "./PeriodicTaskDialog.vue";
import ConnectionPeriodicDialog from "./ConnectionPeriodicDialog.vue";
import type {
  BitfieldSpec,
  BuildFrameResult,
  Peer,
  ProtocolPack,
  SendMessageInput,
  SendMode,
  SendTargetInput,
  TemplateInfo,
  FieldSpec,
  PeriodicTask,
} from "../types";
import { decodeBase64Text } from "../utils/base64";
import { compactHex, formatHex, hexByteLength, isValidHex } from "../utils/hex";
import { TEMPLATE_SCALE_HINT } from "../wizard/options";

const props = defineProps<{
  connectionId: string | null;
  packId: string | null;
  peers: Peer[];
}>();

const { reportError } = useEvents();
const { selected } = useConnections();
const { tasks: periodicTasks, refresh: refreshPeriodicTasks } =
  usePeriodicTasks();

const SERVER_PROTOCOLS = new Set(["tcp_server", "udp_server"]);
const isServerConnection = computed(() =>
  SERVER_PROTOCOLS.has(selected.value?.config.protocol ?? ""),
);

const quickDialogVisible = ref(false);
const quickBaseTask = ref<PeriodicTask | null>(null);
const quickSummary = ref("");
const periodicManageVisible = ref(false);

function openPeriodicManage(): void {
  periodicManageVisible.value = true;
}

const connectionPeriodicTasks = computed(() =>
  periodicTasks.value.filter((task) => task.connectionId === props.connectionId),
);
const periodicRunningCount = computed(
  () => connectionPeriodicTasks.value.filter((task) => task.running).length,
);
const periodicEnabledCount = computed(
  () => connectionPeriodicTasks.value.filter((task) => task.enabled).length,
);
const periodicButtonLabel = computed(() => {
  const count = connectionPeriodicTasks.value.length;
  if (count === 0) {
    return "定时发送";
  }
  if (periodicRunningCount.value > 0) {
    return `定时发送中（${periodicRunningCount.value}）`;
  }
  return `定时任务（${count}）`;
});
const periodicActive = computed(
  () => periodicRunningCount.value > 0 || periodicEnabledCount.value > 0,
);

/** 协议包是否声明了客户端适用的连接变量（服务端模板按目标设备取值）。 */
const packNeedsPeerVars = computed(() =>
  (packDetail.value?.variables ?? []).some(
    (variable) =>
      variable.kind === "CONNECTION" && (variable.scope ?? "CLIENT") !== "SERVER",
  ),
);

/** 服务端「默认目标」在发送区统一叫默认目标，具体行为由旁边提示解释。 */
const defaultTargetLabel = "默认目标";

/** 服务端默认目标的行为提示：单设备自动选中，多设备广播；模板按设备取值时需指定。 */
const defaultTargetHint = computed(() => {
  if (!isServerConnection.value || targetType.value !== "DEFAULT") {
    return "";
  }
  const count = props.peers.length;
  const requiresSingle =
    source.value === "template" && packNeedsPeerVars.value;
  if (count === 0) {
    return source.value === "template"
      ? "当前没有设备接入：可先预览模板，发送前需先让设备接入（或改用「手工内容」）。"
      : "当前没有设备接入：请等待设备接入后再发送。";
  }
  if (requiresSingle) {
    return count > 1
      ? `当前有 ${count} 个设备在线：本模板按设备参数组装，请先选择「指定 Peer」或「指定地址」。`
      : "当前只有 1 个设备在线，将自动发送给它。";
  }
  if (count > 1) {
    return `当前有 ${count} 个设备在线：默认目标将广播给全部在线设备。`;
  }
  return "";
});

const source = ref("manual");
const mode = ref("HEX");
const content = ref("");
const targetType = ref("DEFAULT");
const targetPeerId = ref("");
const targetAddress = ref("");
const templates = ref<TemplateInfo[]>([]);
const packDetail = ref<ProtocolPack | null>(null);
const templateId = ref("");
const valueInputs = ref<Record<string, string>>({});
const bitfieldInputs = ref<Record<string, Record<string, string>>>({});
const varInputs = ref<Record<string, string>>({});
const sending = ref(false);
const previewing = ref(false);
const preview = ref<BuildFrameResult | null>(null);
const lastResult = ref("");
const localError = ref("");

/** 按连接保存的发送草稿：切换连接或切换页面后回来不丢、也不串到别的连接。 */
let activeDraftConnectionId: string | null = null;

function snapshotDraft(): SendDraft {
  return {
    source: source.value,
    mode: mode.value as SendMode,
    content: content.value,
    targetType: targetType.value,
    targetPeerId: targetPeerId.value,
    targetAddress: targetAddress.value,
  };
}

function saveActiveDraft(): void {
  if (activeDraftConnectionId) {
    saveSendDraft(activeDraftConnectionId, snapshotDraft());
  }
}

function restoreDraft(connectionId: string | null): void {
  activeDraftConnectionId = connectionId;
  const draft = getSendDraft(connectionId);
  if (draft) {
    source.value =
      draft.source === "template" && props.packId ? "template" : "manual";
    mode.value = draft.mode;
    content.value = draft.content;
    targetType.value = draft.targetType;
    targetPeerId.value = draft.targetPeerId;
    targetAddress.value = draft.targetAddress;
  } else {
    source.value = "manual";
    mode.value = "HEX";
    content.value = "";
    targetType.value = "DEFAULT";
    targetPeerId.value = "";
    targetAddress.value = "";
  }
  preview.value = null;
}

const hasPack = computed(() => !!props.packId);
const selectedTemplate = computed(
  () => templates.value.find((item) => item.id === templateId.value) ?? null,
);
const templateRequiresRx = computed(
  () => source.value === "template" && selectedTemplate.value?.requiresRx === true,
);
const INTEGER_KINDS = new Set([
  "U8",
  "U16BE",
  "U16LE",
  "U32BE",
  "U32LE",
  "U64BE",
  "U64LE",
  "I8",
  "I16BE",
  "I16LE",
  "I32BE",
  "I32LE",
  "I64BE",
  "I64LE",
]);

/** 有缩放的整数字段在固定值输入下方提示填写显示值。 */
function showsScaleHint(field: FieldSpec): boolean {
  if (!INTEGER_KINDS.has(field.kind)) {
    return false;
  }
  return (
    (field.scale !== null && field.scale !== undefined) ||
    (field.scaleOffset !== null && field.scaleOffset !== undefined)
  );
}
const layout = computed(() => {
  const template = selectedTemplate.value;
  if (!template || !packDetail.value) {
    return null;
  }
  return (
    packDetail.value.layouts.find((item) => item.id === template.layoutId) ?? null
  );
});
const templateFields = computed(() => layout.value?.fields ?? []);
const inputVariables = computed(
  () => packDetail.value?.variables.filter((item) => item.kind === "INPUT") ?? [],
);

/** 递归收集字符串里的 `${var:名称}` 引用。 */
function collectVarRefs(value: unknown, names: Set<string>): void {
  if (typeof value === "string") {
    const pattern = /\$\{var:([^}]+)\}/g;
    let match: RegExpExecArray | null;
    while ((match = pattern.exec(value)) !== null) {
      const name = match[1].trim();
      if (name) {
        names.add(name);
      }
    }
    return;
  }
  if (Array.isArray(value)) {
    value.forEach((item) => collectVarRefs(item, names));
    return;
  }
  if (value && typeof value === "object") {
    Object.values(value).forEach((item) => collectVarRefs(item, names));
  }
}

/** 当前模板实际引用到的 INPUT 变量；未引用的变量不展示也不提交。 */
const referencedInputVariables = computed(() => {
  const names = new Set<string>();
  if (selectedTemplate.value) {
    collectVarRefs(selectedTemplate.value.values, names);
  }
  collectVarRefs(valueInputs.value, names);
  return inputVariables.value.filter((item) => names.has(item.name));
});

const hexInvalid = computed(
  () =>
    source.value === "manual" &&
    mode.value === "HEX" &&
    content.value.trim() !== "" &&
    !isValidHex(content.value, false),
);

const base64Decoded = computed(() =>
  mode.value === "BASE64" ? decodeBase64Text(content.value) : null,
);

const base64Invalid = computed(
  () =>
    source.value === "manual" &&
    mode.value === "BASE64" &&
    content.value.trim() !== "" &&
    Boolean(base64Decoded.value?.error),
);

const manualByteCount = computed(() => {
  if (mode.value === "HEX") {
    return hexByteLength(content.value) ?? 0;
  }
  if (mode.value === "BASE64") {
    return base64Decoded.value?.bytes.length ?? 0;
  }
  return new TextEncoder().encode(content.value).length;
});

function valueToInput(value: unknown): string {
  if (value === null || value === undefined) {
    return "";
  }
  if (typeof value === "object") {
    return JSON.stringify(value);
  }
  return String(value);
}

/** 模板中的位域值转成对象；缺省或格式不对时回落为空对象。 */
function asObject(value: unknown): Record<string, unknown> {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return value as Record<string, unknown>;
  }
  if (typeof value === "string") {
    try {
      const parsed: unknown = JSON.parse(value);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        return parsed as Record<string, unknown>;
      }
    } catch {
      // 非 JSON 字符串按空对象处理。
    }
  }
  return {};
}

/** 位域字段是否用结构化控件编辑。 */
function hasBitfieldEditor(field: { kind: string; bitfields?: unknown }): boolean {
  return (
    field.kind === "BITFIELD" &&
    Array.isArray(field.bitfields) &&
    field.bitfields.length > 0
  );
}

function bitfieldValue(fieldName: string, bitfieldName: string): string {
  return bitfieldInputs.value[fieldName]?.[bitfieldName] ?? "0";
}

function setBitfieldValue(
  fieldName: string,
  bitfieldName: string,
  value: string | number | null | undefined,
): void {
  const current = { ...(bitfieldInputs.value[fieldName] ?? {}) };
  current[bitfieldName] = String(value ?? "");
  bitfieldInputs.value = { ...bitfieldInputs.value, [fieldName]: current };
  preview.value = null;
}

function bitfieldMax(bitfield: BitfieldSpec): number {
  if (bitfield.bitLength >= 32) {
    return Number.MAX_SAFE_INTEGER;
  }
  return Math.pow(2, bitfield.bitLength) - 1;
}

function bitfieldOptions(
  bitfield: BitfieldSpec,
  current: string,
): Array<{ value: string; label: string }> {
  const entries = Object.entries(bitfield.enumMap ?? {});
  const options = entries.map(([value, label]) => ({
    value,
    label: `${label}（${value}）`,
  }));
  if (current !== "" && !entries.some(([value]) => value === current)) {
    options.push({ value: current, label: `自定义值（${current}）` });
  }
  return options;
}

function applyTemplate(id: string): void {
  preview.value = null;
  const template = templates.value.find((item) => item.id === id);
  if (!template) {
    valueInputs.value = {};
    bitfieldInputs.value = {};
    return;
  }
  const next: Record<string, string> = {};
  const nextBitfields: Record<string, Record<string, string>> = {};
  const found = packDetail.value?.layouts.find(
    (item) => item.id === template.layoutId,
  );
  for (const field of found?.fields ?? []) {
    const sourceValue = template.values[field.name];
    if (hasBitfieldEditor(field) && field.bitfields) {
      const object = asObject(sourceValue);
      const row: Record<string, string> = {};
      for (const bitfield of field.bitfields) {
        const raw = object[bitfield.name];
        row[bitfield.name] =
          raw === undefined || raw === null || raw === "" ? "0" : String(raw);
      }
      nextBitfields[field.name] = row;
      continue;
    }
    next[field.name] = valueToInput(sourceValue);
  }
  valueInputs.value = next;
  bitfieldInputs.value = nextBitfields;

  const vars: Record<string, string> = {};
  for (const variable of packDetail.value?.variables ?? []) {
    if (variable.kind === "INPUT") {
      vars[variable.name] = valueToInput(variable.value);
    }
  }
  varInputs.value = vars;
}

async function loadPackData(packId: string | null): Promise<void> {
  templates.value = [];
  packDetail.value = null;
  templateId.value = "";
  valueInputs.value = {};
  bitfieldInputs.value = {};
  varInputs.value = {};
  preview.value = null;
  lastResult.value = "";
  if (!packId) {
    return;
  }
  try {
    const [list, pack] = await Promise.all([listTemplates(packId), getPack(packId)]);
    templates.value = list;
    packDetail.value = pack;
    if (list.length > 0) {
      templateId.value = list[0].id;
      applyTemplate(list[0].id);
    }
  } catch (error) {
    reportError(error);
  }
}

watch(
  () => props.packId,
  (packId) => {
    void loadPackData(packId);
  },
  { immediate: true },
);

watch(
  () => props.connectionId,
  (connectionId) => {
    if (activeDraftConnectionId && activeDraftConnectionId !== connectionId) {
      saveActiveDraft();
    }
    lastResult.value = "";
    localError.value = "";
    quickDialogVisible.value = false;
    restoreDraft(connectionId);
    if (connectionId) {
      void refreshPeriodicTasks({ force: true });
    }
  },
);

restoreDraft(props.connectionId);

let stopDataListening: (() => void) | null = null;

onMounted(() => {
  void refreshPeriodicTasks();
  stopDataListening = onDataChanged((payload) => {
    if (payload.category === "connections") {
      void refreshPeriodicTasks({ force: true });
    }
  });
});

onUnmounted(() => {
  stopDataListening?.();
});

onBeforeUnmount(() => {
  saveActiveDraft();
});

watch(templateId, (id) => {
  applyTemplate(id);
});

/** 收集模板字段取值；位域对象在这里组装，格式问题返回中文提示。 */
function collectValues(): {
  values: Record<string, unknown>;
  error: string | null;
} {
  const result: Record<string, unknown> = {};
  for (const field of templateFields.value) {
    const fieldLabel = field.nameZh || field.name;
    if (hasBitfieldEditor(field) && field.bitfields) {
      const draft = bitfieldInputs.value[field.name] ?? {};
      const object: Record<string, number> = {};
      for (const bitfield of field.bitfields) {
        const raw = (draft[bitfield.name] ?? "").trim();
        if (raw === "") {
          object[bitfield.name] = 0;
          continue;
        }
        const number = Number(raw);
        if (!Number.isInteger(number) || number < 0) {
          return {
            values: result,
            error: `「${fieldLabel}」的「${bitfield.nameZh || bitfield.name}」必须是 0 或正整数`,
          };
        }
        const max = bitfieldMax(bitfield);
        if (number > max) {
          return {
            values: result,
            error: `「${fieldLabel}」的「${bitfield.nameZh || bitfield.name}」不能超过 ${max}`,
          };
        }
        object[bitfield.name] = number;
      }
      result[field.name] = object;
      continue;
    }

    const value = valueInputs.value[field.name];
    if (value === undefined || value === "") {
      continue;
    }
    if (field.kind === "BITFIELD" || field.kind === "REPEAT") {
      let parsed: unknown;
      try {
        parsed = JSON.parse(value);
      } catch {
        return {
          values: result,
          error: `「${fieldLabel}」的取值格式不正确，请填写完整的对象或数组`,
        };
      }
      const valid =
        field.kind === "BITFIELD"
          ? !!parsed && typeof parsed === "object" && !Array.isArray(parsed)
          : Array.isArray(parsed);
      if (!valid) {
        return {
          values: result,
          error: `「${fieldLabel}」的取值格式不正确，请填写完整的对象或数组`,
        };
      }
      result[field.name] = parsed;
      continue;
    }
    result[field.name] = value;
  }
  return { values: result, error: null };
}

function collectVars(): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const variable of referencedInputVariables.value) {
    const value = varInputs.value[variable.name];
    if (value !== undefined && value !== "") {
      result[variable.name] = value;
    }
  }
  return result;
}

function buildTarget(): SendTargetInput | string {
  if (targetType.value === "PEER") {
    if (!targetPeerId.value) {
      return "请选择目标 peer";
    }
    return { type: "PEER", peerId: targetPeerId.value };
  }
  if (targetType.value === "ADDRESS") {
    const address = targetAddress.value.trim();
    if (!address) {
      return "请填写目标地址（host:port）";
    }
    return { type: "ADDRESS", address };
  }
  return { type: "DEFAULT" };
}

function validateManual(): string {
  if (!content.value.trim()) {
    return "请填写发送内容";
  }
  if (mode.value === "HEX") {
    if (!isValidHex(content.value, false)) {
      return "非法 HEX：仅允许 0-9 / A-F（不区分大小写），且长度必须为偶数";
    }
    if ((hexByteLength(content.value) ?? 0) === 0) {
      return "HEX 内容不能为空";
    }
  }
  if (mode.value === "BASE64") {
    const error = decodeBase64Text(content.value).error;
    if (error) {
      return `非法 BASE64：${error}`;
    }
  }
  return "";
}

async function onSend(): Promise<void> {
  localError.value = "";
  lastResult.value = "";
  preview.value = null;
  if (templateRequiresRx.value) {
    localError.value =
      "该模板引用了接收帧字段，只能用于自动回复规则，不能手动发送或定时发送";
    return;
  }
  if (!props.connectionId) {
    localError.value = "请选择连接";
    return;
  }
  const target = buildTarget();
  if (typeof target === "string") {
    localError.value = target;
    return;
  }

  let payload: SendMessageInput;
  if (source.value === "manual") {
    const validation = validateManual();
    if (validation) {
      // 非法 HEX 下方已有就地校验文字，不重复弹红条；其它原因用顶部行内提示。
      if (!hexInvalid.value && !base64Invalid.value) {
        localError.value = validation;
      }
      return;
    }
    payload = {
      connectionId: props.connectionId,
      mode: mode.value as SendMode,
      content:
        mode.value === "HEX" ? compactHex(content.value) : content.value,
      target,
      origin: "MANUAL",
    };
  } else {
    if (!props.packId) {
      localError.value = "连接未绑定协议包，无法使用模板发送";
      return;
    }
    if (!templateId.value) {
      localError.value = "请选择发送模板";
      return;
    }
    const collected = collectValues();
    if (collected.error) {
      localError.value = collected.error;
      return;
    }
    payload = {
      connectionId: props.connectionId,
      templateId: templateId.value,
      values: collected.values,
      vars: collectVars(),
      target,
      origin: "MANUAL",
    };
  }

  sending.value = true;
  try {
    const message = await sendMessage(payload);
    lastResult.value = `已发送 ${message.size} 字节`;
  } catch (error) {
    // 直接操作失败就在发送区持续提示，避免只闪一下右下角提示像没反应。
    lastResult.value = "";
    localError.value = normalizeError(error).message;
  } finally {
    sending.value = false;
  }
}

/** 当前发送面板内容的一句话摘要，用于定时发送弹窗。 */
const draftSummary = computed(() => {
  if (source.value === "manual") {
    if (!content.value.trim()) {
      return "手工内容（尚未填写）";
    }
    return `手工内容（${mode.value}，${manualByteCount.value} 字节）`;
  }
  if (!templateId.value) {
    return "模板（未选择）";
  }
  return `模板「${selectedTemplate.value?.name ?? templateId.value}」`;
});

/** 以当前发送内容构造定时任务基础配置；不合法时写入错误并返回 null。 */
function buildQuickTask(): PeriodicTask | null {
  if (!props.connectionId) {
    localError.value = "请先选择连接";
    return null;
  }
  let defaultTarget: string | null = null;
  if (targetType.value === "PEER") {
    if (!targetPeerId.value) {
      localError.value = "请选择目标 peer";
      return null;
    }
    defaultTarget = targetPeerId.value;
  } else if (targetType.value === "ADDRESS") {
    const address = targetAddress.value.trim();
    if (!address) {
      localError.value = "请填写目标地址（host:port）";
      return null;
    }
    const matched = props.peers.find(
      (peer) => peer.remoteAddress === address,
    );
    if (!matched) {
      localError.value =
        "定时发送只支持已接入的 Peer：请改选「指定 Peer」或先确认目标地址在线";
      return null;
    }
    defaultTarget = matched.peerId;
  }
  if (source.value === "manual") {
    const validation = validateManual();
    if (validation) {
      localError.value = validation;
      return null;
    }
    return {
      id: "",
      enabled: true,
      intervalMs: 1_000,
      templateId: "",
      values: null,
      vars: null,
      manual: {
        mode: mode.value as SendMode,
        content:
          mode.value === "HEX" ? compactHex(content.value) : content.value,
      },
      target: defaultTarget,
    };
  }
  if (!props.packId) {
    localError.value = "连接未绑定协议包，无法定时发送模板";
    return null;
  }
  if (!templateId.value) {
    localError.value = "请选择发送模板";
    return null;
  }
  const collected = collectValues();
  if (collected.error) {
    localError.value = collected.error;
    return null;
  }
  const values = collected.values;
  const vars = collectVars();
  return {
    id: "",
    enabled: true,
    intervalMs: 1_000,
    templateId: templateId.value,
    values: Object.keys(values).length > 0 ? values : null,
    vars: Object.keys(vars).length > 0 ? vars : null,
    manual: null,
    target: defaultTarget,
  };
}

function openPeriodicDialog(): void {
  localError.value = "";
  if (templateRequiresRx.value) {
    localError.value =
      "该模板引用了接收帧字段，只能用于自动回复规则，不能手动发送或定时发送";
    return;
  }
  const base = buildQuickTask();
  if (!base) {
    return;
  }
  quickBaseTask.value = base;
  quickSummary.value = draftSummary.value;
  quickDialogVisible.value = true;
}

async function onPreview(): Promise<void> {
  localError.value = "";
  if (templateRequiresRx.value) {
    localError.value =
      "该模板引用了接收帧字段，只能用于自动回复规则，不能手动发送或定时发送";
    return;
  }
  if (!props.packId) {
    localError.value = "连接未绑定协议包";
    return;
  }
  if (!templateId.value) {
    localError.value = "请选择发送模板";
    return;
  }
  const collected = collectValues();
  if (collected.error) {
    localError.value = collected.error;
    return;
  }
  previewing.value = true;
  try {
    let previewPeerId: string | undefined;
    if (targetType.value === "PEER" && targetPeerId.value) {
      previewPeerId = targetPeerId.value;
    } else if (targetType.value === "ADDRESS") {
      const address = targetAddress.value.trim();
      previewPeerId = props.peers.find(
        (peer) => peer.remoteAddress === address,
      )?.peerId;
    }
    preview.value = await buildFrame({
      packId: props.packId,
      templateId: templateId.value,
      values: collected.values,
      vars: collectVars(),
      connectionId: props.connectionId ?? undefined,
      peerId: previewPeerId,
    });
  } catch (error) {
    preview.value = null;
    localError.value = normalizeError(error).message;
  } finally {
    previewing.value = false;
  }
}

watch(
  [source, targetType, targetPeerId, targetAddress, templateId, mode, content],
  () => {
    if (localError.value) {
      localError.value = "";
    }
  },
);

// 设备接入/断开后，发送区的旧错误（如“没有设备接入”）不再成立，及时清除。
watch(
  () => props.peers.map((peer) => peer.peerId).join(","),
  () => {
    if (localError.value) {
      localError.value = "";
    }
  },
);
</script>

<template>
  <section class="send-panel">
    <header class="send-panel__head">
      <ElRadioGroup v-model="source" size="small">
        <ElRadioButton value="manual">手工内容</ElRadioButton>
        <ElRadioButton value="template" :disabled="!hasPack">
          模板
        </ElRadioButton>
      </ElRadioGroup>

      <span class="send-panel__label">目标</span>
      <ElSelect v-model="targetType" size="small" class="target-select">
        <ElOption :label="defaultTargetLabel" value="DEFAULT" />
        <ElOption label="指定 Peer" value="PEER" />
        <ElOption label="指定地址" value="ADDRESS" />
      </ElSelect>
      <ElSelect
        v-if="targetType === 'PEER'"
        v-model="targetPeerId"
        size="small"
        class="target-peer"
        placeholder="选择 peer"
      >
        <ElOption
          v-for="peer in peers"
          :key="peer.peerId"
          :label="`${peer.remoteAddress}（${peer.peerId}）`"
          :value="peer.peerId"
        />
      </ElSelect>
      <ElInput
        v-if="targetType === 'ADDRESS'"
        v-model="targetAddress"
        size="small"
        class="target-address"
        placeholder="host:port"
      />
      <span v-if="targetType === 'PEER' && peers.length === 0" class="send-panel__hint">
        暂无 peer
      </span>
      <span v-if="defaultTargetHint" class="target-hint">
        {{ defaultTargetHint }}
      </span>

      <span class="send-panel__spacer" />
      <ElTag v-if="lastResult" size="small" type="success">{{ lastResult }}</ElTag>
      <ElButton
        type="primary"
        size="small"
        :loading="sending"
        :disabled="templateRequiresRx || base64Invalid"
        @click="onSend"
      >
        发送
      </ElButton>
      <ElButton
        size="small"
        :type="periodicActive ? 'success' : 'primary'"
        :plain="!periodicActive"
        :disabled="templateRequiresRx || base64Invalid"
        :title="
          periodicActive
            ? `当前连接已有 ${connectionPeriodicTasks.length} 条定时任务，其中 ${periodicRunningCount} 条正在运行`
            : '为当前消息设置定时发送'
        "
        @click="openPeriodicDialog"
      >
        {{ periodicButtonLabel }}
      </ElButton>
    </header>

    <div class="send-panel__body">
      <ElAlert
        v-if="localError"
        class="send-panel__alert"
        :title="localError"
        type="error"
        show-icon
        :closable="false"
      />
      <ElAlert
        v-if="templateRequiresRx"
        class="send-panel__alert"
        title="该模板引用了接收帧字段，只能用于自动回复规则，不能手动发送或定时发送"
        type="warning"
        show-icon
        :closable="false"
      />
      <ElAlert
        v-if="!hasPack"
        class="send-panel__alert"
        title="当前连接未绑定协议包，模板来源不可用；仍可手工发送内容。"
        type="info"
        :closable="false"
      />

      <template v-if="source === 'manual'">
        <div class="manual-row">
          <ElSelect v-model="mode" size="small" class="mode-select">
            <ElOption label="文本 TEXT" value="TEXT" />
            <ElOption label="HEX" value="HEX" />
            <ElOption label="BASE64" value="BASE64" />
          </ElSelect>
          <ElInput
            v-model="content"
            type="textarea"
            :rows="2"
            resize="none"
            class="manual-content"
            :placeholder="
              mode === 'HEX'
                ? '输入 HEX，例如 01 03 00 00 00 0a'
                : '输入要发送的内容'
            "
          />
        </div>
        <div class="manual-meta">
          <span>预计 {{ manualByteCount }} 字节</span>
          <span v-if="mode === 'HEX' && content.trim()">
            {{ hexInvalid ? "HEX 格式非法" : "HEX 格式合法" }}
          </span>
          <span v-if="hexInvalid" class="manual-meta__error">
            非法 HEX：仅允许 0-9 / A-F（不区分大小写），且长度必须为偶数
          </span>
          <span v-if="mode === 'BASE64' && content.trim()">
            {{ base64Invalid ? "BASE64 格式非法" : "BASE64 格式合法" }}
          </span>
          <span v-if="base64Invalid" class="manual-meta__error">
            {{ base64Decoded?.error }}
          </span>
        </div>
      </template>

      <template v-else>
        <div class="template-row">
          <ElSelect
            v-model="templateId"
            size="small"
            class="template-select"
            placeholder="选择模板"
          >
            <ElOption
              v-for="template in templates"
              :key="template.id"
              :label="
                template.requiresRx
                  ? `${template.name}（仅规则回复）`
                  : template.name
              "
              :value="template.id"
            />
          </ElSelect>
          <span class="send-panel__hint">
            布局：{{ layout?.name ?? selectedTemplate?.layoutId ?? "—" }}
          </span>
          <span class="send-panel__spacer" />
          <ElButton
            size="small"
            :loading="previewing"
            :disabled="templateRequiresRx"
            @click="onPreview"
          >
            预览组装
          </ElButton>
        </div>

        <div
          v-if="templateFields.length > 0"
          class="template-hint"
        >
          序列号、校验和等自动计算字段保持默认即可；修改后可点「预览组装」核对报文。
        </div>
        <div v-if="templates.length === 0" class="send-panel__hint">
          当前协议包没有发送模板。
        </div>
        <div v-else class="template-grid">
          <div
            v-for="field in templateFields"
            :key="field.name"
            class="template-field"
            :class="{ 'template-field--wide': hasBitfieldEditor(field) }"
          >
            <template v-if="hasBitfieldEditor(field) && field.bitfields">
              <label>
                {{ field.nameZh || field.name }}
                <span class="template-field__kind">位域</span>
              </label>
              <div class="bitfield-editor">
                <div
                  v-for="bitfield in field.bitfields"
                  :key="bitfield.name"
                  class="bitfield-editor__item"
                >
                  <span
                    class="bitfield-editor__label"
                    :title="`${bitfield.name} · ${bitfield.bitLength} 位`"
                  >
                    {{ bitfield.nameZh || bitfield.name }}
                  </span>
                  <ElSelect
                    v-if="bitfield.enumMap && Object.keys(bitfield.enumMap).length > 0"
                    :model-value="bitfieldValue(field.name, bitfield.name)"
                    size="small"
                    class="bitfield-editor__select"
                    @update:model-value="(value: string) => setBitfieldValue(field.name, bitfield.name, value)"
                  >
                    <ElOption
                      v-for="option in bitfieldOptions(bitfield, bitfieldValue(field.name, bitfield.name))"
                      :key="option.value"
                      :label="option.label"
                      :value="option.value"
                    />
                  </ElSelect>
                  <ElInputNumber
                    v-else
                    :model-value="Number(bitfieldValue(field.name, bitfield.name))"
                    size="small"
                    :min="0"
                    :max="bitfieldMax(bitfield)"
                    :precision="0"
                    controls-position="right"
                    class="bitfield-editor__number"
                    @update:model-value="(value: number | undefined | null) => setBitfieldValue(field.name, bitfield.name, value ?? 0)"
                  />
                </div>
              </div>
            </template>
            <template v-else>
              <label :for="`field-${field.name}`">
                {{ field.nameZh || field.name }}
                <span class="template-field__kind">{{ field.kind }}</span>
              </label>
              <ElInput
                :id="`field-${field.name}`"
                v-model="valueInputs[field.name]"
                size="small"
                :placeholder="field.description ?? field.name"
                @input="preview = null"
              />
              <span v-if="showsScaleHint(field)" class="template-field__hint">
                {{ TEMPLATE_SCALE_HINT }}
              </span>
            </template>
          </div>
        </div>

        <div v-if="referencedInputVariables.length > 0" class="template-grid">
          <div
            v-for="variable in referencedInputVariables"
            :key="`var-${variable.name}`"
            class="template-field"
          >
            <label :for="`var-${variable.name}`">
              变量 {{ variable.name }}
              <span class="template-field__kind">INPUT</span>
            </label>
            <ElInput
              :id="`var-${variable.name}`"
              v-model="varInputs[variable.name]"
              size="small"
              :placeholder="variable.prompt ?? '输入变量值'"
              @input="preview = null"
            />
          </div>
        </div>

        <div v-if="preview" class="preview">
          <div class="preview__head">
            <span>预览：{{ preview.size }} 字节</span>
            <span class="preview__hex">{{ formatHex(preview.dataHex) }}</span>
          </div>
          <div v-if="preview.warnings.length > 0" class="preview__warnings">
            <span v-for="warning in preview.warnings" :key="warning">{{ warning }}</span>
          </div>
        </div>
      </template>
    </div>

    <PeriodicTaskDialog
      v-model="quickDialogVisible"
      :connection-id="connectionId"
      :base-task="quickBaseTask"
      :summary="quickSummary"
      :is-server="isServerConnection"
      :requires-single-peer="source === 'template' && packNeedsPeerVars"
      :peers="peers"
      @manage="openPeriodicManage"
    />
    <ConnectionPeriodicDialog
      v-model="periodicManageVisible"
      :connection-id="connectionId"
      :connection-name="selected?.config.name ?? ''"
    />
  </section>
</template>

<style scoped>
.send-panel {
  flex: none;
  display: flex;
  flex-direction: column;
  max-height: 300px;
  border-top: 1px solid var(--nw-border);
  background: var(--nw-bg-surface);
}

.send-panel__head {
  flex: none;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 8px 12px;
  border-bottom: 1px solid #eef1f5;
}

.send-panel__label {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.target-select {
  width: 110px;
}

.target-peer {
  width: 200px;
}

.target-address {
  width: 180px;
}

.send-panel__spacer {
  flex: 1;
}

.send-panel__hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.target-hint {
  font-size: 12px;
  line-height: 1.4;
  color: #b45309;
}

.send-panel__body {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 8px 12px 10px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.send-panel__alert {
  margin: 0;
}

.manual-row {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.mode-select {
  width: 120px;
  flex: none;
}

.manual-content {
  flex: 1;
}

.manual-meta {
  display: flex;
  gap: 12px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.manual-meta__error {
  color: var(--nw-color-danger);
}

.template-row {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.template-select {
  width: min(420px, 100%);
  min-width: 240px;
}

.template-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
  gap: 6px 10px;
}

.template-field {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.template-field__kind {
  margin-left: 4px;
  color: var(--nw-text-disabled);
  font-family: Consolas, monospace;
}

.template-field__hint {
  font-size: 11px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
  overflow-wrap: anywhere;
}

.template-field--wide {
  grid-column: 1 / -1;
}

.bitfield-editor {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 14px;
}

.bitfield-editor__item {
  display: flex;
  align-items: center;
  gap: 6px;
}

.bitfield-editor__label {
  font-size: 12px;
  color: var(--nw-text-secondary);
  white-space: nowrap;
}

.bitfield-editor__select {
  width: 126px;
}

.bitfield-editor__number {
  width: 96px;
}

.template-hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.preview {
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  padding: 6px 8px;
  background: #fbfcfd;
  font-size: 12px;
}

.preview__head {
  display: flex;
  gap: 10px;
  align-items: baseline;
  flex-wrap: wrap;
}

.preview__hex {
  font-family: Consolas, monospace;
  color: var(--nw-color-primary);
  word-break: break-all;
}

.preview__warnings {
  margin-top: 4px;
  display: flex;
  flex-direction: column;
  color: var(--nw-color-warning);
}
</style>
