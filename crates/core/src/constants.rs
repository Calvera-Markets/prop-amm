//! Pool account size, PDA seed prefix, and packed field widths.
//!
//! The pool account is exactly [`POOL_ACCOUNT_LEN`] bytes. Byte 0 is the pool
//! discriminator. The phase occupies the last eight bytes.

/// Pool account size in bytes.
pub const POOL_ACCOUNT_LEN: usize = 880;

/// First byte of a program-owned account. The pool stores its discriminator here.
pub const ACCOUNT_DISCRIMINATOR_OFFSET: usize = 0;

/// First seed of the pool PDA.
pub const POOL_SEED: &[u8] = b"pool";

/// Width of a stored address.
pub const ADDRESS_LEN: usize = 32;

/// Byte width of a stored `u64`.
pub const U64_LEN: usize = 8;

/// Number of curve bands stored on the pool.
pub const CURVE_BAND_COUNT: usize = 3;

/// Number of oracle bands stored on the pool.
pub const ORACLE_BAND_COUNT: usize = 3;

/// Number of ladder key/value pairs stored on the pool.
pub const LADDER_PAIR_COUNT: usize = 10;

/// Packed size of one curve band, including mode padding.
pub const CURVE_BAND_LEN: usize = 40;

/// Packed size of one oracle band, including mode padding.
pub const ORACLE_BAND_LEN: usize = 72;

/// Packed size of one ladder pair.
pub const LADDER_PAIR_LEN: usize = 16;

/// Ladder lookup fails at this key and above.
pub const LADDER_KEY_LIMIT: i64 = 50_001;

/// Scale applied to the signed inventory quotient when forming a ladder key.
///
/// Spec §6 stores this as `fp48(-31_072)`.
pub const LADDER_KEY_SCALE: i64 = -31_072;

/// Divisor that converts an interpolated ladder value into `fp48`.
pub const LADDER_VALUE_DIVISOR: i64 = 10;

/// `fp48(0.001)`: `2^48 / 1000` rounded to nearest.
///
/// Spec §10 stores this as `281_474_976_711`. Late scale, direction scale,
/// and liquidity scale divide by `1_000` through this constant.
pub const SCALE: i128 = 281_474_976_711;

/// Phase. Last eight bytes of the account.
pub const PHASE_OFFSET: usize = POOL_ACCOUNT_LEN - U64_LEN;

const _: () = assert!(PHASE_OFFSET + U64_LEN == POOL_ACCOUNT_LEN);
