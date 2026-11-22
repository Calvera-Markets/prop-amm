//! Publish-price and clear-sequence account checks.
//!
//! Account order is the program's assignment. Spec §5 names the roles and
//! leaves the order out.
//!
//! Publish price: authority, pool, clock.
//! Clear quote sequence: authority, pool.

use pinocchio::{AccountView, Address};
use propamm_core::POOL_SEED;

use crate::{error::PropammError, pool::pool_layout::Pool, pool::PoolAccountMut};

/// Publish and clear-sequence accounts. Declaration order is the account order.
#[repr(usize)]
#[derive(Clone, Copy)]
pub enum AccIdx {
    /// Authority signer.
    Authority,
    /// Writable pool PDA.
    Pool,
    /// Clock sysvar. Present on publish only.
    Clock,
}

/// Account count of clear quote sequence. `Clock` is the first account past that form.
pub const CLEAR_ACCOUNT_COUNT: usize = AccIdx::Clock as usize;

/// Account count of publish price.
pub const PUBLISH_ACCOUNT_COUNT: usize = CLEAR_ACCOUNT_COUNT + 1;

/// Accounts resolved for one publish call.
pub struct PublishAccounts<'a> {
    /// Authority signer.
    pub authority: &'a AccountView,
    /// Writable pool.
    pub pool: &'a AccountView,
    /// Clock slot.
    pub clock_slot: u64,
}

/// Accounts resolved for one clear-sequence call.
pub struct ClearAccounts<'a> {
    /// Authority signer.
    pub authority: &'a AccountView,
    /// Writable pool.
    pub pool: &'a AccountView,
}

/// Resolve and check publish accounts.
pub fn check_publish_accounts<'a>(
    accounts: &'a [AccountView],
) -> Result<PublishAccounts<'a>, PropammError> {
    if accounts.len() < PUBLISH_ACCOUNT_COUNT {
        return Err(if accounts.len() == CLEAR_ACCOUNT_COUNT {
            PropammError::ClockMissing
        } else {
            PropammError::PublishAccountsMissing
        });
    }
    let authority = &accounts[AccIdx::Authority as usize];
    let pool = &accounts[AccIdx::Pool as usize];
    check_authority_signer(authority)?;
    check_pool_writable(pool)?;
    let clock_slot = crate::utils::sysvar::read_clock_slot(&accounts[AccIdx::Clock as usize])?;
    Ok(PublishAccounts {
        authority,
        pool,
        clock_slot,
    })
}

/// Resolve and check clear-sequence accounts.
pub fn check_clear_accounts<'a>(
    accounts: &'a [AccountView],
) -> Result<ClearAccounts<'a>, PropammError> {
    if accounts.len() < CLEAR_ACCOUNT_COUNT {
        return Err(PropammError::ClearAccountsMissing);
    }
    let authority = &accounts[AccIdx::Authority as usize];
    let pool = &accounts[AccIdx::Pool as usize];
    check_authority_signer(authority)?;
    check_pool_writable(pool)?;
    Ok(ClearAccounts { authority, pool })
}

/// Check that `pool` is the PDA seeded by the stored authority, mint B, and mint A,
/// and that `authority` is the stored pool authority.
pub fn check_loaded_pool(
    pool_account: &AccountView,
    pool: &Pool,
    authority: &AccountView,
    program_id: &Address,
) -> Result<(), PropammError> {
    check_pool_pda(pool_account, pool, program_id)?;
    if authority.address() != &pool.authority.0 {
        return Err(PropammError::WrongAuthority);
    }
    Ok(())
}

/// Load a writable pool owned by `program_id`.
pub fn load_pool<'a>(
    pool: &'a AccountView,
    program_id: &Address,
) -> Result<PoolAccountMut<'a>, PropammError> {
    PoolAccountMut::load(pool, program_id)
}

fn check_authority_signer(authority: &AccountView) -> Result<(), PropammError> {
    if !authority.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    Ok(())
}

fn check_pool_writable(pool: &AccountView) -> Result<(), PropammError> {
    if !pool.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    Ok(())
}

fn check_pool_pda(
    pool_account: &AccountView,
    pool: &Pool,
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
        Some((expected, bump)) => {
            if pool_account.address() == &expected && pool.bump == bump {
                Ok(())
            } else {
                Err(PropammError::WrongPoolPda)
            }
        }
        None => Err(PropammError::WrongPoolPda),
    }
}
