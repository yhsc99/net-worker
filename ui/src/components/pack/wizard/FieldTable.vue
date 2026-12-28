<script setup lang="ts">
/** 字段表：行序即字节顺序，偏移为只读预览；只读字段不提供编辑控件。 */
import { computed, ref } from "vue";
import {
  ElButton,
  ElCheckbox,
  ElInput,
  ElInputNumber,
  ElOption,
  ElSelect,
  ElTag,
} from "element-plus";
import type { FieldKind } from "../../../types";
import { previewFields } from "../../../wizard/derive";
import {
  addField,
  integerWidth,
  isIntegerKind,
  kindDefaultLength,
  moveField,
  removeField,
  type WizardField,
  type WizardLayout,
} from "../../../wizard/model";
import {
  FIELD_KIND_GROUPS,
  FIELD_LENGTH_MODE_OPTIONS,
  SCALE_DISPLAY_HINT,
  fieldKindLabel,
} from "../../../wizard/options";

const props = defineProps<{
  layout: WizardLayout | null;
}>();

type LengthMode = "fixed" | "from" | "rest";

const previews = computed(() =>
  props.layout ? previewFields(props.layout.fields) : [],
);

const expandedRows = ref<Record<string, boolean>>({});

function isExpanded(field: WizardField): boolean {
  return expandedRows.value[field.uid] === true;
}

function toggleMore(field: WizardField): void {
  expandedRows.value = {
    ...expandedRows.value,
    [field.uid]: !isExpanded(field),
  };
}

/** 更多区里是否已经有内容，用于在开关上提示「已填」。 */
function hasExtraValue(field: WizardField): boolean {
  return (
    field.required ||
    field.scale !== null ||
    field.scaleOffset !== null ||
    Boolean(field.unit?.trim()) ||
    Boolean(field.description?.trim()) ||
    Object.keys(field.enumMap ?? {}).length > 0
  );
}

const preservedParts = computed(() => {
  const layout = props.layout;
  if (!layout) {
    return [];
  }
  const parts: string[] = [];
  if (layout.matcher.prefixHex) {
    parts.push(`帧首前缀 ${layout.matcher.prefixHex}`);
  }
  if (layout.matcher.offsetInt) {
    parts.push("偏移整数匹配");
  }
  if (layout.checksums && layout.checksums.length > 0) {
    parts.push("布局级校验覆盖");
  }
  return parts;
});

function lengthMode(field: WizardField): LengthMode {
  if (field.rest) {
    return "rest";
  }
  if (field.lengthFrom) {
    return "from";
  }
  return "fixed";
}

function markDirty(): void {
  if (props.layout) {
    props.layout.dirty = true;
  }
}

function setLengthMode(field: WizardField, mode: string): void {
  if (mode === "rest") {
    field.rest = true;
    field.length = null;
    field.lengthFrom = null;
  } else if (mode === "from") {
    field.rest = null;
    field.length = null;
    field.lengthFrom = field.lengthFrom ?? previousFieldNames(field)[0] ?? "";
    enableAutoLength(field.lengthFrom);
  } else {
    field.rest = null;
    field.lengthFrom = null;
    field.length =
      field.length ?? kindDefaultLength(field.kind) ?? 1;
  }
  markDirty();
}

function setLengthFrom(field: WizardField, name: string): void {
  field.lengthFrom = name || null;
  enableAutoLength(field.lengthFrom);
  markDirty();
}

/** 长度被引用的字段默认开启自动计算，避免要求用户在模板里手填长度。 */
function enableAutoLength(name: string | null): void {
  if (!name || !props.layout) {
    return;
  }
  const target = props.layout.fields.find((item) => item.name === name);
  if (target && !target.readonly && isIntegerKind(target.kind) && !target.autoLength) {
    target.autoLength = { includeSelf: false, adjust: 0 };
  }
}

/** 本字段是否被同行序靠后的字段用作 lengthFrom 来源。 */
function isLengthSource(field: WizardField): boolean {
  return (
    isIntegerKind(field.kind) &&
    (props.layout?.fields.some((item) => item.lengthFrom === field.name) ??
      false)
  );
}

function toggleAutoLength(field: WizardField, enabled: boolean): void {
  field.autoLength = enabled ? { includeSelf: false, adjust: 0 } : null;
  markDirty();
}

function setAutoIncludeSelf(field: WizardField, value: boolean): void {
  if (field.autoLength) {
    field.autoLength = { ...field.autoLength, includeSelf: value };
    markDirty();
  }
}

function setAutoAdjust(field: WizardField, value: number | undefined): void {
  if (field.autoLength) {
    field.autoLength = { ...field.autoLength, adjust: value ?? 0 };
    markDirty();
  }
}

