<script setup lang="ts">
/** 自动回复规则：条件行与回复动作，条件树由向导生成。 */
import { ref } from "vue";
import {
  ElButton,
  ElCheckbox,
  ElInput,
  ElOption,
  ElOptionGroup,
  ElSelect,
  ElTag,
} from "element-plus";
import type { ConditionOperator, ReplyTarget } from "../../../types";
import { numericFieldOffsets } from "../../../wizard/derive";
import {
  newWizardConditionRow,
  newWizardRule,
  type WizardLayout,
  type WizardRule,
  type WizardState,
} from "../../../wizard/model";
import {
  integerKindWidth,
  isIntegerKind,
  type WizardConditionKind,
  type WizardConditionRow,
} from "../../../wizard/rules";
import {
  ENDIAN_OPTIONS_WITH_NONE,
  FIELD_CONDITION_KINDS,
  REPLY_TARGET_OPTIONS,
  RULE_CONDITION_OPTIONS,
  RULE_LOGIC_OPTIONS,
  RULE_OPERATOR_OPTIONS,
  SEND_MODE_OPTIONS,
  ruleConditionGroups,
} from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
}>();

const addKind = ref<WizardConditionKind>("fieldCompare");
const conditionGroups = ruleConditionGroups();

function kindHint(kind: WizardConditionKind): string {
  return RULE_CONDITION_OPTIONS.find((option) => option.value === kind)?.hint ?? "";
}

function usesField(kind: WizardConditionKind): boolean {
  return FIELD_CONDITION_KINDS.includes(kind);
}

function replyTargetHint(target: ReplyTarget): string {
  return REPLY_TARGET_OPTIONS.find((option) => option.value === target)?.hint ?? "";
}

function addRule(): void {
  const rule = newWizardRule(props.state.packId, props.state.rules.length + 1);
  rule.replyTemplateId = props.state.templates[0]?.id ?? null;
  rule.replyKind = rule.replyTemplateId ? "template" : "content";
  props.state.rules.push(rule);
}

function removeRule(rule: WizardRule): void {
  props.state.rules = props.state.rules.filter((item) => item.uid !== rule.uid);
}

function layoutOf(layoutId: string | null): WizardLayout | null {
  if (!layoutId) {
    return null;
  }
  return (
    props.state.layouts.find((layout) => layout.uid === layoutId) ??
    props.state.layouts.find((layout) => layout.id === layoutId) ??
    null
  );
}

function editableLayouts(): WizardLayout[] {
  return props.state.layouts.filter((layout) => !layout.readonly);
}

function fieldOptions(row: WizardConditionRow): WizardLayout["fields"] {
  const layout = layoutOf(row.layoutId);
  if (!layout) {
    return [];
  }
  const offsets = numericFieldOffsets(layout.fields);
  return layout.fields.filter((field, index) => {
    if (row.kind === "fieldCompare" || row.kind === "fieldRange") {
      return (
        isIntegerKind(field.kind) &&
        !offsets[index].variableBefore &&
        offsets[index].offset !== null
      );
    }
    if (row.kind === "fieldContains") {
      return (
        field.kind === "HEX" ||
        field.kind === "ASCII" ||
        field.kind === "UTF8" ||
        field.kind === "BCD"
      );
    }
    return false;
  });
}

function fieldLabel(row: WizardConditionRow, fieldName: string): string {
  const layout = layoutOf(row.layoutId);
  if (!layout) {
    return fieldName;
  }
  const index = layout.fields.findIndex((field) => field.name === fieldName);
  if (index < 0) {
    return fieldName;
  }
  const field = layout.fields[index];
  const info = numericFieldOffsets(layout.fields)[index];
  const offset = info.offset === null ? "变长后" : `偏移 ${info.offset}`;
  const width = integerKindWidth(field.kind);
  const length = width ?? info.length ?? null;
  return `${field.nameZh || field.name}（${offset}${length === null ? "" : `，${length} 字节`}）`;
}

function firstFieldFor(row: WizardConditionRow): string | null {
  return fieldOptions(row)[0]?.name ?? null;
}

