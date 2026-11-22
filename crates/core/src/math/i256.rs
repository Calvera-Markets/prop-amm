//! Signed 256-bit integer stored as four little-endian `u64` limbs.
//!
//! Quote products and quotients use this type as the intermediate named by
//! spec §10. Every arithmetic step is checked and returns [`CoreError`] on
//! overflow, division by zero, or a conversion that does not fit.

use crate::error::CoreError;

/// Number of 64-bit limbs in the signed 256-bit integer type.
const I256_LIMBS: usize = 4;

/// Bit width of one limb.
const LIMB_BITS: u32 = 64;

/// Bit width of the signed 256-bit integer type.
const I256_BITS: u32 = 256;

/// Signed 256-bit two's-complement integer.
///
/// Limbs are little-endian: `limbs[0]` holds bits 0..63.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct I256 {
    limbs: [u64; I256_LIMBS],
}

impl I256 {
    /// Zero.
    pub const ZERO: Self = Self {
        limbs: [0, 0, 0, 0],
    };

    /// One.
    pub const ONE: Self = Self {
        limbs: [1, 0, 0, 0],
    };

    /// `-1`.
    pub const NEG_ONE: Self = Self {
        limbs: [u64::MAX, u64::MAX, u64::MAX, u64::MAX],
    };

    /// Most negative value, `-2^255`.
    pub const MIN: Self = Self {
        limbs: [0, 0, 0, 1u64 << 63],
    };

    /// Most positive value, `2^255 - 1`.
    pub const MAX: Self = Self {
        limbs: [u64::MAX, u64::MAX, u64::MAX, u64::MAX >> 1],
    };

    /// Build a value from little-endian limbs.
    pub const fn from_limbs(limbs: [u64; I256_LIMBS]) -> Self {
        Self { limbs }
    }

    /// Little-endian limbs of this value.
    pub const fn to_limbs(self) -> [u64; I256_LIMBS] {
        self.limbs
    }

    /// Widen a signed 128-bit integer. Always succeeds.
    pub fn from_i128(value: i128) -> Self {
        let bits = value as u128;
        let low = bits as u64;
        let high = (bits >> LIMB_BITS) as u64;
        let fill = if value < 0 { u64::MAX } else { 0 };
        Self {
            limbs: [low, high, fill, fill],
        }
    }

    /// Widen an unsigned 64-bit integer. Always succeeds.
    pub fn from_u64(value: u64) -> Self {
        Self {
            limbs: [value, 0, 0, 0],
        }
    }

    /// Convert to `i128` when the value fits.
    pub fn to_i128(self) -> Result<i128, CoreError> {
        let low = self.limbs[0] as u128;
        let high = (self.limbs[1] as u128) << LIMB_BITS;
        let bits = low | high;
        let sign_fill = if (self.limbs[1] >> 63) != 0 {
            u64::MAX
        } else {
            0
        };
        if self.limbs[2] == sign_fill && self.limbs[3] == sign_fill {
            Ok(bits as i128)
        } else {
            Err(CoreError::OutOfRange)
        }
    }

    /// True when the value is zero.
    pub fn is_zero(self) -> bool {
        limbs_are_zero(&self.limbs)
    }

    /// True when the value is negative.
    pub fn is_negative(self) -> bool {
        (self.limbs[I256_LIMBS - 1] >> 63) != 0
    }

    /// Negate, failing on [`Self::MIN`].
    pub fn checked_neg(self) -> Result<Self, CoreError> {
        if self == Self::MIN {
            Err(CoreError::Overflow)
        } else {
            Ok(Self {
                limbs: limbs_negate(&self.limbs),
            })
        }
    }

    /// Absolute value, failing on [`Self::MIN`].
    pub fn checked_abs(self) -> Result<Self, CoreError> {
        if self.is_negative() {
            self.checked_neg()
        } else {
            Ok(self)
        }
    }

    /// Checked addition.
    pub fn checked_add(self, rhs: Self) -> Result<Self, CoreError> {
        let (sum, _carry) = limbs_add(&self.limbs, &rhs.limbs);
        let result = Self { limbs: sum };
        let self_neg = self.is_negative();
        let rhs_neg = rhs.is_negative();
        if self_neg == rhs_neg && result.is_negative() != self_neg {
            Err(CoreError::Overflow)
        } else {
            Ok(result)
        }
    }

