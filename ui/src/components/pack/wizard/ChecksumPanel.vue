<script setup lang="ts">
/** 校验设置：算法、覆盖范围、写入位置与字节序，底层范围由后端概念推导。 */
import { computed, watch } from "vue";
import {
  ElButton,
  ElInput,
  ElOption,
  ElSelect,
  ElTag,
} from "element-plus";
import type { Endian } from "../../../types";
import {
  checksumWidth,
  isEndianFree,
  resolveChecksum,
  syncAutoChecksumRanges,
} from "../../../wizard/checksums";
import { numericFieldOffsets } from "../../../wizard/derive";
import {
  newWizardChecksum,
  type WizardChecksum,
  type WizardLayout,
  type WizardState,
} from "../../../wizard/model";
import {
  CHECKSUM_COVERAGE_OPTIONS,
  CHECKSUM_POSITION_OPTIONS,
  ENDIAN_OPTIONS,
  checksumAlgorithmOf,
  checksumAlgorithmOptions,
  isScriptAlgorithm,
} from "../../../wizard/options";

const props = defineProps<{
  state: WizardState;
  /** 嵌入折叠区：不再重复标题，去掉与字段表分隔的分隔线。 */
  embedded?: boolean;
  /** 独占页签整行：不需要顶部分隔线。 */
  standalone?: boolean;
}>();

const layouts = computed(() => props.state.layouts);

/** 字段表变化会影响帧头默认值，自动状态下随之刷新。 */
const layoutSignature = computed(() =>
  props.state.layouts
    .map((layout) =>
      layout.fields
        .map(
          (field) =>
            `${field.kind}:${field.length ?? ""}:${field.lengthFrom ?? ""}:${field.rest ? 1 : 0}`,
        )
        .join(","),
    )
    .join("|"),
);

watch(layoutSignature, () => {
  for (const checksum of props.state.checksums) {
    syncAutoChecksumRanges(checksum, props.state.layouts);
  }
});

function algorithmHint(checksum: WizardChecksum): string {
  return checksumAlgorithmOf(checksum.algorithm)?.hint ?? "";
}

/** 当前校验选中的算法是否来自脚本注册表。 */
function scriptAlgorithm(checksum: WizardChecksum): boolean {
  return isScriptAlgorithm(checksum.algorithm);
}

/** 脚本算法声明的参数列表。 */
function algorithmParams(checksum: WizardChecksum) {
  return checksumAlgorithmOf(checksum.algorithm)?.params ?? [];
}

/** 需要绑定协议包变量的参数；系统参数不在这里填写。 */
function variableParams(checksum: WizardChecksum) {
  return algorithmParams(checksum).filter((param) => param.source !== "system");
}

/** manifest 是否声明了 endian 系统参数；声明后才显示字节序下拉。 */
function hasEndianParam(checksum: WizardChecksum): boolean {
  return algorithmParams(checksum).some(
    (param) => param.source === "system" && param.name === "endian",
  );
}

/** 变量面板里已有的变量名，用于输入提示。 */
const variableNames = computed(() =>
  props.state.variables
    .map((variable) => variable.name.trim())
    .filter((name) => name !== ""),
);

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

/** 每个参数一句中文说明：做什么、去哪里定义变量、填错会怎样。 */
function paramHint(param: { name: string; kind: string; required: boolean }): string {
  const required = param.required ? "必填" : "可选";
  return `${required}，脚本按${paramKindLabel(param.kind)}读取这个参数的「${param.name}」；请到「变量」面板定义变量后，把变量名填在这里，填错类型或变量名不存在会导致保存被拦截。`;
}

/** 必填参数是否还没绑定变量名。 */
function missingRequired(checksum: WizardChecksum): string[] {
  return variableParams(checksum)
    .filter(
      (param) => param.required && !(checksum.params[param.name] ?? "").trim(),
    )
    .map((param) => param.name);
}

function setParam(
  checksum: WizardChecksum,
  name: string,
  value: string,
): void {
  checksum.params = { ...checksum.params, [name]: value };
}

