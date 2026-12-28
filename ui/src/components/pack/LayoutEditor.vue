<script setup lang="ts">
/** 布局编辑器：布局匹配条件、字段列表与布局级校验覆盖。 */
import { computed, ref, watch } from "vue";
import {
  ElButton,
  ElCheckbox,
  ElInput,
  ElInputNumber,
  ElOption,
  ElSelect,
} from "element-plus";
import FieldEditor from "./FieldEditor.vue";
import type { Direction, Endian, FieldSpec, Layout, LayoutMatcher } from "../../types";
import { DIRECTION_OPTIONS, ENDIAN_OPTIONS } from "../../wizard/options";

const props = defineProps<{
  layouts: Layout[];
  packId: string;
}>();

const selectedIndex = ref(0);
const overrideText = ref("");
const overrideError = ref("");

const selected = computed<Layout | null>(
  () => props.layouts[selectedIndex.value] ?? null,
);

watch(
  () => props.layouts.length,
  (length) => {
    if (length === 0) {
      selectedIndex.value = 0;
    } else if (selectedIndex.value >= length) {
      selectedIndex.value = length - 1;
    }
  },
  { immediate: true },
);

watch(
  () => selected.value,
  (layout) => {
    overrideError.value = "";
    overrideText.value = layout?.checksums
      ? JSON.stringify(layout.checksums, null, 2)
      : "";
  },
  { immediate: true },
);

function emptyMatcher(): LayoutMatcher {
  return {
    direction: null,
    commandCode: null,
    prefixHex: null,
    offsetInt: null,
  };
}

function emptyField(): FieldSpec {
  return {
    name: "",
    nameZh: "",
    kind: "U8",
    offset: null,
    length: null,
    lengthFrom: null,
    rest: null,
    enumMap: null,
    scale: null,
    unit: null,
    description: null,
    bitfields: null,
    countFrom: null,
    fields: null,
  };
}

function addLayout(): void {
  const index = props.layouts.length + 1;
  props.layouts.push({
    id: `${props.packId || "pack"}.layout_${index}`,
    name: "新布局",
    matcher: emptyMatcher(),
    fields: [],
    checksums: null,
  });
  selectedIndex.value = props.layouts.length - 1;
}

function removeLayout(): void {
  if (!selected.value) {
    return;
  }
  props.layouts.splice(selectedIndex.value, 1);
  if (selectedIndex.value >= props.layouts.length) {
    selectedIndex.value = Math.max(0, props.layouts.length - 1);
  }
}

function addField(): void {
  if (!selected.value) {
    return;
  }
  selected.value.fields.push(emptyField());
}

function removeField(index: number): void {
  if (!selected.value) {
    return;
  }
  selected.value.fields.splice(index, 1);
}

function setDirection(value: string): void {
  if (!selected.value) {
    return;
  }
  selected.value.matcher.direction =
    value === "" ? null : (value as Direction);
}

function setNullable(
  key: "commandCode" | "prefixHex",
  value: string,
): void {
  if (!selected.value) {
    return;
  }
  selected.value.matcher[key] = value.trim() ? value : null;
}

function toggleOffsetInt(enabled: boolean | string | number): void {
  if (!selected.value) {
    return;
  }
  if (enabled) {
    selected.value.matcher.offsetInt = {
      offset: 0,
      bytes: 1,
      endian: "BE",
      equals: 0,
    };
  } else {
    selected.value.matcher.offsetInt = null;
  }
}

function setOffsetIntEndian(value: Endian): void {
  if (selected.value?.matcher.offsetInt) {
    selected.value.matcher.offsetInt.endian = value;
  }
}

