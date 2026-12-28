//! 校验算法与注册表。
//!
//! 算法全部来自 `data/algorithms/` 下的 Lua 脚本（六个默认算法由内嵌种子
//! 首次启动写入），提供 [`ChecksumDef`] 的区间计算、验证与写入能力。
//! 算法正确性由种子脚本与标准测试向量保证。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::algo::params::{AlgorithmParams, ParamReadiness};
use crate::error::{CoreError, ErrorCode};
use crate::framing::encode_hex;
use crate::message::ChecksumResult;
use crate::pack::model::Endian;
use crate::vars::{ConnVarContext, VariableDef};

pub mod registry;

pub use registry::{algorithms, compute, is_supported, width};

/// 校验定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumDef {
    /// 校验名称，供变量占位符与规则引用。
    pub name: String,
    /// 算法名。
    pub algorithm: String,
    /// 计算区间起始下标；负数表示从帧尾倒数（`-1` 为末字节）。
    pub range_from: i64,
    /// 计算区间结束下标（含）；负数含义同 `range_from`。
    pub range_to: i64,
    /// 组装时写入位置；负数含义同 `range_from`。
    pub write_offset: i64,
    /// 写入字节数。
    pub write_bytes: usize,
    /// 写入字节序。
    pub endian: Endian,
    /// 脚本算法参数绑定：算法参数名 → 协议包变量名；内置算法不得携带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<BTreeMap<String, String>>,
}

impl ChecksumDef {
    /// 计算区间对应的闭区间 `[start, end]` 下标。
    pub fn resolved_range(&self, frame_len: usize) -> Result<(usize, usize), CoreError> {
        let start = resolve_index(self.range_from, frame_len)?;
        let end = resolve_index(self.range_to, frame_len)?;
        if start > end {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!("校验 {} 的区间起止反向", self.name),
            ));
        }
        Ok((start, end))
    }

    /// 计算写入位置下标。
    pub fn resolved_write_offset(&self, frame_len: usize) -> Result<usize, CoreError> {
        resolve_index(self.write_offset, frame_len)
    }

    /// 按定义计算校验值对应的字节序列（宽度为 `writeBytes`）。
    pub fn computed_bytes(&self, frame: &[u8]) -> Result<Vec<u8>, CoreError> {
        self.computed_bytes_with(frame, None)
    }

    /// 按定义计算校验值字节；脚本使用已解析的参数与系统字节序。
    ///
    /// 脚本直接返回最终上线字节，输出长度必须等于 `writeBytes`。声明了
    /// `endian` 系统参数的脚本按协议包字节序输出；未声明的脚本仍要求
    /// `endian = NONE`。
    pub fn computed_bytes_with(
        &self,
        frame: &[u8],
        params: Option<&AlgorithmParams>,
    ) -> Result<Vec<u8>, CoreError> {
        let (start, end) = self.resolved_range(frame.len())?;
        let data = &frame[start..=end];
        let spec = registry::find(&self.algorithm).ok_or_else(|| {
            CoreError::new(
                ErrorCode::PackInvalid,
                format!("不支持的校验算法：{}", self.algorithm),
            )
        })?;
        let script = spec.script().ok_or_else(|| {
            CoreError::new(ErrorCode::Internal, "脚本算法缺少元数据")
        })?;
        if !script.manifest.has_system_endian() && self.endian != Endian::None {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!(
                    "脚本算法 {} 未声明 endian 系统参数，字节序必须为 NONE",
                    self.algorithm
                ),
            ));
        }
        if self.write_bytes == 0 || self.write_bytes > script.manifest.width {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!(
                    "校验 {} 的算法只有 {} 字节，不能写入 {} 字节",
                    self.algorithm, script.manifest.width, self.write_bytes
                ),
            ));
        }
        let mut effective = match params {
            Some(params) => params.clone(),
            None => AlgorithmParams::with_system_defaults(&script.manifest, self.endian)?,
        };
        crate::algo::params::apply_system_params(&script.manifest, self.endian, &mut effective);
        crate::algo::params::ensure_required(&script.manifest, &effective)?;
        let bytes = registry::compute_bytes(&self.algorithm, data, Some(&effective))?;
        if bytes.len() != self.write_bytes {
            return Err(CoreError::new(
                ErrorCode::BuildFailed,
                format!(
                    "脚本算法 {} 返回 {} 字节，写入宽度为 {}",
                    self.algorithm,
                    bytes.len(),
                    self.write_bytes
                ),
            ));
        }
        Ok(bytes)
    }
}

