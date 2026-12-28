<script setup lang="ts">
/** 单条消息：紧凑 / 展开两态，展开后字段表与 HEX 高亮联动。 */
import { computed } from "vue";
import { ElButton, ElMessage } from "element-plus";
import FieldTable from "./FieldTable.vue";
import HexView from "./HexView.vue";
import type { ChecksumResult, Message, ParsedField } from "../types";
import { copyText } from "../utils/clipboard";
import {
  formatClock,
  formatDirection,
  formatOrigin,
  formatParseStatus,
} from "../utils/format";
import { compactHex, hexExcerpt, formatHex } from "../utils/hex";

const props = defineProps<{
  message: Message;
  expanded: boolean;
  activeField: ParsedField | null;
  showRoute?: boolean;
  groupCount?: number;
  groupFirstTimestamp?: number | null;
}>();

const emit = defineEmits<{
  (event: "toggle", messageId: string): void;
  (event: "select-field", field: ParsedField): void;
}>();

const directionClass = computed(
  () => `message-row--${props.message.direction.toLowerCase()}`,
);

/** 文本里含控制字符或不可显示字符时，摘要改用 HEX，避免出现方块乱码。 */
function hasUnprintable(text: string): boolean {
  return /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/.test(text);
}

const summary = computed(() => {
  const text = props.message.text;
  if (text && !hasUnprintable(text)) {
    return text;
  }
  return hexExcerpt(props.message.dataHex, 24) || "（空报文）";
});

const printableText = computed(() => {
  const text = props.message.text;
  return text && text.trim() !== "" && !hasUnprintable(text) ? text : "";
});

/** 接收的系统帧是默认来源，不重复打“系统”标签，减少干扰。 */
const showOriginTag = computed(
  () =>
    !(
      props.message.direction === "RX" &&
      props.message.origin === "SYSTEM"
    ),
);

const originLabel = computed(() =>
  props.message.direction === "TX" && props.message.origin === "SYSTEM"
    ? "定时/系统"
    : formatOrigin(props.message.origin),
);

/** 服务端连接在消息行直接标出来源/目标设备，多 peer 联调不用逐条展开。 */
const routeText = computed(() => {
  if (!props.showRoute) {
    return "";
  }
  if (props.message.direction === "RX") {
    const origin = props.message.source ?? props.message.peerId;
    return origin ? `来自 ${origin}` : "";
  }
  if (props.message.direction === "TX") {
    return props.message.destination
      ? `发往 ${props.message.destination}`
      : "发往 全部在线设备";
  }
  return "";
});

const sourceLabel = computed(() => {
  if (props.message.direction === "TX") {
    return "本机";
  }
  return props.message.source ?? props.message.peerId ?? "—";
});

const targetLabel = computed(() => {
  if (props.message.destination) {
    return props.message.destination;
  }
  return props.message.direction === "TX" && props.showRoute
    ? "全部在线设备"
    : "—";
});

const highlightOffset = computed(() => props.activeField?.offset ?? null);
const highlightLength = computed(() => props.activeField?.length ?? null);

const trailingBytes = computed(
  () => props.message.parse?.trailingBytes ?? 0,
);
const consumedBytes = computed(() =>
  Math.max(0, props.message.size - trailingBytes.value),
);

/** 校验是否实际完成；后端缺省视为完成。 */
function isVerified(checksum: ChecksumResult): boolean {
  return checksum.verified !== false;
}

function checksumStateLabel(checksum: ChecksumResult): string {
  if (!isVerified(checksum)) {
    return "未校验";
  }
  return checksum.passed ? "通过" : "不通过";
}

function checksumStateClass(checksum: ChecksumResult): string {
  if (!isVerified(checksum)) {
    return "checksum-tag--unverified";
  }
  return checksum.passed ? "checksum-tag--ok" : "checksum-tag--failed";
}

function checksumTip(checksum: ChecksumResult): string {
  if (!isVerified(checksum)) {
    return (
      checksum.note ||
      "参数绑定到非常量变量，拆解时无法确定取值，因此标记为未校验。"
    );
  }
  return `期望 ${checksum.expectedHex} / 实际 ${checksum.actualHex}`;
}

const unverifiedChecksums = computed(
  () => props.message.parse?.checksums.filter((item) => !isVerified(item)) ?? [],
);

