//! Create-pool request layout.
//!
//! Spec §5 names the create fields and leaves the packed layout out. This
//! module is the program's assignment: one `repr(C)` `Pod` struct, decoded
//! and encoded with `bytemuck`. Instruction bytes are not assumed to be
//! aligned, so decode uses an unaligned read.

use bytemuck::{Pod, Zeroable};
use core::mem::{align_of, size_of};
use pinocchio::Address;
use propamm_core::{
    constants::{CURVE_BAND_LEN, LADDER_PAIR_LEN, ORACLE_BAND_LEN},
    CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, CURVE_BAND_COUNT, LADDER_PAIR_COUNT,
    ORACLE_BAND_COUNT,
};

use crate::{error::PropammError, pool::pool_layout::pod};

/// Setup form. Create lands on `Created`.
pub const LANDING_SETUP: u8 = 0;

/// Live form. Create lands on `LiveQuotes`.
pub const LANDING_LIVE: u8 = 1;

/// Packed create-request body length, excluding the instruction discriminator.
pub const CREATE_REQUEST_LEN: usize = size_of::<CreateRequest>();

/// Create landing form selected by the first request byte.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreateLanding {
    /// Setup form. Lands on `Created`.
    Setup,
    /// Live form. Lands on `LiveQuotes`.
    Live,
}

/// Packed create-pool request. One `bytemuck` cast covers every field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CreateRequest {
    /// Landing form byte.
    pub landing: u8,
    /// Aligns the first address to offset 8.
    pub _pad_header: [u8; 7],
    /// Fallback authority and initial pool authority.
    pub fallback: pod::Address,
    /// Mint A.
    pub mint_a: pod::Address,
    /// Mint B.
    pub mint_b: pod::Address,
    /// Inventory mark from the request. A negative mark is rejected later.
    pub inventory_mark: i64,
    /// Published price.
    pub published_price: pod::Fp48,
    /// Live price.
    pub live_price: pod::Fp48,
    /// Quote sequence.
    pub quote_sequence: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Original quote slot. The live form replaces this with the clock slot.
    pub quote_slot: u64,
    /// Base addend. Create stores the low 16 bits.
    pub base_addend: u64,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Late scale.
    pub late_scale: i64,
    /// Packed quote divisor.
    pub quote_divisor: u64,
    /// Direction-0 scale.
    pub direction_scale_0: i64,
    /// Direction-1 scale.
    pub direction_scale_1: i64,
    /// Band divisor pair.
    pub divisors: pod::DivisorPair,
    /// Three curve bands.
    pub curve: [pod::CurveBand; CURVE_BAND_COUNT],
    /// Three oracle bands.
    pub oracle: [pod::OracleBand; ORACLE_BAND_COUNT],
    /// Ten ladder pairs.
    pub ladder: [pod::LadderPair; LADDER_PAIR_COUNT],
    /// Curve threshold word stored on the pool. Zero turns the tangent path off.
    pub curve_threshold: u64,
}

// SAFETY: `CreateRequest` is `repr(C)`, every field is `Pod`, and the layout
// has explicit padding with no implicit gaps.
unsafe impl Zeroable for CreateRequest {}
unsafe impl Pod for CreateRequest {}

impl CreateRequest {
    /// Decode the landing form.
    pub fn landing_form(&self) -> Result<CreateLanding, PropammError> {
        match self.landing {
            LANDING_SETUP => Ok(CreateLanding::Setup),
            LANDING_LIVE => Ok(CreateLanding::Live),
            _ => Err(PropammError::InvalidLandingPhase),
        }
    }

    /// Published price.
    pub const fn published_price(&self) -> Fp48 {
        self.published_price.0
    }

    /// Live price.
    pub const fn live_price(&self) -> Fp48 {
        self.live_price.0
    }

