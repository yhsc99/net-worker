/**
 * 协议包向导模型。
 *
 * 向导只维护人能理解的三张表（命令、字段、模板）与包基本信息；连接、
 * 分帧、命令码提取器、变量、校验、规则和元数据原样保留，交给高级模式编辑。
 * `toPack` 以原始对象为底稿覆盖受管字段，确保未改动内容零丢失。
 */
import type {
  AutoLength,
  ChecksumDef,
  CommandDef,
  CommandExtractor,
  Direction,
  Endian,
  FieldKind,
  FieldSpec,
  FramingConfig,
  Layout,
  LayoutMatcher,
  PackConnectionDefaults,
  ProtocolPack,
  ReplyTarget,
  Rule,
  SendMode,
  Template,
  VariableDef,
  VariableKind,
  VariableScope,
} from "../types";
import { resolveChecksum, type ChecksumCoverage, type ChecksumPosition } from "./checksums";
import { checksumAlgorithmOf } from "./options";
import { matcherFromRows, type WizardConditionRow, type WizardRuleLogic } from "./rules";

/** 模板取值的来源。 */
export type TemplateSource =
  | "fixed"
  | "rxField"
  | "rxFieldOffset"
  | "var"
  | "seq"
  | "datetime"
  | "nowBcd8"
  | "timestampSec"
  | "random"
  | "checksum"
  | "advanced";

/** 原始取值的 JSON 类型，写回时用于保持数字/字符串不变。 */
export type TemplateValueKind =
  | "string"
  | "number"
  | "boolean"
  | "null"
  | "missing";

/** 模板中的一个可编辑取值。 */
export interface WizardTemplateValue {
  text: string;
  source: TemplateSource;
  refName: string | null;
  originalKind: TemplateValueKind;
  /** 「收帧字段 ± 常量」的运算符；缺省按加号处理。 */
  offsetSign?: "+" | "-";
}

/** 字段表中的一行。 */
export interface WizardField {
  uid: string;
  base: FieldSpec;
  name: string;
  nameZh: string;
  kind: FieldKind;
  length: number | null;
  lengthFrom: string | null;
  rest: boolean | null;
  enumMap: Record<string, string> | null;
  scale: number | null;
  scaleOffset: number | null;
  unit: string | null;
  description: string | null;
  required: boolean;
  readonly: boolean;
  readonlyReason: string | null;
  autoLength: AutoLength | null;
}

/** 字段表中的一张表（对应一个布局）。 */
export interface WizardLayout {
  uid: string;
  base: Layout;
  id: string;
  name: string;
  commandCode: string | null;
  matcher: LayoutMatcher;
  fields: WizardField[];
  checksums: ChecksumDef[] | null;
  readonly: boolean;
  readonlyReason: string | null;
  dirty: boolean;
  added: boolean;
}

/** 命令清单中的一行。 */
export interface WizardCommand {
  uid: string;
  base: CommandDef | null;
  code: string;
  nameZh: string;
  nameEn: string | null;
  direction: Direction | null;
  notes: string;
  linkCode: string | null;
  added: boolean;
}

/** 报文模板中的一条。 */
export interface WizardTemplate {
  uid: string;
  base: Template | null;
  id: string;
  name: string;
  layoutId: string;
  values: Record<string, WizardTemplateValue>;
  extraValues: Record<string, unknown>;
  readonlyReason: string | null;
  added: boolean;
}

/** 校验设置表单中的一条校验。 */
export interface WizardChecksum {
  uid: string;
  base: ChecksumDef | null;
  name: string;
  algorithm: string;
  coverage: ChecksumCoverage;
  headerBytes: number;
  tailBytes: number;
  /** 去掉帧头的字节数是否仍由向导自动推导；用户手改后为 false。 */
  headerAuto: boolean;
  /** 去掉帧尾的字节数是否仍由向导自动推导；用户手改后为 false。 */
  tailAuto: boolean;
  coverageLayoutId: string | null;
  startField: string | null;
  endField: string | null;
  position: ChecksumPosition;
  positionLayoutId: string | null;
  positionField: string | null;
  endian: Endian;
  /** 脚本算法参数：算法参数名 → 协议包变量名；内置算法保持为空。 */
  params: Record<string, string>;
  raw: ChecksumDef | null;
  readonlyReason: string | null;
}

/** 变量表单中的一条变量。 */
export interface WizardVariable {
  uid: string;
  base: VariableDef | null;
  name: string;
  kind: VariableKind;
  valueText: string;
  valueKind: TemplateValueKind;
  initial: number | null;
  wrap: number | null;
  prompt: string | null;
  /** 中文名；「每条连接填写」时显示在连接对话框。 */
  nameZh: string;
  /** 填写说明。 */
  description: string;
  /** 适用端；仅「每条连接填写」有效。 */
  scope: VariableScope;
}

