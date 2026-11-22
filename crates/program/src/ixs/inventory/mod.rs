//! Authority withdrawals, deposits, and the inventory mark.
//!
//! Withdraw moves both vaults to named destinations and stamps the inventory
//! mark. Deposit moves tokens from a source that is not a vault into one
//! vault. A zero amount skips that transfer. The pool PDA signs vault payouts.

mod accounts;
mod layout;

use pinocchio::{cpi::Signer, AccountView, Address};
use propamm_core::{accept_inventory_mark, POOL_SEED};

use crate::{
    error::PropammError,
    ixs::inventory::{
        accounts::{
            check_deposit_accounts, check_withdraw_accounts, DepositAccounts, WithdrawAccounts,
        },
        layout::{decode_deposit_request, decode_withdraw_request},
    },
    pool::PoolAccountMut,
    utils::token::{
        pool_pda_signer_seeds, transfer_tokens, transfer_tokens_signed, TokenProgramIds,
        TokenTransfer,
    },
};

pub use accounts::{DEPOSIT_ACCOUNT_COUNT, WITHDRAW_ACCOUNT_COUNT};
pub use layout::{
    decode_deposit_request as decode_deposit, decode_withdraw_request as decode_withdraw,
    encode_deposit_request, encode_withdraw_request, DepositRequest, WithdrawRequest,
    DEPOSIT_REQUEST_LEN, WITHDRAW_REQUEST_LEN,
};

/// Withdraw both vaults and stamp the inventory mark from `body`.
pub fn withdraw(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let request = decode_withdraw_request(body)?;
    accept_inventory_mark(request.inventory_mark).map_err(PropammError::from)?;
    let resolved = check_withdraw_accounts(accounts, program_id, program_ids)?;
    withdraw_vault(
        &resolved,
        resolved.vault_a,
        resolved.dest_a,
        resolved.mint_a,
        resolved.token_program_a,
        request.amount_a,
        program_ids,
    )?;
    withdraw_vault(
        &resolved,
        resolved.vault_b,
        resolved.dest_b,
        resolved.mint_b,
        resolved.token_program_b,
        request.amount_b,
        program_ids,
    )?;
    stamp_inventory_mark(resolved.pool, program_id, request.inventory_mark)
}

/// Deposit into one vault from `body`.
pub fn deposit(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let request = decode_deposit_request(body)?;
    let resolved = check_deposit_accounts(accounts, program_id, program_ids)?;
    deposit_vault(&resolved, request.amount, program_ids)
}

fn withdraw_vault(
    resolved: &WithdrawAccounts<'_>,
    vault: &AccountView,
    dest: &AccountView,
    mint: &AccountView,
    token_program: &AccountView,
    amount: u64,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    if amount == 0 {
        return Ok(());
    }
    let bump = [resolved.pool_fields.bump];
    let seeds = pool_pda_signer_seeds(
        POOL_SEED,
        resolved.pool_fields.authority.as_ref(),
        resolved.pool_fields.mint_b.as_ref(),
        resolved.pool_fields.mint_a.as_ref(),
        &bump,
    );
    let signer = Signer::from(seeds.as_slice());
    transfer_tokens_signed(
        &TokenTransfer {
            source: vault,
            dest,
            authority: resolved.pool,
            mint,
            token_program,
            amount,
            program_ids: TokenProgramIds {
                token: program_ids.token,
                token_2022: program_ids.token_2022,
            },
        },
        &[signer],
    )?;
    Ok(())
}

fn deposit_vault(
    resolved: &DepositAccounts<'_>,
    amount: u64,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    if amount == 0 {
        return Ok(());
    }
    transfer_tokens(&TokenTransfer {
        source: resolved.source,
        dest: resolved.vault,
        authority: resolved.authority,
        mint: resolved.mint,
        token_program: resolved.token_program,
        amount,
        program_ids: TokenProgramIds {
            token: program_ids.token,
            token_2022: program_ids.token_2022,
        },
    })?;
    Ok(())
}

fn stamp_inventory_mark(
    pool_account: &AccountView,
    program_id: &Address,
    inventory_mark: i64,
) -> Result<(), PropammError> {
    let mark = match u64::try_from(inventory_mark) {
        Ok(mark) => mark,
        Err(_) => return Err(PropammError::NegativeInventoryMark),
    };
    let mut loaded = PoolAccountMut::load(pool_account, program_id)?;
    let pool = loaded.view_mut()?;
    pool.inventory_mark = mark;
    Ok(())
}
