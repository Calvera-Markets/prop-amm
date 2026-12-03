//! Test-only exact-rational model of the propAMM spec math.
//!
//! Rounding follows spec §10 Typing and Units. Intermediates use big-integer
//! rationals so differential tests can compare `core` against an
//! independent oracle. [`quote_pipeline`] prices a frozen quote input and
//! stops before finish. [`finish_search`] reverse-quotes a candidate and
//! returns the payout.
//!
//! This crate is never shipped and must not be depended on by `core`
//! or `program`.

mod accept;
mod finish;
mod pipeline;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};

pub use accept::{
    accept_curve_bands, accept_divisors, accept_inventory_mark, accept_ladder, accept_oracle_bands,
    accept_setup, bound_fit, curve_band_probe, curve_check, oracle_packed_subtraction_sane,
    ReferenceAcceptanceInput, ReferenceCurveBand, ReferenceCurveCheckInput,
    ReferenceCurveProbeSide, ReferenceDivisorPair, ReferenceLadderPair, ReferenceOracleBand,
    ReferencePhase, ReferenceVaultBalances,
};
pub use finish::{finish_search, ReferenceFinishPool};
pub use num_bigint::BigInt as ReferenceInt;
pub use num_rational::BigRational as ReferenceRational;
pub use pipeline::{quote_pipeline, ReferenceQuoteInput};

/// Number of fractional bits in an `fp48` value.
pub const FP48_BITS: u32 = 48;

/// Typed failures from the reference primitives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceError {
    /// A divisor was zero.
    DivisionByZero,
    /// The integer square root of a negative value is undefined.
    NegativeSquareRoot,
    /// The curve or oracle mode is outside 0 through 3.
    InvalidMode,
    /// A ladder key, key order, or value order is rejected.
    InvalidLadder,
    /// Curve edges, coefficients, or symmetry are rejected.
    InvalidCurveBands,
    /// Oracle bounds or coefficients are rejected.
    InvalidOracleBands,
    /// The packed oracle subtraction fails the sanity bound.
    OracleSanity,
    /// A selected curve-check side failed the mode screen.
    CurveCheckFailed,
    /// Bound fit failed.
    BoundFitFailed,
    /// The inventory mark is negative.
    NegativeInventoryMark,
    /// A band divisor half is zero or negative.
    NonPositiveDivisor,
    /// The selected price is zero or negative.
    NonPositivePrice,
    /// The curve trade-step quotient `Q` is zero.
    ZeroCurveStep,
    /// The oracle remainder after subtraction is negative.
    NegativeRemainder,
    /// A conversion or product does not fit the named destination.
    OutOfRange,
    /// A subtraction or rounding add overflowed the `fp48` integer.
    Overflow,
    /// `amount_in` exceeds the signed 64-bit maximum.
    AmountExceedsSignedMax,
    /// The converted trade step is negative.
    NegativeTradeStep,
    /// No curve band contains the curve key.
    MissingCurveBand,
    /// No oracle band contains the narrowed size.
    MissingOracleBand,
    /// The finished running total is negative.
    NegativeTotal,
    /// A clear pair flag was given a negative side pair.
    NegativeSidePair,
    /// A set pair flag was given a side pair outside `0` through `1`.
    SidePairOutOfRange,
    /// The direction-1 payout denominator is zero or negative.
    NonPositiveDenominator,
    /// The priced output is negative.
    NegativeOutput,
    /// The rules callback returned an amount above the priced output.
    RulesResultAbovePriced,
    /// A vault or mark conversion overflowed the signed 64-bit range.
    SignedOverflow,
    /// A ladder lookup key was negative or at least 50,001.
    LadderKeyOutOfRange,
    /// A reverse curve key or reverse narrowed size missed every band.
    ReverseBandMiss,
    /// The reverse quote factor is zero or negative.
    ReverseFactorNonPositive,
    /// The reverse direction-1 denominator is zero or negative.
    ReverseDenominatorNonPositive,
    /// The finish candidate is above the vault that pays the swap.
    CandidateAbovePayingVault,
    /// Applying the finish candidate overflowed a vault sum.
    VaultSumOverflow,
    /// Finish ran four steps and no candidate fit.
    FinishSearchExhausted,
}

/// Bits the integer square root is shifted left by in the adjustment.
pub const SQRT_ROOT_SHIFT: u32 = 24;

/// `2^48`, the `fp48` scale.
pub fn fp48_scale() -> BigInt {
    BigInt::from(1) << FP48_BITS
}

/// `fp48(n)`: the integer `n` shifted left 48 bits.
pub fn fp48(n: impl Into<BigInt>) -> BigInt {
    n.into() << FP48_BITS
}

/// `trunc_shr48`: drop the low 48 bits, truncating toward zero.
pub fn trunc_shr48(value: impl Into<BigInt>) -> BigInt {
    trunc_div(value, fp48_scale()).expect("fp48 scale is nonzero")
}

/// `trunc_div`: divide and drop a nonzero remainder toward zero.
pub fn trunc_div(
    dividend: impl Into<BigInt>,
    divisor: impl Into<BigInt>,
) -> Result<BigInt, ReferenceError> {
    let quotient = rational_quotient(dividend, divisor)?;
    Ok(quotient.trunc().to_integer())
}

/// Signed `ceil_div` from spec §10.
///
/// A non-negative dividend rounds the exact quotient toward `+∞` when the
/// remainder is nonzero. A negative dividend is the negation of `ceil_div` of
/// its absolute value. Division by zero returns [`ReferenceError::DivisionByZero`].
pub fn ceil_div(
    dividend: impl Into<BigInt>,
    divisor: impl Into<BigInt>,
) -> Result<BigInt, ReferenceError> {
    let dividend = dividend.into();
    let divisor = divisor.into();
    if dividend.is_negative() {
        Ok(-ceil_div(-dividend, divisor)?)
    } else {
        let quotient = rational_quotient(dividend, divisor)?;
        Ok(quotient.ceil().to_integer())
    }
}

/// Exact rational `dividend / divisor`.
pub fn rational_quotient(
    dividend: impl Into<BigInt>,
    divisor: impl Into<BigInt>,
) -> Result<BigRational, ReferenceError> {
    let divisor = divisor.into();
    if divisor.is_zero() {
        Err(ReferenceError::DivisionByZero)
    } else {
        Ok(BigRational::new(dividend.into(), divisor))
    }
}

/// Integer square root: the greatest integer `r` such that `r² ≤ value`.
///
/// A negative input returns [`ReferenceError::NegativeSquareRoot`].
pub fn isqrt(value: impl Into<BigInt>) -> Result<BigInt, ReferenceError> {
    let value = value.into();
    if value.is_negative() {
        Err(ReferenceError::NegativeSquareRoot)
    } else {
        Ok(isqrt_nonnegative(&value))
    }
}

/// Square-root adjustment of an `fp48` quotient (spec §10).
///
/// Shifts [`isqrt`] left 24 bits. A zero root returns 0. Otherwise the
/// quotient, shifted left 48, is divided by that shifted root. A zero
/// remainder yields `(quotient + shifted_root) / 2` toward zero. A nonzero
/// remainder yields the shifted root.
pub fn sqrt_adjust(quotient: impl Into<BigInt>) -> Result<BigInt, ReferenceError> {
    let quotient = quotient.into();
    let root = isqrt(quotient.clone())?;
    if root.is_zero() {
        Ok(BigInt::from(0))
    } else {
        let shifted_root = &root << SQRT_ROOT_SHIFT;
        let dividend = &quotient << FP48_BITS;
        let remainder = &dividend % &shifted_root;
        if remainder.is_zero() {
            trunc_div(quotient + shifted_root, 2)
        } else {
            Ok(shifted_root)
        }
    }
}

/// Shape one curve `fp48` quotient by `mode` (spec §10 `apply_mode`).
///
/// The mode chooses how the shaped value grows with a positive quotient:
/// mode 0 grows more slowly than the raw quotient, mode 1 stays linear,
/// mode 2 grows faster than the raw quotient, and mode 3 grows with the
/// square of the quotient.
pub fn apply_mode(quotient: impl Into<BigInt>, mode: u8) -> Result<BigInt, ReferenceError> {
    let quotient = quotient.into();
    match mode {
        0 => sqrt_adjust(quotient),
        1 => Ok(quotient),
        2 => {
            let adjusted = sqrt_adjust(quotient.clone())?;
            Ok(trunc_shr48(quotient * adjusted))
        }
        3 => Ok(trunc_shr48(&quotient * &quotient)),
        _ => Err(ReferenceError::InvalidMode),
    }
}

/// Shape one oracle remainder by `mode`, then apply coefficient and addition.
///
/// The mode chooses how the oracle value grows with a positive remainder:
/// mode 0 grows more slowly than the remainder, mode 1 stays linear, mode 2
/// grows faster than the remainder, and mode 3 grows with the square of the
/// remainder.
pub fn oracle_mode(
    remainder: impl Into<BigInt>,
    mode: u8,
    coefficient: impl Into<BigInt>,
    addition: impl Into<BigInt>,
) -> Result<BigInt, ReferenceError> {
    let shaped = oracle_mode_with_drop(remainder, mode, coefficient, addition)?;
    Ok(shaped.0)
}

/// Mode scale used by the curve threshold chain (spec §10).
///
/// Past the curve threshold, the quote extends the shaped curve
/// value with this local slope of the same mode.
pub fn mode_scale(value: impl Into<BigInt>, mode: u8) -> Result<BigInt, ReferenceError> {
    let value = value.into();
    match mode {
        0 => {
            let adjusted = sqrt_adjust(value)?;
            let twice: BigInt = adjusted * 2;
            if twice.is_zero() {
                Err(ReferenceError::DivisionByZero)
            } else {
                trunc_div(fp48_scale() * fp48_scale(), twice)
            }
        }
        1 => Ok(fp48_scale()),
        2 => {
            let adjusted = sqrt_adjust(value)?;
            let one_and_half = fp48_scale() + (fp48_scale() / 2);
            Ok(trunc_shr48(adjusted * one_and_half))
        }
        3 => Ok(trunc_shr48(value * (fp48_scale() * 2))),
        _ => Err(ReferenceError::InvalidMode),
    }
}

/// Shape one oracle remainder and report whether the last mode multiply
/// dropped a remainder.
pub fn oracle_mode_with_drop(
    remainder: impl Into<BigInt>,
    mode: u8,
    coefficient: impl Into<BigInt>,
    addition: impl Into<BigInt>,
) -> Result<(BigInt, bool), ReferenceError> {
    let remainder = remainder.into();
    let coefficient = coefficient.into();
    let addition = addition.into();
    match mode {
        0 => {
            let shifted = shifted_sqrt(remainder)?;
            finish_oracle_mode(shifted, coefficient, addition)
        }
        1 => finish_oracle_mode(remainder, coefficient, addition),
        2 => {
            let first = trunc_shr48(remainder.clone() * coefficient);
            let shifted = shifted_sqrt(remainder)?;
            finish_oracle_mode(first, shifted, addition)
        }
        3 => {
            let square = trunc_shr48(&remainder * &remainder);
            finish_oracle_mode(square, coefficient, addition)
        }
        _ => Err(ReferenceError::InvalidMode),
    }
}