/// 把可能为负的下标解析为帧内绝对下标。
pub fn resolve_index(index: i64, frame_len: usize) -> Result<usize, CoreError> {
    if index >= 0 {
        let index = usize::try_from(index)
            .map_err(|_| CoreError::new(ErrorCode::PackInvalid, "校验区间下标超出范围"))?;
        if index >= frame_len {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!("校验区间下标 {index} 超出帧长 {frame_len}"),
            ));
        }
        Ok(index)
    } else {
        let resolved = frame_len as i64 + index;
        if resolved < 0 {
            return Err(CoreError::new(
                ErrorCode::PackInvalid,
                format!("校验区间负下标 {index} 超出帧长 {frame_len}"),
            ));
        }
        Ok(resolved as usize)
    }
}

/// 按算法宽度与字节序编码校验值，并裁剪/补零到 `write_bytes`。
pub fn encode_value(
    algorithm: &str,
    value: u64,
    endian: Endian,
    write_bytes: usize,
) -> Result<Vec<u8>, CoreError> {
    let width = registry::width(algorithm).ok_or_else(|| {
        CoreError::new(
            ErrorCode::PackInvalid,
            format!("不支持的校验算法：{algorithm}"),
        )
    })?;
    if write_bytes == 0 || write_bytes > 8 {
        return Err(CoreError::new(
            ErrorCode::PackInvalid,
            "校验写入字节数必须在 1..=8 之间",
        ));
    }
    if write_bytes > width {
        return Err(CoreError::new(
            ErrorCode::PackInvalid,
            format!("校验 {algorithm} 只有 {width} 字节，不能写入 {write_bytes} 字节"),
        ));
    }
    Ok(endian.write_u64(value, write_bytes))
}

/// 验证帧内校验值。
///
/// 写入位置越界或算法不支持时返回 `PACK_INVALID`；调用方可以把错误
/// 转换为未通过的 [`ChecksumResult`]。
pub fn verify(def: &ChecksumDef, frame: &[u8]) -> Result<ChecksumResult, CoreError> {
    verify_with_params(def, frame, None)
}

/// 带脚本参数的校验。
pub fn verify_with_params(
    def: &ChecksumDef,
    frame: &[u8],
    params: Option<&AlgorithmParams>,
) -> Result<ChecksumResult, CoreError> {
    let offset = def.resolved_write_offset(frame.len())?;
    let end = offset
        .checked_add(def.write_bytes)
        .ok_or_else(|| CoreError::new(ErrorCode::PackInvalid, "校验写入区间溢出"))?;
    if def.write_bytes == 0 || end > frame.len() {
        return Err(CoreError::new(
            ErrorCode::PackInvalid,
            format!(
                "校验 {} 写入区间 [{offset}, {end}) 超出帧长 {}",
                def.name,
                frame.len()
            ),
        ));
    }
    let expected = &frame[offset..end];
    let actual = def.computed_bytes_with(frame, params)?;
    Ok(ChecksumResult {
        name: def.name.clone(),
        algorithm: def.algorithm.clone(),
        expected_hex: encode_hex(expected),
        actual_hex: encode_hex(&actual),
        passed: expected == actual.as_slice(),
        verified: true,
        note: None,
    })
}

/// 校验结果：可能因参数不是常量而无法校验。
#[derive(Debug, Clone, PartialEq)]
pub enum VerifyOutcome {
    /// 已完成校验。
    Verified(ChecksumResult),
    /// 无法校验（脚本参数绑定的变量不是常量），原因可展示给用户。
    Unverified(String),
}

/// 拆解方向的校验：脚本算法只用 `CONSTANT` 变量解析参数。
///
/// 内置算法行为不变；脚本参数无法确定时返回 `Unverified` 而不是失败。
pub fn verify_with_variables(
    def: &ChecksumDef,
    frame: &[u8],
    variables: &[VariableDef],
    conn: Option<&ConnVarContext<'_>>,
) -> Result<VerifyOutcome, CoreError> {
    if registry::script_of(&def.algorithm).is_none() {
        return Ok(VerifyOutcome::Verified(verify(def, frame)?));
    }
    match crate::algo::params::resolve_for_verify(def, variables, conn)? {
        ParamReadiness::Unverified(reason) => Ok(VerifyOutcome::Unverified(reason)),
        ParamReadiness::Ready(params) => Ok(VerifyOutcome::Verified(verify_with_params(
            def,
            frame,
            Some(&params),
        )?)),
    }
}

