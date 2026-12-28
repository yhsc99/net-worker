<script setup lang="ts">
/** 协议包视图：列表、导入（同 ID 时询问覆盖 / 副本）、导出、删除与向导 / 高级模式编辑。 */
import { onMounted, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElDialog,
  ElEmpty,
  ElMessage,
  ElMessageBox,
  ElTag,
} from "element-plus";
import PackList from "../components/pack/PackList.vue";
import PackEditor from "../components/pack/PackEditor.vue";
import PackWizard from "../components/pack/wizard/PackWizard.vue";
import { usePacks } from "../composables/usePacks";
import { listPacks, pickPackFile, validatePack } from "../api/commands";
import { buildGuideSkeleton } from "../wizard/guide";
import type { ProtocolPack } from "../types";
import { canonicalJson } from "../utils/json";

const {
  packs,
  selectedId,
  currentPack,
  loading,
  saving,
  refresh,
  select,
  save,
  saveNew,
  importFromJson,
  remove,
  loadGuide,
  exportToDir,
} = usePacks();

const importError = ref("");
const importNotice = ref("");
const exportNotice = ref("");
const guideDraft = ref("");
const mode = ref<"wizard" | "advanced">("wizard");
const draft = ref<ProtocolPack | null>(null);
const editorRevision = ref(0);
const wizardRef = ref<{
  isDirty: () => boolean;
  markSaved: () => void;
} | null>(null);
const wizardCarriedDirty = ref(false);
const advancedCarriedDirty = ref(false);
const advancedBaseline = ref("");
const advancedGuideBaseline = ref("");
let keepEditorForPackId: string | null = null;
const newDialogVisible = ref(false);
const creating = ref(false);
const newFormErrors = ref<string[]>([]);
const newForm = ref({
  id: "",
  name: "",
  version: "1.0.0",
  protocol: "CUSTOM",
  description: "",
});

/** 同 ID 导入时等待用户选择处理方式。 */
const conflictPack = ref<ProtocolPack | null>(null);
const conflictGuide = ref("");
const conflictExistingName = ref("");
const conflictDialogVisible = ref(false);

let guideRequest = 0;

function clonePack(pack: ProtocolPack): ProtocolPack {
  return JSON.parse(JSON.stringify(pack)) as ProtocolPack;
}

async function refreshGuide(packId: string): Promise<void> {
  const token = ++guideRequest;
  const text = await loadGuide(packId);
  if (token !== guideRequest) {
    return;
  }
  guideDraft.value = text ?? "";
  if (mode.value === "advanced") {
    advancedBaseline.value = canonicalJson(draft.value);
    advancedGuideBaseline.value = guideDraft.value;
    advancedCarriedDirty.value = false;
  }
}

function currentWizardDirty(): boolean {
  return wizardCarriedDirty.value || (wizardRef.value?.isDirty() ?? false);
}

function currentAdvancedDirty(): boolean {
  return (
    advancedCarriedDirty.value ||
    canonicalJson(draft.value) !== advancedBaseline.value ||
    guideDraft.value !== advancedGuideBaseline.value
  );
}

function hasUnsavedChanges(): boolean {
  if (!draft.value) {
    return false;
  }
  return mode.value === "advanced"
    ? currentAdvancedDirty()
    : currentWizardDirty();
}

async function confirmDiscard(message: string): Promise<boolean> {
  if (!hasUnsavedChanges()) {
    return true;
  }
  try {
    await ElMessageBox.confirm(message, "有未保存的修改", {
      type: "warning",
      confirmButtonText: "放弃并继续",
      cancelButtonText: "取消",
    });
    return true;
  } catch {
    return false;
  }
}

onMounted(() => {
  void refresh();
});

