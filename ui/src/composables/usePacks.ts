/**
 * 协议包状态。
 *
 * 列表一律通过 `list_packs` 获取，不依赖 `get_state.packs`。
 */
import { ref } from "vue";
import {
  deletePack,
  exportPackToDir,
  getPack,
  getPackGuide,
  importPack,
  listPacks,
  savePack,
} from "../api/commands";
import type { PackSummary, ProtocolPack } from "../types";
import { reportError } from "./useEvents";

const packs = ref<PackSummary[]>([]);
const selectedId = ref<string | null>(null);
const currentPack = ref<ProtocolPack | null>(null);
const loading = ref(false);
const packLoading = ref(false);
const saving = ref(false);

interface RefreshOptions {
  /** 选中项仍在时重新读取当前包内容（外部写入后用）。 */
  reloadCurrent?: boolean;
  /** 没有选中项时是否自动选中第一个包。 */
  autoSelect?: boolean;
}

let inFlight: Promise<void> | null = null;
let selectRequest = 0;

/** 让尚未返回的协议包读取失效，避免旧响应覆盖当前选择。 */
function invalidatePendingSelect(): void {
  selectRequest += 1;
  packLoading.value = false;
}

async function refresh(options: RefreshOptions = {}): Promise<void> {
  if (inFlight) {
    return inFlight;
  }
  inFlight = doRefresh(options);
  try {
    await inFlight;
  } finally {
    inFlight = null;
  }
}

async function doRefresh(options: RefreshOptions): Promise<void> {
  loading.value = true;
  try {
    const list = await listPacks();
    packs.value = list;
    const previous = selectedId.value;
    const stillExists =
      previous !== null && list.some((item) => item.id === previous);
    if (previous !== null && !stillExists) {
      invalidatePendingSelect();
      selectedId.value = null;
      currentPack.value = null;
    }
    if (options.reloadCurrent && stillExists && previous !== null) {
      await select(previous);
    } else if (options.autoSelect !== false && !previous && list.length > 0) {
      await select(list[0].id);
    }
  } catch (error) {
    reportError(error);
  } finally {
    loading.value = false;
  }
}

/** 外部（MCP）写入后的刷新：保持选中并重读当前包，不自动改选其它包。 */
async function refreshFromEvent(): Promise<void> {
  let request = selectRequest;
  let ownsRequest = false;
  try {
    const list = await listPacks();
    packs.value = list;
    const id = selectedId.value;
    if (!id) {
      return;
    }
    if (!list.some((item) => item.id === id)) {
      invalidatePendingSelect();
      selectedId.value = null;
      currentPack.value = null;
      return;
    }
    request = ++selectRequest;
    ownsRequest = true;
    const pack = await getPack(id);
    if (request !== selectRequest) {
      return;
    }
    currentPack.value = pack;
    packLoading.value = false;
  } catch (error) {
    if (request === selectRequest) {
      if (ownsRequest) {
        packLoading.value = false;
      }
      reportError(error);
    }
  }
}

async function select(packId: string): Promise<void> {
  const request = ++selectRequest;
  selectedId.value = packId;
  packLoading.value = true;
  try {
    const pack = await getPack(packId);
    if (request !== selectRequest) {
      return;
    }
    currentPack.value = pack;
  } catch (error) {
    if (request !== selectRequest) {
      return;
    }
    currentPack.value = null;
    reportError(error);
  } finally {
    if (request === selectRequest) {
      packLoading.value = false;
    }
  }
}

async function save(pack: ProtocolPack, guide: string): Promise<boolean> {
  saving.value = true;
  try {
    const summary = await savePack(pack, guide);
    if (selectedId.value === summary.id) {
      await select(summary.id);
    }
    await refresh();
    return true;
  } catch (error) {
    reportError(error);
    return false;
  } finally {
    saving.value = false;
  }
}

/** 新建协议包：保存成功后才切换选中项，失败时抛给调用方在弹窗内展示。 */
async function saveNew(pack: ProtocolPack, guide: string): Promise<PackSummary> {
  saving.value = true;
  try {
    const summary = await savePack(pack, guide);
    await refresh();
    await select(summary.id);
    return summary;
  } finally {
    saving.value = false;
  }
}

/**
 * 导入协议包并返回实际落盘摘要（`COPY` 时 ID 可能变化）。
 *
 * 失败时由全局错误提示展示并返回 `null`，调用方据此决定是否提示成功。
 */
async function importFromJson(
  pack: ProtocolPack,
  guide: string,
  strategy: "COPY" | "REPLACE" | "MERGE",
): Promise<PackSummary | null> {
  saving.value = true;
  try {
    const summary = await importPack(pack, guide, strategy);
    await refresh();
    await select(summary.id);
    return summary;
  } catch (error) {
    reportError(error);
    return null;
  } finally {
    saving.value = false;
  }
}

async function remove(packId: string): Promise<boolean> {
  try {
    await deletePack(packId);
    if (selectedId.value === packId) {
      invalidatePendingSelect();
      selectedId.value = null;
      currentPack.value = null;
    }
    await refresh({ autoSelect: selectedId.value === null });
    return true;
  } catch (error) {
    reportError(error);
    return false;
  }
}

/** 读取指定协议包的同目录说明正文；失败时由全局错误提示展示并返回 null。 */
async function loadGuide(packId: string): Promise<string | null> {
  try {
    return await getPackGuide(packId);
  } catch (error) {
    reportError(error);
    return null;
  }
}

/** 选择目录并成对导出 `<id>.nwpkg.json` 与 `<id>.md`，返回目标目录。 */
async function exportToDir(packId: string): Promise<string | null> {
  try {
    return await exportPackToDir(packId);
  } catch (error) {
    reportError(error);
    return null;
  }
}

/** 协议包状态；组件可多次调用。 */
export function usePacks() {
  return {
    packs,
    selectedId,
    currentPack,
    loading,
    packLoading,
    saving,
    refresh,
    refreshFromEvent,
    select,
    save,
    saveNew,
    importFromJson,
    remove,
    loadGuide,
    exportToDir,
  };
}
