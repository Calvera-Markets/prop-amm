//! Setup-write and advance account checks.
//!
//! Account order is the program's assignment. Spec §5 names the roles and
//! leaves the order out.
//!
//! Setup writes: authority, pool.
//! Advance to live quotes: authority, pool, clock.

use pinocchio::{AccountView, Address};
use propamm_core::POOL_SEED;

use crate::{error::PropammError, pool::pool_layout::Pool, pool::PoolAccountMut};

/// Setup-write and advance accounts. Declaration order is the account order.
#[repr(usize)]
#[derive(Clone, Copy)]
pub enum AccIdx {
    /// Authority signer.
    Authority,
    /// Writable pool PDA.
    Pool,
    /// Clock sysvar. Present on advance to live quotes.
    Clock,
}

/// Account count of a setup write. `Clock` is the first account past that form.
pub const SETUP_WRITE_ACCOUNT_COUNT: usize = AccIdx::Clock as usize;

/// Account count of advance to live quotes.
pub const ADVANCE_ACCOUNT_COUNT: usize = SETUP_WRITE_ACCOUNT_COUNT + 1;

/// Accounts resolved for one setup write or advance.
pub struct SetupAccounts<'a> {
    /// Authority signer.
    pub authority: &'a AccountView,
    /// Writable pool account.
    pub pool: &'a AccountView,
}

/// Resolve and check setup-write accounts.
pub fn check_setup_write_accounts<'a>(
    accounts: &'a [AccountView],
    program_id: &Address,
) -> Result<SetupAccounts<'a>, PropammError> {
    if accounts.len() < SETUP_WRITE_ACCOUNT_COUNT {
        return Err(PropammError::SetupAccountsMissing);
    }
    let resolved = SetupAccounts {
        authority: &accounts[AccIdx::Authority as usize],
        pool: &accounts[AccIdx::Pool as usize],
    };
    check_authority_and_pool(&resolved, program_id)?;
    Ok(resolved)
}

/// Resolve and check advance-to-live-quotes accounts.
pub fn check_advance_accounts<'a>(
    accounts: &'a [AccountView],
    program_id: &Address,
) -> Result<SetupAccounts<'a>, PropammError> {
    if accounts.len() < ADVANCE_ACCOUNT_COUNT {
        return Err(match accounts.len() {
            SETUP_WRITE_ACCOUNT_COUNT => PropammError::ClockMissing,
            _ => PropammError::SetupAccountsMissing,
        });
    }
    let resolved = SetupAccounts {
        authority: &accounts[AccIdx::Authority as usize],
        pool: &accounts[AccIdx::Pool as usize],
    };
    check_authority_and_pool(&resolved, program_id)?;
    check_clock(&accounts[AccIdx::Clock as usize])?;
    Ok(resolved)
}

fn check_authority_and_pool(
    resolved: &SetupAccounts<'_>,
    program_id: &Address,
) -> Result<(), PropammError> {
    if !resolved.authority.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    if !resolved.pool.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    let loaded = PoolAccountMut::load(resolved.pool, program_id)?;
    let pool = loaded.view()?;
    check_pool_pda(pool, resolved.pool, program_id)?;
    if resolved.authority.address() != &pool.authority.0 {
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
        Some((expected, bump)) => {
            if pool_account.address() != &expected {
                return Err(PropammError::WrongPoolPda);
            }
            if pool.bump != bump {
                return Err(PropammError::WrongPoolPda);
            }
            Ok(())
        }
        None => Err(PropammError::WrongPoolPda),
    }
}

fn check_clock(clock: &AccountView) -> Result<(), PropammError> {
    crate::utils::sysvar::read_clock_slot(clock)?;
    Ok(())
}
