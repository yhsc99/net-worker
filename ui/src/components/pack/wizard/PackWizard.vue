<script setup lang="ts">
/**
 * 协议包向导：顶部页签分「包信息 / 命令与字段 / 校验 / 变量 / 规则」。
 * 命令与字段页保持三列（命令清单 / 字段表 / 报文模板）；校验、变量、规则独占整行。
 * 高级模式开关把同一份草稿交给现有 PackEditor。
 */
import { computed, nextTick, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElCollapse,
  ElCollapseItem,
  ElInput,
  ElMessageBox,
  ElOption,
  ElSelect,
  ElSwitch,
  ElTabPane,
  ElTabs,
  ElTag,
} from "element-plus";
import ChecksumPanel from "./ChecksumPanel.vue";
import CommandTable from "./CommandTable.vue";
import FieldTable from "./FieldTable.vue";
import RulePanel from "./RulePanel.vue";
import TemplatePanel from "./TemplatePanel.vue";
import TransportPanel from "./TransportPanel.vue";
import VariablePanel from "./VariablePanel.vue";
import { validatePack } from "../../../api/commands";
import type { PackValidation, ProtocolPack } from "../../../types";
import { canonicalJson } from "../../../utils/json";
import { fromPack } from "../../../wizard/fromPack";
import { buildGuideSkeleton } from "../../../wizard/guide";
import {
  addLayoutVariant,
  isRangeVariantGroup,
  removeLayoutVariant,
  toPack,
  wizardIssues,
  type WizardState,
} from "../../../wizard/model";

const props = defineProps<{
  pack: ProtocolPack;
  guide: string;
  saving: boolean;
}>();

const emit = defineEmits<{
  (event: "save", pack: ProtocolPack, guide: string): void;
  (event: "update:pack", pack: ProtocolPack): void;
  (event: "update:guide", guide: string): void;
  (event: "advanced", dirty: boolean): void;
}>();

const state = ref<WizardState>(fromPack(props.pack));
const guideText = ref(props.guide);
const baselineState = ref(canonicalJson(toPack(state.value)));
let baselineGuide = props.guide;
const validation = ref<PackValidation | null>(null);
watch(
  () => props.guide,
  (value) => {
    if (value !== guideText.value) {
      guideText.value = value;
      baselineGuide = value;
    }
  },
);
const activeTab = ref("commands");
const openSections = ref<string[]>([]);
const selectedCommandUid = ref<string | null>(
  state.value.commands[0]?.uid ?? null,
);
const selectedLayoutUid = ref<string | null>(null);

const selectedCommand = computed(
  () =>
    state.value.commands.find(
      (command) => command.uid === selectedCommandUid.value,
    ) ?? null,
);

const commandLayouts = computed(() => {
  const command = selectedCommand.value;
  if (!command || !command.code) {
    return [];
  }
  return state.value.layouts.filter(
    (layout) => layout.commandCode === command.code,
  );
});

const selectedLayout = computed(
  () =>
    commandLayouts.value.find(
      (layout) => layout.uid === selectedLayoutUid.value,
    ) ??
    commandLayouts.value[0] ??
    null,
);

watch(
  () => state.value.commands.map((command) => command.uid),
  (uids) => {
    if (!selectedCommandUid.value || !uids.includes(selectedCommandUid.value)) {
      selectedCommandUid.value = uids[0] ?? null;
    }
  },
);

watch(
  () => [selectedCommandUid.value, commandLayouts.value.map((item) => item.uid)],
  () => {
    if (
      !selectedLayoutUid.value ||
      !commandLayouts.value.some(
        (layout) => layout.uid === selectedLayoutUid.value,
      )
    ) {
      selectedLayoutUid.value = commandLayouts.value[0]?.uid ?? null;
    }
  },
  { immediate: true },
);

const rangeVariantMode = computed(() =>
  isRangeVariantGroup(commandLayouts.value),
);

