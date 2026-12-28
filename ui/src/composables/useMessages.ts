/**
 * 消息流状态。
 *
 * 模块级单例：当前连接的消息页、搜索关键字、展开消息与高亮字段。
 * 新消息来自 `MESSAGE` 事件（50ms 聚合数组），按最新在上的顺序插入。
 */
import { computed, ref } from "vue";
import { clearMessages, listMessages } from "../api/commands";
import type {
  Direction,
  Message,
  MessageOrigin,
  MessageQuery,
  NwEvent,
  ParsedField,
} from "../types";
import { normalizeHexKeyword } from "../utils/hex";
import { reportError } from "./useEvents";

const PAGE_SIZE = 200;
const MAX_LIVE_MESSAGES = 1000;

const messages = ref<Message[]>([]);
const total = ref(0);
const hasMore = ref(false);
const loading = ref(false);
const keyword = ref("");
const directionFilter = ref<Direction | null>(null);
const originFilter = ref<MessageOrigin | null>(null);
const commandFilter = ref("");
const selectedId = ref<string | null>(null);
const activeField = ref<ParsedField | null>(null);
const currentConnectionId = ref<string | null>(null);
/** 消息区顶部提示，可由快速开始等流程写入；按连接归属并支持关闭。 */
interface MessageNotice {
  text: string;
  connectionId: string | null;
}
const notice = ref<MessageNotice | null>(null);

function matchesKeyword(message: Message, word: string): boolean {
  if (!word) {
    return true;
  }
  const needle = word.toLowerCase();
  const hexNeedle = normalizeHexKeyword(word);
  return (
    message.dataHex.includes(needle) ||
    (hexNeedle !== null &&
      hexNeedle !== needle &&
      message.dataHex.includes(hexNeedle)) ||
    (message.text ?? "").toLowerCase().includes(needle) ||
    (message.commandName ?? "").toLowerCase().includes(needle)
  );
}

/** 命令码输入规范化：支持十进制（102）、0x 十六进制（0x66）或纯数字补零（01）。 */
function normalizeCommandCode(raw: string): string {
  const text = raw.trim();
  if (!text) {
    return "";
  }
  try {
    if (/^0x[0-9a-f]+$/i.test(text)) {
      return BigInt(text).toString(10);
    }
    if (/^\d+$/.test(text)) {
      return BigInt(text).toString(10);
    }
  } catch {
    return text.toLowerCase();
  }
  return text.toLowerCase();
}

const hasFilter = computed(
  () =>
    keyword.value.trim() !== "" ||
    !!directionFilter.value ||
    !!originFilter.value ||
    commandFilter.value.trim() !== "",
);

/** 过滤条件是否命中单条消息；实时事件与查询参数共用同一套规则。 */
function matchesFilters(message: Message): boolean {
  if (directionFilter.value && message.direction !== directionFilter.value) {
    return false;
  }
  if (originFilter.value && message.origin !== originFilter.value) {
    return false;
  }
  const command = normalizeCommandCode(commandFilter.value);
  if (command) {
    if (normalizeCommandCode(message.commandCode ?? "") !== command) {
      return false;
    }
  }
  return matchesKeyword(message, keyword.value.trim());
}

/** 把当前过滤条件组装为后端查询参数。 */
function buildQuery(): MessageQuery {
  const command = normalizeCommandCode(commandFilter.value);
  return {
    limit: PAGE_SIZE,
    keyword: keyword.value.trim() || null,
    direction: directionFilter.value || null,
    origin: originFilter.value || null,
    commandCode: command || null,
  };
}

/** 清空全部过滤条件（关键词、方向、来源、命令码）。 */
function resetFilters(): void {
  keyword.value = "";
  directionFilter.value = null;
  originFilter.value = null;
  commandFilter.value = "";
}

function resetState(): void {
  messages.value = [];
  total.value = 0;
  hasMore.value = false;
  selectedId.value = null;
  activeField.value = null;
}

/** 加载指定连接的最新一页；`connectionId` 为空时清空。 */
async function load(connectionId: string | null): Promise<void> {
  currentConnectionId.value = connectionId;
  if (!connectionId) {
    resetState();
    return;
  }
  loading.value = true;
  try {
    const page = await listMessages(connectionId, buildQuery());
    messages.value = page.items;
    total.value = page.total;
    hasMore.value = page.hasMore;
    selectedId.value = null;
    activeField.value = null;
  } catch (error) {
    reportError(error);
  } finally {
    loading.value = false;
  }
}

/** 加载更早的一页并追加到尾部（列表为最新在上）。 */
async function loadOlder(): Promise<void> {
  const connectionId = currentConnectionId.value;
  if (!connectionId || !hasMore.value || loading.value) {
    return;
  }
  const cursor = messages.value[messages.value.length - 1]?.messageId;
  if (!cursor) {
    return;
  }
  loading.value = true;
  try {
    const page = await listMessages(connectionId, {
      ...buildQuery(),
      beforeMessageId: cursor,
    });
    const seen = new Set(messages.value.map((item) => item.messageId));
    const older = page.items.filter((item) => !seen.has(item.messageId));
    messages.value = [...messages.value, ...older];
    total.value = page.total;
    hasMore.value = page.hasMore;
  } catch (error) {
    reportError(error);
  } finally {
    loading.value = false;
  }
}

/** 清空当前连接的消息缓冲与前端列表。 */
async function clearAll(): Promise<void> {
  const connectionId = currentConnectionId.value;
  if (!connectionId) {
    return;
  }
  try {
    await clearMessages(connectionId);
    resetState();
  } catch (error) {
    reportError(error);
  }
}

function handleEvent(event: NwEvent): void {
  if (event.kind !== "MESSAGE") {
    return;
  }
  if (!event.connectionId || event.connectionId !== currentConnectionId.value) {
    return;
  }
  // 收到新消息后，引导性提示完成使命，之后清空消息也不再重新出现。
  if (
    notice.value &&
    (notice.value.connectionId === null ||
      notice.value.connectionId === event.connectionId)
  ) {
    notice.value = null;
  }
  const message = event.payload?.message as Message | undefined;
  if (!message || typeof message.messageId !== "string") {
    return;
  }
  if (!matchesFilters(message)) {
    return;
  }
  if (messages.value.some((item) => item.messageId === message.messageId)) {
    return;
  }
  messages.value = [message, ...messages.value];
  if (messages.value.length > MAX_LIVE_MESSAGES) {
    messages.value = messages.value.slice(0, MAX_LIVE_MESSAGES);
  }
  total.value += 1;
}

function select(messageId: string | null): void {
  selectedId.value = messageId;
  activeField.value = null;
}

function setActiveField(field: ParsedField | null): void {
  activeField.value = field;
}

/** 设置消息区提示；传空字符串清除。给出 connectionId 时只在对应连接显示。 */
function setNotice(value: string, connectionId: string | null = null): void {
  notice.value = value ? { text: value, connectionId } : null;
}

/** 关闭消息区提示。 */
function dismissNotice(): void {
  notice.value = null;
}

/** 消息流状态；组件可多次调用。 */
export function useMessages() {
  return {
    messages,
    total,
    hasMore,
    loading,
    keyword,
    directionFilter,
    originFilter,
    commandFilter,
    hasFilter,
    selectedId,
    activeField,
    currentConnectionId,
    notice,
    resetFilters,
    load,
    loadOlder,
    clearAll,
    handleEvent,
    select,
    setActiveField,
    setNotice,
    dismissNotice,
  };
}
