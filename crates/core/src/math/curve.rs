//! Curve band value and the inventory-mark threshold chain.
//!
//! The selected curve band prices vault-B movement after the inventory mark
//! is removed. The result is an `fp48` addend in the quote running total: a
//! larger total raises the quote factor and lowers the amount the vault pays.
//!
//! Every raw quotient divides by the band divisor. A positive mark turns the
//! threshold path on when both absolute mark-adjusted balances sit strictly
//! above the mark. The threshold quotient truncates `mark << 96` by that same
//! divisor. A quotient that does not fit, or that is not positive, turns the
//! path off. Each raw quotient is compared with the threshold before mode
//! shaping. A quotient that is strictly above the threshold keeps the shaped
//! value at the threshold and extends it with the mode scale. A quotient
//! equal to the threshold stays on the ordinary mode path.

use crate::error::CoreError;
use crate::math::fp48::{ceil_div_wide, trunc_div_wide, trunc_shr48_wide, Fp48, FP48_FRAC_BITS};
use crate::math::i256::I256;
use crate::math::mode::{apply_mode, mode_scale};
use crate::quote::{CurveBand, DivisorPair};

/// Extra left shift that turns an integer token amount into the dividend of
/// an `fp48` quotient whose divisor is an integer band divisor.
const FP48_PRESHIFT: u32 = FP48_FRAC_BITS * 2;

/// Compute the curve value of one selected band.
///
/// `abs_before` and `abs_after` are the absolute mark-adjusted vault B
/// balances. `trade_step` is the unsigned mint-B trade size. `divisors` is
/// the stored band-divisor pair. `mark` is the inventory mark, which is also
/// the threshold term. `band` is the already selected curve band.
///
/// The divisor `D` is the product of both positive halves. The three raw
/// quotients all divide by `D`:
///
/// - `q_before` truncates `abs_before << 96` by `D`
/// - `q_after` ceils `abs_after << 96` by `D`
/// - `Q` ceils `trade_step << 96` by `D`
///
/// The curve value is the average slope of `apply_mode` from `q_before` to
/// `q_after`, per unit of `Q`, times the band coefficient. A zero
/// before-distance is a normal input: `q_before` is 0 and the slope is the
/// shaped after-quotient divided by `Q`.
///
/// The function fails when the divisor pair is not positive, when `Q` is
/// zero, or when a checked arithmetic step does not fit.
pub fn curve_band_value(
    abs_before: u64,
    abs_after: u64,
    trade_step: u64,
    divisors: DivisorPair,
    mark: u64,
    band: CurveBand,
) -> Result<Fp48, CoreError> {
    let divisor = positive_divisor(divisors)?;
    let q_before = truncating_quotient(abs_before, divisor)?;
    let q_after = ceiling_quotient(abs_after, divisor)?;
    let q_step = ceiling_quotient(trade_step, divisor)?;
    if q_step == 0 {
        return Err(CoreError::ZeroCurveStep);
    }

    let threshold = threshold_quotient(abs_before, abs_after, mark, divisor)?;
    let v_before = shaped_quotient(Fp48::new(q_before), band.mode, threshold)?;
    let v_after = shaped_quotient(Fp48::new(q_after), band.mode, threshold)?;
    let diff = checked_sub_i128(v_after.raw(), v_before.raw())?;
    let shaped = slope_quotient(diff, q_step)?;
    coefficient_product(shaped, band.coefficient)
}

fn positive_divisor(divisors: DivisorPair) -> Result<i128, CoreError> {
    if divisors.first <= 0 || divisors.second <= 0 {
        Err(CoreError::NonPositiveDivisor)
    } else {
        match (divisors.first as i128).checked_mul(divisors.second as i128) {
            Some(product) => Ok(product),
            None => Err(CoreError::Overflow),
        }
    }
}

fn shifted_dividend(amount: u64) -> Result<I256, CoreError> {
    I256::from_u64(amount).checked_shl(FP48_PRESHIFT)
}

fn truncating_quotient(amount: u64, divisor: i128) -> Result<i128, CoreError> {
    let dividend = shifted_dividend(amount)?;
    trunc_div_wide(dividend, I256::from_i128(divisor))?.to_i128()
}

fn ceiling_quotient(amount: u64, divisor: i128) -> Result<i128, CoreError> {
    let dividend = shifted_dividend(amount)?;
    ceil_div_wide(dividend, I256::from_i128(divisor))?.to_i128()
}