const canAddVariant = computed(() => {
  const command = selectedCommand.value;
  if (!command || !command.code || commandLayouts.value.length === 0) {
    return false;
  }
  return commandLayouts.value.every(
    (layout) =>
      layout.matcher.lengthMin != null && layout.matcher.lengthMax != null,
  );
});

function onAddVariant(): void {
  const source = selectedLayout.value ?? commandLayouts.value[0];
  if (!source || !canAddVariant.value) {
    return;
  }
  const layout = addLayoutVariant(state.value, source);
  selectedLayoutUid.value = layout.uid;
}

function onRemoveVariant(): void {
  const layout = selectedLayout.value;
  if (!layout || commandLayouts.value.length <= 1) {
    return;
  }
  removeLayoutVariant(state.value, layout);
  selectedLayoutUid.value = commandLayouts.value[0]?.uid ?? null;
}

function onLayoutSelect(uid: string): void {
  selectedLayoutUid.value = uid;
}

function buildPack(): ProtocolPack {
  return toPack(state.value);
}

function flush(): ProtocolPack {
  const pack = buildPack();
  emit("update:pack", pack);
  return pack;
}

async function runValidate(): Promise<ProtocolPack | null> {
  const issues = wizardIssues(state.value);
  if (!guideText.value.trim()) {
    issues.push("使用说明正文不能为空，请填写或点击「按当前包生成骨架」。");
  }
  if (issues.length > 0) {
    validation.value = {
      valid: false,
      errors: issues.map((message) => ({ code: "PACK_INVALID", message })),
    };
    return null;
  }
  const pack = buildPack();
  try {
    validation.value = await validatePack(pack, guideText.value);
  } catch (error) {
    validation.value = {
      valid: false,
      errors: [
        {
          code: "INTERNAL",
          message: error instanceof Error ? error.message : String(error),
        },
      ],
    };
    return null;
  }
  return validation.value.valid ? pack : null;
}

async function onValidate(): Promise<void> {
  await runValidate();
}

async function onSave(): Promise<void> {
  const pack = await runValidate();
  if (!pack) {
    return;
  }
  emit("save", pack, guideText.value);
}

function onGuideInput(value: string): void {
  guideText.value = value;
  emit("update:guide", value);
}

async function onGenerateGuideSkeleton(): Promise<void> {
  const skeleton = buildGuideSkeleton(buildPack());
  if (guideText.value.trim() && guideText.value !== skeleton) {
    try {
      await ElMessageBox.confirm(
        "将用当前协议包生成的骨架覆盖现有使用说明正文，是否继续？",
        "按当前包生成骨架",
        {
          type: "warning",
          confirmButtonText: "覆盖",
          cancelButtonText: "取消",
        },
      );
    } catch {
      return;
    }
  }
  guideText.value = skeleton;
  emit("update:guide", skeleton);
}

let enteringAdvanced = false;

/** 是否为相对最近一次加载/保存的未保存修改。 */
function isDirty(): boolean {
  return (
    canonicalJson(toPack(state.value)) !== baselineState.value ||
    guideText.value !== baselineGuide
  );
}

/** 保存成功后由父级调用，重置未保存比较基准。 */
function markSaved(): void {
  baselineState.value = canonicalJson(toPack(state.value));
  baselineGuide = guideText.value;
}

defineExpose({ isDirty, markSaved });

function enterAdvanced(): void {
  if (enteringAdvanced) {
    return;
  }
  enteringAdvanced = true;
  const dirty = isDirty();
  flush();
  // ElSwitch 在 change 后还会排一个 nextTick 回写自身 input；等它完成后再卸载组件，避免空引用。
  void nextTick(() => {
    void nextTick(() => {
      emit("advanced", dirty);
      enteringAdvanced = false;
    });
  });
}

function onCommandSelect(uid: string): void {
  selectedCommandUid.value = uid;
}
</script>

