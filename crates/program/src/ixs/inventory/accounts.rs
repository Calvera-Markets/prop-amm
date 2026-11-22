//! Withdraw and deposit account checks.
//!
//! Account order is the program's assignment. Spec §5 names the roles and
//! leaves the order out. Transfer-checked CPIs also need the mint accounts.
//!
//! Withdraw: authority, pool, vault A, vault B, dest A, dest B, mint A, mint B,
//! token program A, token program B.
//! Deposit: authority, pool, vault, source, mint, token program.

use pinocchio::{AccountView, Address};
use propamm_core::POOL_SEED;

use crate::{
    error::PropammError,
    pool::PoolAccount,
    utils::token::{check_mint, check_user_token_account, check_vault_pda, TokenProgramIds},
};

use deposit::AccIdx as DepositAccIdx;
use withdraw::AccIdx as WithdrawAccIdx;

/// Withdraw accounts. Declaration order is the account order.
pub mod withdraw {
    #[repr(usize)]
    #[derive(Clone, Copy)]
    pub enum AccIdx {
        /// Authority signer.
        Authority,
        /// Pool PDA.
        Pool,
        /// Vault A.
        VaultA,
        /// Vault B.
        VaultB,
        /// Destination for vault A.
        DestA,
        /// Destination for vault B.
        DestB,
        /// Mint A.
        MintA,
        /// Mint B.
        MintB,
        /// Token program that owns mint A.
        TokenProgramA,
        /// Token program that owns mint B.
        TokenProgramB,
    }
}

/// Account count of a withdraw call.
pub const WITHDRAW_ACCOUNT_COUNT: usize = WithdrawAccIdx::TokenProgramB as usize + 1;

/// Deposit accounts. Declaration order is the account order.
///
/// The first two roles match withdraw. The rest name the single vault side.
pub mod deposit {
    #[repr(usize)]
    #[derive(Clone, Copy)]
    pub enum AccIdx {
        /// Authority signer.
        Authority,
        /// Pool PDA.
        Pool,
        /// Named vault.
        Vault,
        /// Deposit source token account.
        Source,
        /// Mint of the named vault.
        Mint,
        /// Token program that owns the deposit mint.
        TokenProgram,
    }
}

/// Account count of a deposit call.
pub const DEPOSIT_ACCOUNT_COUNT: usize = DepositAccIdx::TokenProgram as usize + 1;

/// Pool fields copied out before token CPIs.
pub struct PoolInventoryFields {
    /// Pool authority. This key signs the instruction and is a pool seed.
    pub authority: Address,
    /// Mint A.
    pub mint_a: Address,
    /// Mint B.
    pub mint_b: Address,
    /// Vault A.
    pub vault_a: Address,
    /// Vault B.
    pub vault_b: Address,
    /// Pool PDA bump.
    pub bump: u8,
}

/// Accounts resolved for one withdraw call.
pub struct WithdrawAccounts<'a> {
    /// Pool PDA.
    pub pool: &'a AccountView,
    /// Vault A.
    pub vault_a: &'a AccountView,
    /// Vault B.
    pub vault_b: &'a AccountView,
    /// Destination for vault A.
    pub dest_a: &'a AccountView,
    /// Destination for vault B.
    pub dest_b: &'a AccountView,
    /// Mint A.
    pub mint_a: &'a AccountView,
    /// Mint B.
    pub mint_b: &'a AccountView,
    /// Token program A.
    pub token_program_a: &'a AccountView,
    /// Token program B.
    pub token_program_b: &'a AccountView,
    /// Copied pool fields.
    pub pool_fields: PoolInventoryFields,
}

/// Accounts resolved for one deposit call.
pub struct DepositAccounts<'a> {
    /// Authority signer. The source owner must be this key.
    pub authority: &'a AccountView,
    /// Named vault.
    pub vault: &'a AccountView,
    /// Source token account.
    pub source: &'a AccountView,
    /// Mint of the named vault.
    pub mint: &'a AccountView,
    /// Token program that owns the mint.
    pub token_program: &'a AccountView,
}

/// Resolve and check withdraw accounts.
pub fn check_withdraw_accounts<'a>(
    accounts: &'a [AccountView],
    program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<WithdrawAccounts<'a>, PropammError> {
    if accounts.len() < WITHDRAW_ACCOUNT_COUNT {
        return Err(PropammError::InventoryAccountsMissing);
    }

    let authority = &accounts[WithdrawAccIdx::Authority as usize];
    let pool = &accounts[WithdrawAccIdx::Pool as usize];
    let vault_a = &accounts[WithdrawAccIdx::VaultA as usize];
    let vault_b = &accounts[WithdrawAccIdx::VaultB as usize];
    let dest_a = &accounts[WithdrawAccIdx::DestA as usize];
    let dest_b = &accounts[WithdrawAccIdx::DestB as usize];
    let mint_a = &accounts[WithdrawAccIdx::MintA as usize];
    let mint_b = &accounts[WithdrawAccIdx::MintB as usize];
    let token_program_a = &accounts[WithdrawAccIdx::TokenProgramA as usize];
    let token_program_b = &accounts[WithdrawAccIdx::TokenProgramB as usize];

    let pool_fields = check_pool_and_authority(authority, pool, program_id)?;
    check_mint_accounts(
        mint_a,
        mint_b,
        token_program_a,
        token_program_b,
        &pool_fields,
        program_ids,
    )?;
    check_vault_account(
        vault_a,
        pool,
        token_program_a,
        mint_a,
        &pool_fields.vault_a,
        program_id,
    )?;
    check_vault_account(
        vault_b,
        pool,
        token_program_b,
        mint_b,
        &pool_fields.vault_b,
        program_id,
    )?;
    check_destination(dest_a, mint_a, token_program_a, program_ids)?;
    check_destination(dest_b, mint_b, token_program_b, program_ids)?;

    Ok(WithdrawAccounts {
        pool,
        vault_a,
        vault_b,
        dest_a,
        dest_b,
        mint_a,
        mint_b,
        token_program_a,
        token_program_b,
        pool_fields,
    })
}

