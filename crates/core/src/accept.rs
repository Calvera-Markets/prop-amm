//! Pure setup and band acceptance checks.
//!
//! Create and later field writes accept a ladder, curve bands, oracle bands,
//! divisors, and an inventory mark only when those values satisfy spec §6
//! and §8. The curve check probes each curve band on the
//! low side and the high side, then screens a selected mode. Bound fit
//! values vault B at the current price and requires that value plus vault A
//! to fit.

use crate::constants::{CURVE_BAND_COUNT, LADDER_KEY_LIMIT, LADDER_PAIR_COUNT, ORACLE_BAND_COUNT};
use crate::error::CoreError;
use crate::math::{apply_mode, trunc_div, trunc_shr48_wide, Fp48, FP48_FRAC_BITS, I256};
use crate::quote::{CurveBand, DivisorPair, LadderPair, OracleBand, PoolPhase};

/// Highest ladder key the write accepts.
const LADDER_KEY_MAX: u64 = (LADDER_KEY_LIMIT as u64) - 1;

/// Low-side high-edge clamp: a high edge above this becomes `-1`.
const LOW_SIDE_HIGH_CLAMP_ABOVE: i64 = -2;

/// Low-side high-edge clamp result.
const LOW_SIDE_HIGH_CLAMP_TO: i64 = -1;

/// Low-side low-edge clamp: a low edge below this is raised.
const LOW_SIDE_LOW_CLAMP_BELOW: i64 = -9_223_372_036_854_775_805;

/// Low-side low-edge clamp result.
const LOW_SIDE_LOW_CLAMP_TO: i64 = -9_223_372_036_854_775_806;

/// High-side high-edge clamp: a high edge above this is lowered.
const HIGH_SIDE_HIGH_CLAMP_ABOVE: i64 = 9_223_372_036_854_775_805;

/// High-side high-edge clamp result.
const HIGH_SIDE_HIGH_CLAMP_TO: i64 = 9_223_372_036_854_775_806;

/// High-side low-edge clamp: a low edge below this is raised.
const HIGH_SIDE_LOW_CLAMP_BELOW: i64 = 2;

/// High-side low-edge clamp result.
const HIGH_SIDE_LOW_CLAMP_TO: i64 = 1;

/// Multiplier applied to the inventory mark in the curve-check screen.
const CURVE_CHECK_MARK_SCALE: i64 = 3;

/// Highest high limb of a packed oracle subtraction: 48 bits.
const PACKED_SUBTRACTION_HIGH_LIMB_MAX: i64 = (1i64 << 48) - 1;

/// Side of a curve band probed by the curve check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurveProbeSide {
    /// Negative side of the covered interval.
    Low,
    /// Positive side of the covered interval.
    High,
}

/// Vault balances the curve check and bound fit read when vaults are present.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VaultBalances {
    /// Vault A balance, mint A units.
    pub vault_a: u64,
    /// Vault B balance, mint B units.
    pub vault_b: u64,
}

/// Inputs to the create-time acceptance check.
pub struct AcceptanceInput<'a> {
    /// Three curve bands.
    pub curve_bands: &'a [CurveBand; CURVE_BAND_COUNT],
    /// Three oracle bands.
    pub oracle_bands: &'a [OracleBand; ORACLE_BAND_COUNT],
    /// Ten ladder pairs.
    pub ladder: &'a [LadderPair; LADDER_PAIR_COUNT],
    /// Vault balances when the vault accounts are present.
    pub vaults: Option<VaultBalances>,
    /// Published price, used below [`PoolPhase::LiveQuotes`].
    pub published_price: Fp48,
    /// Live price, used from [`PoolPhase::LiveQuotes`].
    pub live_price: Fp48,
    /// Pool phase. Selects published vs live price for bound fit.
    pub phase: PoolPhase,
    /// Inventory mark from the request. A negative mark is rejected.
    pub inventory_mark: i64,
    /// Band divisor pair.
    pub divisors: DivisorPair,
}