/// Evaluate the oracle value of one selected band (spec §10).
///
/// `divisor_first` and `divisor_second` are the two halves of the band
/// divisor. Both must be positive. The combined divisor is their product.
pub fn oracle_band_value(
    trade_step: impl Into<BigInt>,
    divisor_first: impl Into<BigInt>,
    divisor_second: impl Into<BigInt>,
    mode: u8,
    coefficient: impl Into<BigInt>,
    subtraction: impl Into<BigInt>,
    addition: impl Into<BigInt>,
) -> Result<BigInt, ReferenceError> {
    let divisor_first = divisor_first.into();
    let divisor_second = divisor_second.into();
    if !divisor_first.is_positive() || !divisor_second.is_positive() {
        return Err(ReferenceError::NonPositiveDivisor);
    }
    let divisor = divisor_first * divisor_second;
    let shifted = trade_step.into() << FP48_BITS;
    let quotient = trunc_div(shifted, divisor)?;
    let remainder = quotient - subtraction.into();
    if remainder.is_negative() {
        return Err(ReferenceError::NegativeRemainder);
    }
    let (shaped, dropped) = oracle_mode_with_drop(remainder, mode, coefficient, addition)?;
    if shaped.is_positive() && dropped {
        Ok(shaped + 1)
    } else {
        Ok(shaped)
    }
}

fn finish_oracle_mode(
    lhs: BigInt,
    rhs: BigInt,
    addition: BigInt,
) -> Result<(BigInt, bool), ReferenceError> {
    let product = lhs * rhs;
    let truncated = trunc_shr48(product.clone());
    let restored = &truncated << FP48_BITS;
    let dropped = restored != product;
    Ok((truncated + addition, dropped))
}

fn shifted_sqrt(value: BigInt) -> Result<BigInt, ReferenceError> {
    let root = isqrt(value)?;
    Ok(root << SQRT_ROOT_SHIFT)
}

/// Product of both positive band-divisor halves.
///
/// A half that is zero or negative returns [`ReferenceError::NonPositiveDivisor`].
pub fn positive_divisor(
    first: impl Into<BigInt>,
    second: impl Into<BigInt>,
) -> Result<BigInt, ReferenceError> {
    let first = first.into();
    let second = second.into();
    if first <= BigInt::from(0) || second <= BigInt::from(0) {
        Err(ReferenceError::NonPositiveDivisor)
    } else {
        Ok(first * second)
    }
}

/// Inputs to the reference curve-band value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurveBandValueInput {
    /// Absolute mark-adjusted vault B balance before the trade.
    pub abs_before: BigInt,
    /// Absolute mark-adjusted vault B balance after the trade.
    pub abs_after: BigInt,
    /// Unsigned mint-B trade size.
    pub trade_step: BigInt,
    /// First band-divisor half.
    pub divisor_first: BigInt,
    /// Second band-divisor half.
    pub divisor_second: BigInt,
    /// Curve threshold word. Zero turns the tangent path off.
    pub threshold: BigInt,
    /// Curve mode `0` through `3`.
    pub mode: u8,
    /// Curve coefficient, raw `fp48`.
    pub coefficient: BigInt,
}

/// Curve band value, including the threshold chain.
///
/// `abs_before` and `abs_after` are the absolute mark-adjusted vault B
/// balances. The divisor is the product of both positive halves. `q_before`
/// truncates by that divisor, and `q_after` and the trade-step quotient ceil
/// by it. A nonzero `threshold` turns the tangent path on when at least one
/// absolute distance is strictly above it. A distance outside a non-negative
/// `i64` is not above the threshold. Each raw quotient is compared with the
/// threshold quotient before mode shaping. A zero before-distance leaves
/// `q_before` at 0 and the slope is the shaped after-quotient divided by the
/// trade-step quotient.
pub fn curve_band_value(input: CurveBandValueInput) -> Result<BigInt, ReferenceError> {
    let divisor = positive_divisor(input.divisor_first, input.divisor_second)?;
    let preshift = FP48_BITS * 2;
    let q_before = trunc_div(&input.abs_before << preshift, divisor.clone())?;
    let q_after = ceil_div(&input.abs_after << preshift, divisor.clone())?;
    let q_step = ceil_div(&input.trade_step << preshift, divisor.clone())?;
    if !fits_i128(&q_before) || !fits_i128(&q_after) || !fits_i128(&q_step) {
        return Err(ReferenceError::OutOfRange);
    }
    if q_step.is_zero() {
        return Err(ReferenceError::ZeroCurveStep);
    }

    let threshold = reference_threshold(
        &input.abs_before,
        &input.abs_after,
        &input.threshold,
        &divisor,
    )?;
    let v_before = reference_shaped(&q_before, input.mode, threshold.as_ref())?;
    let v_after = reference_shaped(&q_after, input.mode, threshold.as_ref())?;
    let diff = fitting_difference(&v_after, &v_before)?;
    let shaped = ceil_div(&diff << FP48_BITS, q_step.clone())?;
    require_i128(&shaped)?;
    let product = &shaped * &input.coefficient;
    let truncated = trunc_shr48(product.clone());
    require_i128(&truncated)?;
    if truncated > BigInt::from(0) {
        let restored = &truncated << FP48_BITS;
        if product != restored {
            let rounded = &truncated + 1;
            require_overflow(&rounded)?;
            Ok(rounded)
        } else {
            Ok(truncated)
        }
    } else {
        Ok(truncated)
    }
}

/// A shaped value that does not fit in `i128` is the same failure as the
/// wide-to-`i128` conversion on the quote path.
fn require_i128(value: &BigInt) -> Result<(), ReferenceError> {
    if fits_i128(value) {
        Ok(())
    } else {
        Err(ReferenceError::OutOfRange)
    }
}

/// A sum or difference that does not fit is the checked-add failure.
fn require_overflow(value: &BigInt) -> Result<(), ReferenceError> {
    if fits_i128(value) {
        Ok(())
    } else {
        Err(ReferenceError::Overflow)
    }
}

fn fitting_difference(after: &BigInt, before: &BigInt) -> Result<BigInt, ReferenceError> {
    let diff = after - before;
    require_overflow(&diff)?;
    Ok(diff)
}

fn fits_i128(value: &BigInt) -> bool {
    value <= &BigInt::from(i128::MAX) && value >= &BigInt::from(i128::MIN)
}

fn reference_threshold(
    abs_before: &BigInt,
    abs_after: &BigInt,
    threshold: &BigInt,
    divisor: &BigInt,
) -> Result<Option<BigInt>, ReferenceError> {
    if !tangent_enabled(abs_before, abs_after, threshold) {
        Ok(None)
    } else {
        let quotient = trunc_div(threshold << (FP48_BITS * 2), divisor.clone())?;
        if quotient.is_positive() && fits_i128(&quotient) {
            Ok(Some(quotient))
        } else {
            Ok(None)
        }
    }
}

fn tangent_enabled(abs_before: &BigInt, abs_after: &BigInt, threshold: &BigInt) -> bool {
    threshold.is_positive()
        && threshold <= &BigInt::from(u64::MAX)
        && (distance_above_threshold(abs_before, threshold)
            || distance_above_threshold(abs_after, threshold))
}

fn distance_above_threshold(distance: &BigInt, threshold: &BigInt) -> bool {
    !distance.is_negative() && distance <= &BigInt::from(i64::MAX) && distance > threshold
}

fn reference_shaped(
    raw: &BigInt,
    mode: u8,
    threshold: Option<&BigInt>,
) -> Result<BigInt, ReferenceError> {
    match threshold {
        Some(threshold_q) if raw > threshold_q => {
            let mode_result = apply_mode(threshold_q.clone(), mode)?;
            let scale = mode_scale(threshold_q.clone(), mode)?;
            require_i128(&mode_result)?;
            require_i128(&scale)?;
            let delta = fitting_difference(raw, threshold_q)?;
            let extended = trunc_shr48(&scale * &delta);
            require_i128(&extended)?;
            let sum = &mode_result + &extended;
            require_overflow(&sum)?;
            Ok(sum)
        }
        Some(_) | None => {
            let shaped = apply_mode(raw.clone(), mode)?;
            require_i128(&shaped)?;
            Ok(shaped)
        }
    }
}

