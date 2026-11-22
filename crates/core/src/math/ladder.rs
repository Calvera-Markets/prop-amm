//! Phase-ladder lookup and interpolation.
//!
//! The lookup key is computed from the raw vault balances, the signed trade
//! step, the signed narrowed size, and the price. Direction 0 negates the
//! post-trade difference so a pool that becomes heavy in mint B raises the
//! key. A key below the first ladder key yields 0. A key at or above the last
//! ladder key uses the last value. A key inside a bracket is interpolated,
//! a positive interpolation rounds a nonzero remainder up, and the result is
//! converted with `(interpolated << 48) / 10`, rounding a positive division up.

use crate::constants::{
    LADDER_KEY_LIMIT, LADDER_KEY_SCALE, LADDER_PAIR_COUNT, LADDER_VALUE_DIVISOR,
};
use crate::error::CoreError;
use crate::math::fp48::{
    ceil_div, fp48, trunc_div, trunc_shr48, trunc_shr48_wide, Fp48, FP48_FRAC_BITS,
};
use crate::math::i256::I256;
use crate::quote::{Direction, LadderPair};

/// Compute the phase-ladder lookup key.
///
/// `signed_trade_step` and `signed_narrowed` are already signed for
/// `direction`. Overflow, a zero sum of the two priced sides, a negative key,
/// or a key at least [`LADDER_KEY_LIMIT`] returns an error.
pub fn ladder_lookup_key(
    vault_a: u64,
    vault_b: u64,
    direction: &Direction,
    signed_trade_step: i64,
    signed_narrowed: i64,
    price: Fp48,
) -> Result<i64, CoreError> {
    let vault_a_i = u64_to_i64(vault_a)?;
    let vault_b_i = u64_to_i64(vault_b)?;
    let a = checked_add_i64(vault_b_i, signed_trade_step)?;
    let b = checked_sub_i64(vault_a_i, signed_narrowed)?;
    let a_fp = fp48(a as i128)?;
    let b_fp = fp48(b as i128)?;
    let product = priced_vault_b(a_fp, price)?;

    let key = if other_side_still_heavier(direction, product, b_fp) {
        0
    } else {
        key_from_priced_sides(direction, product, b_fp)?
    };

    if key < 0 || key >= LADDER_KEY_LIMIT as i128 {
        Err(CoreError::OutOfRange)
    } else {
        i128_to_i64(key)
    }
}

/// Look up the phase adjustment on the ten-pair ladder.
///
/// The ladder is borrowed in place. The returned value is `fp48`.
pub fn phase_adjust(
    vault_a: u64,
    vault_b: u64,
    direction: &Direction,
    signed_trade_step: i64,
    signed_narrowed: i64,
    price: Fp48,
    ladder: &[LadderPair; LADDER_PAIR_COUNT],
) -> Result<Fp48, CoreError> {
    let key = ladder_lookup_key(
        vault_a,
        vault_b,
        direction,
        signed_trade_step,
        signed_narrowed,
        price,
    )?;
    let interpolated = interpolate_ladder(ladder, key)?;
    convert_interpolated(interpolated)
}

fn u64_to_i64(value: u64) -> Result<i64, CoreError> {
    if value > i64::MAX as u64 {
        Err(CoreError::Overflow)
    } else {
        Ok(value as i64)
    }
}

fn checked_add_i64(lhs: i64, rhs: i64) -> Result<i64, CoreError> {
    match lhs.checked_add(rhs) {
        Some(sum) => Ok(sum),
        None => Err(CoreError::Overflow),
    }
}

fn checked_sub_i64(lhs: i64, rhs: i64) -> Result<i64, CoreError> {
    match lhs.checked_sub(rhs) {
        Some(diff) => Ok(diff),
        None => Err(CoreError::Overflow),
    }
}

fn priced_vault_b(a_fp: Fp48, price: Fp48) -> Result<Fp48, CoreError> {
    let product = I256::mul_i128(a_fp.raw(), price.raw())?;
    let raw = trunc_shr48_wide(product)?;
    Ok(Fp48::new(raw))
}

fn other_side_still_heavier(direction: &Direction, product: Fp48, b_fp: Fp48) -> bool {
    match direction {
        Direction::One => product.raw() > b_fp.raw(),
        Direction::Zero => product.raw() < b_fp.raw(),
    }
}

fn key_from_priced_sides(
    direction: &Direction,
    product: Fp48,
    b_fp: Fp48,
) -> Result<i128, CoreError> {
    let sum = checked_add_i128(product.raw(), b_fp.raw())?;
    let mut diff = checked_sub_i128(product.raw(), b_fp.raw())?;
    if matches!(direction, Direction::Zero) {
        diff = checked_neg_i128(diff)?;
    }
    if sum == 0 {
        return Err(CoreError::DivisionByZero);
    }

    let shifted = I256::from_i128(diff).checked_shl(FP48_FRAC_BITS)?;
    let quot = shifted.trunc_div(I256::from_i128(sum))?.to_i128()?;
    let scale = fp48(LADDER_KEY_SCALE as i128)?;
    let scaled_product = I256::mul_i128(quot, scale.raw())?;
    let scaled = trunc_shr48_wide(scaled_product)?;
    trunc_shr48(scaled)
}

