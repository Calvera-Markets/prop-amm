//! Spec §10 quote pipeline, stopping before finish.
//!
//! The pipeline selects the phase price, converts the input amount, adjusts
//! vault B by the inventory mark, selects bands, and builds the running
//! total from the ladder, curve, oracle, scan hit, scales, pair, bump, table
//! adjust, and trailing scale. It then converts that total into a factor and
//! a priced output. A present rules result may lower that output. Finish is
//! a later step.

use crate::constants::{CURVE_BAND_COUNT, ORACLE_BAND_COUNT, SCALE};
use crate::error::CoreError;
use crate::math::{
    ceil_div, curve_band_value, fp48, fp48_from_u64, oracle_band_value, phase_adjust, trunc_div,
    trunc_shr48, trunc_shr48_wide, Fp48, FP48_FRAC_BITS, FP48_ONE, I256,
};
use crate::quote::{
    CurveBand, Direction, OptionalRulesResult, OracleBand, PoolPhase, QuoteInput, QuoteOutput,
};

/// Basis-point divisor that turns the running total into the quote factor.
const FACTOR_DIVISOR: i128 = 10_000;

/// Divisor that converts a stored scale word into thousandths.
const SCALE_DIVISOR: i128 = 1_000;

/// Liquidity scale at or above this value multiplies the running total.
const LIQUIDITY_APPLY_MIN: u64 = 1_001;

/// Upper clamp on the quote-age bump, in basis points.
const BUMP_MAX: i128 = 1_000;

/// Low 16 bits of the stored base addend.
const BASE_ADDEND_MASK: u64 = 0xffff;

/// Low 32 bits of the packed quote divisor.
const QUOTE_DIVISOR_LOW_MASK: u64 = 0xffff_ffff;

/// Price one [`QuoteInput`] through the spec §10 pipeline.
///
/// The returned amount is the priced output after the optional rules result
/// and before finish. Every fail condition named in the pipeline returns a
/// typed [`CoreError`].
pub fn quote_pipeline(input: &QuoteInput<'_>) -> Result<QuoteOutput, CoreError> {
    let converted = convert_checked(input)?;
    let inventory = mark_and_check_vaults(input, &converted)?;
    let selected = select_bands(input, inventory.curve_key, converted.narrowed)?;
    let output = price_after_bands(input, &converted, &inventory, &selected)?;
    Ok(QuoteOutput { amount_out: output })
}

struct ConvertedTrade {
    price: Fp48,
    trade_step: i64,
    narrowed: i64,
    signed_step: i64,
    signed_narrowed: i64,
}

struct SelectedBands {
    curve: CurveBand,
    oracle: OracleBand,
}

fn convert_checked(input: &QuoteInput<'_>) -> Result<ConvertedTrade, CoreError> {
    let price = select_price(input)?;
    if price.raw() <= 0 {
        return Err(CoreError::NonPositivePrice);
    }
    if input.amount_in > i64::MAX as u64 {
        return Err(CoreError::AmountExceedsSignedMax);
    }
    let converted = convert_direction(input, price)?;
    if converted.trade_step < 0 {
        Err(CoreError::NegativeTradeStep)
    } else {
        Ok(converted)
    }
}

fn mark_and_check_vaults(
    input: &QuoteInput<'_>,
    converted: &ConvertedTrade,
) -> Result<MarkAdjustedVault, CoreError> {
    let inventory = mark_adjusted_vault_b(input, converted.signed_step)?;
    check_vault_a(input, converted.narrowed)?;
    Ok(inventory)
}

fn select_bands(
    input: &QuoteInput<'_>,
    curve_key: i64,
    narrowed: i64,
) -> Result<SelectedBands, CoreError> {
    let curve = select_curve_band(&input.pool.curve_bands, curve_key)?;
    let oracle = select_oracle_band(&input.pool.oracle_bands, narrowed)?;
    Ok(SelectedBands { curve, oracle })
}

fn price_after_bands(
    input: &QuoteInput<'_>,
    converted: &ConvertedTrade,
    inventory: &MarkAdjustedVault,
    selected: &SelectedBands,
) -> Result<u64, CoreError> {
    let total = build_total(input, converted, inventory, selected)?;
    if total.raw() < 0 {
        Err(CoreError::NegativeTotal)
    } else {
        payout_from_total(input, converted, total)
    }
}