/// Resolve and check deposit accounts.
pub fn check_deposit_accounts<'a>(
    accounts: &'a [AccountView],
    program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<DepositAccounts<'a>, PropammError> {
    if accounts.len() < DEPOSIT_ACCOUNT_COUNT {
        return Err(PropammError::InventoryAccountsMissing);
    }

    let authority = &accounts[DepositAccIdx::Authority as usize];
    let pool = &accounts[DepositAccIdx::Pool as usize];
    let vault = &accounts[DepositAccIdx::Vault as usize];
    let source = &accounts[DepositAccIdx::Source as usize];
    let mint = &accounts[DepositAccIdx::Mint as usize];
    let token_program = &accounts[DepositAccIdx::TokenProgram as usize];

    let pool_fields = check_pool_and_authority(authority, pool, program_id)?;
    if mint.address() != &pool_fields.mint_a && mint.address() != &pool_fields.mint_b {
        return Err(PropammError::WrongMint);
    }
    check_mint(mint, token_program, program_ids)?;

    let expected_vault = if vault.address() == &pool_fields.vault_a {
        if mint.address() != &pool_fields.mint_a {
            return Err(PropammError::WrongMint);
        }
        pool_fields.vault_a
    } else if vault.address() == &pool_fields.vault_b {
        if mint.address() != &pool_fields.mint_b {
            return Err(PropammError::WrongMint);
        }
        pool_fields.vault_b
    } else {
        return Err(PropammError::WrongVault);
    };
    check_vault_account(
        vault,
        pool,
        token_program,
        mint,
        &expected_vault,
        program_id,
    )?;
    if !source.is_writable() {
        return Err(PropammError::TokenAccountNotWritable);
    }
    if source.address() == &pool_fields.vault_a || source.address() == &pool_fields.vault_b {
        return Err(PropammError::SourceIsVault);
    }
    check_user_token_account(source, mint, token_program, program_ids)?;

    Ok(DepositAccounts {
        authority,
        vault,
        source,
        mint,
        token_program,
    })
}

fn check_pool_and_authority(
    authority: &AccountView,
    pool: &AccountView,
    program_id: &Address,
) -> Result<PoolInventoryFields, PropammError> {
    if !authority.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    if !pool.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    let loaded = PoolAccount::load(pool, program_id)?;
    let view = loaded.view()?;
    let fields = PoolInventoryFields {
        authority: view.authority.0,
        mint_a: view.mint_a.0,
        mint_b: view.mint_b.0,
        vault_a: view.vault_a.0,
        vault_b: view.vault_b.0,
        bump: view.bump,
    };
    if authority.address() != &fields.authority {
        return Err(PropammError::WrongAuthority);
    }
    check_pool_pda(pool, &fields, program_id)?;
    Ok(fields)
}

fn check_pool_pda(
    pool: &AccountView,
    fields: &PoolInventoryFields,
    program_id: &Address,
) -> Result<(), PropammError> {
    match Address::try_find_program_address(
        &[
            POOL_SEED,
            fields.authority.as_ref(),
            fields.mint_b.as_ref(),
            fields.mint_a.as_ref(),
        ],
        program_id,
    ) {
        Some((expected, bump)) => {
            if pool.address() == &expected && bump == fields.bump {
                Ok(())
            } else {
                Err(PropammError::WrongPoolPda)
            }
        }
        None => Err(PropammError::WrongPoolPda),
    }
}

fn check_mint_accounts(
    mint_a: &AccountView,
    mint_b: &AccountView,
    token_program_a: &AccountView,
    token_program_b: &AccountView,
    fields: &PoolInventoryFields,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    if mint_a.address() != &fields.mint_a {
        return Err(PropammError::WrongMint);
    }
    if mint_b.address() != &fields.mint_b {
        return Err(PropammError::WrongMint);
    }
    check_mint(mint_a, token_program_a, program_ids)?;
    check_mint(mint_b, token_program_b, program_ids)?;
    Ok(())
}

fn check_vault_account(
    vault: &AccountView,
    pool: &AccountView,
    token_program: &AccountView,
    mint: &AccountView,
    expected_vault: &Address,
    program_id: &Address,
) -> Result<(), PropammError> {
    if !vault.is_writable() {
        return Err(PropammError::TokenAccountNotWritable);
    }
    if vault.address() != expected_vault {
        return Err(PropammError::WrongVault);
    }
    check_vault_pda(vault, pool, token_program, mint, program_id)?;
    if !vault.owned_by(token_program.address()) {
        return Err(PropammError::WrongTokenAccountOwner);
    }
    Ok(())
}

fn check_destination(
    dest: &AccountView,
    mint: &AccountView,
    token_program: &AccountView,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    if !dest.is_writable() {
        return Err(PropammError::TokenAccountNotWritable);
    }
    check_user_token_account(dest, mint, token_program, program_ids)
}
