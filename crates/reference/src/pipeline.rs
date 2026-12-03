//! Exact-rational spec §10 quote pipeline, stopping before finish.
//!
//! Rounding follows the same named operations as the core pipeline. The
//! result is the priced amount before finish, or a typed failure.

use num_bigint::BigInt;
use num_traits::{Signed, Zero};

use crate::{
    ceil_div, curve_band_value, fp48, oracle_band_value, trunc_div, trunc_shr48,
    CurveBandValueInput, ReferenceError, FP48_BITS, SCALE,
};

const FACTOR_DIVISOR: i64 = 10_000;
const SCALE_DIVISOR: i64 = 1_000;
const LIQUIDITY_APPLY_MIN: u64 = 1_001;
const BUMP_MAX: i64 = 1_000;
const BASE_ADDEND_MASK: u64 = 0xffff;
const QUOTE_DIVISOR_LOW_MASK: u64 = 0xffff_ffff;
const LADDER_KEY_LIMIT: i64 = 50_001;
const LADDER_KEY_SCALE: i64 = -31_072;
const LADDER_VALUE_DIVISOR: i64 = 10;
const SIGNED_MAX: u64 = i64::MAX as u64;

/// One curve band in the reference pipeline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceCurveBand {
    /// Curve coefficient, raw `fp48`.
    pub coefficient: BigInt,
    /// Signed low edge.
    pub low_edge: i64,
    /// Signed high edge.
    pub high_edge: i64,
    /// Mode `0` through `3`.
    pub mode: u8,
}

/// One oracle band in the reference pipeline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceOracleBand {
    /// Oracle coefficient, raw `fp48`.
    pub coefficient: BigInt,
    /// Subtraction, raw `fp48`.
    pub subtraction: BigInt,
    /// Addition, raw `fp48`.
    pub addition: BigInt,
    /// Unsigned low bound.
    pub low_bound: u64,
    /// Unsigned high bound.
    pub high_bound: u64,
    /// Mode `0` through `3`.
    pub mode: u8,
}

/// Frozen quote inputs for the reference pipeline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceQuoteInput {
    /// Input amount.
    pub amount_in: u64,
    /// `0` or `1`.
    pub direction: u8,
    /// Vault A balance.
    pub vault_a: u64,
    /// Vault B balance.
    pub vault_b: u64,
    /// Packed phase `0`, `1`, or `2`.
    pub phase: u64,
    /// Published price, raw `fp48`.
    pub published_price: BigInt,
    /// Live price, raw `fp48`.
    pub live_price: BigInt,
    /// Inventory mark.
    pub inventory_mark: u64,
    /// Curve threshold word. Zero turns the tangent path off.
    pub curve_threshold: u64,
    /// Three curve bands.
    pub curve_bands: [ReferenceCurveBand; 3],
    /// Three oracle bands.
    pub oracle_bands: [ReferenceOracleBand; 3],
    /// First divisor half.
    pub divisor_first: i64,
    /// Second divisor half.
    pub divisor_second: i64,
    /// Base addend.
    pub base_addend: u64,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Late scale.
    pub late_scale: i64,
    /// Packed quote divisor.
    pub quote_divisor: u64,
    /// Direction-0 scale.
    pub direction_scale_0: i64,
    /// Direction-1 scale.
    pub direction_scale_1: i64,
    /// Ten ladder pairs.
    pub ladder: [(u64, i64); 10],
    /// Table adjust, raw `fp48`.
    pub table_adjust: BigInt,
    /// Program-header scan hit.
    pub program_header_scan_hit: bool,
    /// Side pair, raw `fp48`.
    pub side_pair: BigInt,
    /// Pair flag.
    pub pair_flag: bool,
    /// Quote age in slots.
    pub quote_age: u64,
    /// Trailing scale.
    pub trailing_scale: i64,
    /// Liquidity scale.
    pub liquidity_scale: u64,
    /// Optional rules result.
    pub rules_result: Option<u64>,
}