function onKindChange(field: WizardField, kind: FieldKind): void {
  field.kind = kind;
  const width = integerWidth(kind);
  if (width !== null) {
    field.length = width;
    field.lengthFrom = null;
    field.rest = null;
  } else if (field.length === null || field.length <= 0) {
    field.length = kindDefaultLength(kind) ?? 1;
  }
  markDirty();
}

function onKindChangeEvent(field: WizardField, event: Event): void {
  const target = event.target as HTMLSelectElement | null;
  if (target?.value) {
    onKindChange(field, target.value as FieldKind);
  }
}

function previousFieldNames(field: WizardField): string[] {
  const layout = props.layout;
  if (!layout) {
    return [];
  }
  const index = layout.fields.findIndex((item) => item.uid === field.uid);
  return layout.fields
    .slice(0, Math.max(0, index))
    .filter((item) => item.name && isIntegerKind(item.kind))
    .map((item) => item.name);
}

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

function commitEnum(field: WizardField, text: string): void {
  field.enumMap = textToMap(text);
}

function enumSummary(field: WizardField): string {
  return Object.entries(field.enumMap ?? {})
    .map(([key, value]) => `${key}=${value}`)
    .join("；");
}

function lengthText(field: WizardField): string {
  if (field.rest) {
    return "到帧尾";
  }
  if (field.lengthFrom) {
    return `由 ${field.lengthFrom} 决定`;
  }
  const width = integerWidth(field.kind);
  if (width !== null) {
    return `${width} 字节（定宽）`;
  }
  return field.length ? `${field.length} 字节` : "未填写";
}

function readonlyRows(): WizardField[] {
  return props.layout?.fields.filter((field) => field.readonly) ?? [];
}

function onAdd(): void {
  if (!props.layout || props.layout.readonly) {
    return;
  }
  addField(props.layout);
}

function onRemove(field: WizardField): void {
  if (!props.layout || field.readonly) {
    return;
  }
  removeField(props.layout, field);
}

function onMove(field: WizardField, delta: -1 | 1): void {
  if (!props.layout || field.readonly) {
    return;
  }
  moveField(props.layout, field, delta);
}
</script>