const commandText = computed(() => {
  const code = props.message.commandCode;
  const name = props.message.commandName;
  // 只有命令被协议包识别，或帧真正匹配到布局时才显示命令，避免手工 HEX 出现无意义的 #10。
  if (!name && !props.message.parse?.layoutName) {
    return "";
  }
  if (code && name) {
    return `#${code} ${name}`;
  }
  if (name) {
    return name;
  }
  return code ? `#${code}` : "";
});

const isUnmatched = computed(
  () => props.message.parse?.status === "UNMATCHED",
);

const layoutLabel = computed(() => {
  if (props.message.parse?.layoutName) {
    return props.message.parse.layoutName;
  }
  if (props.message.layoutId) {
    return props.message.layoutId;
  }
  return isUnmatched.value ? "无匹配布局" : "未拆解";
});

const unmatchedMessage = computed(() => {
  if (props.message.direction === "TX") {
    return "发送帧未单独拆解字段（布局通常用于接收帧），以下为原始 HEX。";
  }
  return "未匹配到协议包布局，以下为原始 HEX。";
});

function selectField(field: ParsedField): void {
  emit("select-field", field);
}

/** 复制整条消息的紧凑 HEX。 */
async function copyHex(): Promise<void> {
  const ok = await copyText(compactHex(props.message.dataHex));
  if (ok) {
    ElMessage.success("已复制 HEX");
  } else {
    ElMessage.error("复制失败，请手动选择复制");
  }
}

/** 递归追加字段表行，子字段用缩进表示层级。 */
function appendFieldLines(
  fields: ParsedField[],
  depth: number,
  lines: string[],
): void {
  for (const field of fields) {
    const indent = "  ".repeat(depth);
    lines.push(
      [
        `${indent}${field.nameZh || field.name}`,
        String(field.offset),
        String(field.length),
        field.rawHex,
        field.display,
        field.enumLabel ?? "",
        field.description ?? field.error ?? "",
      ].join("\t"),
    );
    if (field.children.length > 0) {
      appendFieldLines(field.children, depth + 1, lines);
    }
  }
}

/** 复制字段表为 TSV，可直接粘贴到表格软件。 */
async function copyFields(): Promise<void> {
  const fields = props.message.parse?.fields ?? [];
  if (fields.length === 0) {
    return;
  }
  const lines = ["字段\t偏移\t长度\t原始HEX\t解析值\t枚举\t说明"];
  appendFieldLines(fields, 0, lines);
  const ok = await copyText(lines.join("\n"));
  if (ok) {
    ElMessage.success("已复制字段表");
  } else {
    ElMessage.error("复制失败，请手动选择复制");
  }
}
</script>