/// Price one reference input through the spec §10 pipeline, before finish.
pub fn quote_pipeline(input: &ReferenceQuoteInput) -> Result<BigInt, ReferenceError> {
    let price = select_price(input);
    if !price.is_positive() {
        return Err(ReferenceError::NonPositivePrice);
    }
    if input.amount_in > SIGNED_MAX {
        return Err(ReferenceError::AmountExceedsSignedMax);
    }
    if input.direction > 1 {
        return Err(ReferenceError::SignedOverflow);
    }

    let (trade_step, narrowed) = convert_direction(input, &price)?;
    if trade_step.is_negative() {
        return Err(ReferenceError::NegativeTradeStep);
    }

    let signed_step = if input.direction == 0 {
        trade_step.clone()
    } else {
        -&trade_step
    };
    let signed_narrowed = if input.direction == 0 {
        narrowed.clone()
    } else {
        -&narrowed
    };

    let vault_b = signed_u64(input.vault_b)?;
    let mark = signed_u64(input.inventory_mark)?;
    let before = vault_b - mark;
    let after = &before + &signed_step;
    check_vault_a(input, &narrowed)?;

    let curve_key = abs_int(&after) - abs_int(&before);
    let curve_band = select_curve_band(&input.curve_bands, &curve_key)?;
    let oracle_band = select_oracle_band(&input.oracle_bands, &narrowed)?;

    let phase = phase_adjust(
        input.vault_a,
        input.vault_b,
        input.direction,
        &signed_step,
        &signed_narrowed,
        &price,
        &input.ladder,
    )?;
    let curve = curve_band_value(CurveBandValueInput {
        abs_before: abs_int(&before),
        abs_after: abs_int(&after),
        trade_step: trade_step.clone(),
        divisor_first: BigInt::from(input.divisor_first),
        divisor_second: BigInt::from(input.divisor_second),
        threshold: BigInt::from(input.curve_threshold),
        mode: curve_band.mode,
        coefficient: curve_band.coefficient.clone(),
    })?;
    let oracle = oracle_band_value(
        trade_step.clone(),
        input.divisor_first,
        input.divisor_second,
        oracle_band.mode,
        oracle_band.coefficient.clone(),
        oracle_band.subtraction.clone(),
        oracle_band.addition.clone(),
    )?;

    let mut total = phase + curve + oracle;
    let scan_hit = input.program_header_scan_hit;
    if !scan_hit {
        total += fp48(input.base_addend & BASE_ADDEND_MASK);
    }

    total = apply_scale_coefficient(total, input.scale_coefficient);
    if input.table_adjust.is_positive() {
        total += scale_thousandths(input.late_scale);
    }

    let side_scale = if input.direction == 0 {
        input.direction_scale_0
    } else {
        input.direction_scale_1
    };
    if side_scale >= 1 && (input.phase >= 1 || !scan_hit) {
        total += scale_thousandths(side_scale);
    }

    if input.liquidity_scale >= LIQUIDITY_APPLY_MIN {
        total = apply_liquidity_scale(total, input.liquidity_scale);
    }

    total = apply_pair(total, &input.side_pair, input.pair_flag)?;

    let bump = quote_age_bump(input.quote_divisor, input.quote_age)?;
    total += &input.table_adjust;
    total += bump;
    total += fp48(input.trailing_scale);

    if total.is_negative() {
        return Err(ReferenceError::NegativeTotal);
    }

    let factor = ceil_div(total, FACTOR_DIVISOR)? + fp48(1);
    let priced = priced_output(input, &price, &factor, &narrowed)?;
    apply_rules_result(priced, input.rules_result)
}

fn select_price(input: &ReferenceQuoteInput) -> BigInt {
    if input.phase >= 2 {
        input.live_price.clone()
    } else {
        input.published_price.clone()
    }
}

fn convert_direction(
    input: &ReferenceQuoteInput,
    price: &BigInt,
) -> Result<(BigInt, BigInt), ReferenceError> {
    if input.direction == 0 {
        let product = BigInt::from(input.amount_in) * price;
        Ok((BigInt::from(input.amount_in), trunc_shr48(product)))
    } else {
        let shifted = fp48(input.amount_in);
        let trade = trunc_div(shifted, price.clone())?;
        Ok((trade, BigInt::from(input.amount_in)))
    }
}

fn check_vault_a(input: &ReferenceQuoteInput, narrowed: &BigInt) -> Result<(), ReferenceError> {
    let vault_a = signed_u64(input.vault_a)?;
    if input.direction == 0 {
        if narrowed > &vault_a {
            Err(ReferenceError::SignedOverflow)
        } else {
            Ok(())
        }
    } else {
        let sum = vault_a + narrowed;
        if sum > BigInt::from(i64::MAX) || sum < BigInt::from(i64::MIN) {
            Err(ReferenceError::SignedOverflow)
        } else {
            Ok(())
        }
    }
}