<template>
  <section class="field-table">
    <header class="field-table__head">
      <div class="field-table__title">
        <span>字段表</span>
        <span v-if="layout" class="field-table__subtitle">
          {{ layout.name }} · {{ layout.id }}
        </span>
      </div>
      <ElButton
        size="small"
        type="primary"
        plain
        :disabled="!layout || layout.readonly"
        @click="onAdd"
      >
        添加字段
      </ElButton>
    </header>

    <div v-if="!layout" class="field-table__empty">
      先选择左侧命令，再录入字段。
    </div>

    <template v-else>
      <div v-if="layout.readonly" class="field-table__notice field-table__notice--warning">
        同一命令码存在多个布局，且不是只靠帧长范围区分，本字段表整组只读；保存时原样保留，请到「高级模式」编辑。
      </div>
      <div v-if="preservedParts.length > 0" class="field-table__notice">
        只读保留：{{ preservedParts.join("、") }}，保存时原样保留（高级模式编辑）。
      </div>
      <div class="field-table__hint">
        偏移与长度按行序自动计算，预览只用于和设备文档核对；类型编码：U 无符号、I 有符号，BE 大端、LE 小端，数字是字节数。
      </div>

      <div class="field-table__columns">
        <span>字段名 / 中文名</span>
        <span>类型</span>
        <span>长度</span>
        <span>预览偏移</span>
        <span>操作</span>
      </div>

      <div v-if="layout.fields.length === 0" class="field-table__empty">
        暂无字段，点击「添加字段」。
      </div>

      <article
        v-for="(field, index) in layout.fields"
        :key="field.uid"
        class="field-row"
        :class="{ 'field-row--readonly': field.readonly }"
      >
        <div class="field-row__main">
          <template v-if="field.readonly">
            <div class="field-row__names">
              <span class="field-row__static">{{ field.name || "—" }}</span>
              <span class="field-row__static">{{ field.nameZh || "—" }}</span>
            </div>
            <span class="field-row__static" :title="fieldKindLabel(field.kind)">{{ field.kind }}</span>
            <span class="field-row__static">{{ lengthText(field) }}</span>
          </template>
          <template v-else>
            <div class="field-row__names">
              <ElInput
                :model-value="field.name"
                size="small"
                placeholder="英文名"
                :aria-label="`字段${index + 1}英文名`"
                @update:model-value="(value: string) => (field.name = value)"
              />
              <ElInput
                :model-value="field.nameZh"
                size="small"
                placeholder="中文名"
                :aria-label="`字段${index + 1}中文名`"
                @update:model-value="(value: string) => (field.nameZh = value)"
              />
            </div>
            <select
              class="field-row__kind"
              :value="field.kind"
              :aria-label="`字段${index + 1}类型`"
              @change="(event: Event) => onKindChangeEvent(field, event)"
            >
              <optgroup
                v-for="group in FIELD_KIND_GROUPS"
                :key="group.label"
                :label="group.label"
              >
                <option
                  v-for="kind in group.kinds"
                  :key="kind"
                  :value="kind"
                  :title="fieldKindLabel(kind)"
                >
                  {{ kind }}
                </option>
              </optgroup>
            </select>
            <div class="field-row__length">
              <template v-if="isIntegerKind(field.kind)">
                <span class="field-row__static">{{ integerWidth(field.kind) }} 字节</span>
              </template>
              <template v-else>
                <ElSelect
                  :model-value="lengthMode(field)"
                  size="small"
                  :aria-label="`字段${index + 1}长度方式`"
                  :title="FIELD_LENGTH_MODE_OPTIONS.find((option) => option.value === lengthMode(field))?.hint"
                  @update:model-value="(value: string) => setLengthMode(field, value)"
                >
                  <ElOption
                    v-for="option in FIELD_LENGTH_MODE_OPTIONS"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  >
                    <span>{{ option.label }}</span>
                    <span v-if="option.hint" class="field-table__option-hint">
                      {{ option.hint }}
                    </span>
                  </ElOption>
                </ElSelect>
                <ElInputNumber
                  v-if="lengthMode(field) === 'fixed'"
                  :model-value="field.length ?? undefined"
                  :min="1"
                  size="small"
                  controls-position="right"
                  :aria-label="`字段${index + 1}长度`"
                  @update:model-value="(value: number | undefined) => ((field.length = value ?? null), markDirty())"
                />
                <ElSelect
                  v-else-if="lengthMode(field) === 'from'"
                  :model-value="field.lengthFrom ?? ''"
                  size="small"
                  placeholder="长度字段"
                  :aria-label="`字段${index + 1}长度来源`"
                  @update:model-value="(value: string) => setLengthFrom(field, value)"
                >
                  <ElOption
                    v-for="name in previousFieldNames(field)"
                    :key="name"
                    :label="name"
                    :value="name"
                  />
                </ElSelect>
              </template>
            </div>
          </template>
          <span class="field-row__preview" :title="previews[index]?.offsetText">
            {{ previews[index]?.offsetText }}
            <span class="field-row__preview-length">
              {{ previews[index]?.lengthText }}
            </span>
          </span>
          <div class="field-row__actions">
            <template v-if="field.readonly">
              <ElTag size="small" type="warning">只读</ElTag>
            </template>
            <template v-else>
              <ElButton
                size="small"
                text
                title="上移"
                :disabled="index === 0"
                @click="onMove(field, -1)"
              >
                ↑
              </ElButton>
              <ElButton
                size="small"
                text
                title="下移"
                :disabled="index === layout.fields.length - 1"
                @click="onMove(field, 1)"
              >
                ↓
              </ElButton>
              <ElButton size="small" text type="danger" title="删除字段" @click="onRemove(field)">
                删
              </ElButton>
            </template>
          </div>
        </div>

        <div v-if="!field.readonly" class="field-row__more">
          <ElButton
            size="small"
            text
            :title="
              isExpanded(field)
                ? '收起缩放系数、显示偏移、单位、必填、取值说明与说明。'
                : '展开缩放系数、显示偏移、单位、必填、取值说明与说明；不填按默认值处理。'
            "
            @click="toggleMore(field)"
          >
            {{ isExpanded(field) ? "收起" : "更多" }}
          </ElButton>
          <ElTag v-if="hasExtraValue(field)" size="small" type="info">
            已填
          </ElTag>
        </div>

        <div v-if="field.readonly" class="field-row__extra field-row__extra--readonly">
          <ElTag size="small" type="warning">高级模式编辑</ElTag>
          <span v-if="field.readonlyReason" class="field-row__reason">
            只读原因：{{ field.readonlyReason }}
          </span>
          <span v-if="enumSummary(field)" class="field-row__extra-text">
            取值说明：{{ enumSummary(field) }}
          </span>
          <span v-if="field.description" class="field-row__extra-text">
            说明：{{ field.description }}
          </span>
        </div>
        <div v-else-if="isExpanded(field)" class="field-row__extra">
          <label class="field-row__extra-item field-row__extra-item--enum">
            <span title="每行一个「值=含义」，用于拆帧时显示中文。">取值说明（值=含义）</span>
            <ElInput
              :model-value="mapToText(field.enumMap)"
              type="textarea"
              :rows="2"
              size="small"
              placeholder="0=离线&#10;1=在线"
              @change="(value: string) => commitEnum(field, value)"
            />
          </label>
          <label class="field-row__extra-item field-row__extra-item--check">
            <ElCheckbox
              :model-value="field.required"
              @update:model-value="(value: boolean | string | number) => (field.required = Boolean(value))"
            >
              必填
            </ElCheckbox>
          </label>
          <label class="field-row__extra-item field-row__extra-item--scale">
            <span title="原始值乘以这个系数后再显示；留空按 1 处理。">缩放系数</span>
            <ElInputNumber
              :model-value="field.scale ?? undefined"
              size="small"
              controls-position="right"
              :aria-label="`字段${index + 1}缩放系数`"
              title="原始值乘以这个系数后再显示；留空按 1 处理。例如原始值 235、系数 0.1，显示 23.5。"
              @update:model-value="(value: number | undefined) => ((field.scale = value ?? null), markDirty())"
            />
            <span class="field-row__extra-hint">{{ SCALE_DISPLAY_HINT }}；系数留空按 1。</span>
          </label>
          <label class="field-row__extra-item field-row__extra-item--offset">
            <span title="在乘完系数后再加这个偏移；留空按 0 处理。">显示偏移</span>
            <ElInputNumber
              :model-value="field.scaleOffset ?? undefined"
              size="small"
              controls-position="right"
              :aria-label="`字段${index + 1}显示偏移`"
              title="在乘完系数后再加这个偏移；留空按 0 处理。例如温度原始值 75、系数 1、偏移 −50，显示 25。"
              @update:model-value="(value: number | undefined) => ((field.scaleOffset = value ?? null), markDirty())"
            />
            <span class="field-row__extra-hint">{{ SCALE_DISPLAY_HINT }}。偏移是显示值额外加的固定数，留空按 0；组装时按显示值反算，反算不是整数或超出类型范围会失败。</span>
          </label>
          <label class="field-row__extra-item field-row__extra-item--unit">
            <span title="只影响界面显示，不写进报文。">单位（仅显示）</span>
            <ElInput
              :model-value="field.unit ?? ''"
              size="small"
              :aria-label="`字段${index + 1}单位`"
              title="只影响界面显示，不写进报文。"
              @update:model-value="(value: string) => (field.unit = value || null)"
            />
          </label>
          <label class="field-row__extra-item field-row__extra-item--desc">
            <span>说明</span>
            <ElInput
              :model-value="field.description ?? ''"
              size="small"
              :aria-label="`字段${index + 1}说明`"
              title="写给使用这个包的人看，不参与组帧。"
              @update:model-value="(value: string) => (field.description = value || null)"
            />
          </label>
        </div>
        <div
          v-if="!field.readonly && isLengthSource(field)"
          class="field-row__auto"
        >
          <ElCheckbox
            :model-value="Boolean(field.autoLength)"
            :aria-label="`字段${index + 1}长度值自动计算`"
            @update:model-value="(value: boolean | string | number) => toggleAutoLength(field, Boolean(value))"
          >
            长度值自动计算
          </ElCheckbox>
          <template v-if="field.autoLength">
            <ElCheckbox
              :model-value="field.autoLength.includeSelf"
              @update:model-value="(value: boolean | string | number) => setAutoIncludeSelf(field, Boolean(value))"
            >
              含自身
            </ElCheckbox>
            <label class="field-row__auto-adjust">
              <span>调整值</span>
              <ElInputNumber
                :model-value="field.autoLength.adjust"
                :step="1"
                :precision="0"
                size="small"
                controls-position="right"
                :aria-label="`字段${index + 1}长度调整值`"
                @update:model-value="(value: number | undefined) => setAutoAdjust(field, value)"
              />
            </label>
            <span class="field-row__auto-hint">
              = 后续字段总长{{ field.autoLength.includeSelf ? " + 自身宽度" : "" }} + 调整值
            </span>
          </template>
        </div>
      </article>

      <div v-if="readonlyRows().length > 0" class="field-table__readonly-summary">
        本字段表有 {{ readonlyRows().length }} 个只读字段，保存时原样保留。
      </div>
    </template>
  </section>