function coverageHint(checksum: WizardChecksum): string {
  return (
    CHECKSUM_COVERAGE_OPTIONS.find(
      (option) => option.value === checksum.coverage,
    )?.hint ?? ""
  );
}

function positionHint(checksum: WizardChecksum): string {
  return (
    CHECKSUM_POSITION_OPTIONS.find(
      (option) => option.value === checksum.position,
    )?.hint ?? ""
  );
}

/** 把底层下标翻译成「第几字节」，负数表示从帧尾倒数。 */
function bytePosition(index: number): string {
  return index >= 0 ? `第 ${index + 1} 字节` : `倒数第 ${Math.abs(index)} 字节`;
}

/** 校验推导摘要：只讲覆盖哪里、写在哪里，不丢底层键名。 */
function checksumSummary(checksum: WizardChecksum): string {
  const def = resolveChecksum(checksum, props.state.layouts).def;
  if (!def) {
    return "";
  }
  const endian =
    isScriptAlgorithm(def.algorithm) && !hasEndianParam(checksum)
      ? "字节顺序由脚本决定"
      : isEndianFree(def.algorithm)
        ? "字节序无关"
        : def.endian === "LE"
          ? "小端写入"
          : "大端写入";
  return `覆盖${bytePosition(def.rangeFrom)}到${bytePosition(def.rangeTo)}（含两端），结果写在${bytePosition(def.writeOffset)}，共 ${def.writeBytes} 字节，${endian}。`;
}

function layoutOf(id: string | null): WizardLayout | null {
  if (!id) {
    return null;
  }
  return (
    props.state.layouts.find((layout) => layout.uid === id) ??
    props.state.layouts.find((layout) => layout.id === id) ??
    null
  );
}

function fieldLabel(layout: WizardLayout, index: number): string {
  const field = layout.fields[index];
  const offsets = numericFieldOffsets(layout.fields);
  const info = offsets[index];
  const offset = info.offset === null ? "变长后" : `偏移 ${info.offset}`;
  const length = info.length === null ? "变长" : `${info.length} 字节`;
  return `${field.nameZh || field.name}（${offset}，${length}）`;
}

function layoutOptions(): WizardLayout[] {
  return layouts.value.filter((layout) => !layout.readonly);
}

function checksumError(checksum: WizardChecksum): string | null {
  return resolveChecksum(checksum, props.state.layouts).error;
}

function addChecksum(): void {
  const checksum = newWizardChecksum();
  syncAutoChecksumRanges(checksum, props.state.layouts);
  props.state.checksums.push(checksum);
}

function setCoverage(checksum: WizardChecksum, coverage: string): void {
  checksum.coverage = coverage as WizardChecksum["coverage"];
  syncAutoChecksumRanges(checksum, props.state.layouts);
}

function removeChecksum(checksum: WizardChecksum): void {
  props.state.checksums = props.state.checksums.filter(
    (item) => item.uid !== checksum.uid,
  );
}

function setAlgorithm(checksum: WizardChecksum, algorithm: string): void {
  checksum.algorithm = algorithm;
  checksum.params = {};
  const width = checksumWidth(algorithm);
  if (isEndianFree(algorithm)) {
    checksum.endian = "NONE";
  } else if (checksum.endian === "NONE") {
    checksum.endian = "BE";
  }
  if (width === null) {
    return;
  }
  syncAutoChecksumRanges(checksum, props.state.layouts);
  if (checksum.position === "field") {
    const layout = layoutOf(checksum.positionLayoutId);
    if (layout && checksum.positionField) {
      const index = layout.fields.findIndex(
        (field) => field.name === checksum.positionField,
      );
      if (index >= 0) {
        const info = numericFieldOffsets(layout.fields)[index];
        if (info.length !== width) {
          checksum.positionField = null;
        }
      }
    }
  }
}

function setNumber(
  checksum: WizardChecksum,
  key: "headerBytes" | "tailBytes",
  value: string,
): void {
  const parsed = Number(value.trim());
  checksum[key] = Number.isFinite(parsed) && parsed >= 0 ? parsed : 0;
  if (key === "headerBytes") {
    checksum.headerAuto = false;
  } else {
    checksum.tailAuto = false;
  }
}

