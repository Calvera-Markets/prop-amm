//! Checked short-swap context.
//!
//! The context is the result of the account, age, and restart checks.
//! Token balances are not read here, no tokens move, and the quote is not called.

use pinocchio::AccountView;
use propamm_core::{Direction, Fp48};

/// Accounts and quote inputs that passed the short-swap checks.
///
/// The user account is kept for the receipt and does not have to sign. The
/// source token account's owner is the account that must sign the pull.
/// `table_adjust` is 0 and `program_header_scan_hit` is false.
pub struct CheckedSwap<'a> {
    /// User account. Present, and not required to sign.
    pub user: &'a AccountView,
    /// Pool account. Writable, program-owned, and the pool PDA.
    pub pool: &'a AccountView,
    /// Vault A. Writable, equal to the pool's vault A, and the vault PDA.
    pub vault_a: &'a AccountView,
    /// Vault B. Writable, equal to the pool's vault B, and the vault PDA.
    pub vault_b: &'a AccountView,
    /// User token account for mint A.
    pub user_token_a: &'a AccountView,
    /// User token account for mint B.
    pub user_token_b: &'a AccountView,
    /// Mint A. Address matches the pool, and its owner is token program A.
    pub mint_a: &'a AccountView,
    /// Mint B. Address matches the pool, and its owner is token program B.
    pub mint_b: &'a AccountView,
    /// Token program for mint A.
    pub token_program_a: &'a AccountView,
    /// Token program for mint B.
    pub token_program_b: &'a AccountView,
    /// Owner of the source token account. This account signed.
    pub source_authority: &'a AccountView,
    /// Token account the pull will debit. Direction 0 is user token B.
    pub source: &'a AccountView,
    /// Token account the payout will credit. Direction 0 is user token A.
    pub destination: &'a AccountView,
    /// Mint of `source`.
    pub source_mint: &'a AccountView,
    /// Mint of `destination`.
    pub destination_mint: &'a AccountView,
    /// Token program of `source`.
    pub source_token_program: &'a AccountView,
    /// Token program of `destination`.
    pub destination_token_program: &'a AccountView,
    /// Amount the user pays, in source-mint base units.
    pub amount_in: u64,
    /// Direction. 0 pays vault A and collects vault B. 1 is the reverse.
    pub direction: Direction,
    /// Slots from the aged quote slot to the clock. Equal to max age is allowed.
    pub quote_age: u64,
    /// Table adjust passed to the quote. Core short swap passes 0.
    pub table_adjust: Fp48,
    /// Program-header scan hit passed to the quote. Core short swap passes false.
    pub program_header_scan_hit: bool,
    /// Pool PDA bump, checked against the derived bump.
    pub pool_bump: u8,
    /// Decimals of mint A.
    pub mint_a_decimals: u8,
    /// Decimals of mint B.
    pub mint_b_decimals: u8,
}

/// Table adjust the core short swap passes to the quote.
pub const CORE_TABLE_ADJUST: Fp48 = Fp48::ZERO;

/// Program-header scan hit the core short swap passes to the quote.
pub const CORE_PROGRAM_HEADER_SCAN_HIT: bool = false;

/// Side pair the core short swap passes. The pair flag stays clear, so the quote adds this value.
pub const CORE_SIDE_PAIR: Fp48 = Fp48::ZERO;

/// Pair flag the core short swap passes. Clear means the quote adds the side pair.
pub const CORE_PAIR_FLAG: bool = false;

/// Trailing scale the core short swap passes, in basis points.
pub const CORE_TRAILING_SCALE: i64 = 0;

/// Liquidity scale the core short swap passes. Values below 1,001 leave the total unchanged.
pub const CORE_LIQUIDITY_SCALE: u64 = 1_000;
