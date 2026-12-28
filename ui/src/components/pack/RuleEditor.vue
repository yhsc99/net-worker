<script setup lang="ts">
/** 规则编辑器：基础信息、条件树（表单 / JSON）与回复动作。 */
import { computed, ref, watch } from "vue";
import {
  ElButton,
  ElCheckbox,
  ElInput,
  ElInputNumber,
  ElOption,
  ElSelect,
} from "element-plus";
import type {
  Condition,
  ConditionNode,
  ConditionOperator,
  ConditionType,
  Endian,
  ReplyTarget,
  Rule,
  SendMode,
  Template,
} from "../../types";
import {
  CONDITION_OPERATOR_OPTIONS,
  CONDITION_TYPE_OPTIONS,
  ENDIAN_OPTIONS,
  MATCHER_MODE_OPTIONS,
  REPLY_TARGET_OPTIONS,
  SEND_MODE_OPTIONS,
} from "../../wizard/options";

const props = defineProps<{
  rule: Rule;
  templates: Template[];
}>();

type MatcherMode = "ALL" | "ANY" | "LEAF" | "NOT";

const mode = ref<MatcherMode>("ALL");
const advanced = ref(false);
const matcherJson = ref("");
const matcherError = ref("");
const replyValuesText = ref("{}");
const replyValuesError = ref("");

function emptyCondition(): Condition {
  return {
    type: "PREFIX_HEX",
    operator: "EQ",
    value: "",
    offset: null,
    bytes: null,
    endian: null,
    mask: null,
    min: null,
    max: null,
    pattern: null,
    checksum: null,
  };
}

function leafChildren(node: ConditionNode): Condition[] | null {
  if ("leaf" in node) {
    return [node.leaf];
  }
  const list = "all" in node ? node.all : "any" in node ? node.any : null;
  if (!list) {
    return null;
  }
  const conditions: Condition[] = [];
  for (const child of list) {
    if (!("leaf" in child)) {
      return null;
    }
    conditions.push(child.leaf);
  }
  return conditions;
}

const conditions = computed<Condition[] | null>(() => {
  const node = props.rule.matcher;
  if ("leaf" in node) {
    return [node.leaf];
  }
  return leafChildren(node);
});

const supportsForm = computed(
  () =>
    "leaf" in props.rule.matcher ||
    "all" in props.rule.matcher ||
    "any" in props.rule.matcher,
);

function detect(): void {
  const node = props.rule.matcher;
  if ("leaf" in node) {
    mode.value = "LEAF";
    advanced.value = false;
  } else if ("all" in node) {
    mode.value = "ALL";
    advanced.value = leafChildren(node) === null;
  } else if ("any" in node) {
    mode.value = "ANY";
    advanced.value = leafChildren(node) === null;
  } else {
    mode.value = "NOT";
    advanced.value = true;
  }
  matcherJson.value = JSON.stringify(node, null, 2);
  matcherError.value = "";
  replyValuesText.value = JSON.stringify(props.rule.reply.values ?? {}, null, 2);
  replyValuesError.value = "";
}

watch(() => props.rule, detect, { immediate: true });

function setMode(next: MatcherMode): void {
  mode.value = next;
  const current = conditions.value ?? [emptyCondition()];
  if (next === "LEAF") {
    props.rule.matcher = { leaf: current[0] ?? emptyCondition() };
  } else if (next === "ALL" || next === "ANY") {
    const leaves = current.map(
      (condition): ConditionNode => ({ leaf: condition }),
    );
    props.rule.matcher = next === "ALL" ? { all: leaves } : { any: leaves };
  } else {
    props.rule.matcher = {
      not: { all: current.map((condition) => ({ leaf: condition })) },
    };
    advanced.value = true;
  }
  matcherJson.value = JSON.stringify(props.rule.matcher, null, 2);
}

function addCondition(): void {
  const node = props.rule.matcher;
  const leaf: ConditionNode = { leaf: emptyCondition() };
  if ("all" in node) {
    node.all.push(leaf);
  } else if ("any" in node) {
    node.any.push(leaf);
  }
}