function setCoverageLayout(checksum: WizardChecksum, value: string): void {
  const layout = layoutOf(value);
  checksum.coverageLayoutId = layout?.uid ?? null;
  if (layout && layout.fields.length > 0) {
    if (!layout.fields.some((field) => field.name === checksum.startField)) {
      checksum.startField = layout.fields[0].name;
    }
    if (!layout.fields.some((field) => field.name === checksum.endField)) {
      checksum.endField = layout.fields[layout.fields.length - 1].name;
    }
  } else {
    checksum.startField = null;
    checksum.endField = null;
  }
}

function setPositionLayout(checksum: WizardChecksum, value: string): void {
  const layout = layoutOf(value);
  checksum.positionLayoutId = layout?.uid ?? null;
  if (layout && layout.fields.length > 0) {
    if (!layout.fields.some((field) => field.name === checksum.positionField)) {
      checksum.positionField = layout.fields[0].name;
    }
  } else {
    checksum.positionField = null;
  }
}

function setEndian(checksum: WizardChecksum, value: string): void {
  checksum.endian = value as Endian;
}
</script>

<template>
  <section
    class="checksum-panel"
    :class="{
      'checksum-panel--embedded': embedded,
      'checksum-panel--standalone': standalone,
    }"
  >
    <header class="checksum-panel__head">
      <span>{{ embedded ? `共 ${state.checksums.length} 项` : `校验设置（${state.checksums.length}）` }}</span>
      <ElButton size="small" type="primary" plain @click="addChecksum">
        添加校验
      </ElButton>
    </header>
    <div class="checksum-panel__hint">
      选择算法、覆盖第几字节到第几字节、结果写在哪里即可；具体字节位置由向导自动换算，不需要手填偏移。选错算法或覆盖范围会导致拆解时校验不通过。
    </div>

    <div v-if="state.checksums.length === 0" class="checksum-panel__empty">
      暂无包级校验，点击「添加校验」。
    </div>

    <article
      v-for="(checksum, index) in state.checksums"
      :key="checksum.uid"
      class="checksum-card"
    >
      <div class="checksum-card__head">
        <span>校验 {{ index + 1 }}</span>
        <ElTag v-if="checksum.readonlyReason" size="small" type="warning">
          只读 · 高级模式编辑
        </ElTag>
        <ElButton
          size="small"
          text
          type="danger"
          :disabled="!!checksum.readonlyReason"
          @click="removeChecksum(checksum)"
        >
          删除
        </ElButton>
      </div>

      <div v-if="checksum.readonlyReason" class="checksum-card__notice">
        {{ checksum.readonlyReason }}，保存时原样保留。
        <pre class="checksum-card__raw">{{
          JSON.stringify(checksum.raw, null, 2)
        }}</pre>
      </div>

      <div v-else class="checksum-grid">
        <label class="checksum-item">
          <span>名称</span>
          <ElInput
            :model-value="checksum.name"
            size="small"
            :aria-label="`校验名称${index + 1}`"
            @update:model-value="(value: string) => (checksum.name = value)"
          />
        </label>
        <label class="checksum-item">
          <span>算法</span>
          <select
            class="checksum-select"
            :aria-label="`校验算法${index + 1}`"
            :value="checksumAlgorithmOf(checksum.algorithm)?.value ?? checksum.algorithm"
            @change="(event: Event) => setAlgorithm(checksum, (event.target as HTMLSelectElement).value)"
          >
            <option
              v-for="option in checksumAlgorithmOptions()"
              :key="option.value"
              :value="option.value"
              :disabled="!option.available"
            >
              {{ option.label }}
            </option>
          </select>
          <span class="checksum-item__hint">{{ algorithmHint(checksum) }}</span>
        </label>

        <div
          v-if="variableParams(checksum).length > 0"
          class="checksum-params"
        >
          <div class="checksum-params__intro">
            参数绑定：下面填的是协议包变量名，不是参数值。自测请到「设置 → 算法」里填实际值；保存协议包时这里只绑定变量名。
          </div>
          <div v-if="missingRequired(checksum).length > 0" class="checksum-params__missing">
            必填参数还没绑定变量名：{{ missingRequired(checksum).join("、") }}
          </div>
          <div class="checksum-params__grid">
            <label
              v-for="param in variableParams(checksum)"
              :key="param.name"
              class="checksum-params__item"
            >
              <span class="checksum-params__label">
                {{ param.name }}
                <ElTag v-if="param.required" size="small" type="warning">必填</ElTag>
                <ElTag v-if="param.secret" size="small" type="info">不会写入日志</ElTag>
              </span>
              <ElInput
                :model-value="checksum.params[param.name] ?? ''"
                size="small"
                placeholder="填协议包变量名"
                :list="`checksum-vars-${checksum.uid}-${param.name}`"
                :aria-label="`校验参数${param.name}绑定变量名`"
                @update:model-value="(value: string) => setParam(checksum, param.name, value)"
              />
              <datalist :id="`checksum-vars-${checksum.uid}-${param.name}`">
                <option v-for="name in variableNames" :key="name" :value="name" />
              </datalist>
              <span class="checksum-item__hint">{{ paramHint(param) }}</span>
              <span
                v-if="param.required && !(checksum.params[param.name] ?? '').trim()"
                class="checksum-params__required"
              >
                必填参数未填：请填变量名。
              </span>
            </label>
          </div>
        </div>
        <label class="checksum-item">
          <span>覆盖范围</span>
          <ElSelect
            :model-value="checksum.coverage"
            size="small"
            class="checksum-select--el"
            :aria-label="`校验覆盖范围${index + 1}`"
            @update:model-value="(value: string) => setCoverage(checksum, value)"
          >
            <ElOption
              v-for="option in CHECKSUM_COVERAGE_OPTIONS.filter((item) => item.value !== 'preserved')"
              :key="option.value"
              :label="option.label"
              :value="option.value"
            />
          </ElSelect>
          <span class="checksum-item__hint">{{ coverageHint(checksum) }}</span>
        </label>
        <label v-if="checksum.coverage === 'header' || checksum.coverage === 'headTail'" class="checksum-item">
          <span>去掉开头 N 字节</span>
          <div class="checksum-item__row">
            <ElInput
              :model-value="String(checksum.headerBytes)"
              size="small"
              placeholder="例如 2"
              title="从帧首跳过多少个字节再开始算校验；填大了会把有效内容排除在外。"
              :aria-label="`校验去掉首字节数${index + 1}`"
              @update:model-value="(value: string) => setNumber(checksum, 'headerBytes', value)"
            />
            <ElTag v-if="checksum.headerAuto" size="small" type="info">自动</ElTag>
          </div>
          <span class="checksum-item__hint">
            自动取第一个定长字段的长度；手改后以你填的为准。
          </span>
        </label>
        <label v-if="checksum.coverage === 'headTail'" class="checksum-item">
          <span>去掉结尾 M 字节</span>
          <div class="checksum-item__row">
            <ElInput
              :model-value="String(checksum.tailBytes)"
              size="small"
              placeholder="至少等于算法宽度"
              title="从帧尾跳过多少个字节；M 不能小于校验算法宽度，否则覆盖范围无效。"
              :aria-label="`校验去掉尾字节数${index + 1}`"
              @update:model-value="(value: string) => setNumber(checksum, 'tailBytes', value)"
            />
            <ElTag v-if="checksum.tailAuto" size="small" type="info">自动</ElTag>
          </div>
          <span class="checksum-item__hint">
            自动取校验算法宽度；手改后以你填的为准。
          </span>
        </label>
        <template v-if="checksum.coverage === 'fields'">
          <label class="checksum-item">
            <span>覆盖布局</span>
            <select
              class="checksum-select"
              :aria-label="`校验覆盖布局${index + 1}`"
              :value="layoutOf(checksum.coverageLayoutId)?.uid ?? ''"
              @change="(event: Event) => setCoverageLayout(checksum, (event.target as HTMLSelectElement).value)"
            >
              <option value="">请选择布局</option>
              <option v-for="layout in layoutOptions()" :key="layout.uid" :value="layout.uid">
                {{ layout.name || layout.id }}
              </option>
            </select>
          </label>
          <label class="checksum-item">
            <span>起始字段</span>
            <select
              class="checksum-select"
              :aria-label="`校验起始字段${index + 1}`"
              :value="checksum.startField ?? ''"
              @change="(event: Event) => (checksum.startField = (event.target as HTMLSelectElement).value || null)"
            >
              <option value="">请选择字段</option>
              <option
                v-for="(field, fieldIndex) in layoutOf(checksum.coverageLayoutId)?.fields ?? []"
                :key="field.name"
                :value="field.name"
              >
                {{ fieldLabel(layoutOf(checksum.coverageLayoutId)!, fieldIndex) }}
              </option>
            </select>
          </label>
          <label class="checksum-item">
            <span>结束字段</span>
            <select
              class="checksum-select"
              :aria-label="`校验结束字段${index + 1}`"
              :value="checksum.endField ?? ''"
              @change="(event: Event) => (checksum.endField = (event.target as HTMLSelectElement).value || null)"
            >
              <option value="">请选择字段</option>
              <option
                v-for="(field, fieldIndex) in layoutOf(checksum.coverageLayoutId)?.fields ?? []"
                :key="field.name"
                :value="field.name"
              >
                {{ fieldLabel(layoutOf(checksum.coverageLayoutId)!, fieldIndex) }}
              </option>
            </select>
          </label>
        </template>

        <label class="checksum-item">
          <span>写入位置</span>
          <select
            class="checksum-select"
            :aria-label="`校验写入位置${index + 1}`"
            :value="checksum.position"
            @change="(event: Event) => (checksum.position = (event.target as HTMLSelectElement).value as WizardChecksum['position'])"
          >
            <option
              v-for="option in CHECKSUM_POSITION_OPTIONS.filter((item) => item.value !== 'preserved')"
              :key="option.value"
              :value="option.value"
            >
              {{ option.label }}
            </option>
          </select>
          <span class="checksum-item__hint">{{ positionHint(checksum) }}</span>
        </label>
        <template v-if="checksum.position === 'field'">
          <label class="checksum-item">
            <span>写入布局</span>
            <select
              class="checksum-select"
              :aria-label="`校验写入布局${index + 1}`"
              :value="layoutOf(checksum.positionLayoutId)?.uid ?? ''"
              @change="(event: Event) => setPositionLayout(checksum, (event.target as HTMLSelectElement).value)"
            >
              <option value="">请选择布局</option>
              <option v-for="layout in layoutOptions()" :key="layout.uid" :value="layout.uid">
                {{ layout.name || layout.id }}
              </option>
            </select>
          </label>
          <label class="checksum-item">
            <span>写入字段</span>
            <select
              class="checksum-select"
              :aria-label="`校验写入字段${index + 1}`"
              :value="checksum.positionField ?? ''"
              @change="(event: Event) => (checksum.positionField = (event.target as HTMLSelectElement).value || null)"
            >
              <option value="">请选择字段</option>
              <option
                v-for="(field, fieldIndex) in layoutOf(checksum.positionLayoutId)?.fields ?? []"
                :key="field.name"
                :value="field.name"
              >
                {{ fieldLabel(layoutOf(checksum.positionLayoutId)!, fieldIndex) }}
              </option>
            </select>
          </label>
        </template>

        <label class="checksum-item">
          <span>字节序</span>
          <template v-if="scriptAlgorithm(checksum) && !hasEndianParam(checksum)">
            <span class="checksum-static">无需选择：脚本自己决定字节顺序。</span>
            <span class="checksum-item__hint">
              这个脚本没有声明字节序系统参数，返回的是最终上线字节，大小端已经在脚本里处理，所以这里不提供字节序选项。
            </span>
          </template>
          <template v-else>
            <select
              v-if="!isEndianFree(checksum.algorithm)"
              class="checksum-select"
              :aria-label="`校验字节序${index + 1}`"
              :value="checksum.endian === 'LE' ? 'LE' : 'BE'"
              @change="(event: Event) => setEndian(checksum, (event.target as HTMLSelectElement).value)"
            >
              <option
                v-for="option in ENDIAN_OPTIONS"
                :key="option.value"
                :value="option.value"
              >
                {{ option.label }}
              </option>
            </select>
            <span v-else class="checksum-static">无需选择（该算法与字节序无关）</span>
            <span class="checksum-item__hint">
              {{
                scriptAlgorithm(checksum)
                  ? "这个脚本声明了字节序系统参数，大小端由这里决定，并作为系统参数传给脚本。"
                  : "校验值按原样写入；只有 CRC 这类多字节结果才需要区分大小端。"
              }}
            </span>
          </template>
        </label>
      </div>

      <div v-if="checksumError(checksum)" class="checksum-card__error">
        {{ checksumError(checksum) }}
      </div>
      <div v-else class="checksum-card__summary">
        推导：{{ checksumSummary(checksum) }}（位置从第 1 字节开始数，负数表示从帧尾倒数）
      </div>
    </article>
  </section>
