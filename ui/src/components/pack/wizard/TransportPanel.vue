<script setup lang="ts">
/** 分帧与命令码位置：按参数键逐项表单化。 */
import { computed } from "vue";
import { ElCheckbox, ElInput } from "element-plus";
import type { Endian } from "../../../types";
import { isPlainObject, type WizardState } from "../../../wizard/model";
import {
  ENDIAN_OPTIONS,
  ENDIAN_OPTIONS_WITH_NONE,
  FRAMING_KIND_OPTIONS,
} from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
  section: "framing" | "command";
}>();

const framing = computed(() => props.state.preserved.framing);
const extractor = computed(() => props.state.preserved.command);

function framingParams(): Record<string, unknown> {
  const value = framing.value?.params;
  return isPlainObject(value) ? value : {};
}

function textOf(value: unknown): string {
  if (value === null || value === undefined) {
    return "";
  }
  return String(value);
}

function setFramingParam(key: string, value: unknown): void {
  if (!framing.value) {
    return;
  }
  const target = framingParams();
  if (value === null || value === undefined || value === "") {
    delete target[key];
  } else {
    target[key] = value;
  }
  framing.value.params = target;
}

function setFramingNumber(key: string, value: string): void {
  const trimmed = value.trim();
  if (!trimmed) {
    setFramingParam(key, null);
    return;
  }
  const parsed = Number(trimmed);
  setFramingParam(key, Number.isFinite(parsed) ? parsed : trimmed);
}

function setFramingBoolean(key: string, value: boolean | string | number): void {
  setFramingParam(key, Boolean(value));
}

function setFramingKind(value: string): void {
  if (!value) {
    props.state.preserved.framing = null;
    return;
  }
  if (value === "RAW") {
    props.state.preserved.framing = { kind: "RAW", params: {} };
    return;
  }
  if (value === "LINE") {
    props.state.preserved.framing = {
      kind: "LINE",
      params: { delimiterHex: "", keepDelimiter: false, maxFrameBytes: 1048576 },
    };
    return;
  }
  props.state.preserved.framing = {
    kind: "LENGTH_PREFIX",
    params: {
      lengthOffset: 0,
      lengthBytes: 2,
      lengthEndian: "BE",
      lengthIncludesHeader: true,
      lengthIncludesLengthField: true,
      lengthAdjust: 0,
      maxFrameBytes: 1048576,
    },
  };
}

function toggleExtractor(enabled: boolean | string | number): void {
  props.state.preserved.command = Boolean(enabled)
    ? { offset: 0, length: 1, endian: "BE", kind: "U8" }
    : null;
}

function setExtractorOffset(value: string): void {
  if (!extractor.value) {
    return;
  }
  const parsed = Number(value.trim());
  extractor.value.offset = Number.isFinite(parsed) && parsed >= 0 ? parsed : 0;
}

function setExtractorLength(value: string): void {
  if (!extractor.value) {
    return;
  }
  const parsed = Number(value);
  extractor.value.length = [1, 2, 4, 8].includes(parsed) ? parsed : 1;
  extractor.value.kind =
    parsed === 1
      ? "U8"
      : parsed === 2
        ? "U16"
        : parsed === 4
          ? "U32"
          : parsed === 8
            ? "U64"
            : "U8";
}

function setExtractorEndian(value: string): void {
  if (!extractor.value) {
    return;
  }
  extractor.value.endian = (value || "NONE") as Endian;
}
</script>

