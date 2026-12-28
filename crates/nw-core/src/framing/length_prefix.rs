//! 长度前缀分帧器。
//!
//! 参数（DESIGN 6.4）：
//! - `lengthOffset`：长度字段相对帧首的偏移；
//! - `lengthBytes`：长度字段字节数（1-8）；
//! - `lengthEndian`：`LE` 或 `BE`；
//! - `lengthIncludesHeader`：长度值是否包含长度字段之前的帧头字节；
//! - `lengthIncludesLengthField`：长度值是否包含长度字段自身；
//! - `headerHex`：可选帧头，出现不匹配时向后寻找下一个帧头重新同步；
//! - `lengthAdjust`：帧总长补偿值（可为负）；
//! - `maxFrameBytes`：单帧上限。
//!
//! 帧总长 = 长度字段值 + 标志推导出的基址 + `lengthAdjust`。

use serde::Deserialize;
use serde_json::Value;

use crate::error::{CoreError, ErrorCode};

use super::{decode_hex, find_subslice, Framer, DEFAULT_MAX_FRAME_BYTES};

/// 长度字段允许的最小字节数。
const MIN_LENGTH_BYTES: usize = 1;
/// 长度字段允许的最大字节数。
const MAX_LENGTH_BYTES: usize = 8;

/// 长度字段字节序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum LengthEndian {
    /// 小端。
    Le,
    /// 大端。
    Be,
}

/// 长度前缀参数。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LengthPrefixParams {
    length_offset: usize,
    length_bytes: usize,
    length_endian: LengthEndian,
    #[serde(default)]
    length_includes_header: bool,
    #[serde(default)]
    length_includes_length_field: bool,
    #[serde(default)]
    header_hex: Option<String>,
    #[serde(default)]
    length_adjust: i64,
    #[serde(default = "default_max_frame_bytes")]
    max_frame_bytes: usize,
}

/// 返回默认单帧上限。
fn default_max_frame_bytes() -> usize {
    DEFAULT_MAX_FRAME_BYTES
}

/// 长度前缀分帧器。
pub struct LengthPrefixFramer {
    length_offset: usize,
    length_bytes: usize,
    length_endian: LengthEndian,
    length_includes_header: bool,
    length_includes_length_field: bool,
    header: Option<Vec<u8>>,
    length_adjust: i64,
    max_frame_bytes: usize,
    buffer: Vec<u8>,
}

impl LengthPrefixFramer {
    /// 从 JSON 参数创建分帧器；参数非法返回 `INVALID_ARGUMENT`。
    pub fn from_params(params: &Value) -> Result<Box<dyn Framer>, CoreError> {
        let parsed: LengthPrefixParams =
            serde_json::from_value(params.clone()).map_err(|error| {
                CoreError::invalid_argument(format!("LENGTH_PREFIX 参数非法：{error}"))
            })?;

        if !(MIN_LENGTH_BYTES..=MAX_LENGTH_BYTES).contains(&parsed.length_bytes) {
            return Err(CoreError::invalid_argument(format!(
                "lengthBytes 必须在 {MIN_LENGTH_BYTES}-{MAX_LENGTH_BYTES} 之间"
            )));
        }
        if parsed.max_frame_bytes == 0 {
            return Err(CoreError::invalid_argument("maxFrameBytes 必须大于 0"));
        }
        let field_end = parsed
            .length_offset
            .checked_add(parsed.length_bytes)
            .ok_or_else(|| CoreError::invalid_argument("lengthOffset 与 lengthBytes 相加溢出"))?;
        if field_end > parsed.max_frame_bytes {
            return Err(CoreError::invalid_argument(
                "长度字段超出 maxFrameBytes，无法组成任何帧",
            ));
        }

        let header = match parsed.header_hex.as_deref() {
            None => None,
            Some(text) if text.trim().is_empty() => None,
            Some(text) => {
                let bytes = decode_hex(text).map_err(|reason| {
                    CoreError::invalid_argument(format!("headerHex 非法：{reason}"))
                })?;
                if bytes.len() > parsed.max_frame_bytes {
                    return Err(CoreError::invalid_argument(
                        "headerHex 长度超过 maxFrameBytes",
                    ));
                }
                Some(bytes)
            }
        };

        Ok(Box::new(Self {
            length_offset: parsed.length_offset,
            length_bytes: parsed.length_bytes,
            length_endian: parsed.length_endian,
            length_includes_header: parsed.length_includes_header,
            length_includes_length_field: parsed.length_includes_length_field,
            header,
            length_adjust: parsed.length_adjust,
            max_frame_bytes: parsed.max_frame_bytes,
            buffer: Vec::new(),
        }))
    }