/** 规则表单中的一条规则。 */
export interface WizardRule {
  uid: string;
  base: Rule | null;
  id: string;
  name: string;
  enabled: boolean;
  priority: number;
  stopOnMatch: boolean;
  logic: WizardRuleLogic;
  shape: "leaf" | "all" | "any";
  rows: WizardConditionRow[];
  readonlyReason: string | null;
  replyMode: SendMode;
  replyKind: "template" | "content";
  replyTemplateId: string | null;
  replyContent: string | null;
  replyTarget: ReplyTarget;
  replyDelayMs: number;
  replyValues: Record<string, unknown> | null;
}

/** 待重新关联的模板：原布局随命令一起删除后暂时记住命令码。 */
export interface PendingTemplateRelink {
  templateUid: string;
  code: string;
}

/** 向导完整状态。 */
export interface WizardState {
  schemaVersion: string;
  kind: string;
  packId: string;
  packName: string;
  packVersion: string;
  packProtocol: string;
  packDescription: string | null;
  commands: WizardCommand[];
  layouts: WizardLayout[];
  templates: WizardTemplate[];
  checksums: WizardChecksum[];
  variables: WizardVariable[];
  rules: WizardRule[];
  preserved: {
    connection: PackConnectionDefaults | null;
    framing: FramingConfig | null;
    command: CommandExtractor | null;
    metadata: Record<string, unknown>;
  };
  pendingRelinks: PendingTemplateRelink[];
}

let uidCounter = 0;

/** 生成仅用于前端渲染的稳定键。 */
export function nextUid(prefix = "w"): string {
  uidCounter += 1;
  return `${prefix}-${uidCounter}`;
}

/** 深拷贝纯 JSON 数据。 */
export function cloneJson<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

/** 是否为普通对象。 */
export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return (
    value !== null &&
    typeof value === "object" &&
    !Array.isArray(value)
  );
}

/** 字段类型分组来自选项常量表，保持旧引用可用。 */
export { FIELD_KIND_GROUPS, FIELD_KINDS } from "./options";

/** 整数类型的字节宽度。 */
export function integerWidth(kind: FieldKind): number | null {
  switch (kind) {
    case "U8":
    case "I8":
      return 1;
    case "U16BE":
    case "U16LE":
    case "I16BE":
    case "I16LE":
      return 2;
    case "U32BE":
    case "U32LE":
    case "I32BE":
    case "I32LE":
      return 4;
    case "U64BE":
    case "U64LE":
    case "I64BE":
    case "I64LE":
      return 8;
    default:
      return null;
  }
}

/** 是否为整数类型。 */
export function isIntegerKind(kind: FieldKind): boolean {
  return integerWidth(kind) !== null;
}

/** 字段类型的默认定长；无法确定时返回 null。 */
export function kindDefaultLength(kind: FieldKind): number | null {
  if (kind === "TIME_BCD8") {
    return 8;
  }
  if (kind === "TIME_UNIX") {
    return 4;
  }
  return integerWidth(kind);
}

/** 空字段定义。 */
export function emptyFieldSpec(): FieldSpec {
  return {
    name: "",
    nameZh: "",
    kind: "U8",
    offset: null,
    length: null,
    lengthFrom: null,
    rest: null,
    enumMap: null,
    scale: null,
    scaleOffset: null,
    unit: null,
    description: null,
    bitfields: null,
    countFrom: null,
    fields: null,
    autoLength: null,
  };
}

/** 新建字段行。 */
export function newWizardField(): WizardField {
  return {
    uid: nextUid("field"),
    base: emptyFieldSpec(),
    name: "",
    nameZh: "",
    kind: "U8",
    length: null,
    lengthFrom: null,
    rest: null,
    enumMap: null,
    scale: null,
    scaleOffset: null,
    unit: null,
    description: null,
    required: false,
    readonly: false,
    readonlyReason: null,
    autoLength: null,
  };
}

/** 新建命令行。 */
export function newWizardCommand(code = ""): WizardCommand {
  return {
    uid: nextUid("command"),
    base: null,
    code,
    nameZh: "",
    nameEn: null,
    direction: null,
    notes: "",
    linkCode: null,
    added: true,
  };
}