</template>

<style scoped>
.checksum-panel {
  display: flex;
  flex-direction: column;
  gap: 6px;
  border-top: 1px dashed var(--nw-border);
  padding-top: 8px;
  margin-top: 8px;
}

.checksum-panel--embedded,
.checksum-panel--standalone {
  border-top: none;
  padding-top: 0;
  margin-top: 0;
}

.checksum-panel__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 600;
}

.checksum-panel__hint,
.checksum-panel__empty {
  font-size: 11px;
  color: var(--nw-text-disabled);
}

.checksum-panel__empty {
  padding: 10px;
  text-align: center;
}

.checksum-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 7px 8px;
  background: #fbfcfd;
}

.checksum-card__head {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 600;
}

.checksum-card__head .el-button {
  margin-left: auto;
}

.checksum-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(217px, 100%), 1fr));
  gap: 6px 8px;
  margin-top: 6px;
}

.checksum-params {
  grid-column: 1 / -1;
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding: 6px 8px;
  border: 1px dashed var(--nw-border);
  border-radius: 6px;
  background: #f8fafc;
}

.checksum-params__intro {
  font-size: 11px;
  line-height: 1.5;
  color: #1d4ed8;
}

.checksum-params__missing {
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-color-danger);
}

.checksum-params__grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(217px, 100%), 1fr));
  gap: 6px 8px;
}

