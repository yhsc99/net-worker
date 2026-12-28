/**
 * 规则条件推导：表单里的「字段 + 比较方式 + 值」翻译成条件树，
 * 现有条件树在可表达时回填为表单行。
 */
import type {
  Condition,
  ConditionNode,
  ConditionOperator,
  ConditionType,
  Endian,
  FieldKind,
} from "../types";
import { numericFieldOffsets } from "./derive";
import type { WizardLayout } from "./model";

/** 条件组合方式。 */
export type WizardRuleLogic = "all" | "any";

/** 条件行的类型。 */
export type WizardConditionKind =
  | "fieldCompare"
  | "fieldRange"
  | "fieldContains"
  | "lengthRange"
  | "checksumMatch"
  | "prefixHex"
  | "exactHex"
  | "offsetInt"
  | "preserved";

/** 规则表单中的一行条件。 */
export interface WizardConditionRow {
  uid: string;
  kind: WizardConditionKind;
  layoutId: string | null;
  fieldName: string | null;
  operator: ConditionOperator;
  text: string;
  textMax: string;
  checksumName: string | null;
  offset: number | null;
  bytes: number | null;
  endian: Endian;
  preserved: ConditionNode | null;
  readonlyReason: string | null;
}

/** 条件树解码结果。 */
export interface DecodedMatcher {
  logic: WizardRuleLogic;
  shape: "leaf" | "all" | "any";
  rows: WizardConditionRow[];
  readonlyReason: string | null;
}

/** 条件树编码结果。 */
export interface EncodedMatcher {
  node: ConditionNode;
  error: string | null;
}

const INTEGER_KINDS: FieldKind[] = [
  "U8",
  "U16BE",
  "U16LE",
  "U32BE",
  "U32LE",
  "U64BE",
  "U64LE",
  "I8",
  "I16BE",
  "I16LE",
  "I32BE",
  "I32LE",
  "I64BE",
  "I64LE",
];

const INTEGER_WIDTH: Partial<Record<FieldKind, number>> = {
  U8: 1,
  I8: 1,
  U16BE: 2,
  U16LE: 2,
  I16BE: 2,
  I16LE: 2,
  U32BE: 4,
  U32LE: 4,
  I32BE: 4,
  I32LE: 4,
  U64BE: 8,
  U64LE: 8,
  I64BE: 8,
  I64LE: 8,
};

/** 整数类型宽度。 */
export function integerKindWidth(kind: FieldKind): number | null {
  return INTEGER_WIDTH[kind] ?? null;
}

/** 是否为整数类型。 */
export function isIntegerKind(kind: FieldKind): boolean {
  return INTEGER_KINDS.includes(kind);
}

/** 字段类型的字节序；单字节与 NONE 视为 NONE。 */
export function integerKindEndian(kind: FieldKind): Endian {
  return kind.endsWith("LE") ? "LE" : kind.endsWith("BE") ? "BE" : "NONE";
}

/** 文本值的展示形态。 */
function scalarText(value: unknown): string {
  if (value === null || value === undefined) {
    return "";
  }
  if (typeof value === "string") {
    return value;
  }
  if (typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  return JSON.stringify(value);
}

/** 解析十进制或 0x 十六进制整数。 */
export function parseIntegerText(text: string): number | null {
  const value = text.trim();
  if (!value) {
    return null;
  }
  if (/^-?0x[0-9a-f]+$/i.test(value)) {
    const negative = value.startsWith("-");
    const body = negative ? value.slice(1) : value;
    const parsed = Number.parseInt(body, 16);
    if (!Number.isFinite(parsed)) {
      return null;
    }
    return negative ? -parsed : parsed;
  }
  if (!/^-?\d+$/.test(value)) {
    return null;
  }
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) ? parsed : null;
}

/** 校验 HEX 文本并返回小写形式。 */
export function normalizeHex(text: string): string | null {
  const compact = cleanHex(text);
  return compact === null ? null : compact.toLowerCase();
}

/** 校验 HEX 文本并保留大小写，便于回写现有条件文本。 */
export function cleanHex(text: string): string | null {
  const compact = text.replace(/0x/gi, "").replace(/\s+/g, "");
  if (!compact || compact.length % 2 !== 0) {
    return null;
  }
  if (!/^[0-9a-f]+$/i.test(compact)) {
    return null;
  }
  return compact;
}

