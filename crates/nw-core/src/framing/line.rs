//! 行分隔分帧器。
//!
//! 参数（DESIGN 6.4）：`delimiterHex`、`keepDelimiter`、`maxFrameBytes`。
//! 连续分隔符之间的空内容按空帧返回。

use serde::Deserialize;
use serde_json::Value;

use crate::error::{CoreError, ErrorCode};

use super::{decode_hex, find_subslice, Framer, DEFAULT_MAX_FRAME_BYTES};

/// 行分隔参数。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LineParams {
    delimiter_hex: String,
    #[serde(default)]
    keep_delimiter: bool,
    #[serde(default = "default_max_frame_bytes")]
    max_frame_bytes: usize,
}

/// 返回默认单帧上限。
fn default_max_frame_bytes() -> usize {
    DEFAULT_MAX_FRAME_BYTES
}

/// 行分隔分帧器。
pub struct LineFramer {
    delimiter: Vec<u8>,
    keep_delimiter: bool,
    max_frame_bytes: usize,
    buffer: Vec<u8>,
}

impl LineFramer {
    /// 从 JSON 参数创建分帧器；参数非法返回 `INVALID_ARGUMENT`。
    pub fn from_params(params: &Value) -> Result<Box<dyn Framer>, CoreError> {
        let parsed: LineParams = serde_json::from_value(params.clone())
            .map_err(|error| CoreError::invalid_argument(format!("LINE 参数非法：{error}")))?;
        if parsed.max_frame_bytes == 0 {
            return Err(CoreError::invalid_argument("maxFrameBytes 必须大于 0"));
        }
        let delimiter = decode_hex(&parsed.delimiter_hex).map_err(|reason| {
            CoreError::invalid_argument(format!("delimiterHex 非法：{reason}"))
        })?;
        if delimiter.is_empty() {
            return Err(CoreError::invalid_argument("delimiterHex 不能为空"));
        }
        if delimiter.len() > parsed.max_frame_bytes {
            return Err(CoreError::invalid_argument(
                "delimiterHex 长度超过 maxFrameBytes",
            ));
        }
        Ok(Box::new(Self {
            delimiter,
            keep_delimiter: parsed.keep_delimiter,
            max_frame_bytes: parsed.max_frame_bytes,
            buffer: Vec::new(),
        }))
    }

    /// 清空缓冲并构造超限错误。
    fn oversize(&mut self) -> CoreError {
        self.buffer.clear();
        CoreError::new(
            ErrorCode::ParseFailed,
            format!("帧长度超过 maxFrameBytes={}", self.max_frame_bytes),
        )
    }
}

impl Framer for LineFramer {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<Vec<u8>>, CoreError> {
        if !data.is_empty() {
            self.buffer.extend_from_slice(data);
        }
        let mut frames = Vec::new();

        while let Some(position) = find_subslice(&self.buffer, &self.delimiter) {
            if position > self.max_frame_bytes {
                return Err(self.oversize());
            }
            let end = position + self.delimiter.len();
            let frame_len = if self.keep_delimiter { end } else { position };
            if frame_len > self.max_frame_bytes {
                return Err(self.oversize());
            }
            let frame: Vec<u8> = self.buffer.drain(..end).collect();
            frames.push(if self.keep_delimiter {
                frame
            } else {
                frame[..frame_len].to_vec()
            });
        }

        if self.buffer.len() > self.max_frame_bytes {
            return Err(self.oversize());
        }
        Ok(frames)
    }

    fn reset(&mut self) {
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn framer(params: Value) -> Box<dyn Framer> {
        LineFramer::from_params(&params).expect("创建 LINE 分帧器")
    }

    #[test]
    fn crlf_lines_across_chunks() {
        let mut framer = framer(json!({
            "delimiterHex": "0D0A",
            "keepDelimiter": false,
            "maxFrameBytes": 64
        }));
        assert!(framer.feed(b"alpha\r").expect("半包").is_empty());
        let frames = framer.feed(b"\nbeta\r\ngamma").expect("粘包");
        assert_eq!(frames, vec![b"alpha".to_vec(), b"beta".to_vec()]);
        let frames = framer.feed(b"\r\n").expect("尾部补全");
        assert_eq!(frames, vec![b"gamma".to_vec()]);
    }

    #[test]
    fn delimiter_can_be_kept() {
        let mut framer = framer(json!({
            "delimiterHex": "0A",
            "keepDelimiter": true,
            "maxFrameBytes": 64
        }));
        let frames = framer.feed(b"one\ntwo\n").expect("保留分隔符");
        assert_eq!(frames, vec![b"one\n".to_vec(), b"two\n".to_vec()]);
    }

    #[test]
    fn oversize_without_delimiter_returns_parse_failed() {
        let mut framer = framer(json!({
            "delimiterHex": "0A",
            "keepDelimiter": false,
            "maxFrameBytes": 4
        }));
        let error = framer.feed(b"abcdef").expect_err("超限应失败");
        assert_eq!(error.code, ErrorCode::ParseFailed);
        let frames = framer.feed(b"ok\n").expect("错误后可恢复");
        assert_eq!(frames, vec![b"ok".to_vec()]);
    }

    #[test]
    fn invalid_params_return_invalid_argument() {
        for params in [
            json!({ "delimiterHex": "", "keepDelimiter": false, "maxFrameBytes": 8 }),
            json!({ "delimiterHex": "ZZ", "keepDelimiter": false, "maxFrameBytes": 8 }),
            json!({ "delimiterHex": "0A", "keepDelimiter": false, "maxFrameBytes": 0 }),
            json!({ "keepDelimiter": false, "maxFrameBytes": 8 }),
        ] {
            let error = LineFramer::from_params(&params)
                .err()
                .expect("非法参数应失败");
            assert_eq!(error.code, ErrorCode::InvalidArgument);
        }
    }
}
