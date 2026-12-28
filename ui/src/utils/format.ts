/**
 * 展示格式化纯函数。
 *
 * 不依赖任何框架，供消息流、连接信息与协议包视图复用。
 */
import type {
  ConnectionState,
  Direction,
  FieldStatus,
  MessageOrigin,
  ParseStatus,
  SendMode,
} from "../types";

function pad(value: number, width = 2): string {
  return String(value).padStart(width, "0");
}

/** 本地时间 `HH:mm:ss.SSS`。 */
export function formatClock(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) {
    return "—";
  }
  const date = new Date(ms);
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(
    date.getSeconds(),
  )}.${pad(date.getMilliseconds(), 3)}`;
}

/** 本地日期 `YYYY-MM-DD`。 */
export function formatDate(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) {
    return "—";
  }
  const date = new Date(ms);
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** 本地日期时间 `YYYY-MM-DD HH:mm:ss`。 */
export function formatDateTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) {
    return "—";
  }
  const date = new Date(ms);
  return `${formatDate(ms)} ${pad(date.getHours())}:${pad(
    date.getMinutes(),
  )}:${pad(date.getSeconds())}`;
}

/** 字节数展示。 */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return "—";
  }
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / 1024 / 1024).toFixed(2)} MiB`;
}

/** 毫秒时长展示。 */
export function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) {
    return "—";
  }
  const total = Math.floor(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) {
    return `${hours} 时 ${minutes} 分 ${seconds} 秒`;
  }
  if (minutes > 0) {
    return `${minutes} 分 ${seconds} 秒`;
  }
  return `${seconds} 秒`;
}

/** 方向中文名。 */
export function formatDirection(direction: Direction): string {
  switch (direction) {
    case "RX":
      return "接收";
    case "TX":
      return "发送";
    default:
      return "系统";
  }
}

/** 消息来源中文名。 */
export function formatOrigin(origin: MessageOrigin): string {
  switch (origin) {
    case "MANUAL":
      return "人工";
    case "RULE":
      return "规则发出";
    case "AI":
      return "AI";
    default:
      return "系统";
  }
}

/** 发送编码中文名。 */
export function formatSendMode(mode: SendMode): string {
  switch (mode) {
    case "HEX":
      return "HEX";
    case "BASE64":
      return "BASE64";
    default:
      return "文本";
  }
}

/** 拆解整体状态中文名。 */
export function formatParseStatus(status: ParseStatus): string {
  switch (status) {
    case "OK":
      return "拆解成功";
    case "PARTIAL":
      return "部分成功";
    case "FAILED":
      return "拆解失败";
    default:
      return "未匹配布局";
  }
}

/** 字段状态中文名。 */
export function formatFieldStatus(status: FieldStatus): string {
  return status === "OK" ? "正常" : "失败";
}

/** 连接状态中文名。 */
export function formatConnectionState(state: ConnectionState): string {
  switch (state) {
    case "IDLE":
      return "空闲";
    case "CONNECTING":
      return "连接中";
    case "CONNECTED":
      return "已连接";
    case "LISTENING":
      return "监听中";
    case "FAILED":
      return "失败";
    case "CLOSING":
      return "关闭中";
    default:
      return "已关闭";
  }
}

/** 截断长文本并在末尾追加省略号。 */
export function truncate(text: string, max = 80): string {
  if (text.length <= max) {
    return text;
  }
  return `${text.slice(0, max)}…`;
}