fn select_curve_band(
    bands: &[ReferenceCurveBand; 3],
    curve_key: &BigInt,
) -> Result<ReferenceCurveBand, ReferenceError> {
    let mut index = 0usize;
    let mut selected = None;
    while index < 3 {
        let band = &bands[index];
        if selected.is_none()
            && curve_key >= &BigInt::from(band.low_edge)
            && curve_key <= &BigInt::from(band.high_edge)
        {
            selected = Some(band.clone());
        }
        index += 1;
    }
    match selected {
        Some(band) => Ok(band),
        None => Err(ReferenceError::MissingCurveBand),
    }
}

fn select_oracle_band(
    bands: &[ReferenceOracleBand; 3],
    narrowed: &BigInt,
) -> Result<ReferenceOracleBand, ReferenceError> {
    let mut index = 0usize;
    let mut selected = None;
    while index < 3 {
        let band = &bands[index];
        if selected.is_none() && !narrowed.is_negative() {
            let size = narrowed.clone();
            if size >= BigInt::from(band.low_bound) && size <= BigInt::from(band.high_bound) {
                selected = Some(band.clone());
            }
        }
        index += 1;
    }
    match selected {
        Some(band) => Ok(band),
        None => Err(ReferenceError::MissingOracleBand),
    }
}

fn apply_scale_coefficient(total: BigInt, coefficient: i64) -> BigInt {
    let coeff = fp48(coefficient);
    let scaled_coeff = trunc_shr48(coeff * SCALE);
    let base = if total.is_positive() {
        total.clone()
    } else {
        BigInt::from(0)
    };
    let product = trunc_shr48(base * scaled_coeff);
    if product > total {
        product
    } else {
        total
    }
}

fn scale_thousandths(value: i64) -> BigInt {
    trunc_shr48(fp48(value) * SCALE)
}

fn apply_liquidity_scale(total: BigInt, liquidity_scale: u64) -> BigInt {
    let liq = trunc_shr48(fp48(liquidity_scale) * SCALE);
    let scaled = trunc_shr48(&total * liq);
    if scaled > total {
        scaled
    } else {
        total
    }
}

fn apply_pair(
    total: BigInt,
    side_pair: &BigInt,
    pair_flag: bool,
) -> Result<BigInt, ReferenceError> {
    if pair_flag {
        let one = fp48(1);
        if side_pair > &one || side_pair.is_negative() {
            Err(ReferenceError::SidePairOutOfRange)
        } else {
            Ok(trunc_shr48(total * (one - side_pair)))
        }
    } else if side_pair.is_negative() {
        Err(ReferenceError::NegativeSidePair)
    } else {
        Ok(total + side_pair)
    }
}

fn quote_age_bump(quote_divisor: u64, quote_age: u64) -> Result<BigInt, ReferenceError> {
    let low = quote_divisor & QUOTE_DIVISOR_LOW_MASK;
    let half = ceil_div(fp48(low), SCALE_DIVISOR)?;
    let bump = trunc_shr48(half * fp48(quote_age));
    let max = fp48(BUMP_MAX);
    if bump.is_negative() {
        Ok(BigInt::from(0))
    } else if bump > max {
        Ok(max)
    } else {
        Ok(bump)
    }
}

fn priced_output(
    input: &ReferenceQuoteInput,
    price: &BigInt,
    factor: &BigInt,
    narrowed: &BigInt,
) -> Result<BigInt, ReferenceError> {
    let output = if input.direction == 0 {
        trunc_div(narrowed << FP48_BITS, factor.clone())?
    } else {
        let denom = trunc_shr48(factor * price);
        if !denom.is_positive() {
            return Err(ReferenceError::NonPositiveDenominator);
        }
        trunc_div(fp48(input.amount_in), denom)?
    };
    if output.is_negative() {
        Err(ReferenceError::NegativeOutput)
    } else if output > BigInt::from(u64::MAX) {
        Err(ReferenceError::SignedOverflow)
    } else {
        Ok(output)
    }
}

fn apply_rules_result(priced: BigInt, rules: Option<u64>) -> Result<BigInt, ReferenceError> {
    match rules {
        None => Ok(priced),
        Some(amount) => {
            let amount = BigInt::from(amount);
            if amount > priced {
                Err(ReferenceError::RulesResultAbovePriced)
            } else {
                Ok(amount)
            }
        }
    }
}

