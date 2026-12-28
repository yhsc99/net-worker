<script setup lang="ts">
/** HEX 视图：按行展示字节，支持按字段偏移高亮。 */
import { computed } from "vue";
import { bytesToAscii, hexToBytes } from "../utils/hex";

const props = withDefaults(
  defineProps<{
    dataHex: string;
    highlightOffset?: number | null;
    highlightLength?: number | null;
    bytesPerRow?: number;
    maxBytes?: number;
  }>(),
  {
    highlightOffset: null,
    highlightLength: null,
    bytesPerRow: 16,
    maxBytes: 4096,
  },
);

interface HexRow {
  offset: number;
  offsetHex: string;
  ascii: string;
  cells: Array<{ index: number; hex: string; highlighted: boolean }>;
}

const decoded = computed<number[]>(() => {
  try {
    return hexToBytes(props.dataHex);
  } catch {
    return [];
  }
});

const truncated = computed(() => decoded.value.length > props.maxBytes);
const shown = computed(() => decoded.value.slice(0, props.maxBytes));

const rows = computed<HexRow[]>(() => {
  const bytes = shown.value;
  const size = Math.max(1, props.bytesPerRow);
  const result: HexRow[] = [];
  for (let start = 0; start < bytes.length; start += size) {
    const slice = bytes.slice(start, start + size);
    const offset = props.highlightOffset;
    const length = props.highlightLength ?? 0;
    result.push({
      offset: start,
      offsetHex: start.toString(16).padStart(4, "0").toUpperCase(),
      ascii: bytesToAscii(slice),
      cells: slice.map((byte, index) => {
        const absolute = start + index;
        const highlighted =
          offset !== null && length > 0 && absolute >= offset && absolute < offset + length;
        return {
          index: absolute,
          hex: byte.toString(16).padStart(2, "0"),
          highlighted,
        };
      }),
    });
  }
  return result;
});
</script>

<template>
  <div class="hex-view">
    <div v-if="!dataHex" class="hex-view__empty">无报文数据</div>
    <div v-else-if="decoded.length === 0" class="hex-view__empty hex-view__empty--error">
      报文 HEX 非法，无法展示
    </div>
    <template v-else>
      <div class="hex-view__body">
        <div v-for="row in rows" :key="row.offset" class="hex-row">
          <span class="hex-row__offset">{{ row.offsetHex }}</span>
          <span class="hex-row__bytes">
            <span
              v-for="cell in row.cells"
              :key="cell.index"
              class="hex-byte"
              :class="{ 'hex-byte--active': cell.highlighted }"
              :title="`偏移 ${cell.index} (0x${cell.index.toString(16)})`"
            >
              {{ cell.hex }}
            </span>
          </span>
          <span class="hex-row__ascii">{{ row.ascii }}</span>
        </div>
      </div>
      <div v-if="truncated" class="hex-view__tip">
        仅显示前 {{ maxBytes }} 字节（共 {{ decoded.length }} 字节）
      </div>
      <div v-if="highlightOffset !== null && (highlightLength ?? 0) > 0" class="hex-view__tip">
        高亮字段：偏移 {{ highlightOffset }}，长度 {{ highlightLength }} 字节
      </div>
    </template>
  </div>
</template>

<style scoped>
.hex-view {
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  background: #fbfcfd;
  padding: 8px;
  font-family: "Cascadia Mono", Consolas, "Courier New", monospace;
  font-size: 12px;
  overflow: auto;
  max-height: 320px;
}

.hex-view__empty {
  padding: 12px;
  color: var(--nw-text-disabled);
  text-align: center;
}

.hex-view__empty--error {
  color: var(--nw-color-danger);
}

.hex-view__body {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: max-content;
}

.hex-row {
  display: flex;
  align-items: baseline;
  gap: 12px;
  white-space: nowrap;
}

.hex-row__offset {
  color: var(--nw-text-disabled);
  width: 44px;
  flex: none;
}

.hex-row__bytes {
  display: inline-flex;
  gap: 4px;
}

.hex-byte {
  padding: 0 1px;
  border-radius: 2px;
  color: var(--nw-text-primary);
}

.hex-byte--active {
  background: #fde68a;
  color: #7c2d12;
  outline: 1px solid #f59e0b;
}

.hex-row__ascii {
  color: var(--nw-text-secondary);
  border-left: 1px solid var(--nw-border);
  padding-left: 10px;
}

.hex-view__tip {
  margin-top: 6px;
  color: var(--nw-text-secondary);
  font-family: var(--el-font-family);
  font-size: 12px;
}
</style>