function setRowKind(row: WizardConditionRow, kind: WizardConditionKind): void {
  row.kind = kind;
  row.text = "";
  row.textMax = "";
  row.checksumName = null;
  if (kind === "fieldCompare" || kind === "fieldRange" || kind === "fieldContains") {
    if (!row.layoutId) {
      row.layoutId = editableLayouts()[0]?.uid ?? null;
    }
    row.fieldName = firstFieldFor(row);
  } else {
    row.layoutId = null;
    row.fieldName = null;
  }
  if (kind === "checksumMatch") {
    row.checksumName = props.state.checksums[0]?.name ?? null;
  }
}

function setRowLayout(row: WizardConditionRow, layoutId: string): void {
  row.layoutId = layoutId || null;
  row.fieldName = firstFieldFor(row);
}

function addRow(rule: WizardRule): void {
  const kind = addKind.value;
  const row = newWizardConditionRow(kind);
  row.layoutId = editableLayouts()[0]?.uid ?? null;
  row.fieldName = firstFieldFor(row);
  if (kind === "checksumMatch") {
    row.checksumName = props.state.checksums[0]?.name ?? null;
  }
  rule.rows.push(row);
  addKind.value = "fieldCompare";
}

function removeRow(rule: WizardRule, row: WizardConditionRow): void {
  rule.rows = rule.rows.filter((item) => item.uid !== row.uid);
}
</script>

