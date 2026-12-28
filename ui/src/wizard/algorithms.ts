/**
 * 算法注册表接入：把后端 `list_algorithms` 的结果原样翻译成下拉选项。
 *
 * 所有算法都是 `data/algorithms/` 里的脚本，下拉不再区分来源；每次重新加载
 * 后都通过 `registerChecksumAlgorithms` 整体覆盖，组件不保存副本。
 */
import { isTauriRuntime, listAlgorithms } from "../api/commands";
import type { AlgorithmInfo } from "../types";
import {
  registerChecksumAlgorithms,
  type ChecksumAlgorithmOption,
} from "./options";

let cachedInfos: AlgorithmInfo[] = [];

/** 最近一次成功读取的算法列表。 */
export function cachedAlgorithmInfos(): AlgorithmInfo[] {
  return cachedInfos;
}

/** 统一的下拉名称：算法名（id）· 宽度，不标注来源。 */
function optionLabel(info: AlgorithmInfo): string {
  const name = info.name.trim() || info.id;
  const sameId = name.toLowerCase() === info.id.toLowerCase();
  const idSuffix = sameId ? "" : `（${info.id}）`;
  return info.available
    ? `${name}${idSuffix} · ${info.width} 字节`
    : `${name}${idSuffix}（加载失败）`;
}

/** 把后端算法列表翻译为下拉选项。 */
export function algorithmOptionsFrom(
  infos: AlgorithmInfo[],
): ChecksumAlgorithmOption[] {
  return infos.map((info) => {
    const hasSystemEndian = (info.params ?? []).some(
      (param) => param.source === "system" && param.name === "endian",
    );
    return {
      value: info.id,
      label: optionLabel(info),
      hint:
        info.description?.trim() ||
        (info.available
          ? `结果为 ${info.width} 字节；参数在协议包里绑定变量名。`
          : "脚本加载失败，请到「设置 → 算法」查看原因。"),
      width: info.width,
      endianFree: !hasSystemEndian,
      source: info.source,
      params: info.params ?? [],
      available: info.available,
      description: info.description ?? undefined,
    };
  });
}

/** 读取后端算法列表并覆盖下拉；非 Tauri 环境保持兜底列表。 */
export async function refreshAlgorithmOptions(): Promise<AlgorithmInfo[]> {
  if (!isTauriRuntime()) {
    return cachedInfos;
  }
  const infos = await listAlgorithms();
  cachedInfos = infos;
  registerChecksumAlgorithms(algorithmOptionsFrom(infos));
  return infos;
}
