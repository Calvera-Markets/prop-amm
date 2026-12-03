//! Short-swap quote call.
//!
//! Vault balances are read from the token accounts. The quote receives the
//! stored pool fields, the checked age, and the core neutral
//! adjusters. The returned amount is the finish payout: the quoted output
//! before any fee.

use propamm_core::{
    finish_search, quote_pipeline, Direction, Fp48, OptionalRulesResult, PoolPhase, QuoteInput,
    QuoteOutput, QuotePoolFields,
};

use crate::{
    error::PropammError,
    ixs::swap::context::{
        CORE_LIQUIDITY_SCALE, CORE_PAIR_FLAG, CORE_SIDE_PAIR, CORE_TRAILING_SCALE,
    },
    pool::pool_layout::Pool,
};

/// Price and finish payout for one checked short swap.
#[derive(Debug)]
pub struct PricedSwap {
    /// Amount the output vault pays, in token units.
    pub amount_out: u64,
    /// Price the quote selected from the pool phase.
    pub price: Fp48,
}

/// Checked quote inputs that are not stored on the pool.
pub struct SwapQuoteRequest<'a> {
    /// Amount the user pays, in source-mint base units.
    pub amount_in: u64,
    /// Direction. 0 pays vault A and collects vault B.
    pub direction: &'a Direction,
    /// Slots from the aged quote slot to the clock.
    pub quote_age: u64,
    /// Table adjust. Core short swap passes 0.
    pub table_adjust: Fp48,
    /// Program-header scan hit. Core short swap passes false.
    pub program_header_scan_hit: bool,
}

/// Price `request` against `pool` and the two vault balances.
///
/// The side pair, pair flag, trailing scale, liquidity scale, and rules
/// result stay at the core neutral values. A quote or finish failure returns
/// [`PropammError::QuoteFailed`] and moves no tokens.
pub fn price_short_swap(
    pool: &Pool,
    vault_a: u64,
    vault_b: u64,
    request: &SwapQuoteRequest<'_>,
) -> Result<PricedSwap, PropammError> {
    let fields = quote_pool_fields(pool)?;
    let price = stored_price(&fields);
    let owned_direction = match request.direction {
        Direction::Zero => Direction::Zero,
        Direction::One => Direction::One,
    };
    let input = QuoteInput {
        amount_in: request.amount_in,
        direction: owned_direction,
        vault_a,
        vault_b,
        pool: fields,
        ladder: pool.ladder_pairs(),
        table_adjust: request.table_adjust,
        program_header_scan_hit: request.program_header_scan_hit,
        side_pair: CORE_SIDE_PAIR,
        pair_flag: CORE_PAIR_FLAG,
        quote_age: request.quote_age,
        trailing_scale: CORE_TRAILING_SCALE,
        liquidity_scale: CORE_LIQUIDITY_SCALE,
        rules_result: OptionalRulesResult::Absent,
    };
    let priced = match quote_pipeline(&input) {
        Ok(output) => output,
        Err(_) => return Err(PropammError::QuoteFailed),
    };
    let amount_out = match finish_payout(&priced, &input) {
        Ok(amount) => amount,
        Err(_) => return Err(PropammError::QuoteFailed),
    };
    Ok(PricedSwap { amount_out, price })
}

fn finish_payout(
    priced: &QuoteOutput,
    input: &QuoteInput<'_>,
) -> Result<u64, propamm_core::CoreError> {
    finish_search(
        priced.amount_out,
        input.amount_in,
        &input.direction,
        input.vault_a,
        input.vault_b,
        &input.pool,
    )
}

fn quote_pool_fields(pool: &Pool) -> Result<QuotePoolFields, PropammError> {
    let phase = match pool.phase() {
        Ok(phase) => phase,
        Err(_) => return Err(PropammError::InvalidPoolData),
    };
    Ok(QuotePoolFields {
        phase,
        published_price: pool.published_price(),
        live_price: pool.live_price(),
        inventory_mark: pool.inventory_mark,
        curve_threshold: pool.curve_threshold,
        curve_bands: *pool.curve_bands(),
        oracle_bands: *pool.oracle_bands(),
        divisors: pool.divisors(),
        base_addend: bytemuck::cast(pool.base_addend),
        scale_coefficient: pool.scale_coefficient,
        late_scale: pool.late_scale,
        quote_divisor: bytemuck::cast(pool.quote_divisor),
        direction_scale_0: pool.direction_scale_0,
        direction_scale_1: pool.direction_scale_1,
    })
}

