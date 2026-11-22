//! propAMM core SDK.
//!
//! This crate holds the quote math that the program, the client, and the
//! Aeneas proofs all share. It is `no_std`, uses no `alloc`, forbids `unsafe`,
//! and depends on nothing outside `core`.
//!
//! Instruction discriminators, account discriminators, pool account size, and
//! the SPL Token mint and token-account layout live here so `program`,
//! `client`, and `harness` share one definition without adding
//! dependencies to this crate.
//!
//! [`QuoteInput`] and [`QuoteOutput`] carry every quote input. The ladder on
//! [`QuoteInput`] is a borrow of the stored pool pairs. [`phase_adjust`] reads
//! that ladder and returns the phase adjustment. [`curve_band_value`] returns
//! the selected curve band's contribution to the running total.
//! [`oracle_band_value`] evaluates one selected oracle band.
//! [`quote_pipeline`] prices a [`QuoteInput`] and returns the amount before
//! finish. [`finish_search`] reverse-quotes that amount and returns the
//! payout, or a typed failure.
//!
//! [`accept_setup`] is the create-time acceptance check. Later writes call the
//! matching field check. [`curve_check`] runs the spec curve-check probe and
//! mode screen. [`bound_fit`] values vault B at the current price.

#![no_std]
#![forbid(unsafe_code)]

mod accept;
pub mod constants;
mod discriminator;
mod error;
mod finish;
mod instruction;
pub mod math;
mod pipeline;
mod quote;
pub mod spl_layout;

pub use accept::{
    accept_curve_bands, accept_divisors, accept_inventory_mark, accept_ladder, accept_oracle_bands,
    accept_setup, bound_fit, curve_band_probe, curve_check, oracle_packed_subtraction_sane,
    AcceptanceInput, CurveCheckInput, CurveProbeSide, VaultBalances,
};
pub use constants::{
    ACCOUNT_DISCRIMINATOR_OFFSET, ADDRESS_LEN, CURVE_BAND_COUNT, LADDER_PAIR_COUNT,
    ORACLE_BAND_COUNT, PHASE_OFFSET, POOL_ACCOUNT_LEN, POOL_SEED, SCALE, U64_LEN,
};
pub use discriminator::AccountDiscriminator;
pub use error::CoreError;
pub use finish::finish_search;
pub use instruction::Instruction;
pub use math::{
    apply_mode, ceil_div, ceil_div_wide, curve_band_value, fp48, fp48_from_u64, isqrt,
    ladder_lookup_key, mode_scale, oracle_band_value, oracle_mode, oracle_mode_with_drop,
    phase_adjust, sqrt_adjust, trunc_div, trunc_div_wide, trunc_shr48, trunc_shr48_wide, Fp48,
    FP48_FRAC_BITS, FP48_ONE, I256, SQRT_ROOT_SHIFT,
};
pub use pipeline::quote_pipeline;
pub use quote::{
    CurveBand, Direction, DivisorPair, LadderPair, OptionalRulesResult, OracleBand, PoolPhase,
    QuoteInput, QuoteOutput, QuotePoolFields,
};
pub use spl_layout::{
    MINT_ACCOUNT_LEN, MINT_DECIMALS_OFFSET, MINT_FREEZE_AUTHORITY_FLAG_OFFSET,
    MINT_IS_INITIALIZED_OFFSET, MINT_SUPPLY_OFFSET, TOKEN_ACCOUNT_AMOUNT_OFFSET, TOKEN_ACCOUNT_LEN,
    TOKEN_ACCOUNT_MINT_OFFSET, TOKEN_ACCOUNT_OWNER_OFFSET, TOKEN_ACCOUNT_STATE_OFFSET,
};

/// Crate identity used by skeleton dependents until the quote API exists.
pub fn crate_name() -> &'static str {
    "core"
}

#[cfg(test)]
mod tests {
    use super::crate_name;

    #[test]
    fn crate_name_is_stable() {
        assert_eq!(crate_name(), "core");
    }
}
