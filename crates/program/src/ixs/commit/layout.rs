//! Commit-curve and commit-oracle request layouts.
//!
//! Spec §5 names the three bands each instruction writes and leaves the packed
//! layout out. This module is the program's assignment: one `repr(C)` `Pod`
//! struct per instruction, decoded and encoded with `bytemuck`. Instruction
//! bytes are not assumed to be aligned, so decode uses an unaligned read.

use bytemuck::{Pod, Zeroable};
use core::mem::{align_of, size_of};
use propamm_core::{
    constants::{CURVE_BAND_LEN, ORACLE_BAND_LEN},
    CurveBand, OracleBand, CURVE_BAND_COUNT, ORACLE_BAND_COUNT,
};

use crate::{error::PropammError, pool::pool_layout::pod};

/// Packed commit-curve request body length, excluding the instruction discriminator.
pub const COMMIT_CURVE_REQUEST_LEN: usize = size_of::<CommitCurveRequest>();

/// Packed commit-oracle request body length, excluding the instruction discriminator.
pub const COMMIT_ORACLE_REQUEST_LEN: usize = size_of::<CommitOracleRequest>();

/// Packed commit-curve request. One `bytemuck` cast covers the three bands.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommitCurveRequest {
    /// Three curve bands that replace the stored curve.
    pub curve: [pod::CurveBand; CURVE_BAND_COUNT],
}

/// Packed commit-oracle request. One `bytemuck` cast covers the three bands.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommitOracleRequest {
    /// Three oracle bands that replace the stored oracle.
    pub oracle: [pod::OracleBand; ORACLE_BAND_COUNT],
}

// SAFETY: these request structs are `repr(C)` arrays of `Pod` bands with no
// implicit padding.
unsafe impl Zeroable for CommitCurveRequest {}
unsafe impl Pod for CommitCurveRequest {}
unsafe impl Zeroable for CommitOracleRequest {}
unsafe impl Pod for CommitOracleRequest {}

impl CommitCurveRequest {
    /// Curve bands, borrowed as the core type.
    pub fn curve_bands(&self) -> &[CurveBand; CURVE_BAND_COUNT] {
        const _: () = assert!(size_of::<pod::CurveBand>() == size_of::<CurveBand>());
        const _: () = assert!(align_of::<pod::CurveBand>() == align_of::<CurveBand>());
        // SAFETY: `pod::CurveBand` is `repr(transparent)` over `CurveBand`.
        unsafe {
            &*(&self.curve as *const [pod::CurveBand; CURVE_BAND_COUNT]
                as *const [CurveBand; CURVE_BAND_COUNT])
        }
    }
}

impl CommitOracleRequest {
    /// Oracle bands, borrowed as the core type.
    pub fn oracle_bands(&self) -> &[OracleBand; ORACLE_BAND_COUNT] {
        const _: () = assert!(size_of::<pod::OracleBand>() == size_of::<OracleBand>());
        const _: () = assert!(align_of::<pod::OracleBand>() == align_of::<OracleBand>());
        // SAFETY: `pod::OracleBand` is `repr(transparent)` over `OracleBand`.
        unsafe {
            &*(&self.oracle as *const [pod::OracleBand; ORACLE_BAND_COUNT]
                as *const [OracleBand; ORACLE_BAND_COUNT])
        }
    }
}

/// Decode a commit-curve request body with one `bytemuck` read.
pub fn decode_commit_curve_request(body: &[u8]) -> Result<CommitCurveRequest, PropammError> {
    if body.len() < COMMIT_CURVE_REQUEST_LEN {
        return Err(PropammError::InvalidCommitCurveRequest);
    }
    match bytemuck::try_pod_read_unaligned(&body[..COMMIT_CURVE_REQUEST_LEN]) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidCommitCurveRequest),
    }
}

/// Decode a commit-oracle request body with one `bytemuck` read.
pub fn decode_commit_oracle_request(body: &[u8]) -> Result<CommitOracleRequest, PropammError> {
    if body.len() < COMMIT_ORACLE_REQUEST_LEN {
        return Err(PropammError::InvalidCommitOracleRequest);
    }
    match bytemuck::try_pod_read_unaligned(&body[..COMMIT_ORACLE_REQUEST_LEN]) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidCommitOracleRequest),
    }
}

/// Encode `request` into `out`. `out` must be at least [`COMMIT_CURVE_REQUEST_LEN`].
pub fn encode_commit_curve_request(
    request: &CommitCurveRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    if out.len() < COMMIT_CURVE_REQUEST_LEN {
        return Err(PropammError::InvalidCommitCurveRequest);
    }
    out[..COMMIT_CURVE_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

/// Encode `request` into `out`. `out` must be at least [`COMMIT_ORACLE_REQUEST_LEN`].
pub fn encode_commit_oracle_request(
    request: &CommitOracleRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    if out.len() < COMMIT_ORACLE_REQUEST_LEN {
        return Err(PropammError::InvalidCommitOracleRequest);
    }
    out[..COMMIT_ORACLE_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

const _: () = assert!(align_of::<CommitCurveRequest>() == 8);
const _: () = assert!(align_of::<CommitOracleRequest>() == 8);
const _: () = assert!(COMMIT_CURVE_REQUEST_LEN == CURVE_BAND_COUNT * CURVE_BAND_LEN);
const _: () = assert!(COMMIT_ORACLE_REQUEST_LEN == ORACLE_BAND_COUNT * ORACLE_BAND_LEN);
const _: () = assert!(COMMIT_CURVE_REQUEST_LEN == 120);
const _: () = assert!(COMMIT_ORACLE_REQUEST_LEN == 216);

#[cfg(target_endian = "big")]
compile_error!("commit request layout assumes a little-endian target");

#[cfg(test)]
mod tests {
    use super::{
        decode_commit_curve_request, decode_commit_oracle_request, encode_commit_curve_request,
        encode_commit_oracle_request, CommitCurveRequest, CommitOracleRequest,
        COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN,
    };
    use crate::pool::pool_layout::pod;
    use propamm_core::{CurveBand, Fp48, OracleBand, FP48_ONE};

    #[test]
    fn commit_curve_request_round_trips() {
        let request = CommitCurveRequest {
            curve: [pod::CurveBand(CurveBand {
                coefficient: Fp48::new(FP48_ONE),
                low_edge: -10,
                high_edge: 10,
                mode: 1,
                _pad: [0; 7],
            }); 3],
        };
        let mut encoded = [0u8; COMMIT_CURVE_REQUEST_LEN];
        encode_commit_curve_request(&request, &mut encoded).expect("encode");
        let decoded = decode_commit_curve_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn commit_oracle_request_round_trips() {
        let request = CommitOracleRequest {
            oracle: [pod::OracleBand(OracleBand {
                coefficient: Fp48::new(FP48_ONE),
                subtraction: Fp48::ZERO,
                addition: Fp48::ZERO,
                low_bound: 0,
                high_bound: 100,
                mode: 1,
                _pad: [0; 7],
            }); 3],
        };
        let mut encoded = [0u8; COMMIT_ORACLE_REQUEST_LEN];
        encode_commit_oracle_request(&request, &mut encoded).expect("encode");
        let decoded = decode_commit_oracle_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn commit_requests_reject_short_body() {
        assert_eq!(
            decode_commit_curve_request(&[0u8; 8]).unwrap_err(),
            crate::error::PropammError::InvalidCommitCurveRequest
        );
        assert_eq!(
            decode_commit_oracle_request(&[0u8; 8]).unwrap_err(),
            crate::error::PropammError::InvalidCommitOracleRequest
        );
    }
}