/** 新建布局（字段表）。 */
export function newWizardLayout(
  packId: string,
  code: string,
): WizardLayout {  const idBase = `${packId || "pack"}.${code || "new"}`;
  const suffix = nextUid("layout");
  const id = `${idBase}.${suffix}`;
  const matcher: LayoutMatcher = {
    direction: null,
    commandCode: code || null,
    prefixHex: null,
    offsetInt: null,
    lengthMin: null,
    lengthMax: null,
  };
  return {
    uid: suffix,
    base: {
      id,
      name: code ? `命令 ${code} 字段表` : "新字段表",
      matcher,
      fields: [],
      checksums: null,
    },
    id,
    name: code ? `命令 ${code} 字段表` : "新字段表",
    commandCode: code,
    matcher,
    fields: [],
    checksums: null,
    readonly: false,
    readonlyReason: null,
    dirty: false,
    added: true,
  };
}

/** 同一命令码下的多个布局是否只靠帧长范围区分。 */
export function isRangeVariantGroup(
  layouts: Array<{ matcher: LayoutMatcher }>,
): boolean {
  if (layouts.length <= 1) {
    return false;
  }
  return layouts.every(
    (layout) =>
      layout.matcher.lengthMin != null &&
      layout.matcher.lengthMax != null &&
      !layout.matcher.prefixHex &&
      !layout.matcher.offsetInt,
  );
}

/** 为同一命令码追加一张只靠帧长范围区分的字段表。 */
export function addLayoutVariant(
  state: WizardState,
  source: WizardLayout,
): WizardLayout {
  const code = source.commandCode ?? "";
  const idBase = `${state.packId || "pack"}.${code || "new"}`;
  const suffix = nextUid("layout");
  const id = `${idBase}.${suffix}`;
  const matcher: LayoutMatcher = {
    direction: source.matcher.direction ?? null,
    commandCode: code || null,
    prefixHex: null,
    offsetInt: null,
    lengthMin: null,
    lengthMax: null,
  };
  const siblings = state.layouts.filter(
    (layout) => layout.commandCode === source.commandCode,
  ).length;
  const layout: WizardLayout = {
    uid: suffix,
    base: {
      id,
      name: `${source.name || `命令 ${code || "新"}`}（变体 ${siblings + 1}）`,
      matcher,
      fields: [],
      checksums: null,
    },
    id,
    name: `${source.name || `命令 ${code || "新"}`}（变体 ${siblings + 1}）`,
    commandCode: source.commandCode,
    matcher,
    fields: [],
    checksums: null,
    readonly: false,
    readonlyReason: null,
    dirty: false,
    added: true,
  };
  state.layouts.push(layout);
  return layout;
}

/** 删除一张字段表；同命令码仍有其它字段表时模板自动转过去。 */
export function removeLayoutVariant(
  state: WizardState,
  layout: WizardLayout,
): void {
  const remaining = state.layouts.filter(
    (item) =>
      item.uid !== layout.uid &&
      layout.commandCode !== null &&
      item.commandCode === layout.commandCode,
  );
  const replacement = remaining[0]?.id ?? "";
  for (const template of state.templates) {
    if (template.layoutId !== layout.id) {
      continue;
    }
    template.layoutId = replacement;
    if (!replacement) {
      state.pendingRelinks.push({
        templateUid: template.uid,
        code: layout.commandCode ?? "",
      });
    }
  }
  state.layouts = state.layouts.filter((item) => item.uid !== layout.uid);
}

/** 新建模板。 */
export function newWizardTemplate(layoutId: string): WizardTemplate {
  const suffix = nextUid("template");
  return {
    uid: suffix,
    base: null,
    id: `${layoutId || "template"}.${suffix}`,
    name: "新模板",
    layoutId,
    values: {},
    extraValues: {},
    readonlyReason: null,
    added: true,
  };
}

/** 新建校验设置。 */
export function newWizardChecksum(algorithm = "SUM8"): WizardChecksum {
  return {
    uid: nextUid("checksum"),
    base: null,
    name: "checksum",
    algorithm,
    coverage: "all",
    headerBytes: 0,
    tailBytes: 0,
    headerAuto: true,
    tailAuto: true,
    coverageLayoutId: null,
    startField: null,
    endField: null,
    position: "tail",
    positionLayoutId: null,
    positionField: null,
    endian: algorithm.startsWith("CRC") ? "BE" : "NONE",
    params: {},
    raw: null,
    readonlyReason: null,
  };
}

/** 新建变量。 */
export function newWizardVariable(): WizardVariable {
  return {
    uid: nextUid("variable"),
    base: null,
    name: "",
    kind: "AUTO_SEQ",
    valueText: "",
    valueKind: "missing",
    initial: 1,
    wrap: null,
    prompt: null,
    nameZh: "",
    description: "",
    scope: "CLIENT",
  };
}

/** 新建条件行。 */
export function newWizardConditionRow(
  kind: WizardConditionRow["kind"] = "fieldCompare",
): WizardConditionRow {
  return {
    uid: nextUid("condition"),
    kind,
    layoutId: null,
    fieldName: null,
    operator: "EQ",
    text: "",
    textMax: "",
    checksumName: null,
    offset: null,
    bytes: null,
    endian: "NONE",
    preserved: null,
    readonlyReason: null,
  };
}