/// 把校验值写入帧内指定位置。
pub fn write(def: &ChecksumDef, frame: &mut [u8]) -> Result<(), CoreError> {
    let bytes = def.computed_bytes(frame)?;
    write_with_bytes(def, frame, &bytes)
}

/// 把已计算好的校验字节写入帧内指定位置。
///
/// 供组装器在脚本参数已解析后复用同一次计算结果。
pub fn write_with_bytes(
    def: &ChecksumDef,
    frame: &mut [u8],
    bytes: &[u8],
) -> Result<(), CoreError> {
    let offset = def.resolved_write_offset(frame.len())?;
    let end = offset
        .checked_add(bytes.len())
        .ok_or_else(|| CoreError::new(ErrorCode::BuildFailed, "校验写入区间溢出"))?;
    if end > frame.len() {
        return Err(CoreError::new(
            ErrorCode::BuildFailed,
            format!(
                "校验 {} 写入区间 [{offset}, {end}) 超出帧长 {}",
                def.name,
                frame.len()
            ),
        ));
    }
    frame[offset..end].copy_from_slice(bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::decode_hex;

    fn def(algorithm: &str, range_from: i64, range_to: i64, write_bytes: usize) -> ChecksumDef {
        ChecksumDef {
            name: "tail".to_string(),
            algorithm: algorithm.to_string(),
            range_from,
            range_to,
            write_offset: -1,
            write_bytes,
            endian: Endian::None,
            params: None,
        }
    }

    #[test]
    fn computed_bytes_use_tail_relative_range() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let data = decode_hex("010203").expect("HEX");
        let sum = def("SUM8", 0, -2, 1);
        assert_eq!(sum.computed_bytes(&data).expect("计算"), vec![0x03]);

        let crc = def("CRC16_MODBUS", 0, -3, 2);
        assert_eq!(crc.computed_bytes(&data).expect("计算"), vec![0x80, 0x7e]);
    }

    #[test]
    fn verify_reports_expected_and_actual() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let good = decode_hex("010203").expect("HEX");
        let def = def("SUM8", 0, -2, 1);
        let result = verify(&def, &good).expect("验证");
        assert!(result.passed);
        assert_eq!(result.expected_hex, "03");
        assert_eq!(result.actual_hex, "03");

        let bad = decode_hex("010204").expect("HEX");
        let result = verify(&def, &bad).expect("验证");
        assert!(!result.passed);
        assert_eq!(result.expected_hex, "04");
        assert_eq!(result.actual_hex, "03");
    }

    #[test]
    fn write_patches_checksum_into_frame() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut frame = decode_hex("010200").expect("HEX");
        let def = def("SUM8", 0, -2, 1);
        write(&def, &mut frame).expect("写入");
        assert_eq!(encode_hex(&frame), "010203");
    }

    #[test]
    fn big_endian_and_little_endian_writes() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let mut frame = decode_hex("01020000").expect("HEX");
        let mut big = def("CRC16_CCITT_FALSE", 0, -3, 2);
        big.write_offset = 2;
        big.endian = Endian::Be;
        write(&big, &mut frame).expect("大端写入");

        let mut little_frame = decode_hex("01020000").expect("HEX");
        let mut little = big.clone();
        little.endian = Endian::Le;
        write(&little, &mut little_frame).expect("小端写入");

        assert_eq!(
            encode_hex(&frame[2..]),
            encode_hex(&little_frame[2..].iter().rev().copied().collect::<Vec<_>>())
        );
    }

    #[test]
    fn invalid_algorithm_and_range_are_rejected() {
        let _guard = crate::checksum::registry::test_registry_lock();
        let data = decode_hex("0102").expect("HEX");
        let unknown = def("MD5", 0, -1, 1);
        assert_eq!(
            unknown.computed_bytes(&data).expect_err("未知算法").code,
            ErrorCode::PackInvalid
        );

        let reversed = def("SUM8", 1, 0, 1);
        assert_eq!(
            reversed.computed_bytes(&data).expect_err("区间反向").code,
            ErrorCode::PackInvalid
        );

        let too_wide = def("SUM8", 0, -1, 2);
        assert_eq!(
            too_wide.computed_bytes(&data).expect_err("宽度超限").code,
            ErrorCode::PackInvalid
        );
    }
}
