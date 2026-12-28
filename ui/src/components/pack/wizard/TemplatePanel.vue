<script setup lang="ts">
/** 报文模板：选命令、填字段值、起名保存；必填未填即时提示。 */
import { computed, ref, watch } from "vue";
import {
  ElButton,
  ElInput,
  ElInputNumber,
  ElOption,
  ElOptionGroup,
  ElSelect,
  ElTag,
} from "element-plus";
import {
  newWizardTemplate,
  type TemplateSource,
  type WizardCommand,
  type WizardLayout,
  type WizardState,
  type WizardTemplate,
  type WizardTemplateValue,
} from "../../../wizard/model";
import {
  RX_FIELD_OFFSET_OPERATOR_OPTIONS,
  TEMPLATE_SCALE_HINT,
  TEMPLATE_SOURCE_OPTIONS,
  templateSourceGroups,
} from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
  command: WizardCommand | null;
}>();

const sourceGroups = templateSourceGroups();
const selectedUid = ref<string | null>(null);

const currentLayouts = computed<WizardLayout[]>(() => {
  const command = props.command;
  if (!command || !command.code) {
    return [];
  }
  return props.state.layouts.filter(
    (layout) => layout.commandCode === command.code,
  );
});

const visibleTemplates = computed<WizardTemplate[]>(() => {
  const ids = new Set(currentLayouts.value.map((layout) => layout.id));
  return props.state.templates.filter((template) => ids.has(template.layoutId));
});

const selected = computed<WizardTemplate | null>(() => {
  return (
    visibleTemplates.value.find((item) => item.uid === selectedUid.value) ??
    visibleTemplates.value[0] ??
    null
  );
});

watch(
  () => [props.command?.uid, visibleTemplates.value.map((item) => item.uid)],
  () => {
    if (
      selectedUid.value &&
      !visibleTemplates.value.some((item) => item.uid === selectedUid.value)
    ) {
      selectedUid.value = visibleTemplates.value[0]?.uid ?? null;
    }
    if (!selectedUid.value) {
      selectedUid.value = visibleTemplates.value[0]?.uid ?? null;
    }
  },
  { immediate: true },
);

function sourceHint(template: WizardTemplate, name: string): string {
  const source = template.values[name]?.source ?? "fixed";
  return (
    TEMPLATE_SOURCE_OPTIONS.find((option) => option.value === source)?.hint ??
    ""
  );
}

function layoutOf(template: WizardTemplate): WizardLayout | null {
  return (
    props.state.layouts.find((layout) => layout.id === template.layoutId) ?? null
  );
}

function fieldsOf(template: WizardTemplate) {
  return layoutOf(template)?.fields ?? [];
}

function checksumsOf(template: WizardTemplate): Array<{ name: string }> {
  const layout = layoutOf(template);
  if (layout?.checksums) {
    return layout.checksums;
  }
  return props.state.checksums
    .filter((checksum) => checksum.name.trim() !== "")
    .map((checksum) => ({ name: checksum.name }));
}

function variables(): Array<{ name: string }> {
  return props.state.variables
    .filter((variable) => variable.name.trim() !== "")
    .map((variable) => ({ name: variable.name }));
}

function tokenOf(value: WizardTemplateValue): string {
  switch (value.source) {
    case "rxField":
      return value.refName ? `\${rx.field:${value.refName}}` : "";
    case "rxFieldOffset":
      return value.refName
        ? `\${rx.field:${value.refName}:${value.offsetSign ?? "+"}${value.text.trim()}}`
        : "";
    case "var":
      return value.refName ? `\${var:${value.refName}}` : "";
    case "checksum":
      return value.refName ? `\${checksum:${value.refName}}` : "";
    case "seq":
      return "\${seq}";
    case "datetime":
      return "\${datetime}";
    case "nowBcd8":
      return "\${now:bcd8}";
    case "timestampSec":
      return "\${timestampSec}";
    case "random":
      return `\${random:${value.text}}`;
    case "advanced":
      return value.text;
    case "fixed":
      return value.text;
    default:
      return value.text;
  }
}

