/**
 * 定时任务列表状态。
 *
 * 模块级单例：任务列表、加载状态与增删改查；供定时任务页与发送区快速定时共用。
 */
import { ref } from "vue";
import {
  deletePeriodicTask,
  listPeriodicTasks,
  savePeriodicTask,
  setPeriodicTaskEnabled,
} from "../api/commands";
import { reportError } from "./useEvents";
import type { PeriodicTask, PeriodicTaskView } from "../types";

const tasks = ref<PeriodicTaskView[]>([]);
const loading = ref(false);
const saving = ref(false);
let inFlight: Promise<void> | null = null;

/** 任务视图是否完全一致；用于后台轮询时跳过未变化的行。 */
function sameTaskView(a: PeriodicTaskView, b: PeriodicTaskView): boolean {
  return (
    a.id === b.id &&
    a.connectionId === b.connectionId &&
    a.connectionName === b.connectionName &&
    a.enabled === b.enabled &&
    a.intervalMs === b.intervalMs &&
    a.templateId === b.templateId &&
    (a.target ?? null) === (b.target ?? null) &&
    a.running === b.running &&
    Boolean(a.waitingForPeer) === Boolean(b.waitingForPeer) &&
    a.lastSentAt === b.lastSentAt &&
    JSON.stringify(a.lastError ?? null) === JSON.stringify(b.lastError ?? null) &&
    JSON.stringify(a.values ?? null) === JSON.stringify(b.values ?? null) &&
    JSON.stringify(a.vars ?? null) === JSON.stringify(b.vars ?? null) &&
    JSON.stringify(a.manual ?? null) === JSON.stringify(b.manual ?? null)
  );
}

/** 就地合并列表：只替换真正变化的行，避免整表重建造成闪烁。 */
function mergeTasks(list: PeriodicTaskView[]): void {
  const current = tasks.value;
  if (current.length !== list.length) {
    tasks.value = list;
    return;
  }
  for (let index = 0; index < list.length; index += 1) {
    const next = list[index];
    if (!sameTaskView(current[index], next)) {
      tasks.value[index] = next;
    }
  }
}

async function refresh(
  options: { force?: boolean; silent?: boolean } = {},
): Promise<void> {
  const { force = false, silent = false } = options;
  if (inFlight && !force) {
    return inFlight;
  }
  if (!silent) {
    loading.value = true;
  }
  const run = (async () => {
    try {
      mergeTasks(await listPeriodicTasks());
    } catch (error) {
      reportError(error);
    } finally {
      if (!silent) {
        loading.value = false;
      }
      inFlight = null;
    }
  })();
  inFlight = run;
  return run;
}

function replaceTask(view: PeriodicTaskView): void {
  const index = tasks.value.findIndex(
    (item) =>
      item.connectionId === view.connectionId && item.id === view.id,
  );
  if (index >= 0) {
    tasks.value[index] = view;
  } else {
    tasks.value.push(view);
  }
}

async function save(
  connectionId: string,
  task: PeriodicTask,
): Promise<PeriodicTaskView | null> {
  saving.value = true;
  try {
    const view = await savePeriodicTask(connectionId, task);
    replaceTask(view);
    return view;
  } catch (error) {
    reportError(error);
    return null;
  } finally {
    saving.value = false;
  }
}

async function setEnabled(
  connectionId: string,
  taskId: string,
  enabled: boolean,
): Promise<PeriodicTaskView | null> {
  saving.value = true;
  try {
    const view = await setPeriodicTaskEnabled(connectionId, taskId, enabled);
    replaceTask(view);
    return view;
  } catch (error) {
    reportError(error);
    return null;
  } finally {
    saving.value = false;
  }
}

async function remove(
  connectionId: string,
  taskId: string,
): Promise<boolean> {
  saving.value = true;
  try {
    await deletePeriodicTask(connectionId, taskId);
    tasks.value = tasks.value.filter(
      (item) => !(item.connectionId === connectionId && item.id === taskId),
    );
    return true;
  } catch (error) {
    reportError(error);
    return false;
  } finally {
    saving.value = false;
  }
}

/** 定时任务状态；组件可多次调用。 */
export function usePeriodicTasks() {
  return {
    tasks,
    loading,
    saving,
    refresh,
    save,
    setEnabled,
    remove,
  };
}