<template>
  <section class="rule-panel">
    <header class="rule-panel__head">
      <span>自动回复规则（{{ state.rules.length }}）</span>
      <ElButton size="small" type="primary" plain @click="addRule">
        添加规则
      </ElButton>
    </header>
    <div class="rule-panel__hint">
      条件按「选字段 + 比较方式 + 值」填写，字节位置由向导自动换算；先写条件，再选命中后回复什么。条件填错会让规则不触发或误触发，建议保存后在拆解页验证。
    </div>

    <div v-if="state.rules.length === 0" class="rule-panel__empty">
      暂无规则，点击「添加规则」。
    </div>

    <article v-for="(rule, ruleIndex) in state.rules" :key="rule.uid" class="rule-card">
      <div class="rule-card__head">
        <span>{{ rule.name || "未命名规则" }}</span>
        <ElTag v-if="rule.readonlyReason" size="small" type="warning">
          只读 · 高级模式编辑
        </ElTag>
        <ElButton size="small" text type="danger" @click="removeRule(rule)">
          删除
        </ElButton>
      </div>

      <div v-if="rule.readonlyReason" class="rule-card__notice">
        {{ rule.readonlyReason }}，保存时原样保留。
        <pre class="rule-card__raw">{{ JSON.stringify(rule.base, null, 2) }}</pre>
      </div>

      <template v-else>
        <div class="rule-grid">
          <label class="rule-item">
            <span>名称</span>
            <ElInput
              :model-value="rule.name"
              size="small"
              :aria-label="`规则名称${ruleIndex + 1}`"
              @update:model-value="(value: string) => (rule.name = value)"
            />
          </label>
          <label class="rule-item">
            <span>优先级（升序）</span>
            <ElInput
              :model-value="String(rule.priority)"
              size="small"
              :aria-label="`规则优先级${ruleIndex + 1}`"
              @update:model-value="(value: string) => (rule.priority = Number(value) || 0)"
            />
          </label>
          <label class="rule-item rule-item--check">
            <ElCheckbox
              :model-value="rule.enabled"
              :aria-label="`启用规则${ruleIndex + 1}`"
              @update:model-value="(value: boolean | string | number) => (rule.enabled = Boolean(value))"
            >
              启用
            </ElCheckbox>
          </label>
          <label class="rule-item rule-item--check">
            <ElCheckbox
              :model-value="rule.stopOnMatch"
              :aria-label="`命中后停止${ruleIndex + 1}`"
              @update:model-value="(value: boolean | string | number) => (rule.stopOnMatch = Boolean(value))"
            >
              命中后停止后续规则
            </ElCheckbox>
          </label>
          <label class="rule-item">
            <span>条件组合</span>
            <select
              class="rule-select"
              :aria-label="`条件逻辑${ruleIndex + 1}`"
              :value="rule.logic"
              @change="(event: Event) => (rule.logic = (event.target as HTMLSelectElement).value as WizardRule['logic'])"
            >
              <option
                v-for="option in RULE_LOGIC_OPTIONS"
                :key="option.value"
                :value="option.value"
              >
                {{ option.label }}
              </option>
            </select>
          </label>
        </div>

        <div class="rule-conditions">
          <div class="rule-conditions__head">
            <span>条件（{{ rule.rows.length }}）</span>
          </div>
          <div
            v-for="(row, rowIndex) in rule.rows"
            :key="row.uid"
            class="condition-card"
          >
            <div class="condition-grid">
              <label class="rule-item rule-item--wide">
                <span>条件类型</span>
                <ElSelect
                  :model-value="row.kind"
                  size="small"
                  class="rule-select--el"
                  :aria-label="`条件类型${ruleIndex + 1}-${rowIndex + 1}`"
                  @update:model-value="(value: WizardConditionKind) => setRowKind(row, value)"
                >
                  <ElOptionGroup
                    v-for="group in conditionGroups"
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
              </label>

              <template v-if="usesField(row.kind)">
                <label class="rule-item">
                  <span>布局</span>
                  <select
                    class="rule-select"
                    :aria-label="`条件布局${ruleIndex + 1}-${rowIndex + 1}`"
                    :value="row.layoutId ?? ''"
                    @change="(event: Event) => setRowLayout(row, (event.target as HTMLSelectElement).value)"
                  >
                    <option value="">请选择布局</option>
                    <option v-for="layout in editableLayouts()" :key="layout.uid" :value="layout.uid">
                      {{ layout.name || layout.id }}
                    </option>
                  </select>
                </label>
                <label class="rule-item">
                  <span>字段</span>
                  <select
                    class="rule-select"
                    :aria-label="`条件字段${ruleIndex + 1}-${rowIndex + 1}`"
                    :value="row.fieldName ?? ''"
                    @change="(event: Event) => (row.fieldName = (event.target as HTMLSelectElement).value || null)"
                  >
                    <option value="">请选择字段</option>
                    <option v-for="field in fieldOptions(row)" :key="field.name" :value="field.name">
                      {{ fieldLabel(row, field.name) }}
                    </option>
                  </select>
                </label>
              </template>

              <label
                v-if="row.kind === 'fieldCompare' || row.kind === 'offsetInt'"
                class="rule-item"
              >
                <span>比较方式</span>
                <select
                  class="rule-select"
                  :aria-label="`比较方式${ruleIndex + 1}-${rowIndex + 1}`"
                  :value="row.operator"
                  @change="(event: Event) => (row.operator = (event.target as HTMLSelectElement).value as ConditionOperator)"
                >
                  <option
                    v-for="option in RULE_OPERATOR_OPTIONS"
                    :key="option.value"
                    :value="option.value"
                  >
                    {{ option.label }}
                  </option>
                </select>
              </label>

              <label
                v-if="row.kind === 'fieldCompare' || row.kind === 'offsetInt' || row.kind === 'prefixHex' || row.kind === 'exactHex' || row.kind === 'fieldContains'"
                class="rule-item"
              >
                <span>
                  {{ row.kind === "prefixHex" ? "前缀 HEX" : row.kind === "exactHex" ? "整帧 HEX" : row.kind === "fieldContains" ? "包含值（文本或 HEX）" : "比较值" }}
                </span>
                <ElInput
                  :model-value="row.text"
                  size="small"
                  :aria-label="`条件值${ruleIndex + 1}-${rowIndex + 1}`"
                  @update:model-value="(value: string) => (row.text = value)"
                />
              </label>

              <template v-if="row.kind === 'fieldRange'">
                <label class="rule-item">
                  <span>范围下限</span>
                  <ElInput
                    :model-value="row.text"
                    size="small"
                    :aria-label="`范围下限${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.text = value)"
                  />
                </label>
                <label class="rule-item">
                  <span>范围上限</span>
                  <ElInput
                    :model-value="row.textMax"
                    size="small"
                    :aria-label="`范围上限${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.textMax = value)"
                  />
                </label>
              </template>

              <template v-if="row.kind === 'lengthRange'">
                <label class="rule-item">
                  <span>帧长下限</span>
                  <ElInput
                    :model-value="row.text"
                    size="small"
                    :aria-label="`帧长下限${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.text = value)"
                  />
                </label>
                <label class="rule-item">
                  <span>帧长上限</span>
                  <ElInput
                    :model-value="row.textMax"
                    size="small"
                    :aria-label="`帧长上限${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.textMax = value)"
                  />
                </label>
              </template>

              <label v-if="row.kind === 'checksumMatch'" class="rule-item">
                <span>校验</span>
                <select
                  class="rule-select"
                  :aria-label="`条件校验${ruleIndex + 1}-${rowIndex + 1}`"
                  :value="row.checksumName ?? ''"
                  @change="(event: Event) => (row.checksumName = (event.target as HTMLSelectElement).value || null)"
                >
                  <option value="">请选择校验</option>
                  <option v-for="checksum in state.checksums" :key="checksum.uid" :value="checksum.name">
                    {{ checksum.name || "(未命名)" }}
                  </option>
                </select>
              </label>

              <template v-if="row.kind === 'offsetInt'">
                <label class="rule-item">
                  <span>起始位置（从帧首数，0 = 第一字节）</span>
                  <ElInput
                    :model-value="row.offset === null ? '' : String(row.offset)"
                    size="small"
                    placeholder="例如 6"
                    title="从帧首第几个字节开始比较；数错位置会匹配到错误的帧。"
                    :aria-label="`条件偏移${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.offset = Number(value) || 0)"
                  />
                </label>
                <label class="rule-item">
                  <span>占用字节数（1~8）</span>
                  <ElInput
                    :model-value="row.bytes === null ? '' : String(row.bytes)"
                    size="small"
                    placeholder="例如 2"
                    title="参与比较的连续字节数，必须和协议里这个整数的宽度一致。"
                    :aria-label="`条件字节数${ruleIndex + 1}-${rowIndex + 1}`"
                    @update:model-value="(value: string) => (row.bytes = Number(value) || 1)"
                  />
                </label>
                <label class="rule-item">
                  <span>字节序</span>
                  <select
                    class="rule-select"
                    :aria-label="`条件字节序${ruleIndex + 1}-${rowIndex + 1}`"
                    :value="row.endian"
                    @change="(event: Event) => (row.endian = (event.target as HTMLSelectElement).value as WizardConditionRow['endian'])"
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
              </template>
            </div>
            <div v-if="kindHint(row.kind)" class="condition-card__hint">
              {{ kindHint(row.kind) }}
            </div>
            <div class="condition-card__actions">
              <ElButton size="small" text type="danger" @click="removeRow(rule, row)">
                删除条件
              </ElButton>
            </div>
          </div>
          <div class="rule-conditions__add">
            <ElSelect
              v-model="addKind"
              size="small"
              class="rule-select--el rule-conditions__add-select"
              aria-label="新条件类型"
            >
              <ElOptionGroup
                v-for="group in conditionGroups"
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
            <ElButton size="small" @click="addRow(rule)">添加条件</ElButton>
          </div>
          <div class="rule-conditions__hint">{{ kindHint(addKind) }}</div>
          <div class="rule-conditions__hint">
            前置字段含变长时整数字段不在此列表；时间 / 位域 / 重复组字段请到高级模式编辑。
          </div>
        </div>

        <div class="rule-reply">
          <div class="rule-conditions__head"><span>回复动作</span></div>
          <div class="rule-grid">
            <label class="rule-item">
              <span>回复方式</span>
              <select
                class="rule-select"
                :aria-label="`回复方式${ruleIndex + 1}`"
                :value="rule.replyKind"
                @change="(event: Event) => (rule.replyKind = (event.target as HTMLSelectElement).value as WizardRule['replyKind'])"
              >
                <option value="template">使用报文模板（推荐）</option>
                <option value="content">直接填内容（HEX / 文本 / BASE64）</option>
              </select>
            </label>
            <label v-if="rule.replyKind === 'template'" class="rule-item">
              <span>模板</span>
              <select
                class="rule-select"
                :aria-label="`回复模板${ruleIndex + 1}`"
                :value="rule.replyTemplateId ?? ''"
                @change="(event: Event) => (rule.replyTemplateId = (event.target as HTMLSelectElement).value || null)"
              >
                <option value="">请选择模板</option>
                <option v-for="template in state.templates" :key="template.uid" :value="template.id">
                  {{ template.name || template.id }}
                </option>
              </select>
            </label>
            <template v-else>
              <label class="rule-item">
                <span>内容编码</span>
                <select
                  class="rule-select"
                  :aria-label="`回复编码${ruleIndex + 1}`"
                  :value="rule.replyMode"
                  @change="(event: Event) => (rule.replyMode = (event.target as HTMLSelectElement).value as WizardRule['replyMode'])"
                >
                  <option
                    v-for="option in SEND_MODE_OPTIONS"
                    :key="option.value"
                    :value="option.value"
                  >
                    {{ option.label }}
                  </option>
                </select>
              </label>
              <label class="rule-item rule-item--wide">
                <span>回复内容</span>
                <ElInput
                  :model-value="rule.replyContent ?? ''"
                  size="small"
                  :aria-label="`回复内容${ruleIndex + 1}`"
                  @update:model-value="(value: string) => (rule.replyContent = value)"
                />
              </label>
            </template>
            <label class="rule-item">
              <span>回复目标</span>
              <select
                class="rule-select"
                :aria-label="`回复目标${ruleIndex + 1}`"
                :value="rule.replyTarget"
                @change="(event: Event) => (rule.replyTarget = (event.target as HTMLSelectElement).value as ReplyTarget)"
              >
                <option
                  v-for="option in REPLY_TARGET_OPTIONS"
                  :key="option.value"
                  :value="option.value"
                >
                  {{ option.label }}
                </option>
              </select>
              <span class="rule-item__hint">{{ replyTargetHint(rule.replyTarget) }}</span>
            </label>
            <label class="rule-item">
              <span>延迟（毫秒）</span>
              <ElInput
                :model-value="String(rule.replyDelayMs)"
                size="small"
                placeholder="0 表示立即发送"
                title="命中后等待多久再回复；填错只会影响时机，不影响内容。"
                :aria-label="`回复延迟${ruleIndex + 1}`"
                @update:model-value="(value: string) => (rule.replyDelayMs = Number(value) || 0)"
              />
            </label>
          </div>
        </div>
      </template>
    </article>
  </section>