    /// Checked subtraction.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, CoreError> {
        let (diff, _borrow) = limbs_sub(&self.limbs, &rhs.limbs);
        let result = Self { limbs: diff };
        let self_neg = self.is_negative();
        let rhs_neg = rhs.is_negative();
        if self_neg != rhs_neg && result.is_negative() != self_neg {
            Err(CoreError::Overflow)
        } else {
            Ok(result)
        }
    }

    /// Checked multiplication.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, CoreError> {
        let negative = self.is_negative() != rhs.is_negative();
        let product = limbs_mul(&unsigned_abs_limbs(self), &unsigned_abs_limbs(rhs));
        signed_from_magnitude(
            &product_low256(&product),
            product_high_nonzero(&product),
            negative,
        )
    }

    /// Product of two `i128` values. The mathematical result always fits.
    pub fn mul_i128(lhs: i128, rhs: i128) -> Result<Self, CoreError> {
        Self::from_i128(lhs).checked_mul(Self::from_i128(rhs))
    }

    /// Checked left shift. Fails if the mathematical result does not fit.
    pub fn checked_shl(self, shift: u32) -> Result<Self, CoreError> {
        if shift >= I256_BITS {
            if self.is_zero() {
                Ok(Self::ZERO)
            } else {
                Err(CoreError::Overflow)
            }
        } else if shift == 0 {
            Ok(self)
        } else {
            let magnitude = unsigned_abs_limbs(self);
            let (shifted, overflow) = limbs_shl(&magnitude, shift);
            signed_from_magnitude(&shifted, overflow, self.is_negative())
        }
    }

    /// Right shift that drops low bits toward zero.
    pub fn trunc_shr(self, shift: u32) -> Self {
        if shift == 0 {
            self
        } else if shift >= I256_BITS {
            Self::ZERO
        } else {
            let shifted = limbs_shr(&unsigned_abs_limbs(self), shift);
            apply_sign(shifted, self.is_negative())
        }
    }

    /// Divide and drop a nonzero remainder toward zero.
    pub fn trunc_div(self, divisor: Self) -> Result<Self, CoreError> {
        if divisor.is_zero() {
            Err(CoreError::DivisionByZero)
        } else if self == Self::MIN && divisor == Self::NEG_ONE {
            Err(CoreError::Overflow)
        } else {
            let (quot_mag, _rem) =
                limbs_udiv(&unsigned_abs_limbs(self), &unsigned_abs_limbs(divisor))?;
            let negative =
                self.is_negative() != divisor.is_negative() && !limbs_are_zero(&quot_mag);
            signed_from_magnitude(&quot_mag, false, negative)
        }
    }

    /// Signed `ceil_div` from spec §10.
    ///
    /// A non-negative dividend rounds the exact quotient toward `+∞` when the
    /// remainder is nonzero. A negative dividend is the negation of `ceil_div`
    /// of its absolute value.
    pub fn ceil_div(self, divisor: Self) -> Result<Self, CoreError> {
        if divisor.is_zero() {
            Err(CoreError::DivisionByZero)
        } else {
            let (quot_mag, quot_neg) =
                ceil_div_nonnegative_magnitude(&unsigned_abs_limbs(self), divisor)?;
            if self.is_negative() {
                if limbs_are_zero(&quot_mag) {
                    Ok(Self::ZERO)
                } else {
                    signed_from_magnitude(&quot_mag, false, !quot_neg)
                }
            } else {
                signed_from_magnitude(&quot_mag, false, quot_neg)
            }
        }
    }
}

