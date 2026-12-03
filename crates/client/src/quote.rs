//! Off-chain short-swap quote.
//!
//! [`simulate_short_swap`] applies the direction and quote-age checks
//! the program applies, then builds the same [`QuoteInput`] the program passes
//! to `core` and runs the quote pipeline and the finish search. The
//! returned amount is the finish payout.

use propamm_core::{
    finish_search, quote_pipeline, CoreError, Direction, Fp48, LadderPair, OptionalRulesResult,
    PoolPhase, QuoteInput, QuotePoolFields, LADDER_PAIR_COUNT,
};

use crate::error::SimulationError;

/// Table adjust the on-chain short swap passes.
const CORE_TABLE_ADJUST: Fp48 = Fp48::ZERO;

/// Program-header scan hit the on-chain short swap passes.
const CORE_PROGRAM_HEADER_SCAN_HIT: bool = false;

/// Side pair the on-chain short swap passes. The pair flag stays clear.
const CORE_SIDE_PAIR: Fp48 = Fp48::ZERO;

/// Pair flag the on-chain short swap passes. Clear adds the side pair.
const CORE_PAIR_FLAG: bool = false;

/// Trailing scale the on-chain short swap passes, in basis points.
const CORE_TRAILING_SCALE: i64 = 0;

/// Liquidity scale the on-chain short swap passes.
const CORE_LIQUIDITY_SCALE: u64 = 1_000;

/// Direction byte for mint-B in, mint-A out.
const DIRECTION_ZERO_BYTE: u8 = 0;

/// Direction byte for mint-A in, mint-B out.
const DIRECTION_ONE_BYTE: u8 = 1;

/// Pool, vaults, clock, and swap fields the core short swap reads before it prices.
pub struct ShortSwapSimulation<'a> {
    /// Amount the user pays, in source-mint base units.
    pub amount_in: u64,
    /// Direction byte. 0 pays vault A and collects vault B. 1 is the reverse.
    pub direction: u8,
    /// Vault A balance, mint A token units.
    pub vault_a: u64,
    /// Vault B balance, mint B token units.
    pub vault_b: u64,
    /// Pool fields the quote reads.
    pub pool: &'a QuotePoolFields,
    /// Stored ladder pairs.
    pub ladder: &'a [LadderPair; LADDER_PAIR_COUNT],
    /// Live slot. From the live-quotes phase, quote age uses this slot.
    pub live_slot: u64,
    /// Original quote slot. Below live quotes, quote age uses this slot.
    ///
    /// The restart check always uses this slot.
    pub quote_slot: u64,
    /// Maximum quote age in slots. An age equal to this value passes.
    pub max_age: u64,
    /// Clock slot.
    pub clock_slot: u64,
    /// Last restart slot. The original quote slot must be strictly after it.
    pub last_restart_slot: u64,
}

/// Finish payout and the price the program records on the receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimulatedQuote {
    /// Token units the output vault pays.
    pub amount_out: u64,
    /// Price selected from the pool phase.
    pub price: Fp48,
}

/// Build the quote input the on-chain short swap passes to `core`.
///
/// `table_adjust` is 0 and `program_header_scan_hit` is false. The side pair, pair flag, trailing scale,
/// liquidity scale, and rules result stay at the same neutral values.
pub fn quote_input<'a>(
    amount_in: u64,
    direction: &Direction,
    vault_a: u64,
    vault_b: u64,
    pool: &QuotePoolFields,
    ladder: &'a [LadderPair; LADDER_PAIR_COUNT],
    quote_age: u64,
) -> QuoteInput<'a> {
    let owned_direction = match direction {
        Direction::Zero => Direction::Zero,
        Direction::One => Direction::One,
    };
    QuoteInput {
        amount_in,
        direction: owned_direction,
        vault_a,
        vault_b,
        pool: owned_pool(pool),
        ladder,
        table_adjust: CORE_TABLE_ADJUST,
        program_header_scan_hit: CORE_PROGRAM_HEADER_SCAN_HIT,
        side_pair: CORE_SIDE_PAIR,
        pair_flag: CORE_PAIR_FLAG,
        quote_age,
        trailing_scale: CORE_TRAILING_SCALE,
        liquidity_scale: CORE_LIQUIDITY_SCALE,
        rules_result: OptionalRulesResult::Absent,
    }
}

