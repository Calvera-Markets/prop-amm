//! Curve `apply_mode`, oracle mode shaping, and threshold-chain mode scales.
//!
//! Each price band stores a mode from 0 through 3. The mode chooses how the
//! raw curve quotient or oracle remainder is shaped before it enters the
//! quote total. That total is in basis points: a larger total raises the
//! quote factor and lowers the amount the vault pays.
//!
//! Curve mode 0 uses the square-root adjustment. Oracle mode 0 uses the
//! integer square root shifted left 24 bits. Mode scales follow the spec §10
//! table and feed the later threshold chain.

use crate::error::CoreError;
use crate::math::fp48::{trunc_shr48_wide, Fp48, FP48_FRAC_BITS, FP48_ONE};
use crate::math::i256::I256;
use crate::math::sqrt::{isqrt, sqrt_adjust, SQRT_ROOT_SHIFT};

/// `fp48(1.5)`, the mode-2 scale multiplier.
const FP48_ONE_AND_HALF: i128 = FP48_ONE + (FP48_ONE / 2);

/// `fp48(2)`, the mode-3 scale multiplier.
const FP48_TWO: i128 = FP48_ONE * 2;

/// Shape one curve `fp48` quotient by `mode`.
///
/// The selected curve band stores this mode. The quote shapes `q_before` and
/// `q_after` with it before those values enter the curve-value difference.
/// The resulting curve value is added to the running total, so the mode
/// chooses how strongly vault-B movement changes the payout.
///
/// For a positive quotient the four modes grow at different rates:
///
/// - Mode 0 applies the square-root adjustment, so the shaped value grows
///   more slowly than the raw quotient.
/// - Mode 1 returns the quotient unchanged, so the curve stays linear in
///   the raw quotient.
/// - Mode 2 multiplies the quotient by its adjusted square root and drops
///   48 bits toward zero, so the shaped value grows faster than the raw
///   quotient.
/// - Mode 3 multiplies the quotient by itself and drops 48 bits toward
///   zero, so the shaped value grows with the square of the quotient.
///
/// A mode outside `0` through `3` returns [`CoreError::InvalidMode`].
pub fn apply_mode(quotient: Fp48, mode: u8) -> Result<Fp48, CoreError> {
    match mode {
        0 => sqrt_adjust_fp48(quotient),
        1 => Ok(quotient),
        2 => mul_by_adjusted_sqrt(quotient),
        3 => square_fp48(quotient),
        _ => Err(CoreError::InvalidMode),
    }
}

