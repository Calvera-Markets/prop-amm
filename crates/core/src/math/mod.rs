//! Quote math types and checked fp48 / 256-bit operations.

mod curve;
mod fp48;
mod i256;
mod ladder;
mod mode;
mod oracle;
mod sqrt;

pub use curve::curve_band_value;
pub use fp48::{
    ceil_div, ceil_div_wide, fp48, fp48_from_u64, trunc_div, trunc_div_wide, trunc_shr48,
    trunc_shr48_wide, Fp48, FP48_FRAC_BITS, FP48_ONE,
};
pub use i256::I256;
pub use ladder::{ladder_lookup_key, phase_adjust};
pub use mode::{apply_mode, mode_scale, oracle_mode, oracle_mode_with_drop};
pub use oracle::oracle_band_value;
pub use sqrt::{isqrt, sqrt_adjust, SQRT_ROOT_SHIFT};
