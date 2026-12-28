/**
 * 包 → 向导模型：识别只读项，保留原始对象的全部未知键。
 */
import type {
  CommandDef,
  FieldSpec,
  Layout,
  ProtocolPack,
  Rule,
  Template,
  VariableDef,
} from "../types";
import { fieldFixedLength } from "./derive";
import { wizardChecksumFromDef } from "./checksums";
import { decodeMatcher } from "./rules";
import {
  cloneJson,
  isPlainObject,
  isRangeVariantGroup,
  nextUid,
  type TemplateSource,
  type TemplateValueKind,
  type WizardCommand,
  type WizardField,
  type WizardLayout,
  type WizardRule,
  type WizardState,
  type WizardTemplate,
  type WizardTemplateValue,
  type WizardVariable,
} from "./model";

interface WizardMetadata {
  commandNotes: Record<string, string>;
  commandLinks: Record<string, string>;
  requiredFields: Record<string, string[]>;
}

function readWizardMetadata(
  metadata: Record<string, unknown>,
): WizardMetadata {
  const raw = isPlainObject(metadata.wizard) ? metadata.wizard : {};
  const commandNotes: Record<string, string> = {};
  const commandLinks: Record<string, string> = {};
  const requiredFields: Record<string, string[]> = {};
  if (isPlainObject(raw.commandNotes)) {
    for (const [key, value] of Object.entries(raw.commandNotes)) {
      if (typeof value === "string") {
        commandNotes[key] = value;
      }
    }
  }
  if (isPlainObject(raw.commandLinks)) {
    for (const [key, value] of Object.entries(raw.commandLinks)) {
      if (typeof value === "string") {
        commandLinks[key] = value;
      }
    }
  }
  if (isPlainObject(raw.requiredFields)) {
    for (const [key, value] of Object.entries(raw.requiredFields)) {
      if (Array.isArray(value)) {
        requiredFields[key] = value.filter(
          (item): item is string => typeof item === "string",
        );
      }
    }
  }
  return { commandNotes, commandLinks, requiredFields };
}

function tokenSource(text: string): {
  source: TemplateSource;
  refName: string | null;
  text: string;
  offsetSign?: "+" | "-";
} {
  let match = /^\$\{var:([^}]+)\}$/.exec(text);
  if (match) {
    return { source: "var", refName: match[1], text };
  }
  match = /^\$\{rx\.field:(.+):([+-])(\d+)\}$/.exec(text);
  if (match) {
    const magnitude = Number(match[3]);
    if (Number.isSafeInteger(magnitude) && magnitude <= 1_000_000_000) {
      return {
        source: "rxFieldOffset",
        refName: match[1],
        text: match[3],
        offsetSign: match[2] as "+" | "-",
      };
    }
  }
  match = /^\$\{rx\.field:([^}]+)\}$/.exec(text);
  if (match) {
    return { source: "rxField", refName: match[1], text };
  }
  match = /^\$\{checksum:([^}]+)\}$/.exec(text);
  if (match) {
    return { source: "checksum", refName: match[1], text };
  }
  if (text === "\${seq}") {
    return { source: "seq", refName: null, text };
  }
  if (text === "\${datetime}") {
    return { source: "datetime", refName: null, text };
  }
  if (text === "\${now:bcd8}") {
    return { source: "nowBcd8", refName: null, text };
  }
  if (text === "\${timestampSec}") {
    return { source: "timestampSec", refName: null, text };
  }
  match = /^\$\{random:([^}]+)\}$/.exec(text);
  if (match) {
    return { source: "random", refName: null, text: match[1] };
  }
  if (text.includes("\${")) {
    return { source: "advanced", refName: null, text };
  }
  return { source: "fixed", refName: null, text };
}

function hasMixedChecksum(text: string): boolean {
  if (!text.includes("\${checksum:")) {
    return false;
  }
  const stripped = text.replace(/\$\{checksum:[^}]+\}/g, "");
  return stripped.trim().length > 0;
}

function scalarValue(value: unknown): WizardTemplateValue {
  if (typeof value === "string") {
    const parsed = tokenSource(value);
    return {
      text: parsed.text,
      source: parsed.source,
      refName: parsed.refName,
      originalKind: "string",
      offsetSign: parsed.offsetSign,
    };
  }
  if (typeof value === "number") {
    return {
      text: String(value),
      source: "fixed",
      refName: null,
      originalKind: "number",
    };
  }
  if (typeof value === "boolean") {
    return {
      text: value ? "true" : "false",
      source: "fixed",
      refName: null,
      originalKind: "boolean",
    };
  }
  return {
    text: "null",
    source: "fixed",
    refName: null,
    originalKind: "null",
  };
}

