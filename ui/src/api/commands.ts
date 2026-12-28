/**
 * Tauri 命令封装。
 *
 * 命令名严格对应 DESIGN 第 10 节；入参使用 camelCase，错误统一归一为
 * `{ code, message, detail }`。
 */
import { invoke } from "@tauri-apps/api/core";
import type {
  AlgorithmInfo,
  AlgorithmLoadReport,
  AlgorithmRestoreReport,
  AlgorithmTestReport,
  BuildFrameInput,
  BuildFrameResult,
  ConnectionFormInput,
  ConnectionView,
  ErrorPayload,
  Message,
  MessagePage,
  MessageQuery,
  PackSummary,
  PackValidation,
  ParsedFrame,
  Peer,
  PeriodicSend,
  PeriodicTask,
  PeriodicTaskView,
  PickPackFileResult,
  ProtocolPack,
  RuleStatus,
  SendMessageInput,
  Settings,
  StateSnapshot,
  TemplateInfo,
  TestRunResult,
} from "../types";

/** 是否运行在 Tauri WebView 内。 */
export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** 把任意错误归一为统一错误载荷。 */
export function normalizeError(error: unknown): ErrorPayload {
  if (typeof error === "string") {
    return { code: "INTERNAL", message: error };
  }
  if (error && typeof error === "object") {
    const candidate = error as Partial<ErrorPayload> & { message?: unknown };
    if (typeof candidate.message === "string") {
      return {
        code:
          typeof candidate.code === "string" ? candidate.code : "INTERNAL",
        message: candidate.message,
        detail: candidate.detail,
      };
    }
  }
  if (error instanceof Error) {
    return { code: "INTERNAL", message: error.message };
  }
  return { code: "INTERNAL", message: "未知错误" };
}

/** 调用命令并把错误统一抛出为 `ErrorPayload`。 */
async function call<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (!isTauriRuntime()) {
    throw {
      code: "INTERNAL",
      message: "当前不在 Tauri 运行环境中，无法调用后端命令。",
    } satisfies ErrorPayload;
  }
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw normalizeError(error);
  }
}

// —— 连接 ——

export function listConnections(): Promise<ConnectionView[]> {
  return call("list_connections");
}

export function createConnection(
  input: ConnectionFormInput,
): Promise<ConnectionView> {
  return call("create_connection", { ...input });
}

export function updateConnection(
  connectionId: string,
  input: ConnectionFormInput,
): Promise<ConnectionView> {
  return call("update_connection", { connectionId, ...input });
}

export function deleteConnection(connectionId: string): Promise<null> {
  return call("delete_connection", { connectionId });
}

export function startConnection(connectionId: string): Promise<ConnectionView> {
  return call("start_connection", { connectionId });
}

export function stopConnection(connectionId: string): Promise<ConnectionView> {
  return call("stop_connection", { connectionId });
}

/** 设置或清除连接级定时发送；运行中的连接也会立即生效。 */
export function setPeriodicSend(
  connectionId: string,
  periodicSend: PeriodicSend | null,
): Promise<ConnectionView> {
  return call("set_periodic_send", { connectionId, periodicSend });
}

/** 列出全部连接的定时任务与运行状态。 */
export function listPeriodicTasks(): Promise<PeriodicTaskView[]> {
  return call("list_periodic_tasks");
}

/** 新建或更新定时任务；新建时任务 ID 传空字符串。 */
export function savePeriodicTask(
  connectionId: string,
  task: PeriodicTask,
): Promise<PeriodicTaskView> {
  return call("save_periodic_task", { connectionId, task });
}

/** 删除指定定时任务。 */
export function deletePeriodicTask(
  connectionId: string,
  taskId: string,
): Promise<null> {
  return call("delete_periodic_task", { connectionId, taskId });
}

/** 启用或停用指定定时任务。 */
export function setPeriodicTaskEnabled(
  connectionId: string,
  taskId: string,
  enabled: boolean,
): Promise<PeriodicTaskView> {
  return call("set_periodic_task_enabled", {
    connectionId,
    taskId,
    enabled,
  });
}

export function listPeers(connectionId: string): Promise<Peer[]> {
  return call("list_peers", { connectionId });
}

export function setPeerVars(
  connectionId: string,
  peerId: string,
  vars: Record<string, string>,
): Promise<Peer> {
  return call("set_peer_vars", { connectionId, peerId, vars });
}

// —— 消息 ——

export function sendMessage(input: SendMessageInput): Promise<Message> {
  return call("send_message", { ...input });
}