fn build_total(
    input: &QuoteInput<'_>,
    converted: &ConvertedTrade,
    inventory: &MarkAdjustedVault,
    selected: &SelectedBands,
) -> Result<Fp48, CoreError> {
    let base = base_addends(input, converted, inventory, selected)?;
    let scaled = apply_coefficient_and_scales(input, base)?;
    apply_pair_and_age(input, scaled)
}

fn base_addends(
    input: &QuoteInput<'_>,
    converted: &ConvertedTrade,
    inventory: &MarkAdjustedVault,
    selected: &SelectedBands,
) -> Result<Fp48, CoreError> {
    let phase = phase_adjust(
        input.vault_a,
        input.vault_b,
        &input.direction,
        converted.signed_step,
        converted.signed_narrowed,
        converted.price,
        input.ladder,
    )?;
    let trade_step_u = i64_to_u64(converted.trade_step)?;
    let curve = curve_band_value(
        inventory.abs_before,
        inventory.abs_after,
        trade_step_u,
        input.pool.divisors,
        input.pool.curve_threshold,
        selected.curve,
    )?;
    let oracle = oracle_band_value(converted.trade_step, &input.pool.divisors, &selected.oracle)?;
    let with_curve = add_fp48(phase, curve)?;
    let total = add_fp48(with_curve, oracle)?;
    apply_scan_addend(input, total)
}

fn apply_scan_addend(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    if scan_hit(input) {
        Ok(total)
    } else {
        let addend = input.pool.base_addend & BASE_ADDEND_MASK;
        add_fp48(total, fp48_u64(addend)?)
    }
}

fn apply_coefficient_and_scales(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    let scaled = apply_scale_coefficient(total, input.pool.scale_coefficient)?;
    let late = apply_late_scale(input, scaled)?;
    let directed = apply_direction_scale(input, late)?;
    apply_liquidity_if_needed(input, directed)
}

fn apply_late_scale(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    if input.table_adjust.raw() > 0 {
        let late = scale_thousandths(input.pool.late_scale)?;
        add_fp48(total, late)
    } else {
        Ok(total)
    }
}

fn apply_direction_scale(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    let side_scale = direction_scale(input);
    if side_scale >= 1 && (phase_at_least_direction_scales(&input.pool.phase) || !scan_hit(input)) {
        add_fp48(total, scale_thousandths(side_scale)?)
    } else {
        Ok(total)
    }
}

fn apply_liquidity_if_needed(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    if input.liquidity_scale >= LIQUIDITY_APPLY_MIN {
        apply_liquidity_scale(total, input.liquidity_scale)
    } else {
        Ok(total)
    }
}

fn apply_pair_and_age(input: &QuoteInput<'_>, total: Fp48) -> Result<Fp48, CoreError> {
    let paired = apply_pair(total, input.side_pair, input.pair_flag)?;
    let bump = quote_age_bump(input.pool.quote_divisor, input.quote_age)?;
    let with_table = add_fp48(paired, input.table_adjust)?;
    let with_bump = add_fp48(with_table, bump)?;
    add_fp48(with_bump, fp48(input.trailing_scale as i128)?)
}

fn payout_from_total(
    input: &QuoteInput<'_>,
    converted: &ConvertedTrade,
    total: Fp48,
) -> Result<u64, CoreError> {
    let factor = quote_factor(total)?;
    let priced = priced_output(input, converted.price, factor, converted.narrowed)?;
    apply_rules_result(priced, &input.rules_result)
}

struct MarkAdjustedVault {
    abs_before: u64,
    abs_after: u64,
    curve_key: i64,
}

fn select_price(input: &QuoteInput<'_>) -> Result<Fp48, CoreError> {
    match input.pool.phase {
        PoolPhase::LiveQuotes => Ok(input.pool.live_price),
        PoolPhase::Created | PoolPhase::DirectionScalesSet => Ok(input.pool.published_price),
    }
}

fn convert_direction(input: &QuoteInput<'_>, price: Fp48) -> Result<ConvertedTrade, CoreError> {
    let amount = u64_to_i64(input.amount_in)?;
    let (trade_step, narrowed) = match input.direction {
        Direction::Zero => {
            let product = mul_u64_fp48(input.amount_in, price)?;
            let narrowed = i128_to_i64(trunc_shr48(product.raw())?)?;
            (amount, narrowed)
        }
        Direction::One => {
            let shifted = fp48_from_u64(input.amount_in)?;
            let trade = trunc_div(shifted, price.raw())?;
            (i128_to_i64(trade)?, amount)
        }
    };
    let (signed_step, signed_narrowed) = match input.direction {
        Direction::Zero => (trade_step, narrowed),
        Direction::One => (checked_neg_i64(trade_step)?, checked_neg_i64(narrowed)?),
    };
    Ok(ConvertedTrade {
        price,
        trade_step,
        narrowed,
        signed_step,
        signed_narrowed,
    })
}

