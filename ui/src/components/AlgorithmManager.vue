<script setup lang="ts">
/**
 * 设置页的算法管理：工具栏 + 纯列表 + 新建 / 自测弹窗。
 *
 * 创建 / 删除 / 重载只在这里提供；脚本用外部文本编辑器修改，界面不内置编辑器。
 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { ElButton, ElDialog, ElInput, ElMessageBox, ElTag } from "element-plus";
import {
  createAlgorithm,
  listPacks,
  openAlgorithmsDir,
  reloadAlgorithms,
  removeAlgorithm,
  restoreDefaultAlgorithms,
  testAlgorithm,
} from "../api/commands";
import { onDataChanged } from "../api/events";
import type {
  AlgorithmInfo,
  AlgorithmParamDeclaration,
  AlgorithmTestReport,
} from "../types";
import {
  cachedAlgorithmInfos,
  refreshAlgorithmOptions,
} from "../wizard/algorithms";

const infos = ref<AlgorithmInfo[]>([]);
const loading = ref(false);
const reloading = ref(false);
const restoring = ref(false);
const pageError = ref("");
const tip = ref("");
/** 删除被协议包引用时的冲突信息：算法与引用它的包。 */
const conflict = ref<{ algorithm: string; packs: string[] } | null>(null);
/** 最近一次重新加载中自动更新了脚本指纹的算法。 */
const updatedIds = ref<Set<string>>(new Set());

const createVisible = ref(false);
const newId = ref("");
const newName = ref("");
const creating = ref(false);
const createError = ref("");

const testVisible = ref(false);
const testId = ref("");
const testHex = ref("");
const testParams = ref<Record<string, string>>({});
/** 自测时传给脚本的字节序（仅声明了 endian 系统参数的算法使用）。 */
const testEndian = ref("BE");
const testing = ref(false);
const testError = ref("");
const testResult = ref<AlgorithmTestReport | null>(null);

const usableAlgorithms = computed(() =>
  infos.value.filter((info) => info.available),
);
const selectedTest = computed(
  () => infos.value.find((info) => info.id === testId.value) ?? null,
);
/** 自测需要填写实际值的参数；系统参数不在这里填。 */
const testVariableParams = computed(() =>
  (selectedTest.value?.params ?? []).filter(
    (param) => param.source !== "system",
  ),
);
/** 当前算法是否声明了字节序系统参数。 */
const testHasEndian = computed(() =>
  (selectedTest.value?.params ?? []).some(
    (param) => param.source === "system" && param.name === "endian",
  ),
);

/** 把后端清单错误翻译成人话，避免把裸键名和哈希直接丢给用户。 */
function humanizeReason(reason: unknown): string {
  let text = String(reason ?? "");
  text = text
    .replace(/scriptSha256/gi, "脚本指纹")
    .replace(/apiVersion/gi, "接口版本")
    .replace(/schemaVersion/gi, "清单版本")
    .replace(/timeoutMs/gi, "超时时间")
    .replace(/memoryLimitBytes/gi, "内存上限")
    .replace(/maxOutputBytes/gi, "输出上限")
    .replace(/allowedLibs/gi, "允许的库");
  text = text.replace(
    /清单 [0-9a-f]{16,}，实际 [0-9a-f]{16,}/gi,
    "清单记录的指纹与脚本实际内容不一致",
  );
  text = text.replace(/\b[0-9a-f]{64}\b/gi, "（已省略）");
  if (/无法写回/.test(text)) {
    return text;
  }
  if (/脚本指纹\s*不符/.test(text)) {
    return "脚本内容与清单记录的指纹不一致：点「重载脚本」会自动更新指纹并生效；若目录只读，会跳过并说明原因。";
  }
  return text;
}

function messageOf(error: unknown): string {
  if (typeof error === "string") {
    return humanizeReason(error);
  }
  if (error && typeof error === "object" && "message" in error) {
    return humanizeReason((error as { message: unknown }).message);
  }
  return humanizeReason(error);
}