/// Shape one oracle remainder by `mode`, then apply `coefficient` and `addition`.
///
/// The selected oracle band stores this mode. The shaped oracle value is
/// added to the running total, so the mode chooses how strongly trade size
/// changes the payout. Each product drops 48 bits toward zero. The band
/// addition is added last.
///
/// For a positive remainder the four modes grow at different rates:
///
/// - Mode 0 multiplies the coefficient by the integer square root of the
///   remainder shifted left 24 bits, so the oracle value grows more slowly
///   than the remainder.
/// - Mode 1 multiplies the remainder by the coefficient, so the oracle
///   value stays linear in the remainder.
/// - Mode 2 multiplies the coefficient product by that shifted square root,
///   so the oracle value grows faster than the remainder.
/// - Mode 3 squares the remainder, then multiplies by the coefficient, so
///   the oracle value grows with the square of the remainder.
///
/// A mode outside `0` through `3` returns [`CoreError::InvalidMode`].
pub fn oracle_mode(
    remainder: Fp48,
    mode: u8,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<Fp48, CoreError> {
    let shaped = oracle_mode_with_drop(remainder, mode, coefficient, addition)?;
    Ok(shaped.0)
}

/// Shape one oracle remainder and report whether the last mode multiply
/// dropped a remainder.
///
/// The returned flag is true when the last `fp48` product had nonzero low
/// 48 bits. Spec §10 uses that flag to round a positive oracle value up.
pub fn oracle_mode_with_drop(
    remainder: Fp48,
    mode: u8,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<(Fp48, bool), CoreError> {
    match mode {
        0 => oracle_mode_0(remainder, coefficient, addition),
        1 => oracle_mode_1(remainder, coefficient, addition),
        2 => oracle_mode_2(remainder, coefficient, addition),
        3 => oracle_mode_3(remainder, coefficient, addition),
        _ => Err(CoreError::InvalidMode),
    }
}

/// Mode scale used by the curve threshold chain.
///
/// When a raw curve quotient sits above the inventory-mark threshold, the
/// quote keeps the shaped value at the threshold and then extends it with
/// this scale. The scale is the local slope of the same mode, so a trade
/// past the mark keeps the band's chosen growth rate instead of jumping
/// onto the unbounded shaping of the raw quotient.
///
/// - Mode 0 is `1 / (2 * adjusted_sqrt)`, truncating toward zero.
/// - Mode 1 is `fp48(1)`.
/// - Mode 2 is `1.5 * adjusted_sqrt`, dropping 48 bits toward zero.
/// - Mode 3 is `2 * value`, dropping 48 bits toward zero.
///
/// A mode outside `0` through `3` returns [`CoreError::InvalidMode`]. A zero
/// adjusted square root on mode 0 returns [`CoreError::DivisionByZero`].
pub fn mode_scale(value: Fp48, mode: u8) -> Result<Fp48, CoreError> {
    match mode {
        0 => mode_scale_0(value),
        1 => Ok(Fp48::new(FP48_ONE)),
        2 => mode_scale_2(value),
        3 => mode_scale_3(value),
        _ => Err(CoreError::InvalidMode),
    }
}

fn sqrt_adjust_fp48(quotient: Fp48) -> Result<Fp48, CoreError> {
    let adjusted = sqrt_adjust(quotient.raw())?;
    Ok(Fp48::new(adjusted))
}

fn mul_by_adjusted_sqrt(quotient: Fp48) -> Result<Fp48, CoreError> {
    let adjusted = sqrt_adjust_fp48(quotient)?;
    mul_fp48(quotient, adjusted)
}

fn square_fp48(value: Fp48) -> Result<Fp48, CoreError> {
    mul_fp48(value, value)
}

fn oracle_mode_0(
    remainder: Fp48,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<(Fp48, bool), CoreError> {
    let shifted = shifted_sqrt(remainder)?;
    finish_oracle_mode(shifted, coefficient, addition)
}

fn oracle_mode_1(
    remainder: Fp48,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<(Fp48, bool), CoreError> {
    finish_oracle_mode(remainder, coefficient, addition)
}

fn oracle_mode_2(
    remainder: Fp48,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<(Fp48, bool), CoreError> {
    let first = mul_fp48(remainder, coefficient)?;
    let shifted = shifted_sqrt(remainder)?;
    finish_oracle_mode(first, shifted, addition)
}

fn oracle_mode_3(
    remainder: Fp48,
    coefficient: Fp48,
    addition: Fp48,
) -> Result<(Fp48, bool), CoreError> {
    let square = square_fp48(remainder)?;
    finish_oracle_mode(square, coefficient, addition)
}

fn finish_oracle_mode(lhs: Fp48, rhs: Fp48, addition: Fp48) -> Result<(Fp48, bool), CoreError> {
    let (product, dropped) = mul_fp48_with_drop(lhs, rhs)?;
    let value = add_fp48(product, addition)?;
    Ok((value, dropped))
}

fn mode_scale_0(value: Fp48) -> Result<Fp48, CoreError> {
    let adjusted = sqrt_adjust(value.raw())?;
    let twice = match adjusted.checked_mul(2) {
        Some(doubled) => doubled,
        None => return Err(CoreError::Overflow),
    };
    if twice == 0 {
        Err(CoreError::DivisionByZero)
    } else {
        let dividend = I256::from_i128(FP48_ONE).checked_shl(FP48_FRAC_BITS)?;
        let quot = dividend.trunc_div(I256::from_i128(twice))?.to_i128()?;
        Ok(Fp48::new(quot))
    }
}

fn mode_scale_2(value: Fp48) -> Result<Fp48, CoreError> {
    let adjusted = sqrt_adjust_fp48(value)?;
    mul_fp48(adjusted, Fp48::new(FP48_ONE_AND_HALF))
}

fn mode_scale_3(value: Fp48) -> Result<Fp48, CoreError> {
    mul_fp48(value, Fp48::new(FP48_TWO))
}

fn shifted_sqrt(value: Fp48) -> Result<Fp48, CoreError> {
    let root = isqrt(value.raw())?;
    match root.checked_shl(SQRT_ROOT_SHIFT) {
        Some(shifted) => Ok(Fp48::new(shifted)),
        None => Err(CoreError::Overflow),
    }
}

fn mul_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    let shaped = mul_fp48_with_drop(lhs, rhs)?;
    Ok(shaped.0)
}

fn mul_fp48_with_drop(lhs: Fp48, rhs: Fp48) -> Result<(Fp48, bool), CoreError> {
    let product = I256::mul_i128(lhs.raw(), rhs.raw())?;
    let raw = trunc_shr48_wide(product)?;
    let restored = I256::from_i128(raw).checked_shl(FP48_FRAC_BITS)?;
    let dropped = restored != product;
    Ok((Fp48::new(raw), dropped))
}

fn add_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    match lhs.raw().checked_add(rhs.raw()) {
        Some(sum) => Ok(Fp48::new(sum)),
        None => Err(CoreError::Overflow),
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_mode, mode_scale, oracle_mode};
    use crate::error::CoreError;
    use crate::math::fp48::{trunc_shr48_wide, Fp48, FP48_ONE};
    use crate::math::i256::I256;
    use crate::math::sqrt::{isqrt, sqrt_adjust, SQRT_ROOT_SHIFT};

    fn shr_product(lhs: i128, rhs: i128) -> i128 {
        let product = I256::mul_i128(lhs, rhs).expect("i128 product fits in I256");
        trunc_shr48_wide(product).expect("shifted product fits")
    }

    fn fp(raw: i128) -> Fp48 {
        Fp48::new(raw)
    }

    fn million_fp48() -> Fp48 {
        fp(1_000_000 * FP48_ONE)
    }

    fn reverse_oracle_remainder() -> Fp48 {
        fp(908_430 * FP48_ONE)
    }

    fn threshold_quotient() -> Fp48 {
        // Spec §10: `1_000_000 << 30` when the divisor product is `2^66`.
        fp(1_073_741_824_000_000)
    }

    #[test]
    fn curve_modes_0_through_3() {
        let quotient = threshold_quotient();
        let adjusted = sqrt_adjust(quotient.raw()).expect("sqrt_adjust threshold");
        assert_eq!(apply_mode(quotient, 0), Ok(fp(adjusted)));
        assert_eq!(apply_mode(quotient, 1), Ok(quotient));

        let mode2 = shr_product(quotient.raw(), adjusted);
        assert_eq!(apply_mode(quotient, 2), Ok(fp(mode2)));

        // Spec §10: mode 3 of the threshold is `4_096_000_000_000_000`.
        assert_eq!(apply_mode(quotient, 3), Ok(fp(4_096_000_000_000_000)));

        let q_after = fp(5_368_709_120_000_000);
        assert_eq!(apply_mode(q_after, 1), Ok(q_after));
        assert_eq!(apply_mode(Fp48::ZERO, 0), Ok(Fp48::ZERO));
        assert_eq!(apply_mode(Fp48::ZERO, 1), Ok(Fp48::ZERO));
        assert_eq!(apply_mode(Fp48::ZERO, 2), Ok(Fp48::ZERO));
        assert_eq!(apply_mode(Fp48::ZERO, 3), Ok(Fp48::ZERO));
        assert_eq!(apply_mode(fp(FP48_ONE), 1), Ok(fp(FP48_ONE)));
        assert_eq!(apply_mode(fp(FP48_ONE), 3), Ok(fp(FP48_ONE)));

        assert_eq!(apply_mode(fp(-1), 0), Err(CoreError::NegativeSquareRoot));
        assert_eq!(apply_mode(fp(-1), 2), Err(CoreError::NegativeSquareRoot));
        assert_eq!(apply_mode(fp(-FP48_ONE), 1), Ok(fp(-FP48_ONE)));
        assert_eq!(apply_mode(fp(-FP48_ONE), 3), Ok(fp(FP48_ONE)));

        // Mode 3 of a large quotient overflows after the 48-bit drop.
        assert_eq!(apply_mode(fp(i128::MAX), 3), Err(CoreError::OutOfRange));
    }

    #[test]
    fn oracle_modes_0_through_3() {
        let remainder = million_fp48();
        let coefficient = fp(FP48_ONE);
        let addition = Fp48::ZERO;
        let shifted = isqrt(remainder.raw()).expect("isqrt million") << SQRT_ROOT_SHIFT;
        assert_eq!(shifted, 281_474_976_710_656_000);

        // Mode 0 of `fp48(1_000_000)` with coefficient `fp48(1)` and addition 0.
        assert_eq!(
            oracle_mode(remainder, 0, coefficient, addition),
            Ok(fp(281_474_976_710_656_000))
        );
        assert_eq!(
            oracle_mode(remainder, 1, coefficient, addition),
            Ok(remainder)
        );

        let mode2_product = shr_product(remainder.raw(), shifted);
        assert_eq!(
            oracle_mode(remainder, 2, coefficient, addition),
            Ok(fp(mode2_product))
        );

        let square = shr_product(remainder.raw(), remainder.raw());
        assert_eq!(
            oracle_mode(remainder, 3, coefficient, addition),
            Ok(fp(square))
        );

        let reverse = reverse_oracle_remainder();
        let reverse_shifted = isqrt(reverse.raw()).expect("isqrt reverse") << SQRT_ROOT_SHIFT;
        assert_eq!(reverse_shifted, 268_278_287_728_377_856);
        assert_eq!(
            oracle_mode(reverse, 0, coefficient, addition),
            Ok(fp(268_278_287_728_377_856))
        );

        let added = fp(7);
        assert_eq!(
            oracle_mode(remainder, 1, coefficient, added),
            Ok(fp(remainder.raw() + 7))
        );
        assert_eq!(oracle_mode(Fp48::ZERO, 0, coefficient, added), Ok(added));
        assert_eq!(
            oracle_mode(fp(-1), 0, coefficient, addition),
            Err(CoreError::NegativeSquareRoot)
        );
        assert_eq!(
            oracle_mode(fp(-1), 2, coefficient, addition),
            Err(CoreError::NegativeSquareRoot)
        );

        // Coefficient product that does not fit after the 48-bit drop.
        assert_eq!(
            oracle_mode(fp(i128::MAX), 1, fp(i128::MAX), addition),
            Err(CoreError::OutOfRange)
        );
        assert_eq!(
            oracle_mode(fp(i128::MAX), 1, coefficient, fp(i128::MAX)),
            Err(CoreError::Overflow)
        );
    }

    #[test]
    fn mode_scale_table() {
        let value = threshold_quotient();
        let adjusted = sqrt_adjust(value.raw()).expect("sqrt_adjust threshold");
        let twice = adjusted.checked_mul(2).expect("2 * adjusted");
        let scale0 = (FP48_ONE << 48) / twice;
        assert_eq!(mode_scale(value, 0), Ok(fp(scale0)));
        assert_eq!(mode_scale(value, 1), Ok(fp(FP48_ONE)));

        let scale2 = shr_product(adjusted, FP48_ONE + FP48_ONE / 2);
        assert_eq!(mode_scale(value, 2), Ok(fp(scale2)));

        // Spec §10: mode-3 scale of the threshold is `2_147_483_648_000_000`.
        assert_eq!(mode_scale(value, 3), Ok(fp(2_147_483_648_000_000)));

        assert_eq!(mode_scale(Fp48::ZERO, 0), Err(CoreError::DivisionByZero));
        assert_eq!(mode_scale(fp(-1), 0), Err(CoreError::NegativeSquareRoot));
        assert_eq!(mode_scale(fp(-1), 2), Err(CoreError::NegativeSquareRoot));
        assert_eq!(mode_scale(fp(-FP48_ONE), 1), Ok(fp(FP48_ONE)));
        assert_eq!(mode_scale(fp(-FP48_ONE), 3), Ok(fp(-2 * FP48_ONE)));

        // Mode 3 of a value whose double does not fit.
        assert_eq!(mode_scale(fp(i128::MAX), 3), Err(CoreError::OutOfRange));
    }

    #[test]
    fn reject_mode_outside_0_3() {
        let value = fp(FP48_ONE);
        let coefficient = fp(FP48_ONE);
        let addition = Fp48::ZERO;
        let modes = [4u8, 5, 7, 255];
        let mut index = 0usize;
        while index < modes.len() {
            let mode = modes[index];
            assert_eq!(apply_mode(value, mode), Err(CoreError::InvalidMode));
            assert_eq!(
                oracle_mode(value, mode, coefficient, addition),
                Err(CoreError::InvalidMode)
            );
            assert_eq!(mode_scale(value, mode), Err(CoreError::InvalidMode));
            index += 1;
        }

        let mut mode = 0u8;
        while mode <= 3 {
            assert!(apply_mode(value, mode).is_ok());
            assert!(oracle_mode(value, mode, coefficient, addition).is_ok());
            assert!(mode_scale(value, mode).is_ok());
            mode += 1;
        }
    }
}