/// Simulate the short-swap payout for `pool` and the swap parameters.
///
/// The pipeline prices the input from [`quote_input`]. Finish search then
/// returns the amount the output vault pays. A pipeline or finish failure
/// returns that [`CoreError`].
pub fn simulate_quote(
    amount_in: u64,
    direction: &Direction,
    vault_a: u64,
    vault_b: u64,
    pool: &QuotePoolFields,
    ladder: &[LadderPair; LADDER_PAIR_COUNT],
    quote_age: u64,
) -> Result<SimulatedQuote, CoreError> {
    let price = phase_price(pool);
    let input = quote_input(
        amount_in, direction, vault_a, vault_b, pool, ladder, quote_age,
    );
    let priced = quote_pipeline(&input)?;
    let amount_out = finish_search(
        priced.amount_out,
        input.amount_in,
        &input.direction,
        input.vault_a,
        input.vault_b,
        &input.pool,
    )?;
    Ok(SimulatedQuote { amount_out, price })
}

/// Simulate the core short swap for `swap`.
///
/// A direction other than 0 or 1 fails first. Quote age is then taken from the live slot at the live-quotes
/// phase and from the original quote slot below that phase. Age equal to the
/// stored maximum passes. A passing check runs [`simulate_quote`] and returns
/// the finish payout and the price written on the receipt.
pub fn simulate_short_swap(
    swap: &ShortSwapSimulation<'_>,
) -> Result<SimulatedQuote, SimulationError> {
    let direction = direction_from_byte(swap.direction)?;
    let quote_age = short_swap_quote_age(swap)?;
    match simulate_quote(
        swap.amount_in,
        &direction,
        swap.vault_a,
        swap.vault_b,
        swap.pool,
        swap.ladder,
        quote_age,
    ) {
        Ok(priced) => Ok(priced),
        Err(error) => Err(SimulationError::Quote(error)),
    }
}

fn direction_from_byte(byte: u8) -> Result<Direction, SimulationError> {
    match byte {
        DIRECTION_ZERO_BYTE => Ok(Direction::Zero),
        DIRECTION_ONE_BYTE => Ok(Direction::One),
        _ => Err(SimulationError::BadDirection),
    }
}

fn short_swap_quote_age(swap: &ShortSwapSimulation<'_>) -> Result<u64, SimulationError> {
    let age_slot = match swap.pool.phase {
        PoolPhase::LiveQuotes => {
            if swap.live_slot == 0 {
                return Err(SimulationError::LiveSlotZero);
            }
            swap.live_slot
        }
        PoolPhase::Created | PoolPhase::DirectionScalesSet => swap.quote_slot,
    };
    if swap.quote_slot > swap.clock_slot {
        return Err(SimulationError::QuoteSlotAfterClock);
    }
    let quote_age = match swap.clock_slot.checked_sub(age_slot) {
        Some(age) => age,
        None => return Err(SimulationError::QuoteSlotAfterClock),
    };
    if quote_age > swap.max_age {
        return Err(SimulationError::QuoteTooOld);
    }
    if swap.quote_slot <= swap.last_restart_slot {
        return Err(SimulationError::QuoteNotAfterRestart);
    }
    Ok(quote_age)
}

fn phase_price(pool: &QuotePoolFields) -> Fp48 {
    match pool.phase {
        PoolPhase::LiveQuotes => pool.live_price,
        PoolPhase::Created | PoolPhase::DirectionScalesSet => pool.published_price,
    }
}

fn owned_pool(pool: &QuotePoolFields) -> QuotePoolFields {
    QuotePoolFields {
        phase: pool.phase,
        published_price: pool.published_price,
        live_price: pool.live_price,
        inventory_mark: pool.inventory_mark,
        curve_threshold: pool.curve_threshold,
        curve_bands: pool.curve_bands,
        oracle_bands: pool.oracle_bands,
        divisors: pool.divisors,
        base_addend: pool.base_addend,
        scale_coefficient: pool.scale_coefficient,
        late_scale: pool.late_scale,
        quote_divisor: pool.quote_divisor,
        direction_scale_0: pool.direction_scale_0,
        direction_scale_1: pool.direction_scale_1,
    }
}