<template>
  <section class="pack-wizard">
    <header class="pack-wizard__head">
      <div class="pack-wizard__title">
        <span>{{ state.packName || "未命名协议包" }}</span>
        <span class="pack-wizard__id">{{ state.packId }}</span>
        <ElTag v-if="validation && validation.valid" size="small" type="success">
          校验通过
        </ElTag>
      </div>
      <div class="pack-wizard__actions">
        <ElButton size="small" @click="onValidate">校验</ElButton>
        <ElButton size="small" type="primary" :loading="saving" @click="onSave">
          保存
        </ElButton>
        <span class="pack-wizard__mode">
          <span>高级模式</span>
          <ElSwitch :model-value="false" @change="enterAdvanced" />
        </span>
      </div>
    </header>

    <ElAlert
      v-if="validation && !validation.valid"
      class="pack-wizard__alert"
      title="协议包校验未通过"
      type="error"
      show-icon
      :closable="true"
      @close="validation = null"
    >
      <ul class="pack-wizard__errors">
        <li v-for="(error, index) in validation.errors" :key="index">
          {{ error.code }}：{{ error.message }}
        </li>
      </ul>
    </ElAlert>

    <ElAlert
      v-if="validation && validation.valid && (validation.warnings?.length ?? 0) > 0"
      class="pack-wizard__alert"
      title="协议包校验通过，但有提示"
      type="warning"
      show-icon
      :closable="true"
      @close="validation = null"
    >
      <ul class="pack-wizard__errors">
        <li v-for="(warning, index) in validation.warnings" :key="index">
          {{ warning }}
        </li>
      </ul>
    </ElAlert>

    <ElTabs v-model="activeTab" class="wizard-tabs">
      <ElTabPane label="包信息" name="info" lazy>
        <div class="wizard-page wizard-page--info">
          <section class="basic-form">
            <header class="basic-form__head">包基本信息</header>
            <div class="basic-form__hint">
              协议包 ID 保存后不再变化；名称、版本与协议标识只用于展示和导出，不影响报文。
            </div>
            <label class="basic-form__item">
              <span>协议包 ID（只读）</span>
              <ElInput :model-value="state.packId" size="small" readonly />
            </label>
            <label class="basic-form__item">
              <span>名称</span>
              <ElInput
                :model-value="state.packName"
                size="small"
                aria-label="协议包名称"
                @update:model-value="(value: string) => (state.packName = value)"
              />
            </label>
            <div class="basic-form__row">
              <label class="basic-form__item">
                <span>版本</span>
                <ElInput
                  :model-value="state.packVersion"
                  size="small"
                  aria-label="协议包版本"
                  @update:model-value="(value: string) => (state.packVersion = value)"
                />
              </label>
              <label class="basic-form__item">
                <span>协议标识</span>
                <ElInput
                  :model-value="state.packProtocol"
                  size="small"
                  aria-label="协议包标识"
                  @update:model-value="(value: string) => (state.packProtocol = value)"
                />
              </label>
            </div>
            <label class="basic-form__item">
              <span>说明</span>
              <ElInput
                :model-value="state.packDescription ?? ''"
                type="textarea"
                :rows="2"
                size="small"
                aria-label="协议包说明"
                @update:model-value="(value: string) => (state.packDescription = value || null)"
              />
            </label>
            <div class="basic-form__item">
              <div class="guide-editor__head">
                <span>使用说明（必填，Markdown，不限长度，保存为 {{ state.packId }}.md）</span>
                <ElButton size="small" plain @click="onGenerateGuideSkeleton">
                  按当前包生成骨架
                </ElButton>
              </div>
              <div class="basic-form__hint">
                打包分享给他人时，AI 和人都靠这份说明知道协议包怎么用；正文独立成文件，不占协议包 JSON。
              </div>
              <ElInput
                :model-value="guideText"
                type="textarea"
                :rows="14"
                size="small"
                aria-label="协议包使用说明"
                placeholder="请填写完整、自包含的使用说明，或点击「按当前包生成骨架」后补充。"
                @update:model-value="onGuideInput"
              />
            </div>
          </section>

          <ElCollapse v-model="openSections" class="basic-more">
            <ElCollapseItem name="advanced">
              <template #title>
                <span class="basic-more__title">高级</span>
                <span class="basic-more__hint">
                  一般不用填，带长度前缀的协议才需要分帧。
                </span>
              </template>
              <div class="basic-more__section">分帧</div>
              <TransportPanel :state="state" section="framing" />
              <div class="basic-more__section">命令码位置</div>
              <TransportPanel :state="state" section="command" />
            </ElCollapseItem>
          </ElCollapse>
        </div>
      </ElTabPane>

      <ElTabPane label="命令与字段" name="commands" lazy>
        <div class="wizard-page wizard-page--commands">
          <aside class="pack-wizard__left">
            <CommandTable
              :state="state"
              :extractor="state.preserved.command"
              :selected-uid="selectedCommandUid"
              @select="onCommandSelect"
              @select-layout="onLayoutSelect"
            />
          </aside>

          <main class="pack-wizard__middle">
            <div
              v-if="commandLayouts.length > 1"
              class="layout-picker"
              :class="{ 'layout-picker--readonly': !rangeVariantMode }"
            >
              <span v-if="rangeVariantMode">
                同一命令码有 {{ commandLayouts.length }} 张字段表，按帧长范围区分
              </span>
              <span v-else>
                同一命令码有 {{ commandLayouts.length }} 个布局，且不是只靠帧长范围区分，整组只读
              </span>
              <div class="layout-picker__actions">
                <ElSelect v-model="selectedLayoutUid" size="small" class="layout-picker__select">
                  <ElOption
                    v-for="layout in commandLayouts"
                    :key="layout.uid"
                    :label="layout.name || layout.id"
                    :value="layout.uid"
                  />
                </ElSelect>
                <ElButton
                  v-if="rangeVariantMode"
                  size="small"
                  type="primary"
                  plain
                  title="复制当前字段表为空白的另一张字段表，再填写不同的帧长范围与字段；同一命令码只允许靠帧长范围区分。"
                  @click="onAddVariant"
                >
                  新增变体
                </ElButton>
                <ElButton
                  v-if="rangeVariantMode"
                  size="small"
                  text
                  type="danger"
                  title="删除当前这张字段表；同命令码的模板会自动转到剩下的字段表。"
                  @click="onRemoveVariant"
                >
                  删除当前变体
                </ElButton>
              </div>
            </div>
            <div
              v-else-if="selectedCommand && commandLayouts.length === 0"
              class="layout-picker layout-picker--empty"
            >
              当前命令没有字段表，请在左侧重新录入命令码或到高级模式补齐布局。
            </div>
            <div v-else-if="selectedLayout" class="layout-picker layout-picker--single">
              <span>
                当前命令只有 1 张字段表。长短帧同命令码时，先在左侧「帧长范围」填好最小与最大字节数，再新增变体。
              </span>
              <ElButton
                size="small"
                plain
                :disabled="!canAddVariant"
                :title="canAddVariant
                  ? '新增一张同命令码字段表，用不同的帧长范围区分长短帧。'
                  : '先为当前字段表同时填写帧长下限与上限，才能新增变体。'"
                @click="onAddVariant"
              >
                新增变体
              </ElButton>
            </div>
            <FieldTable :layout="selectedLayout" />
          </main>

          <aside class="pack-wizard__right">
            <TemplatePanel :state="state" :command="selectedCommand" />
          </aside>
        </div>
      </ElTabPane>

      <ElTabPane label="校验" name="checksum" lazy>
        <div class="wizard-page">
          <p class="wizard-page__note">对包内所有帧生效，不随命令变化。</p>
          <ChecksumPanel :state="state" standalone />
        </div>
      </ElTabPane>

      <ElTabPane label="变量" name="variables" lazy>
        <div class="wizard-page">
          <p class="wizard-page__note">
            变量只在这里声明；取值方式选「每条连接填写」时，由每条连接各填一份值。
          </p>
          <VariablePanel :state="state" />
        </div>
      </ElTabPane>

      <ElTabPane label="规则" name="rules" lazy>
        <div class="wizard-page">
          <p class="wizard-page__note">
            自动回复规则，回复动作指向某个模板。
          </p>
          <RulePanel :state="state" />
        </div>
      </ElTabPane>
    </ElTabs>
  </section>