fn ceil_div_nonnegative_magnitude(
    dividend_mag: &[u64; I256_LIMBS],
    divisor: I256,
) -> Result<([u64; I256_LIMBS], bool), CoreError> {
    let (quot_mag, rem) = limbs_udiv(dividend_mag, &unsigned_abs_limbs(divisor))?;
    if limbs_are_zero(&rem) {
        Ok((
            quot_mag,
            divisor.is_negative() && !limbs_are_zero(&quot_mag),
        ))
    } else if divisor.is_negative() {
        // Exact quotient is negative, so truncation toward zero already
        // rounds toward +∞.
        Ok((quot_mag, !limbs_are_zero(&quot_mag)))
    } else {
        let (bumped, carry) = limbs_add_one(&quot_mag);
        if carry {
            Err(CoreError::Overflow)
        } else {
            Ok((bumped, false))
        }
    }
}

fn signed_from_magnitude(
    magnitude: &[u64; I256_LIMBS],
    high_overflow: bool,
    negative: bool,
) -> Result<I256, CoreError> {
    if high_overflow {
        Err(CoreError::Overflow)
    } else if negative {
        let cmp = limbs_cmp(magnitude, &unsigned_abs_limbs(I256::MIN));
        if cmp > 0 {
            Err(CoreError::Overflow)
        } else if cmp == 0 {
            Ok(I256::MIN)
        } else {
            Ok(apply_sign(*magnitude, true))
        }
    } else if (magnitude[I256_LIMBS - 1] >> 63) != 0 {
        Err(CoreError::Overflow)
    } else {
        Ok(I256 { limbs: *magnitude })
    }
}

fn apply_sign(magnitude: [u64; I256_LIMBS], negative: bool) -> I256 {
    if negative && !limbs_are_zero(&magnitude) {
        I256 {
            limbs: limbs_negate(&magnitude),
        }
    } else {
        I256 { limbs: magnitude }
    }
}

fn unsigned_abs_limbs(value: I256) -> [u64; I256_LIMBS] {
    if value.is_negative() {
        limbs_negate(&value.limbs)
    } else {
        value.limbs
    }
}

fn product_low256(product: &[u64; I256_LIMBS * 2]) -> [u64; I256_LIMBS] {
    [product[0], product[1], product[2], product[3]]
}

fn product_high_nonzero(product: &[u64; I256_LIMBS * 2]) -> bool {
    product[4] != 0 || product[5] != 0 || product[6] != 0 || product[7] != 0
}

fn limbs_are_zero(limbs: &[u64; I256_LIMBS]) -> bool {
    limbs[0] == 0 && limbs[1] == 0 && limbs[2] == 0 && limbs[3] == 0
}

fn limbs_cmp(lhs: &[u64; I256_LIMBS], rhs: &[u64; I256_LIMBS]) -> i8 {
    let mut index = I256_LIMBS;
    let mut order = 0i8;
    while index > 0 {
        index -= 1;
        if order == 0 {
            if lhs[index] > rhs[index] {
                order = 1;
            } else if lhs[index] < rhs[index] {
                order = -1;
            }
        }
    }
    order
}

fn limbs_add(lhs: &[u64; I256_LIMBS], rhs: &[u64; I256_LIMBS]) -> ([u64; I256_LIMBS], bool) {
    let mut out = [0u64; I256_LIMBS];
    let mut carry = 0u128;
    let mut index = 0usize;
    while index < I256_LIMBS {
        let sum = (lhs[index] as u128) + (rhs[index] as u128) + carry;
        out[index] = sum as u64;
        carry = sum >> LIMB_BITS;
        index += 1;
    }
    (out, carry != 0)
}

fn limbs_sub(lhs: &[u64; I256_LIMBS], rhs: &[u64; I256_LIMBS]) -> ([u64; I256_LIMBS], bool) {
    let mut out = [0u64; I256_LIMBS];
    let mut borrow = 0u128;
    let mut index = 0usize;
    while index < I256_LIMBS {
        let left = lhs[index] as u128;
        let right = (rhs[index] as u128) + borrow;
        if left >= right {
            out[index] = (left - right) as u64;
            borrow = 0;
        } else {
            out[index] = ((left + (1u128 << LIMB_BITS)) - right) as u64;
            borrow = 1;
        }
        index += 1;
    }
    (out, borrow != 0)
}