    /// 根据长度字段值计算帧总长并校验范围。
    fn frame_total(&self, declared: u64) -> Result<usize, CoreError> {
        let base = match (
            self.length_includes_header,
            self.length_includes_length_field,
        ) {
            (true, true) => 0,
            (true, false) => self.length_bytes as i128,
            (false, true) => self.length_offset as i128,
            (false, false) => (self.length_offset + self.length_bytes) as i128,
        };
        let total = declared as i128 + base + self.length_adjust as i128;

        let field_end = (self.length_offset + self.length_bytes) as i128;
        let header_len = self.header.as_ref().map_or(0, Vec::len) as i128;
        let minimum = field_end.max(header_len).max(1);
        if total < minimum {
            return Err(CoreError::new(
                ErrorCode::ParseFailed,
                format!("长度字段推导出的帧总长非法：{total}"),
            ));
        }
        if total > self.max_frame_bytes as i128 {
            return Err(CoreError::new(
                ErrorCode::ParseFailed,
                format!("帧总长 {total} 超过 maxFrameBytes={}", self.max_frame_bytes),
            ));
        }
        Ok(total as usize)
    }

    /// 帧头不匹配时向后重新同步，返回是否应继续解析。
    fn resync(&mut self) -> bool {
        let Some(header) = &self.header else {
            return true;
        };
        if self.buffer.len() < header.len() {
            return false;
        }
        if self.buffer.starts_with(header) {
            return true;
        }
        match find_subslice(&self.buffer[1..], header) {
            Some(offset) => {
                self.buffer.drain(..offset + 1);
                true
            }
            None => {
                // 保留末尾可能是帧头前缀的字节，其余丢弃。
                let keep = header.len() - 1;
                let drop = self.buffer.len() - keep;
                self.buffer.drain(..drop);
                false
            }
        }
    }
}

impl Framer for LengthPrefixFramer {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<Vec<u8>>, CoreError> {
        if !data.is_empty() {
            self.buffer.extend_from_slice(data);
        }
        let mut frames = Vec::new();

        loop {
            if !self.resync() {
                break;
            }
            let field_end = self.length_offset + self.length_bytes;
            if self.buffer.len() < field_end {
                break;
            }
            let declared = read_length(
                &self.buffer[self.length_offset..field_end],
                self.length_endian,
            );
            let total = match self.frame_total(declared) {
                Ok(total) => total,
                Err(error) => {
                    self.buffer.clear();
                    return Err(error);
                }
            };
            if self.buffer.len() < total {
                break;
            }
            frames.push(self.buffer.drain(..total).collect());
        }

        Ok(frames)
    }

    fn reset(&mut self) {
        self.buffer.clear();
    }
}

