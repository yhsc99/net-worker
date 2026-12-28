<script setup lang="ts">
/** 命令清单：命令码、名称、方向、说明与关联请求命令。 */
import { ElButton, ElInput, ElInputNumber, ElOption, ElSelect } from "element-plus";
import { computed, nextTick, reactive, ref, watch } from "vue";
import type { CommandExtractor, Direction } from "../../../types";
import { commandCodeError, parseCommandCode } from "../../../wizard/derive";
import {
  addCommandWithLayout,
  isRangeVariantGroup,
  removeCommand,
  setCommandCode,
  type WizardCommand,
  type WizardLayout,
  type WizardState,
} from "../../../wizard/model";
import { DIRECTION_OPTIONS } from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
  extractor: CommandExtractor | null;
  selectedUid: string | null;
}>();

const emit = defineEmits<{
  (event: "select", uid: string): void;
  (event: "select-layout", uid: string): void;
}>();

const filter = ref("");
const codeDrafts = reactive<Record<string, string>>({});
const commandList = ref<HTMLElement | null>(null);

const visibleCommands = computed(() => {
  const needle = filter.value.trim().toLowerCase();
  if (!needle) {
    return props.state.commands;
  }
  return props.state.commands.filter((command) =>
    [command.code, command.nameZh, command.nameEn ?? ""]
      .join(" ")
      .toLowerCase()
      .includes(needle),
  );
});

const layoutsByCommand = computed(() => {
  const map = new Map<string, WizardLayout[]>();
  for (const layout of props.state.layouts) {
    if (!layout.commandCode) {
      continue;
    }
    const list = map.get(layout.commandCode) ?? [];
    list.push(layout);
    map.set(layout.commandCode, list);
  }
  return map;
});

function layoutsOf(command: WizardCommand) {
  return command.code ? (layoutsByCommand.value.get(command.code) ?? []) : [];
}

function commitCode(command: WizardCommand, raw: string): void {
  const parsed = parseCommandCode(raw);
  if (parsed.error) {
    return;
  }
  delete codeDrafts[command.uid];
  setCommandCode(props.state, command, parsed.code ?? "");
}

function onCodeInput(command: WizardCommand, value: string): void {
  codeDrafts[command.uid] = value;
}

function commitCodeDraft(command: WizardCommand): void {
  const raw = codeDrafts[command.uid] ?? command.code;
  commitCode(command, raw);
}

function errorOf(command: WizardCommand): string | null {
  return commandCodeError(props.state.commands, command, props.extractor);
}

async function scrollCommandToTop(uid: string | null): Promise<void> {
  if (!uid) {
    return;
  }
  await nextTick();
  const container = commandList.value;
  if (!container) {
    return;
  }
  const row = Array.from(
    container.querySelectorAll<HTMLElement>("[data-command-uid]"),
  ).find((element) => element.dataset.commandUid === uid);
  if (!row) {
    return;
  }
  const containerRect = container.getBoundingClientRect();
  const rowRect = row.getBoundingClientRect();
  container.scrollTo({
    top: Math.max(0, container.scrollTop + rowRect.top - containerRect.top),
    behavior: "auto",
  });
}

function onSelectCommand(command: WizardCommand): void {
  emit("select", command.uid);
  void scrollCommandToTop(command.uid);
}

watch(
  () => props.selectedUid,
  (uid) => {
    void scrollCommandToTop(uid);
  },
);

function onAdd(): void {
  filter.value = "";
  const { command } = addCommandWithLayout(props.state);
  emit("select", command.uid);
}

function onRemove(command: WizardCommand): void {
  removeCommand(props.state, command);
  if (props.selectedUid === command.uid) {
    emit("select", props.state.commands[0]?.uid ?? "");
  }
}

function setDirection(command: WizardCommand, value: string): void {
  command.direction = value === "" ? null : (value as Direction);
}

function setLink(command: WizardCommand, value: string): void {
  command.linkCode = value || null;
}