async function refresh(showLoading = true): Promise<void> {
  if (showLoading) {
    loading.value = true;
  }
  pageError.value = "";
  conflict.value = null;
  try {
    infos.value = await refreshAlgorithmOptions();
  } catch (error) {
    pageError.value = messageOf(error);
    infos.value = cachedAlgorithmInfos();
  } finally {
    loading.value = false;
  }
}

onMounted(() => {
  void refresh();
});

const stopDataListening = onDataChanged((payload) => {
  if (payload.source === "mcp" && payload.category === "algorithms") {
    void refresh(false);
  }
});

onUnmounted(stopDataListening);

watch(
  usableAlgorithms,
  (list) => {
    if (!list.some((info) => info.id === testId.value)) {
      testId.value = list[0]?.id ?? "";
    }
  },
  { immediate: true },
);

watch(
  selectedTest,
  (info) => {
    const next: Record<string, string> = {};
    for (const param of info?.params ?? []) {
      if (param.source === "system") {
        continue;
      }
      next[param.name] = testParams.value[param.name] ?? "";
    }
    testParams.value = next;
    testEndian.value = "BE";
    testResult.value = null;
    testError.value = "";
  },
  { immediate: true },
);

function widthLabel(info: AlgorithmInfo): string {
  return info.available ? `${info.width} 字节` : "—";
}

function paramSummary(info: AlgorithmInfo): string {
  const declared = info.params.filter((param) => param.source !== "system");
  if (declared.length === 0) {
    return "—";
  }
  return declared
    .map((param) => `${param.name}${param.required ? "*" : ""}`)
    .join("、");
}

/** 列表显示「算法目录名/脚本文件名」：目录名取算法 id，文件名取清单入口文件。 */
function scriptFileName(info: AlgorithmInfo): string {
  const name = (info.scriptPath ?? "").replace(/\\/g, "/").split("/").pop();
  const fileName = name && name.length > 0 ? name : "main.lua";
  return `${info.id}/${fileName}`;
}

/** 自测下拉的名称：显示名与 id 相同时不重复。 */
function testOptionLabel(info: AlgorithmInfo): string {
  return info.name.trim().toLowerCase() === info.id.toLowerCase()
    ? info.name
    : `${info.name}（${info.id}）`;
}

async function openDirectory(): Promise<void> {
  pageError.value = "";
  tip.value = "";
  try {
    await openAlgorithmsDir();
  } catch (error) {
    pageError.value = messageOf(error);
  }
}

function paramKindLabel(kind: string): string {
  switch (kind) {
    case "integer":
      return "整数";
    case "string":
      return "文本";
    case "bytes":
      return "HEX 字节";
    case "boolean":
      return "布尔值";
    default:
      return kind;
  }
}

function paramInputHint(param: AlgorithmParamDeclaration): string {
  return `${paramKindLabel(param.kind)}；这里填实际值，协议包里绑定的是变量名「${param.name}」，不是这里填的值。`;
}

function setTestParam(name: string, value: string): void {
  testParams.value = { ...testParams.value, [name]: value };
}

function openCreate(): void {
  createError.value = "";
  tip.value = "";
  createVisible.value = true;
}

function openTest(info: AlgorithmInfo): void {
  testError.value = "";
  testResult.value = null;
  testId.value = info.id;
  testVisible.value = true;
}

async function onCreate(): Promise<void> {
  createError.value = "";
  tip.value = "";
  const id = newId.value.trim();
  if (!id) {
    createError.value = "请填写算法 id（小写字母、数字、- 与 _）。";
    return;
  }
  creating.value = true;
  try {
    const info = await createAlgorithm(id, newName.value.trim() || undefined);
    tip.value = `已生成 ${scriptFileName(info)}，模板可直接自测；请用任意文本编辑器修改脚本，再点「重载脚本」生效。`;
    newId.value = "";
    newName.value = "";
    createVisible.value = false;
    await refresh(false);
  } catch (error) {
    createError.value = messageOf(error);
  } finally {
    creating.value = false;
  }
}