/// Inputs to the curve check.
pub struct CurveCheckInput<'a> {
    /// Three curve bands.
    pub curve_bands: &'a [CurveBand; CURVE_BAND_COUNT],
    /// Three oracle bands. The check reads them and requires they pass
    /// oracle acceptance.
    pub oracle_bands: &'a [OracleBand; ORACLE_BAND_COUNT],
    /// Vault balances when the vault accounts are present.
    pub vaults: Option<VaultBalances>,
    /// Published price, used below [`PoolPhase::LiveQuotes`].
    pub published_price: Fp48,
    /// Live price, used from [`PoolPhase::LiveQuotes`].
    pub live_price: Fp48,
    /// Pool phase. Selects published vs live price for bound fit.
    pub phase: PoolPhase,
    /// Inventory mark, zero or positive.
    pub inventory_mark: i64,
    /// Band divisor pair.
    pub divisors: DivisorPair,
}

/// Accept a create request: mark, divisors, ladder, bands, then the curve check.
pub fn accept_setup(input: &AcceptanceInput<'_>) -> Result<(), CoreError> {
    accept_inventory_mark(input.inventory_mark)?;
    accept_divisors(&input.divisors)?;
    accept_ladder(input.ladder)?;
    accept_curve_bands(input.curve_bands)?;
    accept_oracle_bands(input.oracle_bands)?;
    curve_check(&CurveCheckInput {
        curve_bands: input.curve_bands,
        oracle_bands: input.oracle_bands,
        vaults: input.vaults,
        published_price: input.published_price,
        live_price: input.live_price,
        phase: input.phase,
        inventory_mark: input.inventory_mark,
        divisors: input.divisors,
    })
}