function rangeGroup(command: WizardCommand): boolean {
  return isRangeVariantGroup(layoutsOf(command));
}

function directionLabel(direction: Direction | null): string {
  return (
    DIRECTION_OPTIONS.find((option) => option.value === (direction ?? ""))
      ?.label ?? "不限"
  );
}

function layoutStatus(command: WizardCommand): string {
  const layouts = layoutsOf(command);
  if (layouts.length === 0) {
    return "无字段表";
  }
  if (layouts.length === 1) {
    return "1 张字段表";
  }
  return rangeGroup(command)
    ? `${layouts.length} 张变体`
    : `${layouts.length} 张只读布局`;
}

function setRangeMin(layout: WizardLayout, value: number | undefined): void {
  layout.matcher = { ...layout.matcher, lengthMin: value ?? null };
}

function setRangeMax(layout: WizardLayout, value: number | undefined): void {
  layout.matcher = { ...layout.matcher, lengthMax: value ?? null };
}

function onSelectLayout(command: WizardCommand, layout: WizardLayout): void {
  emit("select", command.uid);
  emit("select-layout", layout.uid);
}
</script>

<template>
  <section class="command-table">
    <header class="command-table__head">
      <span>命令清单（{{ state.commands.length }}）</span>
      <ElButton size="small" type="primary" plain @click="onAdd">新增命令</ElButton>
    </header>

    <ElInput
      v-model="filter"
      size="small"
      placeholder="搜索命令码 / 名称"
      aria-label="命令筛选"
      clearable
    />
    <div class="command-table__hint">
      命令码支持十进制或 0x 十六进制；英文名可选；说明与关联请求只用于提示和规则建议，不参与组帧。帧长范围用于同一命令码区分长短帧，留空表示不限制。
    </div>

    <div v-if="visibleCommands.length === 0" class="command-table__empty">
      {{ filter ? "没有匹配的命令。" : "暂无命令，点击「新增命令」。" }}
    </div>

    <div v-else ref="commandList" class="command-list">
      <article
        v-for="command in visibleCommands"
        :key="command.uid"
        :data-command-uid="command.uid"
        class="command-row"
        :class="{ 'command-row--active': command.uid === selectedUid }"
      >
        <button
          type="button"
          class="command-row__summary"
          :aria-pressed="command.uid === selectedUid"
          @click="onSelectCommand(command)"
        >
          <span class="command-row__code">{{ command.code || "—" }}</span>
          <span class="command-row__summary-main">
            <span class="command-row__name">
              {{ command.nameZh || "未命名命令" }}
            </span>
            <span class="command-row__meta">
              {{ directionLabel(command.direction) }} · {{ layoutStatus(command) }}
            </span>
          </span>
          <span v-if="errorOf(command)" class="command-row__badge">需修正</span>
        </button>

        <div v-if="command.uid === selectedUid" class="command-row__editor">
          <div class="command-editor__row">
            <label class="command-editor__field">
              <span>命令码</span>
              <ElInput
                :model-value="codeDrafts[command.uid] ?? command.code"
                size="small"
                placeholder="十进制或 0x 十六进制"
                title="填设备协议里的命令码；输入 0x 开头的十六进制会换算成十进制保存。"
                :aria-label="`命令码 ${command.nameZh || '未命名'}`"
                @update:model-value="(value: string) => onCodeInput(command, value)"
                @blur="() => commitCodeDraft(command)"
                @keydown.enter="() => commitCodeDraft(command)"
              />
            </label>
            <label class="command-editor__field">
              <span>中文名</span>
              <ElInput
                :model-value="command.nameZh"
                size="small"
                placeholder="中文名称"
                title="给人看的命令名称，例如「状态上报」。"
                :aria-label="`命令名称 ${command.code || '未命名'}`"
                @update:model-value="(value: string) => (command.nameZh = value)"
              />
            </label>
          </div>

          <label class="command-editor__field">
            <span>方向</span>
            <ElSelect
              :model-value="command.direction ?? ''"
              size="small"
              title="请求 = 本端发送；应答 / 上报 = 本端接收。选错会让布局匹配不到对方的帧。"
              :aria-label="`命令方向 ${command.code || '未命名'}`"
              @update:model-value="(value: string) => setDirection(command, value)"
            >
              <ElOption
                v-for="option in DIRECTION_OPTIONS"
                :key="option.label"
                :label="option.label"
                :value="option.value"
              />
            </ElSelect>
          </label>

          <label class="command-editor__field">
            <span>英文名（可选）</span>
            <ElInput
              :model-value="command.nameEn ?? ''"
              size="small"
              placeholder="英文名"
              title="可选，给代码或日志读的英文标识；不影响组帧。"
              :aria-label="`命令英文名 ${command.code || '未命名'}`"
              @update:model-value="(value: string) => (command.nameEn = value || null)"
            />
          </label>

          <label class="command-editor__field">
            <span>关联请求（可选）</span>
            <ElSelect
              :model-value="command.linkCode ?? ''"
              size="small"
              placeholder="关联请求"
              title="标明这条应答 / 上报对应哪条请求，便于模板与规则提示。"
              :aria-label="`关联请求 ${command.code || '未命名'}`"
              @update:model-value="(value: string) => setLink(command, value)"
            >
              <ElOption label="不关联" value="" />
              <ElOption
                v-for="item in state.commands.filter((row) => row.uid !== command.uid)"
                :key="item.uid"
                :label="`${item.code || '?'} ${item.nameZh}`"
                :value="item.code"
              />
            </ElSelect>
          </label>

          <label class="command-editor__field">
            <span>说明（可选）</span>
            <ElInput
              :model-value="command.notes"
              size="small"
              placeholder="说明（可选）"
              title="写这个命令什么时候用、有什么坑，给使用协议包的人看。"
              :aria-label="`命令说明 ${command.code || '未命名'}`"
              @update:model-value="(value: string) => (command.notes = value)"
            />
          </label>

          <div
            v-if="layoutsOf(command).length > 0"
            class="command-row__ranges"
          >
            <div
              v-for="layout in layoutsOf(command)"
              :key="layout.uid"
              class="command-row__range"
            >
              <span class="command-row__range-label">帧长范围（字节）</span>
              <ElInputNumber
                :model-value="layout.matcher.lengthMin ?? undefined"
                :min="1"
                :controls="false"
                size="small"
                class="command-row__range-input"
                :aria-label="`命令 ${command.code || '未命名'} 帧长下限`"
                title="这个字段表能拆解的最小帧长（含），按整帧字节数填写。留空表示不限制下限；填错会让短帧命中错误的字段表。"
                @update:model-value="(value: number | undefined) => setRangeMin(layout, value)"
              />
              <span class="command-row__range-sep">—</span>
              <ElInputNumber
                :model-value="layout.matcher.lengthMax ?? undefined"
                :min="1"
                :controls="false"
                size="small"
                class="command-row__range-input"
                :aria-label="`命令 ${command.code || '未命名'} 帧长上限`"
                title="这个字段表能拆解的最大帧长（含），按整帧字节数填写。留空表示不限制上限；填错会让长帧命中错误的字段表。"
                @update:model-value="(value: number | undefined) => setRangeMax(layout, value)"
              />
              <span
                v-if="layoutsOf(command).length > 1"
                class="command-row__range-name"
                :title="layout.id"
              >
                {{ layout.name }}
              </span>
              <ElButton
                v-if="layoutsOf(command).length > 1"
                size="small"
                text
                type="primary"
                @click="onSelectLayout(command, layout)"
              >
                编辑
              </ElButton>
            </div>
            <div
              v-if="layoutsOf(command).length > 1"
              class="command-row__range-hint"
            >
              同一命令码有长短两种帧时，为每张字段表填写互不重叠的帧长范围；只填一侧视为不限制那一侧。
            </div>
          </div>

          <div v-if="errorOf(command)" class="command-row__error">
            {{ errorOf(command) }}
          </div>
          <div class="command-row__foot">
            <ElButton
              size="small"
              text
              type="danger"
              @click="onRemove(command)"
            >
              删除命令
            </ElButton>
          </div>
        </div>
      </article>
    </div>
  </section>