async function onReload(): Promise<void> {
  reloading.value = true;
  pageError.value = "";
  tip.value = "";
  conflict.value = null;
  try {
    const report = await reloadAlgorithms();
    updatedIds.value = new Set(report.updated);
    const skipped = report.skipped
      .map((item) => `${item.id}：${humanizeReason(item.reason)}`)
      .join("；");
    const updated = report.updated.length
      ? `，已自动更新 ${report.updated.length} 个脚本的指纹（${report.updated.join("、")}）`
      : "";
    tip.value = `重载脚本完成：成功 ${report.loaded.length} 个${updated}${
      skipped ? `，跳过 ${report.skipped.length} 个（${skipped}）` : ""
    }。`;
    await refresh(false);
  } catch (error) {
    pageError.value = messageOf(error);
  } finally {
    reloading.value = false;
  }
}

/** 从删除失败的错误里取出被引用的协议包 id。 */
function conflictPacksOf(error: unknown): string[] {
  if (!error || typeof error !== "object") {
    return [];
  }
  const payload = error as { code?: unknown; detail?: unknown };
  if (payload.code !== "ALGORITHM_CONFLICT") {
    return [];
  }
  const detail = payload.detail as { packs?: unknown } | null | undefined;
  const packs = Array.isArray(detail?.packs) ? detail.packs : [];
  return packs.filter((pack): pack is string => typeof pack === "string");
}

/** 把包 id 换成「包名（id）」，读不到摘要时退回 id。 */
async function describePacks(packIds: string[]): Promise<string[]> {
  try {
    const summaries = await listPacks();
    const names = new Map(summaries.map((pack) => [pack.id, pack.name]));
    return packIds.map((id) => {
      const name = names.get(id)?.trim() ?? "";
      return name !== "" && name !== id ? `${name}（${id}）` : id;
    });
  } catch {
    return packIds;
  }
}

async function onDelete(info: AlgorithmInfo): Promise<void> {
  pageError.value = "";
  tip.value = "";
  conflict.value = null;
  try {
    await ElMessageBox.confirm(
      `确定删除算法「${info.name}」（${info.id}）吗？目录 data/algorithms/${info.id} 会被移除；删除后可以在工具栏点「恢复默认算法」找回默认算法。`,
      "删除算法",
      {
        confirmButtonText: "删除",
        cancelButtonText: "取消",
        type: "warning",
      },
    );
  } catch {
    return;
  }
  try {
    await removeAlgorithm(info.id);
    tip.value = `已删除算法：${info.name}（${info.id}）。`;
    if (testId.value === info.id) {
      testId.value = "";
    }
    await refresh(false);
  } catch (error) {
    const packs = conflictPacksOf(error);
    if (packs.length > 0) {
      conflict.value = {
        algorithm: `${info.name}（${info.id}）`,
        packs: await describePacks(packs),
      };
      return;
    }
    pageError.value = messageOf(error);
  }
}

async function onRestoreDefaults(): Promise<void> {
  pageError.value = "";
  tip.value = "";
  conflict.value = null;
  try {
    await ElMessageBox.confirm(
      "恢复默认算法只会补回缺失的六个默认算法（XOR、SUM8、LRC、CRC16_MODBUS、CRC16_CCITT_FALSE、CRC32），不会覆盖你已有的算法或改过的脚本。如果你想重置某个默认算法，请先删除它再恢复。继续吗？",
      "恢复默认算法",
      {
        confirmButtonText: "恢复默认",
        cancelButtonText: "取消",
        type: "info",
      },
    );
  } catch {
    return;
  }
  restoring.value = true;
  try {
    const report = await restoreDefaultAlgorithms();
    updatedIds.value = new Set();
    const skipped = report.skipped
      .map((item) => `${item.id}：${humanizeReason(item.reason)}`)
      .join("；");
    if (report.restored.length > 0) {
      tip.value = `已补回 ${report.restored.length} 个默认算法：${report.restored.join("、")}。已有算法未改动。${
        skipped ? `另有 ${report.skipped.length} 个脚本未能加载（${skipped}）。` : ""
      }`;
    } else {
      tip.value = `默认算法都在，没有需要补回的；已有算法未改动。${
        skipped ? `有 ${report.skipped.length} 个脚本未能加载（${skipped}）。` : ""
      }`;
    }
    await refresh(false);
  } catch (error) {
    pageError.value = messageOf(error);
  } finally {
    restoring.value = false;
  }
}

