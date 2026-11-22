//! `bytemuck` wrappers for the packed instruction bodies.
//!
//! The core field types are the same values the program stores. These wrappers
//! let the client encode a body with one `bytes_of` call.

use bytemuck::{Pod, Zeroable};
use propamm_core::{CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, LADDER_PAIR_COUNT};

#[cfg(target_endian = "big")]
compile_error!("instruction layouts assume a little-endian target");

/// Packed 32-byte address.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireAddress(pub [u8; 32]);

/// Packed `fp48` value.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireFp48(pub Fp48);

/// Packed curve band.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireCurveBand(pub CurveBand);

/// Packed oracle band.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireOracleBand(pub OracleBand);

/// Packed ladder pair.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireLadderPair(pub LadderPair);

/// Packed divisor pair.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct WireDivisorPair(pub DivisorPair);

// SAFETY: each wrapper is `repr(transparent)` over a `repr(C)` value whose
// fields are integers or explicit padding. Every bit pattern is valid, and
// the all-zero pattern is the zero value of that type.
unsafe impl Zeroable for WireAddress {}
unsafe impl Pod for WireAddress {}
unsafe impl Zeroable for WireFp48 {}
unsafe impl Pod for WireFp48 {}
unsafe impl Zeroable for WireCurveBand {}
unsafe impl Pod for WireCurveBand {}
unsafe impl Zeroable for WireOracleBand {}
unsafe impl Pod for WireOracleBand {}
unsafe impl Zeroable for WireLadderPair {}
unsafe impl Pod for WireLadderPair {}
unsafe impl Zeroable for WireDivisorPair {}
unsafe impl Pod for WireDivisorPair {}

const _: () = assert!(core::mem::size_of::<WireAddress>() == 32);
const _: () = assert!(core::mem::align_of::<WireAddress>() == 1);
const _: () = assert!(core::mem::size_of::<WireFp48>() == 16);
const _: () = assert!(core::mem::align_of::<WireFp48>() == 8);
const _: () = assert!(core::mem::size_of::<WireCurveBand>() == 40);
const _: () = assert!(core::mem::size_of::<WireOracleBand>() == 72);
const _: () = assert!(core::mem::size_of::<WireLadderPair>() == 16);
const _: () = assert!(core::mem::size_of::<WireDivisorPair>() == 16);

pub(crate) fn wire_address(address: &crate::address::Address) -> WireAddress {
    WireAddress(*address.as_bytes())
}

pub(crate) fn wire_curve(bands: &[CurveBand; 3]) -> [WireCurveBand; 3] {
    [
        WireCurveBand(bands[0]),
        WireCurveBand(bands[1]),
        WireCurveBand(bands[2]),
    ]
}

pub(crate) fn wire_oracle(bands: &[OracleBand; 3]) -> [WireOracleBand; 3] {
    [
        WireOracleBand(bands[0]),
        WireOracleBand(bands[1]),
        WireOracleBand(bands[2]),
    ]
}

pub(crate) fn wire_ladder(
    pairs: &[LadderPair; LADDER_PAIR_COUNT],
) -> [WireLadderPair; LADDER_PAIR_COUNT] {
    let mut out = [WireLadderPair(pairs[0]); LADDER_PAIR_COUNT];
    let mut index = 0;
    while index < LADDER_PAIR_COUNT {
        out[index] = WireLadderPair(pairs[index]);
        index += 1;
    }
    out
}

pub(crate) fn pod_bytes<T: Pod>(value: &T) -> Vec<u8> {
    bytemuck::bytes_of(value).to_vec()
}
