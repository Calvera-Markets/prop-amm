//! Exact-rational acceptance checks for spec §6 and §8.
//!
//! These checks recompute the same accept/reject decisions as `core`
//! with big-integer intermediates, so differential tests can compare the two
//! implementations.

use num_bigint::BigInt;
use num_traits::{Signed, Zero};

use crate::{apply_mode, trunc_div, trunc_shr48, ReferenceError, FP48_BITS};

const LADDER_PAIR_COUNT: usize = 10;
const CURVE_BAND_COUNT: usize = 3;
const ORACLE_BAND_COUNT: usize = 3;
const LADDER_KEY_MAX: u64 = 50_000;
const LOW_SIDE_HIGH_CLAMP_ABOVE: i64 = -2;
const LOW_SIDE_HIGH_CLAMP_TO: i64 = -1;
const LOW_SIDE_LOW_CLAMP_BELOW: i64 = -9_223_372_036_854_775_805;
const LOW_SIDE_LOW_CLAMP_TO: i64 = -9_223_372_036_854_775_806;
const HIGH_SIDE_HIGH_CLAMP_ABOVE: i64 = 9_223_372_036_854_775_805;
const HIGH_SIDE_HIGH_CLAMP_TO: i64 = 9_223_372_036_854_775_806;
const HIGH_SIDE_LOW_CLAMP_BELOW: i64 = 2;
const HIGH_SIDE_LOW_CLAMP_TO: i64 = 1;
const CURVE_CHECK_MARK_SCALE: i64 = 3;
const PACKED_SUBTRACTION_HIGH_LIMB_MAX: i64 = (1i64 << 48) - 1;

/// Side of a curve band probed by the curve check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceCurveProbeSide {
    /// Negative side of the covered interval.
    Low,
    /// Positive side of the covered interval.
    High,
}

/// Pool phase used to select published vs live price.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferencePhase {
    /// Create landed here.
    Created,
    /// Direction scales are stored.
    DirectionScalesSet,
    /// Live price applies.
    LiveQuotes,
}

/// Vault balances for bound fit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReferenceVaultBalances {
    /// Vault A balance.
    pub vault_a: u64,
    /// Vault B balance.
    pub vault_b: u64,
}

/// One curve band.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceCurveBand {
    /// Curve coefficient as a raw `fp48` integer.
    pub coefficient: BigInt,
    /// Signed low edge.
    pub low_edge: i64,
    /// Signed high edge.
    pub high_edge: i64,
    /// Mode 0 through 3.
    pub mode: u8,
}

/// One oracle band.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceOracleBand {
    /// Oracle coefficient as a raw `fp48` integer.
    pub coefficient: BigInt,
    /// Subtraction as a raw `fp48` integer.
    pub subtraction: BigInt,
    /// Unsigned low bound.
    pub low_bound: u64,
    /// Unsigned high bound.
    pub high_bound: u64,
    /// Mode 0 through 3.
    pub mode: u8,
}

/// One ladder pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReferenceLadderPair {
    /// Lookup key.
    pub key: u64,
    /// Stored value.
    pub value: i64,
}

/// Band divisor pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReferenceDivisorPair {
    /// First half.
    pub first: i64,
    /// Second half.
    pub second: i64,
}

/// Create-time acceptance inputs.
pub struct ReferenceAcceptanceInput<'a> {
    /// Curve bands.
    pub curve_bands: &'a [ReferenceCurveBand; CURVE_BAND_COUNT],
    /// Oracle bands.
    pub oracle_bands: &'a [ReferenceOracleBand; ORACLE_BAND_COUNT],
    /// Ladder pairs.
    pub ladder: &'a [ReferenceLadderPair; LADDER_PAIR_COUNT],
    /// Vaults when present.
    pub vaults: Option<ReferenceVaultBalances>,
    /// Published price as a raw `fp48` integer.
    pub published_price: BigInt,
    /// Live price as a raw `fp48` integer.
    pub live_price: BigInt,
    /// Phase.
    pub phase: ReferencePhase,
    /// Inventory mark.
    pub inventory_mark: i64,
    /// Divisors.
    pub divisors: ReferenceDivisorPair,
}

/// Curve-check inputs.
pub struct ReferenceCurveCheckInput<'a> {
    /// Curve bands.
    pub curve_bands: &'a [ReferenceCurveBand; CURVE_BAND_COUNT],
    /// Oracle bands.
    pub oracle_bands: &'a [ReferenceOracleBand; ORACLE_BAND_COUNT],
    /// Vaults when present.
    pub vaults: Option<ReferenceVaultBalances>,
    /// Published price as a raw `fp48` integer.
    pub published_price: BigInt,
    /// Live price as a raw `fp48` integer.
    pub live_price: BigInt,
    /// Phase.
    pub phase: ReferencePhase,
    /// Inventory mark.
    pub inventory_mark: i64,
    /// Divisors.
    pub divisors: ReferenceDivisorPair,
}