/** 新建规则。 */
export function newWizardRule(packId: string, index: number): WizardRule {
  return {
    uid: nextUid("rule"),
    base: null,
    id: `${packId || "pack"}.rule.${index}`,
    name: `规则 ${index}`,
    enabled: true,
    priority: index * 10,
    stopOnMatch: true,
    logic: "all",
    shape: "all",
    rows: [],
    readonlyReason: null,
    replyMode: "HEX",
    replyKind: "template",
    replyTemplateId: null,
    replyContent: null,
    replyTarget: "SOURCE",
    replyDelayMs: 0,
    replyValues: null,
  };
}

/** 为向导状态追加一条命令，并自动建立一张字段表。 */
export function addCommandWithLayout(
  state: WizardState,
  code = "",
): { command: WizardCommand; layout: WizardLayout } {
  const command = newWizardCommand(code);
  state.commands.unshift(command);
  const layout = newWizardLayout(state.packId, code);
  state.layouts.push(layout);
  relinkTemplates(state, code, layout.id);
  return { command, layout };
}

/** 模板重新关联到指定命令的新布局。 */
export function relinkTemplates(
  state: WizardState,
  code: string,
  layoutId: string,
): void {
  const remaining: PendingTemplateRelink[] = [];
  for (const pending of state.pendingRelinks) {
    if (pending.code === code) {
      const template = state.templates.find(
        (item) => item.uid === pending.templateUid,
      );
      if (template) {
        template.layoutId = layoutId;
      }
    } else {
      remaining.push(pending);
    }
  }
  state.pendingRelinks = remaining;
}

/** 记住将被删除布局上的模板，等待同命令码重新录入。 */
function rememberTemplates(
  state: WizardState,
  layouts: WizardLayout[],
): void {
  const ids = new Set(layouts.map((layout) => layout.id));
  for (const template of state.templates) {
    if (!ids.has(template.layoutId)) {
      continue;
    }
    const code = layouts.find(
      (layout) => layout.id === template.layoutId,
    )?.commandCode;
    template.layoutId = "";
    state.pendingRelinks.push({
      templateUid: template.uid,
      code: code ?? "",
    });
  }
}

/** 删除命令及其字段表。 */
export function removeCommand(
  state: WizardState,
  command: WizardCommand,
): void {
  const layouts = state.layouts.filter(
    (layout) => command.code !== "" && layout.commandCode === command.code,
  );
  rememberTemplates(state, layouts);
  const ids = new Set(layouts.map((layout) => layout.uid));
  state.layouts = state.layouts.filter((layout) => !ids.has(layout.uid));
  state.commands = state.commands.filter((item) => item.uid !== command.uid);
}

/** 修改命令码，并同步其字段表与其它命令的关联。 */
export function setCommandCode(
  state: WizardState,
  command: WizardCommand,
  nextCode: string,
): void {
  const previous = command.code;
  command.code = nextCode;
  for (const layout of state.layouts) {
    if (layout.commandCode === previous) {
      layout.commandCode = nextCode || null;
      layout.matcher = { ...layout.matcher, commandCode: nextCode || null };
      if (layout.added && (layout.name === "新字段表" || layout.name.startsWith("命令 "))) {
        layout.name = nextCode ? `命令 ${nextCode} 字段表` : "新字段表";
      }
    }
  }
  for (const item of state.commands) {
    if (item.linkCode === previous) {
      item.linkCode = nextCode || null;
    }
  }
  if (nextCode) {
    const owned = state.layouts.filter(
      (layout) => layout.commandCode === nextCode,
    );
    if (owned.length === 1) {
      relinkTemplates(state, nextCode, owned[0].id);
    }
    reorderCommand(state, command);
  }
}

/** 按命令码数值顺序放回命令，保持现有包的排列习惯。 */
function reorderCommand(state: WizardState, command: WizardCommand): void {
  const current = state.commands.indexOf(command);
  if (current < 0) {
    return;
  }
  state.commands.splice(current, 1);
  const value = /^\d+$/.test(command.code) ? Number(command.code) : null;
  let target = state.commands.length;
  if (value !== null) {
    for (let index = 0; index < state.commands.length; index += 1) {
      const code = state.commands[index].code;
      if (/^\d+$/.test(code) && Number(code) > value) {
        target = index;
        break;
      }
    }
  }
  state.commands.splice(target, 0, command);
}

/** 在字段表中追加字段。 */
export function addField(layout: WizardLayout): WizardField {
  const field = newWizardField();
  layout.fields.push(field);
  layout.dirty = true;
  return field;
}

