//! Integer square root and the spec §10 square-root adjustment.
//!
//! `isqrt` returns the greatest integer `r` such that `r² ≤ x`. The
//! adjustment shifts that root left 24 bits. A zero root returns 0. Otherwise
//! the original value, shifted left 48, is divided by the shifted root. A zero
//! remainder yields `(quotient + shifted_root) / 2`, truncated toward zero. A
//! nonzero remainder yields the shifted root.

use crate::error::CoreError;
use crate::math::fp48::{trunc_div, FP48_FRAC_BITS};
use crate::math::i256::I256;

/// Bits the integer square root is shifted left by in the adjustment.
pub const SQRT_ROOT_SHIFT: u32 = 24;

/// Exclusive upper bound on the integer square root of a non-negative `i128`.
///
/// `floor(sqrt(i128::MAX))` is strictly below `2^64`.
const ISQRT_HI_EXCLUSIVE: u128 = 1u128 << 64;

/// Integer square root of a non-negative value.
///
/// Returns the greatest integer `r` such that `r² ≤ value`. A negative input
/// returns [`CoreError::NegativeSquareRoot`].
pub fn isqrt(value: i128) -> Result<i128, CoreError> {
    if value < 0 {
        Err(CoreError::NegativeSquareRoot)
    } else {
        let n = value as u128;
        let root = isqrt_u128(n);
        if root > (i128::MAX as u128) {
            Err(CoreError::OutOfRange)
        } else {
            Ok(root as i128)
        }
    }
}

/// Square-root adjustment of an `fp48` quotient.
///
/// Takes [`isqrt`] of `quotient`, shifts that root left 24 bits, and applies
/// the spec remainder rule. Overflow on a shift, add, or divide returns
/// [`CoreError::Overflow`]. A negative quotient returns
/// [`CoreError::NegativeSquareRoot`].
pub fn sqrt_adjust(quotient: i128) -> Result<i128, CoreError> {
    let root = isqrt(quotient)?;
    match root.checked_shl(SQRT_ROOT_SHIFT) {
        Some(shifted_root) => {
            if root == 0 {
                Ok(0)
            } else {
                adjust_nonzero_root(quotient, shifted_root)
            }
        }
        None => Err(CoreError::Overflow),
    }
}

