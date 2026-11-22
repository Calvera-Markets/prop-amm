//! Token and Token-2022 `TransferChecked` CPI helpers.

use pinocchio::{
    cpi::{Seed, Signer},
    AccountView, Address,
};
use pinocchio_token_2022::instructions::TransferChecked;

use crate::error::PropammError;

use super::account::{
    check_token_account_owner_and_mint, check_token_account_writable, check_user_token_account,
};
use super::mint::check_mint;

/// Token and Token-2022 program addresses supplied by the caller.
#[derive(Clone, Copy, Debug)]
pub struct TokenProgramIds<'a> {
    /// Legacy SPL Token program address.
    pub token: &'a Address,
    /// Token-2022 program address.
    pub token_2022: &'a Address,
}

/// Accounts and amount for one token transfer.
pub struct TokenTransfer<'a> {
    /// Source token account.
    pub source: &'a AccountView,
    /// Destination token account.
    pub dest: &'a AccountView,
    /// Source owner or delegate, or the pool PDA for a vault payout.
    pub authority: &'a AccountView,
    /// Mint of both token accounts.
    pub mint: &'a AccountView,
    /// Token program account. Address must be Token or Token-2022.
    pub token_program: &'a AccountView,
    /// Amount to transfer, in mint base units.
    pub amount: u64,
    /// Allowed Token and Token-2022 program addresses.
    pub program_ids: TokenProgramIds<'a>,
}

/// Transfer `amount` from `source` to `dest` with the authority as a signer.
///
/// Returns the transferred amount on success.
pub fn transfer_tokens(transfer: &TokenTransfer<'_>) -> Result<u64, PropammError> {
    transfer_tokens_signed(transfer, &[])
}

/// Transfer `amount` from `source` to `dest`, signing with `signers`.
///
/// Pool vault payouts pass the pool PDA seeds and bump in `signers`. An empty
/// signer slice requires `authority` to be a transaction signer. Returns the
/// transferred amount on success.
pub fn transfer_tokens_signed(
    transfer: &TokenTransfer<'_>,
    signers: &[Signer],
) -> Result<u64, PropammError> {
    check_token_account_writable(transfer.source)?;
    check_token_account_writable(transfer.dest)?;
    if signers.is_empty() && !transfer.authority.is_signer() {
        return Err(PropammError::MissingTokenAuthoritySignature);
    }
    let decimals = check_mint(transfer.mint, transfer.token_program, &transfer.program_ids)?;
    check_token_account_owner_and_mint(
        transfer.source,
        transfer.mint.address(),
        transfer.token_program.address(),
    )?;
    check_token_account_owner_and_mint(
        transfer.dest,
        transfer.mint.address(),
        transfer.token_program.address(),
    )?;
    check_user_token_account(
        transfer.source,
        transfer.mint,
        transfer.token_program,
        &transfer.program_ids,
    )?;
    check_user_token_account(
        transfer.dest,
        transfer.mint,
        transfer.token_program,
        &transfer.program_ids,
    )?;
    invoke_transfer_checked(transfer, decimals, signers)?;
    Ok(transfer.amount)
}

/// Build pool PDA signer seeds: `pool`, authority, mint B, mint A, bump.
pub fn pool_pda_signer_seeds<'a>(
    pool_seed: &'a [u8],
    authority: &'a [u8],
    mint_b: &'a [u8],
    mint_a: &'a [u8],
    bump: &'a [u8; 1],
) -> [Seed<'a>; 5] {
    [
        Seed::from(pool_seed),
        Seed::from(authority),
        Seed::from(mint_b),
        Seed::from(mint_a),
        Seed::from(bump.as_ref()),
    ]
}

fn invoke_transfer_checked(
    transfer: &TokenTransfer<'_>,
    decimals: u8,
    signers: &[Signer],
) -> Result<(), PropammError> {
    match (TransferChecked {
        from: transfer.source,
        mint: transfer.mint,
        to: transfer.dest,
        authority: transfer.authority,
        amount: transfer.amount,
        decimals,
        token_program: transfer.token_program.address(),
    })
    .invoke_signed(signers)
    {
        Ok(()) => Ok(()),
        Err(_) => Err(PropammError::TokenCpiFailed),
    }
}