fn mark_adjusted_vault_b(
    input: &QuoteInput<'_>,
    signed_step: i64,
) -> Result<MarkAdjustedVault, CoreError> {
    let vault_b = u64_to_i64(input.vault_b)?;
    let mark = u64_to_i64(input.pool.inventory_mark)?;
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

fn check_vault_a(input: &QuoteInput<'_>, narrowed: i64) -> Result<(), CoreError> {
    match input.direction {
        Direction::Zero => {
            let vault_a = u64_to_i64(input.vault_a)?;
            if narrowed > vault_a {
                Err(CoreError::OutOfRange)
            } else {
                Ok(())
            }
        }
        Direction::One => {
            let vault_a = u64_to_i64(input.vault_a)?;
            let _sum = checked_add_i64(vault_a, narrowed)?;
            Ok(())
        }
    }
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
        None => Err(CoreError::MissingCurveBand),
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
        None => Err(CoreError::MissingOracleBand),
    }
}

fn scan_hit(input: &QuoteInput<'_>) -> bool {
    input.program_header_scan_hit
}

fn apply_scale_coefficient(total: Fp48, coefficient: i64) -> Result<Fp48, CoreError> {
    let coeff = fp48(coefficient as i128)?;
    let scaled_coeff = mul_fp48(coeff, Fp48::new(SCALE))?;
    let base = if total.raw() > 0 { total } else { Fp48::ZERO };
    let product = mul_fp48(base, scaled_coeff)?;
    if product.raw() > total.raw() {
        Ok(product)
    } else {
        Ok(total)
    }
}

fn scale_thousandths(value: i64) -> Result<Fp48, CoreError> {
    mul_fp48(fp48(value as i128)?, Fp48::new(SCALE))
}

fn direction_scale(input: &QuoteInput<'_>) -> i64 {
    match input.direction {
        Direction::Zero => input.pool.direction_scale_0,
        Direction::One => input.pool.direction_scale_1,
    }
}

fn phase_at_least_direction_scales(phase: &PoolPhase) -> bool {
    match phase {
        PoolPhase::Created => false,
        PoolPhase::DirectionScalesSet | PoolPhase::LiveQuotes => true,
    }
}

fn apply_liquidity_scale(total: Fp48, liquidity_scale: u64) -> Result<Fp48, CoreError> {
    let liq = mul_fp48(fp48_u64(liquidity_scale)?, Fp48::new(SCALE))?;
    let scaled = mul_fp48(total, liq)?;
    if scaled.raw() > total.raw() {
        Ok(scaled)
    } else {
        Ok(total)
    }
}

fn apply_pair(total: Fp48, side_pair: Fp48, pair_flag: bool) -> Result<Fp48, CoreError> {
    if pair_flag {
        if side_pair.raw() > FP48_ONE || side_pair.raw() < 0 {
            Err(CoreError::SidePairOutOfRange)
        } else {
            let keep = checked_sub_i128(FP48_ONE, side_pair.raw())?;
            mul_fp48(total, Fp48::new(keep))
        }
    } else if side_pair.raw() < 0 {
        Err(CoreError::NegativeSidePair)
    } else {
        add_fp48(total, side_pair)
    }
}

fn quote_age_bump(quote_divisor: u64, quote_age: u64) -> Result<Fp48, CoreError> {
    let low = quote_divisor & QUOTE_DIVISOR_LOW_MASK;
    let half = ceil_div(fp48_from_u64(low)?, SCALE_DIVISOR)?;
    let age = fp48_from_u64(quote_age)?;
    let product = I256::mul_i128(half, age)?;
    let raw = trunc_shr48_wide(product)?;
    let max = fp48(BUMP_MAX)?;
    let clamped = if raw < 0 {
        0
    } else if raw > max.raw() {
        max.raw()
    } else {
        raw
    };
    Ok(Fp48::new(clamped))
}

fn quote_factor(total: Fp48) -> Result<Fp48, CoreError> {
    let quot = ceil_div(total.raw(), FACTOR_DIVISOR)?;
    let factor = checked_add_i128(quot, FP48_ONE)?;
    Ok(Fp48::new(factor))
}