</template>

<style scoped>
.field-table {
  --field-col-kind: 96px;
  --field-col-length: 104px;
  --field-col-preview: 72px;
  --field-col-actions: 58px;
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-height: 0;
}

.field-table__head {
  position: sticky;
  top: 0;
  z-index: 2;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 4px;
  background: var(--nw-bg-surface);
}

.field-table__title {
  display: flex;
  align-items: baseline;
  gap: 6px;
  font-size: 13px;
  font-weight: 600;
  min-width: 0;
}

.field-table__subtitle {
  font-size: 11px;
  font-weight: 400;
  color: var(--nw-text-disabled);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.field-table__notice {
  padding: 5px 8px;
  border-radius: 6px;
  background: #eff5fe;
  color: #1d4ed8;
  font-size: 12px;
  line-height: 1.5;
}

.field-table__notice--warning {
  background: #fdf3e7;
  color: #b45309;
}

.field-table__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.field-table__columns {
  display: grid;
  grid-template-columns:
    minmax(0, 1fr)
    var(--field-col-kind)
    var(--field-col-length)
    var(--field-col-preview)
    var(--field-col-actions);
  gap: 6px;
  padding: 2px 8px;
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.field-table__option-hint {
  display: block;
  font-size: 11px;
  color: var(--nw-text-disabled);
  line-height: 1.4;
}

.field-table__empty {
  padding: 16px 8px;
  text-align: center;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.field-row {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  background: var(--nw-bg-surface);
  padding: 6px 8px;
}

.field-row--readonly {
  background: #fbfcfd;
  border-style: dashed;
}

.field-row__main {
  display: grid;
  grid-template-columns:
    minmax(0, 1fr)
    var(--field-col-kind)
    var(--field-col-length)
    var(--field-col-preview)
    var(--field-col-actions);
  gap: 6px;
  align-items: start;
}

.field-row__names {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.field-row__length {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.field-row__length :deep(.el-select),
.field-row__length :deep(.el-input-number),
.field-row__extra-item :deep(.el-input-number),
.field-row__extra-item :deep(.el-input) {
  width: 100%;
  min-width: 0;
}

.field-row__length :deep(.el-input__wrapper),
.field-row__extra-item :deep(.el-input__wrapper) {
  min-width: 0;
}

.field-row__kind {
  width: 100%;
  height: 24px;
  padding: 0 4px;
  border: 1px solid var(--el-border-color);
  border-radius: 4px;
  background: var(--nw-bg-surface);
  color: var(--nw-text-primary);
  font-family: inherit;
  font-size: 12px;
}

.field-row__static {
  font-size: 12px;
  color: var(--nw-text-primary);
  padding-top: 5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.field-row__preview {
  display: flex;
  flex-direction: column;
  min-width: 0;
  font-family: Consolas, monospace;
  font-size: 12px;
  color: var(--nw-color-primary);
  padding-top: 4px;
  overflow-wrap: anywhere;
}

.field-row__preview-length {
  font-family: var(--el-font-family);
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.field-row__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0;
}

.field-row__actions :deep(.el-button) {
  padding: 4px 3px;
  min-width: 20px;
}

.field-row__more {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 6px;
  margin-top: 2px;
}

.field-row__more :deep(.el-button) {
  padding: 2px 4px;
  height: 20px;
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.field-row__extra {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) 96px;
  grid-template-areas:
    "enum enum check"
    "scale offset unit"
    "desc desc desc";
  gap: 6px;
  margin-top: 6px;
  padding-top: 5px;
  border-top: 1px dashed var(--nw-border);
}

.field-row__extra-item--enum {
  grid-area: enum;
}

.field-row__extra-item--check {
  grid-area: check;
}

.field-row__extra-item--scale {
  grid-area: scale;
}

.field-row__extra-item--offset {
  grid-area: offset;
}

.field-row__extra-item--unit {
  grid-area: unit;
}

.field-row__extra-item--desc {
  grid-area: desc;
}

.field-row__extra--readonly {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
}

.field-row__extra-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.field-row__extra-item--check {
  justify-content: flex-end;
}

.field-row__extra-hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}

.field-row__auto {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  margin-top: 6px;
  padding: 5px 8px;
  border-radius: 6px;
  background: #eff5fe;
  font-size: 11px;
  color: #1d4ed8;
}

.field-row__auto-adjust {
  display: flex;
  align-items: center;
  gap: 4px;
}

.field-row__auto-adjust :deep(.el-input-number) {
  width: 92px;
}

.field-row__auto-hint {
  color: var(--nw-text-secondary);
}

.field-row__extra-text,
.field-row__reason {
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.field-row__reason {
  color: var(--nw-color-warning);
}

.field-table__readonly-summary {
  font-size: 11px;
  color: var(--nw-text-disabled);
}
</style>