/** 文本转 HEX 编码：HEX 原样、ASCII/UTF8 取字节、BCD 取数字。 */
export function textToHex(text: string, kind: FieldKind): string | null {
  if (kind === "HEX") {
    return normalizeHex(text);
  }
  if (kind === "ASCII" || kind === "UTF8") {
    return Array.from(new TextEncoder().encode(text))
      .map((byte) => byte.toString(16).padStart(2, "0"))
      .join("");
  }
  if (kind === "BCD") {
    const digits = text.replace(/\s+/g, "");
    if (!/^\d+$/.test(digits)) {
      return null;
    }
    const padded = digits.length % 2 === 0 ? digits : `${digits}0`;
    return padded;
  }
  return null;
}

/** 把一条现有叶子条件解码为表单行。 */
function decodeLeaf(
  leaf: Condition,
  layouts: WizardLayout[],
  uid: string,
): WizardConditionRow | null {
  const base: WizardConditionRow = {
    uid,
    kind: "preserved",
    layoutId: null,
    fieldName: null,
    operator: "EQ",
    text: "",
    textMax: "",
    checksumName: null,
    offset: null,
    bytes: null,
    endian: "NONE",
    preserved: { leaf },
    readonlyReason: null,
  };

  switch (leaf.type) {
    case "OFFSET_INT": {
      const found = findFieldByOffset(
        layouts,
        leaf.offset ?? 0,
        leaf.bytes ?? 1,
        leaf.endian ?? "NONE",
      );
      if (found) {
        return {
          ...base,
          kind: "fieldCompare",
          layoutId: found.layout.uid,
          fieldName: found.field.name,
          operator: leaf.operator ?? "EQ",
          text: scalarText(leaf.value),
          preserved: null,
        };
      }
      return {
        ...base,
        kind: "offsetInt",
        offset: leaf.offset ?? 0,
        bytes: leaf.bytes ?? 1,
        endian: leaf.endian ?? "NONE",
        operator: leaf.operator ?? "EQ",
        text: scalarText(leaf.value),
        preserved: null,
      };
    }
    case "CONTAINS_HEX":
      return {
        ...base,
        kind: "fieldContains",
        text: scalarText(leaf.value),
        preserved: null,
      };
    case "LENGTH_RANGE":
      return {
        ...base,
        kind: "lengthRange",
        text: leaf.min === null || leaf.min === undefined ? "" : String(leaf.min),
        textMax:
          leaf.max === null || leaf.max === undefined ? "" : String(leaf.max),
        preserved: null,
      };
    case "CHECKSUM_MATCH":
      return {
        ...base,
        kind: "checksumMatch",
        checksumName:
          leaf.checksum ?? (typeof leaf.value === "string" ? leaf.value : null),
        preserved: null,
      };
    case "PREFIX_HEX":
      return {
        ...base,
        kind: "prefixHex",
        text: scalarText(leaf.value),
        preserved: null,
      };
    case "EXACT_HEX":
      return {
        ...base,
        kind: "exactHex",
        text: scalarText(leaf.value),
        preserved: null,
      };
    default:
      return null;
  }
}

/** 条件树 → 表单行；无法表达时返回只读原因。 */
export function decodeMatcher(
  node: ConditionNode,
  layouts: WizardLayout[],
  nextUid: () => string,
): DecodedMatcher {
  const decodeList = (
    children: ConditionNode[],
    logic: WizardRuleLogic,
  ): DecodedMatcher | null => {
    const rows: WizardConditionRow[] = [];
    for (const child of children) {
      if (!("leaf" in child)) {
        return null;
      }
      const row = decodeLeaf(child.leaf, layouts, nextUid());
      if (!row) {
        return null;
      }
      rows.push(row);
    }
    return { logic, shape: logic, rows, readonlyReason: null };
  };

  if ("leaf" in node) {
    const row = decodeLeaf(node.leaf, layouts, nextUid());
    if (!row) {
      return {
        logic: "all",
        shape: "leaf",
        rows: [],
        readonlyReason: "条件类型无法用表单表达",
      };
    }
    return { logic: "all", shape: "leaf", rows: [row], readonlyReason: null };
  }
  if ("all" in node) {
    return (
      decodeList(node.all, "all") ?? {
        logic: "all",
        shape: "all",
        rows: [],
        readonlyReason: "条件树包含嵌套结构或非白名单条件",
      }
    );
  }
  if ("any" in node) {
    return (
      decodeList(node.any, "any") ?? {
        logic: "any",
        shape: "any",
        rows: [],
        readonlyReason: "条件树包含嵌套结构或非白名单条件",
      }
    );
  }
  return {
    logic: "all",
    shape: "all",
    rows: [],
    readonlyReason: "条件树含取反结构，需到高级模式编辑",
  };
}

