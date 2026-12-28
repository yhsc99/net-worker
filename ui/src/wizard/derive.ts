/**
 * 向导纯函数：命令码解析与校验、字段预览偏移。
 */
import type { CommandExtractor } from "../types";
import { kindDefaultLength, type WizardCommand } from "./model";

/** 字段参与预览计算所需的最小形状。 */
export interface PreviewField {
  kind: import("../types").FieldKind;
  length: number | null;
  lengthFrom: string | null;
  rest: boolean | null;
}

/** 单个字段的预览信息。 */
export interface FieldPreview {
  offsetText: string;
  lengthText: string;
  variable: boolean;
  tail: boolean;
}

/** 字段的固定长度；变长、剩余全部或长度未知时返回 null。 */
export function fieldFixedLength(field: PreviewField): number | null {
  if (field.rest) {
    return null;
  }
  if (field.lengthFrom) {
    return null;
  }
  return field.length ?? kindDefaultLength(field.kind);
}

/** 顺序推导字段表的预览偏移。 */
export function previewFields(fields: PreviewField[]): FieldPreview[] {
  const result: FieldPreview[] = [];
  let cursor = 0;
  let relative = 0;
  let variable = false;
  let tail = false;

  for (const field of fields) {
    if (tail) {
      result.push({
        offsetText: "帧尾之后",
        lengthText: "—",
        variable: true,
        tail: true,
      });
      continue;
    }
    const startText = variable
      ? relative === 0
        ? "变长后"
        : `变长后 + ${relative}`
      : String(cursor);

    if (field.rest) {
      result.push({
        offsetText: startText,
        lengthText: "到帧尾",
        variable,
        tail: true,
      });
      tail = true;
      continue;
    }

    if (field.lengthFrom) {
      result.push({
        offsetText: variable ? startText : `${cursor} + 变长`,
        lengthText: `变长（由 ${field.lengthFrom} 决定）`,
        variable: true,
        tail: false,
      });
      variable = true;
      relative = 0;
      continue;
    }

    const fixed = fieldFixedLength(field);
    if (fixed === null) {
      result.push({
        offsetText: startText,
        lengthText: "长度未知",
        variable: true,
        tail: false,
      });
      variable = true;
      relative = 0;
      continue;
    }

    result.push({
      offsetText: startText,
      lengthText: `${fixed} 字节`,
      variable,
      tail: false,
    });
    if (variable) {
      relative += fixed;
    } else {
      cursor += fixed;
    }
  }

  return result;
}

/** 字段的数值偏移，供校验范围与规则条件推导使用。 */
export interface NumericFieldOffset {
  /** 字段起始偏移；前面存在变长字段时为 null。 */
  offset: number | null;
  /** 字段固定长度；变长或未知时为 null。 */
  length: number | null;
  /** 字段本身是否为变长 / 剩余全部。 */
  variable: boolean;
  /** 字段之前是否已出现变长字段。 */
  variableBefore: boolean;
}

/** 顺序推导字段的数值偏移。 */
export function numericFieldOffsets(fields: PreviewField[]): NumericFieldOffset[] {
  const result: NumericFieldOffset[] = [];
  let cursor: number | null = 0;

  for (const field of fields) {
    const fixed = fieldFixedLength(field);
    const variable = fixed === null;
    result.push({
      offset: cursor,
      length: fixed,
      variable,
      variableBefore: cursor === null,
    });
    if (cursor !== null) {
      cursor = variable ? null : cursor + (fixed ?? 0);
    }
  }

  return result;
}

/** 命令码解析结果。 */
export interface ParsedCommandCode {
  code: string | null;
  error: string | null;
}

/**
 * 解析命令码输入：支持十进制与 `0x` 十六进制，统一返回十进制文本。
 */
export function parseCommandCode(raw: string): ParsedCommandCode {
  const text = raw.trim();
  if (!text) {
    return { code: null, error: "命令码不能为空" };
  }
  if (/^0x[0-9a-f]+$/i.test(text)) {
    try {
      return { code: BigInt(text).toString(10), error: null };
    } catch {
      return { code: null, error: "十六进制命令码非法" };
    }
  }
  if (/^\d+$/.test(text)) {
    try {
      return { code: BigInt(text).toString(10), error: null };
    } catch {
      return { code: null, error: "十进制命令码非法" };
    }
  }
  return {
    code: null,
    error: "请输入十进制命令码或 0x 开头的十六进制命令码",
  };
}

/** 命令码数值；空或非法返回 null。 */
export function commandCodeValue(code: string): bigint | null {
  if (!code.trim()) {
    return null;
  }
  try {
    return BigInt(code);
  } catch {
    return null;
  }
}

/** 命令码是否超出提取器宽度。 */
export function commandWidthError(
  code: string,
  extractor: CommandExtractor | null,
): string | null {
  if (!extractor) {
    return null;
  }
  const value = commandCodeValue(code);
  if (value === null) {
    return null;
  }
  const bytes = extractor.length;
  if (bytes <= 0 || bytes > 8) {
    return "命令码提取器宽度非法";
  }
  const max = (1n << BigInt(bytes * 8)) - 1n;
  if (value > max) {
    return `命令码 ${code} 超出命令码提取器宽度（${bytes} 字节）`;
  }
  return null;
}

/** 重复命令码提示；无重复返回 null。 */
export function duplicateCodeError(
  commands: WizardCommand[],
  command: WizardCommand,
): string | null {
  if (!command.code) {
    return null;
  }
  const duplicated = commands.some(
    (item) => item.uid !== command.uid && item.code === command.code,
  );
  return duplicated ? `命令码重复：${command.code}` : null;
}

/** 组合命令码错误（格式、重复、宽度）。 */
export function commandCodeError(
  commands: WizardCommand[],
  command: WizardCommand,
  extractor: CommandExtractor | null,
): string | null {
  if (!command.code) {
    return "命令码不能为空";
  }
  return (
    duplicateCodeError(commands, command) ??
    commandWidthError(command.code, extractor)
  );
}