async function onTest(): Promise<void> {
  testError.value = "";
  testResult.value = null;
  const info = selectedTest.value;
  if (!info) {
    testError.value = "请先选择要自测的算法。";
    return;
  }
  if (!testHex.value.trim()) {
    testError.value = "请先贴一段 HEX 输入，例如 01 03 00 00。";
    return;
  }
  for (const param of testVariableParams.value) {
    if (param.required && !(testParams.value[param.name] ?? "").trim()) {
      testError.value = `必填参数 ${param.name} 还没填实际值。`;
      return;
    }
  }
  const params: Record<string, unknown> = {};
  for (const param of testVariableParams.value) {
    const raw = (testParams.value[param.name] ?? "").trim();
    if (raw === "") {
      continue;
    }
    if (param.kind === "boolean") {
      params[param.name] =
        raw === "true" || raw === "1" || raw === "yes" || raw === "是";
    } else {
      params[param.name] = raw;
    }
  }
  if (testHasEndian.value) {
    params.endian = testEndian.value;
  }
  testing.value = true;
  try {
    testResult.value = await testAlgorithm(testId.value, testHex.value, params);
  } catch (error) {
    testError.value = messageOf(error);
  } finally {
    testing.value = false;
  }
}
</script>

<template>
  <section class="algo-manager">
    <div class="algo-manager__toolbar">
      <ElButton size="small" @click="openDirectory">打开目录</ElButton>
      <ElButton size="small" type="primary" @click="openCreate">新建算法</ElButton>
      <ElButton size="small" :loading="reloading" @click="onReload">重载脚本</ElButton>
      <ElButton size="small" :loading="restoring" @click="onRestoreDefaults">
        恢复默认算法
      </ElButton>
      <ElButton size="small" :loading="loading" @click="refresh()">刷新显示</ElButton>
      <span class="algo-manager__count">共 {{ infos.length }} 个</span>
    </div>

    <div class="algo-manager__hint">
      算法脚本放在 data/algorithms/&lt;id&gt;/main.lua；改完脚本点「重载脚本」即可生效，脚本指纹会自动更新。脚本参数在协议包里只绑定变量名；界面不内置编辑器。删除被协议包引用的算法会被拒绝，并列出是哪些包在使用。
    </div>

    <div v-if="pageError" class="algo-manager__error">{{ pageError }}</div>
    <div v-if="tip" class="algo-manager__tip">{{ tip }}</div>
    <div v-if="conflict" class="algo-manager__conflict">
      <div class="algo-manager__conflict-title">
        无法删除算法「{{ conflict.algorithm }}」：它正被 {{ conflict.packs.length }} 个协议包引用
      </div>
      <div class="algo-manager__conflict-packs">
        引用它的协议包：<span class="algo-manager__conflict-names">{{ conflict.packs.join("、") }}</span>
      </div>
      <div class="algo-manager__conflict-hint">
        请先在这些协议包里把校验算法换成别的算法并保存，再回来删除；这里不提供强制删除。
      </div>
    </div>

    <div class="algo-table">
      <div class="algo-table__head">
        <span>名称</span>
        <span>宽度</span>
        <span>参数</span>
        <span>状态与失败原因</span>
        <span>脚本文件</span>
        <span class="algo-table__actions-head">操作</span>
      </div>
      <div class="algo-table__scroll">
        <div v-if="infos.length === 0" class="algo-table__empty">
          <p>{{ loading ? "正在加载算法列表…" : "还没有算法。可以点「恢复默认算法」补回六个默认算法，或点「新建算法」写自己的脚本。" }}</p>
          <ElButton
            v-if="!loading"
            size="small"
            type="primary"
            plain
            :loading="restoring"
            @click="onRestoreDefaults"
          >
            恢复默认算法
          </ElButton>
        </div>
        <article
          v-for="info in infos"
          :key="info.id"
          class="algo-row"
        >
          <div class="algo-row__name">
            <span class="algo-row__title" :title="info.name">{{ info.name }}</span>
            <span class="algo-row__id" :title="info.id">{{ info.id }}</span>
          </div>
          <span class="algo-row__cell">{{ widthLabel(info) }}</span>
          <span class="algo-row__cell" :title="paramSummary(info)">
            {{ paramSummary(info) }}
          </span>
          <div class="algo-row__status">
            <div class="algo-row__tags">
              <ElTag
                v-if="updatedIds.has(info.id)"
                size="small"
                type="warning"
                title="本次重载脚本自动更新了清单中的脚本指纹"
              >
                脚本已变更
              </ElTag>
              <ElTag v-if="info.available" size="small" type="success">可用</ElTag>
              <ElTag v-else size="small" type="danger">加载失败</ElTag>
            </div>
            <span v-if="info.error" class="algo-row__reason">
              {{ humanizeReason(info.error) }}
            </span>
          </div>
          <span class="algo-row__file" :title="scriptFileName(info)">
            {{ scriptFileName(info) }}
          </span>
          <div class="algo-row__actions">
            <ElButton
              size="small"
              text
              :disabled="!info.available"
              @click="openTest(info)"
            >
              自测
            </ElButton>
            <ElButton size="small" text type="danger" @click="onDelete(info)">
              删除
            </ElButton>
          </div>
        </article>
      </div>
    </div>

    <ElDialog
      v-model="createVisible"
      title="新建算法"
      width="520px"
      :close-on-click-modal="false"
    >
      <div class="algo-dialog__body">
        <div class="algo-dialog__field">
          <span class="algo-dialog__label">算法 id</span>
          <ElInput
            v-model="newId"
            size="small"
            placeholder="例如 my_crc16"
            aria-label="新建算法 id"
          />
          <p class="algo-dialog__desc">
            只能用小写字母、数字、- 与 _；会作为脚本目录名 data/algorithms/&lt;id&gt;，不能与已有算法同名。
          </p>
        </div>
        <div class="algo-dialog__field">
          <span class="algo-dialog__label">显示名称</span>
          <ElInput
            v-model="newName"
            size="small"
            placeholder="例如 我的 CRC16（可留空）"
            aria-label="新建算法显示名称"
          />
          <p class="algo-dialog__desc">
            显示在协议包校验下拉里的名字；可留空，默认使用算法 id。
          </p>
        </div>
        <div class="algo-dialog__field">
          <span class="algo-dialog__label">生成模板</span>
          <p class="algo-dialog__desc algo-dialog__desc--block">
            点下方按钮会创建可运行的 main.lua 与清单（含参数声明），模板可以直接自测；改完脚本点「重载脚本」即可生效。
          </p>
        </div>
        <div v-if="createError" class="algo-dialog__error">{{ createError }}</div>
      </div>
      <template #footer>
        <ElButton size="small" @click="createVisible = false">取消</ElButton>
        <ElButton size="small" type="primary" :loading="creating" @click="onCreate">
          新建并生成模板
        </ElButton>
      </template>
    </ElDialog>

    <ElDialog
      v-model="testVisible"
      title="自测算法"
      width="620px"
      :close-on-click-modal="false"
    >
      <div class="algo-dialog__body">
        <div class="algo-dialog__field">
          <span class="algo-dialog__label">算法</span>
          <select v-model="testId" class="algo-dialog__select" aria-label="自测算法">
            <option value="">请选择算法</option>
            <option
              v-for="info in usableAlgorithms"
              :key="info.id"
              :value="info.id"
            >
              {{ testOptionLabel(info) }}
            </option>
          </select>
          <p class="algo-dialog__desc">
            只列出能正常加载的算法；加载失败的算法请先点「重载脚本」查看原因。
          </p>
        </div>
        <div class="algo-dialog__field">
          <span class="algo-dialog__label">HEX 输入</span>
          <ElInput
            v-model="testHex"
            size="small"
            type="textarea"
            :rows="3"
            placeholder="例如 01 03 00 00 00 0A"
            aria-label="自测 HEX 输入"
          />
          <p class="algo-dialog__desc">
            会先把这段 HEX 解码成字节再调用脚本；写错格式会直接提示。
          </p>
        </div>
        <div
          v-if="selectedTest && (testVariableParams.length > 0 || testHasEndian)"
          class="algo-dialog__params"
        >
          <span class="algo-dialog__params-head">参数实际值（不是协议包里的变量名）</span>
          <div class="algo-dialog__params-grid">
            <div v-if="testHasEndian" class="algo-dialog__field">
              <span class="algo-dialog__param-label">字节序</span>
              <select
                v-model="testEndian"
                class="algo-dialog__select"
                aria-label="自测字节序"
              >
                <option value="BE">大端（BE）</option>
                <option value="LE">小端（LE）</option>
              </select>
              <p class="algo-dialog__desc">
                自测时按这个字节序运行脚本；协议包里由校验设置里的字节序决定。
              </p>
            </div>
            <div
              v-for="param in testVariableParams"
              :key="param.name"
              class="algo-dialog__field"
            >
              <span class="algo-dialog__param-label">
                {{ param.name }}
                <ElTag v-if="param.required" size="small" type="warning">必填</ElTag>
                <ElTag v-if="param.secret" size="small" type="info">不会写入日志</ElTag>
              </span>
              <ElInput
                :model-value="testParams[param.name] ?? ''"
                size="small"
                :type="param.secret ? 'password' : 'text'"
                placeholder="填实际值"
                :aria-label="`自测参数${param.name}`"
                @update:model-value="(value: string) => setTestParam(param.name, value)"
              />
              <p class="algo-dialog__desc">{{ paramInputHint(param) }}</p>
            </div>
          </div>
        </div>
        <div v-if="testError" class="algo-dialog__error">
          失败原因：{{ testError }}
        </div>
        <div v-if="testResult" class="algo-dialog__result">
          <div>
            结果字节：<span class="algo-dialog__mono">{{ testResult.outputHex || "（空）" }}</span>
            （{{ testResult.size }} 字节）
          </div>
          <div>
            耗时：{{ testResult.elapsedMs.toFixed(2) }} ms；清单宽度：{{ testResult.width }} 字节。
          </div>
        </div>
      </div>
      <template #footer>
        <ElButton size="small" @click="testVisible = false">关闭</ElButton>
        <ElButton size="small" type="primary" :loading="testing" @click="onTest">
          跑一次自测
        </ElButton>
      </template>
    </ElDialog>
  </section>
