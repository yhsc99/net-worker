<script setup lang="ts">
/** 全局错误提示：右下角轻量浮层，短时自动消失，中文原因优先，不长期遮挡操作区。 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useEvents } from "../composables/useEvents";
import type { ErrorPayload } from "../types";

const { errors, dismissError, dismissAll } = useEvents();

const AUTO_DISMISS_MS = 9_000;
const MAX_VISIBLE = 3;

const timers = new Map<ErrorPayload, number>();
const paused = ref(false);
const expanded = ref<ErrorPayload | null>(null);

const visibleErrors = computed(() => errors.value.slice(0, MAX_VISIBLE));
const hiddenCount = computed(() =>
  Math.max(0, errors.value.length - visibleErrors.value.length),
);

function clearTimer(error: ErrorPayload): void {
  const timer = timers.get(error);
  if (timer !== undefined) {
    window.clearTimeout(timer);
    timers.delete(error);
  }
}

function schedule(error: ErrorPayload): void {
  clearTimer(error);
  if (paused.value) {
    return;
  }
  const timer = window.setTimeout(() => {
    timers.delete(error);
    if (expanded.value === error) {
      expanded.value = null;
    }
    dismissError(error);
  }, AUTO_DISMISS_MS);
  timers.set(error, timer);
}

watch(
  errors,
  (list) => {
    const active = new Set(list);
    for (const error of [...timers.keys()]) {
      if (!active.has(error)) {
        clearTimer(error);
      }
    }
    for (const error of list) {
      if (!timers.has(error)) {
        schedule(error);
      }
    }
    if (expanded.value && !active.has(expanded.value)) {
      expanded.value = null;
    }
  },
  { immediate: true },
);

function onMouseEnter(): void {
  paused.value = true;
  for (const error of [...timers.keys()]) {
    clearTimer(error);
  }
}

function onMouseLeave(): void {
  paused.value = false;
  for (const error of errors.value) {
    if (!timers.has(error)) {
      schedule(error);
    }
  }
}

function toggleDetail(error: ErrorPayload): void {
  expanded.value = expanded.value === error ? null : error;
}

function detailText(detail: unknown): string {
  if (detail === undefined || detail === null) {
    return "";
  }
  if (typeof detail === "string") {
    return detail;
  }
  try {
    return JSON.stringify(detail, null, 2);
  } catch {
    return String(detail);
  }
}

onBeforeUnmount(() => {
  for (const timer of timers.values()) {
    window.clearTimeout(timer);
  }
  timers.clear();
});
</script>

<template>
  <div
    v-if="visibleErrors.length > 0"
    class="error-notice"
    role="status"
    aria-live="polite"
    @mouseenter="onMouseEnter"
    @mouseleave="onMouseLeave"
  >
    <div
      v-for="(error, index) in visibleErrors"
      :key="`${error.code}-${error.message}-${index}`"
      class="error-toast"
    >
      <span class="error-toast__mark" aria-hidden="true">!</span>
      <div class="error-toast__content">
        <div class="error-toast__message">{{ error.message }}</div>
        <button
          v-if="error.detail !== undefined && error.detail !== null"
          type="button"
          class="error-toast__detail-btn"
          @click="toggleDetail(error)"
        >
          {{ expanded === error ? "收起详情" : "查看详情" }}
        </button>
        <pre
          v-if="expanded === error && error.detail !== undefined && error.detail !== null"
          class="error-toast__detail"
        >{{ detailText(error.detail) }}</pre>
      </div>
      <button
        type="button"
        class="error-toast__close"
        title="关闭这条提示"
        aria-label="关闭这条提示"
        @click="dismissError(error)"
      >
        ×
      </button>
    </div>
    <div v-if="hiddenCount > 0 || errors.length > 1" class="error-notice__bar">
      <span v-if="hiddenCount > 0">另有 {{ hiddenCount }} 条提示</span>
      <span v-else>点击提示右侧 × 可关闭</span>
      <button type="button" class="error-notice__clear" @click="dismissAll">
        全部关闭
      </button>
    </div>
  </div>
</template>

<style scoped>
.error-notice {
  position: fixed;
  right: 16px;
  bottom: 16px;
  width: 320px;
  max-width: calc(100vw - 32px);
  z-index: 3000;
  display: flex;
  flex-direction: column;
  gap: 8px;
  pointer-events: none;
}

.error-toast {
  pointer-events: auto;
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 10px 10px 10px 12px;
  border-radius: 8px;
  border: 1px solid #fecaca;
  border-left: 3px solid var(--nw-color-danger);
  background: rgb(255 255 255 / 97%);
  box-shadow: 0 6px 18px rgb(15 23 42 / 14%);
  animation: error-toast-in 0.18s ease-out;
}

@keyframes error-toast-in {
  from {
    opacity: 0;
    transform: translateY(6px);
  }

  to {
    opacity: 1;
    transform: translateY(0);
  }
}

.error-toast__mark {
  flex: none;
  width: 18px;
  height: 18px;
  margin-top: 1px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 50%;
  background: var(--nw-color-danger);
  color: #fff;
  font-size: 12px;
  font-weight: 700;
  line-height: 1;
}

.error-toast__content {
  flex: 1;
  min-width: 0;
}

.error-toast__message {
  font-size: 13px;
  line-height: 1.45;
  color: var(--nw-text-primary);
  word-break: break-word;
}

.error-toast__detail-btn {
  margin-top: 4px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.error-toast__detail-btn:hover {
  color: var(--nw-color-primary);
}

.error-toast__detail {
  margin: 6px 0 0;
  padding: 6px;
  max-height: 120px;
  overflow: auto;
  background: #f6f7f9;
  border-radius: 4px;
  font-size: 11px;
  white-space: pre-wrap;
  word-break: break-all;
}

.error-toast__close {
  flex: none;
  width: 20px;
  height: 20px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--nw-text-secondary);
  font-size: 16px;
  line-height: 18px;
  cursor: pointer;
}

.error-toast__close:hover {
  background: #f1f5f9;
  color: var(--nw-text-primary);
}

.error-notice__bar {
  pointer-events: auto;
  align-self: flex-end;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 2px 6px;
  border-radius: 6px;
  background: rgb(255 255 255 / 92%);
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.error-notice__clear {
  border: none;
  background: transparent;
  color: var(--nw-color-primary);
  cursor: pointer;
  font-size: 11px;
  padding: 0;
}
</style>