</template>

<style scoped>
.pack-wizard {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
  padding: 10px 12px 12px;
  gap: 8px;
}

.pack-wizard__head {
  flex: none;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 7px;
  border-bottom: 1px solid var(--nw-border);
}

.pack-wizard__title {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 15px;
  font-weight: 600;
  min-width: 0;
}

.pack-wizard__id {
  font-family: Consolas, monospace;
  font-size: 11px;
  font-weight: 400;
  color: var(--nw-text-disabled);
}

.pack-wizard__actions {
  display: flex;
  align-items: center;
  gap: 6px;
}

.pack-wizard__mode {
  display: flex;
  align-items: center;
  gap: 4px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.pack-wizard__alert {
  margin: 0;
  flex: none;
}

.pack-wizard__errors {
  margin: 4px 0 0;
  padding-left: 18px;
  font-size: 12px;
}

.wizard-tabs {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.wizard-tabs :deep(.el-tabs__header) {
  flex: none;
  margin-bottom: 6px;
}

.wizard-tabs :deep(.el-tabs__item) {
  height: 30px;
  line-height: 30px;
  font-size: 13px;
  padding: 0 14px;
}

.wizard-tabs :deep(.el-tabs__content) {
  flex: 1;
  min-height: 0;
}

.wizard-tabs :deep(.el-tab-pane) {
  height: 100%;
  min-height: 0;
}

.wizard-page {
  height: 100%;
  min-height: 0;
  overflow: auto;
  padding: 4px 2px 8px;
}

.wizard-page__note {
  margin: 0 0 8px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.wizard-page--info {
  max-width: 720px;
}

.wizard-page--commands {
  display: grid;
  grid-template-columns: 250px minmax(0, 1fr) 260px;
  gap: 10px;
  overflow: hidden;
  padding: 6px 2px 6px;
}

.pack-wizard__left,
.pack-wizard__middle,
.pack-wizard__right {
  min-height: 0;
  overflow: auto;
  padding-right: 2px;
}

.pack-wizard__left {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.basic-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.basic-form__head {
  font-size: 13px;
  font-weight: 600;
}

.basic-form__hint {
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-disabled);
}

.basic-form__item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.basic-form__row {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 6px;
}

.guide-editor__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.basic-more {
  margin-top: 8px;
}

.basic-more :deep(.el-collapse-item__header) {
  height: auto;
  min-height: 32px;
  padding: 3px 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.basic-more :deep(.el-collapse-item__title) {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 2px 6px;
  min-width: 0;
}

.basic-more__title {
  font-weight: 600;
}

.basic-more__hint {
  font-size: 11px;
  font-weight: 400;
  color: var(--nw-text-disabled);
}

.basic-more__section {
  margin: 4px 0 6px;
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-secondary);
}

.layout-picker {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 6px;
  padding: 5px 8px;
  border-radius: 6px;
  background: #eff5fe;
  color: #1d4ed8;
  font-size: 11px;
}

.layout-picker--readonly {
  background: #fdf3e7;
  color: #b45309;
}

.layout-picker--single {
  background: #f8fafc;
  color: var(--nw-text-secondary);
}

.layout-picker__actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.layout-picker--empty {
  background: #eff5fe;
  color: #1d4ed8;
}

.layout-picker__select {
  width: 190px;
}
</style>
