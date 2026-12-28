<script setup lang="ts">
/** 协议包编辑器：结构化编辑包级信息、连接默认值、分帧、命令、布局、模板、变量、校验与规则。 */
import { computed, ref, watch } from "vue";
import {
  ElAlert,
  ElButton,
  ElCheckbox,
  ElInput,
  ElInputNumber,
  ElMessageBox,
  ElOption,
  ElSelect,
  ElTabPane,
  ElTabs,
} from "element-plus";
import LayoutEditor from "./LayoutEditor.vue";
import RuleList from "./RuleList.vue";
import TemplateList from "./TemplateList.vue";
import { validatePack } from "../../api/commands";
import { useEvents } from "../../composables/useEvents";
import { buildGuideSkeleton } from "../../wizard/guide";
import {
  CONNECTION_PROTOCOL_OPTIONS,
  DIRECTION_OPTIONS,
  ENDIAN_OPTIONS,
  ENDIAN_OPTIONS_WITH_NONE,
  FRAMING_KIND_OPTIONS,
  INT_KIND_OPTIONS,
  SEND_MODE_OPTIONS,
  VARIABLE_KIND_OPTIONS,
  checksumAlgorithmOptions,
} from "../../wizard/options";
import type {
  Direction,
  Endian,
  IntKind,
  PackValidation,
  ProtocolPack,
  SendMode,
  VariableKind,
} from "../../types";

const props = defineProps<{
  pack: ProtocolPack;
  guide: string;
  saving: boolean;
}>();

const emit = defineEmits<{
  (event: "save", pack: ProtocolPack, guide: string): void;
  (event: "update:guide", guide: string): void;
}>();

const { reportError } = useEvents();

const draft = computed(() => props.pack);
const guideText = ref(props.guide);
const activeTab = ref("basic");
const validation = ref<PackValidation | null>(null);
const connectionParamsText = ref("");
const connectionParamsError = ref("");
const framingParamsText = ref("");
const framingParamsError = ref("");
const metadataText = ref("");
const metadataError = ref("");

function clonePack(pack: ProtocolPack): ProtocolPack {
  return JSON.parse(JSON.stringify(pack)) as ProtocolPack;
}

function scalarText(value: unknown): string {
  if (value === undefined || value === null) {
    return "";
  }
  if (typeof value === "string") {
    return value;
  }
  return JSON.stringify(value);
}

function parseScalar(text: string): unknown {
  const trimmed = text.trim();
  if (!trimmed) {
    return null;
  }
  try {
    return JSON.parse(trimmed);
  } catch {
    return text;
  }
}

function resetJsonTexts(): void {
  connectionParamsText.value = draft.value.connection
    ? JSON.stringify(draft.value.connection.params ?? {}, null, 2)
    : "";
  connectionParamsError.value = "";
  framingParamsText.value = draft.value.framing
    ? JSON.stringify(draft.value.framing.params ?? {}, null, 2)
    : "";
  framingParamsError.value = "";
  metadataText.value = JSON.stringify(draft.value.metadata ?? {}, null, 2);
  metadataError.value = "";
}

watch(
  () => props.pack,
  () => {
    validation.value = null;
    resetJsonTexts();
  },
  { immediate: true },
);

watch(
  () => props.guide,
  (value) => {
    guideText.value = value;
  },
);

function onGuideInput(value: string): void {
  guideText.value = value;
  emit("update:guide", value);
}

async function onGenerateGuideSkeleton(): Promise<void> {
  const skeleton = buildGuideSkeleton(clonePack(draft.value));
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

resetJsonTexts();

function parseObject(text: string): Record<string, unknown> | null {
  const trimmed = text.trim();
  if (!trimmed) {
    return {};
  }
  const parsed = JSON.parse(trimmed) as unknown;
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("必须是 JSON 对象");
  }
  return parsed as Record<string, unknown>;
}