fn threshold_quotient(
    abs_before: u64,
    abs_after: u64,
    mark: u64,
    divisor: i128,
) -> Result<Option<Fp48>, CoreError> {
    if mark == 0 || abs_before <= mark || abs_after <= mark {
        Ok(None)
    } else {
        match truncating_quotient(mark, divisor) {
            Ok(raw) if raw > 0 => Ok(Some(Fp48::new(raw))),
            Ok(_) => Ok(None),
            Err(CoreError::OutOfRange) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

fn shaped_quotient(raw: Fp48, mode: u8, threshold: Option<Fp48>) -> Result<Fp48, CoreError> {
    match threshold {
        Some(threshold_q) if raw.raw() > threshold_q.raw() => {
            threshold_chain(raw, threshold_q, mode)
        }
        Some(_) | None => apply_mode(raw, mode),
    }
}

fn threshold_chain(raw: Fp48, threshold: Fp48, mode: u8) -> Result<Fp48, CoreError> {
    let mode_result = apply_mode(threshold, mode)?;
    let scale = mode_scale(threshold, mode)?;
    let delta = checked_sub_i128(raw.raw(), threshold.raw())?;
    let extended = mul_fp48(scale, Fp48::new(delta))?;
    add_fp48(mode_result, extended)
}

fn slope_quotient(diff: i128, q_step: i128) -> Result<Fp48, CoreError> {
    let dividend = I256::from_i128(diff).checked_shl(FP48_FRAC_BITS)?;
    let raw = ceil_div_wide(dividend, I256::from_i128(q_step))?.to_i128()?;
    Ok(Fp48::new(raw))
}

fn coefficient_product(shaped: Fp48, coefficient: Fp48) -> Result<Fp48, CoreError> {
    let product = I256::mul_i128(shaped.raw(), coefficient.raw())?;
    let truncated = trunc_shr48_wide(product)?;
    round_positive_addend(product, truncated)
}

fn round_positive_addend(product: I256, truncated: i128) -> Result<Fp48, CoreError> {
    if truncated > 0 {
        let restored = I256::from_i128(truncated).checked_shl(FP48_FRAC_BITS)?;
        if product != restored {
            match truncated.checked_add(1) {
                Some(rounded) => Ok(Fp48::new(rounded)),
                None => Err(CoreError::Overflow),
            }
        } else {
            Ok(Fp48::new(truncated))
        }
    } else {
        Ok(Fp48::new(truncated))
    }
}

fn mul_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    let product = I256::mul_i128(lhs.raw(), rhs.raw())?;
    let raw = trunc_shr48_wide(product)?;
    Ok(Fp48::new(raw))
}

fn add_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    match lhs.raw().checked_add(rhs.raw()) {
        Some(sum) => Ok(Fp48::new(sum)),
        None => Err(CoreError::Overflow),
    }
}

fn checked_sub_i128(lhs: i128, rhs: i128) -> Result<i128, CoreError> {
    match lhs.checked_sub(rhs) {
        Some(diff) => Ok(diff),
        None => Err(CoreError::Overflow),
    }
}

#[cfg(test)]
mod tests {
    use super::curve_band_value;
    use crate::error::CoreError;
    use crate::math::fp48::{Fp48, FP48_ONE};
    use crate::quote::{CurveBand, DivisorPair};

    /// Section 10 divisor product `2^66`, split into equal `i64` halves.
    fn section10_divisors() -> DivisorPair {
        DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        }
    }

    fn fp(raw: i128) -> Fp48 {
        Fp48::new(raw)
    }

    fn unit_divisors() -> DivisorPair {
        DivisorPair {
            first: 1,
            second: 1,
        }
    }

    fn mode3_unit_band() -> CurveBand {
        CurveBand {
            coefficient: fp(FP48_ONE),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        }
    }

    fn band_with(mode: u8, coefficient: i128) -> CurveBand {
        CurveBand {
            coefficient: fp(coefficient),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode,
            _pad: [0; 7],
        }
    }

    #[test]
    fn curve_value_matches_section10_intermediates() {
        let value = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(value, Ok(fp(2_147_483_648_000_000)));

        let reverse = curve_band_value(
            5_000_000,
            4_000_763,
            999_237,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(reverse, Ok(fp(-2_147_483_648_000_000)));
    }

    #[test]
    fn both_quotients_above_the_mark_take_the_chain() {
        let with_mark = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("threshold path");
        let mark_zero = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            section10_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("mark zero");
        assert_ne!(with_mark, mark_zero);
        assert_eq!(with_mark, fp(2_147_483_648_000_000));
    }

    #[test]
    fn quotient_equal_to_threshold_stays_on_mode() {
        // D = 2^100, so the raw quotient is `amount / 16`.
        // mark 2^34 and abs_before 2^34+15 both truncate to 2^30.
        // abs_after is 2^48 buckets higher, so only that side takes the chain.
        let divisors = DivisorPair {
            first: 1i64 << 50,
            second: 1i64 << 50,
        };
        let mark = 1u64 << 34;
        let value = curve_band_value(
            mark + 15,
            mark + (1u64 << 52),
            16,
            divisors,
            mark,
            mode3_unit_band(),
        );
        assert_eq!(value, Ok(fp(1i128 << 79)));

        let unmarked = curve_band_value(
            mark + 15,
            mark + (1u64 << 52),
            16,
            divisors,
            0,
            mode3_unit_band(),
        )
        .expect("threshold off");
        assert_ne!(value.expect("threshold on"), unmarked);
    }

    #[test]
    fn on_the_mark_is_the_slope_of_the_trade_step() {
        let identity = curve_band_value(
            0,
            1_000,
            1_000,
            section10_divisors(),
            0,
            band_with(1, FP48_ONE),
        );
        assert_eq!(identity, Ok(fp(FP48_ONE)));

        let squared = curve_band_value(
            0,
            1_000_000,
            1_000_000,
            section10_divisors(),
            0,
            mode3_unit_band(),
        );
        assert_eq!(squared, Ok(fp(1_073_741_824_000_000)));
    }

    #[test]
    fn curve_fails_zero_step() {
        let err = curve_band_value(
            4_000_000,
            5_000_000,
            0,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(err, Err(CoreError::ZeroCurveStep));
    }

    #[test]
    fn curve_fails_nonpositive_divisor() {
        assert_eq!(
            curve_band_value(
                4_000_000,
                5_000_000,
                1_000_000,
                DivisorPair {
                    first: 0,
                    second: 1,
                },
                0,
                mode3_unit_band(),
            ),
            Err(CoreError::NonPositiveDivisor)
        );
        assert_eq!(
            curve_band_value(
                4_000_000,
                5_000_000,
                1_000_000,
                DivisorPair {
                    first: 1,
                    second: -1,
                },
                0,
                mode3_unit_band(),
            ),
            Err(CoreError::NonPositiveDivisor)
        );
    }

    #[test]
    fn zero_shaped_difference_is_a_zero_curve() {
        let value = curve_band_value(5, 5, 1, unit_divisors(), 0, band_with(1, FP48_ONE));
        assert_eq!(value, Ok(fp(0)));
    }

    #[test]
    fn mode3_of_a_unit_divisor_does_not_fit() {
        let err = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            0,
            mode3_unit_band(),
        );
        assert_eq!(err, Err(CoreError::OutOfRange));
    }

    #[test]
    fn threshold_requires_both_balances_strictly_above_mark() {
        let both_above = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("both above");
        let before_equal = curve_band_value(
            1_000_000,
            2_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("before equal to mark");
        let before_equal_mark_zero = curve_band_value(
            1_000_000,
            2_000_000,
            1_000_000,
            section10_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("before equal, mark zero");
        assert_eq!(before_equal, before_equal_mark_zero);
        assert_ne!(both_above, before_equal);

        let after_equal = curve_band_value(
            4_000_000,
            1_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("after equal to mark");
        let after_equal_mark_zero = curve_band_value(
            4_000_000,
            1_000_000,
            1_000_000,
            section10_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("after equal, mark zero");
        assert_eq!(after_equal, after_equal_mark_zero);
    }

    #[test]
    fn curve_uses_product_of_both_divisor_halves() {
        let split_even = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            section10_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("equal halves");
        let split_uneven = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            DivisorPair {
                first: 1i64 << 30,
                second: 1i64 << 36,
            },
            1_000_000,
            mode3_unit_band(),
        )
        .expect("uneven halves");
        assert_eq!(split_even, split_uneven);
    }

    #[test]
    fn curve_rounds_positive_addend_up() {
        let divisors = DivisorPair {
            first: 3,
            second: 1,
        };
        let exact = curve_band_value(1, 4, 3, divisors, 0, band_with(1, FP48_ONE))
            .expect("mode 1 unit coefficient");
        let rounded = curve_band_value(1, 4, 3, divisors, 0, band_with(1, FP48_ONE + 1))
            .expect("mode 1 coefficient with remainder");
        assert_eq!(exact, fp(FP48_ONE + 1));
        assert_eq!(rounded, fp(FP48_ONE + 3));
    }

    #[test]
    fn curve_modes_0_through_3_without_threshold() {
        let mut mode = 0u8;
        while mode <= 3 {
            let value = curve_band_value(
                4_000_000,
                5_000_000,
                1_000_000,
                section10_divisors(),
                0,
                band_with(mode, FP48_ONE),
            );
            assert!(value.is_ok(), "mode {mode} failed: {value:?}");
            mode += 1;
        }
        assert_eq!(
            curve_band_value(
                4_000_000,
                5_000_000,
                1_000_000,
                section10_divisors(),
                0,
                band_with(4, FP48_ONE),
            ),
            Err(CoreError::InvalidMode)
        );
    }
}