<template>
  <div v-if="section === 'framing'" class="transport">
    <label class="transport__item">
      <span>分帧类型</span>
      <select
        class="transport__select"
        aria-label="分帧类型"
        :value="framing?.kind ?? ''"
        @change="(event: Event) => setFramingKind((event.target as HTMLSelectElement).value)"
      >
        <option
          v-for="option in FRAMING_KIND_OPTIONS"
          :key="option.value"
          :value="option.value"
        >
          {{ option.label }}
        </option>
      </select>
      <span class="transport__hint">按设备实际收发方式切帧；选错会导致一帧被拆成多段或粘在一起。</span>
    </label>

    <template v-if="framing?.kind?.toUpperCase() === 'LENGTH_PREFIX'">
      <div class="transport__grid">
        <label class="transport__item">
          <span>长度字段偏移</span>
          <ElInput
            :model-value="textOf(framingParams().lengthOffset)"
            size="small"
            aria-label="长度字段偏移"
            @update:model-value="(value: string) => setFramingNumber('lengthOffset', value)"
          />
        </label>
        <label class="transport__item">
          <span>长度字段字节数</span>
          <select
            class="transport__select"
            aria-label="长度字段字节数"
            :value="textOf(framingParams().lengthBytes)"
            @change="(event: Event) => setFramingNumber('lengthBytes', (event.target as HTMLSelectElement).value)"
          >
            <option v-for="size in [1, 2, 3, 4, 5, 6, 7, 8]" :key="size" :value="String(size)">
              {{ size }}
            </option>
          </select>
        </label>
        <label class="transport__item">
          <span>长度字段字节序</span>
          <select
            class="transport__select"
            aria-label="长度字段字节序"
            :value="textOf(framingParams().lengthEndian) || 'BE'"
            @change="(event: Event) => setFramingParam('lengthEndian', (event.target as HTMLSelectElement).value)"
          >
            <option
              v-for="option in ENDIAN_OPTIONS"
              :key="option.value"
              :value="option.value"
            >
              {{ option.label }}
            </option>
          </select>
        </label>
        <label class="transport__item">
          <span>帧头 HEX（可选）</span>
          <ElInput
            :model-value="textOf(framingParams().headerHex)"
            size="small"
            aria-label="帧头 HEX"
            @update:model-value="(value: string) => setFramingParam('headerHex', value.trim())"
          />
        </label>
        <label class="transport__item">
          <span>长度补偿（可为负）</span>
          <ElInput
            :model-value="textOf(framingParams().lengthAdjust)"
            size="small"
            aria-label="长度补偿"
            @update:model-value="(value: string) => setFramingNumber('lengthAdjust', value)"
          />
        </label>
        <label class="transport__item">
          <span>单帧上限</span>
          <ElInput
            :model-value="textOf(framingParams().maxFrameBytes)"
            size="small"
            aria-label="单帧上限"
            @update:model-value="(value: string) => setFramingNumber('maxFrameBytes', value)"
          />
        </label>
      </div>
      <div class="transport__checks">
        <ElCheckbox
          :model-value="framingParams().lengthIncludesHeader === true"
          aria-label="长度包含帧头"
          @update:model-value="(value: boolean | string | number) => setFramingBoolean('lengthIncludesHeader', value)"
        >
          长度值包含帧头
        </ElCheckbox>
        <ElCheckbox
          :model-value="framingParams().lengthIncludesLengthField === true"
          aria-label="长度包含长度字段"
          @update:model-value="(value: boolean | string | number) => setFramingBoolean('lengthIncludesLengthField', value)"
        >
          长度值包含长度字段自身
        </ElCheckbox>
      </div>
    </template>

    <template v-else-if="framing?.kind?.toUpperCase() === 'LINE'">
      <div class="transport__grid">
        <label class="transport__item">
          <span>分隔符 HEX</span>
          <ElInput
            :model-value="textOf(framingParams().delimiterHex)"
            size="small"
            placeholder="十六进制字节，留空无法切帧"
            aria-label="行分隔符 HEX"
            @update:model-value="(value: string) => setFramingParam('delimiterHex', value.trim())"
          />
        </label>
        <label class="transport__item">
          <span>单帧上限</span>
          <ElInput
            :model-value="textOf(framingParams().maxFrameBytes)"
            size="small"
            aria-label="行单帧上限"
            @update:model-value="(value: string) => setFramingNumber('maxFrameBytes', value)"
          />
        </label>
      </div>
      <ElCheckbox
        :model-value="framingParams().keepDelimiter === true"
        aria-label="保留分隔符"
        @update:model-value="(value: boolean | string | number) => setFramingBoolean('keepDelimiter', value)"
      >
        帧内容保留分隔符
      </ElCheckbox>
    </template>
    <div v-else-if="framing" class="transport__hint">
      RAW 分帧不需要参数，每次读取块直接作为一帧。
    </div>
  </div>

  <div v-else class="transport">
    <ElCheckbox
      :model-value="!!extractor"
      aria-label="启用命令码位置"
      @update:model-value="toggleExtractor"
    >
      启用命令码提取器
    </ElCheckbox>
    <span class="transport__hint">
      告诉解析器从帧的第几个字节读出命令码；偏移或字节数填错会导致所有帧都匹配不到字段表。
    </span>
    <template v-if="extractor">
      <div class="transport__grid">
        <label class="transport__item">
          <span>偏移</span>
          <ElInput
            :model-value="String(extractor.offset)"
            size="small"
            aria-label="命令码偏移"
            @update:model-value="setExtractorOffset"
          />
        </label>
        <label class="transport__item">
          <span>字节数</span>
          <select
            class="transport__select"
            aria-label="命令码字节数"
            :value="String(extractor.length)"
            @change="(event: Event) => setExtractorLength((event.target as HTMLSelectElement).value)"
          >
            <option value="1">1</option>
            <option value="2">2</option>
            <option value="4">4</option>
            <option value="8">8</option>
          </select>
        </label>
        <label class="transport__item">
          <span>字节序</span>
          <select
            class="transport__select"
            aria-label="命令码字节序"
            :value="extractor.endian"
            @change="(event: Event) => setExtractorEndian((event.target as HTMLSelectElement).value)"
          >
            <option
              v-for="option in ENDIAN_OPTIONS_WITH_NONE"
              :key="option.value"
              :value="option.value"
            >
              {{ option.label }}
            </option>
          </select>
        </label>
      </div>
      <div class="transport__hint">
        整数类型由字节数推导：1 → U8，2 → U16，4 → U32，8 → U64。
      </div>
    </template>
  </div>
</template>

<style scoped>
.transport {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.transport__grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 6px;
}

.transport__item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.transport__select {
  width: 100%;
  height: 24px;
  padding: 0 4px;
  border: 1px solid var(--el-border-color);
  border-radius: 4px;
  background: var(--nw-bg-surface);
  color: var(--nw-text-primary);
  font: inherit;
  font-size: 12px;
}

.transport__checks {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
}

.transport__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
  line-height: 1.5;
}
</style>
