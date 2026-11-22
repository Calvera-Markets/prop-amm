//! Setup-write and advance-to-live-quotes request layouts.
//!
//! Spec §5 names the fields and leaves the packed layout out. This module is
//! the program's assignment: one `repr(C)` `Pod` struct per instruction,
//! decoded and encoded with `bytemuck`. Instruction bytes are not assumed to
//! be aligned, so decode uses an unaligned read. The packed size is the
//! struct size.

use bytemuck::{Pod, Zeroable};
use core::mem::{align_of, size_of};
use propamm_core::{Fp48, LadderPair, LADDER_PAIR_COUNT};

use crate::{error::PropammError, pool::pool_layout::pod};

/// Set-base-addend request. The pool stores the low 16 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetBaseAddendRequest {
    /// Requested addend. Only the low 16 bits are stored.
    pub value: u64,
}

/// Set-ladder request. Ten key and value pairs.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetLadderRequest {
    /// Ten ladder pairs.
    pub ladder: [pod::LadderPair; LADDER_PAIR_COUNT],
}

/// Set-late-scale request.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetLateScaleRequest {
    /// Late scale stored on the pool.
    pub late_scale: i64,
}

/// Set-quote-divisor request. Packed low half and high half.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetQuoteDivisorRequest {
    /// Packed quote divisor.
    pub quote_divisor: u64,
}

/// Set-direction-scales request. One addend per direction.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetDirectionScalesRequest {
    /// Direction-0 scale.
    pub direction_scale_0: i64,
    /// Direction-1 scale.
    pub direction_scale_1: i64,
}

/// Advance-to-live-quotes request.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdvanceToLiveQuotesRequest {
    /// Live price stored on the pool.
    pub live_price: pod::Fp48,
    /// Quote sequence stored on the pool.
    pub quote_sequence: u64,
}

// SAFETY: these request structs are `repr(C)`, every field is `Pod`, and the
// layouts have no implicit padding.
unsafe impl Zeroable for SetBaseAddendRequest {}
unsafe impl Pod for SetBaseAddendRequest {}
unsafe impl Zeroable for SetLadderRequest {}
unsafe impl Pod for SetLadderRequest {}
unsafe impl Zeroable for SetLateScaleRequest {}
unsafe impl Pod for SetLateScaleRequest {}
unsafe impl Zeroable for SetQuoteDivisorRequest {}
unsafe impl Pod for SetQuoteDivisorRequest {}
unsafe impl Zeroable for SetDirectionScalesRequest {}
unsafe impl Pod for SetDirectionScalesRequest {}
unsafe impl Zeroable for AdvanceToLiveQuotesRequest {}
unsafe impl Pod for AdvanceToLiveQuotesRequest {}

impl SetLadderRequest {
    /// Ladder pairs, borrowed as the core type.
    pub fn ladder_pairs(&self) -> &[LadderPair; LADDER_PAIR_COUNT] {
        const _: () = assert!(size_of::<pod::LadderPair>() == size_of::<LadderPair>());
        const _: () = assert!(align_of::<pod::LadderPair>() == align_of::<LadderPair>());
        // SAFETY: `pod::LadderPair` is `repr(transparent)` over `LadderPair`.
        unsafe {
            &*(&self.ladder as *const [pod::LadderPair; LADDER_PAIR_COUNT]
                as *const [LadderPair; LADDER_PAIR_COUNT])
        }
    }
}

impl AdvanceToLiveQuotesRequest {
    /// Live price.
    pub const fn live_price(&self) -> Fp48 {
        self.live_price.0
    }
}

fn decode_request<T: Pod>(body: &[u8]) -> Result<T, PropammError> {
    match bytemuck::try_pod_read_unaligned(body) {
        Ok(request) => Ok(request),
        Err(_) => Err(PropammError::InvalidSetupRequest),
    }
}

fn encode_request<T: Pod>(request: &T, out: &mut [u8]) -> Result<(), PropammError> {
    let bytes = bytemuck::bytes_of(request);
    if out.len() < bytes.len() {
        return Err(PropammError::InvalidSetupRequest);
    }
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(())
}

/// Decode a set-base-addend body with one `bytemuck` read.
pub fn decode_set_base_addend(body: &[u8]) -> Result<SetBaseAddendRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_set_base_addend(
    request: &SetBaseAddendRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    encode_request(request, out)
}

/// Decode a set-ladder body with one `bytemuck` read.
pub fn decode_set_ladder(body: &[u8]) -> Result<SetLadderRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_set_ladder(request: &SetLadderRequest, out: &mut [u8]) -> Result<(), PropammError> {
    encode_request(request, out)
}

/// Decode a set-late-scale body with one `bytemuck` read.
pub fn decode_set_late_scale(body: &[u8]) -> Result<SetLateScaleRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_set_late_scale(
    request: &SetLateScaleRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    encode_request(request, out)
}

/// Decode a set-quote-divisor body with one `bytemuck` read.
pub fn decode_set_quote_divisor(body: &[u8]) -> Result<SetQuoteDivisorRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_set_quote_divisor(
    request: &SetQuoteDivisorRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    encode_request(request, out)
}

/// Decode a set-direction-scales body with one `bytemuck` read.
pub fn decode_set_direction_scales(body: &[u8]) -> Result<SetDirectionScalesRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_set_direction_scales(
    request: &SetDirectionScalesRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    encode_request(request, out)
}

