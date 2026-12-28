<script setup lang="ts">
/** 字段表：展示 ParsedField 全部列，点击行联动 HEX 高亮。 */
import { computed } from "vue";
import { ElMessage } from "element-plus";
import type { ParsedField } from "../types";
import { copyText } from "../utils/clipboard";

const props = withDefaults(
  defineProps<{
    fields: ParsedField[];
    activeField?: ParsedField | null;
  }>(),
  { activeField: null },
);

const emit = defineEmits<{
  (event: "select", field: ParsedField): void;
}>();

interface Row {
  field: ParsedField;
  depth: number;
  key: string;
}

function flatten(
  list: ParsedField[],
  depth: number,
  prefix: string,
  rows: Row[],
): void {
  list.forEach((field, index) => {
    const key = `${prefix}${index}`;
    rows.push({ field, depth, key });
    if (field.children.length > 0) {
      flatten(field.children, depth + 1, `${key}-`, rows);
    }
  });
}

const rows = computed<Row[]>(() => {
  const result: Row[] = [];
  flatten(props.fields, 0, "", result);
  return result;
});

function isActive(field: ParsedField, identityMatched: boolean): boolean {
  const active = props.activeField;
  if (!active) {
    return false;
  }
  if (active === field) {
    return true;
  }
  if (identityMatched) {
    return false;
  }
  return (
    active.name === field.name &&
    active.offset === field.offset &&
    active.length === field.length
  );
}

const hasIdentityMatch = computed(() =>
  props.activeField
    ? rows.value.some((row) => row.field === props.activeField)
    : false,
);

function hexText(text: string): string {
  if (!text) {
    return "—";
  }
  return text.length > 32 ? `${text.slice(0, 32)}…` : text;
}

/** 点击 HEX 单元格复制该字段原始字节；不触发行选中。 */
async function copyFieldHex(field: ParsedField): Promise<void> {
  if (!field.rawHex) {
    return;
  }
  const ok = await copyText(field.rawHex);
  if (ok) {
    ElMessage.success(`已复制「${field.nameZh || field.name}」的 HEX`);
  } else {
    ElMessage.error("复制失败，请手动选择复制");
  }
}
</script>

<template>
  <div class="field-table">
    <div v-if="rows.length === 0" class="field-table__empty">无拆解字段</div>
    <table v-else class="field-table__table">
      <thead>
        <tr>
          <th class="col-index">#</th>
          <th class="col-name">字段</th>
          <th class="col-offset">偏移</th>
          <th class="col-length">长度</th>
          <th class="col-hex">原始 HEX</th>
          <th class="col-display">解析值</th>
          <th class="col-enum">枚举</th>
          <th class="col-desc">说明 / 错误</th>
          <th class="col-status">状态</th>
        </tr>
      </thead>
      <tbody>
        <tr
          v-for="row in rows"
          :key="row.key"
          class="field-table__row"
          :class="{
            'field-table__row--active': isActive(row.field, hasIdentityMatch),
            'field-table__row--failed': row.field.status === 'FAILED',
          }"
          @click="emit('select', row.field)"
        >
          <td class="col-index">{{ row.field.index }}</td>
          <td class="col-name">
            <span :style="{ paddingLeft: `${row.depth * 14}px` }">
              <span class="field-name">{{ row.field.nameZh || row.field.name }}</span>
              <span v-if="row.field.nameZh" class="field-code">{{ row.field.name }}</span>
            </span>
          </td>
          <td class="col-offset">{{ row.field.offset }}</td>
          <td class="col-length">{{ row.field.length }}</td>
          <td
            class="col-hex field-table__hex-copy"
            :title="`${row.field.rawHex || '（空）'}（点击复制该字段 HEX）`"
            @click.stop="copyFieldHex(row.field)"
          >
            {{ hexText(row.field.rawHex) }}
          </td>
          <td class="col-display" :title="row.field.display">
            {{ row.field.display || "—" }}
            <span v-if="row.field.unit" class="field-unit">{{ row.field.unit }}</span>
          </td>
          <td class="col-enum">{{ row.field.enumLabel ?? "—" }}</td>
          <td class="col-desc">
            <span v-if="row.field.description">{{ row.field.description }}</span>
            <span v-if="row.field.error" class="field-error">{{ row.field.error }}</span>
            <span v-if="!row.field.description && !row.field.error">—</span>
          </td>
          <td class="col-status">
            <span
              class="field-status"
              :class="row.field.status === 'OK' ? 'field-status--ok' : 'field-status--failed'"
              :title="row.field.error ?? undefined"
            >
              {{ row.field.status === "OK" ? "正常" : "失败" }}
            </span>
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>

<style scoped>
.field-table {
  flex: none;
  max-width: 100%;
  min-width: 0;
  overflow-x: auto;
  overflow-y: hidden;
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  background: var(--nw-bg-surface);
  font-size: 12px;
}

.field-table__empty {
  padding: 12px;
  text-align: center;
  color: var(--nw-text-disabled);
}

.field-table__table {
  width: 100%;
  border-collapse: collapse;
  min-width: 760px;
}

.field-table__table th,
.field-table__table td {
  padding: 5px 8px;
  border-bottom: 1px solid #eef1f5;
  text-align: left;
  vertical-align: top;
}

.field-table__table th {
  position: sticky;
  top: 0;
  background: #f7f9fc;
  color: var(--nw-text-secondary);
  font-weight: 600;
  white-space: nowrap;
  z-index: 1;
}

.field-table__row {
  cursor: pointer;
}

.field-table__row:hover {
  background: #f3f6fb;
}

.field-table__row--active {
  background: #eff5fe;
  box-shadow: inset 3px 0 0 var(--nw-color-primary);
}

.field-table__row--failed {
  background: #fff7f7;
}

.field-name {
  font-weight: 500;
  color: var(--nw-text-primary);
}

.field-code {
  margin-left: 6px;
  color: var(--nw-text-disabled);
  font-family: Consolas, monospace;
}

.field-unit {
  margin-left: 4px;
  color: var(--nw-text-secondary);
}

.field-error {
  display: block;
  color: var(--nw-color-danger);
}

.field-status {
  display: inline-block;
  padding: 0 6px;
  border-radius: 8px;
  font-size: 11px;
  line-height: 18px;
  white-space: nowrap;
}

.field-status--ok {
  color: #15803d;
  background: #dcfce7;
}

.field-status--failed {
  color: #b91c1c;
  background: #fee2e2;
}

.col-index {
  width: 38px;
}

.col-name {
  min-width: 150px;
}

.col-offset,
.col-length {
  width: 56px;
  font-family: Consolas, monospace;
}

.col-hex {
  min-width: 120px;
  font-family: Consolas, monospace;
  word-break: break-all;
}

.field-table__hex-copy {
  cursor: copy;
}

.field-table__hex-copy:hover {
  color: var(--nw-color-primary);
  text-decoration: underline;
}

.col-display {
  min-width: 110px;
}

.col-enum {
  min-width: 80px;
}

.col-desc {
  min-width: 140px;
  color: var(--nw-text-secondary);
}

.col-status {
  width: 60px;
}
</style>