function commitConnectionParams(text: string): void {
  connectionParamsText.value = text;
  connectionParamsError.value = "";
  if (!draft.value.connection) {
    return;
  }
  try {
    draft.value.connection.params = parseObject(text) ?? {};
  } catch (error) {
    connectionParamsError.value = `连接参数 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

function commitFramingParams(text: string): void {
  framingParamsText.value = text;
  framingParamsError.value = "";
  if (!draft.value.framing) {
    return;
  }
  try {
    draft.value.framing.params = parseObject(text) ?? {};
  } catch (error) {
    framingParamsError.value = `分帧参数 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

function commitMetadata(text: string): void {
  metadataText.value = text;
  metadataError.value = "";
  try {
    draft.value.metadata = parseObject(text) ?? {};
  } catch (error) {
    metadataError.value = `元数据 JSON 非法：${
      error instanceof Error ? error.message : String(error)
    }`;
  }
}

function toggleConnection(enabled: boolean | string | number): void {
  if (enabled) {
    draft.value.connection = {
      protocol: "tcp_client",
      params: {},
      defaultSendMode: null,
    };
  } else {
    draft.value.connection = null;
  }
  resetJsonTexts();
}

function toggleCommandExtractor(enabled: boolean | string | number): void {
  if (enabled) {
    draft.value.command = {
      offset: 0,
      length: 1,
      endian: "BE",
      kind: "U8",
    };
  } else {
    draft.value.command = null;
  }
}

function setFramingKind(kind: string): void {
  if (!kind) {
    draft.value.framing = null;
  } else if (!draft.value.framing) {
    draft.value.framing = { kind, params: {} };
  } else {
    draft.value.framing.kind = kind;
  }
  framingParamsText.value = draft.value.framing
    ? JSON.stringify(draft.value.framing.params ?? {}, null, 2)
    : "";
}

function addCommand(): void {
  draft.value.commands.push({
    code: "",
    nameZh: "",
    nameEn: null,
    direction: null,
  });
}

function removeCommand(index: number): void {
  draft.value.commands.splice(index, 1);
}

function addVariable(): void {
  draft.value.variables.push({
    name: "",
    kind: "CONSTANT",
    value: "",
    initial: null,
    wrap: null,
    prompt: null,
  });
}

function removeVariable(index: number): void {
  draft.value.variables.splice(index, 1);
}

function addChecksum(): void {
  draft.value.checksums.push({
    name: "",
    algorithm: "SUM8",
    rangeFrom: 0,
    rangeTo: -1,
    writeOffset: -1,
    writeBytes: 1,
    endian: "NONE",
  });
}

function removeChecksum(index: number): void {
  draft.value.checksums.splice(index, 1);
}

async function runValidate(): Promise<boolean> {
  if (!guideText.value.trim()) {
    validation.value = {
      valid: false,
      errors: [
        {
          code: "PACK_INVALID",
          message: "使用说明正文不能为空，请填写或点击「按当前包生成骨架」。",
        },
      ],
    };
    return false;
  }
  try {
    validation.value = await validatePack(
      clonePack(draft.value),
      guideText.value,
    );
    return validation.value.valid;
  } catch (error) {
    reportError(error);
    return false;
  }
}

async function save(): Promise<void> {
  if (!(await runValidate())) {
    return;
  }
  emit("save", clonePack(draft.value), guideText.value);
}
</script>

<template>
  <section class="pack-editor">
    <header class="pack-editor__head">
      <div class="pack-editor__title">
        <span>{{ draft.name || "未命名协议包" }}</span>
        <span class="pack-editor__id">{{ draft.id }}</span>
      </div>
      <div class="pack-editor__actions">
        <ElButton size="small" @click="runValidate">校验</ElButton>
        <ElButton size="small" type="primary" :loading="saving" @click="save">
          保存
        </ElButton>
      </div>
    </header>

    <ElAlert
      v-if="validation"
      class="pack-editor__alert"
      :title="
        validation.valid
          ? (validation.warnings?.length ?? 0) > 0
            ? '协议包校验通过（有提示）'
            : '协议包校验通过'
          : '协议包校验未通过'
      "
      :type="
        validation.valid
          ? (validation.warnings?.length ?? 0) > 0
            ? 'warning'
            : 'success'
          : 'error'
      "
      :closable="true"
      @close="validation = null"
    >
      <ul v-if="!validation.valid" class="pack-editor__errors">
        <li v-for="(error, index) in validation.errors" :key="index">
          {{ error.code }}：{{ error.message }}
        </li>
      </ul>
      <ul v-else-if="(validation.warnings?.length ?? 0) > 0" class="pack-editor__errors">
        <li v-for="(warning, index) in validation.warnings" :key="index">
          {{ warning }}
        </li>
      </ul>
    </ElAlert>

    <ElTabs v-model="activeTab" class="pack-editor__tabs">
      <ElTabPane label="基本信息" name="basic">
        <div class="form-grid">
          <label class="form-item">
            <span>协议包 ID（只读）</span>
            <ElInput :model-value="draft.id" size="small" readonly />
          </label>
          <label class="form-item">
            <span>名称</span>
            <ElInput
              :model-value="draft.name"
              size="small"
              @update:model-value="(value: string) => (draft.name = value)"
            />
          </label>
          <label class="form-item">
            <span>版本</span>
            <ElInput
              :model-value="draft.version"
              size="small"
              @update:model-value="(value: string) => (draft.version = value)"
            />
          </label>
          <label class="form-item">
            <span>协议标识</span>
            <ElInput
              :model-value="draft.protocol"
              size="small"
              @update:model-value="(value: string) => (draft.protocol = value)"
            />
          </label>
          <label class="form-item form-item--wide">
            <span>说明</span>
            <ElInput
              :model-value="draft.description ?? ''"
              type="textarea"
              :rows="2"
              size="small"
              @update:model-value="(value: string) => (draft.description = value || null)"
            />
          </label>
          <div class="form-item form-item--wide">
            <div class="guide-editor__head">
              <span>使用说明（必填，Markdown，不限长度，保存为 {{ draft.guide || `${draft.id}.md` }}）</span>
              <ElButton size="small" plain @click="onGenerateGuideSkeleton">
                按当前包生成骨架
              </ElButton>
            </div>
            <div class="form-hint">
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
          <label class="form-item form-item--wide">
            <span>元数据 JSON（示例包需包含 "fictional": true）</span>
            <ElInput
              v-model="metadataText"
              type="textarea"
              :rows="4"
              size="small"
              @change="commitMetadata"
            />
          </label>
        </div>
        <div v-if="metadataError" class="form-error">{{ metadataError }}</div>
      </ElTabPane>

      <ElTabPane label="连接与分帧" name="connection">
        <div class="form-section">
          <div class="form-section__head">
            <span>连接默认值</span>
            <ElCheckbox
              :model-value="!!draft.connection"
              @update:model-value="toggleConnection"
            >
              启用
            </ElCheckbox>
          </div>
          <template v-if="draft.connection">
            <div class="form-grid">
              <label class="form-item">
                <span>默认协议</span>
                <ElSelect
                  :model-value="draft.connection.protocol ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (draft.connection!.protocol = value || null)"
                >
                  <ElOption
                    v-for="option in CONNECTION_PROTOCOL_OPTIONS"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
              <label class="form-item">
                <span>默认发送方式</span>
                <ElSelect
                  :model-value="draft.connection.defaultSendMode ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (draft.connection!.defaultSendMode = value === '' ? null : (value as SendMode))"
                >
                  <ElOption label="不指定" value="" />
                  <ElOption
                    v-for="option in SEND_MODE_OPTIONS"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
              <label class="form-item form-item--wide">
                <span>默认参数 JSON</span>
                <ElInput
                  v-model="connectionParamsText"
                  type="textarea"
                  :rows="4"
                  size="small"
                  @change="commitConnectionParams"
                />
              </label>
            </div>
            <div v-if="connectionParamsError" class="form-error">
              {{ connectionParamsError }}
            </div>
          </template>
        </div>

        <div class="form-section">
          <div class="form-section__head">
            <span>分帧</span>
            <ElSelect
              :model-value="draft.framing?.kind ?? ''"
              size="small"
              class="framing-select"
              @update:model-value="setFramingKind"
            >
              <ElOption
                v-for="option in FRAMING_KIND_OPTIONS"
                :key="option.value"
                :label="option.label"
                :value="option.value"
              />
            </ElSelect>
          </div>
          <template v-if="draft.framing">
            <ElInput
              v-model="framingParamsText"
              type="textarea"
              :rows="6"
              size="small"
              @change="commitFramingParams"
            />
            <div v-if="framingParamsError" class="form-error">
              {{ framingParamsError }}
            </div>
            <div class="form-hint">
              参数键：LENGTH_PREFIX 使用 lengthOffset / lengthBytes / lengthEndian /
              lengthIncludesHeader / lengthIncludesLengthField / lengthAdjust /
              maxFrameBytes；LINE 使用 delimiterHex / keepDelimiter / maxFrameBytes。
            </div>
          </template>
        </div>

        <div class="form-section">
          <div class="form-section__head">
            <span>命令码提取器</span>
            <ElCheckbox
              :model-value="!!draft.command"
              @update:model-value="toggleCommandExtractor"
            >
              启用
            </ElCheckbox>
          </div>
          <div v-if="draft.command" class="form-grid">
            <label class="form-item">
              <span>偏移</span>
              <ElInputNumber
                :model-value="draft.command.offset"
                :min="0"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (draft.command!.offset = value ?? 0)"
              />
            </label>
            <label class="form-item">
              <span>长度</span>
              <ElInputNumber
                :model-value="draft.command.length"
                :min="1"
                :max="8"
                size="small"
                controls-position="right"
                @update:model-value="(value: number | undefined) => (draft.command!.length = value ?? 1)"
              />
            </label>
            <label class="form-item">
              <span>字节序</span>
              <ElSelect
                :model-value="draft.command.endian"
                size="small"
                @update:model-value="(value: Endian) => (draft.command!.endian = value)"
              >
                <ElOption
                  v-for="option in ENDIAN_OPTIONS"
                  :key="option.value"
                  :label="option.label"
                  :value="option.value"
                />
              </ElSelect>
            </label>
            <label class="form-item">
              <span>整数类型</span>
              <ElSelect
                :model-value="draft.command.kind"
                size="small"
                @update:model-value="(value: IntKind) => (draft.command!.kind = value)"
              >
                <ElOption
                  v-for="option in INT_KIND_OPTIONS"
                  :key="option.value"
                  :label="option.label"
                  :value="option.value"
                />
              </ElSelect>
            </label>
          </div>
        </div>
      </ElTabPane>

      <ElTabPane label="命令字典" name="commands">
        <div class="form-section">
          <div class="form-section__head">
            <span>命令（{{ draft.commands.length }}）</span>
            <ElButton size="small" @click="addCommand">添加命令</ElButton>
          </div>
          <div v-if="draft.commands.length === 0" class="form-empty">暂无命令。</div>
          <div
            v-for="(command, index) in draft.commands"
            :key="index"
            class="row-card"
          >
            <div class="form-grid">
              <label class="form-item">
                <span>命令码（十进制文本）</span>
                <ElInput
                  :model-value="command.code"
                  size="small"
                  @update:model-value="(value: string) => (command.code = value)"
                />
              </label>
              <label class="form-item">
                <span>中文名</span>
                <ElInput
                  :model-value="command.nameZh"
                  size="small"
                  @update:model-value="(value: string) => (command.nameZh = value)"
                />
              </label>
              <label class="form-item">
                <span>英文名</span>
                <ElInput
                  :model-value="command.nameEn ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (command.nameEn = value || null)"
                />
              </label>
              <label class="form-item">
                <span>方向</span>
                <ElSelect
                  :model-value="command.direction ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (command.direction = value === '' ? null : (value as Direction))"
                >
                  <ElOption
                    v-for="option in DIRECTION_OPTIONS"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
            </div>
            <div class="row-card__actions">
              <ElButton size="small" text type="danger" @click="removeCommand(index)">
                删除命令
              </ElButton>
            </div>
          </div>
        </div>
      </ElTabPane>

      <ElTabPane label="布局与字段" name="layouts">
        <LayoutEditor :layouts="draft.layouts" :pack-id="draft.id" />
      </ElTabPane>

      <ElTabPane label="模板" name="templates">
        <TemplateList :templates="draft.templates" :layouts="draft.layouts" />
      </ElTabPane>

      <ElTabPane label="变量" name="variables">
        <div class="form-section">
          <div class="form-section__head">
            <span>协议包变量（{{ draft.variables.length }}）</span>
            <ElButton size="small" @click="addVariable">添加变量</ElButton>
          </div>
          <div v-if="draft.variables.length === 0" class="form-empty">暂无变量。</div>
          <div
            v-for="(variable, index) in draft.variables"
            :key="index"
            class="row-card"
          >
            <div class="form-grid">
              <label class="form-item">
                <span>变量名</span>
                <ElInput
                  :model-value="variable.name"
                  size="small"
                  @update:model-value="(value: string) => (variable.name = value)"
                />
              </label>
              <label class="form-item">
                <span>类型</span>
                <ElSelect
                  :model-value="variable.kind"
                  size="small"
                  @update:model-value="(value: VariableKind) => (variable.kind = value)"
                >
                  <ElOption
                    v-for="option in VARIABLE_KIND_OPTIONS"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
              <label class="form-item">
                <span>值 / 默认值</span>
                <ElInput
                  :model-value="scalarText(variable.value)"
                  size="small"
                  @change="(value: string) => (variable.value = parseScalar(value))"
                />
              </label>
              <label class="form-item">
                <span>自增起始</span>
                <ElInputNumber
                  :model-value="variable.initial ?? undefined"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (variable.initial = value ?? null)"
                />
              </label>
              <label class="form-item">
                <span>回绕上限</span>
                <ElInputNumber
                  :model-value="variable.wrap ?? undefined"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (variable.wrap = value ?? null)"
                />
              </label>
              <label class="form-item">
                <span>输入提示</span>
                <ElInput
                  :model-value="variable.prompt ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (variable.prompt = value || null)"
                />
              </label>
              <label class="form-item">
                <span>中文名（可选）</span>
                <ElInput
                  :model-value="variable.nameZh ?? ''"
                  size="small"
                  placeholder="连接对话框里显示的名字"
                  @update:model-value="(value: string) => (variable.nameZh = value || null)"
                />
              </label>
              <label class="form-item">
                <span>说明（可选）</span>
                <ElInput
                  :model-value="variable.description ?? ''"
                  size="small"
                  @update:model-value="(value: string) => (variable.description = value || null)"
                />
              </label>
            </div>
            <div class="row-card__actions">
              <ElButton size="small" text type="danger" @click="removeVariable(index)">
                删除变量
              </ElButton>
            </div>
          </div>
        </div>
      </ElTabPane>

      <ElTabPane label="校验" name="checksums">
        <div class="form-section">
          <div class="form-section__head">
            <span>校验定义（{{ draft.checksums.length }}）</span>
            <ElButton size="small" @click="addChecksum">添加校验</ElButton>
          </div>
          <div v-if="draft.checksums.length === 0" class="form-empty">暂无校验。</div>
          <div
            v-for="(checksum, index) in draft.checksums"
            :key="index"
            class="row-card"
          >
            <div class="form-grid">
              <label class="form-item">
                <span>名称</span>
                <ElInput
                  :model-value="checksum.name"
                  size="small"
                  @update:model-value="(value: string) => (checksum.name = value)"
                />
              </label>
              <label class="form-item">
                <span>算法</span>
                <ElSelect
                  :model-value="checksum.algorithm"
                  size="small"
                  @update:model-value="(value: string) => (checksum.algorithm = value)"
                >
                  <ElOption
                    v-for="option in checksumAlgorithmOptions()"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
              <label class="form-item">
                <span>区间起</span>
                <ElInputNumber
                  :model-value="checksum.rangeFrom"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (checksum.rangeFrom = value ?? 0)"
                />
              </label>
              <label class="form-item">
                <span>区间止</span>
                <ElInputNumber
                  :model-value="checksum.rangeTo"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (checksum.rangeTo = value ?? -1)"
                />
              </label>
              <label class="form-item">
                <span>写入偏移</span>
                <ElInputNumber
                  :model-value="checksum.writeOffset"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (checksum.writeOffset = value ?? -1)"
                />
              </label>
              <label class="form-item">
                <span>写入字节数</span>
                <ElInputNumber
                  :model-value="checksum.writeBytes"
                  :min="0"
                  :max="8"
                  size="small"
                  controls-position="right"
                  @update:model-value="(value: number | undefined) => (checksum.writeBytes = value ?? 1)"
                />
              </label>
              <label class="form-item">
                <span>字节序</span>
                <ElSelect
                  :model-value="checksum.endian"
                  size="small"
                  @update:model-value="(value: Endian) => (checksum.endian = value)"
                >
                  <ElOption
                    v-for="option in ENDIAN_OPTIONS_WITH_NONE"
                    :key="option.value"
                    :label="option.label"
                    :value="option.value"
                  />
                </ElSelect>
              </label>
            </div>
            <div class="row-card__actions">
              <ElButton size="small" text type="danger" @click="removeChecksum(index)">
                删除校验
              </ElButton>
            </div>
          </div>
        </div>
      </ElTabPane>

      <ElTabPane label="规则" name="rules">
        <RuleList :rules="draft.rules" :templates="draft.templates" />
      </ElTabPane>
    </ElTabs>
  </section>
</template>

<style scoped>
.pack-editor {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-height: 0;
  height: 100%;
  padding: 12px 16px 16px;
  overflow: auto;
}

.pack-editor__head {
  flex: none;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--nw-border);
}

.pack-editor__title {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 15px;
  font-weight: 600;
  min-width: 0;
}

.pack-editor__id {
  font-size: 12px;
  font-weight: 400;
  color: var(--nw-text-disabled);
  font-family: Consolas, monospace;
}

.pack-editor__actions {
  display: flex;
  gap: 6px;
}

.pack-editor__alert {
  margin: 8px 0 0;
}

.pack-editor__errors {
  margin: 4px 0 0;
  padding-left: 18px;
  font-size: 12px;
}

.pack-editor__tabs {
  margin-top: 4px;
}

.form-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
  gap: 6px 10px;
}

.form-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--nw-text-secondary);
}

.form-item--wide {
  grid-column: 1 / -1;
}

.guide-editor__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.form-section {
  border-top: 1px dashed var(--nw-border);
  padding-top: 10px;
  margin-top: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.form-section:first-child {
  border-top: none;
  margin-top: 0;
  padding-top: 0;
}

.form-section__head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 13px;
  font-weight: 600;
}

.form-error {
  color: var(--nw-color-danger);
  font-size: 12px;
}

.form-hint {
  color: var(--nw-text-disabled);
  font-size: 12px;
  line-height: 1.5;
}

.form-empty {
  padding: 10px;
  text-align: center;
  color: var(--nw-text-disabled);
  font-size: 12px;
}

.row-card {
  border: 1px solid var(--nw-border);
  border-radius: 8px;
  padding: 8px;
  background: #fbfcfd;
}

.row-card__actions {
  display: flex;
  justify-content: flex-end;
}

.framing-select {
  width: 180px;
}
</style>
