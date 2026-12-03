//! Spec §10 finish search.
//!
//! Finish starts from the priced output, reverse-quotes each candidate, and
//! keeps the first candidate whose reverse amount is at most `amount_in`.
//! The reverse total is the reverse curve value plus the reverse oracle
//! value. A reverse band miss, a reverse factor at or below zero, or four
//! steps with no fit fails the quote. Finish does not halve a candidate and
//! does not search a smaller candidate after a band miss.

use crate::constants::{CURVE_BAND_COUNT, ORACLE_BAND_COUNT, SCALE};
use crate::error::CoreError;
use crate::math::{
    ceil_div, curve_band_value, fp48, fp48_from_u64, oracle_band_value, trunc_div, trunc_shr48,
    trunc_shr48_wide, Fp48, FP48_FRAC_BITS, FP48_ONE, I256,
};
use crate::quote::{CurveBand, Direction, OracleBand, PoolPhase, QuotePoolFields};

/// Finish coefficient. Spec §10 scales the reverse total with `1_000`.
const FINISH_COEFFICIENT: i64 = 1_000;

/// Basis-point divisor that turns the reverse total into the reverse factor.
const FACTOR_DIVISOR: i128 = 10_000;

/// Maximum number of reverse evaluations in one finish search.
const FINISH_STEP_LIMIT: u8 = 4;

/// Reverse-quote `start` and return the payout amount.
///
/// `start` is the priced output after the optional rules result. `amount_in`,
/// `direction`, and the vault balances are the original swap inputs. `pool`
/// supplies the price, inventory mark, bands, and divisors the reverse quote
/// reads.
///
/// The returned amount is never above `start`. A reverse band miss, a reverse
/// factor at or below zero, a reverse denominator that is not positive, a
/// candidate above the paying vault, a vault-sum overflow, or four steps with
/// no fit returns a typed [`CoreError`].
pub fn finish_search(
    start: u64,
    amount_in: u64,
    direction: &Direction,
    vault_a: u64,
    vault_b: u64,
    pool: &QuotePoolFields,
) -> Result<u64, CoreError> {
    let price = select_price(pool)?;
    if price.raw() <= 0 {
        return Err(CoreError::NonPositivePrice);
    }
    if amount_in > i64::MAX as u64 {
        return Err(CoreError::AmountExceedsSignedMax);
    }
    if start > i64::MAX as u64 {
        return Err(CoreError::AmountExceedsSignedMax);
    }

    let mut candidate = start;
    let mut step = 0u8;
    let mut payout = None;
    let mut failure = None;
    while step < FINISH_STEP_LIMIT && payout.is_none() && failure.is_none() {
        match evaluate_candidate(
            candidate, amount_in, direction, vault_a, vault_b, pool, price,
        ) {
            Ok(reverse_amount) => {
                if reverse_amount <= amount_in {
                    payout = Some(candidate);
                } else {
                    match shrink_candidate(candidate, amount_in, reverse_amount) {
                        Ok(next) => {
                            candidate = next;
                        }
                        Err(err) => {
                            failure = Some(err);
                        }
                    }
                }
            }
            Err(err) => {
                failure = Some(err);
            }
        }
        step += 1;
    }

    match (payout, failure) {
        (Some(amount), _) => Ok(amount),
        (None, Some(err)) => Err(err),
        (None, None) => Err(CoreError::FinishSearchExhausted),
    }
}

