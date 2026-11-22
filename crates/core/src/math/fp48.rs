//! Signed fixed-point values with 48 fractional bits (spec §10 `fp48`).
//!
//! `fp48(n)` shifts an integer left 48 bits. `trunc_shr48` drops the low 48
//! bits toward zero. `trunc_div` drops a nonzero remainder toward zero.
//! Signed `ceil_div` rounds a non-negative dividend toward `+∞` and, for a
//! negative dividend, is the negation of `ceil_div` of the absolute value.

use crate::error::CoreError;
use crate::math::i256::I256;

/// Number of fractional bits in the spec `fp48` format.
pub const FP48_FRAC_BITS: u32 = 48;

/// `fp48(1)` stored as a raw `i128`: `1 << 48`.
pub const FP48_ONE: i128 = 1i128 << 48;

/// Signed fixed-point value with 48 fractional bits.
///
/// Stored as two 64-bit limbs so the value is 16 bytes with 8-byte alignment.
/// That matches the pool account, where several `fp48` fields sit on 8-byte
/// boundaries only.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fp48 {
    lo: u64,
    hi: i64,
}

impl Fp48 {
    /// The zero `fp48` value.
    pub const ZERO: Self = Self::new(0);

    /// Build an `fp48` value from its raw integer.
    pub const fn new(raw: i128) -> Self {
        Self {
            lo: raw as u64,
            hi: (raw >> 64) as i64,
        }
    }

    /// Raw integer behind this `fp48` value.
    pub const fn raw(self) -> i128 {
        ((self.hi as i128) << 64) | (self.lo as i128)
    }
}

/// Convert an unsigned integer into a raw `fp48` value.
///
/// Spec §10: `fp48(n)` means the integer `n` shifted left 48 bits, which is
/// the same as multiplying by `2^48`. The result is the raw `i128` encoding.
/// Overflow returns `Err(CoreError::Overflow)`.
pub fn fp48_from_u64(n: u64) -> Result<i128, CoreError> {
    let widened = n as i128;
    match widened.checked_mul(FP48_ONE) {
        Some(shifted) => Ok(shifted),
        None => Err(CoreError::Overflow),
    }
}

/// `fp48(n)`: shift the integer `n` left 48 bits.
///
/// The result must fit in the `fp48` `i128` encoding.
pub fn fp48(n: i128) -> Result<Fp48, CoreError> {
    match n.checked_mul(FP48_ONE) {
        Some(shifted) => Ok(Fp48::new(shifted)),
        None => Err(CoreError::Overflow),
    }
}

/// Drop the low 48 bits of an `i128`, truncating toward zero.
pub fn trunc_shr48(value: i128) -> Result<i128, CoreError> {
    I256::from_i128(value).trunc_shr(FP48_FRAC_BITS).to_i128()
}

/// Drop the low 48 bits of a 256-bit product, truncating toward zero.
///
/// Fails when the shifted result does not fit in `i128`.
pub fn trunc_shr48_wide(value: I256) -> Result<i128, CoreError> {
    value.trunc_shr(FP48_FRAC_BITS).to_i128()
}

/// Divide `i128` values and drop a nonzero remainder toward zero.
pub fn trunc_div(dividend: i128, divisor: i128) -> Result<i128, CoreError> {
    I256::from_i128(dividend)
        .trunc_div(I256::from_i128(divisor))?
        .to_i128()
}

/// Divide 256-bit values and drop a nonzero remainder toward zero.
pub fn trunc_div_wide(dividend: I256, divisor: I256) -> Result<I256, CoreError> {
    dividend.trunc_div(divisor)
}

/// Signed `ceil_div` on `i128` values.
///
/// A negative dividend is the negation of `ceil_div` of its absolute value.
pub fn ceil_div(dividend: i128, divisor: i128) -> Result<i128, CoreError> {
    I256::from_i128(dividend)
        .ceil_div(I256::from_i128(divisor))?
        .to_i128()
}

/// Signed `ceil_div` on 256-bit values.
pub fn ceil_div_wide(dividend: I256, divisor: I256) -> Result<I256, CoreError> {
    dividend.ceil_div(divisor)
}

#[cfg(test)]
mod tests {
    use super::{
        ceil_div, fp48, fp48_from_u64, trunc_div, trunc_shr48, trunc_shr48_wide, Fp48,
        FP48_FRAC_BITS, FP48_ONE,
    };
    use crate::error::CoreError;
    use crate::math::i256::I256;

    #[test]
    fn fp48_from_u64_shifts_left_48() {
        assert_eq!(FP48_FRAC_BITS, 48);
        assert_eq!(FP48_ONE, 1i128 << 48);
        assert_eq!(fp48_from_u64(0), Ok(0));
        assert_eq!(fp48_from_u64(1), Ok(1i128 << 48));
        assert_eq!(fp48_from_u64(1_000), Ok(1_000i128 << 48));
        assert_eq!(fp48_from_u64(u64::MAX), Ok((u64::MAX as i128) << 48));
    }