function removeCondition(index: number): void {
  const node = props.rule.matcher;
  if ("all" in node) {
    node.all.splice(index, 1);
  } else if ("any" in node) {
    node.any.splice(index, 1);
  }
}

function commitMatcherJson(text: string): void {
  matcherJson.value = text;
  matcherError.value = "";
  try {
    const parsed = JSON.parse(text) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      throw new Error("必须是条件树对象");
    }
    const node = parsed as Record<string, unknown>;
    if (!("all" in node) && !("any" in node) && !("not" in node) && !("leaf" in node)) {
      throw new Error("必须包含 all / any / not / leaf 之一");
    }
    props.rule.matcher = parsed as ConditionNode;
  } catch (error) {
    matcherError.value = `条件树 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

function enableAdvanced(value: boolean | string | number): void {
  advanced.value = Boolean(value);
  if (advanced.value) {
    matcherJson.value = JSON.stringify(props.rule.matcher, null, 2);
    matcherError.value = "";
  } else if (!supportsForm.value) {
    advanced.value = true;
    matcherError.value = "该条件树包含嵌套结构，请使用 JSON 编辑。";
  }
}

function scalarText(value: unknown): string {
  if (value === undefined || value === null) {
    return "";
  }
  if (typeof value === "string") {
    return value;
  }
  return JSON.stringify(value);
}

function parseScalar(text: string): unknown {
  const trimmed = text.trim();
  if (!trimmed) {
    return null;
  }
  try {
    return JSON.parse(trimmed);
  } catch {
    return text;
  }
}

function setEndian(condition: Condition, value: string): void {
  condition.endian = value === "" ? null : (value as Endian);
}

function nullableString(value: string): string | null {
  return value.trim() ? value : null;
}

function selectReplyTemplate(value: string): void {
  props.rule.reply.templateId = value || null;
  if (value) {
    props.rule.reply.content = null;
  }
}

function updateReplyContent(value: string): void {
  props.rule.reply.content = value;
  if (value) {
    props.rule.reply.templateId = null;
  }
}

function commitReplyValues(text: string): void {
  replyValuesText.value = text;
  replyValuesError.value = "";
  const trimmed = text.trim();
  if (!trimmed) {
    props.rule.reply.values = null;
    return;
  }
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      throw new Error("必须是 JSON 对象");
    }
    props.rule.reply.values = parsed as Record<string, unknown>;
  } catch (error) {
    replyValuesError.value = `模板取值 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}
</script>