function setSource(
  template: WizardTemplate,
  value: WizardTemplateValue,
  source: TemplateSource,
): void {
  value.source = source;
  if (source === "seq") {
    value.text = "\${seq}";
    value.refName = null;
  } else if (source === "datetime") {
    value.text = "\${datetime}";
    value.refName = null;
  } else if (source === "nowBcd8") {
    value.text = "\${now:bcd8}";
    value.refName = null;
  } else if (source === "timestampSec") {
    value.text = "\${timestampSec}";
    value.refName = null;
  } else if (source === "rxField") {
    if (!value.refName) {
      value.refName = fieldsOf(template)[0]?.name ?? null;
    }
    value.text = tokenOf(value);
  } else if (source === "rxFieldOffset") {
    if (!value.refName) {
      value.refName = fieldsOf(template)[0]?.name ?? null;
    }
    value.offsetSign = value.offsetSign ?? "+";
    if (!/^\d+$/.test(value.text.trim())) {
      value.text = "1";
    }
  } else if (source === "var") {
    if (!value.refName) {
      value.refName = variables()[0]?.name ?? null;
    }
    value.text = tokenOf(value);
  } else if (source === "checksum") {
    if (!value.refName) {
      value.refName = checksumsOf(template)[0]?.name ?? null;
    }
    value.text = tokenOf(value);
  } else if (source === "random") {
    value.text = value.text.includes(":") ? value.text : "0:999";
    value.refName = null;
  } else if (source === "advanced") {
    if (value.text.startsWith("\${")) {
      value.text = "";
    }
  } else {
    value.text = "";
    value.refName = null;
  }
}

function setRef(value: WizardTemplateValue, refName: string): void {
  value.refName = refName || null;
  if (value.source !== "rxFieldOffset") {
    value.text = tokenOf(value);
  }
}

function setOffsetSign(value: WizardTemplateValue, sign: string): void {
  value.offsetSign = sign === "-" ? "-" : "+";
}

function offsetValue(value: WizardTemplateValue): number | undefined {
  const text = value.text.trim();
  if (!/^\d+$/.test(text)) {
    return undefined;
  }
  const parsed = Number(text);
  return Number.isSafeInteger(parsed) ? parsed : undefined;
}

function setOffsetValue(value: WizardTemplateValue, next: number | undefined): void {
  value.text = String(Math.max(0, Math.min(1_000_000_000, Math.trunc(next ?? 0))));
}

function valueFor(template: WizardTemplate, name: string): WizardTemplateValue {
  if (!template.values[name]) {
    template.values[name] = {
      text: "",
      source: "fixed",
      refName: null,
      originalKind: "missing",
    };
  }
  return template.values[name];
}

const missingRequired = computed(() => {
  const template = selected.value;
  if (!template) {
    return [];
  }
  const layout = layoutOf(template);
  if (!layout) {
    return [];
  }
  return layout.fields
    .filter(
      (field) =>
        field.required && !(template.values[field.name]?.text ?? "").trim(),
    )
    .map((field) => field.nameZh || field.name);
});

function onCreate(): void {
  const layout = currentLayouts.value[0];
  if (!layout) {
    return;
  }
  const template = newWizardTemplate(layout.id);
  props.state.templates.push(template);
  selectedUid.value = template.uid;
}

function onRemove(template: WizardTemplate): void {
  props.state.templates = props.state.templates.filter(
    (item) => item.uid !== template.uid,
  );
  selectedUid.value = visibleTemplates.value[0]?.uid ?? null;
}

function applyTemplateLayout(
  template: WizardTemplate,
  layoutId: string,
): void {
  template.layoutId = layoutId;
}

function readonlyValueText(template: WizardTemplate): string {
  return Object.entries(template.values)
    .map(([name, value]) => `${name} = ${tokenOf(value)}`)
    .join("\n");
}

function setText(value: WizardTemplateValue, text: string): void {
  value.text = text;
}

/** 字段是否带缩放（系数或显示偏移非空）。 */
function fieldHasScale(field: {
  scale: number | null;
  scaleOffset: number | null;
}): boolean {
  return field.scale !== null || field.scaleOffset !== null;
}
</script>