</template>

<style scoped>
.rule-panel {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.rule-panel__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 600;
}

.rule-panel__hint,
.rule-panel__empty,
.rule-conditions__hint {
  font-size: 11px;
  color: var(--nw-text-disabled);
  line-height: 1.5;
}

.rule-panel__empty {
  padding: 10px;
  text-align: center;
}

.rule-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 7px 8px;
  background: #fbfcfd;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.rule-card__head {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
}

.rule-card__head .el-button {
  margin-left: auto;
}

.rule-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 5px 8px;
}

.rule-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.rule-item__hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}

.rule-item--wide {
  grid-column: 1 / -1;
}

.rule-item--check {
  justify-content: flex-end;
}

.rule-item--check :deep(.el-checkbox) {
  height: auto;
  align-items: flex-start;
}

.rule-item--check :deep(.el-checkbox__label) {
  white-space: normal;
  line-height: 1.35;
}

.rule-select {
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

.rule-select--el {
  width: 100%;
}

.rule-conditions,
.rule-reply {
  border-top: 1px dashed var(--nw-border);
  padding-top: 6px;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.rule-conditions__head {
  font-size: 12px;
  font-weight: 600;
}

.condition-card {
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  padding: 5px 6px;
  background: var(--nw-bg-surface);
}

.condition-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 5px 8px;
}

.condition-card__hint {
  padding: 4px 2px 0;
  font-size: 10px;
  line-height: 1.5;
  color: var(--nw-text-disabled);
}

.condition-card__actions {
  display: flex;
  justify-content: flex-end;
}

.rule-conditions__add {
  display: flex;
  gap: 5px;
}

.rule-conditions__add .rule-select,
.rule-conditions__add .rule-conditions__add-select {
  flex: 1;
  min-width: 0;
}

.rule-card__notice {
  padding: 6px;
  border-radius: 6px;
  background: #fdf3e7;
  color: #b45309;
  font-size: 11px;
  line-height: 1.5;
}

.rule-card__raw {
  margin: 4px 0 0;
  white-space: pre-wrap;
  font-family: Consolas, monospace;
  font-size: 11px;
}
</style>