/** 删除字段。 */
export function removeField(layout: WizardLayout, field: WizardField): void {
  layout.fields = layout.fields.filter((item) => item.uid !== field.uid);
  layout.dirty = true;
}

/** 上移或下移字段。 */
export function moveField(
  layout: WizardLayout,
  field: WizardField,
  delta: -1 | 1,
): void {
  const index = layout.fields.findIndex((item) => item.uid === field.uid);
  const target = index + delta;
  if (index < 0 || target < 0 || target >= layout.fields.length) {
    return;
  }
  const [moved] = layout.fields.splice(index, 1);
  layout.fields.splice(target, 0, moved);
  layout.dirty = true;
}

/** 写入可选键：空值尽量不新增键，保持与原始 JSON 一致。 */
function setOptional(
  target: Record<string, unknown>,
  key: string,
  value: unknown,
): void {
  if (value === null || value === undefined) {
    if (key in target) {
      delete target[key];
    }
    return;
  }
  target[key] = value;
}

function asRecord(value: object): Record<string, unknown> {
  return value as unknown as Record<string, unknown>;
}

/** 向导模型转协议包。 */
export function toPack(state: WizardState): ProtocolPack {
  const metadata = cloneJson(state.preserved.metadata);
  const existingWizard = isPlainObject(metadata.wizard)
    ? cloneJson(metadata.wizard)
    : {};
  const commandNotes: Record<string, string> = {
    ...(isPlainObject(existingWizard.commandNotes)
      ? (cloneJson(existingWizard.commandNotes) as Record<string, string>)
      : {}),
  };
  const commandLinks: Record<string, string> = {
    ...(isPlainObject(existingWizard.commandLinks)
      ? (cloneJson(existingWizard.commandLinks) as Record<string, string>)
      : {}),
  };
  const requiredFields: Record<string, string[]> = {
    ...(isPlainObject(existingWizard.requiredFields)
      ? (cloneJson(existingWizard.requiredFields) as Record<string, string[]>)
      : {}),
  };

  for (const command of state.commands) {
    if (!command.code) {
      continue;
    }
    if (command.notes.trim()) {
      commandNotes[command.code] = command.notes;
    } else {
      delete commandNotes[command.code];
    }
    if (command.linkCode) {
      commandLinks[command.code] = command.linkCode;
    } else {
      delete commandLinks[command.code];
    }
  }

  for (const layout of state.layouts) {
    const names = layout.fields
      .filter((field) => field.required && field.name.trim())
      .map((field) => field.name);
    if (names.length > 0) {
      requiredFields[layout.id] = names;
    } else {
      delete requiredFields[layout.id];
    }
  }

  const wizard: Record<string, unknown> = { ...existingWizard };
  if (Object.keys(commandNotes).length > 0) {
    wizard.commandNotes = commandNotes;
  } else {
    delete wizard.commandNotes;
  }
  if (Object.keys(commandLinks).length > 0) {
    wizard.commandLinks = commandLinks;
  } else {
    delete wizard.commandLinks;
  }
  if (Object.keys(requiredFields).length > 0) {
    wizard.requiredFields = requiredFields;
  } else {
    delete wizard.requiredFields;
  }
  if (Object.keys(wizard).length > 0) {
    metadata.wizard = wizard;
  } else {
    delete metadata.wizard;
  }

  const checksums = state.checksums.map((checksum) =>
    toChecksum(state, checksum),
  );
  const checksumDefaults: ChecksumTemplateDefault[] = [];
  for (const checksum of state.checksums) {
    if (checksum.position !== "field" || !checksum.positionField) {
      continue;
    }
    const layout =
      state.layouts.find((item) => item.uid === checksum.positionLayoutId) ??
      state.layouts.find((item) => item.id === checksum.positionLayoutId);
    if (!layout) {
      continue;
    }
    checksumDefaults.push({
      layoutId: layout.id,
      fieldName: checksum.positionField,
      checksumName: checksum.name,
    });
  }

  return {
    schemaVersion: state.schemaVersion,
    kind: state.kind,
    id: state.packId,
    name: state.packName,
    version: state.packVersion,
    protocol: state.packProtocol,
    description: state.packDescription,
    guide: `${state.packId}.md`,
    connection: cloneJson(state.preserved.connection),
    framing: cloneJson(state.preserved.framing),
    command: commandExtractorOf(state.preserved.command),
    commands: state.commands.map(toCommand),
    layouts: state.layouts.map((layout) => toLayout(state, layout)),
    templates: state.templates.map((template) =>
      toTemplate(template, checksumDefaults),
    ),
    variables: state.variables.map(toVariable),
    checksums,
    rules: state.rules.map((rule) => toRule(state, rule)),
    metadata,
  };
}

