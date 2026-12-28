<script setup lang="ts">
/** 协议包列表。 */
import { ElButton, ElEmpty, ElScrollbar, ElTag } from "element-plus";
import type { PackSummary } from "../../types";

const props = defineProps<{
  packs: PackSummary[];
  selectedId: string | null;
  loading: boolean;
}>();

const emit = defineEmits<{
  (event: "select", packId: string): void;
  (event: "export", packId: string): void;
  (event: "delete", packId: string): void;
}>();

function isFictional(pack: PackSummary): boolean {
  return pack.metadata?.fictional === true;
}
</script>

<template>
  <section class="pack-list">
    <header class="pack-list__header">
      <span class="pack-list__title">协议包</span>
      <span class="pack-list__count">{{ packs.length }} 个</span>
    </header>
    <ElScrollbar class="pack-list__body">
      <ElEmpty
        v-if="!loading && packs.length === 0"
        description="暂无协议包，请导入 .nwpkg.json"
        :image-size="64"
      />
      <ul v-else class="pack-list__items">
        <li
          v-for="pack in packs"
          :key="pack.id"
          class="pack-item"
          :class="{ 'pack-item--active': pack.id === selectedId }"
          @click="emit('select', pack.id)"
        >
          <div class="pack-item__head">
            <span class="pack-item__name" :title="pack.name">{{ pack.name }}</span>
            <ElTag v-if="isFictional(pack)" size="small" type="warning">虚构</ElTag>
          </div>
          <div class="pack-item__meta">
            <span>{{ pack.id }} · v{{ pack.version }}</span>
            <span>{{ pack.protocol }}</span>
          </div>
          <div class="pack-item__counts">
            <span>布局 {{ pack.layoutCount }}</span>
            <span>模板 {{ pack.templateCount }}</span>
            <span>变量 {{ pack.variableCount }}</span>
            <span>规则 {{ pack.ruleCount }}</span>
          </div>
          <div class="pack-item__actions" @click.stop>
            <ElButton size="small" text type="primary" @click="emit('export', pack.id)">
              导出
            </ElButton>
            <ElButton size="small" text type="danger" @click="emit('delete', pack.id)">
              删除
            </ElButton>
          </div>
        </li>
      </ul>
    </ElScrollbar>
  </section>
</template>

<style scoped>
.pack-list {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  border-right: 1px solid var(--nw-border);
}

.pack-list__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 12px;
  border-bottom: 1px solid var(--nw-border);
}

.pack-list__title {
  font-weight: 600;
  font-size: 14px;
}

.pack-list__count {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.pack-list__body {
  flex: 1;
  min-height: 0;
}

.pack-list__items {
  list-style: none;
  margin: 0;
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.pack-item {
  border: 1px solid transparent;
  border-radius: 8px;
  padding: 8px 10px;
  cursor: pointer;
}

.pack-item:hover {
  background: #f3f6fb;
}

.pack-item--active {
  border-color: var(--nw-color-primary);
  background: #eff5fe;
}

.pack-item__head {
  display: flex;
  align-items: center;
  gap: 6px;
}

.pack-item__name {
  flex: 1;
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pack-item__meta {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  margin-top: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.pack-item__counts {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 4px;
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.pack-item__actions {
  display: flex;
  justify-content: flex-end;
  gap: 2px;
  margin-top: 2px;
}
</style>
