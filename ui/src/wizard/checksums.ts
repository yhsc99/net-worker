/**
 * 校验设置推导：把「算法 + 覆盖范围 + 位置」翻译成底层
 * `ChecksumDef` 的 `rangeFrom` / `rangeTo` / `writeOffset`。
 */
import type { ChecksumDef, Endian } from "../types";
import { fieldFixedLength, numericFieldOffsets } from "./derive";
import type { WizardChecksum, WizardLayout } from "./model";
import { checksumAlgorithmOf } from "./options";

/** 去掉帧头的默认值：第一个定长字段的长度；没有定长字段时为 0。 */
export function autoHeaderBytes(layouts: WizardLayout[]): number {
  for (const layout of layouts) {
    for (const field of layout.fields) {
      const fixed = fieldFixedLength({
        kind: field.kind,
        length: field.length,
        lengthFrom: field.lengthFrom,
        rest: field.rest,
      });
      if (fixed !== null && fixed > 0) {
        return fixed;
      }
    }
  }
  return 0;
}

/** 把仍处于自动状态的校验范围刷成当前推导值；用户手改过的不动。 */
export function syncAutoChecksumRanges(
  checksum: WizardChecksum,
  layouts: WizardLayout[],
): void {
  if (checksum.readonlyReason) {
    return;
  }
  if (
    (checksum.coverage === "header" || checksum.coverage === "headTail") &&
    checksum.headerAuto
  ) {
    checksum.headerBytes = autoHeaderBytes(layouts);
  }
  if (checksum.coverage === "headTail" && checksum.tailAuto) {
    const width = checksumWidth(checksum.algorithm);
    if (width !== null) {
      checksum.tailBytes = width;
    }
  }
}

/** 覆盖范围选项。 */
export type ChecksumCoverage = "all" | "header" | "headTail" | "fields" | "preserved";

/** 写入位置选项。 */
export type ChecksumPosition = "tail" | "field" | "preserved";

/** 校验算法宽度；未知算法返回 null。 */
export function checksumWidth(algorithm: string): number | null {
  return checksumAlgorithmOf(algorithm)?.width ?? null;
}

/** 算法是否与字节序无关。 */
export function isEndianFree(algorithm: string): boolean {
  return checksumAlgorithmOf(algorithm)?.endianFree ?? false;
}

/** 校验设置推导结果。 */
export interface ResolvedChecksum {
  def: ChecksumDef | null;
  error: string | null;
}

/** 把校验表单推导为底层定义。 */
export function resolveChecksum(
  checksum: WizardChecksum,
  layouts: WizardLayout[],
): ResolvedChecksum {
  if (checksum.readonlyReason) {
    return {
      def: checksum.raw,
      error: checksum.raw ? null : "当前校验定义只能到高级模式编辑",
    };
  }
  if (!checksum.name.trim()) {
    return { def: null, error: "校验名不能为空" };
  }
  const width = checksumWidth(checksum.algorithm);
  if (width === null) {
    return { def: null, error: `不支持的校验算法：${checksum.algorithm}` };
  }

  const algorithm = checksumAlgorithmOf(checksum.algorithm);
  const mappedParams: Record<string, string> = {};
  if (algorithm) {
    for (const param of algorithm.params) {
      if (param.source === "system") {
        continue;
      }
      const bound = checksum.params[param.name]?.trim() ?? "";
      if (bound === "") {
        if (param.required) {
          return {
            def: null,
            error: `算法 ${algorithm.label} 的必填参数 ${param.name} 还没绑定变量名`,
          };
        }
        continue;
      }
      mappedParams[param.name] = bound;
    }
  }

  let rangeFrom = 0;
  let rangeTo = -(width + 1);
  if (checksum.coverage === "header") {
    if (checksum.headerBytes < 0) {
      return { def: null, error: "去掉的帧头字节数不能为负数" };
    }
    rangeFrom = checksum.headerBytes;
  } else if (checksum.coverage === "headTail") {
    if (checksum.headerBytes < 0) {
      return { def: null, error: "去掉的帧头字节数不能为负数" };
    }
    if (checksum.tailBytes < width) {
      return {
        def: null,
        error: `去掉的尾部字节数不能小于校验宽度 ${width}`,
      };
    }
    rangeFrom = checksum.headerBytes;
    rangeTo = -(checksum.tailBytes + 1);
  } else if (checksum.coverage === "fields") {
    const layout = findLayout(layouts, checksum.coverageLayoutId);
    if (!layout) {
      return { def: null, error: "请选择覆盖范围使用的布局" };
    }
    const offsets = numericFieldOffsets(layout.fields);
    const startIndex = layout.fields.findIndex(
      (field) => field.name === checksum.startField,
    );
    const endIndex = layout.fields.findIndex(
      (field) => field.name === checksum.endField,
    );
    if (startIndex < 0 || endIndex < 0) {
      return { def: null, error: "请选择覆盖范围的起始与结束字段" };
    }
    if (endIndex < startIndex) {
      return { def: null, error: "结束字段不能位于起始字段之前" };
    }
    const start = offsets[startIndex];
    const end = offsets[endIndex];
    if (start.offset === null || end.offset === null) {
      return {
        def: null,
        error: "起始字段之前存在变长字段，请改用帧尾相对范围",
      };
    }
    if (end.length === null) {
      return { def: null, error: "结束字段必须定长，请改用帧尾相对范围" };
    }
    rangeFrom = start.offset;
    rangeTo = end.offset + end.length - 1;
    if (rangeFrom > rangeTo) {
      return { def: null, error: "覆盖范围起止反向" };
    }
  } else if (checksum.coverage === "preserved" && checksum.raw) {
    rangeFrom = checksum.raw.rangeFrom;
    rangeTo = checksum.raw.rangeTo;
  }

  let writeOffset = -width;
  if (checksum.position === "field") {
    const layout = findLayout(layouts, checksum.positionLayoutId);
    const field = layout?.fields.find(
      (item) => item.name === checksum.positionField,
    );
    if (!layout || !field) {
      return { def: null, error: "请选择写入位置所在的字段" };
    }
    const offsets = numericFieldOffsets(layout.fields);
    const index = layout.fields.indexOf(field);
    const info = offsets[index];
    if (info.offset === null) {
      return { def: null, error: "写入字段之前存在变长字段，无法定位" };
    }
    if (info.length !== width) {
      return {
        def: null,
        error: `写入字段长度必须等于校验宽度 ${width} 字节`,
      };
    }
    writeOffset = info.offset;
  } else if (checksum.position === "preserved" && checksum.raw) {
    writeOffset = checksum.raw.writeOffset;
  }

  let endian: Endian = "NONE";
  if (!isEndianFree(checksum.algorithm)) {
    endian = checksum.endian === "LE" ? "LE" : "BE";
  }

  const def: ChecksumDef = {
    name: checksum.name.trim(),
    algorithm: checksum.algorithm,
    rangeFrom,
    rangeTo,
    writeOffset,
    writeBytes: width,
    endian,
  };
  if (Object.keys(mappedParams).length > 0) {
    def.params = mappedParams;
  }

  return { def, error: null };
}