/// Decode an advance-to-live-quotes body with one `bytemuck` read.
pub fn decode_advance_to_live_quotes(
    body: &[u8],
) -> Result<AdvanceToLiveQuotesRequest, PropammError> {
    decode_request(body)
}

/// Encode `request` into `out`. `out` must hold the packed request.
pub fn encode_advance_to_live_quotes(
    request: &AdvanceToLiveQuotesRequest,
    out: &mut [u8],
) -> Result<(), PropammError> {
    encode_request(request, out)
}

const _: () = assert!(align_of::<SetBaseAddendRequest>() == 8);
const _: () = assert!(size_of::<SetBaseAddendRequest>() == 8);
const _: () = assert!(align_of::<SetLadderRequest>() == 8);
const _: () = assert!(size_of::<SetLadderRequest>() == 160);
const _: () = assert!(align_of::<SetLateScaleRequest>() == 8);
const _: () = assert!(size_of::<SetLateScaleRequest>() == 8);
const _: () = assert!(align_of::<SetQuoteDivisorRequest>() == 8);
const _: () = assert!(size_of::<SetQuoteDivisorRequest>() == 8);
const _: () = assert!(align_of::<SetDirectionScalesRequest>() == 8);
const _: () = assert!(size_of::<SetDirectionScalesRequest>() == 16);
const _: () = assert!(align_of::<AdvanceToLiveQuotesRequest>() == 8);
const _: () = assert!(size_of::<AdvanceToLiveQuotesRequest>() == 24);
const _: () = assert!(core::mem::offset_of!(AdvanceToLiveQuotesRequest, live_price) == 0);
const _: () = assert!(core::mem::offset_of!(AdvanceToLiveQuotesRequest, quote_sequence) == 16);

#[cfg(target_endian = "big")]
compile_error!("setup request layouts assume a little-endian target");

#[cfg(test)]
mod tests {
    use super::{
        decode_advance_to_live_quotes, decode_set_base_addend, decode_set_direction_scales,
        decode_set_ladder, decode_set_late_scale, decode_set_quote_divisor,
        encode_advance_to_live_quotes, encode_set_base_addend, encode_set_direction_scales,
        encode_set_ladder, encode_set_late_scale, encode_set_quote_divisor,
        AdvanceToLiveQuotesRequest, SetBaseAddendRequest, SetDirectionScalesRequest,
        SetLadderRequest, SetLateScaleRequest, SetQuoteDivisorRequest,
    };
    use crate::pool::pool_layout::pod;
    use core::mem::size_of;
    use propamm_core::{Fp48, LadderPair, FP48_ONE};

    #[test]
    fn setup_requests_round_trip() {
        let base = SetBaseAddendRequest { value: 0x1_0005 };
        let mut encoded = [0u8; size_of::<SetBaseAddendRequest>()];
        encode_set_base_addend(&base, &mut encoded).expect("encode base addend");
        assert_eq!(decode_set_base_addend(&encoded).expect("decode"), base);

        let ladder = SetLadderRequest {
            ladder: [pod::LadderPair(LadderPair { key: 1, value: 2 }); 10],
        };
        let mut encoded = [0u8; size_of::<SetLadderRequest>()];
        encode_set_ladder(&ladder, &mut encoded).expect("encode ladder");
        assert_eq!(decode_set_ladder(&encoded).expect("decode"), ladder);

        let late = SetLateScaleRequest { late_scale: 4 };
        let mut encoded = [0u8; size_of::<SetLateScaleRequest>()];
        encode_set_late_scale(&late, &mut encoded).expect("encode late scale");
        assert_eq!(decode_set_late_scale(&encoded).expect("decode"), late);

        let divisor = SetQuoteDivisorRequest { quote_divisor: 9 };
        let mut encoded = [0u8; size_of::<SetQuoteDivisorRequest>()];
        encode_set_quote_divisor(&divisor, &mut encoded).expect("encode divisor");
        assert_eq!(decode_set_quote_divisor(&encoded).expect("decode"), divisor);

        let scales = SetDirectionScalesRequest {
            direction_scale_0: 5,
            direction_scale_1: 6,
        };
        let mut encoded = [0u8; size_of::<SetDirectionScalesRequest>()];
        encode_set_direction_scales(&scales, &mut encoded).expect("encode scales");
        assert_eq!(
            decode_set_direction_scales(&encoded).expect("decode"),
            scales
        );

        let advance = AdvanceToLiveQuotesRequest {
            live_price: pod::Fp48(Fp48::new(3 * FP48_ONE)),
            quote_sequence: 11,
        };
        let mut encoded = [0u8; size_of::<AdvanceToLiveQuotesRequest>()];
        encode_advance_to_live_quotes(&advance, &mut encoded).expect("encode advance");
        assert_eq!(
            decode_advance_to_live_quotes(&encoded).expect("decode"),
            advance
        );
    }

    #[test]
    fn setup_request_rejects_short_body() {
        let err = decode_set_base_addend(&[0u8; 4]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidSetupRequest);
        let err = decode_advance_to_live_quotes(&[0u8; 8]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidSetupRequest);
    }

    #[test]
    fn setup_request_decodes_unaligned_body() {
        let request = SetBaseAddendRequest { value: 0x1_0005 };
        let mut storage = [0u8; size_of::<SetBaseAddendRequest>() + 1];
        encode_set_base_addend(&request, &mut storage[1..]).expect("encode");
        assert_eq!(
            decode_set_base_addend(&storage[1..]).expect("unaligned decode"),
            request
        );
    }
}