function buildTemplate(template: Template): WizardTemplate {
  const values: Record<string, WizardTemplateValue> = {};
  const extraValues: Record<string, unknown> = {};
  let readonlyReason: string | null = null;

  for (const [name, value] of Object.entries(template.values ?? {})) {
    if (
      value === null ||
      typeof value === "string" ||
      typeof value === "number" ||
      typeof value === "boolean"
    ) {
      const scalar = scalarValue(value);
      if (typeof value === "string" && hasMixedChecksum(value)) {
        readonlyReason = "模板文本含混合校验占位符（高级模式编辑）";
      }
      values[name] = scalar;
    } else {
      extraValues[name] = cloneJson(value);
      readonlyReason = "模板取值含对象或数组（高级模式编辑）";
    }
  }

  return {
    uid: nextUid("template"),
    base: cloneJson(template),
    id: template.id,
    name: template.name,
    layoutId: template.layoutId,
    values,
    extraValues,
    readonlyReason,
    added: false,
  };
}

function buildField(
  field: FieldSpec,
  layoutReadonly: boolean,
  required: Set<string>,
): WizardField {
  const implicitReadonly: string | null =
    field.kind === "BITFIELD"
      ? "位域字段"
      : field.kind === "REPEAT"
        ? "重复组字段"
        : field.bitfields
          ? "含位域定义"
          : field.fields
            ? "含重复子字段"
            : field.countFrom
              ? "含重复次数引用"
              : null;
  return {
    uid: nextUid("field"),
    base: cloneJson(field),
    name: field.name,
    nameZh: field.nameZh,
    kind: field.kind,
    length: field.length,
    lengthFrom: field.lengthFrom,
    rest: field.rest,
    enumMap: field.enumMap ? cloneJson(field.enumMap) : null,
    scale: field.scale,
    scaleOffset: field.scaleOffset ?? null,
    unit: field.unit,
    description: field.description,
    required: required.has(field.name),
    readonly: layoutReadonly || implicitReadonly !== null,
    readonlyReason: layoutReadonly
      ? "同一命令码存在多个布局且不是按帧长区分（高级模式编辑）"
      : implicitReadonly,
    autoLength: field.autoLength ? cloneJson(field.autoLength) : null,
  };
}

function buildLayout(
  layout: Layout,
  layoutReadonly: boolean,
  requiredFields: Record<string, string[]>,
): WizardLayout {
  const required = new Set(requiredFields[layout.id] ?? []);
  const fields: WizardField[] = [];
  let cursor: number | null = 0;
  for (const field of layout.fields ?? []) {
    let reason: string | null = null;
    if (field.offset !== null && field.offset !== undefined) {
      if (cursor !== null && field.offset !== cursor) {
        reason = "显式偏移与顺序推导不一致";
      } else if (cursor === null) {
        reason = "显式偏移位于变长字段之后";
      }
    }
    const built = buildField(field, layoutReadonly, required);
    if (reason && !built.readonly) {
      built.readonly = true;
      built.readonlyReason = reason;
    }
    fields.push(built);
    const fixed = fieldFixedLength({
      kind: field.kind,
      length: field.length,
      lengthFrom: field.lengthFrom,
      rest: field.rest,
    });
    if (field.rest || field.lengthFrom || fixed === null) {
      cursor = null;
    } else if (cursor !== null) {
      cursor += fixed;
    }
  }

  return {
    uid: nextUid("layout"),
    base: cloneJson(layout),
    id: layout.id,
    name: layout.name,
    commandCode: layout.matcher.commandCode,
    matcher: cloneJson(layout.matcher),
    fields,
    checksums: layout.checksums ? cloneJson(layout.checksums) : null,
    readonly: layoutReadonly,
    readonlyReason: layoutReadonly
      ? "同一命令码存在多个布局且不是按帧长区分（高级模式编辑）"
      : null,
    dirty: false,
    added: false,
  };
}

function valueKind(value: unknown): TemplateValueKind {
  if (value === undefined) {
    return "missing";
  }
  if (value === null) {
    return "null";
  }
  if (typeof value === "number") {
    return "number";
  }
  if (typeof value === "boolean") {
    return "boolean";
  }
  return "string";
}