fn limbs_negate(limbs: &[u64; I256_LIMBS]) -> [u64; I256_LIMBS] {
    let mut inverted = [0u64; I256_LIMBS];
    let mut index = 0usize;
    while index < I256_LIMBS {
        inverted[index] = !limbs[index];
        index += 1;
    }
    let (negated, _carry) = limbs_add(&inverted, &I256::ONE.limbs);
    negated
}

fn limbs_add_one(limbs: &[u64; I256_LIMBS]) -> ([u64; I256_LIMBS], bool) {
    limbs_add(limbs, &I256::ONE.limbs)
}

fn limbs_shl(limbs: &[u64; I256_LIMBS], shift: u32) -> ([u64; I256_LIMBS], bool) {
    let limb_shift = (shift / LIMB_BITS) as usize;
    let bit_shift = shift % LIMB_BITS;
    let mut out = [0u64; I256_LIMBS];
    let mut overflow = false;
    let mut index = 0usize;
    while index < I256_LIMBS {
        let source = if index >= limb_shift {
            limbs[index - limb_shift]
        } else {
            0
        };
        let mut value = if bit_shift == 0 {
            source
        } else {
            source << bit_shift
        };
        if bit_shift != 0 && index > limb_shift {
            value |= limbs[index - limb_shift - 1] >> (LIMB_BITS - bit_shift);
        }
        out[index] = value;
        index += 1;
    }

    let mut check = 0usize;
    while check < I256_LIMBS {
        if check + limb_shift >= I256_LIMBS {
            if limbs[check] != 0 {
                overflow = true;
            }
        } else if bit_shift != 0 && check + limb_shift == I256_LIMBS - 1 {
            let lost = limbs[check] >> (LIMB_BITS - bit_shift);
            if lost != 0 {
                overflow = true;
            }
        }
        check += 1;
    }
    (out, overflow)
}

fn limbs_shl1(limbs: &[u64; I256_LIMBS]) -> ([u64; I256_LIMBS], bool) {
    let high = (limbs[I256_LIMBS - 1] >> 63) != 0;
    let (shifted, _overflow) = limbs_shl(limbs, 1);
    (shifted, high)
}

fn limbs_shr(limbs: &[u64; I256_LIMBS], shift: u32) -> [u64; I256_LIMBS] {
    let limb_shift = (shift / LIMB_BITS) as usize;
    let bit_shift = shift % LIMB_BITS;
    let mut out = [0u64; I256_LIMBS];
    let mut index = 0usize;
    while index < I256_LIMBS {
        let source_index = index + limb_shift;
        if bit_shift == 0 {
            out[index] = if source_index < I256_LIMBS {
                limbs[source_index]
            } else {
                0
            };
        } else {
            let mut value = if source_index < I256_LIMBS {
                limbs[source_index] >> bit_shift
            } else {
                0
            };
            if source_index + 1 < I256_LIMBS {
                value |= limbs[source_index + 1] << (LIMB_BITS - bit_shift);
            }
            out[index] = value;
        }
        index += 1;
    }
    out
}

fn limbs_mul(lhs: &[u64; I256_LIMBS], rhs: &[u64; I256_LIMBS]) -> [u64; I256_LIMBS * 2] {
    let mut columns = [0u128; I256_LIMBS * 2];
    let mut pair = 0usize;
    while pair < I256_LIMBS * I256_LIMBS {
        let i = pair / I256_LIMBS;
        let j = pair % I256_LIMBS;
        let product = (lhs[i] as u128) * (rhs[j] as u128);
        let col = i + j;
        columns[col] += product & ((1u128 << LIMB_BITS) - 1);
        columns[col + 1] += product >> LIMB_BITS;
        pair += 1;
    }

    let mut out = [0u64; I256_LIMBS * 2];
    let mut carry = 0u128;
    let mut index = 0usize;
    while index < I256_LIMBS * 2 {
        let total = columns[index] + carry;
        out[index] = total as u64;
        carry = total >> LIMB_BITS;
        index += 1;
    }
    out
}

