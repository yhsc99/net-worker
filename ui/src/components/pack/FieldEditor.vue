<script setup lang="ts">
/** 字段编辑器：编辑 FieldSpec，支持位域与 REPEAT 子字段递归。 */
import { ref, watch } from "vue";
import {
  ElButton,
  ElCheckbox,
  ElInput,
  ElInputNumber,
  ElOption,
  ElSelect,
} from "element-plus";
import type { BitfieldSpec, FieldKind, FieldSpec } from "../../types";
import {
  ADVANCED_FIELD_KINDS,
  SCALE_DISPLAY_HINT,
  fieldKindLabel,
} from "../../wizard/options";

defineOptions({ name: "FieldEditor" });

const props = defineProps<{
  field: FieldSpec;
  depth: number;
}>();

const emit = defineEmits<{
  (event: "remove"): void;
}>();

const enumText = ref(mapToText(props.field.enumMap));

watch(
  () => props.field,
  (field) => {
    enumText.value = mapToText(field.enumMap);
  },
);

function mapToText(map: Record<string, string> | null): string {
  return Object.entries(map ?? {})
    .map(([key, value]) => `${key}=${value}`)
    .join("\n");
}

function textToMap(text: string): Record<string, string> | null {
  const map: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const index = line.indexOf("=");
    if (index <= 0) {
      continue;
    }
    const key = line.slice(0, index).trim();
    const value = line.slice(index + 1).trim();
    if (key) {
      map[key] = value;
    }
  }
  return Object.keys(map).length > 0 ? map : null;
}