function buildVariable(variable: VariableDef): WizardVariable {
  return {
    uid: nextUid("variable"),
    base: cloneJson(variable),
    name: variable.name,
    kind: variable.kind,
    valueText:
      variable.value === undefined || variable.value === null
        ? ""
        : typeof variable.value === "string"
          ? variable.value
          : JSON.stringify(variable.value),
    valueKind: valueKind(variable.value),
    initial: variable.initial ?? null,
    wrap: variable.wrap ?? null,
    prompt: variable.prompt ?? null,
    nameZh: variable.nameZh ?? "",
    description: variable.description ?? "",
    scope: variable.scope ?? "CLIENT",
  };
}

function buildRule(rule: Rule, layouts: WizardLayout[]): WizardRule {
  const decoded = decodeMatcher(rule.matcher, layouts, () => nextUid("condition"));
  return {
    uid: nextUid("rule"),
    base: cloneJson(rule),
    id: rule.id,
    name: rule.name,
    enabled: rule.enabled,
    priority: rule.priority,
    stopOnMatch: rule.stopOnMatch,
    logic: decoded.logic,
    shape: decoded.shape,
    rows: decoded.rows,
    readonlyReason: decoded.readonlyReason,
    replyMode: rule.reply.mode,
    replyKind: rule.reply.templateId ? "template" : "content",
    replyTemplateId: rule.reply.templateId,
    replyContent: rule.reply.content,
    replyTarget: rule.reply.target,
    replyDelayMs: rule.reply.delayMs,
    replyValues: rule.reply.values ? cloneJson(rule.reply.values) : null,
  };
}

/** 包 → 向导模型。 */
export function fromPack(pack: ProtocolPack): WizardState {
  const metadata = cloneJson(pack.metadata ?? {}) as Record<string, unknown>;
  const wizardMetadata = readWizardMetadata(metadata);

  const commands: WizardCommand[] = (pack.commands ?? []).map((command) => ({
    uid: nextUid("command"),
    base: cloneJson(command as CommandDef),
    code: command.code,
    nameZh: command.nameZh,
    nameEn: command.nameEn,
    direction: command.direction,
    notes: wizardMetadata.commandNotes[command.code] ?? "",
    linkCode: wizardMetadata.commandLinks[command.code] ?? null,
    added: false,
  }));

  const codeCounts = new Map<string, number>();
  const codeLayouts = new Map<string, Layout[]>();
  for (const layout of pack.layouts ?? []) {
    const code = layout.matcher.commandCode;
    if (code) {
      codeCounts.set(code, (codeCounts.get(code) ?? 0) + 1);
      const list = codeLayouts.get(code) ?? [];
      list.push(layout);
      codeLayouts.set(code, list);
    }
  }
  const rangeVariantCodes = new Set<string>();
  for (const [code, list] of codeLayouts) {
    if (isRangeVariantGroup(list)) {
      rangeVariantCodes.add(code);
    }
  }
  const layouts: WizardLayout[] = (pack.layouts ?? []).map((layout) => {
    const code = layout.matcher.commandCode;
    const readonly =
      code != null &&
      (codeCounts.get(code) ?? 0) > 1 &&
      !rangeVariantCodes.has(code);
    return buildLayout(
      layout,
      readonly,
      wizardMetadata.requiredFields,
    );
  });

  const templates: WizardTemplate[] = (pack.templates ?? []).map((template) =>
    buildTemplate(template),
  );

  const checksums = (pack.checksums ?? []).map((checksum) =>
    wizardChecksumFromDef(checksum, layouts, nextUid("checksum")),
  );
  const variables = (pack.variables ?? []).map(buildVariable);
  const rules = (pack.rules ?? []).map((rule) => buildRule(rule, layouts));

  return {
    schemaVersion: pack.schemaVersion,
    kind: pack.kind,
    packId: pack.id,
    packName: pack.name,
    packVersion: pack.version,
    packProtocol: pack.protocol,
    packDescription: pack.description,
    commands,
    layouts,
    templates,
    checksums,
    variables,
    rules,
    preserved: {
      connection: cloneJson(pack.connection),
      framing: cloneJson(pack.framing),
      command: cloneJson(pack.command),
      metadata,
    },
    pendingRelinks: [],
  };
}