fn isqrt_nonnegative(value: &BigInt) -> BigInt {
    let mut lo = BigInt::from(0);
    let mut hi = value.clone();
    while lo < hi {
        let span = &hi - &lo;
        let mid = &lo + &span / 2 + &span % 2;
        if mid <= value / &mid {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// `fp48(0.001)`: `2^48 / 1000` rounded to nearest.
pub const SCALE: i64 = 281_474_976_711;

/// Crate identity used by skeleton dependents until later oracle tickets land.
pub fn crate_name() -> &'static str {
    "reference"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    fn cargo_tree(package: &str) -> String {
        let output = Command::new(env!("CARGO"))
            .args([
                "tree",
                "-p",
                package,
                "--edges",
                "normal,build,dev",
                "--prefix",
                "none",
            ])
            .current_dir(workspace_root())
            .output()
            .expect("run cargo tree");
        assert!(
            output.status.success(),
            "cargo tree -p {package} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("cargo tree utf-8")
    }

    fn manifest_text(crate_dir: &str) -> String {
        std::fs::read_to_string(
            workspace_root()
                .join("crates")
                .join(crate_dir)
                .join("Cargo.toml"),
        )
        .unwrap_or_else(|err| panic!("read {crate_dir} Cargo.toml: {err}"))
    }

    #[test]
    fn crate_name_is_stable() {
        assert_eq!(crate_name(), "reference");
    }

    #[test]
    fn reference_fp48_shifts_left_48() {
        assert_eq!(fp48(0), BigInt::from(0));
        assert_eq!(fp48(1), fp48_scale());
        assert_eq!(fp48(-1), -fp48_scale());
        assert_eq!(fp48(2), BigInt::from(2) * fp48_scale());
    }

    #[test]
    fn reference_trunc_shr48_toward_zero() {
        let scale = fp48_scale();
        let one = BigInt::from(1);
        let almost: BigInt = &scale - &one;
        let scale_plus_one: BigInt = &scale + &one;
        let three_and_remainder: BigInt = &scale * 3 + 7;

        assert_eq!(trunc_shr48(0), BigInt::from(0));
        assert_eq!(trunc_shr48(scale.clone()), BigInt::from(1));
        assert_eq!(trunc_shr48(almost.clone()), BigInt::from(0));
        assert_eq!(trunc_shr48(scale_plus_one.clone()), BigInt::from(1));
        assert_eq!(trunc_shr48(three_and_remainder.clone()), BigInt::from(3));

        // Arithmetic right shift would send these toward -∞. Spec §10 requires
        // truncation toward zero, so a magnitude below 2^48 becomes 0.
        assert_eq!(trunc_shr48(-scale), BigInt::from(-1));
        assert_eq!(trunc_shr48(-almost), BigInt::from(0));
        assert_eq!(trunc_shr48(-scale_plus_one), BigInt::from(-1));
        assert_eq!(trunc_shr48(-three_and_remainder), BigInt::from(-3));
    }

    #[test]
    fn reference_trunc_div_toward_zero() {
        assert_eq!(trunc_div(5, 2).unwrap(), BigInt::from(2));
        assert_eq!(trunc_div(-5, 2).unwrap(), BigInt::from(-2));
        assert_eq!(trunc_div(5, -2).unwrap(), BigInt::from(-2));
        assert_eq!(trunc_div(-5, -2).unwrap(), BigInt::from(2));
        assert_eq!(trunc_div(6, 2).unwrap(), BigInt::from(3));
        assert_eq!(trunc_div(-6, 2).unwrap(), BigInt::from(-3));
        assert_eq!(trunc_div(0, 7).unwrap(), BigInt::from(0));
    }

    #[test]
    fn reference_trunc_div_by_zero_is_typed_error() {
        assert_eq!(trunc_div(1, 0), Err(ReferenceError::DivisionByZero));
        assert_eq!(trunc_div(-1, 0), Err(ReferenceError::DivisionByZero));
        assert_eq!(trunc_div(0, 0), Err(ReferenceError::DivisionByZero));
    }

    #[test]
    fn reference_ceil_div_positive_and_negative() {
        // Positive dividend: round a nonzero remainder up.
        assert_eq!(ceil_div(5, 2).unwrap(), BigInt::from(3));
        assert_eq!(ceil_div(6, 2).unwrap(), BigInt::from(3));
        assert_eq!(ceil_div(1, 1).unwrap(), BigInt::from(1));
        assert_eq!(ceil_div(0, 5).unwrap(), BigInt::from(0));
        assert_eq!(ceil_div(1, 10_000).unwrap(), BigInt::from(1));
        assert_eq!(ceil_div(10_000, 10_000).unwrap(), BigInt::from(1));
        assert_eq!(ceil_div(10_001, 10_000).unwrap(), BigInt::from(2));

        // Negative dividend: negation of ceil_div of the absolute value.
        assert_eq!(ceil_div(-5, 2).unwrap(), BigInt::from(-3));
        assert_eq!(ceil_div(-6, 2).unwrap(), BigInt::from(-3));
        assert_eq!(ceil_div(-1, 10_000).unwrap(), BigInt::from(-1));
        assert_eq!(ceil_div(-10_000, 10_000).unwrap(), BigInt::from(-1));
        assert_eq!(ceil_div(-10_001, 10_000).unwrap(), BigInt::from(-2));

        for n in [-10_001, -5, -1, 0, 1, 5, 10_001] {
            let got = ceil_div(n, 10_000).unwrap();
            if n < 0 {
                assert_eq!(got, -ceil_div(-n, 10_000).unwrap());
            }
        }

        // Finish search writes the signed form as `-ceil_div(-reverse_scaled, 10000)`.
        let reverse_scaled = BigInt::from(-12_345);
        assert_eq!(
            ceil_div(reverse_scaled.clone(), 10_000).unwrap(),
            -ceil_div(-reverse_scaled, 10_000).unwrap()
        );
    }

    #[test]
    fn reference_ceil_div_by_zero_is_typed_error() {
        assert_eq!(ceil_div(1, 0), Err(ReferenceError::DivisionByZero));
        assert_eq!(ceil_div(-1, 0), Err(ReferenceError::DivisionByZero));
        assert_eq!(ceil_div(0, 0), Err(ReferenceError::DivisionByZero));
    }

    fn i256_to_bigint(value: propamm_core::I256) -> BigInt {
        let limbs = value.to_limbs();
        let mut unsigned = BigInt::from(0);
        let mut index = 4usize;
        while index > 0 {
            index -= 1;
            unsigned <<= 64;
            unsigned += BigInt::from(limbs[index]);
        }
        if value.is_negative() {
            unsigned - (BigInt::from(1) << 256)
        } else {
            unsigned
        }
    }

    fn core_i128_or_error(
        result: Result<i128, propamm_core::CoreError>,
    ) -> Result<BigInt, propamm_core::CoreError> {
        match result {
            Ok(value) => Ok(BigInt::from(value)),
            Err(err) => Err(err),
        }
    }

    fn sample_i128s() -> [i128; 18] {
        [
            0,
            1,
            -1,
            2,
            -2,
            5,
            -5,
            7,
            -7,
            1_000,
            -1_000,
            10_000,
            -10_001,
            1i128 << 48,
            -(1i128 << 48),
            i128::MAX,
            i128::MIN,
            i128::MIN + 1,
        ]
    }

    #[test]
    fn differential_fp48_vs_reference() {
        let values = sample_i128s();
        let mut i = 0usize;
        while i < values.len() {
            let n = values[i];
            let reference = fp48(n);
            match propamm_core::fp48(n) {
                Ok(got) => {
                    assert_eq!(BigInt::from(got.raw()), reference);
                }
                Err(propamm_core::CoreError::Overflow) => {
                    assert!(
                        reference > BigInt::from(i128::MAX) || reference < BigInt::from(i128::MIN),
                        "fp48({n}) overflowed in core but fits in i128"
                    );
                }
                Err(other) => panic!("fp48({n}) unexpected error {other:?}"),
            }

            let shr_ref = trunc_shr48(n);
            assert_eq!(
                core_i128_or_error(propamm_core::trunc_shr48(n)).expect("trunc_shr48 i128"),
                shr_ref
            );

            let wide = propamm_core::I256::from_i128(n);
            match propamm_core::trunc_shr48_wide(wide) {
                Ok(got) => assert_eq!(BigInt::from(got), trunc_shr48(i256_to_bigint(wide))),
                Err(err) => panic!("trunc_shr48_wide({n}) failed: {err:?}"),
            }

            let mut j = 0usize;
            while j < values.len() {
                let d = values[j];
                match (trunc_div(n, d), propamm_core::trunc_div(n, d)) {
                    (Ok(reference_q), Ok(core_q)) => {
                        assert_eq!(BigInt::from(core_q), reference_q, "trunc_div({n}, {d})");
                    }
                    (
                        Err(ReferenceError::DivisionByZero),
                        Err(propamm_core::CoreError::DivisionByZero),
                    ) => {}
                    (Ok(reference_q), Err(propamm_core::CoreError::OutOfRange)) => {
                        assert!(
                            reference_q > BigInt::from(i128::MAX)
                                || reference_q < BigInt::from(i128::MIN),
                            "trunc_div({n}, {d}) out of range in core but reference={reference_q}"
                        );
                    }
                    (reference_result, core_result) => {
                        panic!(
                            "trunc_div({n}, {d}) mismatch: reference={reference_result:?} core={core_result:?}"
                        );
                    }
                }

                match (ceil_div(n, d), propamm_core::ceil_div(n, d)) {
                    (Ok(reference_q), Ok(core_q)) => {
                        assert_eq!(BigInt::from(core_q), reference_q, "ceil_div({n}, {d})");
                    }
                    (
                        Err(ReferenceError::DivisionByZero),
                        Err(propamm_core::CoreError::DivisionByZero),
                    ) => {}
                    (Ok(reference_q), Err(propamm_core::CoreError::OutOfRange))
                    | (Ok(reference_q), Err(propamm_core::CoreError::Overflow)) => {
                        assert!(
                            reference_q > BigInt::from(i128::MAX)
                                || reference_q < BigInt::from(i128::MIN),
                            "ceil_div({n}, {d}) failed in core but reference={reference_q}"
                        );
                    }
                    (reference_result, core_result) => {
                        panic!(
                            "ceil_div({n}, {d}) mismatch: reference={reference_result:?} core={core_result:?}"
                        );
                    }
                }

                let product = propamm_core::I256::mul_i128(n, d).expect("i128 product fits");
                let product_ref = BigInt::from(n) * BigInt::from(d);
                assert_eq!(i256_to_bigint(product), product_ref, "mul_i128({n}, {d})");

                let shr_product_ref = trunc_shr48(product_ref.clone());
                match propamm_core::trunc_shr48_wide(product) {
                    Ok(got) => assert_eq!(
                        BigInt::from(got),
                        shr_product_ref,
                        "trunc_shr48_wide(mul_i128({n}, {d}))"
                    ),
                    Err(propamm_core::CoreError::OutOfRange) => {
                        assert!(
                            shr_product_ref > BigInt::from(i128::MAX)
                                || shr_product_ref < BigInt::from(i128::MIN)
                        );
                    }
                    Err(other) => panic!("trunc_shr48_wide product unexpected {other:?}"),
                }

                if d != 0 {
                    let wide_q = propamm_core::trunc_div_wide(
                        propamm_core::I256::from_i128(n),
                        propamm_core::I256::from_i128(d),
                    )
                    .expect("wide trunc_div");
                    assert_eq!(
                        i256_to_bigint(wide_q),
                        trunc_div(n, d).expect("reference trunc_div"),
                        "trunc_div_wide({n}, {d})"
                    );
                    let wide_c = propamm_core::ceil_div_wide(
                        propamm_core::I256::from_i128(n),
                        propamm_core::I256::from_i128(d),
                    )
                    .expect("wide ceil_div");
                    assert_eq!(
                        i256_to_bigint(wide_c),
                        ceil_div(n, d).expect("reference ceil_div"),
                        "ceil_div_wide({n}, {d})"
                    );
                }
                j += 1;
            }
            i += 1;
        }

        // Extra 256-bit cases that do not fit in i128.
        let big = propamm_core::I256::MAX;
        let three = propamm_core::I256::from_i128(3);
        let big_q = big.trunc_div(three).expect("MAX / 3");
        assert_eq!(
            i256_to_bigint(big_q),
            trunc_div(i256_to_bigint(big), 3).expect("ref MAX/3")
        );
        let big_c = big.ceil_div(three).expect("ceil MAX / 3");
        assert_eq!(
            i256_to_bigint(big_c),
            ceil_div(i256_to_bigint(big), 3).expect("ref ceil MAX/3")
        );
        let min_q = propamm_core::I256::MIN
            .trunc_div(propamm_core::I256::from_i128(-3))
            .expect("MIN / -3");
        assert_eq!(
            i256_to_bigint(min_q),
            trunc_div(i256_to_bigint(propamm_core::I256::MIN), -3).expect("ref MIN/-3")
        );
        let min_c = propamm_core::I256::MIN
            .ceil_div(propamm_core::I256::from_i128(3))
            .expect("ceil MIN / 3");
        assert_eq!(
            i256_to_bigint(min_c),
            ceil_div(i256_to_bigint(propamm_core::I256::MIN), 3).expect("ref ceil MIN/3")
        );
    }

    fn sample_sqrt_inputs() -> [i128; 22] {
        [
            0,
            1,
            2,
            3,
            4,
            8,
            9,
            10,
            15,
            16,
            17,
            24,
            25,
            1_000,
            1_000_000,
            1i128 << 48,
            1_000_000 * (1i128 << 48),
            908_430 * (1i128 << 48),
            i128::MAX,
            i128::MAX - 1,
            13_043_817_825_332_782_212i128 * 13_043_817_825_332_782_212i128,
            (1i128 << 62) - 1,
        ]
    }

    #[test]
    fn reference_isqrt_matches_spec_vectors() {
        assert_eq!(isqrt(0).unwrap(), BigInt::from(0));
        assert_eq!(
            isqrt(1_000_000 * (1i128 << 48)).unwrap(),
            BigInt::from(16_777_216_000u64)
        );
        assert_eq!(
            isqrt(908_430 * (1i128 << 48)).unwrap(),
            BigInt::from(15_990_632_041u64)
        );
        assert_eq!(isqrt(-1), Err(ReferenceError::NegativeSquareRoot));
        assert_eq!(sqrt_adjust(0).unwrap(), BigInt::from(0));
        assert_eq!(sqrt_adjust(-5), Err(ReferenceError::NegativeSquareRoot));
    }

    #[test]
    fn differential_sqrt_vs_reference() {
        let values = sample_sqrt_inputs();
        let mut i = 0usize;
        while i < values.len() {
            let n = values[i];
            let reference_root = isqrt(n).expect("reference isqrt");
            match propamm_core::isqrt(n) {
                Ok(core_root) => {
                    assert_eq!(BigInt::from(core_root), reference_root, "isqrt({n})");
                    let root_sq = &reference_root * &reference_root;
                    let next = &reference_root + 1;
                    let next_sq = &next * &next;
                    assert!(root_sq <= BigInt::from(n), "r^2 <= x for {n}");
                    assert!(BigInt::from(n) < next_sq, "x < (r+1)^2 for {n}");
                }
                Err(err) => panic!("isqrt({n}) failed in core: {err:?}"),
            }

            let reference_adj = sqrt_adjust(n).expect("reference sqrt_adjust");
            match propamm_core::sqrt_adjust(n) {
                Ok(core_adj) => {
                    assert_eq!(BigInt::from(core_adj), reference_adj, "sqrt_adjust({n})");
                }
                Err(propamm_core::CoreError::Overflow)
                | Err(propamm_core::CoreError::OutOfRange) => {
                    let result_fits = reference_adj <= BigInt::from(i128::MAX)
                        && reference_adj >= BigInt::from(i128::MIN);
                    let root = isqrt(n).expect("reference isqrt");
                    let shifted = &root << SQRT_ROOT_SHIFT;
                    let average_overflows = BigInt::from(n) + &shifted > BigInt::from(i128::MAX);
                    assert!(
                        !result_fits || average_overflows,
                        "sqrt_adjust({n}) overflowed in core but reference={reference_adj}"
                    );
                }
                Err(other) => panic!("sqrt_adjust({n}) unexpected error {other:?}"),
            }
            i += 1;
        }

        assert_eq!(
            propamm_core::isqrt(-1),
            Err(propamm_core::CoreError::NegativeSquareRoot)
        );
        assert_eq!(
            propamm_core::sqrt_adjust(-1),
            Err(propamm_core::CoreError::NegativeSquareRoot)
        );
        assert_eq!(isqrt(-1), Err(ReferenceError::NegativeSquareRoot));
        assert_eq!(sqrt_adjust(-1), Err(ReferenceError::NegativeSquareRoot));
    }

    fn sample_mode_quotients() -> [i128; 12] {
        [
            0,
            1,
            16,
            1i128 << 48,
            70_368_744_177_664,
            351_843_720_888_320,
            1_000_000 * (1i128 << 48),
            908_430 * (1i128 << 48),
            -1,
            -(1i128 << 48),
            1_000,
            1i128 << 60,
        ]
    }

    fn fits_i128(value: &BigInt) -> bool {
        value <= &BigInt::from(i128::MAX) && value >= &BigInt::from(i128::MIN)
    }

    fn compare_shaped(
        label: &str,
        reference: Result<BigInt, ReferenceError>,
        core: Result<propamm_core::Fp48, propamm_core::CoreError>,
    ) {
        match (reference, core) {
            (Ok(reference_value), Ok(core_value)) => {
                assert_eq!(BigInt::from(core_value.raw()), reference_value, "{label}");
            }
            (Err(ReferenceError::InvalidMode), Err(propamm_core::CoreError::InvalidMode))
            | (Err(ReferenceError::DivisionByZero), Err(propamm_core::CoreError::DivisionByZero))
            | (
                Err(ReferenceError::NegativeSquareRoot),
                Err(propamm_core::CoreError::NegativeSquareRoot),
            )
            | (
                Err(ReferenceError::NonPositiveDivisor),
                Err(propamm_core::CoreError::NonPositiveDivisor),
            )
            | (
                Err(ReferenceError::NegativeRemainder),
                Err(propamm_core::CoreError::NegativeRemainder),
            )
            | (Err(ReferenceError::Overflow), Err(propamm_core::CoreError::Overflow)) => {}
            (Ok(reference_value), Err(propamm_core::CoreError::Overflow))
            | (Ok(reference_value), Err(propamm_core::CoreError::OutOfRange)) => {
                assert!(
                    !fits_i128(&reference_value),
                    "{label} failed in core but reference={reference_value}"
                );
            }
            (reference_result, core_result) => {
                panic!("{label} mismatch: reference={reference_result:?} core={core_result:?}");
            }
        }
    }

    #[test]
    fn reference_mode_shaping_matches_spec_vectors() {
        let threshold = BigInt::from(1_073_741_824_000_000i128);
        assert_eq!(
            apply_mode(threshold.clone(), 3).unwrap(),
            BigInt::from(4_096_000_000_000_000i128)
        );
        assert_eq!(
            mode_scale(threshold, 3).unwrap(),
            BigInt::from(2_147_483_648_000_000i128)
        );

        let million = fp48(1_000_000);
        assert_eq!(
            oracle_mode(million, 0, fp48(1), 0).unwrap(),
            BigInt::from(281_474_976_710_656_000i128)
        );
        let reverse = fp48(908_430);
        assert_eq!(
            oracle_mode(reverse, 0, fp48(1), 0).unwrap(),
            BigInt::from(268_278_287_728_377_856i128)
        );
        assert_eq!(apply_mode(1, 4), Err(ReferenceError::InvalidMode));
        assert_eq!(oracle_mode(1, 9, 1, 0), Err(ReferenceError::InvalidMode));
        assert_eq!(mode_scale(1, 255), Err(ReferenceError::InvalidMode));
        assert_eq!(mode_scale(0, 0), Err(ReferenceError::DivisionByZero));
    }

    #[test]
    fn differential_mode_shaping_vs_reference() {
        let values = sample_mode_quotients();
        let coefficients = [0i128, 1i128 << 48, 2 * (1i128 << 48)];
        let additions = [0i128, 7, -(1i128 << 48)];
        let mut i = 0usize;
        while i < values.len() {
            let quotient = values[i];
            let mut mode = 0u8;
            while mode <= 4 {
                compare_shaped(
                    &format!("apply_mode({quotient}, {mode})"),
                    apply_mode(quotient, mode),
                    propamm_core::apply_mode(propamm_core::Fp48::new(quotient), mode),
                );
                compare_shaped(
                    &format!("mode_scale({quotient}, {mode})"),
                    mode_scale(quotient, mode),
                    propamm_core::mode_scale(propamm_core::Fp48::new(quotient), mode),
                );

                let mut c = 0usize;
                while c < coefficients.len() {
                    let mut a = 0usize;
                    while a < additions.len() {
                        let coefficient = coefficients[c];
                        let addition = additions[a];
                        compare_shaped(
                            &format!("oracle_mode({quotient}, {mode}, {coefficient}, {addition})"),
                            oracle_mode(quotient, mode, coefficient, addition),
                            propamm_core::oracle_mode(
                                propamm_core::Fp48::new(quotient),
                                mode,
                                propamm_core::Fp48::new(coefficient),
                                propamm_core::Fp48::new(addition),
                            ),
                        );
                        a += 1;
                    }
                    c += 1;
                }
                mode += 1;
            }
            i += 1;
        }
    }

    fn core_curve_band_value(
        input: &CurveBandValueInput,
    ) -> Result<propamm_core::Fp48, propamm_core::CoreError> {
        let abs_before = u64::try_from(&input.abs_before).expect("abs_before fits u64");
        let abs_after = u64::try_from(&input.abs_after).expect("abs_after fits u64");
        let trade_step = u64::try_from(&input.trade_step).expect("trade_step fits u64");
        let first = i64::try_from(&input.divisor_first).expect("divisor first fits i64");
        let second = i64::try_from(&input.divisor_second).expect("divisor second fits i64");
        let threshold = u64::try_from(&input.threshold).expect("threshold fits u64");
        let coefficient = i128::try_from(&input.coefficient).expect("coefficient fits i128");
        propamm_core::curve_band_value(
            abs_before,
            abs_after,
            trade_step,
            propamm_core::DivisorPair { first, second },
            threshold,
            propamm_core::CurveBand {
                coefficient: propamm_core::Fp48::new(coefficient),
                low_edge: -2_000_000,
                high_edge: 2_000_000,
                mode: input.mode,
                _pad: [0; 7],
            },
        )
    }

    fn compare_curve(
        label: &str,
        reference: Result<BigInt, ReferenceError>,
        core: Result<propamm_core::Fp48, propamm_core::CoreError>,
    ) {
        match (reference, core) {
            (Ok(reference_value), Ok(core_value)) => {
                assert_eq!(BigInt::from(core_value.raw()), reference_value, "{label}");
            }
            (Err(ReferenceError::InvalidMode), Err(propamm_core::CoreError::InvalidMode))
            | (
                Err(ReferenceError::NonPositiveDivisor),
                Err(propamm_core::CoreError::NonPositiveDivisor),
            )
            | (Err(ReferenceError::ZeroCurveStep), Err(propamm_core::CoreError::ZeroCurveStep))
            | (Err(ReferenceError::OutOfRange), Err(propamm_core::CoreError::OutOfRange))
            | (Err(ReferenceError::DivisionByZero), Err(propamm_core::CoreError::DivisionByZero))
            | (
                Err(ReferenceError::NegativeSquareRoot),
                Err(propamm_core::CoreError::NegativeSquareRoot),
            )
            | (Err(ReferenceError::Overflow), Err(propamm_core::CoreError::Overflow)) => {}
            (Ok(reference_value), Err(propamm_core::CoreError::Overflow))
            | (Ok(reference_value), Err(propamm_core::CoreError::OutOfRange)) => {
                assert!(
                    !fits_i128(&reference_value),
                    "{label} failed in core but reference={reference_value}"
                );
            }
            (reference_result, core_result) => {
                panic!("{label} mismatch: reference={reference_result:?} core={core_result:?}");
            }
        }
    }

    fn sample_oracle_band(
        mode: u8,
        coefficient: i128,
        subtraction: i128,
        addition: i128,
    ) -> propamm_core::OracleBand {
        propamm_core::OracleBand {
            coefficient: propamm_core::Fp48::new(coefficient),
            subtraction: propamm_core::Fp48::new(subtraction),
            addition: propamm_core::Fp48::new(addition),
            low_bound: 0,
            high_bound: 3_000_000,
            mode,
            _pad: [0; 7],
        }
    }

    fn compare_oracle_value(
        label: &str,
        reference: Result<BigInt, ReferenceError>,
        core: Result<propamm_core::Fp48, propamm_core::CoreError>,
        subtraction: i128,
        trade_step: i64,
        divisor_first: i64,
        divisor_second: i64,
    ) {
        match (reference, core) {
            (Ok(reference_value), Ok(core_value)) => {
                assert_eq!(BigInt::from(core_value.raw()), reference_value, "{label}");
            }
            (Err(ReferenceError::InvalidMode), Err(propamm_core::CoreError::InvalidMode))
            | (
                Err(ReferenceError::NegativeSquareRoot),
                Err(propamm_core::CoreError::NegativeSquareRoot),
            )
            | (
                Err(ReferenceError::NonPositiveDivisor),
                Err(propamm_core::CoreError::NonPositiveDivisor),
            )
            | (
                Err(ReferenceError::NegativeRemainder),
                Err(propamm_core::CoreError::NegativeRemainder),
            )
            | (Err(ReferenceError::DivisionByZero), Err(propamm_core::CoreError::DivisionByZero))
            | (Err(ReferenceError::Overflow), Err(propamm_core::CoreError::Overflow)) => {}
            (Ok(reference_value), Err(propamm_core::CoreError::Overflow))
            | (Ok(reference_value), Err(propamm_core::CoreError::OutOfRange)) => {
                let remainder_overflows = divisor_first > 0 && divisor_second > 0 && {
                    let divisor = BigInt::from(divisor_first) * BigInt::from(divisor_second);
                    let quotient = trunc_div(BigInt::from(trade_step) << FP48_BITS, divisor).ok();
                    match quotient {
                        Some(q) => {
                            let remainder = q - BigInt::from(subtraction);
                            !fits_i128(&remainder)
                        }
                        None => true,
                    }
                };
                assert!(
                    !fits_i128(&reference_value) || remainder_overflows,
                    "{label} failed in core but reference={reference_value}"
                );
            }
            (reference_result, core_result) => {
                panic!("{label} mismatch: reference={reference_result:?} core={core_result:?}");
            }
        }
    }

    #[test]
    fn reference_curve_value_matches_section10_intermediates() {
        let unit = fp48(1);
        let half = BigInt::from(1i64 << 33);
        assert_eq!(
            curve_band_value(CurveBandValueInput {
                abs_before: BigInt::from(4_000_000),
                abs_after: BigInt::from(5_000_000),
                trade_step: BigInt::from(1_000_000),
                divisor_first: half.clone(),
                divisor_second: half.clone(),
                threshold: BigInt::from(1_000_000),
                mode: 3,
                coefficient: unit.clone(),
            })
            .unwrap(),
            BigInt::from(2_147_483_648_000_000i128)
        );
        assert_eq!(
            curve_band_value(CurveBandValueInput {
                abs_before: BigInt::from(5_000_000),
                abs_after: BigInt::from(4_000_763),
                trade_step: BigInt::from(999_237),
                divisor_first: half.clone(),
                divisor_second: half.clone(),
                threshold: BigInt::from(1_000_000),
                mode: 3,
                coefficient: unit.clone(),
            })
            .unwrap(),
            BigInt::from(-2_147_483_648_000_000i128)
        );
        assert_eq!(
            curve_band_value(CurveBandValueInput {
                abs_before: BigInt::from(4_000_000),
                abs_after: BigInt::from(5_000_000),
                trade_step: BigInt::from(0),
                divisor_first: half.clone(),
                divisor_second: half.clone(),
                threshold: BigInt::from(1_000_000),
                mode: 3,
                coefficient: unit.clone(),
            }),
            Err(ReferenceError::ZeroCurveStep)
        );
        assert_eq!(
            curve_band_value(CurveBandValueInput {
                abs_before: BigInt::from(4_000_000),
                abs_after: BigInt::from(5_000_000),
                trade_step: BigInt::from(1_000_000),
                divisor_first: BigInt::from(0),
                divisor_second: BigInt::from(1),
                threshold: BigInt::from(0),
                mode: 3,
                coefficient: unit.clone(),
            }),
            Err(ReferenceError::NonPositiveDivisor)
        );
        assert_eq!(
            curve_band_value(CurveBandValueInput {
                abs_before: BigInt::from(0),
                abs_after: BigInt::from(1_000_000),
                trade_step: BigInt::from(1_000_000),
                divisor_first: half.clone(),
                divisor_second: half,
                threshold: BigInt::from(0),
                mode: 1,
                coefficient: unit,
            })
            .unwrap(),
            fp48(1)
        );
    }

    #[test]
    fn reference_oracle_band_value_matches_spec_vectors() {
        let half = 1i64 << 33;
        assert_eq!(
            oracle_band_value(1_000_000, half, half, 0, fp48(1), 0, 0).unwrap(),
            BigInt::from(16_777_216i128)
        );
        assert_eq!(
            oracle_band_value(999_237, half, half, 0, fp48(1), 0, 0).unwrap(),
            BigInt::from(16_777_216i128)
        );
        assert_eq!(
            oracle_band_value(1_000_000, 1, 1, 0, fp48(1), 0, 0).unwrap(),
            BigInt::from(281_474_976_710_656_000i128)
        );
        assert_eq!(
            oracle_band_value(1_000_000, 0, 1, 0, fp48(1), 0, 0),
            Err(ReferenceError::NonPositiveDivisor)
        );
        assert_eq!(
            oracle_band_value(1_000_000, 1, 1, 0, fp48(1), fp48(1_000_000) + 1, 0),
            Err(ReferenceError::NegativeRemainder)
        );

        // Mode 1, remainder 2^48 + 1, coefficient 3: last multiply drops a
        // remainder, so the positive addend rounds from 3 up to 4.
        assert_eq!(
            oracle_band_value(1, 1, 1, 1, 3, -1, 0).unwrap(),
            BigInt::from(4)
        );
    }

    #[test]
    fn differential_curve_value_vs_reference() {
        let cases = [
            (
                4_000_000u64,
                5_000_000u64,
                1_000_000u64,
                1i64,
                1i64,
                1_000_000u64,
            ),
            (5_000_000, 4_091_570, 908_430, 1, 1, 1_000_000),
            (4_000_000, 5_000_000, 1_000_000, 1, 1, 0),
            (4_000_000, 5_000_000, 1_000_000, 2, 3, 0),
            (8_000_000, 10_000_000, 2_000_000, 2, 2, 0),
            (1_000_000, 5_000_000, 1_000_000, 1, 1, 1_000_000),
            (
                1_000_000,
                2_000_000,
                1_000_000,
                1i64 << 33,
                1i64 << 33,
                1_000_000,
            ),
            (
                1u64 << 63,
                (1u64 << 63) + (1u64 << 50),
                1u64 << 50,
                1i64 << 50,
                1i64 << 50,
                1u64 << 40,
            ),
            (4_000_000, 1_000_000, 1_000_000, 1, 1, 1_000_000),
            (4_000_000, 5_000_000, 0, 1, 1, 1_000_000),
            (0, 5_000_000, 1_000_000, 1, 1, 0),
            (4_000_000, 5_000_000, 1_000_000, 0, 1, 0),
            (4_000_000, 5_000_000, 1_000_000, 1, -2, 0),
            (1u64 << 40, (1u64 << 40) + 1, 1, 1, 1, 0),
            (2_000_000, 2_500_000, 500_000, 1, 1, 100),
            (100, 250, 50, 1, 1, 0),
            (50, 80, 10, 7, 11, 5),
        ];
        let coefficients = [0i128, 1i128 << 48, (1i128 << 48) + 1, 2 * (1i128 << 48)];
        let mut i = 0usize;
        while i < cases.len() {
            let (abs_before, abs_after, trade_step, first, second, threshold) = cases[i];
            let mut mode = 0u8;
            while mode <= 4 {
                let mut c = 0usize;
                while c < coefficients.len() {
                    let coefficient = coefficients[c];
                    let input = CurveBandValueInput {
                        abs_before: BigInt::from(abs_before),
                        abs_after: BigInt::from(abs_after),
                        trade_step: BigInt::from(trade_step),
                        divisor_first: BigInt::from(first),
                        divisor_second: BigInt::from(second),
                        threshold: BigInt::from(threshold),
                        mode,
                        coefficient: BigInt::from(coefficient),
                    };
                    compare_curve(
                        &format!(
                            "curve_band_value({abs_before}, {abs_after}, {trade_step}, {first}, {second}, {threshold}, {mode}, {coefficient})"
                        ),
                        curve_band_value(input.clone()),
                        core_curve_band_value(&input),
                    );
                    c += 1;
                }
                mode += 1;
            }
            i += 1;
        }
    }

    #[test]
    fn differential_oracle_band_value_vs_reference() {
        let steps = [0i64, 1, 2, 3, 12, 1_000_000, 908_430];
        let halves = [
            (1i64, 1i64),
            (2, 3),
            (1, 7),
            (0, 1),
            (1, 0),
            (-1, 1),
            (1, -4),
        ];
        let coefficients = [0i128, 3, 1i128 << 48, 2 * (1i128 << 48)];
        let subtractions = [0i128, -1, 1, 1i128 << 48, (1_000_000 * (1i128 << 48)) + 1];
        let additions = [0i128, 7, -3];
        let mut s = 0usize;
        while s < steps.len() {
            let mut h = 0usize;
            while h < halves.len() {
                let mut mode = 0u8;
                while mode <= 4 {
                    let mut c = 0usize;
                    while c < coefficients.len() {
                        let mut sub = 0usize;
                        while sub < subtractions.len() {
                            let mut a = 0usize;
                            while a < additions.len() {
                                let trade_step = steps[s];
                                let first = halves[h].0;
                                let second = halves[h].1;
                                let coefficient = coefficients[c];
                                let subtraction = subtractions[sub];
                                let addition = additions[a];
                                let band =
                                    sample_oracle_band(mode, coefficient, subtraction, addition);
                                let divisors = propamm_core::DivisorPair { first, second };
                                compare_oracle_value(
                                    &format!(
                                        "oracle_band_value({trade_step}, ({first},{second}), mode={mode}, coeff={coefficient}, sub={subtraction}, add={addition})"
                                    ),
                                    oracle_band_value(
                                        trade_step,
                                        first,
                                        second,
                                        mode,
                                        coefficient,
                                        subtraction,
                                        addition,
                                    ),
                                    propamm_core::oracle_band_value(
                                        trade_step, &divisors, &band,
                                    ),
                                    subtraction,
                                    trade_step,
                                    first,
                                    second,
                                );
                                a += 1;
                            }
                            sub += 1;
                        }
                        c += 1;
                    }
                    mode += 1;
                }
                h += 1;
            }
            s += 1;
        }
    }

    fn core_curve_band(band: propamm_core::CurveBand) -> ReferenceCurveBand {
        ReferenceCurveBand {
            coefficient: BigInt::from(band.coefficient.raw()),
            low_edge: band.low_edge,
            high_edge: band.high_edge,
            mode: band.mode,
        }
    }

    fn core_oracle_band(band: propamm_core::OracleBand) -> ReferenceOracleBand {
        ReferenceOracleBand {
            coefficient: BigInt::from(band.coefficient.raw()),
            subtraction: BigInt::from(band.subtraction.raw()),
            low_bound: band.low_bound,
            high_bound: band.high_bound,
            mode: band.mode,
        }
    }

    fn core_ladder_pair(pair: propamm_core::LadderPair) -> ReferenceLadderPair {
        ReferenceLadderPair {
            key: pair.key,
            value: pair.value,
        }
    }

    fn core_error_to_reference(err: propamm_core::CoreError) -> ReferenceError {
        match err {
            propamm_core::CoreError::InvalidMode => ReferenceError::InvalidMode,
            propamm_core::CoreError::InvalidLadder => ReferenceError::InvalidLadder,
            propamm_core::CoreError::InvalidCurveBands => ReferenceError::InvalidCurveBands,
            propamm_core::CoreError::InvalidOracleBands => ReferenceError::InvalidOracleBands,
            propamm_core::CoreError::OracleSanity => ReferenceError::OracleSanity,
            propamm_core::CoreError::CurveCheckFailed => ReferenceError::CurveCheckFailed,
            propamm_core::CoreError::BoundFitFailed => ReferenceError::BoundFitFailed,
            propamm_core::CoreError::NegativeInventoryMark => ReferenceError::NegativeInventoryMark,
            propamm_core::CoreError::NonPositiveDivisor => ReferenceError::NonPositiveDivisor,
            propamm_core::CoreError::NonPositivePrice => ReferenceError::NonPositivePrice,
            propamm_core::CoreError::ZeroCurveStep => ReferenceError::ZeroCurveStep,
            propamm_core::CoreError::NegativeRemainder => ReferenceError::NegativeRemainder,
            propamm_core::CoreError::OutOfRange => ReferenceError::OutOfRange,
            propamm_core::CoreError::Overflow => ReferenceError::Overflow,
            propamm_core::CoreError::DivisionByZero => ReferenceError::DivisionByZero,
            propamm_core::CoreError::NegativeSquareRoot => ReferenceError::NegativeSquareRoot,
            other => panic!("unexpected core error {other:?}"),
        }
    }

    fn compare_accept(
        label: &str,
        reference: Result<(), ReferenceError>,
        core: Result<(), propamm_core::CoreError>,
    ) {
        match (reference, core) {
            (Ok(()), Ok(())) => {}
            (Err(reference_err), Err(core_err)) => {
                assert_eq!(
                    core_error_to_reference(core_err),
                    reference_err,
                    "{label} error mismatch"
                );
            }
            (reference_result, core_result) => {
                panic!("{label} mismatch: reference={reference_result:?} core={core_result:?}");
            }
        }
    }

    fn sample_curve_band(low: i64, high: i64, mode: u8) -> propamm_core::CurveBand {
        propamm_core::CurveBand {
            coefficient: propamm_core::Fp48::new(1i128 << 48),
            low_edge: low,
            high_edge: high,
            mode,
            _pad: [0; 7],
        }
    }

    fn sample_acceptance_oracle_band(
        low: u64,
        high: u64,
        subtraction: i128,
    ) -> propamm_core::OracleBand {
        propamm_core::OracleBand {
            coefficient: propamm_core::Fp48::new(1i128 << 48),
            subtraction: propamm_core::Fp48::new(subtraction),
            addition: propamm_core::Fp48::ZERO,
            low_bound: low,
            high_bound: high,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn sample_curve(mode: u8) -> [propamm_core::CurveBand; 3] {
        [
            sample_curve_band(-2_000_000, -1, mode),
            sample_curve_band(0, 1_000_000, mode),
            sample_curve_band(1_000_001, 2_000_000, mode),
        ]
    }

    fn sample_oracle() -> [propamm_core::OracleBand; 3] {
        [
            sample_acceptance_oracle_band(0, 1_000_000, 0),
            sample_acceptance_oracle_band(1_000_000, 2_000_000, 0),
            sample_acceptance_oracle_band(2_000_000, 3_000_000, 0),
        ]
    }

    fn sample_ladder() -> [propamm_core::LadderPair; 10] {
        let mut ladder = [propamm_core::LadderPair { key: 0, value: 0 }; 10];
        let mut index = 0usize;
        while index < 10 {
            ladder[index] = propamm_core::LadderPair {
                key: (index as u64) * 5_000,
                value: index as i64,
            };
            index += 1;
        }
        ladder
    }

    fn to_reference_curve(bands: [propamm_core::CurveBand; 3]) -> [ReferenceCurveBand; 3] {
        [
            core_curve_band(bands[0]),
            core_curve_band(bands[1]),
            core_curve_band(bands[2]),
        ]
    }

    fn to_reference_oracle(bands: [propamm_core::OracleBand; 3]) -> [ReferenceOracleBand; 3] {
        [
            core_oracle_band(bands[0]),
            core_oracle_band(bands[1]),
            core_oracle_band(bands[2]),
        ]
    }

    fn to_reference_ladder(ladder: [propamm_core::LadderPair; 10]) -> [ReferenceLadderPair; 10] {
        [
            core_ladder_pair(ladder[0]),
            core_ladder_pair(ladder[1]),
            core_ladder_pair(ladder[2]),
            core_ladder_pair(ladder[3]),
            core_ladder_pair(ladder[4]),
            core_ladder_pair(ladder[5]),
            core_ladder_pair(ladder[6]),
            core_ladder_pair(ladder[7]),
            core_ladder_pair(ladder[8]),
            core_ladder_pair(ladder[9]),
        ]
    }

    #[test]
    fn differential_acceptance_vs_reference() {
        let ladders = [
            sample_ladder(),
            {
                let mut ladder = sample_ladder();
                ladder[1].key = ladder[0].key;
                ladder
            },
            {
                let mut ladder = sample_ladder();
                ladder[2].value = 0;
                ladder
            },
            {
                let mut ladder = sample_ladder();
                ladder[9].key = 50_001;
                ladder
            },
        ];
        let mut l = 0usize;
        while l < ladders.len() {
            compare_accept(
                &format!("ladder[{l}]"),
                accept_ladder(&to_reference_ladder(ladders[l])),
                propamm_core::accept_ladder(&ladders[l]),
            );
            l += 1;
        }

        let curves = [
            sample_curve(1),
            {
                let mut bands = sample_curve(1);
                bands[2].high_edge = 1_999_999;
                bands
            },
            {
                let mut bands = sample_curve(1);
                bands[1].low_edge = 1;
                bands
            },
            sample_curve(4),
            [
                sample_curve_band(-100, 0, 1),
                sample_curve_band(0, 50, 1),
                sample_curve_band(50, 100, 1),
            ],
        ];
        let mut c = 0usize;
        while c < curves.len() {
            compare_accept(
                &format!("curve[{c}]"),
                accept_curve_bands(&to_reference_curve(curves[c])),
                propamm_core::accept_curve_bands(&curves[c]),
            );
            let mut band = 0usize;
            while band < 3 {
                let mut side_index = 0usize;
                while side_index < 2 {
                    let (core_side, reference_side) = if side_index == 0 {
                        (
                            propamm_core::CurveProbeSide::Low,
                            ReferenceCurveProbeSide::Low,
                        )
                    } else {
                        (
                            propamm_core::CurveProbeSide::High,
                            ReferenceCurveProbeSide::High,
                        )
                    };
                    match (
                        curve_band_probe(&to_reference_curve(curves[c]), band, reference_side),
                        propamm_core::curve_band_probe(curves[c], band, core_side),
                    ) {
                        (Ok(reference_selected), Ok(core_selected)) => {
                            assert_eq!(
                                core_selected, reference_selected,
                                "probe curve[{c}] band {band} side {side_index}"
                            );
                        }
                        (reference_result, core_result) => {
                            panic!(
                                "probe curve[{c}] band {band} mismatch: reference={reference_result:?} core={core_result:?}"
                            );
                        }
                    }
                    side_index += 1;
                }
                band += 1;
            }
            c += 1;
        }

        let oracles = [
            sample_oracle(),
            {
                let mut bands = sample_oracle();
                bands[0].subtraction = propamm_core::Fp48::new(1i128 << 48);
                bands
            },
            {
                let mut bands = sample_oracle();
                bands[0].subtraction = propamm_core::Fp48::new(-(1i128 << 48));
                bands
            },
            {
                let mut bands = sample_oracle();
                bands[1].low_bound = bands[0].high_bound - 1;
                bands
            },
        ];
        let mut o = 0usize;
        while o < oracles.len() {
            compare_accept(
                &format!("oracle[{o}]"),
                accept_oracle_bands(&to_reference_oracle(oracles[o])),
                propamm_core::accept_oracle_bands(&oracles[o]),
            );
            o += 1;
        }

        let packed_cases = [
            (0i128, 0u64),
            (5i128 << 48, 5),
            (6i128 << 48, 5),
            (-(1i128 << 48), 5),
            ((1i128 << 48) - 1, 0),
        ];
        let mut p = 0usize;
        while p < packed_cases.len() {
            let (subtraction, low_bound) = packed_cases[p];
            compare_accept(
                &format!("packed[{p}]"),
                oracle_packed_subtraction_sane(BigInt::from(subtraction), low_bound),
                propamm_core::oracle_packed_subtraction_sane(
                    propamm_core::Fp48::new(subtraction),
                    low_bound,
                ),
            );
            p += 1;
        }

        let vault_cases = [
            (1u64, 0u64, false, 0i128, 0i128),
            (1, 1, false, 0, 2i128 << 48),
            (1, 1, false, 2i128 << 48, 0),
            (u64::MAX, 1, true, 0, 2i128 << 48),
        ];
        let mut v = 0usize;
        while v < vault_cases.len() {
            let (vault_a, vault_b, live_phase, published, live) = vault_cases[v];
            let vaults = propamm_core::VaultBalances { vault_a, vault_b };
            let (core_phase_value, reference_phase) = if live_phase {
                (
                    propamm_core::PoolPhase::LiveQuotes,
                    ReferencePhase::LiveQuotes,
                )
            } else {
                (propamm_core::PoolPhase::Created, ReferencePhase::Created)
            };
            compare_accept(
                &format!("bound_fit[{v}]"),
                bound_fit(
                    ReferenceVaultBalances { vault_a, vault_b },
                    reference_phase,
                    BigInt::from(published),
                    BigInt::from(live),
                ),
                propamm_core::bound_fit(
                    vaults,
                    core_phase_value,
                    propamm_core::Fp48::new(published),
                    propamm_core::Fp48::new(live),
                ),
            );
            v += 1;
        }

        let curve = sample_curve(2);
        let oracle = sample_oracle();
        let reference_curve = to_reference_curve(curve);
        let reference_oracle = to_reference_oracle(oracle);
        let without_vaults_core = propamm_core::CurveCheckInput {
            curve_bands: &curve,
            oracle_bands: &oracle,
            vaults: None,
            published_price: propamm_core::Fp48::new(2i128 << 48),
            live_price: propamm_core::Fp48::ZERO,
            phase: propamm_core::PoolPhase::Created,
            inventory_mark: 0,
            divisors: propamm_core::DivisorPair {
                first: 1,
                second: 1,
            },
        };
        let without_vaults_reference = ReferenceCurveCheckInput {
            curve_bands: &reference_curve,
            oracle_bands: &reference_oracle,
            vaults: None,
            published_price: BigInt::from(2i128 << 48),
            live_price: BigInt::from(0),
            phase: ReferencePhase::Created,
            inventory_mark: 0,
            divisors: ReferenceDivisorPair {
                first: 1,
                second: 1,
            },
        };
        compare_accept(
            "curve_check_mode2_without_vaults",
            curve_check(&without_vaults_reference),
            propamm_core::curve_check(&without_vaults_core),
        );

        let with_vaults = propamm_core::VaultBalances {
            vault_a: 20_000_000,
            vault_b: 5_000_000,
        };
        let with_vaults_core = propamm_core::CurveCheckInput {
            curve_bands: &curve,
            oracle_bands: &oracle,
            vaults: Some(with_vaults),
            published_price: propamm_core::Fp48::new(2i128 << 48),
            live_price: propamm_core::Fp48::ZERO,
            phase: propamm_core::PoolPhase::Created,
            inventory_mark: 1_000_000,
            divisors: propamm_core::DivisorPair {
                first: 1,
                second: 1,
            },
        };
        let with_vaults_reference = ReferenceCurveCheckInput {
            curve_bands: &reference_curve,
            oracle_bands: &reference_oracle,
            vaults: Some(ReferenceVaultBalances {
                vault_a: 20_000_000,
                vault_b: 5_000_000,
            }),
            published_price: BigInt::from(2i128 << 48),
            live_price: BigInt::from(0),
            phase: ReferencePhase::Created,
            inventory_mark: 1_000_000,
            divisors: ReferenceDivisorPair {
                first: 1,
                second: 1,
            },
        };
        compare_accept(
            "curve_check_mode2_with_vaults",
            curve_check(&with_vaults_reference),
            propamm_core::curve_check(&with_vaults_core),
        );

        let ladder = sample_ladder();
        let setup_curve = sample_curve(1);
        let setup_core = propamm_core::AcceptanceInput {
            curve_bands: &setup_curve,
            oracle_bands: &oracle,
            ladder: &ladder,
            vaults: Some(with_vaults),
            published_price: propamm_core::Fp48::new(2i128 << 48),
            live_price: propamm_core::Fp48::ZERO,
            phase: propamm_core::PoolPhase::Created,
            inventory_mark: 0,
            divisors: propamm_core::DivisorPair {
                first: 1,
                second: 1,
            },
        };
        let reference_setup_curve = to_reference_curve(setup_curve);
        let reference_ladder = to_reference_ladder(ladder);
        let setup_reference = ReferenceAcceptanceInput {
            curve_bands: &reference_setup_curve,
            oracle_bands: &reference_oracle,
            ladder: &reference_ladder,
            vaults: Some(ReferenceVaultBalances {
                vault_a: 20_000_000,
                vault_b: 5_000_000,
            }),
            published_price: BigInt::from(2i128 << 48),
            live_price: BigInt::from(0),
            phase: ReferencePhase::Created,
            inventory_mark: 0,
            divisors: ReferenceDivisorPair {
                first: 1,
                second: 1,
            },
        };
        compare_accept(
            "accept_setup",
            accept_setup(&setup_reference),
            propamm_core::accept_setup(&setup_core),
        );
    }

    #[test]
    fn charon_extracts_fp48() {
        let root = workspace_root();
        let llbc = root.join("verification/llbc/propamm_core.llbc");
        let generated = root.join("verification/Generated/PropammCore.lean");
        let extract = root.join("scripts/extract_aeneas_spike.sh");

        let charon_on_path = match Command::new("sh")
            .args(["-c", "command -v charon >/dev/null 2>&1"])
            .status()
        {
            Ok(status) => status.success(),
            Err(_) => false,
        };

        if charon_on_path {
            let status = Command::new("bash")
                .arg(&extract)
                .current_dir(&root)
                .status()
                .expect("run extract_aeneas_spike.sh");
            assert!(status.success(), "Charon/Aeneas extraction failed");
        }

        let llbc_text = std::fs::read_to_string(&llbc).expect("read LLBC");
        for symbol in [
            "fp48_from_u64",
            "trunc_shr48",
            "trunc_div",
            "ceil_div",
            "I256",
            "isqrt",
            "sqrt_adjust",
            "apply_mode",
            "oracle_mode",
            "mode_scale",
            "curve_band_value",
            "oracle_band_value",
            "quote_pipeline",
            "finish_search",
            "accept_setup",
            "accept_ladder",
            "curve_check",
            "bound_fit",
            "curve_band_probe",
        ] {
            assert!(
                llbc_text.contains(symbol),
                "LLBC is missing extracted symbol {symbol}"
            );
        }

        let generated_text = std::fs::read_to_string(&generated).expect("read generated Lean");
        for symbol in [
            "fp48_from_u64",
            "trunc_shr48",
            "trunc_div",
            "ceil_div",
            "I256",
            "isqrt",
            "sqrt_adjust",
            "apply_mode",
            "oracle_mode",
            "mode_scale",
            "curve_band_value",
            "oracle_band_value",
            "quote_pipeline",
            "finish_search",
            "accept_setup",
            "accept_ladder",
            "curve_check",
            "bound_fit",
            "curve_band_probe",
        ] {
            assert!(
                generated_text.contains(symbol),
                "generated Lean is missing {symbol}"
            );
        }
    }

    #[test]
    fn reference_not_in_program_binary() {
        for crate_dir in ["core", "program"] {
            let manifest = manifest_text(crate_dir);
            assert!(
                !manifest.contains("reference"),
                "{crate_dir} Cargo.toml must not depend on reference"
            );
        }

        for package in ["core", "program"] {
            let tree = cargo_tree(package);
            assert!(
                !tree.contains("reference"),
                "{package} dependency tree must not include reference:\n{tree}"
            );
        }
    }

    fn zero_curve_band() -> propamm_core::CurveBand {
        propamm_core::CurveBand {
            coefficient: propamm_core::Fp48::ZERO,
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn zero_oracle_band() -> propamm_core::OracleBand {
        propamm_core::OracleBand {
            coefficient: propamm_core::Fp48::ZERO,
            subtraction: propamm_core::Fp48::ZERO,
            addition: propamm_core::Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn rising_zero_ladder() -> [propamm_core::LadderPair; 10] {
        let mut ladder = [propamm_core::LadderPair { key: 0, value: 0 }; 10];
        let mut index = 0usize;
        while index < 10 {
            ladder[index] = propamm_core::LadderPair {
                key: index as u64,
                value: 0,
            };
            index += 1;
        }
        ladder
    }

    fn to_reference_input(input: &propamm_core::QuoteInput<'_>) -> ReferenceQuoteInput {
        let mut curve_bands = [
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
        ];
        let mut oracle_bands = [
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
        ];
        let mut ladder = [(0u64, 0i64); 10];
        let mut index = 0usize;
        while index < 3 {
            let curve = input.pool.curve_bands[index];
            curve_bands[index] = crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(curve.coefficient.raw()),
                low_edge: curve.low_edge,
                high_edge: curve.high_edge,
                mode: curve.mode,
            };
            let oracle = input.pool.oracle_bands[index];
            oracle_bands[index] = crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(oracle.coefficient.raw()),
                subtraction: BigInt::from(oracle.subtraction.raw()),
                addition: BigInt::from(oracle.addition.raw()),
                low_bound: oracle.low_bound,
                high_bound: oracle.high_bound,
                mode: oracle.mode,
            };
            index += 1;
        }
        index = 0;
        while index < 10 {
            ladder[index] = (input.ladder[index].key, input.ladder[index].value);
            index += 1;
        }
        let direction = match input.direction {
            propamm_core::Direction::Zero => 0,
            propamm_core::Direction::One => 1,
        };
        let rules_result = match input.rules_result {
            propamm_core::OptionalRulesResult::Absent => None,
            propamm_core::OptionalRulesResult::Present(amount) => Some(amount),
        };
        ReferenceQuoteInput {
            amount_in: input.amount_in,
            direction,
            vault_a: input.vault_a,
            vault_b: input.vault_b,
            phase: input.pool.phase.as_u64(),
            published_price: BigInt::from(input.pool.published_price.raw()),
            live_price: BigInt::from(input.pool.live_price.raw()),
            inventory_mark: input.pool.inventory_mark,
            curve_threshold: input.pool.curve_threshold,
            curve_bands,
            oracle_bands,
            divisor_first: input.pool.divisors.first,
            divisor_second: input.pool.divisors.second,
            base_addend: input.pool.base_addend,
            scale_coefficient: input.pool.scale_coefficient,
            late_scale: input.pool.late_scale,
            quote_divisor: input.pool.quote_divisor,
            direction_scale_0: input.pool.direction_scale_0,
            direction_scale_1: input.pool.direction_scale_1,
            ladder,
            table_adjust: BigInt::from(input.table_adjust.raw()),
            program_header_scan_hit: input.program_header_scan_hit,
            side_pair: BigInt::from(input.side_pair.raw()),
            pair_flag: input.pair_flag,
            quote_age: input.quote_age,
            trailing_scale: input.trailing_scale,
            liquidity_scale: input.liquidity_scale,
            rules_result,
        }
    }

    fn compare_pipeline(
        label: &str,
        reference: Result<BigInt, ReferenceError>,
        core: Result<propamm_core::QuoteOutput, propamm_core::CoreError>,
    ) {
        match (reference, core) {
            (Ok(reference_out), Ok(core_out)) => {
                assert_eq!(
                    BigInt::from(core_out.amount_out),
                    reference_out,
                    "{label} output mismatch"
                );
            }
            (Err(_), Err(_)) => {}
            (Ok(reference_out), Err(core_err)) => {
                panic!("{label}: reference succeeded with {reference_out} but core failed: {core_err:?}");
            }
            (Err(reference_err), Ok(core_out)) => {
                panic!(
                    "{label}: core succeeded with {} but reference failed: {reference_err:?}",
                    core_out.amount_out
                );
            }
        }
    }

    fn sample_pipeline_input<'a>(
        ladder: &'a [propamm_core::LadderPair; 10],
        direction: propamm_core::Direction,
        amount_in: u64,
        vault_a: u64,
        vault_b: u64,
    ) -> propamm_core::QuoteInput<'a> {
        propamm_core::QuoteInput {
            amount_in,
            direction,
            vault_a,
            vault_b,
            pool: propamm_core::QuotePoolFields {
                phase: propamm_core::PoolPhase::Created,
                published_price: propamm_core::Fp48::new(2 * (1i128 << 48)),
                live_price: propamm_core::Fp48::ZERO,
                inventory_mark: 0,
                curve_threshold: 0,
                curve_bands: [zero_curve_band(); 3],
                oracle_bands: [zero_oracle_band(); 3],
                divisors: propamm_core::DivisorPair {
                    first: 1,
                    second: 1,
                },
                base_addend: 0,
                scale_coefficient: 1_000,
                late_scale: 0,
                quote_divisor: 0,
                direction_scale_0: 0,
                direction_scale_1: 0,
            },
            ladder,
            table_adjust: propamm_core::Fp48::ZERO,
            program_header_scan_hit: false,
            side_pair: propamm_core::Fp48::ZERO,
            pair_flag: false,
            quote_age: 0,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: propamm_core::OptionalRulesResult::Absent,
        }
    }

    #[test]
    fn differential_pipeline_vs_reference() {
        let ladder = rising_zero_ladder();
        let amounts = [1u64, 10, 1_000, 1_000_000];
        let trailing = [0i64, 25, 100];
        let ages = [0u64, 4, 17];
        let scan_hits = [false, true];
        let mut a = 0usize;
        while a < amounts.len() {
            let mut t = 0usize;
            while t < trailing.len() {
                let mut g = 0usize;
                while g < ages.len() {
                    let mut s = 0usize;
                    while s < scan_hits.len() {
                        let mut direction0 = sample_pipeline_input(
                            &ladder,
                            propamm_core::Direction::Zero,
                            amounts[a],
                            20_000_000,
                            5_000_000,
                        );
                        direction0.trailing_scale = trailing[t];
                        direction0.quote_age = ages[g];
                        direction0.program_header_scan_hit = scan_hits[s];
                        direction0.pool.base_addend = 7;
                        compare_pipeline(
                            &format!(
                                "dir0 amount={} trailing={} age={} scan={}",
                                amounts[a], trailing[t], ages[g], scan_hits[s]
                            ),
                            quote_pipeline(&to_reference_input(&direction0)),
                            propamm_core::quote_pipeline(&direction0),
                        );

                        let mut direction1 = sample_pipeline_input(
                            &ladder,
                            propamm_core::Direction::One,
                            amounts[a].saturating_mul(2),
                            10_000_000,
                            5_000_000,
                        );
                        direction1.trailing_scale = trailing[t];
                        direction1.quote_age = ages[g];
                        direction1.program_header_scan_hit = scan_hits[s];
                        direction1.pool.base_addend = 7;
                        compare_pipeline(
                            &format!(
                                "dir1 amount={} trailing={} age={} scan={}",
                                amounts[a], trailing[t], ages[g], scan_hits[s]
                            ),
                            quote_pipeline(&to_reference_input(&direction1)),
                            propamm_core::quote_pipeline(&direction1),
                        );
                        s += 1;
                    }
                    g += 1;
                }
                t += 1;
            }
            a += 1;
        }

        let mut live = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        live.pool.phase = propamm_core::PoolPhase::LiveQuotes;
        live.pool.live_price = propamm_core::Fp48::new(2 * (1i128 << 48));
        compare_pipeline(
            "live price",
            quote_pipeline(&to_reference_input(&live)),
            propamm_core::quote_pipeline(&live),
        );

        let mut priced_curve = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        priced_curve.pool.inventory_mark = 1_000_000;
        priced_curve.pool.curve_threshold = 1_000_000;
        priced_curve.pool.divisors = propamm_core::DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        };
        let mut band = 0usize;
        while band < 3 {
            priced_curve.pool.curve_bands[band].coefficient = propamm_core::Fp48::new(1i128 << 48);
            priced_curve.pool.curve_bands[band].mode = 3;
            priced_curve.pool.oracle_bands[band].coefficient = propamm_core::Fp48::new(1i128 << 48);
            priced_curve.pool.oracle_bands[band].mode = 0;
            band += 1;
        }
        compare_pipeline(
            "curve and oracle check",
            quote_pipeline(&to_reference_input(&priced_curve)),
            propamm_core::quote_pipeline(&priced_curve),
        );

        let mut missing = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        band = 0;
        while band < 3 {
            missing.pool.curve_bands[band].low_edge = 10_000_000;
            missing.pool.curve_bands[band].high_edge = 20_000_000;
            band += 1;
        }
        compare_pipeline(
            "missing curve band",
            quote_pipeline(&to_reference_input(&missing)),
            propamm_core::quote_pipeline(&missing),
        );

        let mut bad_price = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        bad_price.pool.published_price = propamm_core::Fp48::ZERO;
        compare_pipeline(
            "nonpositive price",
            quote_pipeline(&to_reference_input(&bad_price)),
            propamm_core::quote_pipeline(&bad_price),
        );

        let mut pair = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        pair.pair_flag = true;
        pair.side_pair = propamm_core::Fp48::new(1i128 << 47);
        compare_pipeline(
            "pair multiply",
            quote_pipeline(&to_reference_input(&pair)),
            propamm_core::quote_pipeline(&pair),
        );

        let mut liquidity = sample_pipeline_input(
            &ladder,
            propamm_core::Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        );
        liquidity.liquidity_scale = 1_500;
        liquidity.trailing_scale = 25;
        compare_pipeline(
            "liquidity scale",
            quote_pipeline(&to_reference_input(&liquidity)),
            propamm_core::quote_pipeline(&liquidity),
        );
    }

    fn to_reference_finish_pool(pool: &propamm_core::QuotePoolFields) -> ReferenceFinishPool {
        let mut curve_bands = [
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(0),
                low_edge: 0,
                high_edge: 0,
                mode: 0,
            },
        ];
        let mut oracle_bands = [
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
            crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(0),
                subtraction: BigInt::from(0),
                addition: BigInt::from(0),
                low_bound: 0,
                high_bound: 0,
                mode: 0,
            },
        ];
        let mut index = 0usize;
        while index < 3 {
            let curve = pool.curve_bands[index];
            curve_bands[index] = crate::pipeline::ReferenceCurveBand {
                coefficient: BigInt::from(curve.coefficient.raw()),
                low_edge: curve.low_edge,
                high_edge: curve.high_edge,
                mode: curve.mode,
            };
            let oracle = pool.oracle_bands[index];
            oracle_bands[index] = crate::pipeline::ReferenceOracleBand {
                coefficient: BigInt::from(oracle.coefficient.raw()),
                subtraction: BigInt::from(oracle.subtraction.raw()),
                addition: BigInt::from(oracle.addition.raw()),
                low_bound: oracle.low_bound,
                high_bound: oracle.high_bound,
                mode: oracle.mode,
            };
            index += 1;
        }
        ReferenceFinishPool {
            phase: pool.phase.as_u64(),
            published_price: BigInt::from(pool.published_price.raw()),
            live_price: BigInt::from(pool.live_price.raw()),
            inventory_mark: pool.inventory_mark,
            curve_threshold: pool.curve_threshold,
            curve_bands,
            oracle_bands,
            divisor_first: pool.divisors.first,
            divisor_second: pool.divisors.second,
        }
    }

    fn compare_finish(
        label: &str,
        reference: Result<BigInt, ReferenceError>,
        core: Result<u64, propamm_core::CoreError>,
    ) {
        match (reference, core) {
            (Ok(reference_out), Ok(core_out)) => {
                assert_eq!(
                    BigInt::from(core_out),
                    reference_out,
                    "{label} output mismatch"
                );
            }
            (Err(_), Err(_)) => {}
            (Ok(reference_out), Err(core_err)) => {
                panic!("{label}: reference succeeded with {reference_out} but core failed: {core_err:?}");
            }
            (Err(reference_err), Ok(core_out)) => {
                panic!(
                    "{label}: core succeeded with {core_out} but reference failed: {reference_err:?}"
                );
            }
        }
    }

    fn section10_finish_pool() -> propamm_core::QuotePoolFields {
        let curve = propamm_core::CurveBand {
            coefficient: propamm_core::Fp48::new(1i128 << 48),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        };
        let oracle = propamm_core::OracleBand {
            coefficient: propamm_core::Fp48::new(1i128 << 48),
            subtraction: propamm_core::Fp48::ZERO,
            addition: propamm_core::Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 0,
            _pad: [0; 7],
        };
        propamm_core::QuotePoolFields {
            phase: propamm_core::PoolPhase::Created,
            published_price: propamm_core::Fp48::new(2 * (1i128 << 48)),
            live_price: propamm_core::Fp48::ZERO,
            inventory_mark: 1_000_000,
            curve_threshold: 1_000_000,
            curve_bands: [curve; 3],
            oracle_bands: [oracle; 3],
            divisors: propamm_core::DivisorPair {
                first: 1i64 << 33,
                second: 1i64 << 33,
            },
            base_addend: 0,
            scale_coefficient: 1_000,
            late_scale: 0,
            quote_divisor: 0,
            direction_scale_0: 0,
            direction_scale_1: 0,
        }
    }

    fn run_finish(
        start: u64,
        amount_in: u64,
        direction: propamm_core::Direction,
        vault_a: u64,
        vault_b: u64,
        pool: &propamm_core::QuotePoolFields,
    ) -> (
        Result<BigInt, ReferenceError>,
        Result<u64, propamm_core::CoreError>,
    ) {
        let direction_u8 = match direction {
            propamm_core::Direction::Zero => 0,
            propamm_core::Direction::One => 1,
        };
        (
            finish_search(
                start,
                amount_in,
                direction_u8,
                vault_a,
                vault_b,
                &to_reference_finish_pool(pool),
            ),
            propamm_core::finish_search(start, amount_in, &direction, vault_a, vault_b, pool),
        )
    }

    #[test]
    fn differential_finish_vs_reference() {
        let pool = section10_finish_pool();
        let starts = [1_816_860u64, 1_500_000, 1_000_000, 500_000, 100_000];
        let mut index = 0usize;
        while index < starts.len() {
            let (reference, core) = run_finish(
                starts[index],
                1_000_000,
                propamm_core::Direction::Zero,
                20_000_000,
                5_000_000,
                &pool,
            );
            compare_finish(
                &format!("section10 start={}", starts[index]),
                reference,
                core,
            );
            index += 1;
        }

        let direction1_starts = [908_430u64, 800_000, 500_000];
        index = 0;
        while index < direction1_starts.len() {
            let (reference, core) = run_finish(
                direction1_starts[index],
                2_000_000,
                propamm_core::Direction::One,
                10_000_000,
                5_000_000,
                &pool,
            );
            compare_finish(
                &format!("direction1 start={}", direction1_starts[index]),
                reference,
                core,
            );
            index += 1;
        }

        let mut reduced = section10_finish_pool();
        index = 0;
        while index < 3 {
            reduced.curve_bands[index].coefficient = propamm_core::Fp48::ZERO;
            reduced.oracle_bands[index].coefficient = propamm_core::Fp48::ZERO;
            reduced.oracle_bands[index].addition = propamm_core::Fp48::new(-2_000 * (1i128 << 48));
            reduced.oracle_bands[index].mode = 1;
            index += 1;
        }
        let (reference, core) = run_finish(
            1_816_860,
            1_000_000,
            propamm_core::Direction::Zero,
            20_000_000,
            5_000_000,
            &reduced,
        );
        compare_finish("reduced candidate", reference, core);

        let mut exhausted = section10_finish_pool();
        index = 0;
        while index < 3 {
            exhausted.oracle_bands[index].addition =
                propamm_core::Fp48::new(-2_000 * (1i128 << 48));
            index += 1;
        }
        let (reference, core) = run_finish(
            1_816_860,
            1_000_000,
            propamm_core::Direction::Zero,
            20_000_000,
            5_000_000,
            &exhausted,
        );
        compare_finish("four-step exhaustion", reference, core);

        let mut band_miss = section10_finish_pool();
        index = 0;
        while index < 3 {
            band_miss.oracle_bands[index].low_bound = 1_900_000;
            band_miss.oracle_bands[index].high_bound = 3_000_000;
            index += 1;
        }
        let (reference, core) = run_finish(
            1_816_860,
            1_000_000,
            propamm_core::Direction::Zero,
            20_000_000,
            5_000_000,
            &band_miss,
        );
        compare_finish("reverse band miss", reference, core);

        let mut factor_fail = section10_finish_pool();
        index = 0;
        while index < 3 {
            factor_fail.curve_bands[index].coefficient = propamm_core::Fp48::ZERO;
            factor_fail.oracle_bands[index].coefficient = propamm_core::Fp48::ZERO;
            factor_fail.oracle_bands[index].addition =
                propamm_core::Fp48::new(-20_000 * (1i128 << 48));
            factor_fail.oracle_bands[index].mode = 1;
            index += 1;
        }
        let (reference, core) = run_finish(
            1_816_860,
            1_000_000,
            propamm_core::Direction::Zero,
            20_000_000,
            5_000_000,
            &factor_fail,
        );
        compare_finish("reverse factor <= 0", reference, core);

        let (reference, core) = run_finish(
            20_000_001,
            1_000_000,
            propamm_core::Direction::Zero,
            20_000_000,
            5_000_000,
            &pool,
        );
        compare_finish("candidate above paying vault", reference, core);

        let (reference, core) = run_finish(
            1,
            2,
            propamm_core::Direction::Zero,
            20_000_000,
            u64::MAX,
            &pool,
        );
        compare_finish("vault sum overflow", reference, core);
    }
}
