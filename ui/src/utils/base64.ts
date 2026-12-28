/**
 * BASE64 解码工具。
 *
 * 规则与后端 `crates/nw-core/src/connection/pipeline.rs` 的 `decode_base64` 保持一致：
 * 忽略 ASCII 空白、容忍缺少填充符，便于前端提前给出准确的字节数与格式提示。
 */

/** BASE64 解码结果：成功时 `bytes` 非空，失败时 `error` 说明原因。 */
export interface Base64DecodeResult {
  bytes: Uint8Array;
  error: string | null;
}

/** 单个 BASE64 字符的 6 位值。 */
function base64Value(code: number): number | null {
  if (code >= 0x41 && code <= 0x5a) {
    return code - 0x41;
  }
  if (code >= 0x61 && code <= 0x7a) {
    return code - 0x61 + 26;
  }
  if (code >= 0x30 && code <= 0x39) {
    return code - 0x30 + 52;
  }
  if (code === 0x2b) {
    return 62;
  }
  if (code === 0x2f) {
    return 63;
  }
  return null;
}

/** ASCII 空白：空格、制表符、换行、垂直制表符、换页符、回车。 */
function isAsciiWhitespace(code: number): boolean {
  return code === 0x20 || (code >= 0x09 && code <= 0x0d);
}

/** 按后端规则解码 BASE64 文本。 */
export function decodeBase64Text(text: string): Base64DecodeResult {
  const cleaned: number[] = [];
  for (const char of text) {
    const code = char.charCodeAt(0);
    if (!isAsciiWhitespace(code)) {
      cleaned.push(code);
    }
  }
  if (cleaned.length === 0) {
    return { bytes: new Uint8Array(), error: null };
  }
  if (cleaned.length % 4 === 1) {
    return { bytes: new Uint8Array(), error: "BASE64 长度非法" };
  }

  const groupCount = Math.ceil(cleaned.length / 4);
  const output: number[] = [];
  for (let index = 0; index < groupCount; index += 1) {
    const group = cleaned.slice(index * 4, index * 4 + 4);
    const isLast = index + 1 === groupCount;
    const values = [0, 0, 0, 0];
    let padding = 0;
    for (let position = 0; position < 4; position += 1) {
      const byte = group[position] ?? 0x3d;
      if (byte === 0x3d) {
        padding += 1;
        values[position] = 0;
        continue;
      }
      if (padding > 0) {
        return { bytes: new Uint8Array(), error: "BASE64 填充符位置非法" };
      }
      const value = base64Value(byte);
      if (value === null) {
        return {
          bytes: new Uint8Array(),
          error: `非法 BASE64 字符：${String.fromCharCode(byte)}`,
        };
      }
      values[position] = value;
    }
    if (padding > 2) {
      return { bytes: new Uint8Array(), error: "BASE64 填充符过多" };
    }
    if (padding > 0 && !isLast) {
      return { bytes: new Uint8Array(), error: "BASE64 填充符只能出现在末尾" };
    }

    output.push((values[0] << 2) | (values[1] >> 4));
    if (padding < 2) {
      output.push(((values[1] & 0x0f) << 4) | (values[2] >> 2));
    }
    if (padding < 1) {
      output.push(((values[2] & 0x03) << 6) | values[3]);
    }
  }
  return { bytes: new Uint8Array(output), error: null };
}