</template>

<style scoped>
.algo-manager {
  display: flex;
  flex-direction: column;
  gap: 8px;
  height: 100%;
  min-height: 0;
  min-width: 0;
}

.algo-manager__toolbar {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
}

.algo-manager__toolbar :deep(.el-button + .el-button) {
  margin-left: 0;
}

.algo-manager__count {
  margin-left: auto;
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.algo-manager__hint {
  flex: none;
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-disabled);
}

.algo-manager__error {
  flex: none;
  font-size: 12px;
  line-height: 1.5;
  color: var(--nw-color-danger);
}

.algo-manager__tip {
  flex: none;
  padding: 5px 8px;
  border-radius: 6px;
  background: #eff5fe;
  color: #1d4ed8;
  font-size: 11px;
  line-height: 1.5;
}

.algo-manager__conflict {
  flex: none;
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 6px 8px;
  border-radius: 6px;
  background: #fef2f2;
  color: #b91c1c;
  font-size: 11px;
  line-height: 1.5;
}

.algo-manager__conflict-title {
  font-weight: 600;
}

.algo-manager__conflict-names {
  font-family: Consolas, monospace;
  overflow-wrap: anywhere;
}

.algo-manager__conflict-hint {
  color: #7f1d1d;
}

.algo-table {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--nw-border);
  border-radius: 6px;
  overflow: hidden;
}