export function listMessages(
  connectionId: string,
  query: MessageQuery,
): Promise<MessagePage> {
  return call("list_messages", { connectionId, query });
}

export function getMessage(
  connectionId: string,
  messageId: string,
): Promise<Message> {
  return call("get_message", { connectionId, messageId });
}

export function clearMessages(connectionId: string): Promise<null> {
  return call("clear_messages", { connectionId });
}

// —— 协议包 ——

export function listPacks(): Promise<PackSummary[]> {
  return call("list_packs");
}

export function getPack(packId: string): Promise<ProtocolPack> {
  return call("get_pack", { packId });
}

export function getPackGuide(packId: string): Promise<string> {
  return call("get_pack_guide", { packId });
}

export function validatePack(
  pack: ProtocolPack,
  guide: string,
): Promise<PackValidation> {
  return call("validate_pack", { pack, guide });
}

export function importPack(
  pack: ProtocolPack,
  guide: string,
  strategy: "COPY" | "REPLACE" | "MERGE",
): Promise<PackSummary> {
  return call("import_pack", { pack, guide, strategy });
}

export function exportPack(packId: string): Promise<ProtocolPack> {
  return call("export_pack", { packId });
}

export function savePack(pack: ProtocolPack, guide: string): Promise<PackSummary> {
  return call("save_pack", { pack, guide });
}

/** 弹出系统文件选择器选择 `.nwpkg.json`，并读取同目录说明；取消返回 null。 */
export function pickPackFile(): Promise<PickPackFileResult | null> {
  return call("pick_pack_file");
}

/** 弹出系统目录选择器，写出 `<id>.nwpkg.json` 与 `<id>.md`；返回目录路径，取消返回 null。 */
export function exportPackToDir(packId: string): Promise<string | null> {
  return call("export_pack_to_dir", { packId });
}

export function deletePack(packId: string): Promise<null> {
  return call("delete_pack", { packId });
}

export function listTemplates(packId: string): Promise<TemplateInfo[]> {
  return call("list_templates", { packId });
}

// —— 拆解与组装 ——

export function parseFrame(input: {
  packId: string;
  layoutId?: string;
  direction?: string;
  dataHex: string;
}): Promise<ParsedFrame> {
  return call("parse_frame", { ...input });
}

export function buildFrame(input: BuildFrameInput): Promise<BuildFrameResult> {
  return call("build_frame", { ...input });
}

// —— 规则 ——

export function listRules(connectionId: string): Promise<RuleStatus[]> {
  return call("list_rules", { connectionId });
}

export function setRuleEnabled(
  connectionId: string,
  ruleId: string,
  enabled: boolean,
): Promise<null> {
  return call("set_rule_enabled", { connectionId, ruleId, enabled });
}

export function testRule(input: {
  packId: string;
  dataHex: string;
  ruleId?: string;
}): Promise<TestRunResult> {
  return call("test_rule", { ...input });
}

// —— 算法 ——

export function listAlgorithms(): Promise<AlgorithmInfo[]> {
  return call("list_algorithms");
}

export function createAlgorithm(
  id: string,
  name?: string,
): Promise<AlgorithmInfo> {
  return call("create_algorithm", { id, name: name ?? null });
}

export function removeAlgorithm(id: string): Promise<null> {
  return call("remove_algorithm", { id });
}

export function reloadAlgorithms(): Promise<AlgorithmLoadReport> {
  return call("reload_algorithms");
}

/** 补回缺失的默认算法；已有算法的目录不覆盖。 */
export function restoreDefaultAlgorithms(): Promise<AlgorithmRestoreReport> {
  return call("restore_default_algorithms");
}

export function testAlgorithm(
  algorithmId: string,
  dataHex: string,
  params?: Record<string, unknown>,
): Promise<AlgorithmTestReport> {
  return call("test_algorithm", { algorithmId, dataHex, params: params ?? {} });
}

/** 用系统文件管理器打开 data/algorithms/；仅界面调用。 */
export function openAlgorithmsDir(): Promise<null> {
  return call("open_algorithms_dir");
}

// —— 状态与设置 ——

export function getState(): Promise<StateSnapshot> {
  return call("get_state");
}

export function getSettings(): Promise<Settings> {
  return call("get_settings");
}

export function updateSettings(settings: Settings): Promise<Settings> {
  return call("update_settings", { settings });
}

/** 弹出系统目录选择器；取消时返回 null。 */
export function pickDataDir(): Promise<string | null> {
  return call("pick_data_dir");
}
