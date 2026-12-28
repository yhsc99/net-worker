/**
 * 事件与错误提示状态。
 *
 * 模块级单例：全应用共享同一份错误列表与事件游标，避免重复订阅。
 */
import { computed, ref } from "vue";
import { ensureEventBridge, onNwEvent } from "../api/events";
import { normalizeError } from "../api/commands";
import type { ErrorPayload, NwEvent } from "../types";

const errors = ref<ErrorPayload[]>([]);
const lastEventId = ref(0);
const lastEventTime = ref<number | null>(null);

let bound = false;

/** 追加一条错误提示，最多保留 5 条；相同错误只保留一条。 */
export function reportError(error: unknown): void {
  const payload = normalizeError(error);
  const existing = errors.value.find(
    (item) => item.code === payload.code && item.message === payload.message,
  );
  if (existing) {
    errors.value = errors.value.filter((item) => item !== existing);
  }
  errors.value = [payload, ...errors.value].slice(0, 5);
}

function handleEvent(event: NwEvent): void {
  lastEventId.value = event.eventId;
  lastEventTime.value = event.eventTime;
  if (event.kind === "ERROR") {
    const payload = event.payload?.error;
    const ruleName = event.payload?.ruleName;
    const error = normalizeError(
      payload ?? { code: "INTERNAL", message: "发生未知运行错误" },
    );
    if (typeof ruleName === "string" && ruleName) {
      reportError({ ...error, message: `规则「${ruleName}」执行失败：${error.message}` });
      return;
    }
    reportError(error);
  }
}

function bind(): void {
  if (bound) {
    return;
  }
  bound = true;
  onNwEvent(handleEvent);
}

/** 事件与错误状态；组件可多次调用。 */
export function useEvents() {
  bind();

  function start(): void {
    void ensureEventBridge();
  }

  function dismiss(index: number): void {
    errors.value = errors.value.filter((_, item) => item !== index);
  }

  /** 按错误对象本身关闭一条提示。 */
  function dismissError(payload: ErrorPayload): void {
    errors.value = errors.value.filter((item) => item !== payload);
  }

  function dismissAll(): void {
    errors.value = [];
  }

  return {
    errors,
    lastEventId,
    lastEventTime,
    errorCount: computed(() => errors.value.length),
    start,
    reportError,
    dismiss,
    dismissError,
    dismissAll,
  };
}
