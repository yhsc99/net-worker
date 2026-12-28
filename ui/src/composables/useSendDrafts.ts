/**
 * 发送区草稿缓存（模块级单例）。
 *
 * 按连接保存未发送的输入内容与目标选择：切换连接不串内容，
 * 去定时发送 / 协议包 / 设置页再回来也不丢。
 */
import type { SendMode } from "../types";

export interface SendDraft {
  source: string;
  mode: SendMode;
  content: string;
  targetType: string;
  targetPeerId: string;
  targetAddress: string;
}

const draftCache = new Map<string, SendDraft>();

export function getSendDraft(connectionId: string | null): SendDraft | undefined {
  return connectionId ? draftCache.get(connectionId) : undefined;
}

export function saveSendDraft(connectionId: string, draft: SendDraft): void {
  draftCache.set(connectionId, draft);
}
