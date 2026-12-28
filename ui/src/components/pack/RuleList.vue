<script setup lang="ts">
/** 规则列表编辑器：选择、添加、删除与单条规则编辑。 */
import { computed, ref, watch } from "vue";
import { ElButton, ElOption, ElSelect } from "element-plus";
import RuleEditor from "./RuleEditor.vue";
import type { Rule, Template } from "../../types";

const props = defineProps<{
  rules: Rule[];
  templates: Template[];
}>();

const selectedIndex = ref(0);

const selected = computed<Rule | null>(() => props.rules[selectedIndex.value] ?? null);

watch(
  () => props.rules.length,
  (length) => {
    if (length === 0) {
      selectedIndex.value = 0;
    } else if (selectedIndex.value >= length) {
      selectedIndex.value = length - 1;
    }
  },
  { immediate: true },
);

function addRule(): void {
  props.rules.push({
    id: `rule_${props.rules.length + 1}`,
    name: "新规则",
    enabled: true,
    priority: 10,
    stopOnMatch: false,
    matcher: { all: [] },
    reply: {
      mode: "HEX",
      content: null,
      templateId: null,
      values: null,
      target: "SOURCE",
      delayMs: 0,
    },
  });
  selectedIndex.value = props.rules.length - 1;
}

function removeRule(): void {
  if (!selected.value) {
    return;
  }
  props.rules.splice(selectedIndex.value, 1);
  if (selectedIndex.value >= props.rules.length) {
    selectedIndex.value = Math.max(0, props.rules.length - 1);
  }
}
</script>

<template>
  <div class="rule-list">
    <div class="rule-list__toolbar">
      <ElSelect v-model="selectedIndex" size="small" class="rule-select">
        <ElOption
          v-for="(rule, index) in rules"
          :key="rule.id || index"
          :label="`${rule.name || rule.id || '未命名规则'}（P${rule.priority}）`"
          :value="index"
        />
      </ElSelect>
      <ElButton size="small" @click="addRule">添加规则</ElButton>
      <ElButton size="small" type="danger" text :disabled="!selected" @click="removeRule">
        删除规则
      </ElButton>
    </div>

    <div v-if="!selected" class="rule-list__empty">暂无规则，点击「添加规则」。</div>
    <RuleEditor v-else :rule="selected" :templates="templates" />
  </div>
</template>

<style scoped>
.rule-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.rule-list__toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.rule-select {
  width: 280px;
}

.rule-list__empty {
  padding: 12px;
  text-align: center;
  color: var(--nw-text-disabled);
  font-size: 12px;
}
</style>