function commitOverride(text: string): void {
  overrideText.value = text;
  overrideError.value = "";
  if (!selected.value) {
    return;
  }
  const trimmed = text.trim();
  if (!trimmed) {
    selected.value.checksums = null;
    return;
  }
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    if (!Array.isArray(parsed)) {
      throw new Error("必须是数组");
    }
    selected.value.checksums = parsed as Layout["checksums"];
  } catch (error) {
    overrideError.value = `校验覆盖 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}
</script>

<template>
  <div class="layout-editor">
    <div class="layout-editor__toolbar">
      <ElSelect v-model="selectedIndex" size="small" class="layout-select">
        <ElOption
          v-for="(layout, index) in layouts"
          :key="layout.id || index"
          :label="`${layout.name || layout.id || '未命名布局'}`"
          :value="index"
        />
      </ElSelect>
      <ElButton size="small" @click="addLayout">添加布局</ElButton>
      <ElButton size="small" type="danger" text :disabled="!selected" @click="removeLayout">
        删除布局
      </ElButton>
    </div>

    <div v-if="!selected" class="layout-editor__empty">暂无布局，点击「添加布局」。</div>
    <template v-else>
      <div class="layout-grid">
        <label class="layout-item">
          <span>布局 ID</span>
          <ElInput
            :model-value="selected.id"
            size="small"
            @update:model-value="(value: string) => (selected!.id = value)"
          />
        </label>
        <label class="layout-item">
          <span>布局名称</span>
          <ElInput
            :model-value="selected.name"
            size="small"
            @update:model-value="(value: string) => (selected!.name = value)"
          />
        </label>
        <label class="layout-item">
          <span>匹配方向</span>
          <ElSelect
            :model-value="selected.matcher.direction ?? ''"
            size="small"
            @update:model-value="(value: string) => setDirection(value)"
          >
            <ElOption
              v-for="option in DIRECTION_OPTIONS"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
        </label>
        <label class="layout-item">
          <span>命令码</span>
          <ElInput
            :model-value="selected.matcher.commandCode ?? ''"
            size="small"
            placeholder="十进制文本"
            @update:model-value="(value: string) => setNullable('commandCode', value)"
          />
        </label>
        <label class="layout-item">
          <span>帧首 HEX 前缀</span>
          <ElInput
            :model-value="selected.matcher.prefixHex ?? ''"
            size="small"
            placeholder="输入十六进制前缀"
            @update:model-value="(value: string) => setNullable('prefixHex', value)"
          />
        </label>
        <label class="layout-item layout-item--check">
          <ElCheckbox
            :model-value="!!selected.matcher.offsetInt"
            @update:model-value="toggleOffsetInt"
          >
            偏移整数匹配
          </ElCheckbox>
        </label>
      </div>

      <div v-if="selected.matcher.offsetInt" class="offset-grid">
        <label class="layout-item">
          <span>偏移</span>
          <ElInputNumber
            :model-value="selected.matcher.offsetInt.offset"
            :min="0"
            size="small"
            controls-position="right"
            @update:model-value="(value: number | undefined) => (selected!.matcher.offsetInt!.offset = value ?? 0)"
          />
        </label>
        <label class="layout-item">
          <span>字节数</span>
          <ElInputNumber
            :model-value="selected.matcher.offsetInt.bytes"
            :min="1"
            :max="8"
            size="small"
            controls-position="right"
            @update:model-value="(value: number | undefined) => (selected!.matcher.offsetInt!.bytes = value ?? 1)"
          />
        </label>
        <label class="layout-item">
          <span>字节序</span>
          <ElSelect
            :model-value="selected.matcher.offsetInt.endian"
            size="small"
            @update:model-value="(value: Endian) => setOffsetIntEndian(value)"
          >
            <ElOption
              v-for="option in ENDIAN_OPTIONS"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
        </label>
        <label class="layout-item">
          <span>期望值</span>
          <ElInput
            :model-value="String(selected.matcher.offsetInt.equals)"
            size="small"
            @update:model-value="(value: string) => (selected!.matcher.offsetInt!.equals = Number(value) || 0)"
          />
        </label>
      </div>

      <div class="layout-editor__section">
        <div class="layout-editor__section-head">
          <span>字段（{{ selected.fields.length }}）</span>
          <ElButton size="small" @click="addField">添加字段</ElButton>
        </div>
        <div v-if="selected.fields.length === 0" class="layout-editor__empty">
          暂无字段。
        </div>
        <FieldEditor
          v-for="(field, index) in selected.fields"
          :key="`${selected.id}-${index}`"
          :field="field"
          :depth="0"
          @remove="removeField(index)"
        />
      </div>

      <div class="layout-editor__section">
        <div class="layout-editor__section-head">
          <span>布局级校验覆盖（JSON 数组，留空表示使用包级）</span>
        </div>
        <ElInput
          v-model="overrideText"
          type="textarea"
          :rows="3"
          size="small"
          placeholder='[{"name":"tailSum","algorithm":"SUM8",...}]'
          @change="commitOverride"
        />
        <div v-if="overrideError" class="layout-editor__error">{{ overrideError }}</div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.layout-editor {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.layout-editor__toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.layout-select {
  width: 260px;
}

.layout-editor__empty {
  padding: 12px;
  text-align: center;
  color: var(--nw-text-disabled);
  font-size: 12px;
}

.layout-grid,
.offset-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
  gap: 6px 10px;
}

.layout-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.layout-item--check {
  justify-content: flex-end;
}

.layout-editor__section {
  border-top: 1px dashed var(--nw-border);
  padding-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.layout-editor__section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  font-weight: 600;
}

.layout-editor__error {
  color: var(--nw-color-danger);
  font-size: 12px;
}
</style>