<template>
  <section class="template-panel">
    <header class="template-panel__head">
      <span>报文模板（{{ visibleTemplates.length }}）</span>
      <ElButton
        size="small"
        type="primary"
        plain
        :disabled="currentLayouts.length === 0"
        @click="onCreate"
      >
        新建模板
      </ElButton>
    </header>

    <div v-if="!command || !command.code" class="template-panel__empty">
      先选择左侧命令。
    </div>
    <div v-else-if="currentLayouts.length === 0" class="template-panel__empty">
      当前命令没有字段表，无法建立模板。
    </div>
    <div v-else-if="visibleTemplates.length === 0" class="template-panel__empty">
      当前命令暂无模板，点击「新建模板」。
    </div>

    <div v-if="visibleTemplates.length > 0" class="template-panel__list">
      <button
        v-for="template in visibleTemplates"
        :key="template.uid"
        type="button"
        class="template-panel__item"
        :class="{ 'template-panel__item--active': template.uid === selected?.uid }"
        @click="selectedUid = template.uid"
      >
        <span class="template-panel__item-name">{{ template.name || "未命名模板" }}</span>
        <ElTag v-if="template.readonlyReason" size="small" type="warning">
          只读
        </ElTag>
      </button>
    </div>

    <template v-if="selected">
      <div class="template-card">
        <div class="template-card__title">
          <ElInput
            :model-value="selected.name"
            size="small"
            :disabled="!!selected.readonlyReason"
            placeholder="模板名称"
            aria-label="模板名称"
            @update:model-value="(value: string) => (selected!.name = value)"
          />
          <ElButton
            size="small"
            text
            type="danger"
            @click="onRemove(selected)"
          >
            删除
          </ElButton>
        </div>
        <label class="template-card__field">
          <span>关联布局</span>
          <ElSelect
            :model-value="selected.layoutId"
            size="small"
            :disabled="!!selected.readonlyReason"
            aria-label="模板关联布局"
            @update:model-value="(value: string) => applyTemplateLayout(selected!, value)"
          >
            <ElOption
              v-for="layout in currentLayouts"
              :key="layout.id"
              :label="layout.name || layout.id"
              :value="layout.id"
            />
          </ElSelect>
        </label>

        <div v-if="selected.readonlyReason" class="template-card__notice">
          {{ selected.readonlyReason }}，取值原样保留。
          <pre class="template-card__readonly">{{ readonlyValueText(selected) }}</pre>
        </div>

        <div v-else class="template-card__values">
          <div
            v-for="field in fieldsOf(selected)"
            :key="field.uid"
            class="template-value"
            :class="{ 'template-value--readonly': field.readonly }"
          >
            <div class="template-value__label">
              <span>{{ field.nameZh || field.name }}</span>
              <span class="template-value__name">{{ field.name }}</span>
              <ElTag v-if="field.required" size="small" type="danger">必填</ElTag>
              <ElTag v-if="field.readonly" size="small" type="warning">
                高级模式编辑
              </ElTag>
            </div>
            <template v-if="!field.readonly">
              <ElSelect
                :model-value="valueFor(selected, field.name).source"
                size="small"
                class="template-value__source"
                :aria-label="`模板取值来源 ${field.name}`"
                @update:model-value="(value: TemplateSource) => setSource(selected!, valueFor(selected!, field.name), value)"
              >
                <ElOptionGroup
                  v-for="group in sourceGroups"
                  :key="group.label"
                  :label="group.label"
                >
                  <ElOption
                    v-for="option in group.options"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElOptionGroup>
              </ElSelect>
              <span class="template-value__hint">
                {{ sourceHint(selected, field.name) }}
              </span>

              <ElSelect
                v-if="['rxField', 'rxFieldOffset'].includes(valueFor(selected, field.name).source)"
                :model-value="valueFor(selected, field.name).refName ?? ''"
                size="small"
                placeholder="选择字段"
                :aria-label="`模板取值字段 ${field.name}`"
                @update:model-value="(value: string) => setRef(valueFor(selected!, field.name), value)"
              >
                <ElOption
                  v-for="item in fieldsOf(selected)"
                  :key="item.uid"
                  :label="item.name"
                  :value="item.name"
                />
              </ElSelect>
              <template v-if="valueFor(selected, field.name).source === 'rxFieldOffset'">
                <span class="template-value__hint">
                  取上一帧该字段的显示值；显示值必须是整数，否则组装失败。
                </span>
                <div class="template-value__offset">
                  <ElSelect
                    :model-value="valueFor(selected, field.name).offsetSign ?? '+'"
                    size="small"
                    class="template-value__operator"
                    aria-label="收帧字段常量运算符"
                    @update:model-value="(value: string) => setOffsetSign(valueFor(selected!, field.name), value)"
                  >
                    <ElOption
                      v-for="option in RX_FIELD_OFFSET_OPERATOR_OPTIONS"
                      :key="option.value"
                      :label="option.label"
                      :value="option.value"
                    />
                  </ElSelect>
                  <ElInputNumber
                    :model-value="offsetValue(valueFor(selected, field.name))"
                    :min="0"
                    :max="1000000000"
                    :precision="0"
                    size="small"
                    controls-position="right"
                    aria-label="收帧字段常量"
                    @update:model-value="(value: number | undefined) => setOffsetValue(valueFor(selected!, field.name), value)"
                  />
                </div>
                <span class="template-value__hint">
                  常量只支持 0 到 10 亿的整数；填错会让组装直接失败。
                </span>
              </template>
              <ElSelect
                v-if="valueFor(selected, field.name).source === 'var'"
                :model-value="valueFor(selected, field.name).refName ?? ''"
                size="small"
                placeholder="选择变量"
                :aria-label="`模板取值变量 ${field.name}`"
                @update:model-value="(value: string) => setRef(valueFor(selected!, field.name), value)"
              >
                <ElOption
                  v-for="item in variables()"
                  :key="item.name"
                  :label="item.name"
                  :value="item.name"
                />
              </ElSelect>
              <ElSelect
                v-if="valueFor(selected, field.name).source === 'checksum'"
                :model-value="valueFor(selected, field.name).refName ?? ''"
                size="small"
                placeholder="选择校验"
                :aria-label="`模板取值校验 ${field.name}`"
                @update:model-value="(value: string) => setRef(valueFor(selected!, field.name), value)"
              >
                <ElOption
                  v-for="item in checksumsOf(selected)"
                  :key="item.name"
                  :label="item.name"
                  :value="item.name"
                />
              </ElSelect>
              <ElInput
                v-if="['fixed', 'random', 'advanced'].includes(valueFor(selected, field.name).source)"
                :model-value="valueFor(selected, field.name).text"
                size="small"
                :placeholder="valueFor(selected, field.name).source === 'random' ? '最小:最大' : '取值'"
                :aria-label="`模板取值 ${field.name}`"
                @update:model-value="(value: string) => setText(valueFor(selected!, field.name), value)"
              />
              <span
                v-if="
                  fieldHasScale(field) &&
                  ['fixed', 'random', 'advanced'].includes(valueFor(selected, field.name).source)
                "
                class="template-value__scale-hint"
              >
                {{ TEMPLATE_SCALE_HINT }}
              </span>
              <span
                v-if="['seq', 'datetime', 'nowBcd8', 'timestampSec'].includes(valueFor(selected, field.name).source)"
                class="template-value__token"
              >
                {{ tokenOf(valueFor(selected, field.name)) }}
              </span>
            </template>
            <span v-else class="template-value__token">
              只读保留
            </span>
            <span class="template-value__preview">
              {{ tokenOf(valueFor(selected, field.name)) || "（未填）" }}
            </span>
          </div>
        </div>

        <div v-if="missingRequired.length > 0" class="template-card__missing">
          必填未填：{{ missingRequired.join("、") }}
        </div>
        <div class="template-card__hint">
          保存时只写入已填写的字段。
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.template-panel {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-height: 0;
}

