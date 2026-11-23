//! Oracle band value evaluation.
//!
//! The selected oracle band prices trade size. The quote divides the trade
//! step by the band divisor, subtracts the band subtraction, shapes the
//! remainder with the band mode, and rounds a positive addend up when the
//! last mode multiply dropped a remainder. Band selection is a later quote
//! step; this function takes the already selected band.

use crate::error::CoreError;
use crate::math::fp48::{trunc_div, Fp48, FP48_FRAC_BITS};
use crate::math::mode::oracle_mode_with_drop;
use crate::quote::{DivisorPair, OracleBand};

/// Evaluate the oracle value of one selected band.
///
/// `trade_step` is in mint B units. The divisor is the product of both
/// positive halves. The result is `fp48`. A non-positive divisor half, a
/// negative remainder, a subtraction overflow, or a mode failure returns an
/// error.
pub fn oracle_band_value(
    trade_step: i64,
    divisors: &DivisorPair,
    band: &OracleBand,
) -> Result<Fp48, CoreError> {
    let divisor = combined_divisor(divisors)?;
    let quotient = oracle_quotient(trade_step, divisor)?;
    let remainder = oracle_remainder(quotient, band.subtraction)?;
    let (shaped, dropped) =
        oracle_mode_with_drop(remainder, band.mode, band.coefficient, band.addition)?;
    round_positive_addend(shaped, dropped)
}

fn combined_divisor(divisors: &DivisorPair) -> Result<i128, CoreError> {
    if divisors.first <= 0 || divisors.second <= 0 {
        Err(CoreError::NonPositiveDivisor)
    } else {
        Ok((divisors.first as i128) * (divisors.second as i128))
    }
}

fn oracle_quotient(trade_step: i64, divisor: i128) -> Result<Fp48, CoreError> {
    let shifted = match (trade_step as i128).checked_shl(FP48_FRAC_BITS) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let raw = trunc_div(shifted, divisor)?;
    Ok(Fp48::new(raw))
}

fn oracle_remainder(quotient: Fp48, subtraction: Fp48) -> Result<Fp48, CoreError> {
    match quotient.raw().checked_sub(subtraction.raw()) {
        Some(raw) => {
            if raw < 0 {
                Err(CoreError::NegativeRemainder)
            } else {
                Ok(Fp48::new(raw))
            }
        }
        None => Err(CoreError::Overflow),
    }
}