/** 命令码提取器的整数类型由字节数推导。 */
function commandExtractorOf(
  extractor: CommandExtractor | null,
): CommandExtractor | null {
  if (!extractor) {
    return null;
  }
  const kind =
    extractor.length === 1
      ? "U8"
      : extractor.length === 2
        ? "U16"
        : extractor.length === 4
          ? "U32"
          : extractor.length === 8
            ? "U64"
            : extractor.kind;
  return { ...cloneJson(extractor), kind };
}

interface ChecksumTemplateDefault {
  layoutId: string;
  fieldName: string;
  checksumName: string;
}

function toCommand(command: WizardCommand): CommandDef {
  const base: Record<string, unknown> = command.base
    ? cloneJson(asRecord(command.base))
    : { code: "", nameZh: "", nameEn: null, direction: null };
  base.code = command.code;
  base.nameZh = command.nameZh;
  setOptional(base, "nameEn", command.nameEn);
  setOptional(base, "direction", command.direction);
  return base as unknown as CommandDef;
}

function toLayout(state: WizardState, layout: WizardLayout): Layout {
  const base: Record<string, unknown> = layout.added
    ? {
        id: layout.id,
        name: layout.name,
        matcher: {},
        fields: [],
        checksums: null,
      }
    : cloneJson(asRecord(layout.base));
  base.id = layout.id;
  base.name = layout.name;
  const matcher: Record<string, unknown> = isPlainObject(base.matcher)
    ? cloneJson(base.matcher)
    : {};
  setOptional(matcher, "commandCode", layout.commandCode);
  if (layout.added) {
    const command = state.commands.find(
      (item) => item.code !== "" && item.code === layout.commandCode,
    );
    setOptional(matcher, "direction", command?.direction ?? null);
  }
  if (!layout.added) {
    setOptional(matcher, "prefixHex", layout.matcher.prefixHex);
    setOptional(matcher, "offsetInt", layout.matcher.offsetInt);
  }
  setOptional(matcher, "lengthMin", layout.matcher.lengthMin ?? null);
  setOptional(matcher, "lengthMax", layout.matcher.lengthMax ?? null);
  base.matcher = matcher;
  base.fields = layout.fields.map((field) => toField(layout, field));
  if (layout.added) {
    base.checksums = layout.checksums;
  }
  return base as unknown as Layout;
}

function toField(layout: WizardLayout, field: WizardField): FieldSpec {
  const base: Record<string, unknown> = cloneJson(asRecord(field.base));
  base.name = field.name;
  base.nameZh = field.nameZh;
  base.kind = field.kind;
  const effectiveLength =
    field.length ?? kindDefaultLength(field.kind);
  setOptional(base, "length", effectiveLength);
  setOptional(base, "lengthFrom", field.lengthFrom);
  setOptional(base, "rest", field.rest);
  setOptional(base, "enumMap", field.enumMap);
  setOptional(base, "scale", field.scale);
  setOptional(base, "scaleOffset", field.scaleOffset);
  setOptional(base, "unit", field.unit);
  setOptional(base, "description", field.description);
  setOptional(base, "autoLength", field.autoLength);
  if (layout.dirty && !field.readonly) {
    delete base.offset;
  }
  return base as unknown as FieldSpec;
}

function toTemplate(
  template: WizardTemplate,
  checksumDefaults: ChecksumTemplateDefault[],
): Template {
  const base: Record<string, unknown> = template.base
    ? cloneJson(asRecord(template.base))
    : { id: template.id, name: template.name, layoutId: "", values: {} };
  base.id = template.id;
  base.name = template.name;
  base.layoutId = template.layoutId;
  if (template.readonlyReason) {
    return base as unknown as Template;
  }
  const values: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(template.values)) {
    const text = value.text.trim();
    if (text === "" && value.originalKind === "missing") {
      continue;
    }
    if (text === "") {
      continue;
    }
    let encoded: unknown = text;
    switch (value.source) {
      case "rxField":
        encoded = value.refName ? `\${rx.field:${value.refName}}` : text;
        break;
      case "rxFieldOffset":
        encoded = value.refName
          ? `\${rx.field:${value.refName}:${value.offsetSign ?? "+"}${text}}`
          : text;
        break;
      case "var":
        encoded = value.refName ? `\${var:${value.refName}}` : text;
        break;
      case "checksum":
        encoded = value.refName ? `\${checksum:${value.refName}}` : text;
        break;
      case "seq":
        encoded = "\${seq}";
        break;
      case "datetime":
        encoded = "\${datetime}";
        break;
      case "nowBcd8":
        encoded = "\${now:bcd8}";
        break;
      case "timestampSec":
        encoded = "\${timestampSec}";
        break;
      case "random":
        encoded = `\${random:${text}}`;
        break;
      case "advanced":
        encoded = text;
        break;
      case "fixed":
        if (value.originalKind === "number") {
          const parsed = Number(text);
          encoded = Number.isFinite(parsed) ? parsed : text;
        } else if (value.originalKind === "boolean") {
          encoded = text === "true";
        } else if (value.originalKind === "null") {
          encoded = null;
        } else {
          encoded = text;
        }
        break;
    }
    values[name] = encoded;
  }
  for (const preset of checksumDefaults) {
    if (preset.layoutId !== template.layoutId) {
      continue;
    }
    const existing = values[preset.fieldName];
    if (existing === undefined || existing === null || existing === "") {
      values[preset.fieldName] = `\${checksum:${preset.checksumName}}`;
    }
  }
  Object.assign(values, cloneJson(template.extraValues));
  base.values = values;
  return base as unknown as Template;
}

