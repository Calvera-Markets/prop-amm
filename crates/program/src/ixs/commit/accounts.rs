//! Commit-curve and commit-oracle account checks.
//!
//! Account order is the program's assignment. Spec §5 names the roles and
//! leaves the order out.
//!
//! Required: authority signer, writable pool.
//! Optional: vault A, then vault B. Both vaults must be present together.
//! Mint accounts are omitted. The vault owner selects Token or Token-2022.

use pinocchio::{AccountView, Address};
use propamm_core::{VaultBalances, POOL_SEED};

use crate::{
    error::PropammError,
    pool::pool_layout::Pool,
    utils::token::{
        check_token_account_owner_and_mint, classify_token_program, token_account_amount,
        TokenProgramIds,
    },
};

/// Commit accounts. Declaration order is the account order.
#[repr(usize)]
#[derive(Clone, Copy)]
pub enum AccIdx {
    /// Authority signer.
    Authority,
    /// Writable pool PDA.
    Pool,
    /// Optional vault A.
    VaultA,
    /// Optional vault B.
    VaultB,
}

/// Account count when vaults are omitted. `VaultA` is the first omitted account.
pub const COMMIT_ACCOUNT_COUNT: usize = AccIdx::VaultA as usize;

/// Account count when both vaults are present.
pub const COMMIT_ACCOUNT_COUNT_WITH_VAULTS: usize = AccIdx::VaultB as usize + 1;

/// Resolve and check commit accounts against the loaded `pool`.
///
/// Returns vault balances when both vault accounts are present.
pub fn check_commit_accounts(
    accounts: &[AccountView],
    pool: &Pool,
    pool_account: &AccountView,
    program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<Option<VaultBalances>, PropammError> {
    if accounts.len() != COMMIT_ACCOUNT_COUNT && accounts.len() != COMMIT_ACCOUNT_COUNT_WITH_VAULTS
    {
        return Err(PropammError::CommitAccountsMissing);
    }

    let authority = &accounts[AccIdx::Authority as usize];
    check_authority(authority, pool)?;
    check_pool_pda(pool, pool_account, program_id)?;

    if accounts.len() == COMMIT_ACCOUNT_COUNT_WITH_VAULTS {
        Ok(Some(check_vault_pair(
            &accounts[AccIdx::VaultA as usize],
            &accounts[AccIdx::VaultB as usize],
            pool,
            pool_account,
            program_id,
            program_ids,
        )?))
    } else {
        Ok(None)
    }
}

fn check_authority(authority: &AccountView, pool: &Pool) -> Result<(), PropammError> {
    if !authority.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    if authority.address() != &pool.authority.0 {
        return Err(PropammError::WrongAuthority);
    }
    Ok(())
}

fn check_pool_pda(
    pool: &Pool,
    pool_account: &AccountView,
    program_id: &Address,
) -> Result<(), PropammError> {
    match Address::try_find_program_address(
        &[
            POOL_SEED,
            pool.authority.0.as_ref(),
            pool.mint_b.0.as_ref(),
            pool.mint_a.0.as_ref(),
        ],
        program_id,
    ) {
        Some((expected, _)) => {
            if pool_account.address() == &expected {
                Ok(())
            } else {
                Err(PropammError::WrongPoolPda)
            }
        }
        None => Err(PropammError::WrongPoolPda),
    }
}

fn check_vault_pair(
    vault_a: &AccountView,
    vault_b: &AccountView,
    pool: &Pool,
    pool_account: &AccountView,
    program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<VaultBalances, PropammError> {
    let vault_a_amount = check_commit_vault(
        vault_a,
        pool_account,
        &pool.vault_a.0,
        &pool.mint_a.0,
        program_id,
        program_ids,
    )?;
    let vault_b_amount = check_commit_vault(
        vault_b,
        pool_account,
        &pool.vault_b.0,
        &pool.mint_b.0,
        program_id,
        program_ids,
    )?;
    Ok(VaultBalances {
        vault_a: vault_a_amount,
        vault_b: vault_b_amount,
    })
}

fn check_commit_vault(
    vault: &AccountView,
    pool_account: &AccountView,
    expected_vault: &Address,
    mint: &Address,
    program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<u64, PropammError> {
    if vault.address() != expected_vault {
        return Err(PropammError::WrongVaultAddress);
    }
    let token_program = vault_token_program(vault, program_ids)?;
    check_token_account_owner_and_mint(vault, mint, token_program)?;
    match Address::try_find_program_address(
        &[
            pool_account.address().as_ref(),
            token_program.as_ref(),
            mint.as_ref(),
        ],
        program_id,
    ) {
        Some((expected, _)) => {
            if vault.address() == &expected {
                token_account_amount(vault)
            } else {
                Err(PropammError::WrongVaultPda)
            }
        }
        None => Err(PropammError::WrongVaultPda),
    }
}

fn vault_token_program<'a>(
    vault: &AccountView,
    program_ids: &'a TokenProgramIds<'a>,
) -> Result<&'a Address, PropammError> {
    if vault.owned_by(program_ids.token) {
        classify_token_program(program_ids.token, program_ids)?;
        Ok(program_ids.token)
    } else if vault.owned_by(program_ids.token_2022) {
        classify_token_program(program_ids.token_2022, program_ids)?;
        Ok(program_ids.token_2022)
    } else {
        Err(PropammError::WrongTokenAccountOwner)
    }
}