fn priced_output(
    input: &QuoteInput<'_>,
    price: Fp48,
    factor: Fp48,
    narrowed: i64,
) -> Result<u64, CoreError> {
    let output = match input.direction {
        Direction::Zero => {
            let priced = narrowed;
            let shifted = I256::from_i128(priced as i128).checked_shl(FP48_FRAC_BITS)?;
            trunc_div_wide_to_i128(shifted, factor.raw())?
        }
        Direction::One => {
            let denom = mul_fp48(factor, price)?;
            if denom.raw() <= 0 {
                return Err(CoreError::NonPositiveDenominator);
            }
            let shifted = fp48_from_u64(input.amount_in)?;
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

fn apply_rules_result(priced: u64, rules: &OptionalRulesResult) -> Result<u64, CoreError> {
    match rules {
        OptionalRulesResult::Absent => Ok(priced),
        OptionalRulesResult::Present(amount) => {
            if *amount > priced {
                Err(CoreError::RulesResultAbovePriced)
            } else {
                Ok(*amount)
            }
        }
    }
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

fn fp48_u64(value: u64) -> Result<Fp48, CoreError> {
    Ok(Fp48::new(fp48_from_u64(value)?))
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

fn checked_sub_i128(lhs: i128, rhs: i128) -> Result<i128, CoreError> {
    match lhs.checked_sub(rhs) {
        Some(diff) => Ok(diff),
        None => Err(CoreError::Overflow),
    }
}

#[cfg(test)]
mod tests {
    use super::quote_pipeline;
    use crate::error::CoreError;
    use crate::math::{Fp48, FP48_ONE};
    use crate::quote::{
        CurveBand, Direction, DivisorPair, LadderPair, OptionalRulesResult, OracleBand, PoolPhase,
        QuoteInput, QuotePoolFields,
    };

    fn zero_curve_band() -> CurveBand {
        CurveBand {
            coefficient: Fp48::ZERO,
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn zero_oracle_band() -> OracleBand {
        OracleBand {
            coefficient: Fp48::ZERO,
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 1,
            _pad: [0; 7],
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

    fn zero_total_pool() -> QuotePoolFields {
        QuotePoolFields {
            phase: PoolPhase::Created,
            published_price: Fp48::new(2 * FP48_ONE),
            live_price: Fp48::ZERO,
            inventory_mark: 0,
            curve_threshold: 0,
            curve_bands: [zero_curve_band(); 3],
            oracle_bands: [zero_oracle_band(); 3],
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

    fn neutral_input<'a>(
        ladder: &'a [LadderPair; 10],
        direction: Direction,
        amount_in: u64,
        vault_a: u64,
        vault_b: u64,
    ) -> QuoteInput<'a> {
        QuoteInput {
            amount_in,
            direction,
            vault_a,
            vault_b,
            pool: zero_total_pool(),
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
    fn pipeline_direction0_and_direction1_zero_total() {
        let ladder = zero_ladder();
        let direction0 = quote_pipeline(&neutral_input(
            &ladder,
            Direction::Zero,
            1_000_000,
            20_000_000,
            5_000_000,
        ));
        assert_eq!(
            direction0,
            Ok(crate::quote::QuoteOutput {
                amount_out: 2_000_000
            })
        );

        let direction1 = quote_pipeline(&neutral_input(
            &ladder,
            Direction::One,
            2_000_000,
            10_000_000,
            5_000_000,
        ));
        assert_eq!(
            direction1,
            Ok(crate::quote::QuoteOutput {
                amount_out: 1_000_000
            })
        );
    }

    #[test]
    fn pipeline_total_25bps_output_1995012() {
        let ladder = zero_ladder();
        let mut input = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        input.trailing_scale = 25;
        let output = quote_pipeline(&input);
        assert_eq!(
            output,
            Ok(crate::quote::QuoteOutput {
                amount_out: 1_995_012
            })
        );
    }

    #[test]
    fn pipeline_fails_nonpositive_price() {
        let ladder = zero_ladder();
        let mut zero = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        zero.pool.published_price = Fp48::ZERO;
        assert_eq!(quote_pipeline(&zero), Err(CoreError::NonPositivePrice));

        let mut negative =
            neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        negative.pool.published_price = Fp48::new(-FP48_ONE);
        assert_eq!(quote_pipeline(&negative), Err(CoreError::NonPositivePrice));

        let mut live = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        live.pool.phase = PoolPhase::LiveQuotes;
        live.pool.live_price = Fp48::ZERO;
        live.pool.published_price = Fp48::new(2 * FP48_ONE);
        assert_eq!(quote_pipeline(&live), Err(CoreError::NonPositivePrice));
    }

    #[test]
    fn pipeline_fails_missing_band() {
        let ladder = zero_ladder();
        let mut missing_curve =
            neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        let mut index = 0usize;
        while index < 3 {
            missing_curve.pool.curve_bands[index].low_edge = 10_000_000;
            missing_curve.pool.curve_bands[index].high_edge = 20_000_000;
            index += 1;
        }
        assert_eq!(
            quote_pipeline(&missing_curve),
            Err(CoreError::MissingCurveBand)
        );

        let mut missing_oracle =
            neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        index = 0;
        while index < 3 {
            missing_oracle.pool.oracle_bands[index].low_bound = 10_000_000;
            missing_oracle.pool.oracle_bands[index].high_bound = 20_000_000;
            index += 1;
        }
        assert_eq!(
            quote_pipeline(&missing_oracle),
            Err(CoreError::MissingOracleBand)
        );
    }

    #[test]
    fn pipeline_larger_total_never_larger_output() {
        let ladder = zero_ladder();
        let totals = [0i64, 25, 50, 100, 250, 1_000];
        let mut previous = u64::MAX;
        let mut index = 0usize;
        while index < totals.len() {
            let mut input =
                neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
            input.trailing_scale = totals[index];
            let output = quote_pipeline(&input).expect("positive totals quote");
            assert!(
                output.amount_out <= previous,
                "total {} produced {} after {}",
                totals[index],
                output.amount_out,
                previous
            );
            previous = output.amount_out;
            index += 1;
        }
    }

    #[test]
    fn pipeline_neutral_extension_inputs() {
        let ladder = zero_ladder();
        let input = QuoteInput {
            amount_in: 1_000_000,
            direction: Direction::Zero,
            vault_a: 20_000_000,
            vault_b: 5_000_000,
            pool: zero_total_pool(),
            ladder: &ladder,
            table_adjust: Fp48::new(0),
            program_header_scan_hit: false,
            side_pair: Fp48::new(0),
            pair_flag: false,
            quote_age: 17,
            trailing_scale: 0,
            liquidity_scale: 1_000,
            rules_result: OptionalRulesResult::Absent,
        };
        assert_eq!(input.table_adjust, Fp48::ZERO);
        assert!(!input.program_header_scan_hit);
        assert_eq!(input.side_pair, Fp48::ZERO);
        assert!(!input.pair_flag);
        assert_eq!(input.trailing_scale, 0);
        assert_eq!(input.liquidity_scale, 1_000);
        assert_eq!(input.rules_result, OptionalRulesResult::Absent);

        let output = quote_pipeline(&input).expect("neutral inputs quote");
        assert_eq!(output.amount_out, 2_000_000);
    }

    #[test]
    fn pipeline_fails_negative_total() {
        let ladder = zero_ladder();
        let mut input = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        input.trailing_scale = -1;
        assert_eq!(quote_pipeline(&input), Err(CoreError::NegativeTotal));
    }

    #[test]
    fn pipeline_scan_hit_skips_base_addend() {
        let ladder = zero_ladder();
        let mut miss = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        miss.pool.base_addend = 25;
        miss.program_header_scan_hit = false;
        let missed = quote_pipeline(&miss).expect("scan miss");
        assert_eq!(missed.amount_out, 1_995_012);

        let mut hit = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        hit.pool.base_addend = 25;
        hit.program_header_scan_hit = true;
        let hit_out = quote_pipeline(&hit).expect("scan hit");
        assert_eq!(hit_out.amount_out, 2_000_000);
    }

    #[test]
    fn pipeline_rules_result_cannot_exceed_priced() {
        let ladder = zero_ladder();
        let mut input = neutral_input(&ladder, Direction::Zero, 1_000_000, 20_000_000, 5_000_000);
        input.rules_result = OptionalRulesResult::Present(1_999_999);
        assert_eq!(
            quote_pipeline(&input),
            Ok(crate::quote::QuoteOutput {
                amount_out: 1_999_999
            })
        );

        input.rules_result = OptionalRulesResult::Present(2_000_001);
        assert_eq!(
            quote_pipeline(&input),
            Err(CoreError::RulesResultAbovePriced)
        );
    }
}