fn isqrt_u128(n: u128) -> u128 {
    let mut lo = 0u128;
    let mut hi = ISQRT_HI_EXCLUSIVE;
    while lo < hi {
        let span = hi - lo;
        let mid = lo + span / 2 + span % 2;
        if mid <= n / mid {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

fn adjust_nonzero_root(quotient: i128, shifted_root: i128) -> Result<i128, CoreError> {
    let dividend = I256::from_i128(quotient).checked_shl(FP48_FRAC_BITS)?;
    let divisor = I256::from_i128(shifted_root);
    let wide_quot = dividend.trunc_div(divisor)?;
    let product = wide_quot.checked_mul(divisor)?;
    let remainder = dividend.checked_sub(product)?;
    if remainder.is_zero() {
        match quotient.checked_add(shifted_root) {
            Some(sum) => trunc_div(sum, 2),
            None => Err(CoreError::Overflow),
        }
    } else {
        Ok(shifted_root)
    }
}

#[cfg(test)]
mod tests {
    use super::{isqrt, sqrt_adjust, SQRT_ROOT_SHIFT};
    use crate::error::CoreError;
    use crate::math::fp48::FP48_ONE;
    use crate::math::i256::I256;

    fn square_wide(value: i128) -> I256 {
        I256::mul_i128(value, value).expect("i128 square fits in I256")
    }

    fn assert_isqrt_bounds(value: i128) {
        let root = isqrt(value).expect("non-negative isqrt");
        let root_sq = square_wide(root).to_i128().expect("root square fits");
        let next = root.checked_add(1).expect("root + 1");
        let next_sq = square_wide(next);
        assert!(root_sq <= value, "r^2 <= x for x={value}, r={root}");
        match next_sq.to_i128() {
            Ok(next_sq_i128) => {
                assert!(
                    value < next_sq_i128,
                    "x < (r+1)^2 for x={value}, r={root}, next_sq={next_sq_i128}"
                );
            }
            Err(CoreError::OutOfRange) => {
                assert!(
                    !next_sq.is_negative(),
                    "(r+1)^2 overflowed I256 for x={value}, r={root}"
                );
            }
            Err(other) => panic!("unexpected conversion error {other:?}"),
        }
    }

    #[test]
    fn isqrt_r_squared_bounds() {
        let values = [
            0i128,
            1,
            2,
            3,
            4,
            8,
            9,
            15,
            16,
            17,
            24,
            25,
            1_000,
            1_000_000,
            1i128 << 48,
            1_000_000 * FP48_ONE,
            908_430 * FP48_ONE,
            i128::MAX,
            i128::MAX - 1,
            (1i128 << 62) - 1,
            1i128 << 62,
        ];
        let mut index = 0usize;
        while index < values.len() {
            assert_isqrt_bounds(values[index]);
            index += 1;
        }

        let mut n = 0i128;
        while n <= 400 {
            assert_isqrt_bounds(n);
            n += 1;
        }

        assert_eq!(isqrt(0), Ok(0));
        assert_eq!(isqrt(1), Ok(1));
        assert_eq!(isqrt(2), Ok(1));
        assert_eq!(isqrt(3), Ok(1));
        assert_eq!(isqrt(4), Ok(2));
        assert_eq!(isqrt(1_000_000 * FP48_ONE), Ok(16_777_216_000));
        assert_eq!(isqrt(908_430 * FP48_ONE), Ok(15_990_632_041));
        assert_eq!(isqrt(-1), Err(CoreError::NegativeSquareRoot));
        assert_eq!(isqrt(i128::MIN), Err(CoreError::NegativeSquareRoot));
    }

    #[test]
    fn sqrt_adjust_zero_root() {
        assert_eq!(isqrt(0), Ok(0));
        assert_eq!(sqrt_adjust(0), Ok(0));
        assert_eq!(sqrt_adjust(-1), Err(CoreError::NegativeSquareRoot));
    }

    #[test]
    fn sqrt_adjust_zero_and_nonzero_remainder() {
        // Perfect square: remainder of `(q << 48) / (isqrt(q) << 24)` is zero,
        // so the result is `(q + shifted_root) / 2` toward zero.
        let perfect = 16i128;
        let perfect_root = isqrt(perfect).expect("isqrt 16");
        let perfect_shifted = perfect_root << SQRT_ROOT_SHIFT;
        assert_eq!(perfect_root, 4);
        assert_eq!((perfect << 48) % perfect_shifted, 0);
        assert_eq!(sqrt_adjust(perfect), Ok((perfect + perfect_shifted) / 2));

        // `isqrt(10) = 3`. `10 << 24` is not divisible by 3, so the remainder
        // is nonzero and the result is the shifted root.
        let nonzero = 10i128;
        let nonzero_root = isqrt(nonzero).expect("isqrt 10");
        let nonzero_shifted = nonzero_root << SQRT_ROOT_SHIFT;
        assert_eq!(nonzero_root, 3);
        assert_ne!((nonzero << 48) % nonzero_shifted, 0);
        assert_eq!(sqrt_adjust(nonzero), Ok(nonzero_shifted));

        // Reverse oracle size from the spec worked example. The remainder is
        // nonzero, so the adjustment keeps the shifted root.
        let reverse = 908_430 * FP48_ONE;
        let reverse_root = isqrt(reverse).expect("isqrt reverse");
        let reverse_shifted = reverse_root << SQRT_ROOT_SHIFT;
        assert_eq!(reverse_shifted, 268_278_287_728_377_856);
        assert_eq!(sqrt_adjust(reverse), Ok(reverse_shifted));

        // `fp48(1_000_000)` is a perfect square, so the remainder is zero and
        // the adjustment averages the quotient with the shifted root.
        let million = 1_000_000 * FP48_ONE;
        let million_root = isqrt(million).expect("isqrt million");
        let million_shifted = million_root << SQRT_ROOT_SHIFT;
        assert_eq!(million_shifted, 281_474_976_710_656_000);
        assert_eq!(sqrt_adjust(million), Ok((million + million_shifted) / 2));

        // A large perfect square has remainder zero, and the average overflows
        // `i128`.
        let large_root = 13_043_817_825_332_782_212i128;
        let large_square = large_root
            .checked_mul(large_root)
            .expect("large perfect square fits");
        assert_eq!(isqrt(large_square), Ok(large_root));
        assert_eq!(sqrt_adjust(large_square), Err(CoreError::Overflow));
    }
}
