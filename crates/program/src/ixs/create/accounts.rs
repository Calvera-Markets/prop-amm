//! Create-pool account checks.
//!
//! Account order is the program's assignment. Spec §5 names the roles and
//! leaves the order out.
//!
//! Setup form: admin, pool, vault A, vault B, mint A, mint B, token program A,
//! token program B, system program.
//! Live form: the same nine accounts, then the clock sysvar.

use pinocchio::{AccountView, Address};
use propamm_core::POOL_SEED;

use crate::{
    error::PropammError,
    ixs::create::layout::{CreateLanding, CreateRequest},
    utils::token::{check_mint, check_vault_pda, TokenProgramIds},
};

/// Create-pool accounts. Declaration order is the account order.
#[repr(usize)]
#[derive(Clone, Copy)]
pub enum AccIdx {
    /// Admin signer and rent payer.
    Admin,
    /// Uninitialized pool PDA.
    Pool,
    /// Uninitialized vault A PDA.
    VaultA,
    /// Uninitialized vault B PDA.
    VaultB,
    /// Mint A.
    MintA,
    /// Mint B.
    MintB,
    /// Token program that owns mint A.
    TokenProgramA,
    /// Token program that owns mint B.
    TokenProgramB,
    /// System program.
    SystemProgram,
    /// Clock sysvar. Present on the live form only.
    Clock,
}

/// Account count of the setup create form. `Clock` is the first account past that form.
pub const SETUP_ACCOUNT_COUNT: usize = AccIdx::Clock as usize;

/// Account count of the live create form.
pub const LIVE_ACCOUNT_COUNT: usize = SETUP_ACCOUNT_COUNT + 1;

/// Accounts resolved for one create call.
pub struct CreateAccounts<'a> {
    /// Admin signer.
    pub admin: &'a AccountView,
    /// Pool PDA.
    pub pool: &'a AccountView,
    /// Vault A PDA.
    pub vault_a: &'a AccountView,
    /// Vault B PDA.
    pub vault_b: &'a AccountView,
    /// Mint A.
    pub mint_a: &'a AccountView,
    /// Mint B.
    pub mint_b: &'a AccountView,
    /// Token program A.
    pub token_program_a: &'a AccountView,
    /// Token program B.
    pub token_program_b: &'a AccountView,
    /// Clock slot. Zero on the setup form.
    pub clock_slot: u64,
    /// Pool PDA bump.
    pub pool_bump: u8,
    /// Vault A PDA bump.
    pub vault_a_bump: u8,
    /// Vault B PDA bump.
    pub vault_b_bump: u8,
}

/// Resolve and check create accounts for `request`.
pub fn check_create_accounts<'a>(
    accounts: &'a [AccountView],
    request: &CreateRequest,
    program_id: &Address,
    admin_key: &Address,
    system_program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<CreateAccounts<'a>, PropammError> {
    let landing = request.landing_form()?;
    let needed = match landing {
        CreateLanding::Setup => SETUP_ACCOUNT_COUNT,
        CreateLanding::Live => LIVE_ACCOUNT_COUNT,
    };
    if accounts.len() < needed {
        return Err(match landing {
            CreateLanding::Live if accounts.len() == SETUP_ACCOUNT_COUNT => {
                PropammError::ClockMissing
            }
            CreateLanding::Setup | CreateLanding::Live => PropammError::CreateAccountsMissing,
        });
    }

    let admin = &accounts[AccIdx::Admin as usize];
    let pool = &accounts[AccIdx::Pool as usize];
    let vault_a = &accounts[AccIdx::VaultA as usize];
    let vault_b = &accounts[AccIdx::VaultB as usize];
    let mint_a = &accounts[AccIdx::MintA as usize];
    let mint_b = &accounts[AccIdx::MintB as usize];
    let token_program_a = &accounts[AccIdx::TokenProgramA as usize];
    let token_program_b = &accounts[AccIdx::TokenProgramB as usize];
    let system_program = &accounts[AccIdx::SystemProgram as usize];

    check_admin(admin, admin_key)?;
    check_uninitialized_writable(pool)?;
    check_uninitialized_writable(vault_a)?;
    check_uninitialized_writable(vault_b)?;
    if system_program.address() != system_program_id {
        return Err(PropammError::WrongSystemProgram);
    }
    if mint_a.address() != &request.mint_a.0 {
        return Err(PropammError::WrongMint);
    }
    if mint_b.address() != &request.mint_b.0 {
        return Err(PropammError::WrongMint);
    }
    check_mint(mint_a, token_program_a, program_ids)?;
    check_mint(mint_b, token_program_b, program_ids)?;

    let pool_bump = find_pool_bump(request, program_id, pool)?;
    let vault_a_bump = check_vault_pda(vault_a, pool, token_program_a, mint_a, program_id)?;
    let vault_b_bump = check_vault_pda(vault_b, pool, token_program_b, mint_b, program_id)?;

    let clock_slot = match landing {
        CreateLanding::Setup => 0,
        CreateLanding::Live => {
            crate::utils::sysvar::read_clock_slot(&accounts[AccIdx::Clock as usize])?
        }
    };

    Ok(CreateAccounts {
        admin,
        pool,
        vault_a,
        vault_b,
        mint_a,
        mint_b,
        token_program_a,
        token_program_b,
        clock_slot,
        pool_bump,
        vault_a_bump,
        vault_b_bump,
    })
}

fn check_admin(admin: &AccountView, admin_key: &Address) -> Result<(), PropammError> {
    if admin.address() != admin_key {
        return Err(PropammError::NotAdmin);
    }
    if !admin.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    if !admin.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    Ok(())
}

fn check_uninitialized_writable(account: &AccountView) -> Result<(), PropammError> {
    if !account.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    if !account.is_data_empty() {
        return Err(PropammError::AccountAlreadyInitialized);
    }
    Ok(())
}

fn find_pool_bump(
    request: &CreateRequest,
    program_id: &Address,
    pool: &AccountView,
) -> Result<u8, PropammError> {
    match Address::try_find_program_address(
        &[
            POOL_SEED,
            request.fallback.0.as_ref(),
            request.mint_b.0.as_ref(),
            request.mint_a.0.as_ref(),
        ],
        program_id,
    ) {
        Some((expected, bump)) => {
            if pool.address() == &expected {
                Ok(bump)
            } else {
                Err(PropammError::WrongPoolPda)
            }
        }
        None => Err(PropammError::WrongPoolPda),
    }
}
