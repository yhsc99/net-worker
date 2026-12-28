/**
 * 前端事件订阅。
 *
 * 单一事件名 `nw://event`：`MESSAGE` 事件为 50ms 聚合后的 `Event[]`，
 * 其余事件为单个 `Event`。本模块把两种形态统一为逐条回调。
 *
 * 数据写入使用独立事件名 `nw://data-changed`，不进入事件缓冲，避免影响
 * MCP `wait_events` 的既有游标契约。
 */
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { isTauriRuntime } from "./commands";
import type { NwEvent } from "../types";

/** 后端固定的前端事件名。 */
export const NW_EVENT_NAME = "nw://event";
/** 数据写入后的独立通知事件名。 */
export const NW_DATA_CHANGED_EVENT = "nw://data-changed";

/** 数据变更类别。 */
export type DataCategory = "packs" | "algorithms" | "connections" | "settings";
/** 数据变更来源。 */
export type DataSource = "ui" | "mcp";

/** `nw://data-changed` 事件载荷。 */
export interface DataChangedPayload {
  category: DataCategory;
  action: string;
  source: DataSource;
  id?: string;
}

type EventHandler = (event: NwEvent) => void;
type DataChangedHandler = (payload: DataChangedPayload) => void;

const handlers = new Set<EventHandler>();
const dataChangedHandlers = new Set<DataChangedHandler>();
let unlisten: UnlistenFn | null = null;
let dataUnlisten: UnlistenFn | null = null;
let starting: Promise<void> | null = null;

/** 订阅已解析事件；返回取消订阅函数。 */
export function onNwEvent(handler: EventHandler): () => void {
  handlers.add(handler);
  return () => {
    handlers.delete(handler);
  };
}

/** 订阅数据变更通知；返回取消订阅函数。 */
export function onDataChanged(handler: DataChangedHandler): () => void {
  dataChangedHandlers.add(handler);
  return () => {
    dataChangedHandlers.delete(handler);
  };
}

function dispatch(payload: NwEvent | NwEvent[] | null | undefined): void {
  if (!payload) {
    return;
  }
  const events = Array.isArray(payload) ? payload : [payload];
  for (const event of events) {
    if (!event || typeof event.eventId !== "number") {
      continue;
    }
    for (const handler of handlers) {
      try {
        handler(event);
      } catch (error) {
        console.error("事件处理失败", error);
      }
    }
  }
}

function dispatchDataChanged(
  payload: DataChangedPayload | null | undefined,
): void {
  if (!payload || typeof payload.category !== "string") {
    return;
  }
  for (const handler of dataChangedHandlers) {
    try {
      handler(payload);
    } catch (error) {
      console.error("数据变更通知处理失败", error);
    }
  }
}

/** 启动全局事件桥；非 Tauri 环境直接跳过。 */
export function ensureEventBridge(): Promise<void> {
  if (!isTauriRuntime()) {
    return Promise.resolve();
  }
  if (starting) {
    return starting;
  }
  starting = Promise.all([
    listen<NwEvent | NwEvent[]>(NW_EVENT_NAME, (event) => {
      dispatch(event.payload);
    }).then((stop) => {
      unlisten = stop;
    }),
    listen<DataChangedPayload>(NW_DATA_CHANGED_EVENT, (event) => {
      dispatchDataChanged(event.payload);
    }).then((stop) => {
      dataUnlisten = stop;
    }),
  ])
    .then(() => undefined)
    .catch((error) => {
      starting = null;
      console.error("订阅事件失败", error);
    });
  return starting;
}

/** 停止事件桥（仅用于热重载或退出）。 */
export async function stopEventBridge(): Promise<void> {
  const stop = unlisten;
  const stopData = dataUnlisten;
  unlisten = null;
  dataUnlisten = null;
  starting = null;
  await Promise.all([stop?.(), stopData?.()]);
}