/// 按字节序读取长度字段。
fn read_length(bytes: &[u8], endian: LengthEndian) -> u64 {
    let mut value = 0u64;
    match endian {
        LengthEndian::Be => {
            for byte in bytes {
                value = (value << 8) | u64::from(*byte);
            }
        }
        LengthEndian::Le => {
            for byte in bytes.iter().rev() {
                value = (value << 8) | u64::from(*byte);
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn framer(params: Value) -> Box<dyn Framer> {
        LengthPrefixFramer::from_params(&params).expect("创建 LENGTH_PREFIX 分帧器")
    }

    #[test]
    fn big_endian_total_length_split_across_chunks() {
        let mut framer = framer(json!({
            "lengthOffset": 0,
            "lengthBytes": 2,
            "lengthEndian": "BE",
            "lengthIncludesHeader": true,
            "lengthIncludesLengthField": true,
            "maxFrameBytes": 1024
        }));
        let frame = b"\x00\x07hello";

        assert!(framer.feed(&frame[..3]).expect("半包").is_empty());
        let frames = framer
            .feed(&[&frame[3..], b"\x00\x07world"].concat())
            .expect("粘包");
        assert_eq!(
            frames,
            vec![b"\x00\x07hello".to_vec(), b"\x00\x07world".to_vec()]
        );
    }

    #[test]
    fn little_endian_payload_length() {
        let mut framer = framer(json!({
            "lengthOffset": 0,
            "lengthBytes": 1,
            "lengthEndian": "LE",
            "lengthIncludesHeader": false,
            "lengthIncludesLengthField": false,
            "maxFrameBytes": 1024
        }));
        let frames = framer.feed(b"\x04abcd\x02xy").expect("小端长度前缀");
        assert_eq!(frames, vec![b"\x04abcd".to_vec(), b"\x02xy".to_vec()]);
    }

    #[test]
    fn length_including_header_only() {
        let mut framer = framer(json!({
            "lengthOffset": 2,
            "lengthBytes": 2,
            "lengthEndian": "BE",
            "lengthIncludesHeader": true,
            "lengthIncludesLengthField": false,
            "maxFrameBytes": 1024
        }));
        // 长度值 5 = 2 字节帧头 + 3 字节负载；总长 7。
        let frames = framer.feed(b"\xAA\xBB\x00\x05pqr").expect("含帧头长度");
        assert_eq!(frames, vec![b"\xAA\xBB\x00\x05pqr".to_vec()]);
    }

    #[test]
    fn length_including_length_field_only() {
        let mut framer = framer(json!({
            "lengthOffset": 0,
            "lengthBytes": 2,
            "lengthEndian": "BE",
            "lengthIncludesHeader": false,
            "lengthIncludesLengthField": true,
            "maxFrameBytes": 1024
        }));
        let frames = framer.feed(b"\x00\x06abcd").expect("含长度字段长度");
        assert_eq!(frames, vec![b"\x00\x06abcd".to_vec()]);
    }

    #[test]
    fn length_adjust_keeps_tail_bytes() {
        let mut framer = framer(json!({
            "lengthOffset": 0,
            "lengthBytes": 1,
            "lengthEndian": "BE",
            "lengthIncludesHeader": false,
            "lengthIncludesLengthField": false,
            "lengthAdjust": 1,
            "maxFrameBytes": 1024
        }));
        // 长度值 3 只覆盖负载，lengthAdjust=1 补偿尾部校验字节。
        let frames = framer.feed(b"\x03abc\x9c").expect("尾部补偿");
        assert_eq!(frames, vec![b"\x03abc\x9c".to_vec()]);
    }

    #[test]
    fn header_mismatch_is_discarded_and_resynchronized() {
        let mut framer = framer(json!({
            "lengthOffset": 2,
            "lengthBytes": 2,
            "lengthEndian": "BE",
            "lengthIncludesHeader": true,
            "lengthIncludesLengthField": true,
            "headerHex": "AA BB",
            "maxFrameBytes": 1024
        }));

        assert!(framer.feed(b"\xCC\xDD").expect("噪声").is_empty());
        let frames = framer.feed(b"\xAA\xBB\x00\x06hi").expect("重新同步");
        assert_eq!(frames, vec![b"\xAA\xBB\x00\x06hi".to_vec()]);
    }

    #[test]
    fn oversize_frame_returns_parse_failed() {
        let mut framer = framer(json!({
            "lengthOffset": 0,
            "lengthBytes": 2,
            "lengthEndian": "BE",
            "lengthIncludesHeader": true,
            "lengthIncludesLengthField": true,
            "maxFrameBytes": 8
        }));
        let error = framer.feed(b"\x00\x64payload").expect_err("超过上限应失败");
        assert_eq!(error.code, ErrorCode::ParseFailed);
        // 错误后缓冲已清空，可继续使用。
        assert!(framer.feed(b"\x00\x08abcdef").expect("恢复解析").len() == 1);
    }

    #[test]
    fn invalid_params_return_invalid_argument() {
        for params in [
            json!({ "lengthOffset": 0, "lengthBytes": 0, "lengthEndian": "BE", "maxFrameBytes": 8 }),
            json!({ "lengthOffset": 0, "lengthBytes": 2, "lengthEndian": "MIDDLE", "maxFrameBytes": 8 }),
            json!({ "lengthOffset": 0, "lengthBytes": 2, "lengthEndian": "BE", "maxFrameBytes": 0 }),
            json!({
                "lengthOffset": 0,
                "lengthBytes": 2,
                "lengthEndian": "BE",
                "headerHex": "ABC",
                "maxFrameBytes": 8
            }),
        ] {
            let error = LengthPrefixFramer::from_params(&params)
                .err()
                .expect("非法参数应失败");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
        }
    }
}
