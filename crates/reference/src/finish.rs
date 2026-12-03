//! Exact-rational spec §10 finish search.
//!
//! The reverse total is the reverse curve value plus the reverse oracle
//! value. A positive reverse total is scaled with coefficient `1_000`. A
//! negative reverse total is converted with signed `ceil_div`. The search
//! runs at most four steps and replaces a candidate with
//! `trunc_div(candidate * amount_in, reverse_amount + 1)`.

use num_bigint::BigInt;
use num_traits::Signed;

use crate::pipeline::{ReferenceCurveBand, ReferenceOracleBand};
use crate::{
    ceil_div, curve_band_value, fp48, oracle_band_value, trunc_div, trunc_shr48,
    CurveBandValueInput, ReferenceError, FP48_BITS, SCALE,
};

const FINISH_COEFFICIENT: i64 = 1_000;
const FACTOR_DIVISOR: i64 = 10_000;
const FINISH_STEP_LIMIT: u8 = 4;
const SIGNED_MAX: u64 = i64::MAX as u64;

/// Pool fields the reverse quote reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceFinishPool {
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
}

/// Reverse-quote `start` and return the payout amount.
pub fn finish_search(
    start: u64,
    amount_in: u64,
    direction: u8,
    vault_a: u64,
    vault_b: u64,
    pool: &ReferenceFinishPool,
) -> Result<BigInt, ReferenceError> {
    let price = select_price(pool);
    if !price.is_positive() {
        return Err(ReferenceError::NonPositivePrice);
    }
    if amount_in > SIGNED_MAX || start > SIGNED_MAX {
        return Err(ReferenceError::AmountExceedsSignedMax);
    }
    if direction > 1 {
        return Err(ReferenceError::SignedOverflow);
    }

    let mut candidate = start;
    let mut step = 0u8;
    let mut payout = None;
    let mut failure = None;
    while step < FINISH_STEP_LIMIT && payout.is_none() && failure.is_none() {
        match evaluate_candidate(
            candidate, amount_in, direction, vault_a, vault_b, pool, &price,
        ) {
            Ok(reverse_amount) => {
                if reverse_amount <= BigInt::from(amount_in) {
                    payout = Some(BigInt::from(candidate));
                } else {
                    match shrink_candidate(candidate, amount_in, &reverse_amount) {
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
        (None, None) => Err(ReferenceError::FinishSearchExhausted),
    }
}

fn evaluate_candidate(
    candidate: u64,
    amount_in: u64,
    direction: u8,
    vault_a: u64,
    vault_b: u64,
    pool: &ReferenceFinishPool,
    price: &BigInt,
) -> Result<BigInt, ReferenceError> {
    let applied_b = apply_candidate(candidate, amount_in, direction, vault_a, vault_b)?;
    let reverse = if direction == 0 { 1 } else { 0 };
    let (trade_step, narrowed) = convert_reverse(candidate, reverse, price)?;
    if trade_step.is_negative() {
        return Err(ReferenceError::NegativeTradeStep);
    }
    let vault_b_signed = signed_u64(applied_b)?;
    let mark = signed_u64(pool.inventory_mark)?;
    let before = vault_b_signed - mark;
    let signed_step = if reverse == 0 {
        trade_step.clone()
    } else {
        -&trade_step
    };
    let after = &before + &signed_step;
    let curve_key = abs_int(&after) - abs_int(&before);
    let curve = select_curve_band(&pool.curve_bands, &curve_key)?;
    let oracle = select_oracle_band(&pool.oracle_bands, &narrowed)?;
    let curve_value = curve_band_value(CurveBandValueInput {
        abs_before: abs_int(&before),
        abs_after: abs_int(&after),
        trade_step: trade_step.clone(),
        divisor_first: BigInt::from(pool.divisor_first),
        divisor_second: BigInt::from(pool.divisor_second),
        threshold: BigInt::from(pool.curve_threshold),
        mode: curve.mode,
        coefficient: curve.coefficient.clone(),
    })?;
    let oracle_value = oracle_band_value(
        trade_step,
        pool.divisor_first,
        pool.divisor_second,
        oracle.mode,
        oracle.coefficient.clone(),
        oracle.subtraction.clone(),
        oracle.addition.clone(),
    )?;
    reverse_amount(candidate, reverse, price, curve_value + oracle_value)
}

fn apply_candidate(
    candidate: u64,
    amount_in: u64,
    direction: u8,
    vault_a: u64,
    vault_b: u64,
) -> Result<u64, ReferenceError> {
    if direction == 0 {
        if candidate > vault_a {
            Err(ReferenceError::CandidateAbovePayingVault)
        } else {
            match vault_b.checked_add(amount_in) {
                Some(next_b) => Ok(next_b),
                None => Err(ReferenceError::VaultSumOverflow),
            }
        }
    } else if candidate > vault_b {
        Err(ReferenceError::CandidateAbovePayingVault)
    } else {
        match vault_a.checked_add(amount_in) {
            Some(_) => Ok(vault_b - candidate),
            None => Err(ReferenceError::VaultSumOverflow),
        }
    }
}

fn convert_reverse(
    candidate: u64,
    reverse: u8,
    price: &BigInt,
) -> Result<(BigInt, BigInt), ReferenceError> {
    if reverse == 0 {
        let product = BigInt::from(candidate) * price;
        Ok((BigInt::from(candidate), trunc_shr48(product)))
    } else {
        let shifted = fp48(candidate);
        let trade = trunc_div(shifted, price.clone())?;
        Ok((trade, BigInt::from(candidate)))
    }
}

fn reverse_amount(
    candidate: u64,
    reverse: u8,
    price: &BigInt,
    reverse_total: BigInt,
) -> Result<BigInt, ReferenceError> {
    let reverse_scaled = scale_reverse_total(reverse_total);
    let quot = ceil_div(reverse_scaled, FACTOR_DIVISOR)?;
    let factor = quot + fp48(1);
    if !factor.is_positive() {
        return Err(ReferenceError::ReverseFactorNonPositive);
    }
    let output = if reverse == 0 {
        let priced = trunc_shr48(BigInt::from(candidate) * price);
        trunc_div(priced << FP48_BITS, factor)?
    } else {
        let denom = trunc_shr48(&factor * price);
        if !denom.is_positive() {
            return Err(ReferenceError::ReverseDenominatorNonPositive);
        }
        trunc_div(fp48(candidate), denom)?
    };
    if output.is_negative() {
        Err(ReferenceError::NegativeOutput)
    } else if output > BigInt::from(u64::MAX) {
        Err(ReferenceError::SignedOverflow)
    } else {
        Ok(output)
    }
}

fn scale_reverse_total(reverse_total: BigInt) -> BigInt {
    if reverse_total.is_positive() {
        let coeff = fp48(FINISH_COEFFICIENT);
        let scaled_coeff = trunc_shr48(coeff * SCALE);
        let product = trunc_shr48(&reverse_total * scaled_coeff);
        if product > reverse_total {
            product
        } else {
            reverse_total
        }
    } else {
        reverse_total
    }
}

fn shrink_candidate(
    candidate: u64,
    amount_in: u64,
    reverse_amount: &BigInt,
) -> Result<u64, ReferenceError> {
    let product = BigInt::from(candidate) * BigInt::from(amount_in);
    let divisor = reverse_amount + 1;
    let next = trunc_div(product, divisor)?;
    if next.is_negative() {
        Err(ReferenceError::NegativeOutput)
    } else if next > BigInt::from(u64::MAX) {
        Err(ReferenceError::SignedOverflow)
    } else {
        u64::try_from(next).map_err(|_| ReferenceError::SignedOverflow)
    }
}

fn select_price(pool: &ReferenceFinishPool) -> BigInt {
    if pool.phase >= 2 {
        pool.live_price.clone()
    } else {
        pool.published_price.clone()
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
        None => Err(ReferenceError::ReverseBandMiss),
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
        if selected.is_none()
            && !narrowed.is_negative()
            && narrowed >= &BigInt::from(band.low_bound)
            && narrowed <= &BigInt::from(band.high_bound)
        {
            selected = Some(band.clone());
        }
        index += 1;
    }
    match selected {
        Some(band) => Ok(band),
        None => Err(ReferenceError::ReverseBandMiss),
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