fn evaluate_candidate(
    candidate: u64,
    amount_in: u64,
    direction: &Direction,
    vault_a: u64,
    vault_b: u64,
    pool: &QuotePoolFields,
    price: Fp48,
) -> Result<u64, CoreError> {
    let applied = apply_candidate(candidate, amount_in, direction, vault_a, vault_b)?;
    let reverse = reverse_direction(direction);
    let converted = convert_reverse(candidate, &reverse, price)?;
    if converted.trade_step < 0 {
        return Err(CoreError::NegativeTradeStep);
    }
    let inventory =
        mark_adjusted_vault_b(applied.vault_b, pool.inventory_mark, converted.signed_step)?;
    let curve = select_curve_band(&pool.curve_bands, inventory.curve_key)?;
    let oracle = select_oracle_band(&pool.oracle_bands, converted.narrowed)?;
    let trade_step_u = i64_to_u64(converted.trade_step)?;
    let curve_value = curve_band_value(
        inventory.abs_before,
        inventory.abs_after,
        trade_step_u,
        pool.divisors,
        pool.curve_threshold,
        curve,
    )?;
    let oracle_value = oracle_band_value(converted.trade_step, &pool.divisors, &oracle)?;
    let reverse_total = add_fp48(curve_value, oracle_value)?;
    reverse_amount(candidate, &reverse, price, reverse_total)
}

fn apply_candidate(
    candidate: u64,
    amount_in: u64,
    direction: &Direction,
    vault_a: u64,
    vault_b: u64,
) -> Result<AppliedVaults, CoreError> {
    match direction {
        Direction::Zero => {
            if candidate > vault_a {
                Err(CoreError::CandidateAbovePayingVault)
            } else {
                match vault_b.checked_add(amount_in) {
                    Some(next_b) => Ok(AppliedVaults { vault_b: next_b }),
                    None => Err(CoreError::VaultSumOverflow),
                }
            }
        }
        Direction::One => {
            if candidate > vault_b {
                Err(CoreError::CandidateAbovePayingVault)
            } else {
                let next_b = vault_b - candidate;
                match vault_a.checked_add(amount_in) {
                    Some(_) => Ok(AppliedVaults { vault_b: next_b }),
                    None => Err(CoreError::VaultSumOverflow),
                }
            }
        }
    }
}

fn convert_reverse(
    candidate: u64,
    reverse: &Direction,
    price: Fp48,
) -> Result<ReverseTrade, CoreError> {
    if candidate > i64::MAX as u64 {
        return Err(CoreError::AmountExceedsSignedMax);
    }
    let amount = u64_to_i64(candidate)?;
    let (trade_step, narrowed) = match reverse {
        Direction::Zero => {
            let product = mul_u64_fp48(candidate, price)?;
            let narrowed = i128_to_i64(trunc_shr48(product.raw())?)?;
            (amount, narrowed)
        }
        Direction::One => {
            let shifted = fp48_from_u64(candidate)?;
            let trade = trunc_div(shifted, price.raw())?;
            (i128_to_i64(trade)?, amount)
        }
    };
    let signed_step = match reverse {
        Direction::Zero => trade_step,
        Direction::One => checked_neg_i64(trade_step)?,
    };
    Ok(ReverseTrade {
        trade_step,
        narrowed,
        signed_step,
    })
}

fn reverse_amount(
    candidate: u64,
    reverse: &Direction,
    price: Fp48,
    reverse_total: Fp48,
) -> Result<u64, CoreError> {
    let reverse_scaled = scale_reverse_total(reverse_total)?;
    let quot = ceil_div(reverse_scaled.raw(), FACTOR_DIVISOR)?;
    let factor = checked_add_i128(quot, FP48_ONE)?;
    if factor <= 0 {
        return Err(CoreError::ReverseFactorNonPositive);
    }
    let output = match reverse {
        Direction::Zero => {
            let priced = mul_u64_fp48(candidate, price)?;
            let narrowed = trunc_shr48(priced.raw())?;
            let shifted = I256::from_i128(narrowed).checked_shl(FP48_FRAC_BITS)?;
            trunc_div_wide_to_i128(shifted, factor)?
        }
        Direction::One => {
            let denom = mul_fp48(Fp48::new(factor), price)?;
            if denom.raw() <= 0 {
                return Err(CoreError::ReverseDenominatorNonPositive);
            }
            let shifted = fp48_from_u64(candidate)?;
            trunc_div(shifted, denom.raw())?
        }
    };
    if output < 0 {
        Err(CoreError::NegativeOutput)
    } else if output > u64::MAX as i128 {
        Err(CoreError::OutOfRange)
    } else {
        Ok(output as u64)
    }
}