.template-panel__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 600;
}

.template-panel__empty {
  padding: 14px 6px;
  text-align: center;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.template-panel__list {
  display: flex;
  flex-direction: column;
  gap: 3px;
  max-height: 150px;
  overflow: auto;
}

.template-panel__item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  padding: 5px 8px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: #fbfcfd;
  font: inherit;
  font-size: 12px;
  color: inherit;
  text-align: left;
  cursor: pointer;
}

.template-panel__item:hover {
  background: #f3f6fb;
}

.template-panel__item--active {
  border-color: var(--nw-color-primary);
  background: #eff5fe;
}

.template-panel__item-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.template-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  background: var(--nw-bg-surface);
}

.template-card__title {
  display: flex;
  align-items: center;
  gap: 4px;
}

.template-card__field,
.template-value {
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.template-card__values {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 360px;
  overflow: auto;
}

.template-value {
  padding-bottom: 5px;
  border-bottom: 1px dashed var(--nw-border);
}

.template-value:last-child {
  border-bottom: none;
}

.template-value__label {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  color: var(--nw-text-primary);
}

.template-value__name {
  font-family: Consolas, monospace;
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.template-value__source {
  width: 168px;
  flex: none;
}

.template-value__hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}

.template-value__scale-hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
  overflow-wrap: anywhere;
}

.template-value__offset {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.template-value__operator {
  width: 104px;
  flex: none;
}

.template-value__offset :deep(.el-input-number) {
  flex: 1;
  min-width: 0;
}

.template-value__token {
  font-family: Consolas, monospace;
  font-size: 11px;
  color: var(--nw-color-primary);
  overflow-wrap: anywhere;
}

.template-value__preview {
  font-family: Consolas, monospace;
  font-size: 11px;
  color: var(--nw-text-disabled);
  overflow-wrap: anywhere;
}

.template-value--readonly {
  opacity: 0.8;
}

.template-card__notice {
  padding: 6px;
  border-radius: 6px;
  background: #fdf3e7;
  color: #b45309;
  font-size: 11px;
  line-height: 1.5;
}

.template-card__readonly {
  margin: 4px 0 0;
  white-space: pre-wrap;
  font-family: Consolas, monospace;
  font-size: 11px;
}

.template-card__missing {
  color: var(--nw-color-danger);
  font-size: 11px;
}

.template-card__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
}
</style>
