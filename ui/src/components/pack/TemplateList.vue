<script setup lang="ts">
/** 发送模板列表编辑器。 */
import { ref, watch } from "vue";
import { ElButton, ElInput, ElOption, ElSelect } from "element-plus";
import type { Layout, Template } from "../../types";

const props = defineProps<{
  templates: Template[];
  layouts: Layout[];
}>();

const texts = ref<string[]>([]);
const errors = ref<Record<number, string>>({});

function syncTexts(): void {
  texts.value = props.templates.map((template) =>
    JSON.stringify(template.values ?? {}, null, 2),
  );
  errors.value = {};
}

watch(
  () => props.templates,
  () => syncTexts(),
  { immediate: true },
);

watch(
  () => props.templates.length,
  () => syncTexts(),
);

function addTemplate(): void {
  props.templates.push({
    id: `template_${props.templates.length + 1}`,
    name: "新模板",
    layoutId: props.layouts[0]?.id ?? "",
    values: {},
  });
}

function removeTemplate(index: number): void {
  props.templates.splice(index, 1);
}

function commitValues(index: number, text: string): void {
  texts.value[index] = text;
  const nextErrors = { ...errors.value };
  delete nextErrors[index];
  const template = props.templates[index];
  const trimmed = text.trim();
  if (!template) {
    errors.value = nextErrors;
    return;
  }
  if (!trimmed) {
    template.values = {};
    errors.value = nextErrors;
    return;
  }
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      throw new Error("必须是 JSON 对象");
    }
    template.values = parsed as Record<string, unknown>;
  } catch (error) {
    nextErrors[index] = `取值 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
  errors.value = nextErrors;
}
</script>

<template>
  <div class="template-list">
    <div class="template-list__toolbar">
      <span class="template-list__title">发送模板（{{ templates.length }}）</span>
      <ElButton size="small" @click="addTemplate">添加模板</ElButton>
    </div>

    <div v-if="templates.length === 0" class="template-list__empty">
      暂无模板。
    </div>

    <div
      v-for="(template, index) in templates"
      :key="index"
      class="template-card"
    >
      <div class="template-card__grid">
        <label class="template-item">
          <span>模板 ID</span>
          <ElInput
            :model-value="template.id"
            size="small"
            @update:model-value="(value: string) => (template.id = value)"
          />
        </label>
        <label class="template-item">
          <span>模板名称</span>
          <ElInput
            :model-value="template.name"
            size="small"
            @update:model-value="(value: string) => (template.name = value)"
          />
        </label>
        <label class="template-item">
          <span>关联布局</span>
          <ElSelect
            :model-value="template.layoutId"
            size="small"
            placeholder="选择布局"
            @update:model-value="(value: string) => (template.layoutId = value)"
          >
            <ElOption
              v-for="layout in layouts"
              :key="layout.id"
              :label="`${layout.name || layout.id}`"
              :value="layout.id"
            />
          </ElSelect>
        </label>
        <label class="template-item template-item--wide">
          <span>预置取值（JSON 对象）</span>
          <ElInput
            v-model="texts[index]"
            type="textarea"
            :rows="3"
            size="small"
            @change="(value: string) => commitValues(index, value)"
          />
        </label>
      </div>
      <div v-if="errors[index]" class="template-card__error">{{ errors[index] }}</div>
      <div class="template-card__actions">
        <ElButton size="small" text type="danger" @click="removeTemplate(index)">
          删除模板
        </ElButton>
      </div>
    </div>
  </div>
</template>

<style scoped>
.template-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.template-list__toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.template-list__title {
  font-size: 13px;
  font-weight: 600;
}

.template-list__empty {
  padding: 12px;
  text-align: center;
  color: var(--nw-text-disabled);
  font-size: 12px;
}

.template-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 8px;
  background: var(--nw-bg-surface);
}

.template-card__grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
  gap: 6px 10px;
}

.template-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.template-item--wide {
  grid-column: 1 / -1;
}

.template-card__error {
  margin-top: 4px;
  color: var(--nw-color-danger);
  font-size: 12px;
}

.template-card__actions {
  display: flex;
  justify-content: flex-end;
}
</style>