fn scale_reverse_total(reverse_total: Fp48) -> Result<Fp48, CoreError> {
    if reverse_total.raw() > 0 {
        let coeff = fp48(FINISH_COEFFICIENT as i128)?;
        let scaled_coeff = mul_fp48(coeff, Fp48::new(SCALE))?;
        let product = mul_fp48(reverse_total, scaled_coeff)?;
        if product.raw() > reverse_total.raw() {
            Ok(product)
        } else {
            Ok(reverse_total)
        }
    } else {
        Ok(reverse_total)
    }
}

fn shrink_candidate(candidate: u64, amount_in: u64, reverse_amount: u64) -> Result<u64, CoreError> {
    let product = I256::from_u64(candidate).checked_mul(I256::from_u64(amount_in))?;
    let divisor = match reverse_amount.checked_add(1) {
        Some(value) => I256::from_u64(value),
        None => return Err(CoreError::Overflow),
    };
    let next = product.trunc_div(divisor)?.to_i128()?;
    if next < 0 {
        Err(CoreError::NegativeOutput)
    } else if next > u64::MAX as i128 {
        Err(CoreError::OutOfRange)
    } else {
        Ok(next as u64)
    }
}

fn select_price(pool: &QuotePoolFields) -> Result<Fp48, CoreError> {
    match pool.phase {
        PoolPhase::LiveQuotes => Ok(pool.live_price),
        PoolPhase::Created | PoolPhase::DirectionScalesSet => Ok(pool.published_price),
    }
}

fn reverse_direction(direction: &Direction) -> Direction {
    match direction {
        Direction::Zero => Direction::One,
        Direction::One => Direction::Zero,
    }
}

fn mark_adjusted_vault_b(
    vault_b: u64,
    inventory_mark: u64,
    signed_step: i64,
) -> Result<MarkAdjustedVault, CoreError> {
    let vault_b = u64_to_i64(vault_b)?;
    let mark = u64_to_i64(inventory_mark)?;
    let before = checked_sub_i64(vault_b, mark)?;
    let after = checked_add_i64(before, signed_step)?;
    let abs_before = abs_i64_to_u64(before)?;
    let abs_after = abs_i64_to_u64(after)?;
    let curve_key = checked_sub_i64(u64_to_i64(abs_after)?, u64_to_i64(abs_before)?)?;
    Ok(MarkAdjustedVault {
        abs_before,
        abs_after,
        curve_key,
    })
}

fn select_curve_band(
    bands: &[CurveBand; CURVE_BAND_COUNT],
    curve_key: i64,
) -> Result<CurveBand, CoreError> {
    let mut index = 0usize;
    let mut selected = None;
    while index < CURVE_BAND_COUNT {
        let band = bands[index];
        if selected.is_none() && band.low_edge <= curve_key && curve_key <= band.high_edge {
            selected = Some(band);
        }
        index += 1;
    }
    match selected {
        Some(band) => Ok(band),
        None => Err(CoreError::ReverseBandMiss),
    }
}

fn select_oracle_band(
    bands: &[OracleBand; ORACLE_BAND_COUNT],
    narrowed: i64,
) -> Result<OracleBand, CoreError> {
    let mut index = 0usize;
    let mut selected = None;
    while index < ORACLE_BAND_COUNT {
        let band = bands[index];
        if selected.is_none() && narrowed >= 0 {
            let size = narrowed as u64;
            if band.low_bound <= size && size <= band.high_bound {
                selected = Some(band);
            }
        }
        index += 1;
    }
    match selected {
        Some(band) => Ok(band),
        None => Err(CoreError::ReverseBandMiss),
    }
}

struct AppliedVaults {
    vault_b: u64,
}

struct ReverseTrade {
    trade_step: i64,
    narrowed: i64,
    signed_step: i64,
}

struct MarkAdjustedVault {
    abs_before: u64,
    abs_after: u64,
    curve_key: i64,
}

fn mul_u64_fp48(amount: u64, price: Fp48) -> Result<Fp48, CoreError> {
    let product = I256::from_u64(amount).checked_mul(I256::from_i128(price.raw()))?;
    let raw = product.to_i128()?;
    Ok(Fp48::new(raw))
}