/// Accept a create request.
pub fn accept_setup(input: &ReferenceAcceptanceInput<'_>) -> Result<(), ReferenceError> {
    accept_inventory_mark(input.inventory_mark)?;
    accept_divisors(input.divisors)?;
    accept_ladder(input.ladder)?;
    accept_curve_bands(input.curve_bands)?;
    accept_oracle_bands(input.oracle_bands)?;
    curve_check(&ReferenceCurveCheckInput {
        curve_bands: input.curve_bands,
        oracle_bands: input.oracle_bands,
        vaults: input.vaults,
        published_price: input.published_price.clone(),
        live_price: input.live_price.clone(),
        phase: input.phase,
        inventory_mark: input.inventory_mark,
        divisors: input.divisors,
    })
}

/// Accept a ladder.
pub fn accept_ladder(
    ladder: &[ReferenceLadderPair; LADDER_PAIR_COUNT],
) -> Result<(), ReferenceError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < LADDER_PAIR_COUNT {
        let pair = ladder[index];
        if pair.key > LADDER_KEY_MAX && failure.is_none() {
            failure = Some(ReferenceError::InvalidLadder);
        }
        if index > 0 {
            let previous = ladder[index - 1];
            if pair.key <= previous.key && failure.is_none() {
                failure = Some(ReferenceError::InvalidLadder);
            }
            if pair.value < previous.value && failure.is_none() {
                failure = Some(ReferenceError::InvalidLadder);
            }
        }
        index += 1;
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Accept an inventory mark.
pub fn accept_inventory_mark(inventory_mark: i64) -> Result<(), ReferenceError> {
    if inventory_mark < 0 {
        Err(ReferenceError::NegativeInventoryMark)
    } else {
        Ok(())
    }
}

/// Accept a divisor pair.
pub fn accept_divisors(divisors: ReferenceDivisorPair) -> Result<(), ReferenceError> {
    if divisors.first <= 0 || divisors.second <= 0 {
        Err(ReferenceError::NonPositiveDivisor)
    } else {
        Ok(())
    }
}

/// Accept curve bands.
pub fn accept_curve_bands(
    bands: &[ReferenceCurveBand; CURVE_BAND_COUNT],
) -> Result<(), ReferenceError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < CURVE_BAND_COUNT {
        let band = &bands[index];
        if band.high_edge < band.low_edge && failure.is_none() {
            failure = Some(ReferenceError::InvalidCurveBands);
        }
        if band.coefficient.is_negative() && failure.is_none() {
            failure = Some(ReferenceError::InvalidCurveBands);
        }
        if band.mode > 3 && failure.is_none() {
            failure = Some(ReferenceError::InvalidMode);
        }
        if index > 0 {
            let previous_high = bands[index - 1].high_edge;
            let starts_at_previous = band.low_edge == previous_high;
            let starts_after_previous = match previous_high.checked_add(1) {
                Some(next) => band.low_edge == next,
                None => false,
            };
            if !starts_at_previous && !starts_after_previous && failure.is_none() {
                failure = Some(ReferenceError::InvalidCurveBands);
            }
        }
        index += 1;
    }
    match bands[0].low_edge.checked_neg() {
        Some(negated_first) => {
            if negated_first != bands[CURVE_BAND_COUNT - 1].high_edge && failure.is_none() {
                failure = Some(ReferenceError::InvalidCurveBands);
            }
        }
        None => {
            if failure.is_none() {
                failure = Some(ReferenceError::InvalidCurveBands);
            }
        }
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Accept oracle bands.
pub fn accept_oracle_bands(
    bands: &[ReferenceOracleBand; ORACLE_BAND_COUNT],
) -> Result<(), ReferenceError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < ORACLE_BAND_COUNT {
        let band = &bands[index];
        if band.high_bound < band.low_bound && failure.is_none() {
            failure = Some(ReferenceError::InvalidOracleBands);
        }
        if band.coefficient.is_negative() && failure.is_none() {
            failure = Some(ReferenceError::InvalidOracleBands);
        }
        if band.mode > 3 && failure.is_none() {
            failure = Some(ReferenceError::InvalidMode);
        }
        if index > 0 && band.low_bound < bands[index - 1].high_bound && failure.is_none() {
            failure = Some(ReferenceError::InvalidOracleBands);
        }
        if failure.is_none() {
            match oracle_packed_subtraction_sane(band.subtraction.clone(), band.low_bound) {
                Ok(()) => {}
                Err(err) => failure = Some(err),
            }
        }
        index += 1;
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Packed-subtraction sanity bound.
pub fn oracle_packed_subtraction_sane(
    subtraction: BigInt,
    low_bound: u64,
) -> Result<(), ReferenceError> {
    let packed = arithmetic_shr(&subtraction, FP48_BITS);
    let high_limb = arithmetic_shr(&packed, 64);
    let high_ok =
        high_limb >= BigInt::from(0) && high_limb <= BigInt::from(PACKED_SUBTRACTION_HIGH_LIMB_MAX);
    if !high_ok || packed > BigInt::from(low_bound) {
        Err(ReferenceError::OracleSanity)
    } else {
        Ok(())
    }
}

/// Probe whether `side` selects curve band `index`.
pub fn curve_band_probe(
    bands: &[ReferenceCurveBand; CURVE_BAND_COUNT],
    index: usize,
    side: ReferenceCurveProbeSide,
) -> Result<bool, ReferenceError> {
    if index >= CURVE_BAND_COUNT {
        Err(ReferenceError::OutOfRange)
    } else if index == 0 {
        let (low, high) = clamp_band(&bands[0], side);
        Ok(low <= high)
    } else {
        later_band_selected(bands, index, side)
    }
}

/// Run the curve check.
pub fn curve_check(input: &ReferenceCurveCheckInput<'_>) -> Result<(), ReferenceError> {
    accept_curve_bands(input.curve_bands)?;
    accept_oracle_bands(input.oracle_bands)?;
    accept_inventory_mark(input.inventory_mark)?;
    accept_divisors(input.divisors)?;
    let bound_flag = bound_flag_set(input)?;
    let mut failure = None;
    let mut index = 0usize;
    while index < CURVE_BAND_COUNT {
        match curve_band_probe(input.curve_bands, index, ReferenceCurveProbeSide::Low) {
            Ok(true) => {
                if failure.is_none() {
                    match screen_mode(
                        &input.curve_bands[index],
                        bound_flag,
                        input.inventory_mark,
                        input.divisors,
                    ) {
                        Ok(()) => {}
                        Err(err) => failure = Some(err),
                    }
                }
            }
            Ok(false) => {}
            Err(err) => {
                if failure.is_none() {
                    failure = Some(err);
                }
            }
        }
        match curve_band_probe(input.curve_bands, index, ReferenceCurveProbeSide::High) {
            Ok(true) => {
                if failure.is_none() {
                    match screen_mode(
                        &input.curve_bands[index],
                        bound_flag,
                        input.inventory_mark,
                        input.divisors,
                    ) {
                        Ok(()) => {}
                        Err(err) => failure = Some(err),
                    }
                }
            }
            Ok(false) => {}
            Err(err) => {
                if failure.is_none() {
                    failure = Some(err);
                }
            }
        }
        index += 1;
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Bound fit.
pub fn bound_fit(
    vaults: ReferenceVaultBalances,
    phase: ReferencePhase,
    published_price: BigInt,
    live_price: BigInt,
) -> Result<(), ReferenceError> {
    if vaults.vault_b == 0 {
        Ok(())
    } else {
        let price = current_price(phase, published_price, live_price);
        if price <= BigInt::zero() {
            Err(ReferenceError::NonPositivePrice)
        } else {
            priced_vault_b_fits(vaults, price)
        }
    }
}

fn current_price(phase: ReferencePhase, published_price: BigInt, live_price: BigInt) -> BigInt {
    match phase {
        ReferencePhase::LiveQuotes => live_price,
        ReferencePhase::Created | ReferencePhase::DirectionScalesSet => published_price,
    }
}

fn bound_flag_set(input: &ReferenceCurveCheckInput<'_>) -> Result<bool, ReferenceError> {
    match input.vaults {
        Some(vaults) => match bound_fit(
            vaults,
            input.phase,
            input.published_price.clone(),
            input.live_price.clone(),
        ) {
            Ok(()) => Ok(true),
            Err(ReferenceError::BoundFitFailed) | Err(ReferenceError::NonPositivePrice) => {
                Ok(false)
            }
            Err(err) => Err(err),
        },
        None => Ok(false),
    }
}

fn priced_vault_b_fits(
    vaults: ReferenceVaultBalances,
    price: BigInt,
) -> Result<(), ReferenceError> {
    let product = BigInt::from(vaults.vault_b) * price;
    let value_b = trunc_shr48(product);
    if value_b < BigInt::zero() || value_b > BigInt::from(u64::MAX) {
        Err(ReferenceError::BoundFitFailed)
    } else {
        let sum = BigInt::from(vaults.vault_a) + value_b;
        if sum > BigInt::from(u64::MAX) {
            Err(ReferenceError::BoundFitFailed)
        } else {
            Ok(())
        }
    }
}

fn band_divisor(divisors: ReferenceDivisorPair) -> Result<BigInt, ReferenceError> {
    accept_divisors(divisors)?;
    Ok(BigInt::from(divisors.first) * BigInt::from(divisors.second))
}

fn screen_mode(
    band: &ReferenceCurveBand,
    bound_flag: bool,
    inventory_mark: i64,
    divisors: ReferenceDivisorPair,
) -> Result<(), ReferenceError> {
    match band.mode {
        0 | 1 => Ok(()),
        2 | 3 => {
            if !bound_flag {
                Err(ReferenceError::CurveCheckFailed)
            } else {
                screen_nonlinear_mode(band.mode, inventory_mark, divisors)
            }
        }
        _ => Err(ReferenceError::InvalidMode),
    }
}

fn screen_nonlinear_mode(
    mode: u8,
    inventory_mark: i64,
    divisors: ReferenceDivisorPair,
) -> Result<(), ReferenceError> {
    let scaled_mark = BigInt::from(inventory_mark) * BigInt::from(CURVE_CHECK_MARK_SCALE);
    let shifted = scaled_mark << FP48_BITS;
    let divisor = band_divisor(divisors)?;
    let quotient = trunc_div(shifted, divisor)?;
    let increased = quotient + 1;
    match apply_mode(increased, mode) {
        Ok(product) => {
            if fits_i128(&product) {
                Ok(())
            } else {
                Err(ReferenceError::CurveCheckFailed)
            }
        }
        Err(ReferenceError::OutOfRange) | Err(ReferenceError::Overflow) => {
            Err(ReferenceError::CurveCheckFailed)
        }
        Err(err) => Err(err),
    }
}

fn clamp_band(band: &ReferenceCurveBand, side: ReferenceCurveProbeSide) -> (i64, i64) {
    let mut low = band.low_edge;
    let mut high = band.high_edge;
    match side {
        ReferenceCurveProbeSide::Low => {
            if high > LOW_SIDE_HIGH_CLAMP_ABOVE {
                high = LOW_SIDE_HIGH_CLAMP_TO;
            }
            if low < LOW_SIDE_LOW_CLAMP_BELOW {
                low = LOW_SIDE_LOW_CLAMP_TO;
            }
        }
        ReferenceCurveProbeSide::High => {
            if high > HIGH_SIDE_HIGH_CLAMP_ABOVE {
                high = HIGH_SIDE_HIGH_CLAMP_TO;
            }
            if low < HIGH_SIDE_LOW_CLAMP_BELOW {
                low = HIGH_SIDE_LOW_CLAMP_TO;
            }
        }
    }
    (low, high)
}

fn later_band_selected(
    bands: &[ReferenceCurveBand; CURVE_BAND_COUNT],
    index: usize,
    side: ReferenceCurveProbeSide,
) -> Result<bool, ReferenceError> {
    let (clamped_low, clamped_high) = clamp_band(&bands[index], side);
    let point = match side {
        ReferenceCurveProbeSide::Low => clamped_high,
        ReferenceCurveProbeSide::High => clamped_low,
    };
    let mut outside_every_earlier = true;
    let mut neighbor_selects = false;
    let mut earlier = 0usize;
    while earlier < index {
        if point_in_band(point, &bands[earlier]) {
            outside_every_earlier = false;
        }
        if let Some(neighbor) = neighbor_of(&bands[earlier], side) {
            if neighbor >= clamped_low
                && neighbor <= clamped_high
                && neighbor_outside_every_earlier(bands, index, neighbor)
            {
                neighbor_selects = true;
            }
        }
        earlier += 1;
    }
    Ok(outside_every_earlier || neighbor_selects)
}

fn neighbor_outside_every_earlier(
    bands: &[ReferenceCurveBand; CURVE_BAND_COUNT],
    index: usize,
    neighbor: i64,
) -> bool {
    let mut outside = true;
    let mut earlier = 0usize;
    while earlier < index {
        if point_in_band(neighbor, &bands[earlier]) {
            outside = false;
        }
        earlier += 1;
    }
    outside
}

fn neighbor_of(band: &ReferenceCurveBand, side: ReferenceCurveProbeSide) -> Option<i64> {
    match side {
        ReferenceCurveProbeSide::Low => band.low_edge.checked_sub(1),
        ReferenceCurveProbeSide::High => band.high_edge.checked_add(1),
    }
}

fn point_in_band(point: i64, band: &ReferenceCurveBand) -> bool {
    point >= band.low_edge && point <= band.high_edge
}

fn arithmetic_shr(value: &BigInt, shift: u32) -> BigInt {
    if value.is_negative() {
        let inverted = !value;
        let shifted = inverted >> shift;
        !shifted
    } else {
        value >> shift
    }
}

fn fits_i128(value: &BigInt) -> bool {
    value <= &BigInt::from(i128::MAX) && value >= &BigInt::from(i128::MIN)
}