watch(
  currentPack,
  (pack) => {
    if (pack) {
      if (keepEditorForPackId === pack.id) {
        keepEditorForPackId = null;
        draft.value = clonePack(pack);
        return;
      }
      if (!draft.value || draft.value.id !== pack.id) {
        mode.value = "wizard";
      }
      draft.value = clonePack(pack);
      editorRevision.value += 1;
      wizardCarriedDirty.value = false;
      advancedCarriedDirty.value = false;
      if (mode.value === "advanced") {
        advancedBaseline.value = canonicalJson(draft.value);
        advancedGuideBaseline.value = guideDraft.value;
      }
      void refreshGuide(pack.id);
    } else {
      draft.value = null;
      guideDraft.value = "";
      editorRevision.value += 1;
      wizardCarriedDirty.value = false;
      advancedCarriedDirty.value = false;
      keepEditorForPackId = null;
      guideRequest += 1;
    }
  },
  { immediate: true },
);

async function onRefresh(): Promise<void> {
  const keepId = selectedId.value;
  await refresh();
  if (keepId && packs.value.some((item) => item.id === keepId)) {
    await onSelectPack(keepId);
  }
}

async function selectPack(packId: string): Promise<void> {
  await select(packId);
  if (currentPack.value) {
    mode.value = "wizard";
  }
}

async function onSelectPack(packId: string): Promise<void> {
  if (packId === selectedId.value || hasUnsavedChanges()) {
    const message =
      packId === selectedId.value
        ? "当前协议包有未保存修改，重新加载将丢失这些修改，是否继续？"
        : "当前协议包有未保存修改，切换后将丢失这些修改，是否继续？";
    if (!(await confirmDiscard(message))) {
      return;
    }
  }
  await selectPack(packId);
}

/** 导入文件与已有包同 ID 时，按用户的选择执行；无冲突默认按副本导入。 */
async function importPack(
  pack: ProtocolPack,
  guide: string,
  strategy: "COPY" | "REPLACE",
): Promise<void> {
  importNotice.value = "";
  const summary = await importFromJson(pack, guide, strategy);
  if (!summary) {
    return;
  }
  // 重新读取一次，确保同 ID 覆盖时向导显示的是导入后的内容。
  await selectPack(summary.id);
  const copied = summary.id !== pack.id;
  importNotice.value = `导入成功，实际包 ID：${summary.id}${
    copied ? "（已另存为副本）" : ""
  }`;
}