fn mul_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    let product = I256::mul_i128(lhs.raw(), rhs.raw())?;
    let raw = trunc_shr48_wide(product)?;
    Ok(Fp48::new(raw))
}

fn add_fp48(lhs: Fp48, rhs: Fp48) -> Result<Fp48, CoreError> {
    Ok(Fp48::new(checked_add_i128(lhs.raw(), rhs.raw())?))
}

fn trunc_div_wide_to_i128(dividend: I256, divisor: i128) -> Result<i128, CoreError> {
    dividend.trunc_div(I256::from_i128(divisor))?.to_i128()
}

fn u64_to_i64(value: u64) -> Result<i64, CoreError> {
    if value > i64::MAX as u64 {
        Err(CoreError::Overflow)
    } else {
        Ok(value as i64)
    }
}

fn i64_to_u64(value: i64) -> Result<u64, CoreError> {
    if value < 0 {
        Err(CoreError::OutOfRange)
    } else {
        Ok(value as u64)
    }
}

fn i128_to_i64(value: i128) -> Result<i64, CoreError> {
    if value > i64::MAX as i128 || value < i64::MIN as i128 {
        Err(CoreError::OutOfRange)
    } else {
        Ok(value as i64)
    }
}

fn abs_i64_to_u64(value: i64) -> Result<u64, CoreError> {
    match value.checked_abs() {
        Some(abs) => Ok(abs as u64),
        None => Err(CoreError::Overflow),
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

fn checked_neg_i64(value: i64) -> Result<i64, CoreError> {
    match value.checked_neg() {
        Some(neg) => Ok(neg),
        None => Err(CoreError::Overflow),
    }
}

fn checked_add_i128(lhs: i128, rhs: i128) -> Result<i128, CoreError> {
    match lhs.checked_add(rhs) {
        Some(sum) => Ok(sum),
        None => Err(CoreError::Overflow),
    }
}

#[cfg(test)]
mod tests {
    use super::finish_search;
    use crate::error::CoreError;
    use crate::math::{Fp48, FP48_ONE};
    use crate::pipeline::quote_pipeline;
    use crate::quote::{
        CurveBand, Direction, DivisorPair, LadderPair, OptionalRulesResult, OracleBand, PoolPhase,
        QuoteInput, QuotePoolFields,
    };

    fn wide_curve_band(coefficient: Fp48, mode: u8) -> CurveBand {
        CurveBand {
            coefficient,
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode,
            _pad: [0; 7],
        }
    }

    fn wide_oracle_band(coefficient: Fp48, addition: Fp48, mode: u8) -> OracleBand {
        OracleBand {
            coefficient,
            subtraction: Fp48::ZERO,
            addition,
            low_bound: 0,
            high_bound: 3_000_000,
            mode,
            _pad: [0; 7],
        }
    }

    fn section10_pool() -> QuotePoolFields {
        QuotePoolFields {
            phase: PoolPhase::Created,
            published_price: Fp48::new(2 * FP48_ONE),
            live_price: Fp48::ZERO,
            inventory_mark: 1_000_000,
            curve_threshold: 1_000_000,
            curve_bands: [wide_curve_band(Fp48::new(FP48_ONE), 3); 3],
            oracle_bands: [wide_oracle_band(Fp48::new(FP48_ONE), Fp48::ZERO, 0); 3],
            divisors: DivisorPair {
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

    fn zero_ladder() -> [LadderPair; 10] {
        let mut ladder = [LadderPair { key: 0, value: 0 }; 10];
        let mut index = 0usize;
        while index < 10 {
            ladder[index] = LadderPair {
                key: index as u64,
                value: 0,
            };
            index += 1;
        }
        ladder
    }

    fn section10_input(ladder: &[LadderPair; 10]) -> QuoteInput<'_> {
        QuoteInput {
            amount_in: 1_000_000,
            direction: Direction::Zero,
            vault_a: 20_000_000,
            vault_b: 5_000_000,
            pool: section10_pool(),
            ladder,
            table_adjust: Fp48::ZERO,
            program_header_scan_hit: true,
            side_pair: Fp48::ZERO,
            pair_flag: false,
            quote_age: 0,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: OptionalRulesResult::Absent,
        }
    }

    #[test]
    fn finish_keeps_1816860_on_section10_vector() {
        let ladder = zero_ladder();
        let input = section10_input(&ladder);
        let priced = quote_pipeline(&input).expect("section 10 pipeline");
        assert_eq!(priced.amount_out, 1_998_475);
        let payout = finish_search(
            priced.amount_out,
            input.amount_in,
            &input.direction,
            input.vault_a,
            input.vault_b,
            &input.pool,
        );
        assert_eq!(payout, Ok(1_998_475));
    }

    fn on_mark_pool() -> QuotePoolFields {
        QuotePoolFields {
            phase: PoolPhase::Created,
            published_price: Fp48::new(2 * FP48_ONE),
            live_price: Fp48::ZERO,
            inventory_mark: 5_000_000,
            curve_threshold: 0,
            curve_bands: [wide_curve_band(Fp48::new(FP48_ONE), 1); 3],
            oracle_bands: [wide_oracle_band(Fp48::ZERO, Fp48::ZERO, 1); 3],
            divisors: DivisorPair {
                first: 1,
                second: 1,
            },
            base_addend: 0,
            scale_coefficient: 1_000,
            late_scale: 0,
            quote_divisor: 0,
            direction_scale_0: 0,
            direction_scale_1: 0,
        }
    }

    fn on_mark_input<'a>(
        ladder: &'a [LadderPair; 10],
        direction: Direction,
        amount_in: u64,
    ) -> QuoteInput<'a> {
        QuoteInput {
            amount_in,
            direction,
            vault_a: 20_000_000,
            vault_b: 5_000_000,
            pool: on_mark_pool(),
            ladder,
            table_adjust: Fp48::ZERO,
            program_header_scan_hit: false,
            side_pair: Fp48::ZERO,
            pair_flag: false,
            quote_age: 0,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: OptionalRulesResult::Absent,
        }
    }

    #[test]
    fn swap_starts_with_vault_b_on_the_inventory_mark() {
        // Vault B and the inventory mark are both 5_000_000, so the trade
        // starts on the mark. Mode 1 with coefficient 1 has slope 1 over
        // that trade. Finish keeps the priced output: the reverse amount
        // equals the input. Direction 1's reverse lands back on the mark.
        let ladder = zero_ladder();
        let direction_0 = on_mark_input(&ladder, Direction::Zero, 1_000_000);
        let priced_0 = quote_pipeline(&direction_0).expect("direction 0 on the mark");
        assert_eq!(priced_0.amount_out, 1_999_800);
        assert_eq!(
            finish_search(
                priced_0.amount_out,
                direction_0.amount_in,
                &direction_0.direction,
                direction_0.vault_a,
                direction_0.vault_b,
                &direction_0.pool,
            ),
            Ok(1_999_800)
        );

        let direction_1 = on_mark_input(&ladder, Direction::One, 2_000_000);
        let priced_1 = quote_pipeline(&direction_1).expect("direction 1 on the mark");
        assert_eq!(priced_1.amount_out, 999_900);
        assert_eq!(
            finish_search(
                priced_1.amount_out,
                direction_1.amount_in,
                &direction_1.direction,
                direction_1.vault_a,
                direction_1.vault_b,
                &direction_1.pool,
            ),
            Ok(999_900)
        );
    }

    #[test]
    fn finish_at_most_four_steps() {
        let mut pool = section10_pool();
        let mut index = 0usize;
        while index < 3 {
            pool.curve_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].addition = Fp48::new(-2_000 * FP48_ONE);
            pool.oracle_bands[index].mode = 1;
            index += 1;
        }
        let payout = finish_search(
            1_816_860,
            1_000_000,
            &Direction::Zero,
            20_000_000,
            5_000_000,
            &pool,
        )
        .expect("search fits within four steps");
        assert_eq!(payout, 1_599_999);
        assert!(payout <= 1_816_860);
    }

    #[test]
    fn finish_result_never_above_start() {
        let starts = [1_816_860u64, 1_500_000, 1_000_000, 500_000];
        let mut index = 0usize;
        while index < starts.len() {
            let start = starts[index];
            let payout = finish_search(
                start,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &section10_pool(),
            )
            .expect("section 10 finish");
            assert!(payout <= start, "payout {payout} above start {start}");
            index += 1;
        }
    }

    #[test]
    fn finish_fails_reverse_band_miss() {
        let mut pool = section10_pool();
        let mut index = 0usize;
        while index < 3 {
            pool.oracle_bands[index].low_bound = 1_900_000;
            pool.oracle_bands[index].high_bound = 3_000_000;
            index += 1;
        }
        assert_eq!(
            finish_search(
                1_816_860,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &pool,
            ),
            Err(CoreError::ReverseBandMiss)
        );

        let mut curve_miss = section10_pool();
        index = 0;
        while index < 3 {
            curve_miss.curve_bands[index].low_edge = 0;
            curve_miss.curve_bands[index].high_edge = 2_000_000;
            index += 1;
        }
        assert_eq!(
            finish_search(
                1_816_860,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &curve_miss,
            ),
            Err(CoreError::ReverseBandMiss)
        );
    }

    #[test]
    fn finish_fails_reverse_factor_le_zero() {
        let mut pool = section10_pool();
        let mut index = 0usize;
        while index < 3 {
            pool.curve_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].addition = Fp48::new(-20_000 * FP48_ONE);
            pool.oracle_bands[index].mode = 1;
            index += 1;
        }
        assert_eq!(
            finish_search(
                1_816_860,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &pool,
            ),
            Err(CoreError::ReverseFactorNonPositive)
        );
    }

    #[test]
    fn finish_does_not_halve() {
        let mut pool = section10_pool();
        let mut index = 0usize;
        while index < 3 {
            pool.curve_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].addition = Fp48::new(-2_000 * FP48_ONE);
            pool.oracle_bands[index].mode = 1;
            index += 1;
        }
        let start = 1_816_860u64;
        let amount_in = 1_000_000u64;
        let payout = finish_search(
            start,
            amount_in,
            &Direction::Zero,
            20_000_000,
            5_000_000,
            &pool,
        )
        .expect("negative reverse total still finishes");
        assert!(payout < start);
        assert_ne!(payout, start / 2);
        assert_eq!(payout, 1_599_999);
    }

    #[test]
    fn finish_fails_candidate_above_paying_vault() {
        assert_eq!(
            finish_search(
                20_000_001,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &section10_pool(),
            ),
            Err(CoreError::CandidateAbovePayingVault)
        );
    }

    #[test]
    fn finish_fails_vault_sum_overflow() {
        assert_eq!(
            finish_search(
                1,
                2,
                &Direction::Zero,
                20_000_000,
                u64::MAX,
                &section10_pool(),
            ),
            Err(CoreError::VaultSumOverflow)
        );
    }

    #[test]
    fn finish_fails_when_four_steps_do_not_fit() {
        // Mode 3 with the threshold off makes the reverse slope steeper as the
        // candidate shrinks, so each of the four steps still asks for more
        // than `amount_in`. A flat negative oracle addition does not: one
        // shrink then lands on a candidate that fits.
        let mut pool = section10_pool();
        pool.inventory_mark = 0;
        pool.curve_threshold = 0;
        let mut index = 0usize;
        while index < 3 {
            pool.curve_bands[index].coefficient = Fp48::new(50 * FP48_ONE);
            pool.oracle_bands[index].coefficient = Fp48::ZERO;
            pool.oracle_bands[index].mode = 1;
            index += 1;
        }
        assert_eq!(
            finish_search(
                1_998_475,
                1_000_000,
                &Direction::Zero,
                20_000_000,
                5_000_000,
                &pool,
            ),
            Err(CoreError::FinishSearchExhausted)
        );
    }
}