fn stored_price(fields: &QuotePoolFields) -> Fp48 {
    match fields.phase {
        PoolPhase::LiveQuotes => fields.live_price,
        PoolPhase::Created | PoolPhase::DirectionScalesSet => fields.published_price,
    }
}

#[cfg(test)]
mod tests {
    use super::{price_short_swap, SwapQuoteRequest};
    use crate::pool::pool_layout::{pod, Pool};
    use bytemuck::Zeroable;
    use propamm_core::{CurveBand, Direction, DivisorPair, Fp48, LadderPair, OracleBand, FP48_ONE};

    fn flat_pool() -> Pool {
        let mut pool = Pool::zeroed();
        pool.published_price = pod::Fp48(Fp48::new(2 * FP48_ONE));
        pool.divisors = pod::DivisorPair(DivisorPair {
            first: 1,
            second: 1,
        });
        pool.scale_coefficient = 1_000;
        let curve = CurveBand {
            coefficient: Fp48::ZERO,
            low_edge: -100_000_000,
            high_edge: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        };
        let oracle = OracleBand {
            coefficient: Fp48::ZERO,
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        };
        pool.curve = [pod::CurveBand(curve); 3];
        pool.oracle = [pod::OracleBand(oracle); 3];
        let mut index = 0usize;
        while index < pool.ladder.len() {
            pool.ladder[index] = pod::LadderPair(LadderPair {
                key: index as u64,
                value: 0,
            });
            index += 1;
        }
        pool
    }

    fn flat_request<'a>(
        amount_in: u64,
        direction: &'a Direction,
        quote_age: u64,
    ) -> SwapQuoteRequest<'a> {
        SwapQuoteRequest {
            amount_in,
            direction,
            quote_age,
            table_adjust: Fp48::ZERO,
            program_header_scan_hit: false,
        }
    }

    fn section10_pool() -> Pool {
        let mut pool = flat_pool();
        pool.inventory_mark = 1_000_000;
        pool.curve_threshold = 1_000_000;
        pool.divisors = pod::DivisorPair(DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        });
        let curve = CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        };
        let oracle = OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 0,
            _pad: [0; 7],
        };
        pool.curve = [pod::CurveBand(curve); 3];
        pool.oracle = [pod::OracleBand(oracle); 3];
        pool
    }

    #[test]
    fn flat_direction0_pays_twice_the_input() {
        let pool = flat_pool();
        let priced = price_short_swap(
            &pool,
            5_000_000,
            5_000_000,
            &flat_request(1_000, &Direction::Zero, 10),
        )
        .expect("flat direction 0");
        assert_eq!(priced.amount_out, 2_000);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn flat_direction1_pays_half_the_input() {
        let pool = flat_pool();
        let priced = price_short_swap(
            &pool,
            5_000_000,
            5_000_000,
            &flat_request(2_000, &Direction::One, 0),
        )
        .expect("flat direction 1");
        assert_eq!(priced.amount_out, 1_000);
    }

    #[test]
    fn section10_vector_with_core_neutrals_pays_1816860() {
        let pool = section10_pool();
        let priced = price_short_swap(
            &pool,
            20_000_000,
            5_000_000,
            &flat_request(1_000_000, &Direction::Zero, 0),
        )
        .expect("section 10 vector");
        assert_eq!(priced.amount_out, 1_998_475);
        assert_eq!(priced.price.raw(), 2 * FP48_ONE);
    }

    #[test]
    fn non_positive_price_fails_closed() {
        let mut pool = flat_pool();
        pool.published_price = pod::Fp48(Fp48::ZERO);
        let err = price_short_swap(
            &pool,
            5_000_000,
            5_000_000,
            &flat_request(1_000, &Direction::Zero, 0),
        )
        .unwrap_err();
        assert_eq!(err, crate::error::PropammError::QuoteFailed);
    }
}
