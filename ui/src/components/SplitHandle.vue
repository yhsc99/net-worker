<script setup lang="ts">
/** 可拖拽分隔条：拖动改变相邻区域尺寸，双击恢复默认。 */
import { onBeforeUnmount, ref } from "vue";

const props = defineProps<{
  /** vertical 分隔左右区域；horizontal 分隔上下区域。 */
  direction: "vertical" | "horizontal";
  label?: string;
}>();

const emit = defineEmits<{
  dragStart: [];
  drag: [dx: number, dy: number];
  dragEnd: [];
  reset: [];
}>();

const dragging = ref(false);
let startX = 0;
let startY = 0;
let previousUserSelect = "";
let previousCursor = "";

function onPointerMove(event: PointerEvent): void {
  if (!dragging.value) {
    return;
  }
  emit("drag", event.clientX - startX, event.clientY - startY);
}

function cleanup(): void {
  window.removeEventListener("pointermove", onPointerMove);
  window.removeEventListener("pointerup", onPointerUp);
  window.removeEventListener("pointercancel", onPointerUp);
  if (typeof document !== "undefined") {
    document.body.style.userSelect = previousUserSelect;
    document.body.style.cursor = previousCursor;
  }
}

function onPointerUp(): void {
  if (!dragging.value) {
    return;
  }
  dragging.value = false;
  cleanup();
  emit("dragEnd");
}

function onPointerDown(event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }
  event.preventDefault();
  dragging.value = true;
  startX = event.clientX;
  startY = event.clientY;
  if (typeof document !== "undefined") {
    previousUserSelect = document.body.style.userSelect;
    previousCursor = document.body.style.cursor;
    document.body.style.userSelect = "none";
    document.body.style.cursor =
      props.direction === "vertical" ? "col-resize" : "row-resize";
  }
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", onPointerUp);
  window.addEventListener("pointercancel", onPointerUp);
  emit("dragStart");
}

function onDoubleClick(): void {
  emit("reset");
}

onBeforeUnmount(() => {
  if (dragging.value) {
    dragging.value = false;
    cleanup();
  }
});
</script>

<template>
  <div
    class="split-handle"
    :class="[
      `split-handle--${direction}`,
      { 'split-handle--dragging': dragging },
    ]"
    role="separator"
    :aria-orientation="direction === 'vertical' ? 'vertical' : 'horizontal'"
    :title="
      label ??
      (direction === 'vertical'
        ? '拖动调整宽度，双击恢复默认'
        : '拖动调整高度，双击恢复默认')
    "
    @pointerdown="onPointerDown"
    @dblclick="onDoubleClick"
  >
    <span class="split-handle__bar" />
  </div>
</template>

<style scoped>
.split-handle {
  flex: none;
  display: flex;
  align-items: center;
  justify-content: center;
  touch-action: none;
  user-select: none;
  background: transparent;
}

.split-handle--vertical {
  width: 6px;
  height: 100%;
  cursor: col-resize;
}

.split-handle--horizontal {
  width: 100%;
  height: 6px;
  cursor: row-resize;
}

.split-handle__bar {
  border-radius: 999px;
  background: #cfd8e3;
  transition: background-color 0.15s ease;
}

.split-handle--vertical .split-handle__bar {
  width: 3px;
  height: 36px;
}

.split-handle--horizontal .split-handle__bar {
  width: 36px;
  height: 3px;
}

.split-handle:hover .split-handle__bar,
.split-handle--dragging .split-handle__bar {
  background: var(--nw-color-primary);
}

.split-handle:hover,
.split-handle--dragging {
  background: rgba(64, 128, 255, 0.08);
}
</style>