/** 表单行 → 条件树。 */
export function matcherFromRows(
  rows: WizardConditionRow[],
  layouts: WizardLayout[],
  shape: "leaf" | "all" | "any" = "all",
): EncodedMatcher {
  if (rows.some((row) => row.kind === "preserved")) {
    return { node: { all: [] }, error: "条件包含无法用表单表达的项" };
  }
  const leaves: ConditionNode[] = [];
  for (const row of rows) {
    const encoded = encodeRow(row, layouts);
    if (encoded.error || !encoded.leaves) {
      return { node: { all: [] }, error: encoded.error ?? "条件推导失败" };
    }
    for (const leaf of encoded.leaves) {
      leaves.push({ leaf });
    }
  }
  if (shape === "leaf" && leaves.length === 1) {
    return { node: leaves[0], error: null };
  }
  return {
    node: shape === "any" ? { any: leaves } : { all: leaves },
    error: null,
  };
}

interface EncodedLeaf {
  leaves: Condition[] | null;
  error: string | null;
}

function encodeRow(
  row: WizardConditionRow,
  layouts: WizardLayout[],
): EncodedLeaf {
  switch (row.kind) {
    case "fieldCompare": {
      const found = findField(layouts, row.layoutId, row.fieldName);
      if (!found) {
        return { leaves: null, error: "请选择字段条件使用的字段" };
      }
      const { layout, field, index } = found;
      if (!isIntegerKind(field.kind)) {
        return { leaves: null, error: `字段 ${field.name} 不是整数类型` };
      }
      const offsets = numericFieldOffsets(layout.fields);
      if (offsets[index].variableBefore || offsets[index].offset === null) {
        return {
          leaves: null,
          error: `字段 ${field.name} 之前存在变长字段，请改用帧级条件`,
        };
      }
      const value = parseIntegerText(row.text);
      if (value === null) {
        return { leaves: null, error: `字段 ${field.name} 的比较值必须是整数` };
      }
      const width = integerKindWidth(field.kind);
      if (width === null) {
        return { leaves: null, error: `字段 ${field.name} 不是整数类型` };
      }
      return {
        leaves: [
          {
            type: "OFFSET_INT",
            offset: offsets[index].offset,
            bytes: width,
            endian: integerKindEndian(field.kind),
            operator: row.operator,
            value,
          },
        ],
        error: null,
      };
    }
    case "fieldRange": {
      const found = findField(layouts, row.layoutId, row.fieldName);
      if (!found) {
        return { leaves: null, error: "请选择范围条件使用的字段" };
      }
      const { layout, field, index } = found;
      if (!isIntegerKind(field.kind)) {
        return { leaves: null, error: `字段 ${field.name} 不是整数类型` };
      }
      const offsets = numericFieldOffsets(layout.fields);
      if (offsets[index].variableBefore || offsets[index].offset === null) {
        return {
          leaves: null,
          error: `字段 ${field.name} 之前存在变长字段，请改用帧级条件`,
        };
      }
      const min = parseIntegerText(row.text);
      const max = parseIntegerText(row.textMax);
      if (min === null || max === null) {
        return { leaves: null, error: "范围下限与上限必须是整数" };
      }
      if (min > max) {
        return { leaves: null, error: "范围下限不能大于上限" };
      }
      const width = integerKindWidth(field.kind);
      if (width === null) {
        return { leaves: null, error: `字段 ${field.name} 不是整数类型` };
      }
      const endian = integerKindEndian(field.kind);
      const offset = offsets[index].offset;
      return {
        leaves: [
          { type: "OFFSET_INT", offset, bytes: width, endian, operator: "GTE", value: min },
          { type: "OFFSET_INT", offset, bytes: width, endian, operator: "LTE", value: max },
        ],
        error: null,
      };
    }
    case "fieldContains": {
      let hex = cleanHex(row.text);
      if (row.fieldName) {
        const found = findField(layouts, row.layoutId, row.fieldName);
        if (!found) {
          return { leaves: null, error: "请选择包含条件使用的字段" };
        }
        hex = textToHex(row.text, found.field.kind);
      }
      if (!hex) {
        return { leaves: null, error: "包含条件的值需要是有效的 HEX 文本" };
      }
      return {
        leaves: [{ type: "CONTAINS_HEX", operator: "CONTAINS", value: hex }],
        error: null,
      };
    }
    case "lengthRange": {
      const min = parseIntegerText(row.text);
      const max = parseIntegerText(row.textMax);
      if (min === null || max === null || min < 0 || max < 0) {
        return { leaves: null, error: "帧长范围必须是非负整数" };
      }
      if (min > max) {
        return { leaves: null, error: "帧长下限不能大于上限" };
      }
      return {
        leaves: [{ type: "LENGTH_RANGE", min, max }],
        error: null,
      };
    }
    case "checksumMatch": {
      if (!row.checksumName) {
        return { leaves: null, error: "请选择校验通过条件使用的校验" };
      }
      return {
        leaves: [{ type: "CHECKSUM_MATCH", checksum: row.checksumName }],
        error: null,
      };
    }
    case "prefixHex":
    case "exactHex": {
      const hex = cleanHex(row.text);
      if (!hex) {
        return { leaves: null, error: "HEX 条件需要有效的十六进制文本" };
      }
      const type: ConditionType =
        row.kind === "prefixHex" ? "PREFIX_HEX" : "EXACT_HEX";
      return { leaves: [{ type, value: hex }], error: null };
    }
    case "offsetInt": {
      if (row.offset === null || row.offset < 0) {
        return { leaves: null, error: "帧内整数条件的偏移必须是非负整数" };
      }
      if (row.bytes === null || row.bytes < 1 || row.bytes > 8) {
        return { leaves: null, error: "帧内整数条件的字节数必须在 1..=8" };
      }
      const value = parseIntegerText(row.text);
      if (value === null) {
        return { leaves: null, error: "帧内整数条件的比较值必须是整数" };
      }
      return {
        leaves: [
          {
            type: "OFFSET_INT",
            offset: row.offset,
            bytes: row.bytes,
            endian: row.endian,
            operator: row.operator,
            value,
          },
        ],
        error: null,
      };
    }
    default:
      return { leaves: null, error: "条件类型无法用表单表达" };
  }
}

interface FoundField {
  layout: WizardLayout;
  field: WizardLayout["fields"][number];
  index: number;
}

function findField(
  layouts: WizardLayout[],
  layoutId: string | null,
  fieldName: string | null,
): FoundField | null {
  if (!layoutId || !fieldName) {
    return null;
  }
  const layout =
    layouts.find((item) => item.uid === layoutId) ??
    layouts.find((item) => item.id === layoutId);
  if (!layout) {
    return null;
  }
  const index = layout.fields.findIndex((field) => field.name === fieldName);
  if (index < 0) {
    return null;
  }
  return { layout, field: layout.fields[index], index };
}

function findFieldByOffset(
  layouts: WizardLayout[],
  offset: number,
  bytes: number,
  endian: Endian,
): FoundField | null {
  for (const layout of layouts) {
    const offsets = numericFieldOffsets(layout.fields);
    for (let index = 0; index < layout.fields.length; index += 1) {
      const field = layout.fields[index];
      if (!isIntegerKind(field.kind)) {
        continue;
      }
      if (
        offsets[index].offset === offset &&
        integerKindWidth(field.kind) === bytes &&
        integerKindEndian(field.kind) === endian
      ) {
        return { layout, field, index };
      }
    }
  }
  return null;
}