fn phase_adjust(
    vault_a: u64,
    vault_b: u64,
    direction: u8,
    signed_trade_step: &BigInt,
    signed_narrowed: &BigInt,
    price: &BigInt,
    ladder: &[(u64, i64); 10],
) -> Result<BigInt, ReferenceError> {
    let key = ladder_lookup_key(
        vault_a,
        vault_b,
        direction,
        signed_trade_step,
        signed_narrowed,
        price,
    )?;
    let interpolated = interpolate_ladder(ladder, &key)?;
    convert_interpolated(&interpolated)
}

fn ladder_lookup_key(
    vault_a: u64,
    vault_b: u64,
    direction: u8,
    signed_trade_step: &BigInt,
    signed_narrowed: &BigInt,
    price: &BigInt,
) -> Result<BigInt, ReferenceError> {
    let a = signed_u64(vault_b)? + signed_trade_step;
    let b = signed_u64(vault_a)? - signed_narrowed;
    let a_fp = fp48(a);
    let b_fp = fp48(b);
    let product = trunc_shr48(&a_fp * price);
    let key = if (direction == 1 && product > b_fp) || (direction == 0 && product < b_fp) {
        BigInt::from(0)
    } else {
        let sum = &product + &b_fp;
        let mut diff = &product - &b_fp;
        if direction == 0 {
            diff = -diff;
        }
        if sum.is_zero() {
            return Err(ReferenceError::DivisionByZero);
        }
        let quot = trunc_div(diff << FP48_BITS, sum)?;
        let scaled = trunc_shr48(quot * fp48(LADDER_KEY_SCALE));
        trunc_shr48(scaled)
    };
    if key.is_negative() || key >= BigInt::from(LADDER_KEY_LIMIT) {
        Err(ReferenceError::LadderKeyOutOfRange)
    } else {
        Ok(key)
    }
}

fn interpolate_ladder(ladder: &[(u64, i64); 10], key: &BigInt) -> Result<BigInt, ReferenceError> {
    if key.is_negative() {
        return Err(ReferenceError::LadderKeyOutOfRange);
    }
    let first = ladder[0];
    if key < &BigInt::from(first.0) {
        return Ok(BigInt::from(0));
    }
    let last = ladder[9];
    if key >= &BigInt::from(last.0) {
        return Ok(BigInt::from(last.1));
    }

    let mut index = 0usize;
    let mut found = false;
    let mut left = first;
    let mut right = ladder[1];
    while index < 9 {
        let lo = ladder[index];
        let hi = ladder[index + 1];
        if key >= &BigInt::from(lo.0) && key < &BigInt::from(hi.0) {
            left = lo;
            right = hi;
            found = true;
        }
        index += 1;
    }
    if !found {
        return Err(ReferenceError::LadderKeyOutOfRange);
    }
    interpolate_bracket(left, right, key)
}

fn interpolate_bracket(
    left: (u64, i64),
    right: (u64, i64),
    key: &BigInt,
) -> Result<BigInt, ReferenceError> {
    if right.0 <= left.0 {
        return Err(ReferenceError::DivisionByZero);
    }
    let delta_value = BigInt::from(right.1) - BigInt::from(left.1);
    let delta_key = BigInt::from(right.0) - BigInt::from(left.0);
    let offset = key - BigInt::from(left.0);
    let product = delta_value * &offset;
    let quotient = trunc_div(product.clone(), delta_key.clone())?;
    let remainder = product % delta_key;
    let mut interpolated = BigInt::from(left.1) + quotient;
    if interpolated.is_positive() && !remainder.is_zero() {
        interpolated += 1;
    }
    Ok(interpolated)
}

fn convert_interpolated(interpolated: &BigInt) -> Result<BigInt, ReferenceError> {
    let shifted = interpolated << FP48_BITS;
    if interpolated.is_positive() {
        ceil_div(shifted, LADDER_VALUE_DIVISOR)
    } else {
        trunc_div(shifted, LADDER_VALUE_DIVISOR)
    }
}

fn signed_u64(value: u64) -> Result<BigInt, ReferenceError> {
    if value > SIGNED_MAX {
        Err(ReferenceError::SignedOverflow)
    } else {
        Ok(BigInt::from(value))
    }
}

fn abs_int(value: &BigInt) -> BigInt {
    if value.is_negative() {
        -value
    } else {
        value.clone()
    }
}