fn limbs_udiv(
    dividend: &[u64; I256_LIMBS],
    divisor: &[u64; I256_LIMBS],
) -> Result<([u64; I256_LIMBS], [u64; I256_LIMBS]), CoreError> {
    if limbs_are_zero(divisor) {
        Err(CoreError::DivisionByZero)
    } else {
        let mut quotient = [0u64; I256_LIMBS];
        let mut remainder = [0u64; I256_LIMBS];
        let mut bit = I256_BITS;
        while bit > 0 {
            bit -= 1;
            let (shifted, high) = limbs_shl1(&remainder);
            remainder = shifted;
            if limb_bit(dividend, bit) {
                remainder[0] |= 1;
            }
            if high || limbs_cmp(&remainder, divisor) >= 0 {
                // When `high` is set the true remainder is `2^256 + remainder`.
                // Wrapping subtraction still yields `(2^256 + remainder) - divisor`
                // because the pre-shift remainder was strictly below `divisor`.
                remainder = limbs_sub(&remainder, divisor).0;
                set_limb_bit(&mut quotient, bit);
            }
        }
        Ok((quotient, remainder))
    }
}

fn limb_bit(limbs: &[u64; I256_LIMBS], bit: u32) -> bool {
    let limb = (bit / LIMB_BITS) as usize;
    let offset = bit % LIMB_BITS;
    ((limbs[limb] >> offset) & 1) != 0
}

fn set_limb_bit(limbs: &mut [u64; I256_LIMBS], bit: u32) {
    let limb = (bit / LIMB_BITS) as usize;
    let offset = bit % LIMB_BITS;
    limbs[limb] |= 1u64 << offset;
}

#[cfg(test)]
mod tests {
    use super::I256;
    use crate::error::CoreError;

    #[test]
    fn i256_from_i128_round_trip() {
        let values = [
            0i128,
            1,
            -1,
            i128::MAX,
            i128::MIN,
            1i128 << 48,
            -(1i128 << 48),
        ];
        let mut index = 0usize;
        while index < values.len() {
            let value = values[index];
            assert_eq!(I256::from_i128(value).to_i128(), Ok(value));
            index += 1;
        }
    }

    #[test]
    fn i256_add_sub_mul_edges() {
        assert_eq!(I256::MAX.checked_add(I256::ONE), Err(CoreError::Overflow));
        assert_eq!(I256::MIN.checked_sub(I256::ONE), Err(CoreError::Overflow));
        assert_eq!(I256::MIN.checked_neg(), Err(CoreError::Overflow));
        assert_eq!(
            I256::from_i128(7).checked_mul(I256::from_i128(-6)),
            Ok(I256::from_i128(-42))
        );
        assert_eq!(
            I256::MAX.checked_mul(I256::from_i128(2)),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            I256::mul_i128(i128::MIN, i128::MIN).map(I256::is_negative),
            Ok(false)
        );
    }

    #[test]
    fn i256_trunc_div_toward_zero() {
        assert_eq!(
            I256::from_i128(-5).trunc_div(I256::from_i128(2)),
            Ok(I256::from_i128(-2))
        );
        assert_eq!(
            I256::from_i128(5).trunc_div(I256::from_i128(-2)),
            Ok(I256::from_i128(-2))
        );
        assert_eq!(
            I256::from_i128(1).trunc_div(I256::ZERO),
            Err(CoreError::DivisionByZero)
        );
        assert_eq!(I256::MIN.trunc_div(I256::NEG_ONE), Err(CoreError::Overflow));
        assert_eq!(I256::MAX.trunc_div(I256::from_i128(1)), Ok(I256::MAX));
    }

    #[test]
    fn i256_shift_and_ceil_div_min() {
        assert_eq!(
            I256::from_i128(1).checked_shl(254),
            Ok(I256::from_limbs([0, 0, 0, 1u64 << 62]))
        );
        assert_eq!(
            I256::from_i128(1).checked_shl(255),
            Err(CoreError::Overflow)
        );
        assert_eq!(
            I256::from_i128(1).checked_shl(256),
            Err(CoreError::Overflow)
        );
        assert_eq!(I256::MIN.ceil_div(I256::ONE), Ok(I256::MIN));
        assert_eq!(
            I256::from_i128(-5).ceil_div(I256::from_i128(2)),
            Ok(I256::from_i128(-3))
        );
    }
}
