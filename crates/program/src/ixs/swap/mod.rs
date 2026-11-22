//! Short swap.
//!
//! The instruction requires the pool, both vaults, both mints, both token
//! programs, the clock, the instructions sysvar, the last-restart sysvar, both
//! user token accounts, and a direction of 0 or 1. Quote age comes from the
//! clock. A passing check reads both vault balances, asks the
//! quote engine for the payout, pays that amount from the output vault, pulls
//! the input amount, and writes the receipt.

pub(crate) mod accounts;
mod context;
mod freshness;
mod quote;
mod settle;
pub(crate) mod sysvar;

use pinocchio::{AccountView, Address, ProgramResult};

use crate::{
    error::PropammError,
    ixs::swap::{
        accounts::{
            bind_accounts, load_pool, parse_short_swap_body, require_mints, require_user_tokens,
            require_vaults,
        },
        context::{CORE_PROGRAM_HEADER_SCAN_HIT, CORE_TABLE_ADJUST},
        freshness::quote_freshness,
        settle::settle_short_swap,
        sysvar::{read_last_restart_slot, require_instructions_sysvar},
    },
    utils::sysvar::read_clock_slot,
    utils::token::TokenProgramIds,
};

pub use context::CheckedSwap;

/// Run the short-swap checks and return the checked context.
pub fn check_short_swap<'a>(
    program_id: &Address,
    accounts: &'a [AccountView],
    instruction_body: &[u8],
    token_programs: &TokenProgramIds<'_>,
) -> Result<CheckedSwap<'a>, PropammError> {
    let (amount_in, direction) = parse_short_swap_body(instruction_body)?;
    let bound = bind_accounts(accounts)?;
    let loaded = load_pool(bound.pool, program_id)?;
    require_vaults(&bound, &loaded, program_id)?;
    let (mint_a_decimals, mint_b_decimals) = require_mints(&bound, &loaded, token_programs)?;
    let sides = require_user_tokens(&bound, &direction, token_programs)?;
    require_instructions_sysvar(bound.instructions)?;
    let clock_slot = read_clock_slot(bound.clock)?;
    let last_restart_slot = read_last_restart_slot(bound.last_restart)?;
    let freshness = quote_freshness(
        loaded.phase,
        loaded.live_slot,
        loaded.quote_slot,
        loaded.max_age,
        clock_slot,
        last_restart_slot,
    )?;
    Ok(CheckedSwap {
        user: bound.user,
        pool: bound.pool,
        vault_a: bound.vault_a,
        vault_b: bound.vault_b,
        user_token_a: bound.user_token_a,
        user_token_b: bound.user_token_b,
        mint_a: bound.mint_a,
        mint_b: bound.mint_b,
        token_program_a: bound.token_program_a,
        token_program_b: bound.token_program_b,
        source_authority: bound.source_authority,
        source: sides.source,
        destination: sides.destination,
        source_mint: sides.source_mint,
        destination_mint: sides.destination_mint,
        source_token_program: sides.source_token_program,
        destination_token_program: sides.destination_token_program,
        amount_in,
        direction,
        quote_age: freshness.quote_age,
        table_adjust: CORE_TABLE_ADJUST,
        program_header_scan_hit: CORE_PROGRAM_HEADER_SCAN_HIT,
        pool_bump: loaded.bump,
        mint_a_decimals,
        mint_b_decimals,
    })
}

/// Short swap entry. Checks pass through [`check_short_swap`], then the quote,
/// settlement, and receipt run.
pub fn process_short_swap(
    program_id: &Address,
    accounts: &[AccountView],
    instruction_body: &[u8],
) -> ProgramResult {
    let token = crate::token_program_id();
    let token_2022 = crate::token_2022_program_id();
    let token_programs = TokenProgramIds {
        token: &token,
        token_2022: &token_2022,
    };
    let checked = check_short_swap(program_id, accounts, instruction_body, &token_programs)?;
    settle_short_swap(program_id, &checked, &token_programs)?;
    Ok(())
}