</template>

<style scoped>
.command-table {
  display: flex;
  flex-direction: column;
  flex: 1;
  gap: 6px;
  height: 100%;
  min-height: 0;
}

.command-table > :not(.command-list) {
  flex: none;
}

.command-table__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 600;
}

.command-table__hint {
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-disabled);
}

.command-list {
  display: flex;
  flex-direction: column;
  flex: 1;
  gap: 6px;
  min-height: 0;
  overflow-y: auto;
  padding-right: 2px;
}

.command-table__empty {
  padding: 14px 8px;
  text-align: center;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.command-row {
  flex: none;
  border: 1px solid transparent;
  border-radius: 8px;
  overflow: hidden;
  background: #fbfcfd;
}

.command-row--active {
  border-color: var(--nw-color-primary);
  background: #eff5fe;
}

.command-row__summary {
  display: grid;
  grid-template-columns: 42px minmax(0, 1fr) auto;
  gap: 6px;
  align-items: center;
  width: 100%;
  padding: 7px 8px;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.command-row__summary:hover {
  background: #f3f6fb;
}

.command-row--active .command-row__summary:hover {
  background: transparent;
}

.command-row__code {
  overflow: hidden;
  color: var(--nw-color-primary);
  font-family: Consolas, monospace;
  font-size: 11px;
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.command-row__summary-main {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.command-row__name {
  overflow: hidden;
  font-size: 12px;
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.command-row__meta {
  overflow: hidden;
  color: var(--nw-text-disabled);
  font-size: 10px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.command-row__badge {
  padding: 1px 4px;
  border-radius: 4px;
  background: #fef2f2;
  color: var(--nw-color-danger);
  font-size: 10px;
  white-space: nowrap;
}

.command-row__editor {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border-top: 1px dashed var(--nw-border);
}

.command-editor__row {
  display: grid;
  grid-template-columns: 72px minmax(0, 1fr);
  gap: 6px;
}

.command-editor__field {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  color: var(--nw-text-secondary);
  font-size: 10px;
}

.command-editor__field :deep(.el-input),
.command-editor__field :deep(.el-select) {
  width: 100%;
  min-width: 0;
}

.command-editor__field :deep(.el-input__wrapper) {
  min-width: 0;
}

.command-row__ranges {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 4px 0 2px;
  border-top: 1px dashed var(--nw-border);
}

.command-row__range {
  display: grid;
  grid-template-columns: 78px minmax(0, 1fr) 8px minmax(0, 1fr);
  align-items: center;
  gap: 4px;
  min-width: 0;
}

.command-row__range-label {
  font-size: 11px;
  color: var(--nw-text-secondary);
  white-space: nowrap;
}

.command-row__range-input {
  width: 100%;
  min-width: 0;
}

.command-row__range :deep(.el-input-number) {
  width: 100%;
  min-width: 0;
}

.command-row__range-sep {
  text-align: center;
  color: var(--nw-text-disabled);
  font-size: 11px;
}

.command-row__range-name {
  grid-column: 1 / -1;
  font-size: 10px;
  color: var(--nw-text-disabled);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.command-row__range :deep(.el-button) {
  grid-column: 1 / -1;
  justify-self: end;
  padding: 2px 4px;
  height: 20px;
}

.command-row__range-hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}

.command-row__foot {
  display: flex;
  align-items: center;
  justify-content: flex-end;
}

.command-row__error {
  color: var(--nw-color-danger);
  font-size: 11px;
  line-height: 1.4;
}
</style>
