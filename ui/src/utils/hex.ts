/**
 * HEX 纯函数工具。
 *
 * 不依赖任何框架，供发送区校验、HEX 视图与拆解视图复用。
 */

/** 去掉 `0x`、空白、分隔符后的紧凑 HEX（小写）。 */
export function compactHex(input: string): string {
  return input
    .replace(/0x/gi, "")
    .replace(/[\s:_-]/g, "")
    .toLowerCase();
}

/** 搜索关键词的 HEX 规范化串：仅由十六进制数字、ASCII 空白与冒号组成（可带 `0x` 前缀）时返回紧凑小写串，否则返回 `null`。 */
export function normalizeHexKeyword(input: string): string | null {
  let text = input.trim();
  if (!text) {
    return null;
  }
  if (text.startsWith("0x") || text.startsWith("0X")) {
    text = text.slice(2);
  }
  let compact = "";
  for (const char of text) {
    const code = char.charCodeAt(0);
    if (code === 0x3a || (code >= 0x09 && code <= 0x0d) || code === 0x20) {
      continue;
    }
    if (/^[0-9a-fA-F]$/.test(char)) {
      compact += char.toLowerCase();
      continue;
    }
    return null;
  }
  return compact || null;
}

/** 是否为合法 HEX；`allowEmpty` 控制空串是否合法。 */
export function isValidHex(input: string, allowEmpty = true): boolean {
  const clean = compactHex(input);
  if (clean.length === 0) {
    return allowEmpty;
  }
  return clean.length % 2 === 0 && /^[0-9a-f]+$/.test(clean);
}

/** 把 HEX 文本解析为字节数组；非法时抛出错误。 */
export function hexToBytes(input: string): number[] {
  if (!isValidHex(input, false)) {
    throw new Error("非法 HEX：仅允许 0-9 / A-F（不区分大小写），且长度必须为偶数");
  }
  const clean = compactHex(input);
  const bytes: number[] = [];
  for (let index = 0; index < clean.length; index += 2) {
    bytes.push(Number.parseInt(clean.slice(index, index + 2), 16));
  }
  return bytes;
}

/** 把字节数组编码为小写 HEX。 */
export function bytesToHex(bytes: readonly number[]): string {
  return bytes
    .map((byte) => (byte & 0xff).toString(16).padStart(2, "0"))
    .join("");
}

/** 字节长度；非法 HEX 返回 `null`。 */
export function hexByteLength(input: string): number | null {
  if (!isValidHex(input)) {
    return null;
  }
  return compactHex(input).length / 2;
}

/** 把 HEX 按字节分组展示（默认两字符一组，空格分隔）。 */
export function formatHex(input: string, group = 2, separator = " "): string {
  const clean = compactHex(input);
  if (!clean) {
    return "";
  }
  const groups: string[] = [];
  for (let index = 0; index < clean.length; index += group) {
    groups.push(clean.slice(index, index + group));
  }
  return groups.join(separator);
}

/** 取 HEX 前若干字节用于摘要；超出时追加省略号。 */
export function hexExcerpt(input: string, maxBytes = 16): string {
  const clean = compactHex(input);
  if (!clean) {
    return "";
  }
  const limit = Math.max(1, maxBytes) * 2;
  const head = formatHex(clean.slice(0, limit));
  return clean.length > limit ? `${head} …` : head;
}

/** 把字节按可打印 ASCII 展示，不可打印字符用 `.`。 */
export function bytesToAscii(bytes: readonly number[]): string {
  return bytes
    .map((byte) => (byte >= 0x20 && byte <= 0x7e ? String.fromCharCode(byte) : "."))
    .join("");
}