<template>
  <article
    class="message-row"
    :class="directionClass"
    :data-message-id="message.messageId"
  >
    <header class="message-row__head" @click="emit('toggle', message.messageId)">
      <span class="message-row__time">{{ formatClock(message.timestamp) }}</span>
      <span class="message-row__tag" :class="`tag-direction--${message.direction.toLowerCase()}`">
        {{ formatDirection(message.direction) }}
      </span>
      <span
        v-if="showOriginTag"
        class="message-row__tag"
        :class="`tag-origin--${message.origin.toLowerCase()}`"
      >
        {{ originLabel }}
      </span>
      <span
        v-if="routeText"
        class="message-row__route"
        :title="routeText"
      >
        {{ routeText }}
      </span>
      <span v-if="commandText" class="message-row__command">{{ commandText }}</span>
      <span
        v-if="(groupCount ?? 1) > 1"
        class="message-row__group"
        :title="`${formatClock(groupFirstTimestamp ?? message.timestamp)} 至 ${formatClock(message.timestamp)}，共 ${groupCount} 条`"
      >
        ×{{ groupCount }}
      </span>
      <span class="message-row__summary" :title="summary">
        {{ summary }}
      </span>
      <span class="message-row__size">{{ message.size }} B</span>
      <span class="message-row__toggle">{{ expanded ? "收起" : "展开" }}</span>
    </header>

    <div v-if="expanded" class="message-row__body">
      <div class="message-row__meta">
        <span>来源：{{ sourceLabel }}</span>
        <span>目标：{{ targetLabel }}</span>
        <span v-if="message.parse?.layoutName || message.layoutId">布局：{{ layoutLabel }}</span>
        <span v-if="message.truncated" class="message-row__truncated">
          报文超限已截断
        </span>
      </div>
      <div
        v-if="(groupCount ?? 1) > 1"
        class="message-row__group-meta"
      >
        已合并 {{ groupCount }} 条相同的定时发送（{{ formatClock(groupFirstTimestamp ?? message.timestamp) }} 至 {{ formatClock(message.timestamp) }}）
      </div>
      <div v-if="printableText" class="message-row__text">
        <span class="message-row__text-label">文本内容</span>
        <span class="message-row__text-value">{{ printableText }}</span>
      </div>

      <template v-if="message.parse && !isUnmatched">
        <div class="message-row__parse-head">
          <span
            class="parse-status"
            :class="`parse-status--${message.parse.status.toLowerCase()}`"
          >
            {{ formatParseStatus(message.parse.status) }}
          </span>
          <span v-if="message.parse.commandName" class="parse-command">
            {{ message.parse.commandName }}
            <span v-if="message.parse.commandCode">（{{ message.parse.commandCode }}）</span>
          </span>
          <span v-if="message.parse.error" class="parse-error">
            {{ message.parse.error }}
          </span>
        </div>

        <div v-if="trailingBytes > 0" class="message-row__trailing">
          尾部未解析 {{ trailingBytes }} 字节：当前布局只覆盖了前 {{ consumedBytes }} 字节。多为长短帧共用了同一张布局，建议在协议包里为长帧补一张字段表，并填写互不重叠的帧长范围。
        </div>

        <div v-if="message.parse.checksums.length > 0" class="message-row__checksums">
          <span
            v-for="checksum in message.parse.checksums"
            :key="checksum.name"
            class="checksum-tag"
            :class="checksumStateClass(checksum)"
            :title="checksumTip(checksum)"
          >
            {{ checksum.name }}（{{ checksum.algorithm }}）
            {{ checksumStateLabel(checksum) }}
          </span>
        </div>

        <div v-if="unverifiedChecksums.length > 0" class="message-row__unverified">
          <div v-for="checksum in unverifiedChecksums" :key="checksum.name">
            <span class="message-row__unverified-title">
              校验 {{ checksum.name }} 未校验：
            </span>
            {{
              checksum.note ||
              "参数绑定到非常量变量，拆解时无法确定取值，因此没有判定通过或不通过。"
            }}
          </div>
        </div>

        <FieldTable
          :fields="message.parse.fields"
          :active-field="activeField"
          @select="selectField"
        />
      </template>
      <div v-else class="message-row__no-parse">
        {{ message.parse ? unmatchedMessage : "未按协议包拆解，以下展示原始数据（文本 / HEX）。" }}
        <span
          v-if="message.parse?.commandName"
          class="message-row__no-parse-command"
        >
          已识别命令：{{ message.parse.commandName
          }}<template v-if="message.parse.commandCode">（{{ message.parse.commandCode }}）</template>
        </span>
      </div>

      <div class="message-row__hex-head">
        <div class="message-row__hex-title">HEX 视图</div>
        <div class="message-row__copy-actions">
          <ElButton
            v-if="(message.parse?.fields.length ?? 0) > 0"
            size="small"
            text
            type="primary"
            @click="copyFields"
          >
            复制字段表
          </ElButton>
          <ElButton size="small" text type="primary" @click="copyHex">
            复制 HEX
          </ElButton>
        </div>
      </div>
      <HexView
        :data-hex="message.dataHex"
        :highlight-offset="highlightOffset"
        :highlight-length="highlightLength"
      />
      <div class="message-row__raw">
        原始 HEX：{{ formatHex(message.dataHex) || "（空）" }}
      </div>
    </div>
  </article>
</template>

<style scoped>
.message-row {
  flex: none;
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  background: var(--nw-bg-surface);
  overflow: hidden;
}

.message-row--rx {
  border-left: 3px solid #2563eb;
}

.message-row--tx {
  border-left: 3px solid #16a34a;
}

.message-row--system {
  border-left: 3px solid #94a3b8;
}

.message-row__head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  cursor: pointer;
  font-size: 12px;
  line-height: 1.4;
}

.message-row__head:hover {
  background: #f3f6fb;
}

.message-row__time {
  color: var(--nw-text-secondary);
  font-family: Consolas, monospace;
  flex: none;
}

.message-row__tag {
  flex: none;
  padding: 0 6px;
  border-radius: 8px;
  font-size: 11px;
  line-height: 18px;
  background: #eef2f7;
  color: var(--nw-text-secondary);
}

