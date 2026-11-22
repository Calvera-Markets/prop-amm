//! Curve band value and the inventory-mark threshold chain.
//!
//! The selected curve band prices vault-B movement after the inventory mark
//! is removed. The result is an `fp48` addend in the quote running total: a
//! larger total raises the quote factor and lowers the amount the vault pays.
//!
//! A positive mark turns the threshold path on when both absolute
//! mark-adjusted balances sit strictly above the mark. Each raw quotient is
//! compared with the threshold quotient before mode shaping. A quotient that
//! is strictly above the threshold keeps the shaped value at the threshold
//! and extends it with the mode scale. A quotient equal to the threshold
//! stays on the ordinary mode path.

use crate::error::CoreError;
use crate::math::fp48::{trunc_div_wide, trunc_shr48_wide, Fp48, FP48_FRAC_BITS};
use crate::math::i256::I256;
use crate::math::mode::{apply_mode, mode_scale};
use crate::quote::{CurveBand, DivisorPair};

/// Extra left shift that turns an integer token amount into the dividend of
/// an `fp48` quotient whose divisor is itself `fp48`.
const FP48_PRESHIFT: u32 = FP48_FRAC_BITS * 2;

/// Compute the curve value of one selected band.
///
/// `abs_before` and `abs_after` are the absolute mark-adjusted vault B
/// balances. `trade_step` is the unsigned mint-B trade size. `divisors` is
/// the stored band-divisor pair. `mark` is the inventory mark, which is also
/// the threshold term. `band` is the already selected curve band.
///
/// The divisor is the product of both positive halves. The function fails
/// when that pair is not positive, when the ratio is zero, when `q_step` is
/// zero, when `v_step` is zero, or when a checked arithmetic step overflows.
pub fn curve_band_value(
    abs_before: u64,
    abs_after: u64,
    trade_step: u64,
    divisors: DivisorPair,
    mark: u64,
    band: CurveBand,
) -> Result<Fp48, CoreError> {
    let divisor = positive_divisor(divisors)?;
    let ratio = curve_ratio(abs_before, divisor)?;
    let q_after = shifted_quotient(abs_after, ratio)?;
    let q_step = shifted_quotient(trade_step, ratio)?;
    if q_step.raw() == 0 {
        return Err(CoreError::ZeroCurveStep);
    }

    let threshold = threshold_quotient(abs_before, abs_after, mark, ratio)?;
    let v_after = shaped_quotient(q_after, band.mode, threshold)?;
    let v_step = shaped_quotient(q_step, band.mode, threshold)?;
    if v_step.raw() == 0 {
        return Err(CoreError::ZeroShapedStep);
    }

    let diff = checked_sub_i128(v_after.raw(), v_step.raw())?;
    let shaped = shifted_div(diff, v_step.raw())?;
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

fn curve_ratio(abs_before: u64, divisor: i128) -> Result<i128, CoreError> {
    let dividend = I256::from_u64(abs_before).checked_shl(FP48_FRAC_BITS)?;
    let ratio = trunc_div_wide(dividend, I256::from_i128(divisor))?.to_i128()?;
    if ratio == 0 {
        Err(CoreError::ZeroRatio)
    } else {
        Ok(ratio)
    }
}

fn shifted_quotient(amount: u64, ratio: i128) -> Result<Fp48, CoreError> {
    let dividend = I256::from_u64(amount).checked_shl(FP48_PRESHIFT)?;
    let raw = trunc_div_wide(dividend, I256::from_i128(ratio))?.to_i128()?;
    Ok(Fp48::new(raw))
}

fn threshold_quotient(
    abs_before: u64,
    abs_after: u64,
    mark: u64,
    ratio: i128,
) -> Result<Option<Fp48>, CoreError> {
    if mark == 0 || abs_before <= mark || abs_after <= mark {
        Ok(None)
    } else {
        let quotient = shifted_quotient(mark, ratio)?;
        if quotient.raw() > 0 {
            Ok(Some(quotient))
        } else {
            Ok(None)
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

fn shifted_div(diff: i128, v_step: i128) -> Result<Fp48, CoreError> {
    let dividend = I256::from_i128(diff).checked_shl(FP48_FRAC_BITS)?;
    let raw = trunc_div_wide(dividend, I256::from_i128(v_step))?.to_i128()?;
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
    use crate::math::mode::{apply_mode, mode_scale};
    use crate::quote::{CurveBand, DivisorPair};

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
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(value, Ok(fp(2_251_799_813_685_248)));

        let reverse = curve_band_value(
            5_000_000,
            4_091_570,
            908_430,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(reverse, Ok(fp(2_168_553_808_925_827)));
    }

    #[test]
    fn threshold_off_when_mark_zero() {
        let with_mark = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("threshold path");
        let mark_zero = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("mark zero");

        let q_after = fp(351_843_720_888_320);
        let q_step = fp(70_368_744_177_664);
        let v_after = apply_mode(q_after, 3).expect("mode 3 q_after");
        let v_step = apply_mode(q_step, 3).expect("mode 3 q_step");
        let diff = v_after.raw() - v_step.raw();
        let shaped = (diff << 48) / v_step.raw();
        assert_eq!(mark_zero, fp(shaped));
        assert_ne!(mark_zero, with_mark);
    }

    #[test]
    fn q_step_equal_threshold_skips_chain() {
        // Spec §10: q_step equals the threshold, so v_step stays on mode 3 of
        // the raw quotient. q_after is strictly above the threshold and takes
        // the chain.
        let q_step = fp(70_368_744_177_664);
        let threshold = q_step;
        assert_eq!(q_step, threshold);
        let v_step = apply_mode(q_step, 3).expect("mode 3 of q_step");
        assert_eq!(v_step, fp(17_592_186_044_416));

        let q_after = fp(351_843_720_888_320);
        let mode_at_threshold = apply_mode(threshold, 3).expect("mode 3 of threshold");
        let scale = mode_scale(threshold, 3).expect("mode 3 scale");
        let delta = q_after.raw() - threshold.raw();
        let extended = crate::math::fp48::trunc_shr48_wide(
            crate::math::i256::I256::mul_i128(scale.raw(), delta).expect("scale product"),
        )
        .expect("drop 48 bits");
        let v_after = mode_at_threshold.raw() + extended;
        assert_eq!(v_after, 158_329_674_399_744);

        let value = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(value, Ok(fp(2_251_799_813_685_248)));
    }

    #[test]
    fn curve_fails_zero_step() {
        let err = curve_band_value(
            4_000_000,
            5_000_000,
            0,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        );
        assert_eq!(err, Err(CoreError::ZeroCurveStep));
    }

    #[test]
    fn curve_fails_nonpositive_divisor_ratio_and_shaped_step() {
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
        assert_eq!(
            curve_band_value(
                0,
                5_000_000,
                1_000_000,
                unit_divisors(),
                0,
                mode3_unit_band()
            ),
            Err(CoreError::ZeroRatio)
        );

        // Mode 3 of a tiny positive q_step truncates to zero after the square.
        let tiny = curve_band_value(
            1u64 << 40,
            (1u64 << 40) + 1,
            1,
            unit_divisors(),
            0,
            mode3_unit_band(),
        );
        assert_eq!(tiny, Err(CoreError::ZeroShapedStep));
    }

    #[test]
    fn threshold_requires_both_balances_strictly_above_mark() {
        let both_above = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("both above");
        let before_equal = curve_band_value(
            1_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("before equal to mark");
        let before_equal_mark_zero = curve_band_value(
            1_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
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
            unit_divisors(),
            1_000_000,
            mode3_unit_band(),
        )
        .expect("after equal to mark");
        let after_equal_mark_zero = curve_band_value(
            4_000_000,
            1_000_000,
            1_000_000,
            unit_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("after equal, mark zero");
        assert_eq!(after_equal, after_equal_mark_zero);
    }

    #[test]
    fn curve_uses_product_of_both_divisor_halves() {
        let unit = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            0,
            mode3_unit_band(),
        )
        .expect("unit divisor");
        let halves = curve_band_value(
            8_000_000,
            10_000_000,
            2_000_000,
            DivisorPair {
                first: 2,
                second: 2,
            },
            0,
            mode3_unit_band(),
        )
        .expect("product divisor");
        assert_eq!(unit, halves);
    }

    #[test]
    fn curve_rounds_positive_addend_up() {
        let exact = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            0,
            band_with(1, FP48_ONE),
        )
        .expect("mode 1 unit coefficient");
        let rounded = curve_band_value(
            4_000_000,
            5_000_000,
            1_000_000,
            unit_divisors(),
            0,
            band_with(1, FP48_ONE + 1),
        )
        .expect("mode 1 coefficient with remainder");
        assert!(rounded.raw() > exact.raw());
    }

    #[test]
    fn curve_modes_0_through_3_without_threshold() {
        let mut mode = 0u8;
        while mode <= 3 {
            let value = curve_band_value(
                4_000_000,
                5_000_000,
                1_000_000,
                unit_divisors(),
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
                unit_divisors(),
                0,
                band_with(4, FP48_ONE),
            ),
            Err(CoreError::InvalidMode)
        );
    }
}