<template>
  <div class="rule-editor">
    <div class="rule-grid">
      <label class="rule-item">
        <span>规则 ID</span>
        <ElInput
          :model-value="rule.id"
          size="small"
          @update:model-value="(value: string) => (rule.id = value)"
        />
      </label>
      <label class="rule-item">
        <span>规则名称</span>
        <ElInput
          :model-value="rule.name"
          size="small"
          @update:model-value="(value: string) => (rule.name = value)"
        />
      </label>
      <label class="rule-item">
        <span>优先级（升序）</span>
        <ElInputNumber
          :model-value="rule.priority"
          size="small"
          controls-position="right"
          @update:model-value="(value: number | undefined) => (rule.priority = value ?? 0)"
        />
      </label>
      <label class="rule-item rule-item--check">
        <ElCheckbox
          :model-value="rule.enabled"
          @update:model-value="(value: boolean | string | number) => (rule.enabled = Boolean(value))"
        >
          启用
        </ElCheckbox>
      </label>
      <label class="rule-item rule-item--check">
        <ElCheckbox
          :model-value="rule.stopOnMatch"
          @update:model-value="(value: boolean | string | number) => (rule.stopOnMatch = Boolean(value))"
        >
          命中后停止后续规则
        </ElCheckbox>
      </label>
    </div>

    <div class="rule-section">
      <div class="rule-section__head">
        <span>匹配条件</span>
        <div class="rule-section__actions">
          <ElSelect
            :model-value="mode"
            size="small"
            class="mode-select"
            @update:model-value="(value: string) => setMode(value as MatcherMode)"
          >
            <ElOption
              v-for="option in MATCHER_MODE_OPTIONS"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
          <ElCheckbox
            :model-value="advanced"
            @update:model-value="enableAdvanced"
          >
            高级 JSON
          </ElCheckbox>
        </div>
      </div>

      <template v-if="advanced">
        <ElInput
          v-model="matcherJson"
          type="textarea"
          :rows="8"
          size="small"
          @change="commitMatcherJson"
        />
        <div v-if="matcherError" class="rule-error">{{ matcherError }}</div>
        <div class="rule-hint">
          条件树结构：{"all":[...]} / {"any":[...]} / {"not":{...}} / {"leaf":{...}}。
        </div>
      </template>

      <template v-else-if="conditions">
        <div v-if="mode !== 'LEAF'" class="rule-section__actions">
          <ElButton size="small" @click="addCondition">添加条件</ElButton>
        </div>
        <div
          v-for="(condition, index) in conditions"
          :key="index"
          class="condition-card"
        >
          <div class="condition-grid">
            <label class="rule-item">
              <span>条件类型</span>
              <ElSelect
                :model-value="condition.type"
                size="small"
                @update:model-value="(value: ConditionType) => (condition.type = value)"
              >
                <ElOption
                  v-for="option in CONDITION_TYPE_OPTIONS"
                  :key="option.value"
                  :label="option.label"
                  :value="option.value"
                />
              </ElSelect>
            </label>
            <label v-if="mode !== 'LEAF'" class="rule-item">
              <span>运算符</span>
              <ElSelect
                :model-value="condition.operator ?? ''"
                size="small"
                @update:model-value="(value: string) => (condition.operator = value === '' ? null : (value as ConditionOperator))"
              >
                <ElOption label="不限" value="" />
                <ElOption
                  v-for="option in CONDITION_OPERATOR_OPTIONS"
                  :key="option.value"
                  :label="option.label"
                  :value="option.value"
                />
              </ElSelect>
            </label>
            <label class="rule-item">
              <span>比较值 / HEX / 正则</span>
              <ElInput
                :model-value="scalarText(condition.value)"
                size="small"
                @change="(value: string) => (condition.value = parseScalar(value))"
              />
            </label>
            <label class="rule-item">
              <span>偏移</span>
              <ElInputNumber
                :model-value="condition.offset ?? undefined"
                :min="0"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (condition.offset = value ?? null)"
              />
            </label>
            <label class="rule-item">
              <span>字节数</span>
              <ElInputNumber
                :model-value="condition.bytes ?? undefined"
                :min="1"
                :max="8"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (condition.bytes = value ?? null)"
              />
            </label>
            <label class="rule-item">
              <span>字节序</span>
              <ElSelect
                :model-value="condition.endian ?? ''"
                size="small"
                @update:model-value="(value: string) => setEndian(condition, value)"
              >
                <ElOption label="不限" value="" />
                <ElOption
                  v-for="option in ENDIAN_OPTIONS"
                  :key="option.value"
                  :label="option.label"
                  :value="option.value"
                />
              </ElSelect>
            </label>
            <label class="rule-item">
              <span>掩码</span>
              <ElInputNumber
                :model-value="condition.mask ?? undefined"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (condition.mask = value ?? null)"
              />
            </label>
            <label class="rule-item">
              <span>长度下限</span>
              <ElInputNumber
                :model-value="condition.min ?? undefined"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (condition.min = value ?? null)"
              />
            </label>
            <label class="rule-item">
              <span>长度上限</span>
              <ElInputNumber
                :model-value="condition.max ?? undefined"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (condition.max = value ?? null)"
              />
            </label>
            <label class="rule-item">
              <span>正则</span>
              <ElInput
                :model-value="condition.pattern ?? ''"
                size="small"
                @update:model-value="(value: string) => (condition.pattern = nullableString(value))"
              />
            </label>
            <label class="rule-item">
              <span>校验名称</span>
              <ElInput
                :model-value="condition.checksum ?? ''"
                size="small"
                @update:model-value="(value: string) => (condition.checksum = nullableString(value))"
              />
            </label>
          </div>
          <div v-if="mode !== 'LEAF'" class="condition-card__actions">
            <ElButton size="small" text type="danger" @click="removeCondition(index)">
              删除条件
            </ElButton>
          </div>
        </div>
      </template>
      <div v-else class="rule-hint">
        当前条件树包含嵌套结构，请切换到「高级 JSON」编辑。
      </div>
    </div>

    <div class="rule-section">
      <div class="rule-section__head">
        <span>回复动作</span>
      </div>
      <div class="rule-grid">
        <label class="rule-item">
          <span>内容编码</span>
          <ElSelect
            :model-value="rule.reply.mode"
            size="small"
            @update:model-value="(value: SendMode) => (rule.reply.mode = value)"
          >
            <ElOption
              v-for="option in SEND_MODE_OPTIONS"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
        </label>
        <label class="rule-item">
          <span>回复目标</span>
          <ElSelect
            :model-value="rule.reply.target"
            size="small"
            @update:model-value="(value: ReplyTarget) => (rule.reply.target = value)"
          >
            <ElOption
              v-for="option in REPLY_TARGET_OPTIONS"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
        </label>
        <label class="rule-item">
          <span>延迟（毫秒）</span>
          <ElInputNumber
            :model-value="rule.reply.delayMs"
            :min="0"
            size="small"
            controls-position="right"
            @update:model-value="(value: number | undefined) => (rule.reply.delayMs = value ?? 0)"
          />
        </label>
        <label class="rule-item">
          <span>模板（与内容二选一）</span>
          <ElSelect
            :model-value="rule.reply.templateId ?? ''"
            size="small"
            clearable
            @update:model-value="(value: string) => selectReplyTemplate(value)"
          >
            <ElOption label="不使用模板" value="" />
            <ElOption
              v-for="template in templates"
              :key="template.id"
              :label="template.name"
              :value="template.id"
            />
          </ElSelect>
        </label>
        <label class="rule-item rule-item--wide">
          <span>回复内容（可含变量与校验占位符）</span>
          <ElInput
            :model-value="rule.reply.content ?? ''"
            type="textarea"
            :rows="2"
            size="small"
            @update:model-value="updateReplyContent"
          />
        </label>
        <label v-if="rule.reply.templateId" class="rule-item rule-item--wide">
          <span>模板取值（JSON 对象）</span>
          <ElInput
            v-model="replyValuesText"
            type="textarea"
            :rows="3"
            size="small"
            @change="commitReplyValues"
          />
        </label>
      </div>
      <div v-if="replyValuesError" class="rule-error">{{ replyValuesError }}</div>
      <div class="rule-hint">
        回复内容与模板二选一；同时填写时后端会拒绝该规则。
      </div>
    </div>
  </div>
</template>

<style scoped>
.rule-editor {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.rule-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
  gap: 6px 10px;
}

.rule-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.rule-item--wide {
  grid-column: 1 / -1;
}

.rule-item--check {
  justify-content: flex-end;
}

.rule-section {
  border-top: 1px dashed var(--nw-border);
  padding-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rule-section__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
  font-size: 13px;
  font-weight: 600;
}

.rule-section__actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.mode-select {
  width: 170px;
}

.condition-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 8px;
  background: #fbfcfd;
}

.condition-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
  gap: 6px 10px;
}

.condition-card__actions {
  display: flex;
  justify-content: flex-end;
}

.rule-error {
  color: var(--nw-color-danger);
  font-size: 12px;
}

.rule-hint {
  font-size: 12px;
  color: var(--nw-text-disabled);
  word-break: break-all;
}
</style>