.algo-table__head,
.algo-row {
  display: grid;
  grid-template-columns:
    minmax(140px, 1.35fr) 64px minmax(110px, 0.9fr)
    minmax(170px, 1.15fr) minmax(130px, 1.1fr) 96px;
  gap: 8px;
  align-items: start;
}

.algo-table__head {
  flex: none;
  padding: 6px 30px 6px 10px;
  background: #f8fafc;
  border-bottom: 1px solid var(--nw-border);
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.algo-table__actions-head {
  text-align: right;
}

.algo-table__scroll {
  flex: 1;
  min-height: 0;
  padding-right: 10px;
  overflow-y: scroll;
  overflow-x: hidden;
  scrollbar-gutter: stable;
}

.algo-table__scroll::-webkit-scrollbar {
  width: 10px;
}

.algo-table__scroll::-webkit-scrollbar-track {
  background: #f1f5f9;
}

.algo-table__scroll::-webkit-scrollbar-thumb {
  background: #b6c2d2;
  border: 2px solid #f1f5f9;
  border-radius: 5px;
}

.algo-table__scroll::-webkit-scrollbar-thumb:hover {
  background: #8fa0b5;
}

.algo-row {
  padding: 8px 10px;
  border-bottom: 1px solid var(--nw-border);
  background: var(--nw-bg-surface);
}

.algo-row:last-child {
  border-bottom: none;
}

.algo-row:hover {
  background: #fbfcfe;
}

.algo-row__name {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.algo-row__title,
.algo-row__id,
.algo-row__file {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.algo-row__title {
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.algo-row__id {
  font-family: Consolas, monospace;
  font-size: 10px;
  color: var(--nw-text-secondary);
}

.algo-row__cell {
  min-width: 0;
  padding-top: 2px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--nw-text-secondary);
}

.algo-row__cell :deep(.el-tag) {
  vertical-align: top;
}

.algo-row__status {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.algo-row__tags {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.algo-row__reason {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-color-danger);
  overflow-wrap: anywhere;
}

.algo-row__file {
  padding-top: 3px;
  font-family: Consolas, monospace;
  font-size: 10px;
  color: var(--nw-text-disabled);
}

.algo-row__actions {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: 0;
  min-width: 0;
}

.algo-row__actions :deep(.el-button) {
  padding: 3px 4px;
  min-width: 24px;
  height: 22px;
  font-size: 11px;
}

.algo-table__empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 16px;
  text-align: center;
  font-size: 12px;
  color: var(--nw-text-disabled);
}

.algo-table__empty p {
  margin: 0;
  line-height: 1.6;
}

.algo-dialog__body {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.algo-dialog__field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.algo-dialog__label {
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.algo-dialog__desc {
  margin: 0;
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.algo-dialog__desc--block {
  padding: 8px 10px;
  border: 1px dashed var(--nw-border);
  border-radius: 6px;
  background: #fbfcfd;
}

.algo-dialog__select {
  width: 100%;
  height: 28px;
  padding: 0 6px;
  border: 1px solid var(--el-border-color);
  border-radius: 4px;
  background: var(--nw-bg-surface);
  color: var(--nw-text-primary);
  font: inherit;
  font-size: 12px;
}

.algo-dialog__params {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 10px 12px;
  border: 1px dashed var(--nw-border);
  border-radius: 8px;
  background: #fbfcfd;
}

.algo-dialog__params-head {
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.algo-dialog__params-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 10px 12px;
}

.algo-dialog__param-label {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  font-size: 12px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.algo-dialog__error {
  padding: 6px 10px;
  border-radius: 6px;
  background: #fef2f2;
  color: var(--nw-color-danger);
  font-size: 12px;
  line-height: 1.5;
  overflow-wrap: anywhere;
}

.algo-dialog__result {
  padding: 8px 10px;
  border-radius: 6px;
  background: #dcfce7;
  color: #15803d;
  font-size: 12px;
  line-height: 1.6;
  overflow-wrap: anywhere;
}

.algo-dialog__mono {
  font-family: Consolas, monospace;
}
</style>