function toChecksum(state: WizardState, checksum: WizardChecksum): ChecksumDef {
  if (checksum.readonlyReason && checksum.raw) {
    return cloneJson(checksum.raw);
  }
  const resolved = resolveChecksum(checksum, state.layouts);
  if (resolved.def) {
    return resolved.def;
  }
  return (
    checksum.raw ?? {
      name: checksum.name,
      algorithm: checksum.algorithm,
      rangeFrom: 0,
      rangeTo: -2,
      writeOffset: -1,
      writeBytes: 1,
      endian: "NONE",
    }
  );
}

function toVariable(variable: WizardVariable): VariableDef {
  const base: Record<string, unknown> = variable.base
    ? cloneJson(asRecord(variable.base))
    : { name: "", kind: "AUTO_SEQ" };
  base.name = variable.name;
  base.kind = variable.kind;
  setOptional(base, "nameZh", variable.nameZh.trim() || null);
  setOptional(base, "description", variable.description.trim() || null);
  if (variable.kind === "CONNECTION") {
    base.scope = variable.scope;
  } else {
    delete base.scope;
  }
  if (variable.kind === "CONSTANT" || variable.valueText.trim() !== "") {
    base.value = parseVariableValue(variable.valueText, variable.valueKind);
  } else {
    delete base.value;
  }
  if (variable.kind === "AUTO_SEQ") {
    setOptional(base, "initial", variable.initial);
    setOptional(base, "wrap", variable.wrap);
  } else {
    delete base.initial;
    delete base.wrap;
  }
  if (variable.kind === "INPUT") {
    setOptional(base, "prompt", variable.prompt);
  } else {
    delete base.prompt;
  }
  return base as unknown as VariableDef;
}

function parseVariableValue(text: string, kind: TemplateValueKind): unknown {
  const trimmed = text.trim();
  if (kind === "number") {
    const parsed = Number(trimmed);
    return Number.isFinite(parsed) ? parsed : trimmed;
  }
  if (kind === "boolean") {
    return trimmed === "true";
  }
  if (kind === "null") {
    return null;
  }
  return trimmed;
}

function toRule(state: WizardState, rule: WizardRule): Rule {
  if (rule.readonlyReason && rule.base) {
    return cloneJson(rule.base);
  }
  const base: Record<string, unknown> = rule.base
    ? cloneJson(asRecord(rule.base))
    : {
        id: rule.id,
        name: rule.name,
        enabled: true,
        priority: 0,
        stopOnMatch: false,
        matcher: { all: [] },
        reply: {},
      };
  base.id = rule.id;
  base.name = rule.name;
  base.enabled = rule.enabled;
  base.priority = rule.priority;
  base.stopOnMatch = rule.stopOnMatch;
  base.matcher = matcherFromRows(rule.rows, state.layouts, rule.shape).node;

  const reply: Record<string, unknown> = isPlainObject(base.reply)
    ? cloneJson(base.reply)
    : {};
  reply.mode = rule.replyMode;
  reply.target = rule.replyTarget;
  reply.delayMs = rule.replyDelayMs;
  if (rule.replyKind === "template") {
    reply.templateId = rule.replyTemplateId || null;
    delete reply.content;
  } else {
    reply.content = rule.replyContent ?? "";
    delete reply.templateId;
  }
  if (rule.replyValues) {
    reply.values = cloneJson(rule.replyValues);
  }
  base.reply = reply;
  return base as unknown as Rule;
}