#[cfg(test)]
mod tests {
    use super::{quote_input, simulate_quote, simulate_short_swap, ShortSwapSimulation};
    use crate::error::SimulationError;
    use propamm_core::{
        CoreError, CurveBand, Direction, DivisorPair, Fp48, LadderPair, OptionalRulesResult,
        PoolPhase, QuotePoolFields, FP48_ONE, LADDER_PAIR_COUNT,
    };

    fn flat_curve() -> CurveBand {
        CurveBand {
            coefficient: Fp48::ZERO,
            low_edge: -100_000_000,
            high_edge: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn flat_oracle() -> propamm_core::OracleBand {
        propamm_core::OracleBand {
            coefficient: Fp48::ZERO,
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn zero_ladder() -> [LadderPair; LADDER_PAIR_COUNT] {
        let mut ladder = [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT];
        let mut index = 0;
        while index < LADDER_PAIR_COUNT {
            ladder[index].key = index as u64;
            index += 1;
        }
        ladder
    }

    fn flat_pool(phase: PoolPhase, published: i128, live: i128) -> QuotePoolFields {
        QuotePoolFields {
            phase,
            published_price: Fp48::new(published),
            live_price: Fp48::new(live),
            inventory_mark: 0,
            curve_threshold: 0,
            curve_bands: [flat_curve(); 3],
            oracle_bands: [flat_oracle(); 3],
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

    fn section10_pool() -> QuotePoolFields {
        let mut pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, 0);
        pool.inventory_mark = 1_000_000;
        pool.curve_threshold = 1_000_000;
        pool.divisors = DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        };
        let curve = CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        };
        let oracle = propamm_core::OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 0,
            _pad: [0; 7],
        };
        pool.curve_bands = [curve; 3];
        pool.oracle_bands = [oracle; 3];
        pool
    }

    #[test]
    fn quote_input_uses_core_neutrals() {
        let pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, 0);
        let ladder = zero_ladder();
        let input = quote_input(
            1_000,
            &Direction::Zero,
            20_000_000,
            5_000_000,
            &pool,
            &ladder,
            17,
        );
        assert_eq!(input.amount_in, 1_000);
        assert_eq!(input.direction, Direction::Zero);
        assert_eq!(input.vault_a, 20_000_000);
        assert_eq!(input.vault_b, 5_000_000);
        assert_eq!(input.pool, pool);
        assert_eq!(input.ladder, &ladder);
        assert_eq!(input.table_adjust, Fp48::ZERO);
        assert!(!input.program_header_scan_hit);
        assert_eq!(input.side_pair, Fp48::ZERO);
        assert!(!input.pair_flag);
        assert_eq!(input.quote_age, 17);
        assert_eq!(input.trailing_scale, 0);
        assert_eq!(input.liquidity_scale, 1_000);
        assert_eq!(input.rules_result, OptionalRulesResult::Absent);
    }

    #[test]
    fn simulate_quote_flat_directions() {
        let pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, FP48_ONE);
        let ladder = zero_ladder();
        let zero = simulate_quote(
            1_000,
            &Direction::Zero,
            5_000_000,
            5_000_000,
            &pool,
            &ladder,
            10,
        )
        .expect("direction 0");
        assert_eq!(zero.amount_out, 2_000);
        assert_eq!(zero.price.raw(), 2 * FP48_ONE);

        let one = simulate_quote(
            2_000,
            &Direction::One,
            5_000_000,
            5_000_000,
            &pool,
            &ladder,
            0,
        )
        .expect("direction 1");
        assert_eq!(one.amount_out, 1_000);
        assert_eq!(one.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn simulate_quote_section10_vector() {
        let pool = section10_pool();
        let ladder = zero_ladder();
        let priced = simulate_quote(
            1_000_000,
            &Direction::Zero,
            20_000_000,
            5_000_000,
            &pool,
            &ladder,
            0,
        )
        .expect("section 10");
        assert_eq!(priced.amount_out, 1_998_475);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn simulate_quote_uses_live_price_from_live_quotes() {
        let pool = flat_pool(PoolPhase::LiveQuotes, FP48_ONE, 2 * FP48_ONE);
        let ladder = zero_ladder();
        let priced = simulate_quote(
            1_000,
            &Direction::Zero,
            5_000_000,
            5_000_000,
            &pool,
            &ladder,
            0,
        )
        .expect("live price");
        assert_eq!(priced.amount_out, 2_000);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn simulate_quote_returns_core_failures() {
        let mut pool = flat_pool(PoolPhase::Created, 0, 0);
        let ladder = zero_ladder();
        let err = simulate_quote(
            1_000,
            &Direction::Zero,
            5_000_000,
            5_000_000,
            &pool,
            &ladder,
            0,
        )
        .expect_err("zero price");
        assert_eq!(err, CoreError::NonPositivePrice);

        pool.published_price = Fp48::new(2 * FP48_ONE);
        let err = simulate_quote(
            (i64::MAX as u64) + 1,
            &Direction::Zero,
            5_000_000,
            5_000_000,
            &pool,
            &ladder,
            0,
        )
        .expect_err("amount above signed max");
        assert_eq!(err, CoreError::AmountExceedsSignedMax);
    }

    fn short_swap<'a>(
        pool: &'a QuotePoolFields,
        ladder: &'a [LadderPair; LADDER_PAIR_COUNT],
        direction: u8,
        quote_slot: u64,
        clock_slot: u64,
        max_age: u64,
    ) -> ShortSwapSimulation<'a> {
        ShortSwapSimulation {
            amount_in: 1_000,
            direction,
            vault_a: 5_000_000,
            vault_b: 5_000_000,
            pool,
            ladder,
            live_slot: 0,
            quote_slot,
            max_age,
            clock_slot,
            last_restart_slot: 40,
        }
    }

    #[test]
    fn simulate_short_swap_section10_vector() {
        let pool = section10_pool();
        let ladder = zero_ladder();
        let mut swap = short_swap(&pool, &ladder, 0, 100, 100, 20);
        swap.amount_in = 1_000_000;
        swap.vault_a = 20_000_000;
        let priced = simulate_short_swap(&swap).expect("section 10");
        assert_eq!(priced.amount_out, 1_998_475);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn simulate_short_swap_age_lowers_payout() {
        let mut pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, 0);
        pool.quote_divisor = 1_000;
        let ladder = zero_ladder();
        let young = short_swap(&pool, &ladder, 0, 100, 100, 20);
        let aged = short_swap(&pool, &ladder, 0, 90, 100, 20);
        let young_out = simulate_short_swap(&young).expect("age 0");
        let aged_out = simulate_short_swap(&aged).expect("age 10");
        assert_eq!(young_out.amount_out, 2_000);
        assert!(aged_out.amount_out < young_out.amount_out);
    }

    #[test]
    fn simulate_short_swap_rejects_direction_and_stale_quotes() {
        let pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, 0);
        let ladder = zero_ladder();
        let bad_direction = short_swap(&pool, &ladder, 2, 100, 100, 20);
        assert_eq!(
            simulate_short_swap(&bad_direction),
            Err(SimulationError::BadDirection)
        );

        let stale = short_swap(&pool, &ladder, 0, 90, 100, 9);
        assert_eq!(
            simulate_short_swap(&stale),
            Err(SimulationError::QuoteTooOld)
        );

        let live = flat_pool(PoolPhase::LiveQuotes, FP48_ONE, 2 * FP48_ONE);
        let mut zero_live = short_swap(&live, &ladder, 0, 100, 100, 20);
        zero_live.live_slot = 0;
        assert_eq!(
            simulate_short_swap(&zero_live),
            Err(SimulationError::LiveSlotZero)
        );
    }

    #[test]
    fn simulate_short_swap_twenty_five_basis_points() {
        let mut pool = flat_pool(PoolPhase::Created, 2 * FP48_ONE, 0);
        pool.quote_divisor = 1_000;
        let ladder = zero_ladder();
        let mut swap = short_swap(&pool, &ladder, 0, 75, 100, 40);
        swap.amount_in = 1_000_000;
        swap.vault_a = 20_000_000;
        let priced = simulate_short_swap(&swap).expect("25 basis points");
        assert_eq!(priced.amount_out, 1_995_012);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }
}
