<script setup lang="ts">
/** 变量表单：名称、类型、值或默认值、自增起始 / 回绕、输入提示。 */
import { ElButton, ElInput, ElTag } from "element-plus";
import type { VariableKind } from "../../../types";
import {
  newWizardVariable,
  type WizardState,
  type WizardVariable,
} from "../../../wizard/model";
import {
  VARIABLE_KIND_OPTIONS,
  VARIABLE_SCOPE_OPTIONS,
} from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
}>();

function kindHint(variable: WizardVariable): string {
  return (
    VARIABLE_KIND_OPTIONS.find((option) => option.value === variable.kind)
      ?.hint ?? ""
  );
}

function addVariable(): void {
  props.state.variables.push(newWizardVariable());
}

function removeVariable(variable: WizardVariable): void {
  props.state.variables = props.state.variables.filter(
    (item) => item.uid !== variable.uid,
  );
}

function setKind(variable: WizardVariable, kind: VariableKind): void {
  variable.kind = kind;
}

function setInitial(variable: WizardVariable, value: string): void {
  const trimmed = value.trim();
  if (!trimmed) {
    variable.initial = null;
    return;
  }
  const parsed = Number(trimmed);
  variable.initial = Number.isFinite(parsed) ? parsed : null;
}

function setWrap(variable: WizardVariable, value: string): void {
  const trimmed = value.trim();
  if (!trimmed) {
    variable.wrap = null;
    return;
  }
  const parsed = Number(trimmed);
  variable.wrap = Number.isFinite(parsed) ? parsed : null;
}
</script>