.tag-direction--rx {
  background: #dbeafe;
  color: #1d4ed8;
}

.tag-direction--tx {
  background: #dcfce7;
  color: #15803d;
}

.tag-origin--rule {
  background: #fef3c7;
  color: #92400e;
}

.tag-origin--ai {
  background: #ede9fe;
  color: #6d28d9;
}

.tag-origin--system {
  background: #f1f5f9;
  color: #475569;
}

.message-row__route {
  flex: none;
  max-width: 210px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  padding: 0 6px;
  border-radius: 8px;
  background: #eff6ff;
  color: #1d4ed8;
  font-size: 11px;
  line-height: 18px;
}

.message-row__command {
  flex: none;
  color: var(--nw-color-primary);
  font-family: Consolas, monospace;
}

.message-row__group {
  flex: none;
  padding: 0 6px;
  border-radius: 8px;
  background: #e2e8f0;
  color: #334155;
  font-family: Consolas, monospace;
  font-size: 11px;
  line-height: 18px;
}

.message-row__group-meta {
  padding: 5px 8px;
  border-radius: 6px;
  background: #f1f5f9;
  color: var(--nw-text-secondary);
  font-size: 12px;
}

.message-row__no-parse-command {
  margin-left: 8px;
  color: var(--nw-text-primary);
}

.message-row__text {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 6px 8px;
  border-radius: 6px;
  background: #f8fafc;
  font-size: 12px;
  line-height: 1.5;
}

.message-row__text-label {
  flex: none;
  color: var(--nw-text-secondary);
}

.message-row__text-value {
  min-width: 0;
  color: var(--nw-text-primary);
  white-space: pre-wrap;
  word-break: break-word;
}

.message-row__summary {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--nw-text-primary);
}

.message-row__size {
  flex: none;
  color: var(--nw-text-secondary);
  font-family: Consolas, monospace;
}

.message-row__toggle {
  flex: none;
  color: var(--nw-color-primary);
}

.message-row__body {
  border-top: 1px solid #eef1f5;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  background: #fcfdff;
}

.message-row__body > * {
  flex: none;
  min-width: 0;
}

.message-row__meta {
  display: flex;
  flex-wrap: wrap;
  gap: 14px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.message-row__truncated {
  color: var(--nw-color-warning);
}

.message-row__parse-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  font-size: 12px;
}

.parse-status {
  padding: 0 6px;
  border-radius: 8px;
  line-height: 18px;
  background: #eef2f7;
  color: var(--nw-text-secondary);
}

.parse-status--ok {
  background: #dcfce7;
  color: #15803d;
}

.parse-status--partial {
  background: #fef3c7;
  color: #92400e;
}

.parse-status--failed {
  background: #fee2e2;
  color: #b91c1c;
}

.parse-command {
  color: var(--nw-text-primary);
  font-weight: 500;
}

.parse-error {
  color: var(--nw-color-danger);
}

.message-row__trailing {
  padding: 6px 8px;
  border-radius: 6px;
  background: #fef3c7;
  color: #92400e;
  font-size: 12px;
  line-height: 1.5;
}

.message-row__checksums {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.checksum-tag {
  font-size: 11px;
  line-height: 18px;
  padding: 0 6px;
  border-radius: 8px;
}

.checksum-tag--ok {
  background: #dcfce7;
  color: #15803d;
}

.checksum-tag--failed {
  background: #fee2e2;
  color: #b91c1c;
}

.checksum-tag--unverified {
  background: #fef3c7;
  color: #92400e;
}

.message-row__unverified {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 6px 8px;
  border-radius: 6px;
  background: #fffbeb;
  color: #92400e;
  font-size: 12px;
  line-height: 1.5;
}

.message-row__unverified-title {
  font-weight: 600;
}

.message-row__no-parse {
  font-size: 12px;
  color: var(--nw-text-secondary);
  padding: 8px;
  background: #f8fafc;
  border-radius: 6px;
}

.message-row__hex-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.message-row__hex-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-secondary);
}

.message-row__copy-actions {
  display: flex;
  align-items: center;
  gap: 2px;
}

.message-row__raw {
  font-family: Consolas, monospace;
  font-size: 11px;
  color: var(--nw-text-disabled);
  word-break: break-all;
}
</style>