    /// Band divisor pair.
    pub const fn divisors(&self) -> DivisorPair {
        self.divisors.0
    }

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

/// Decode a create-request body with one `bytemuck` read.
pub fn decode_create_request(body: &[u8]) -> Result<CreateRequest, PropammError> {
    if body.len() < CREATE_REQUEST_LEN {
        return Err(PropammError::InvalidCreateRequest);
    }
    let request: CreateRequest = match bytemuck::try_pod_read_unaligned(&body[..CREATE_REQUEST_LEN])
    {
        Ok(request) => request,
        Err(_) => return Err(PropammError::InvalidCreateRequest),
    };
    request.landing_form()?;
    Ok(request)
}

/// Encode `request` into `out`. `out` must be at least [`CREATE_REQUEST_LEN`].
pub fn encode_create_request(request: &CreateRequest, out: &mut [u8]) -> Result<(), PropammError> {
    if out.len() < CREATE_REQUEST_LEN {
        return Err(PropammError::InvalidCreateRequest);
    }
    out[..CREATE_REQUEST_LEN].copy_from_slice(bytemuck::bytes_of(request));
    Ok(())
}

const _: () = assert!(align_of::<CreateRequest>() == 8);
const _: () = assert!(size_of::<CreateRequest>() == 736);
const _: () = assert!(core::mem::offset_of!(CreateRequest, landing) == 0);
const _: () = assert!(core::mem::offset_of!(CreateRequest, fallback) == 8);
const _: () = assert!(core::mem::offset_of!(CreateRequest, inventory_mark) == 104);
const _: () = assert!(core::mem::offset_of!(CreateRequest, published_price) == 112);
const _: () = assert!(core::mem::offset_of!(CreateRequest, curve) == 232);
const _: () = assert!(core::mem::offset_of!(CreateRequest, oracle) == 352);
const _: () = assert!(core::mem::offset_of!(CreateRequest, ladder) == 568);
const _: () = assert!(CURVE_BAND_COUNT * CURVE_BAND_LEN == 120);
const _: () = assert!(ORACLE_BAND_COUNT * ORACLE_BAND_LEN == 216);
const _: () = assert!(LADDER_PAIR_COUNT * LADDER_PAIR_LEN == 160);
const _: () = assert!(size_of::<Address>() == 32);

#[cfg(target_endian = "big")]
compile_error!("create request layout assumes a little-endian target");

#[cfg(test)]
mod tests {
    use super::{
        decode_create_request, encode_create_request, CreateRequest, CREATE_REQUEST_LEN,
        LANDING_SETUP,
    };
    use crate::pool::pool_layout::pod;
    use pinocchio::Address;
    use propamm_core::{CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, FP48_ONE};

    fn sample_request() -> CreateRequest {
        CreateRequest {
            landing: LANDING_SETUP,
            _pad_header: [0; 7],
            fallback: pod::Address(Address::new_from_array([1u8; 32])),
            mint_a: pod::Address(Address::new_from_array([2u8; 32])),
            mint_b: pod::Address(Address::new_from_array([3u8; 32])),
            inventory_mark: 1_000,
            published_price: pod::Fp48(Fp48::new(2 * FP48_ONE)),
            live_price: pod::Fp48(Fp48::ZERO),
            quote_sequence: 7,
            max_age: 20,
            quote_slot: 11,
            base_addend: 0x1_0005,
            scale_coefficient: 3,
            late_scale: 4,
            quote_divisor: 9,
            direction_scale_0: 5,
            direction_scale_1: 6,
            divisors: pod::DivisorPair(DivisorPair {
                first: 1,
                second: 2,
            }),
            curve: [pod::CurveBand(CurveBand {
                coefficient: Fp48::new(FP48_ONE),
                low_edge: -10,
                high_edge: 10,
                mode: 1,
                _pad: [0; 7],
            }); 3],
            oracle: [pod::OracleBand(OracleBand {
                coefficient: Fp48::new(FP48_ONE),
                subtraction: Fp48::ZERO,
                addition: Fp48::ZERO,
                low_bound: 0,
                high_bound: 100,
                mode: 1,
                _pad: [0; 7],
            }); 3],
            ladder: [pod::LadderPair(LadderPair { key: 1, value: 2 }); 10],
            curve_threshold: 0,
        }
    }

    #[test]
    fn create_request_round_trips() {
        let request = sample_request();
        let mut encoded = [0u8; CREATE_REQUEST_LEN];
        encode_create_request(&request, &mut encoded).expect("encode");
        let decoded = decode_create_request(&encoded).expect("decode");
        assert_eq!(decoded, request);
    }

    #[test]
    fn create_request_rejects_short_body() {
        let err = decode_create_request(&[0u8; 8]).unwrap_err();
        assert_eq!(err, crate::error::PropammError::InvalidCreateRequest);
    }
}