fn checked_add_i128(lhs: i128, rhs: i128) -> Result<i128, CoreError> {
    match lhs.checked_add(rhs) {
        Some(sum) => Ok(sum),
        None => Err(CoreError::Overflow),
    }
}

fn checked_sub_i128(lhs: i128, rhs: i128) -> Result<i128, CoreError> {
    match lhs.checked_sub(rhs) {
        Some(diff) => Ok(diff),
        None => Err(CoreError::Overflow),
    }
}

fn checked_neg_i128(value: i128) -> Result<i128, CoreError> {
    match value.checked_neg() {
        Some(neg) => Ok(neg),
        None => Err(CoreError::Overflow),
    }
}

fn interpolate_ladder(
    ladder: &[LadderPair; LADDER_PAIR_COUNT],
    key: i64,
) -> Result<i64, CoreError> {
    if key < 0 {
        return Err(CoreError::OutOfRange);
    }
    let key_u = key as u64;
    let first = ladder[0];
    if key_u < first.key {
        return Ok(0);
    }
    let last_index = LADDER_PAIR_COUNT - 1;
    let last = ladder[last_index];
    if key_u >= last.key {
        return Ok(last.value);
    }

    let mut index = 0usize;
    let mut found = false;
    let mut left = first;
    let mut right = ladder[1];
    while index < last_index {
        let lo = ladder[index];
        let hi = ladder[index + 1];
        if key_u >= lo.key && key_u < hi.key {
            left = lo;
            right = hi;
            found = true;
        }
        index += 1;
    }

    if !found {
        Err(CoreError::OutOfRange)
    } else {
        interpolate_bracket(left, right, key_u)
    }
}

fn interpolate_bracket(left: LadderPair, right: LadderPair, key: u64) -> Result<i64, CoreError> {
    if right.key <= left.key {
        return Err(CoreError::DivisionByZero);
    }
    let delta_value = (right.value as i128) - (left.value as i128);
    let delta_key = (right.key as i128) - (left.key as i128);
    let offset = (key as i128) - (left.key as i128);
    let product = match delta_value.checked_mul(offset) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let quotient = trunc_div(product, delta_key)?;
    let remainder = match product.checked_rem(delta_key) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let mut interpolated = match (left.value as i128).checked_add(quotient) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    if interpolated > 0 && remainder != 0 {
        interpolated = match interpolated.checked_add(1) {
            Some(value) => value,
            None => return Err(CoreError::Overflow),
        };
    }
    i128_to_i64(interpolated)
}

fn convert_interpolated(interpolated: i64) -> Result<Fp48, CoreError> {
    let shifted = match (interpolated as i128).checked_shl(FP48_FRAC_BITS) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let raw = if interpolated > 0 {
        ceil_div(shifted, LADDER_VALUE_DIVISOR as i128)?
    } else {
        trunc_div(shifted, LADDER_VALUE_DIVISOR as i128)?
    };
    Ok(Fp48::new(raw))
}