.checksum-params__item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.checksum-params__label {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  font-weight: 600;
  color: var(--nw-text-primary);
}

.checksum-params__required {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-color-danger);
}

.checksum-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 11px;
  color: var(--nw-text-secondary);
  min-width: 0;
}

.checksum-item__row {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.checksum-item__row :deep(.el-input) {
  flex: 1;
  min-width: 0;
}

.checksum-item__row :deep(.el-tag) {
  flex: none;
}

.checksum-select {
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

.checksum-select--el {
  width: 100%;
}

.checksum-static {
  font-size: 12px;
  color: var(--nw-text-disabled);
  padding-top: 4px;
}

.checksum-item__hint {
  font-size: 10px;
  line-height: 1.4;
  color: var(--nw-text-disabled);
}

.checksum-card__summary {
  margin-top: 5px;
  font-size: 11px;
  line-height: 1.5;
  color: var(--nw-text-secondary);
}

.checksum-card__error {
  margin-top: 5px;
  color: var(--nw-color-danger);
  font-size: 11px;
}

.checksum-card__notice {
  padding: 6px;
  border-radius: 6px;
  background: #fdf3e7;
  color: #b45309;
  font-size: 11px;
  line-height: 1.5;
}

.checksum-card__raw {
  margin: 4px 0 0;
  white-space: pre-wrap;
  font-family: Consolas, monospace;
  font-size: 11px;
}
</style>