    #[test]
    fn fp48_sign_and_overflow_edges() {
        assert_eq!(fp48(0), Ok(Fp48::ZERO));
        assert_eq!(fp48(1), Ok(Fp48::new(FP48_ONE)));
        assert_eq!(fp48(-1), Ok(Fp48::new(-FP48_ONE)));
        assert_eq!(fp48(-31_072), Ok(Fp48::new((-31_072i128) * FP48_ONE)));

        let max_fit = i128::MAX / FP48_ONE;
        let min_fit = i128::MIN / FP48_ONE;
        assert_eq!(fp48(max_fit), Ok(Fp48::new(max_fit * FP48_ONE)));
        assert_eq!(fp48(min_fit), Ok(Fp48::new(i128::MIN)));
        assert_eq!(fp48(max_fit + 1), Err(CoreError::Overflow));
        assert_eq!(fp48(min_fit - 1), Err(CoreError::Overflow));
        assert_eq!(fp48(i128::MAX), Err(CoreError::Overflow));
        assert_eq!(fp48(i128::MIN), Err(CoreError::Overflow));

        assert_eq!(trunc_shr48(0), Ok(0));
        assert_eq!(trunc_shr48(FP48_ONE), Ok(1));
        assert_eq!(trunc_shr48(FP48_ONE - 1), Ok(0));
        assert_eq!(trunc_shr48(-FP48_ONE), Ok(-1));
        assert_eq!(trunc_shr48(-(FP48_ONE - 1)), Ok(0));
        assert_eq!(trunc_shr48(-FP48_ONE - 1), Ok(-1));
        assert_eq!(trunc_shr48(i128::MIN), Ok(i128::MIN >> 48));
        assert_eq!(trunc_shr48(i128::MAX), Ok(i128::MAX >> 48));

        let wide = I256::mul_i128(i128::MAX, i128::MAX).expect("i128 product fits in I256");
        assert_eq!(trunc_shr48_wide(wide), Err(CoreError::OutOfRange));
        assert_eq!(trunc_shr48_wide(I256::from_i128(-5)), Ok(0));

        assert_eq!(trunc_div(5, 2), Ok(2));
        assert_eq!(trunc_div(-5, 2), Ok(-2));
        assert_eq!(trunc_div(5, -2), Ok(-2));
        assert_eq!(trunc_div(-5, -2), Ok(2));
        assert_eq!(trunc_div(1, 0), Err(CoreError::DivisionByZero));
        assert_eq!(trunc_div(i128::MIN, -1), Err(CoreError::OutOfRange));

        assert_eq!(ceil_div(5, 2), Ok(3));
        assert_eq!(ceil_div(-5, 2), Ok(-3));
        assert_eq!(ceil_div(0, 7), Ok(0));
        assert_eq!(ceil_div(1, 0), Err(CoreError::DivisionByZero));
        assert_eq!(ceil_div(i128::MIN, 1), Ok(i128::MIN));
    }

    #[test]
    fn ceil_div_negative_is_negation_of_abs() {
        let dividends = [i128::MIN, -10_001, -5, -1, 0, 1, 5, 10_001, i128::MAX];
        let divisors = [-10_000i128, -2, -1, 1, 2, 10_000];
        let mut i = 0usize;
        while i < dividends.len() {
            let mut j = 0usize;
            while j < divisors.len() {
                let dividend = dividends[i];
                let divisor = divisors[j];
                if dividend < 0 {
                    if dividend == i128::MIN {
                        let wide = I256::from_i128(dividend)
                            .ceil_div(I256::from_i128(divisor))
                            .expect("wide ceil_div of i128::MIN");
                        let abs = I256::from_i128(dividend)
                            .checked_neg()
                            .expect("i128::MIN magnitude fits in I256");
                        let abs_ceil = abs
                            .ceil_div(I256::from_i128(divisor))
                            .expect("ceil_div of i128::MIN magnitude");
                        let negated = abs_ceil.checked_neg().expect("negated result fits");
                        assert_eq!(wide, negated);
                    } else {
                        let got = ceil_div(dividend, divisor).expect("ceil_div");
                        let abs = ceil_div(-dividend, divisor).expect("ceil_div abs");
                        assert_eq!(got, -abs);
                    }
                }
                j += 1;
            }
            i += 1;
        }

        assert_eq!(ceil_div(-5, 2), Ok(-ceil_div(5, 2).expect("positive")));
        assert_eq!(ceil_div(-6, 2), Ok(-ceil_div(6, 2).expect("positive")));
        assert_eq!(
            ceil_div(-10_001, 10_000),
            Ok(-ceil_div(10_001, 10_000).expect("positive"))
        );
    }
}