fn round_positive_addend(value: Fp48, dropped: bool) -> Result<Fp48, CoreError> {
    if value.raw() > 0 && dropped {
        match value.raw().checked_add(1) {
            Some(rounded) => Ok(Fp48::new(rounded)),
            None => Err(CoreError::Overflow),
        }
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::oracle_band_value;
    use crate::error::CoreError;
    use crate::math::fp48::{Fp48, FP48_ONE};
    use crate::math::sqrt::{isqrt, SQRT_ROOT_SHIFT};
    use crate::quote::{DivisorPair, OracleBand};

    fn unit_divisors() -> DivisorPair {
        DivisorPair {
            first: 1,
            second: 1,
        }
    }

    fn oracle_band(mode: u8, coefficient: i128, subtraction: i128, addition: i128) -> OracleBand {
        OracleBand {
            coefficient: Fp48::new(coefficient),
            subtraction: Fp48::new(subtraction),
            addition: Fp48::new(addition),
            low_bound: 0,
            high_bound: 3_000_000,
            mode,
            _pad: [0; 7],
        }
    }

    fn spec_mode0_band() -> OracleBand {
        oracle_band(0, FP48_ONE, 0, 0)
    }

    #[test]
    fn oracle_value_mode0_matches_section10_vector() {
        let band = spec_mode0_band();
        let divisors = DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        };
        let value = oracle_band_value(1_000_000, &divisors, &band);
        assert_eq!(value, Ok(Fp48::new(16_777_216)));

        let reverse = oracle_band_value(999_237, &divisors, &band);
        assert_eq!(reverse, Ok(Fp48::new(16_777_216)));

        let unit = oracle_band_value(1_000_000, &unit_divisors(), &band);
        assert_eq!(unit, Ok(Fp48::new(281_474_976_710_656_000)));
        let remainder = 1_000_000 * FP48_ONE;
        let shifted = isqrt(remainder).expect("isqrt million") << SQRT_ROOT_SHIFT;
        assert_eq!(shifted, 281_474_976_710_656_000);
    }

    #[test]
    fn oracle_fails_negative_remainder() {
        let band = oracle_band(0, FP48_ONE, 1_000_000 * FP48_ONE + 1, 0);
        assert_eq!(
            oracle_band_value(1_000_000, &unit_divisors(), &band),
            Err(CoreError::NegativeRemainder)
        );

        let equal = oracle_band(1, FP48_ONE, 1_000_000 * FP48_ONE, 0);
        assert_eq!(
            oracle_band_value(1_000_000, &unit_divisors(), &equal),
            Ok(Fp48::ZERO)
        );
    }

    #[test]
    fn oracle_fails_nonpositive_divisor() {
        let band = spec_mode0_band();
        let pairs = [
            DivisorPair {
                first: 0,
                second: 1,
            },
            DivisorPair {
                first: 1,
                second: 0,
            },
            DivisorPair {
                first: -1,
                second: 1,
            },
            DivisorPair {
                first: 1,
                second: -1,
            },
            DivisorPair {
                first: 0,
                second: 0,
            },
            DivisorPair {
                first: -2,
                second: -3,
            },
        ];
        let mut index = 0usize;
        while index < pairs.len() {
            assert_eq!(
                oracle_band_value(1_000_000, &pairs[index], &band),
                Err(CoreError::NonPositiveDivisor)
            );
            index += 1;
        }
    }

    #[test]
    fn oracle_rounds_positive_addend_up() {
        // Mode 1: remainder raw = 2^48 + 1, coefficient raw = 3.
        // Product = 3 * 2^48 + 3, so trunc_shr48 is 3 and the last multiply
        // dropped a remainder. The positive addend rounds up to 4.
        let band = oracle_band(1, 3, 0, 0);
        let trade_step = 1;
        let divisors = unit_divisors();
        let value = oracle_band_value(trade_step, &divisors, &band);
        // q = trunc_div(1 << 48, 1) = 2^48. That product with coefficient 3
        // has a zero remainder, so this first case does not round.
        assert_eq!(value, Ok(Fp48::new(3)));

        let remainder_raw = FP48_ONE + 1;
        let coefficient = 3i128;
        let product = remainder_raw * coefficient;
        assert_eq!(product >> 48, 3);
        assert_ne!(product & ((1i128 << 48) - 1), 0);

        let dropping = OracleBand {
            coefficient: Fp48::new(coefficient),
            subtraction: Fp48::new(-1),
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 1,
            _pad: [0; 7],
        };
        // q = 2^48, remainder = 2^48 - (-1) = 2^48 + 1.
        assert_eq!(
            oracle_band_value(1, &unit_divisors(), &dropping),
            Ok(Fp48::new(4))
        );

        // A dropped remainder does not round a non-positive addend up.
        let non_positive = OracleBand {
            coefficient: Fp48::new(coefficient),
            subtraction: Fp48::new(-1),
            addition: Fp48::new(-3),
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 1,
            _pad: [0; 7],
        };
        assert_eq!(
            oracle_band_value(1, &unit_divisors(), &non_positive),
            Ok(Fp48::ZERO)
        );

        // Both divisor halves participate: 2 * 3 = 6.
        // q = trunc_div(12 << 48, 6) = 2 << 48. Mode 1 with coefficient
        // fp48(1) returns that quotient.
        let halves = DivisorPair {
            first: 2,
            second: 3,
        };
        let linear = oracle_band(1, FP48_ONE, 0, 0);
        assert_eq!(
            oracle_band_value(12, &halves, &linear),
            Ok(Fp48::new(2 * FP48_ONE))
        );
    }

    #[test]
    fn oracle_fails_subtraction_overflow_and_invalid_mode() {
        let overflow = oracle_band(1, FP48_ONE, i128::MIN, 0);
        assert_eq!(
            oracle_band_value(0, &unit_divisors(), &overflow),
            Err(CoreError::Overflow)
        );

        let invalid = oracle_band(4, FP48_ONE, 0, 0);
        assert_eq!(
            oracle_band_value(1_000_000, &unit_divisors(), &invalid),
            Err(CoreError::InvalidMode)
        );
    }

    #[test]
    fn oracle_modes_1_through_3_and_addition() {
        let linear = oracle_band(1, FP48_ONE, 0, 7);
        assert_eq!(
            oracle_band_value(1_000_000, &unit_divisors(), &linear),
            Ok(Fp48::new(1_000_000 * FP48_ONE + 7))
        );

        let square = oracle_band(3, FP48_ONE, 0, 0);
        // remainder = fp48(2) = 2 << 48. Square drops 48 bits to 4 << 48.
        // Coefficient fp48(1) leaves 4 << 48. The last multiply remainder is 0.
        assert_eq!(
            oracle_band_value(2, &unit_divisors(), &square),
            Ok(Fp48::new(4 * FP48_ONE))
        );
    }
}