/** 从现有定义推断表单；无法表达时标记为只读保留。 */
export function wizardChecksumFromDef(
  def: ChecksumDef,
  layouts: WizardLayout[],
  uid: string,
): WizardChecksum {
  const width = checksumWidth(def.algorithm);
  const base: WizardChecksum = {
    uid,
    base: def,
    name: def.name,
    algorithm: def.algorithm,
    coverage: "preserved",
    headerBytes: 0,
    tailBytes: 0,
    headerAuto: false,
    tailAuto: false,
    coverageLayoutId: null,
    startField: null,
    endField: null,
    position: "preserved",
    positionLayoutId: null,
    positionField: null,
    endian: def.endian,
    params: { ...(def.params ?? {}) },
    raw: def,
    readonlyReason: null,
  };

  if (width === null || def.writeBytes !== width) {
    return {
      ...base,
      readonlyReason: "校验算法或写入宽度无法用表单表达",
    };
  }

  if (def.rangeTo === -(width + 1)) {
    if (def.rangeFrom === 0) {
      base.coverage = "all";
    } else if (def.rangeFrom > 0) {
      base.coverage = "header";
      base.headerBytes = def.rangeFrom;
    } else {
      return { ...base, readonlyReason: "校验覆盖范围无法用表单表达" };
    }
  } else if (def.rangeTo <= -(width + 2)) {
    const tail = -def.rangeTo - 1;
    if (tail < width || def.rangeFrom < 0) {
      return { ...base, readonlyReason: "校验覆盖范围无法用表单表达" };
    }
    base.coverage = "headTail";
    base.headerBytes = def.rangeFrom;
    base.tailBytes = tail;
  } else {
    return { ...base, readonlyReason: "校验覆盖范围无法用表单表达" };
  }

  if (def.writeOffset === -width) {
    base.position = "tail";
  } else if (def.writeOffset >= 0) {
    const found = findFieldByOffset(layouts, def.writeOffset, width);
    if (!found) {
      return { ...base, readonlyReason: "校验写入位置无法用表单表达" };
    }
    base.position = "field";
    base.positionLayoutId = found.layout.id;
    base.positionField = found.field.name;
  } else {
    return { ...base, readonlyReason: "校验写入位置无法用表单表达" };
  }

  return base;
}

function findLayout(
  layouts: WizardLayout[],
  id: string | null,
): WizardLayout | null {
  if (!id) {
    return null;
  }
  return (
    layouts.find((layout) => layout.uid === id) ??
    layouts.find((layout) => layout.id === id) ??
    null
  );
}

function findFieldByOffset(
  layouts: WizardLayout[],
  offset: number,
  width: number,
): { layout: WizardLayout; field: WizardLayout["fields"][number] } | null {
  for (const layout of layouts) {
    const offsets = numericFieldOffsets(layout.fields);
    for (let index = 0; index < layout.fields.length; index += 1) {
      const info = offsets[index];
      if (info.offset === offset && info.length === width) {
        return { layout, field: layout.fields[index] };
      }
    }
  }
  return null;
}