fn i128_to_i64(value: i128) -> Result<i64, CoreError> {
    if value > i64::MAX as i128 || value < i64::MIN as i128 {
        Err(CoreError::OutOfRange)
    } else {
        Ok(value as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::{ladder_lookup_key, phase_adjust};
    use crate::constants::LADDER_PAIR_COUNT;
    use crate::error::CoreError;
    use crate::math::fp48::{Fp48, FP48_ONE};
    use crate::quote::{Direction, LadderPair};

    fn zero_ladder() -> [LadderPair; LADDER_PAIR_COUNT] {
        [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT]
    }

    fn rising_keys_ladder(value: i64) -> [LadderPair; LADDER_PAIR_COUNT] {
        let mut ladder = [LadderPair { key: 0, value }; LADDER_PAIR_COUNT];
        let mut i = 0usize;
        while i < LADDER_PAIR_COUNT {
            ladder[i] = LadderPair {
                key: (i as u64) * 5_000,
                value,
            };
            i += 1;
        }
        ladder
    }

    fn price_two() -> Fp48 {
        Fp48::new(2 * FP48_ONE)
    }

    #[test]
    fn ladder_key_zero_when_other_side_heavier() {
        let key = ladder_lookup_key(
            20_000_000,
            5_000_000,
            &Direction::Zero,
            1_000_000,
            2_000_000,
            price_two(),
        );
        assert_eq!(key, Ok(0));

        let ladder = zero_ladder();
        let adjust = phase_adjust(
            20_000_000,
            5_000_000,
            &Direction::Zero,
            1_000_000,
            2_000_000,
            price_two(),
            &ladder,
        );
        assert_eq!(adjust, Ok(Fp48::ZERO));
    }

    #[test]
    fn ladder_direction0_mirrors_key_6214() {
        let direction1 = ladder_lookup_key(
            10_000_000,
            5_000_000,
            &Direction::One,
            -1_000_000,
            -2_000_000,
            price_two(),
        );
        assert_eq!(direction1, Ok(6_214));

        let direction0 = ladder_lookup_key(
            10_000_000,
            5_000_000,
            &Direction::Zero,
            1_000_000,
            2_000_000,
            price_two(),
        );
        assert_eq!(direction0, Ok(6_214));
    }

    #[test]
    fn ladder_key_at_most_31071_when_both_sides_positive() {
        let price = price_two();
        let mut vault_a = 1u64;
        while vault_a <= 24 {
            let mut vault_b = 1u64;
            while vault_b <= 24 {
                let mut step = -8i64;
                while step <= 8 {
                    let mut narrowed = -8i64;
                    while narrowed <= 8 {
                        let a = (vault_b as i64) + step;
                        let b = (vault_a as i64) - narrowed;
                        if a > 0 && b > 0 {
                            let key0 = ladder_lookup_key(
                                vault_a,
                                vault_b,
                                &Direction::Zero,
                                step,
                                narrowed,
                                price,
                            );
                            match key0 {
                                Ok(key) => {
                                    assert!(key <= 31_071, "direction 0 key {key} exceeds 31071")
                                }
                                Err(err) => panic!("direction 0 lookup failed: {err:?}"),
                            }

                            let key1 = ladder_lookup_key(
                                vault_a,
                                vault_b,
                                &Direction::One,
                                step,
                                narrowed,
                                price,
                            );
                            match key1 {
                                Ok(key) => {
                                    assert!(key <= 31_071, "direction 1 key {key} exceeds 31071")
                                }
                                Err(err) => panic!("direction 1 lookup failed: {err:?}"),
                            }
                        }
                        narrowed += 1;
                    }
                    step += 1;
                }
                vault_b += 1;
            }
            vault_a += 1;
        }
    }

    #[test]
    fn ladder_fails_key_50001() {
        let key = ladder_lookup_key(2, 0, &Direction::One, -1, 0, Fp48::new(FP48_ONE));
        assert_eq!(key, Err(CoreError::OutOfRange));

        let ladder = rising_keys_ladder(0);
        let adjust = phase_adjust(2, 0, &Direction::One, -1, 0, Fp48::new(FP48_ONE), &ladder);
        assert_eq!(adjust, Err(CoreError::OutOfRange));
    }

    #[test]
    fn ladder_fails_zero_sum() {
        let key = ladder_lookup_key(0, 1, &Direction::One, -2, -1, Fp48::new(FP48_ONE));
        assert_eq!(key, Err(CoreError::DivisionByZero));
    }

    #[test]
    fn ladder_interpolates_and_rounds_positive_up() {
        let mut ladder = rising_keys_ladder(0);
        ladder[0] = LadderPair { key: 0, value: 0 };
        ladder[1] = LadderPair {
            key: 10_000,
            value: 10,
        };
        let mut i = 2usize;
        while i < LADDER_PAIR_COUNT {
            ladder[i] = LadderPair {
                key: 10_000 + (i as u64) * 1_000,
                value: 10,
            };
            i += 1;
        }

        // Direction-1 worked inputs produce key 6_214, inside the first bracket.
        // (10 - 0) * 6_214 / 10_000 = 6 remainder 2_140, so a positive
        // interpolation rounds up to 7. (7 << 48) / 10 rounds up.
        let adjust = phase_adjust(
            10_000_000,
            5_000_000,
            &Direction::One,
            -1_000_000,
            -2_000_000,
            price_two(),
            &ladder,
        );
        let expected = ((7i128 << 48) + 9) / 10;
        assert_eq!(adjust, Ok(Fp48::new(expected)));
    }

    #[test]
    fn ladder_key_below_first_yields_zero_adjust() {
        let mut ladder = rising_keys_ladder(4);
        let mut i = 0usize;
        while i < LADDER_PAIR_COUNT {
            ladder[i].key = 100 + (i as u64);
            i += 1;
        }
        let adjust = phase_adjust(
            20_000_000,
            5_000_000,
            &Direction::Zero,
            1_000_000,
            2_000_000,
            price_two(),
            &ladder,
        );
        assert_eq!(adjust, Ok(Fp48::ZERO));
    }

    #[test]
    fn ladder_key_at_or_above_last_uses_last_value() {
        let mut ladder = rising_keys_ladder(0);
        let mut i = 0usize;
        while i < LADDER_PAIR_COUNT {
            ladder[i] = LadderPair {
                key: i as u64,
                value: 3,
            };
            i += 1;
        }
        ladder[LADDER_PAIR_COUNT - 1] = LadderPair { key: 9, value: 20 };

        let adjust = phase_adjust(
            10_000_000,
            5_000_000,
            &Direction::One,
            -1_000_000,
            -2_000_000,
            price_two(),
            &ladder,
        );
        // Last value 20 converts as (20 << 48) / 10 with a zero remainder.
        assert_eq!(adjust, Ok(Fp48::new((20i128 << 48) / 10)));
    }
}
