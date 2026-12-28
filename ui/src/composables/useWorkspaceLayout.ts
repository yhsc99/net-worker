/**
 * 工作区布局状态：左右栏宽、发送区高度与显示状态。
 *
 * 模块级单例，尺寸与显示状态持久化到 localStorage；尺寸按窗口大小收敛，
 * 避免负宽、遮挡或把中间工作区挤没。
 */
import { ref } from "vue";

export type WorkspacePanel = "left" | "right" | "send";

export interface WorkspaceLayoutState {
  leftWidth: number;
  rightWidth: number;
  sendHeight: number;
  leftVisible: boolean;
  rightVisible: boolean;
  sendVisible: boolean;
}

export const DEFAULT_LAYOUT: WorkspaceLayoutState = {
  leftWidth: 248,
  rightWidth: 320,
  sendHeight: 300,
  leftVisible: true,
  rightVisible: true,
  sendVisible: true,
};

const STORAGE_KEY = "nw.workspaceLayout.v1";
const MIN_LEFT_WIDTH = 180;
const MIN_RIGHT_WIDTH = 220;
const MIN_SEND_HEIGHT = 140;
const MIN_CENTER_WIDTH = 360;
const SPLIT_HANDLE_SIZE = 6;

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

function loadLayout(): WorkspaceLayoutState {
  if (typeof window === "undefined") {
    return { ...DEFAULT_LAYOUT };
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return { ...DEFAULT_LAYOUT };
    }
    const parsed = JSON.parse(raw) as Partial<WorkspaceLayoutState>;
    return {
      leftWidth:
        typeof parsed.leftWidth === "number"
          ? parsed.leftWidth
          : DEFAULT_LAYOUT.leftWidth,
      rightWidth:
        typeof parsed.rightWidth === "number"
          ? parsed.rightWidth
          : DEFAULT_LAYOUT.rightWidth,
      sendHeight:
        typeof parsed.sendHeight === "number"
          ? parsed.sendHeight
          : DEFAULT_LAYOUT.sendHeight,
      leftVisible: parsed.leftVisible !== false,
      rightVisible: parsed.rightVisible !== false,
      sendVisible: parsed.sendVisible !== false,
    };
  } catch {
    return { ...DEFAULT_LAYOUT };
  }
}

const layout = ref<WorkspaceLayoutState>(loadLayout());

function saveLayout(): void {
  if (typeof window === "undefined") {
    return;
  }
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(layout.value));
  } catch {
    // 本地存储不可用时只保留运行期状态。
  }
}

/** 按当前窗口大小收敛全部尺寸；不产生负宽或遮挡。 */
function clampToViewport(): void {
  const viewportWidth =
    typeof window === "undefined" ? 1280 : window.innerWidth;
  const viewportHeight =
    typeof window === "undefined" ? 800 : window.innerHeight;
  const state = layout.value;
  let left = state.leftWidth;
  let right = state.rightWidth;

  const maxLeft = Math.min(480, Math.max(MIN_LEFT_WIDTH, viewportWidth * 0.4));
  const maxRight = Math.min(
    460,
    Math.max(MIN_RIGHT_WIDTH, viewportWidth * 0.36),
  );
  left = clamp(left, MIN_LEFT_WIDTH, maxLeft);
  right = clamp(right, MIN_RIGHT_WIDTH, maxRight);

  if (state.leftVisible && state.rightVisible) {
    const maxSum = Math.max(
      MIN_LEFT_WIDTH + MIN_RIGHT_WIDTH,
      viewportWidth - MIN_CENTER_WIDTH - SPLIT_HANDLE_SIZE * 2,
    );
    if (left + right > maxSum) {
      const overflow = left + right - maxSum;
      const leftRoom = left - MIN_LEFT_WIDTH;
      const rightRoom = right - MIN_RIGHT_WIDTH;
      const totalRoom = leftRoom + rightRoom;
      if (totalRoom > 0) {
        const shrinkLeft = Math.min(leftRoom, (overflow * leftRoom) / totalRoom);
        left -= shrinkLeft;
        right = Math.max(MIN_RIGHT_WIDTH, right - (overflow - shrinkLeft));
        if (left + right > maxSum) {
          left = Math.max(MIN_LEFT_WIDTH, maxSum - right);
        }
      }
    }
  } else if (state.leftVisible) {
    left = Math.min(left, Math.max(MIN_LEFT_WIDTH, viewportWidth - 360));
  } else if (state.rightVisible) {
    right = Math.min(right, Math.max(MIN_RIGHT_WIDTH, viewportWidth - 360));
  }

  const maxSend = Math.min(600, Math.max(MIN_SEND_HEIGHT, viewportHeight * 0.55));
  const send = clamp(state.sendHeight, MIN_SEND_HEIGHT, maxSend);
  const next: WorkspaceLayoutState = {
    ...state,
    leftWidth: Math.round(left),
    rightWidth: Math.round(right),
    sendHeight: Math.round(send),
  };
  if (
    next.leftWidth !== state.leftWidth ||
    next.rightWidth !== state.rightWidth ||
    next.sendHeight !== state.sendHeight
  ) {
    layout.value = next;
    saveLayout();
  }
}

function setLeftWidth(width: number): void {
  layout.value = { ...layout.value, leftWidth: width };
  clampToViewport();
  saveLayout();
}

function setRightWidth(width: number): void {
  layout.value = { ...layout.value, rightWidth: width };
  clampToViewport();
  saveLayout();
}

function setSendHeight(height: number): void {
  layout.value = { ...layout.value, sendHeight: height };
  clampToViewport();
  saveLayout();
}

function togglePanel(panel: WorkspacePanel): void {
  if (panel === "left") {
    layout.value = { ...layout.value, leftVisible: !layout.value.leftVisible };
  } else if (panel === "right") {
    layout.value = {
      ...layout.value,
      rightVisible: !layout.value.rightVisible,
    };
  } else {
    layout.value = { ...layout.value, sendVisible: !layout.value.sendVisible };
  }
  clampToViewport();
  saveLayout();
}

function resetLeftWidth(): void {
  setLeftWidth(DEFAULT_LAYOUT.leftWidth);
}

function resetRightWidth(): void {
  setRightWidth(DEFAULT_LAYOUT.rightWidth);
}

function resetSendHeight(): void {
  setSendHeight(DEFAULT_LAYOUT.sendHeight);
}

/** 工作区布局状态；组件可多次调用。 */
export function useWorkspaceLayout() {
  return {
    layout,
    clampToViewport,
    setLeftWidth,
    setRightWidth,
    setSendHeight,
    togglePanel,
    resetLeftWidth,
    resetRightWidth,
    resetSendHeight,
  };
}
