//! RAW 分帧器。
//!
//! 不做切分，每次读取块直接作为一帧返回。

use crate::error::CoreError;

use super::Framer;

/// RAW 分帧器。
#[derive(Debug, Default)]
pub struct RawFramer;

impl Framer for RawFramer {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<Vec<u8>>, CoreError> {
        if data.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(vec![data.to_vec()])
        }
    }

    fn reset(&mut self) {
        // RAW 不保留状态。
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_passes_through_each_chunk() {
        let mut framer = RawFramer;
        assert_eq!(
            framer.feed(b"abc").expect("RAW 分帧"),
            vec![b"abc".to_vec()]
        );
        assert_eq!(framer.feed(b"de").expect("RAW 分帧"), vec![b"de".to_vec()]);
        assert!(framer.feed(b"").expect("空块").is_empty());
    }
}