/// Accept a ten-pair ladder.
///
/// Each key is from 0 through 50,000. Keys strictly increase. When a key
/// rises, its value must not fall.
pub fn accept_ladder(ladder: &[LadderPair; LADDER_PAIR_COUNT]) -> Result<(), CoreError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < LADDER_PAIR_COUNT {
        let pair = ladder[index];
        if pair.key > LADDER_KEY_MAX && failure.is_none() {
            failure = Some(CoreError::InvalidLadder);
        }
        if index > 0 {
            let previous = ladder[index - 1];
            if pair.key <= previous.key && failure.is_none() {
                failure = Some(CoreError::InvalidLadder);
            }
            if pair.value < previous.value && failure.is_none() {
                failure = Some(CoreError::InvalidLadder);
            }
        }
        index += 1;
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Accept a request inventory mark. A negative mark is rejected.
pub fn accept_inventory_mark(inventory_mark: i64) -> Result<(), CoreError> {
    if inventory_mark < 0 {
        Err(CoreError::NegativeInventoryMark)
    } else {
        Ok(())
    }
}

/// Accept a band divisor pair. Both halves must be strictly positive.
pub fn accept_divisors(divisors: &DivisorPair) -> Result<(), CoreError> {
    if divisors.first <= 0 || divisors.second <= 0 {
        Err(CoreError::NonPositiveDivisor)
    } else {
        Ok(())
    }
}

/// Accept three curve bands.
///
/// Each high edge is at least the matching low edge. Each later band starts
/// at the previous high edge or at the previous high edge plus 1. The first
/// low edge equals the negation of the last high edge. Each coefficient is
/// zero or positive. Each mode is 0 through 3.
pub fn accept_curve_bands(bands: &[CurveBand; CURVE_BAND_COUNT]) -> Result<(), CoreError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < CURVE_BAND_COUNT {
        let band = bands[index];
        if band.high_edge < band.low_edge && failure.is_none() {
            failure = Some(CoreError::InvalidCurveBands);
        }
        if band.coefficient.raw() < 0 && failure.is_none() {
            failure = Some(CoreError::InvalidCurveBands);
        }
        if band.mode > 3 && failure.is_none() {
            failure = Some(CoreError::InvalidMode);
        }
        if index > 0 {
            let previous_high = bands[index - 1].high_edge;
            let starts_at_previous = band.low_edge == previous_high;
            let starts_after_previous = match previous_high.checked_add(1) {
                Some(next) => band.low_edge == next,
                None => false,
            };
            if !starts_at_previous && !starts_after_previous && failure.is_none() {
                failure = Some(CoreError::InvalidCurveBands);
            }
        }
        index += 1;
    }
    match bands[0].low_edge.checked_neg() {
        Some(negated_first) => {
            if negated_first != bands[CURVE_BAND_COUNT - 1].high_edge && failure.is_none() {
                failure = Some(CoreError::InvalidCurveBands);
            }
        }
        None => {
            if failure.is_none() {
                failure = Some(CoreError::InvalidCurveBands);
            }
        }
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Accept three oracle bands.
///
/// Each bound range is ordered. Each later band starts at or after the
/// previous high bound. Each coefficient is zero or positive. Each mode is
/// 0 through 3. Each subtraction passes the packed-subtraction sanity bound.
pub fn accept_oracle_bands(bands: &[OracleBand; ORACLE_BAND_COUNT]) -> Result<(), CoreError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < ORACLE_BAND_COUNT {
        let band = bands[index];
        if band.high_bound < band.low_bound && failure.is_none() {
            failure = Some(CoreError::InvalidOracleBands);
        }
        if band.coefficient.raw() < 0 && failure.is_none() {
            failure = Some(CoreError::InvalidOracleBands);
        }
        if band.mode > 3 && failure.is_none() {
            failure = Some(CoreError::InvalidMode);
        }
        if index > 0 && band.low_bound < bands[index - 1].high_bound && failure.is_none() {
            failure = Some(CoreError::InvalidOracleBands);
        }
        if failure.is_none() {
            match oracle_packed_subtraction_sane(band.subtraction, band.low_bound) {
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

/// Packed-subtraction sanity bound for one oracle band.
///
/// The packed subtraction is the stored subtraction shifted down by 48 bits.
/// It must be at most the band's low bound. The high limb of that packed
/// subtraction must be non-negative and at most 48 bits.
pub fn oracle_packed_subtraction_sane(subtraction: Fp48, low_bound: u64) -> Result<(), CoreError> {
    let packed = subtraction.raw() >> FP48_FRAC_BITS;
    let high_limb = (packed >> 64) as i64;
    if !(0..=PACKED_SUBTRACTION_HIGH_LIMB_MAX).contains(&high_limb) || packed > (low_bound as i128)
    {
        Err(CoreError::OracleSanity)
    } else {
        Ok(())
    }
}

/// Probe whether `side` selects curve band `index`.
///
/// The low side clamps a high edge above `-2` down to `-1`, and raises a low
/// edge below `-9_223_372_036_854_775_805` up to
/// `-9_223_372_036_854_775_806`. The high side clamps a high edge above
/// `9_223_372_036_854_775_805` down to `9_223_372_036_854_775_806`, and
/// raises a low edge below `2` up to `1`.
pub fn curve_band_probe(
    bands: [CurveBand; CURVE_BAND_COUNT],
    index: usize,
    side: CurveProbeSide,
) -> Result<bool, CoreError> {
    if index >= CURVE_BAND_COUNT {
        Err(CoreError::OutOfRange)
    } else if index == 0 {
        let (low, high) = clamp_band(bands[0], side);
        Ok(low <= high)
    } else {
        later_band_selected(bands, index, side)
    }
}

/// Run the curve check.
///
/// A band probe runs once on the low side and once on the high side of each
/// curve band. A side that does not select the band is skipped. A selected
/// side screens that band's mode. Mode 0 and mode 1 pass. Mode 2 and mode 3
/// require the bound flag, then divide the inventory mark, multiplied by 3
/// and shifted into fixed point, by the band divisor. The quotient is
/// increased by 1. Mode 2 multiplies that increased quotient by its adjusted
/// square root. Mode 3 multiplies the increased quotient by itself. A
/// product that fits passes.
pub fn curve_check(input: &CurveCheckInput<'_>) -> Result<(), CoreError> {
    let curve_bands = *input.curve_bands;
    let oracle_bands = *input.oracle_bands;
    let vaults = input.vaults;
    let published_price = input.published_price;
    let live_price = input.live_price;
    let phase = input.phase;
    let inventory_mark = input.inventory_mark;
    let divisors = input.divisors;
    accept_curve_bands(&curve_bands)?;
    accept_oracle_bands(&oracle_bands)?;
    accept_inventory_mark(inventory_mark)?;
    accept_divisors(&divisors)?;
    let bound_flag = bound_flag_set(vaults, phase, published_price, live_price)?;
    let mut failure = None;
    failure = record_side_screen(
        failure,
        curve_bands,
        0,
        CurveProbeSide::Low,
        bound_flag,
        inventory_mark,
        divisors,
    );
    failure = record_side_screen(
        failure,
        curve_bands,
        0,
        CurveProbeSide::High,
        bound_flag,
        inventory_mark,
        divisors,
    );
    failure = record_side_screen(
        failure,
        curve_bands,
        1,
        CurveProbeSide::Low,
        bound_flag,
        inventory_mark,
        divisors,
    );
    failure = record_side_screen(
        failure,
        curve_bands,
        1,
        CurveProbeSide::High,
        bound_flag,
        inventory_mark,
        divisors,
    );
    failure = record_side_screen(
        failure,
        curve_bands,
        2,
        CurveProbeSide::Low,
        bound_flag,
        inventory_mark,
        divisors,
    );
    failure = record_side_screen(
        failure,
        curve_bands,
        2,
        CurveProbeSide::High,
        bound_flag,
        inventory_mark,
        divisors,
    );
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn record_side_screen(
    failure: Option<CoreError>,
    curve_bands: [CurveBand; CURVE_BAND_COUNT],
    index: usize,
    side: CurveProbeSide,
    bound_flag: bool,
    inventory_mark: i64,
    divisors: DivisorPair,
) -> Option<CoreError> {
    if failure.is_some() {
        failure
    } else {
        match curve_band_probe(curve_bands, index, side) {
            Ok(false) => None,
            Ok(true) => {
                screen_mode(curve_bands[index], bound_flag, inventory_mark, &divisors).err()
            }
            Err(err) => Some(err),
        }
    }
}

/// Bound fit.
///
/// A zero vault B passes. Otherwise the current price must be strictly
/// positive. Below [`PoolPhase::LiveQuotes`] that price is the published
/// price. From [`PoolPhase::LiveQuotes`] that price is the live price. The
/// fit computes `trunc_shr48(vault_b * price)`, requires that value to fit
/// in 64 bits, and requires adding it to vault A not to wrap.
pub fn bound_fit(
    vaults: VaultBalances,
    phase: PoolPhase,
    published_price: Fp48,
    live_price: Fp48,
) -> Result<(), CoreError> {
    if vaults.vault_b == 0 {
        Ok(())
    } else {
        let price = current_price(phase, published_price, live_price);
        if price.raw() <= 0 {
            Err(CoreError::NonPositivePrice)
        } else {
            priced_vault_b_fits(vaults, price)
        }
    }
}

fn current_price(phase: PoolPhase, published_price: Fp48, live_price: Fp48) -> Fp48 {
    match phase {
        PoolPhase::LiveQuotes => live_price,
        PoolPhase::Created | PoolPhase::DirectionScalesSet => published_price,
    }
}

fn bound_flag_set(
    vaults: Option<VaultBalances>,
    phase: PoolPhase,
    published_price: Fp48,
    live_price: Fp48,
) -> Result<bool, CoreError> {
    match vaults {
        Some(balances) => match bound_fit(balances, phase, published_price, live_price) {
            Ok(()) => Ok(true),
            Err(CoreError::BoundFitFailed) | Err(CoreError::NonPositivePrice) => Ok(false),
            Err(err) => Err(err),
        },
        None => Ok(false),
    }
}

fn priced_vault_b_fits(vaults: VaultBalances, price: Fp48) -> Result<(), CoreError> {
    let vault_b = vaults.vault_b as i128;
    let product = I256::mul_i128(vault_b, price.raw())?;
    let value_b = trunc_shr48_wide(product)?;
    if value_b < 0 || value_b > (u64::MAX as i128) {
        Err(CoreError::BoundFitFailed)
    } else {
        match vaults.vault_a.checked_add(value_b as u64) {
            Some(_) => Ok(()),
            None => Err(CoreError::BoundFitFailed),
        }
    }
}

fn band_divisor(divisors: &DivisorPair) -> Result<i128, CoreError> {
    accept_divisors(divisors)?;
    match (divisors.first as i128).checked_mul(divisors.second as i128) {
        Some(product) => Ok(product),
        None => Err(CoreError::Overflow),
    }
}

fn screen_mode(
    band: CurveBand,
    bound_flag: bool,
    inventory_mark: i64,
    divisors: &DivisorPair,
) -> Result<(), CoreError> {
    match band.mode {
        0 | 1 => Ok(()),
        2 | 3 => {
            if !bound_flag {
                Err(CoreError::CurveCheckFailed)
            } else {
                screen_nonlinear_mode(band.mode, inventory_mark, divisors)
            }
        }
        _ => Err(CoreError::InvalidMode),
    }
}

fn screen_nonlinear_mode(
    mode: u8,
    inventory_mark: i64,
    divisors: &DivisorPair,
) -> Result<(), CoreError> {
    let scaled_mark = match inventory_mark.checked_mul(CURVE_CHECK_MARK_SCALE) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let shifted = match (scaled_mark as i128).checked_shl(FP48_FRAC_BITS) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    let divisor = band_divisor(divisors)?;
    let quotient = trunc_div(shifted, divisor)?;
    let increased = match quotient.checked_add(1) {
        Some(value) => value,
        None => return Err(CoreError::Overflow),
    };
    match apply_mode(Fp48::new(increased), mode) {
        Ok(_) => Ok(()),
        Err(CoreError::OutOfRange) | Err(CoreError::Overflow) => Err(CoreError::CurveCheckFailed),
        Err(err) => Err(err),
    }
}

fn clamp_band(band: CurveBand, side: CurveProbeSide) -> (i64, i64) {
    let mut low = band.low_edge;
    let mut high = band.high_edge;
    match side {
        CurveProbeSide::Low => {
            if high > LOW_SIDE_HIGH_CLAMP_ABOVE {
                high = LOW_SIDE_HIGH_CLAMP_TO;
            }
            if low < LOW_SIDE_LOW_CLAMP_BELOW {
                low = LOW_SIDE_LOW_CLAMP_TO;
            }
        }
        CurveProbeSide::High => {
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
    bands: [CurveBand; CURVE_BAND_COUNT],
    index: usize,
    side: CurveProbeSide,
) -> Result<bool, CoreError> {
    let (clamped_low, clamped_high) = clamp_band(bands[index], side);
    let point = match side {
        CurveProbeSide::Low => clamped_high,
        CurveProbeSide::High => clamped_low,
    };
    let mut outside_every_earlier = true;
    let mut neighbor_selects = false;
    let mut earlier = 0usize;
    while earlier < index {
        let earlier_band = bands[earlier];
        if point_in_band(point, earlier_band) {
            outside_every_earlier = false;
        }
        if let Some(neighbor) = neighbor_of(earlier_band, side) {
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
    bands: [CurveBand; CURVE_BAND_COUNT],
    index: usize,
    neighbor: i64,
) -> bool {
    let mut outside = true;
    let mut earlier = 0usize;
    while earlier < index {
        if point_in_band(neighbor, bands[earlier]) {
            outside = false;
        }
        earlier += 1;
    }
    outside
}

fn neighbor_of(band: CurveBand, side: CurveProbeSide) -> Option<i64> {
    match side {
        CurveProbeSide::Low => band.low_edge.checked_sub(1),
        CurveProbeSide::High => band.high_edge.checked_add(1),
    }
}

fn point_in_band(point: i64, band: CurveBand) -> bool {
    point >= band.low_edge && point <= band.high_edge
}

#[cfg(test)]
mod tests {
    use super::{
        accept_curve_bands, accept_divisors, accept_inventory_mark, accept_ladder,
        accept_oracle_bands, accept_setup, bound_fit, curve_band_probe, curve_check,
        oracle_packed_subtraction_sane, AcceptanceInput, CurveCheckInput, CurveProbeSide,
        VaultBalances,
    };
    use crate::error::CoreError;
    use crate::math::{Fp48, FP48_ONE};
    use crate::quote::{CurveBand, DivisorPair, LadderPair, OracleBand, PoolPhase};

    fn curve_band(low: i64, high: i64, mode: u8) -> CurveBand {
        CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: low,
            high_edge: high,
            mode,
            _pad: [0; 7],
        }
    }

    fn oracle_band(low: u64, high: u64, subtraction: i128) -> OracleBand {
        OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::new(subtraction),
            addition: Fp48::ZERO,
            low_bound: low,
            high_bound: high,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn valid_curve(mode: u8) -> [CurveBand; 3] {
        [
            curve_band(-2_000_000, -1, mode),
            curve_band(0, 1_000_000, mode),
            curve_band(1_000_001, 2_000_000, mode),
        ]
    }

    fn valid_oracle() -> [OracleBand; 3] {
        [
            oracle_band(0, 1_000_000, 0),
            oracle_band(1_000_000, 2_000_000, 0),
            oracle_band(2_000_000, 3_000_000, 0),
        ]
    }

    fn valid_ladder() -> [LadderPair; 10] {
        let mut ladder = [LadderPair { key: 0, value: 0 }; 10];
        let mut index = 0usize;
        while index < 10 {
            ladder[index] = LadderPair {
                key: (index as u64) * 5_000,
                value: index as i64,
            };
            index += 1;
        }
        ladder
    }

    fn price_two() -> Fp48 {
        Fp48::new(2 * FP48_ONE)
    }

    fn valid_divisors() -> DivisorPair {
        DivisorPair {
            first: 1,
            second: 1,
        }
    }

    fn setup_input<'a>(
        curve: &'a [CurveBand; 3],
        oracle: &'a [OracleBand; 3],
        ladder: &'a [LadderPair; 10],
        vaults: Option<VaultBalances>,
        mark: i64,
    ) -> AcceptanceInput<'a> {
        AcceptanceInput {
            curve_bands: curve,
            oracle_bands: oracle,
            ladder,
            vaults,
            published_price: price_two(),
            live_price: Fp48::ZERO,
            phase: PoolPhase::Created,
            inventory_mark: mark,
            divisors: valid_divisors(),
        }
    }

    fn curve_input<'a>(
        curve: &'a [CurveBand; 3],
        oracle: &'a [OracleBand; 3],
        vaults: Option<VaultBalances>,
        mark: i64,
    ) -> CurveCheckInput<'a> {
        CurveCheckInput {
            curve_bands: curve,
            oracle_bands: oracle,
            vaults,
            published_price: price_two(),
            live_price: Fp48::ZERO,
            phase: PoolPhase::Created,
            inventory_mark: mark,
            divisors: valid_divisors(),
        }
    }

    #[test]
    fn ladder_accepts_strictly_increasing_keys() {
        assert_eq!(accept_ladder(&valid_ladder()), Ok(()));
    }

    #[test]
    fn ladder_rejects_repeated_key_and_falling_value() {
        let mut ladder = valid_ladder();
        ladder[1].key = ladder[0].key;
        assert_eq!(accept_ladder(&ladder), Err(CoreError::InvalidLadder));
        ladder = valid_ladder();
        ladder[2].value = ladder[1].value - 1;
        assert_eq!(accept_ladder(&ladder), Err(CoreError::InvalidLadder));
        ladder = valid_ladder();
        ladder[9].key = 50_001;
        assert_eq!(accept_ladder(&ladder), Err(CoreError::InvalidLadder));
    }

    #[test]
    fn curve_rejects_asymmetric_interval() {
        let mut bands = valid_curve(1);
        bands[2].high_edge = 1_999_999;
        assert_eq!(
            accept_curve_bands(&bands),
            Err(CoreError::InvalidCurveBands)
        );
        bands = valid_curve(1);
        bands[0].low_edge = -1_999_999;
        assert_eq!(
            accept_curve_bands(&bands),
            Err(CoreError::InvalidCurveBands)
        );
    }

    #[test]
    fn curve_rejects_gap_negative_coefficient_and_bad_mode() {
        let mut bands = valid_curve(1);
        bands[1].low_edge = 1;
        assert_eq!(
            accept_curve_bands(&bands),
            Err(CoreError::InvalidCurveBands)
        );
        bands = valid_curve(1);
        bands[0].coefficient = Fp48::new(-1);
        assert_eq!(
            accept_curve_bands(&bands),
            Err(CoreError::InvalidCurveBands)
        );
        bands = valid_curve(4);
        assert_eq!(accept_curve_bands(&bands), Err(CoreError::InvalidMode));
        bands = valid_curve(1);
        bands[1].high_edge = bands[1].low_edge - 1;
        assert_eq!(
            accept_curve_bands(&bands),
            Err(CoreError::InvalidCurveBands)
        );
    }

    #[test]
    fn curve_accepts_contiguous_symmetric_bands() {
        assert_eq!(accept_curve_bands(&valid_curve(0)), Ok(()));
        let overlapping = [
            curve_band(-100, 0, 1),
            curve_band(0, 50, 1),
            curve_band(50, 100, 1),
        ];
        assert_eq!(accept_curve_bands(&overlapping), Ok(()));
    }

    #[test]
    fn oracle_sanity_packed_subtraction() {
        // packed = subtraction >> 48. A packed value equal to the low bound
        // passes. One unit above the low bound fails. A negative packed
        // value fails because the high limb is negative.
        assert_eq!(oracle_packed_subtraction_sane(Fp48::new(0), 0), Ok(()));
        assert_eq!(
            oracle_packed_subtraction_sane(Fp48::new(5i128 << 48), 5),
            Ok(())
        );
        assert_eq!(
            oracle_packed_subtraction_sane(Fp48::new(6i128 << 48), 5),
            Err(CoreError::OracleSanity)
        );
        assert_eq!(
            oracle_packed_subtraction_sane(Fp48::new(-(1i128 << 48)), 5),
            Err(CoreError::OracleSanity)
        );

        let mut bands = valid_oracle();
        bands[0].subtraction = Fp48::new(1i128 << 48);
        bands[0].low_bound = 0;
        assert_eq!(accept_oracle_bands(&bands), Err(CoreError::OracleSanity));
        bands[0].low_bound = 1;
        bands[0].high_bound = 1_000_000;
        assert_eq!(accept_oracle_bands(&bands), Ok(()));
    }

    #[test]
    fn oracle_rejects_unordered_bounds_and_negative_coefficient() {
        let mut bands = valid_oracle();
        bands[1].high_bound = bands[1].low_bound - 1;
        assert_eq!(
            accept_oracle_bands(&bands),
            Err(CoreError::InvalidOracleBands)
        );
        bands = valid_oracle();
        bands[1].low_bound = bands[0].high_bound - 1;
        assert_eq!(
            accept_oracle_bands(&bands),
            Err(CoreError::InvalidOracleBands)
        );
        bands = valid_oracle();
        bands[2].coefficient = Fp48::new(-1);
        assert_eq!(
            accept_oracle_bands(&bands),
            Err(CoreError::InvalidOracleBands)
        );
    }

    #[test]
    fn curve_check_probe_low_and_high_sides() {
        let bands = valid_curve(1);
        // Band 0 covers only the negative side. After low-side clamping its
        // high edge -1 stays -1 and its low edge stays -2_000_000, so the
        // first band is selected on the low side. After high-side clamping
        // its low edge -2_000_000 is raised to 1 and its high edge -1 stays
        // -1, so 1 <= -1 is false and the high side is unselected.
        assert_eq!(curve_band_probe(bands, 0, CurveProbeSide::Low), Ok(true));
        assert_eq!(curve_band_probe(bands, 0, CurveProbeSide::High), Ok(false));
        // Band 1 starts at 0. Its high-side neighbor from band 0 is 0, which
        // sits inside band 1 after the high-side low clamp raises 0 to 1?
        // Band 1 low is 0, high-side clamp raises it to 1. Neighbor of band 0
        // high edge -1 is 0, which is below the clamped low 1, so the
        // neighbor path does not select. The high-side clamped point is the
        // clamped low bound 1, which sits outside band 0's inclusive bounds
        // [-2_000_000, -1], so band 1 is selected on the high side.
        assert_eq!(curve_band_probe(bands, 1, CurveProbeSide::High), Ok(true));
        // Band 1 low-side: clamped high of 1_000_000 becomes -1, clamped low
        // 0 stays 0, and 0 <= -1 is false for a first-band rule; as a later
        // band the low-side point is the clamped high -1, which sits inside
        // band 0, so the outside-every-earlier path fails. Neighbor of band
        // 0 low edge -2_000_000 is -2_000_001, which is outside band 1's
        // clamped range [0, -1] after... clamped high is -1 and clamped low
        // is 0, so the range is empty. Band 1 is therefore unselected on the
        // low side.
        assert_eq!(curve_band_probe(bands, 1, CurveProbeSide::Low), Ok(false));

        let overlapping = [
            curve_band(-100, 0, 1),
            curve_band(0, 50, 1),
            curve_band(50, 100, 1),
        ];
        // Band 1 starts at the previous high edge. High-side neighbor of
        // band 0 is 1, which sits inside band 1's clamped range and outside
        // band 0, so band 1 is selected on the high side.
        assert_eq!(
            curve_band_probe(overlapping, 1, CurveProbeSide::High),
            Ok(true)
        );
        assert_eq!(
            curve_band_probe(overlapping, 0, CurveProbeSide::Low),
            Ok(true)
        );
        assert_eq!(
            curve_band_probe(overlapping, 2, CurveProbeSide::High),
            Ok(true)
        );
    }

    #[test]
    fn curve_check_mode2_fails_without_vaults() {
        let curve = valid_curve(2);
        let oracle = valid_oracle();
        let input = curve_input(&curve, &oracle, None, 0);
        assert_eq!(curve_check(&input), Err(CoreError::CurveCheckFailed));

        let with_vaults = curve_input(
            &curve,
            &oracle,
            Some(VaultBalances {
                vault_a: 20_000_000,
                vault_b: 5_000_000,
            }),
            0,
        );
        assert_eq!(curve_check(&with_vaults), Ok(()));

        let mode3 = valid_curve(3);
        let mode3_without = curve_input(&mode3, &oracle, None, 0);
        assert_eq!(
            curve_check(&mode3_without),
            Err(CoreError::CurveCheckFailed)
        );

        let mode1 = valid_curve(1);
        let mode1_without = curve_input(&mode1, &oracle, None, 0);
        assert_eq!(curve_check(&mode1_without), Ok(()));
    }

    #[test]
    fn bound_fit_zero_vault_b_passes() {
        let vaults = VaultBalances {
            vault_a: u64::MAX,
            vault_b: 0,
        };
        assert_eq!(
            bound_fit(vaults, PoolPhase::Created, Fp48::ZERO, Fp48::ZERO),
            Ok(())
        );
        assert_eq!(
            bound_fit(
                vaults,
                PoolPhase::LiveQuotes,
                Fp48::new(-FP48_ONE),
                Fp48::ZERO
            ),
            Ok(())
        );
    }

    #[test]
    fn bound_fit_requires_positive_price() {
        let vaults = VaultBalances {
            vault_a: 1,
            vault_b: 1,
        };
        assert_eq!(
            bound_fit(vaults, PoolPhase::Created, Fp48::ZERO, price_two()),
            Err(CoreError::NonPositivePrice)
        );
        assert_eq!(
            bound_fit(
                vaults,
                PoolPhase::Created,
                Fp48::new(-FP48_ONE),
                price_two()
            ),
            Err(CoreError::NonPositivePrice)
        );
        assert_eq!(
            bound_fit(vaults, PoolPhase::LiveQuotes, price_two(), Fp48::ZERO),
            Err(CoreError::NonPositivePrice)
        );
        assert_eq!(
            bound_fit(vaults, PoolPhase::Created, price_two(), Fp48::ZERO),
            Ok(())
        );
        assert_eq!(
            bound_fit(vaults, PoolPhase::LiveQuotes, Fp48::ZERO, price_two()),
            Ok(())
        );
    }

    #[test]
    fn bound_fit_rejects_wrapped_sum() {
        let vaults = VaultBalances {
            vault_a: u64::MAX,
            vault_b: 1,
        };
        assert_eq!(
            bound_fit(vaults, PoolPhase::Created, price_two(), Fp48::ZERO),
            Err(CoreError::BoundFitFailed)
        );
    }

    #[test]
    fn rejects_negative_mark_and_nonpositive_divisor() {
        assert_eq!(
            accept_inventory_mark(-1),
            Err(CoreError::NegativeInventoryMark)
        );
        assert_eq!(accept_inventory_mark(0), Ok(()));
        assert_eq!(
            accept_divisors(&DivisorPair {
                first: 0,
                second: 1
            }),
            Err(CoreError::NonPositiveDivisor)
        );
        assert_eq!(
            accept_divisors(&DivisorPair {
                first: 1,
                second: -1
            }),
            Err(CoreError::NonPositiveDivisor)
        );
    }

    #[test]
    fn accept_setup_runs_every_check() {
        let curve = valid_curve(1);
        let oracle = valid_oracle();
        let ladder = valid_ladder();
        let vaults = Some(VaultBalances {
            vault_a: 20_000_000,
            vault_b: 5_000_000,
        });
        let input = setup_input(&curve, &oracle, &ladder, vaults, 1_000_000);
        assert_eq!(accept_setup(&input), Ok(()));

        let mut bad_ladder = ladder;
        bad_ladder[1].key = bad_ladder[0].key;
        let rejected = setup_input(&curve, &oracle, &bad_ladder, vaults, 0);
        assert_eq!(accept_setup(&rejected), Err(CoreError::InvalidLadder));
    }
}