function commitEnum(text: string): void {
  enumText.value = text;
  props.field.enumMap = textToMap(text);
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

function emptyBitfield(): BitfieldSpec {
  return {
    name: "",
    nameZh: "",
    bitOffset: 0,
    bitLength: 1,
    enumMap: null,
  };
}

function onKindChange(kind: FieldKind): void {
  props.field.kind = kind;
  if (kind === "BITFIELD" && !props.field.bitfields) {
    props.field.bitfields = [];
  }
  if (kind === "REPEAT" && !props.field.fields) {
    props.field.fields = [];
  }
}

function addBitfield(): void {
  props.field.bitfields = [...(props.field.bitfields ?? []), emptyBitfield()];
}

function removeBitfield(index: number): void {
  props.field.bitfields = (props.field.bitfields ?? []).filter(
    (_, item) => item !== index,
  );
}

function addChild(): void {
  props.field.fields = [...(props.field.fields ?? []), emptyField()];
}

function removeChild(index: number): void {
  props.field.fields = (props.field.fields ?? []).filter(
    (_, item) => item !== index,
  );
}

function setNullableString(
  key: "lengthFrom" | "unit" | "description" | "countFrom",
  value: string,
): void {
  props.field[key] = value.trim() ? value : null;
}

function setBitfieldString(
  field: BitfieldSpec,
  key: "name" | "nameZh",
  value: string,
): void {
  field[key] = value;
}
</script>

<template>
  <div class="field-editor" :class="{ 'field-editor--nested': depth > 0 }">
    <div class="field-editor__head">
      <span class="field-editor__title">
        {{ depth > 0 ? "子字段" : "字段" }}：{{ field.nameZh || field.name || "未命名" }}
      </span>
      <ElButton size="small" text type="danger" @click="emit('remove')">删除</ElButton>
    </div>

    <div class="field-grid">
      <label class="field-item">
        <span>英文名</span>
        <ElInput
          :model-value="field.name"
          size="small"
          placeholder="用于变量引用"
          @update:model-value="(value: string) => (field.name = value)"
        />
      </label>
      <label class="field-item">
        <span>中文名</span>
        <ElInput
          :model-value="field.nameZh"
          size="small"
          @update:model-value="(value: string) => (field.nameZh = value)"
        />
      </label>
      <label class="field-item">
        <span>类型</span>
        <ElSelect
          :model-value="field.kind"
          size="small"
          @update:model-value="(value: FieldKind) => onKindChange(value)"
        >
          <ElOption
            v-for="kind in ADVANCED_FIELD_KINDS"
            :key="kind"
            :label="fieldKindLabel(kind)"
            :value="kind"
          />
        </ElSelect>
      </label>
      <label class="field-item">
        <span>绝对偏移</span>
        <ElInputNumber
          :model-value="field.offset ?? undefined"
          :min="0"
          size="small"
          controls-position="right"
          placeholder="自动"
          @update:model-value="(value: number | undefined) => (field.offset = value ?? null)"
        />
      </label>
      <label class="field-item">
        <span>长度</span>
        <ElInputNumber
          :model-value="field.length ?? undefined"
          :min="0"
          size="small"
          controls-position="right"
          placeholder="按类型"
          @update:model-value="(value: number | undefined) => (field.length = value ?? null)"
        />
      </label>
      <label class="field-item">
        <span>长度取自已解析字段</span>
        <ElInput
          :model-value="field.lengthFrom ?? ''"
          size="small"
          placeholder="例如 bodyLength"
          @update:model-value="(value: string) => setNullableString('lengthFrom', value)"
        />
      </label>
      <label class="field-item">
        <span>重复次数取自</span>
        <ElInput
          :model-value="field.countFrom ?? ''"
          size="small"
          placeholder="REPEAT 专用"
          @update:model-value="(value: string) => setNullableString('countFrom', value)"
        />
      </label>
      <label class="field-item">
        <span>缩放</span>
        <ElInputNumber
          :model-value="field.scale ?? undefined"
          :precision="6"
          size="small"
          controls-position="right"
          @update:model-value="(value: number | undefined) => (field.scale = value ?? null)"
        />
        <span class="field-item__hint">{{ SCALE_DISPLAY_HINT }}</span>
      </label>
      <label class="field-item">
        <span>单位</span>
        <ElInput
          :model-value="field.unit ?? ''"
          size="small"
          @update:model-value="(value: string) => setNullableString('unit', value)"
        />
      </label>
      <label class="field-item field-item--wide">
        <span>说明</span>
        <ElInput
          :model-value="field.description ?? ''"
          size="small"
          @update:model-value="(value: string) => setNullableString('description', value)"
        />
      </label>
      <label class="field-item field-item--wide">
        <span>枚举映射（每行 key=含义）</span>
        <ElInput
          v-model="enumText"
          type="textarea"
          :rows="2"
          size="small"
          placeholder="0=离线&#10;1=在线"
          @change="commitEnum"
        />
      </label>
      <label class="field-item field-item--check">
        <ElCheckbox
          :model-value="field.rest ?? false"
          @update:model-value="(value: boolean | string | number) => (field.rest = value ? true : null)"
        >
          取剩余全部字节
        </ElCheckbox>
      </label>
    </div>

    <div v-if="field.kind === 'BITFIELD'" class="sub-editor">
      <div class="sub-editor__head">
        <span>位域</span>
        <ElButton size="small" @click="addBitfield">添加位域</ElButton>
      </div>
      <div
        v-for="(bitfield, index) in field.bitfields ?? []"
        :key="index"
        class="bitfield-row"
      >
        <ElInput
          :model-value="bitfield.name"
          size="small"
          placeholder="英文名"
          @update:model-value="(value: string) => setBitfieldString(bitfield, 'name', value)"
        />
        <ElInput
          :model-value="bitfield.nameZh"
          size="small"
          placeholder="中文名"
          @update:model-value="(value: string) => setBitfieldString(bitfield, 'nameZh', value)"
        />
        <ElInputNumber
          :model-value="bitfield.bitOffset"
          :min="0"
          :max="63"
          size="small"
          controls-position="right"
          @update:model-value="(value: number | undefined) => (bitfield.bitOffset = value ?? 0)"
        />
        <ElInputNumber
          :model-value="bitfield.bitLength"
          :min="1"
          :max="64"
          size="small"
          controls-position="right"
          @update:model-value="(value: number | undefined) => (bitfield.bitLength = value ?? 1)"
        />
        <ElInput
          :model-value="mapToText(bitfield.enumMap)"
          size="small"
          placeholder="枚举 0=离线;1=在线"
          @change="(value: string) => (bitfield.enumMap = textToMap(value.replace(/;/g, '\n')))"
        />
        <ElButton size="small" text type="danger" @click="removeBitfield(index)">
          删除
        </ElButton>
      </div>
    </div>

    <div v-if="field.kind === 'REPEAT'" class="sub-editor">
      <div class="sub-editor__head">
        <span>重复子字段</span>
        <ElButton size="small" @click="addChild">添加子字段</ElButton>
      </div>
      <FieldEditor
        v-for="(child, index) in field.fields ?? []"
        :key="index"
        :field="child"
        :depth="depth + 1"
        @remove="removeChild(index)"
      />
    </div>
  </div>
</template>

<style scoped>
.field-editor {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 8px;
  background: var(--nw-bg-surface);
}

.field-editor--nested {
  background: #fbfcfd;
  margin-left: 12px;
}

.field-editor__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
}

.field-editor__title {
  font-size: 12px;
  font-weight: 600;
}

.field-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
  gap: 6px 10px;
}

.field-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.field-item--wide {
  grid-column: 1 / -1;
}

.field-item--check {
  justify-content: flex-end;
}

.field-item__hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
  overflow-wrap: anywhere;
}

.sub-editor {
  margin-top: 8px;
  border-top: 1px dashed var(--nw-border);
  padding-top: 8px;
}

.sub-editor__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
  font-size: 12px;
  font-weight: 600;
}

.bitfield-row {
  display: grid;
  grid-template-columns:
    minmax(0, 1fr)
    minmax(0, 1fr)
    96px
    96px
    minmax(0, 1.4fr)
    auto;
  gap: 6px;
  margin-bottom: 6px;
}

.bitfield-row :deep(.el-input-number),
.bitfield-row :deep(.el-input),
.bitfield-row :deep(.el-select) {
  width: 100%;
  min-width: 0;
}

.bitfield-row :deep(.el-input__wrapper) {
  min-width: 0;
}
</style>