/** 向导层面的可读问题列表，保存前优先检查。 */
export function wizardIssues(state: WizardState): string[] {
  const issues: string[] = [];
  const layoutsByCode = new Map<string, WizardLayout[]>();
  for (const layout of state.layouts) {
    if (!layout.commandCode) {
      continue;
    }
    const list = layoutsByCode.get(layout.commandCode) ?? [];
    list.push(layout);
    layoutsByCode.set(layout.commandCode, list);
  }
  for (const [code, layouts] of layoutsByCode) {
    const ranges: Array<{ name: string; min: number; max: number }> = [];
    let missing = false;
    for (const layout of layouts) {
      const min = layout.matcher.lengthMin;
      const max = layout.matcher.lengthMax;
      const label = layout.name || layout.id;
      if ((min == null) !== (max == null)) {
        issues.push(
          `命令 ${code} 的字段表「${label}」帧长范围必须同时填写最小与最大字节数`,
        );
        continue;
      }
      if (min == null || max == null) {
        missing = true;
        continue;
      }
      if (min < 1) {
        issues.push(`命令 ${code} 的字段表「${label}」帧长下限至少为 1 字节`);
      }
      if (min > max) {
        issues.push(
          `命令 ${code} 的字段表「${label}」帧长下限不能大于上限（${min} > ${max}）`,
        );
      }
      ranges.push({ name: label, min, max });
    }
    if (layouts.length > 1 && missing) {
      issues.push(
        `命令 ${code} 有 ${layouts.length} 张字段表，必须为每张填写帧长范围才能区分长短帧`,
      );
    }
    for (let index = 0; index < ranges.length; index += 1) {
      for (let next = index + 1; next < ranges.length; next += 1) {
        const a = ranges[index];
        const b = ranges[next];
        if (a.min <= b.max && b.min <= a.max) {
          issues.push(
            `命令 ${code} 的字段表「${a.name}」与「${b.name}」帧长范围重叠，长帧可能命中错误的字段表`,
          );
        }
      }
    }
  }
  const checksumNames = new Set<string>();
  const variableNames = new Set(
    state.variables
      .map((variable) => variable.name.trim())
      .filter((name) => name !== ""),
  );
  for (const checksum of state.checksums) {
    if (!checksum.name.trim()) {
      issues.push("校验名不能为空");
    } else if (checksumNames.has(checksum.name)) {
      issues.push(`校验名重复：${checksum.name}`);
    } else {
      checksumNames.add(checksum.name);
    }
    const resolved = resolveChecksum(checksum, state.layouts);
    if (resolved.error) {
      issues.push(`校验 ${checksum.name || "(未命名)"}：${resolved.error}`);
    }
    const algorithm = checksumAlgorithmOf(checksum.algorithm);
    if (algorithm?.source === "SCRIPT") {
      for (const param of algorithm.params) {
        const bound = checksum.params[param.name]?.trim() ?? "";
        if (bound !== "" && !variableNames.has(bound)) {
          issues.push(
            `校验 ${checksum.name || "(未命名)"}：参数 ${param.name} 指向的变量不存在：${bound}`,
          );
        }
      }
    }
  }
  let connectionVariableCount = 0;
  const seenVariableNames = new Set<string>();
  for (const variable of state.variables) {
    const name = variable.name.trim();
    if (!name) {
      issues.push("变量名不能为空");
    } else if (seenVariableNames.has(name)) {
      issues.push(`变量名重复：${name}`);
    } else {
      seenVariableNames.add(name);
    }
    if (variable.kind === "CONSTANT" && variable.valueText.trim() === "") {
      issues.push(`常量变量 ${variable.name || "(未命名)"} 必须提供值`);
    }
    if (variable.kind === "CONNECTION") {
      connectionVariableCount += 1;
      const defaultText = variable.valueText.trim();
      if (defaultText.includes("${")) {
        issues.push(
          `变量「${variable.nameZh || name}」的默认值不能包含占位符`,
        );
      }
      if (defaultText.length > 256) {
        issues.push(
          `变量「${variable.nameZh || name}」的默认值不能超过 256 个字符`,
        );
      }
    }
  }
  if (connectionVariableCount > 64) {
    issues.push("每条连接填写的变量最多 64 个");
  }
  for (const rule of state.rules) {
    if (!rule.name.trim()) {
      issues.push("规则名称不能为空");
    }
    if (rule.readonlyReason) {
      continue;
    }
    if (rule.rows.length === 0) {
      issues.push(`规则 ${rule.name || "(未命名)"} 至少需要一个条件`);
    }
    const matcher = matcherFromRows(rule.rows, state.layouts);
    if (matcher.error) {
      issues.push(`规则 ${rule.name || "(未命名)"}：${matcher.error}`);
    }
    if (rule.replyKind === "template" && !rule.replyTemplateId) {
      issues.push(`规则 ${rule.name || "(未命名)"} 未选择回复模板`);
    }
    if (rule.replyKind === "content" && !(rule.replyContent ?? "").trim()) {
      issues.push(`规则 ${rule.name || "(未命名)"} 回复内容不能为空`);
    }
  }
  return issues;
}