/** 通过系统文件选择器导入协议包，并自动携带同目录说明文件。 */
async function pickFile(): Promise<void> {
  importError.value = "";
  importNotice.value = "";
  try {
    const picked = await pickPackFile();
    if (!picked) {
      return;
    }
    const { pack } = picked;
    if (!pack || typeof pack !== "object" || !pack.id) {
      throw new Error("文件不是有效的协议包 JSON");
    }
    if (picked.guide === null || !picked.guide.trim()) {
      const guideFileName = pack.guide || `${pack.id}.md`;
      importError.value = `缺少配套说明文件 \`${guideFileName}\`，请先补写再导入`;
      return;
    }
    const guide = picked.guide;
    const existing = (await listPacks()).find(
      (item) => item.id.toLowerCase() === pack.id.toLowerCase(),
    );
    if (existing) {
      conflictPack.value = pack;
      conflictGuide.value = guide;
      conflictExistingName.value = existing.name;
      conflictDialogVisible.value = true;
      return;
    }
    if (
      !(await confirmDiscard(
        "当前协议包有未保存修改，导入后将丢失这些修改，是否继续？",
      ))
    ) {
      return;
    }
    await importPack(pack, guide, "COPY");
  } catch (error) {
    importError.value = `导入失败：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

async function confirmImport(strategy: "COPY" | "REPLACE"): Promise<void> {
  const pack = conflictPack.value;
  const guide = conflictGuide.value;
  if (!pack || !guide.trim()) {
    return;
  }
  if (
    !(await confirmDiscard(
      "当前协议包有未保存修改，导入后将丢失这些修改，是否继续？",
    ))
  ) {
    return;
  }
  conflictDialogVisible.value = false;
  conflictPack.value = null;
  conflictGuide.value = "";
  try {
    await importPack(pack, guide, strategy);
  } catch (error) {
    importError.value = `导入失败：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

function cancelImport(): void {
  conflictDialogVisible.value = false;
  conflictPack.value = null;
  conflictGuide.value = "";
}

async function onDelete(packId: string): Promise<void> {
  try {
    await ElMessageBox.confirm(
      `确定删除协议包「${packId}」吗？此操作不可撤销。`,
      "删除协议包",
      { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" },
    );
  } catch {
    return;
  }
  await remove(packId);
  if (draft.value?.id === packId) {
    draft.value = null;
    editorRevision.value += 1;
  }
}

async function onExport(packId: string): Promise<void> {
  exportNotice.value = "";
  const directory = await exportToDir(packId);
  if (!directory) {
    return;
  }
  exportNotice.value = `已导出协议包「${packId}」到目录：${directory}`;
}

async function onSave(pack: ProtocolPack, guide: string): Promise<void> {
  keepEditorForPackId = pack.id;
  let saved = false;
  try {
    saved = await save(pack, guide);
  } finally {
    keepEditorForPackId = null;
  }
  if (!saved) {
    return;
  }
  if (currentPack.value) {
    draft.value = clonePack(currentPack.value);
    guideDraft.value = guide;
  }
  if (mode.value === "advanced") {
    advancedBaseline.value = canonicalJson(draft.value);
    advancedGuideBaseline.value = guideDraft.value;
    advancedCarriedDirty.value = false;
  } else {
    wizardCarriedDirty.value = false;
    wizardRef.value?.markSaved();
  }
  ElMessage.success("协议包已保存");
}

function onDraftUpdate(pack: ProtocolPack): void {
  draft.value = pack;
}

function onGuideUpdate(guide: string): void {
  guideDraft.value = guide;
}

function onEnterAdvanced(dirty: boolean): void {
  advancedCarriedDirty.value = wizardCarriedDirty.value || dirty;
  advancedBaseline.value = canonicalJson(draft.value);
  advancedGuideBaseline.value = guideDraft.value;
  mode.value = "advanced";
}

function onReturnWizard(): void {
  wizardCarriedDirty.value = currentAdvancedDirty();
  mode.value = "wizard";
}

async function confirmLeave(): Promise<boolean> {
  return confirmDiscard(
    "当前协议包有未保存修改，离开后这些修改将丢失，是否继续？",
  );
}

defineExpose({ confirmLeave });

async function openNewPack(): Promise<void> {
  if (
    !(await confirmDiscard(
      "当前协议包有未保存修改，新建协议包将丢失这些修改，是否继续？",
    ))
  ) {
    return;
  }
  newForm.value = {
    id: "",
    name: "",
    version: "1.0.0",
    protocol: "CUSTOM",
    description: "",
  };
  newFormErrors.value = [];
  newDialogVisible.value = true;
}

/** 点「创建」即校验并落盘，成功后刷新列表、选中并在向导中打开新包。 */
async function createNewPack(): Promise<void> {
  if (creating.value) {
    return;
  }
  const form = newForm.value;
  const id = form.id.trim();
  const name = form.name.trim();
  const errors: string[] = [];
  if (!id) {
    errors.push("协议包 ID 不能为空");
  }
  if (!name) {
    errors.push("名称不能为空");
  }
  if (id.includes("/") || id.includes("\\") || id === "." || id === "..") {
    errors.push("协议包 ID 不能包含路径分隔符");
  }
  if (errors.length > 0) {
    newFormErrors.value = errors;
    return;
  }

  creating.value = true;
  newFormErrors.value = [];
  try {
    const existing = await listPacks();
    if (existing.some((item) => item.id.toLowerCase() === id.toLowerCase())) {
      newFormErrors.value = ["该 ID 已存在，请换一个"];
      return;
    }

    const pack: ProtocolPack = {
      schemaVersion: "1.0",
      kind: "net-worker-protocol-pack",
      id,
      name,
      version: form.version.trim() || "1.0.0",
      protocol: form.protocol.trim() || "CUSTOM",
      description: form.description.trim() || null,
      guide: `${id}.md`,
      connection: null,
      framing: null,
      command: null,
      commands: [],
      layouts: [],
      templates: [],
      variables: [],
      checksums: [],
      rules: [],
      metadata: {},
    };

    const guide = buildGuideSkeleton(pack);
    const validation = await validatePack(pack, guide);
    if (!validation.valid) {
      newFormErrors.value = validation.errors.map((error) => error.message);
      return;
    }

    await saveNew(pack, guide);
    newDialogVisible.value = false;
  } catch (error) {
    newFormErrors.value = [
      `保存失败：${error instanceof Error ? error.message : String(error)}`,
    ];
  } finally {
    creating.value = false;
  }
}
</script>

<template>
  <section class="packs-view">
    <header class="packs-view__toolbar">
      <span class="packs-view__title">协议包管理</span>
      <ElButton size="small" :loading="loading" @click="onRefresh">刷新</ElButton>
      <ElButton size="small" type="primary" @click="pickFile">导入协议包</ElButton>
      <ElButton size="small" type="success" plain @click="openNewPack">
        新建协议包
      </ElButton>
      <span class="packs-view__hint">
        导入选择 `.nwpkg.json` 并自动读取同目录 `.md` 说明；同 ID 会先询问如何处理。
      </span>
    </header>

    <ElAlert
      v-if="importNotice"
      class="packs-view__alert"
      :title="importNotice"
      type="success"
      show-icon
      closable
      @close="importNotice = ''"
    />

    <ElAlert
      v-if="exportNotice"
      class="packs-view__alert"
      :title="exportNotice"
      type="success"
      show-icon
      closable
      @close="exportNotice = ''"
    />

    <ElAlert
      v-if="importError"
      class="packs-view__alert"
      :title="importError"
      type="error"
      show-icon
      closable
      @close="importError = ''"
    />

    <div class="packs-view__body">
      <PackList
        :packs="packs"
        :selected-id="selectedId"
        :loading="loading"
        @select="onSelectPack"
        @export="onExport"
        @delete="onDelete"
      />
      <div class="packs-view__editor">
        <template v-if="draft">
          <PackWizard
            v-if="mode === 'wizard'"
            ref="wizardRef"
            :key="`wizard-${draft.id}-${editorRevision}`"
            :pack="draft"
            :guide="guideDraft"
            :saving="saving"
            @update:pack="onDraftUpdate"
            @update:guide="onGuideUpdate"
            @save="onSave"
            @advanced="onEnterAdvanced"
          />
          <div v-else class="advanced-mode">
            <div class="advanced-mode__bar">
              <ElTag size="small" type="warning">高级模式</ElTag>
              <span>直接编辑底层 JSON；向导与高级模式共用同一份草稿。</span>
              <ElButton size="small" @click="onReturnWizard">返回向导</ElButton>
            </div>
            <PackEditor
              :key="`advanced-${draft.id}-${editorRevision}`"
              class="advanced-mode__editor"
              :pack="draft"
              :guide="guideDraft"
              :saving="saving"
              @update:guide="onGuideUpdate"
              @save="onSave"
            />
          </div>
        </template>
        <ElEmpty
          v-else
          description="选择或导入一个协议包开始编辑"
          :image-size="90"
        />
      </div>
    </div>

    <ElDialog
      v-model="newDialogVisible"
      title="新建协议包"
      width="460px"
      :close-on-click-modal="false"
    >
      <div class="new-pack-form">
        <label class="new-pack-form__item">
          <span>协议包 ID</span>
          <ElInput
            v-model="newForm.id"
            size="small"
            placeholder="例如 my-protocol"
            aria-label="新协议包 ID"
          />
        </label>
        <label class="new-pack-form__item">
          <span>名称</span>
          <ElInput
            v-model="newForm.name"
            size="small"
            placeholder="协议包显示名称"
            aria-label="新协议包名称"
          />
        </label>
        <div class="new-pack-form__row">
          <label class="new-pack-form__item">
            <span>版本</span>
            <ElInput v-model="newForm.version" size="small" />
          </label>
          <label class="new-pack-form__item">
            <span>协议标识</span>
            <ElInput v-model="newForm.protocol" size="small" />
          </label>
        </div>
        <label class="new-pack-form__item">
          <span>说明</span>
          <ElInput
            v-model="newForm.description"
            type="textarea"
            :rows="3"
            size="small"
          />
        </label>
        <div v-if="newFormErrors.length > 0" class="new-pack-form__error">
          <ul>
            <li v-for="(message, index) in newFormErrors" :key="index">
              {{ message }}
            </li>
          </ul>
        </div>
      </div>
      <template #footer>
        <ElButton size="small" @click="newDialogVisible = false">取消</ElButton>
        <ElButton
          size="small"
          type="primary"
          :loading="creating"
          @click="createNewPack"
        >
          创建
        </ElButton>
      </template>
    </ElDialog>

    <ElDialog
      v-model="conflictDialogVisible"
      title="协议包 ID 已存在"
      width="500px"
      :close-on-click-modal="false"
      @closed="conflictPack = null; conflictGuide = ''"
    >
      <div class="import-conflict">
        <p class="import-conflict__lead">
          导入文件与已有协议包使用同一个 ID：<code>{{ conflictPack?.id }}</code>
        </p>
        <p class="import-conflict__existing">
          已有包：{{ conflictExistingName || "（未命名）" }}
        </p>
        <ul class="import-conflict__options">
          <li>
            <strong>覆盖</strong>：用导入文件替换已有包，原包内容会被替换。
          </li>
          <li>
            <strong>另存副本</strong>：保留已有包，导入为
            <code>{{ conflictPack?.id }}-copy-N</code>。
          </li>
          <li><strong>取消</strong>：不导入任何内容。</li>
        </ul>
      </div>
      <template #footer>
        <ElButton size="small" @click="cancelImport">取消</ElButton>
        <ElButton size="small" type="primary" plain @click="confirmImport('COPY')">
          另存副本
        </ElButton>
        <ElButton size="small" type="danger" @click="confirmImport('REPLACE')">
          覆盖
        </ElButton>
      </template>
    </ElDialog>
  </section>
</template>

<style scoped>
.packs-view {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  padding: 12px 16px 16px;
  gap: 8px;
}

.packs-view__toolbar {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.packs-view__title {
  font-size: 15px;
  font-weight: 600;
  margin-right: 4px;
}

.packs-view__hint {
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.hidden-input {
  display: none;
}

.packs-view__alert {
  margin: 0;
}

.packs-view__body {
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: 220px minmax(0, 1fr);
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  overflow: hidden;
  background: var(--nw-bg-surface);
}

.packs-view__editor {
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  display: flex;
  align-items: stretch;
  justify-content: stretch;
}

.advanced-mode {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-height: 0;
}

.advanced-mode__bar {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  border-bottom: 1px dashed var(--nw-border);
  background: #fdf3e7;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.advanced-mode__bar .el-button {
  margin-left: auto;
}

.advanced-mode__editor {
  flex: 1;
  min-height: 0;
}

.new-pack-form {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.new-pack-form__item {
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.new-pack-form__row {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
}

.new-pack-form__error {
  color: var(--nw-color-danger);
  font-size: 12px;
}

.new-pack-form__error ul {
  margin: 0;
  padding-left: 18px;
}

.import-conflict {
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--nw-text-secondary);
}

.import-conflict p {
  margin: 0;
}

.import-conflict__lead {
  color: var(--nw-text-primary);
}

.import-conflict__lead code,
.import-conflict__options code {
  font-family: Consolas, monospace;
  font-size: 12px;
  color: var(--nw-color-primary);
}

.import-conflict__options {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.import-conflict__options strong {
  color: var(--nw-text-primary);
  font-weight: 600;
}

</style>