<template>
  <section class="variable-panel">
    <header class="variable-panel__head">
      <span>变量（{{ state.variables.length }}）</span>
      <ElButton size="small" type="primary" plain @click="addVariable">
        添加变量
      </ElButton>
    </header>
    <div class="variable-panel__hint">
      模板中用「协议包变量」来源引用。取值方式选「每条连接填写」时，同一个协议包可由多条连接各填一份值，例如枪号。
    </div>

    <div v-if="state.variables.length === 0" class="variable-panel__empty">
      暂无变量。
    </div>

    <article
      v-for="(variable, index) in state.variables"
      :key="variable.uid"
      class="variable-card"
    >
      <div class="variable-card__head">
        <span>{{ variable.name || "未命名变量" }}</span>
        <ElTag v-if="variable.kind === 'AUTO_SEQ'" size="small" type="success">
          自增
        </ElTag>
        <ElTag
          v-else-if="variable.kind === 'CONNECTION'"
          size="small"
          type="warning"
        >
          每条连接填写
        </ElTag>
        <ElButton
          size="small"
          text
          type="danger"
          @click="removeVariable(variable)"
        >
          删除
        </ElButton>
      </div>
      <label class="variable-item">
        <span>名称</span>
        <ElInput
          :model-value="variable.name"
          size="small"
          :aria-label="`变量名称${index + 1}`"
          @update:model-value="(value: string) => (variable.name = value)"
        />
      </label>
      <label class="variable-item">
        <span>类型</span>
        <select
          class="variable-select"
          :aria-label="`变量类型${index + 1}`"
          :value="variable.kind"
          @change="(event: Event) => setKind(variable, (event.target as HTMLSelectElement).value as VariableKind)"
        >
          <option
            v-for="option in VARIABLE_KIND_OPTIONS"
            :key="option.value"
            :value="option.value"
          >
            {{ option.label }}
          </option>
        </select>
        <span class="variable-item__hint">{{ kindHint(variable) }}</span>
      </label>
      <label
        v-if="variable.kind === 'CONNECTION'"
        class="variable-item"
      >
        <span>适用端</span>
        <select
          class="variable-select"
          :aria-label="`变量适用端${index + 1}`"
          :value="variable.scope"
          @change="(event: Event) => (variable.scope = (event.target as HTMLSelectElement).value as WizardVariable['scope'])"
        >
          <option
            v-for="option in VARIABLE_SCOPE_OPTIONS"
            :key="option.value"
            :value="option.value"
          >
            {{ option.label }}
          </option>
        </select>
        <span class="variable-item__hint">
          {{
            VARIABLE_SCOPE_OPTIONS.find((option) => option.value === variable.scope)
              ?.hint ?? ""
          }}
        </span>
      </label>
      <label
        v-if="variable.kind === 'CONNECTION'"
        class="variable-item"
      >
        <span>中文名（可选）</span>
        <ElInput
          :model-value="variable.nameZh"
          size="small"
          placeholder="例如：枪号"
          title="连接对话框与连接列表里显示的名字；留空显示英文名。"
          :aria-label="`变量中文名${index + 1}`"
          @update:model-value="(value: string) => (variable.nameZh = value)"
        />
      </label>
      <label
        v-if="variable.kind === 'CONNECTION'"
        class="variable-item"
      >
        <span>填写说明（可选）</span>
        <ElInput
          :model-value="variable.description"
          size="small"
          placeholder="告诉填写的人这个值从哪里来"
          :aria-label="`变量说明${index + 1}`"
          @update:model-value="(value: string) => (variable.description = value)"
        />
      </label>
      <label v-if="variable.kind !== 'AUTO_SEQ'" class="variable-item">
        <span>{{
          variable.kind === "CONSTANT"
            ? "固定值"
            : variable.kind === "CONNECTION"
              ? "包默认值（可选）"
              : "默认值（可选）"
        }}</span>
        <ElInput
          :model-value="variable.valueText"
          size="small"
          :placeholder="
            variable.kind === 'CONSTANT'
              ? '每次发送都用这个值'
              : variable.kind === 'CONNECTION'
                ? '留空表示每条连接都必须填写'
                : '留空表示每次发送前必须填写'
          "
          :title="
            variable.kind === 'CONNECTION'
              ? '连接没填时使用这个默认值；留空就是必填。'
              : '模板里引用这个变量时写入的值；常量必须填写，否则保存校验不通过。'
          "
          :aria-label="`变量值${index + 1}`"
          @update:model-value="(value: string) => (variable.valueText = value)"
        />
      </label>
      <div v-if="variable.kind === 'AUTO_SEQ'" class="variable-grid">
        <label class="variable-item">
          <span>自增起始</span>
          <ElInput
            :model-value="variable.initial === null ? '' : String(variable.initial)"
            size="small"
            placeholder="例如 1"
            title="第一个序号值；必须是整数。"
            :aria-label="`自增起始${index + 1}`"
            @update:model-value="(value: string) => setInitial(variable, value)"
          />
        </label>
        <label class="variable-item">
          <span>回绕上限（可选）</span>
          <ElInput
            :model-value="variable.wrap === null ? '' : String(variable.wrap)"
            size="small"
            placeholder="例如 65535"
            title="序号超过这个值后回到起始值；留空表示不主动回绕。"
            :aria-label="`自增回绕${index + 1}`"
            @update:model-value="(value: string) => setWrap(variable, value)"
          />
        </label>
      </div>
      <label v-if="variable.kind === 'INPUT'" class="variable-item">
        <span>输入提示</span>
        <ElInput
          :model-value="variable.prompt ?? ''"
          size="small"
          :aria-label="`输入提示${index + 1}`"
          @update:model-value="(value: string) => (variable.prompt = value || null)"
        />
      </label>
    </article>
  </section>
</template>

<style scoped>
.variable-panel {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.variable-panel__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 600;
}

.variable-panel__hint,
.variable-panel__empty {
  font-size: 11px;
  color: var(--nw-text-disabled);
  line-height: 1.5;
}

.variable-panel__empty {
  padding: 10px;
  text-align: center;
}

.variable-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 7px 8px;
  background: #fbfcfd;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 6px 8px;
  align-items: start;
}

.variable-card__head {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
}

.variable-card__head .el-button {
  margin-left: auto;
}

.variable-grid {
  grid-column: 1 / -1;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 6px;
}

.variable-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.variable-select {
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

.variable-item__hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}
</style>
