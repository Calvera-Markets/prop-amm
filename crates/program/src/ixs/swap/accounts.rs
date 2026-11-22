//! Short-swap account list and request body.
//!
//! Account order: user, pool, vault A, vault B, user token A, user token B,
//! mint A, mint B, token program A, token program B, clock, instructions
//! sysvar, last-restart sysvar, source authority.
//!
//! The body is a little-endian `u64` amount followed by a direction byte, 0 or 1.

use bytemuck::{Pod, Zeroable};
use core::mem::size_of;
use pinocchio::{AccountView, Address};
use propamm_core::{Direction, PoolPhase, POOL_SEED};

use crate::{
    error::PropammError,
    pool::pool_layout::Pool,
    pool::PoolAccount,
    utils::token::{check_mint, check_user_token_account, check_vault_pda, TokenProgramIds},
};

/// Short-swap accounts. Declaration order is the account order.
#[repr(usize)]
#[derive(Clone, Copy)]
pub enum AccIdx {
    /// User account. Not required to sign.
    User,
    /// Pool account.
    Pool,
    /// Vault A.
    VaultA,
    /// Vault B.
    VaultB,
    /// User token account for mint A.
    UserTokenA,
    /// User token account for mint B.
    UserTokenB,
    /// Mint A.
    MintA,
    /// Mint B.
    MintB,
    /// Token program for mint A.
    TokenProgramA,
    /// Token program for mint B.
    TokenProgramB,
    /// Clock sysvar.
    Clock,
    /// Instructions sysvar.
    Instructions,
    /// Last-restart sysvar.
    LastRestart,
    /// Owner of the source token account. Must sign.
    SourceAuthority,
}

/// Accounts required by a short swap.
pub const SHORT_SWAP_ACCOUNT_COUNT: usize = AccIdx::SourceAuthority as usize + 1;

/// Packed short-swap body. One `bytemuck` read covers the amount and direction.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct ShortSwapBody {
    amount_in: u64,
    direction: u8,
}

// SAFETY: `ShortSwapBody` is packed, every bit pattern is valid, and the two
// fields occupy 9 bytes with no padding.
unsafe impl Zeroable for ShortSwapBody {}
unsafe impl Pod for ShortSwapBody {}

/// Instruction body length: amount plus direction.
pub const SHORT_SWAP_BODY_LEN: usize = size_of::<ShortSwapBody>();

/// Mint and owner prefix of a token account.
#[repr(C)]
#[derive(Clone, Copy)]
struct TokenAccountOwner {
    _mint: [u8; 32],
    owner: [u8; 32],
}

// SAFETY: `TokenAccountOwner` is `repr(C)` over byte arrays, so it has no
// padding and every bit pattern is valid.
unsafe impl Zeroable for TokenAccountOwner {}
unsafe impl Pod for TokenAccountOwner {}

const _: () = assert!(size_of::<ShortSwapBody>() == 9);
const _: () = assert!(size_of::<TokenAccountOwner>() == 64);

/// Accounts bound from the short-swap list.
pub struct SwapAccounts<'a> {
    /// User account.
    pub user: &'a AccountView,
    /// Pool account.
    pub pool: &'a AccountView,
    /// Vault A.
    pub vault_a: &'a AccountView,
    /// Vault B.
    pub vault_b: &'a AccountView,
    /// User token account for mint A.
    pub user_token_a: &'a AccountView,
    /// User token account for mint B.
    pub user_token_b: &'a AccountView,
    /// Mint A.
    pub mint_a: &'a AccountView,
    /// Mint B.
    pub mint_b: &'a AccountView,
    /// Token program for mint A.
    pub token_program_a: &'a AccountView,
    /// Token program for mint B.
    pub token_program_b: &'a AccountView,
    /// Clock sysvar account.
    pub clock: &'a AccountView,
    /// Instructions sysvar account.
    pub instructions: &'a AccountView,
    /// Last-restart sysvar account.
    pub last_restart: &'a AccountView,
    /// Source token-account owner.
    pub source_authority: &'a AccountView,
}

/// Pool fields the swap checks copy out of the account borrow.
pub struct LoadedPool {
    /// Stored PDA bump.
    pub bump: u8,
    /// Decoded phase.
    pub phase: PoolPhase,
    /// Live slot.
    pub live_slot: u64,
    /// Original quote slot.
    pub quote_slot: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Mint A address stored on the pool.
    pub mint_a: Address,
    /// Mint B address stored on the pool.
    pub mint_b: Address,
    /// Vault A address stored on the pool.
    pub vault_a: Address,
    /// Vault B address stored on the pool.
    pub vault_b: Address,
}

/// Sides selected by direction.
pub struct SwapSides<'a> {
    /// Token account the user pays from.
    pub source: &'a AccountView,
    /// Token account the vault pays to.
    pub destination: &'a AccountView,
    /// Mint of `source`.
    pub source_mint: &'a AccountView,
    /// Mint of `destination`.
    pub destination_mint: &'a AccountView,
    /// Token program of `source`.
    pub source_token_program: &'a AccountView,
    /// Token program of `destination`.
    pub destination_token_program: &'a AccountView,
}

/// Decode the short-swap body into an amount and a direction of 0 or 1.
pub fn parse_short_swap_body(data: &[u8]) -> Result<(u64, Direction), PropammError> {
    if data.len() != SHORT_SWAP_BODY_LEN {
        return Err(PropammError::InvalidSwapInstruction);
    }
    let body = match bytemuck::try_pod_read_unaligned::<ShortSwapBody>(data) {
        Ok(body) => body,
        Err(_) => return Err(PropammError::InvalidSwapInstruction),
    };
    let amount_in = body.amount_in;
    let direction_byte = body.direction;
    let direction = match direction_byte {
        0 => Direction::Zero,
        1 => Direction::One,
        _ => return Err(PropammError::BadDirection),
    };
    Ok((amount_in, direction))
}

/// Bind the short-swap accounts. An extra account is rejected.
pub fn bind_accounts(accounts: &[AccountView]) -> Result<SwapAccounts<'_>, PropammError> {
    if accounts.len() < SHORT_SWAP_ACCOUNT_COUNT {
        return Err(PropammError::InsufficientSwapAccounts);
    }
    if accounts.len() > SHORT_SWAP_ACCOUNT_COUNT {
        return Err(PropammError::UnexpectedSwapAccount);
    }
    Ok(SwapAccounts {
        user: account_at(accounts, AccIdx::User)?,
        pool: account_at(accounts, AccIdx::Pool)?,
        vault_a: account_at(accounts, AccIdx::VaultA)?,
        vault_b: account_at(accounts, AccIdx::VaultB)?,
        user_token_a: account_at(accounts, AccIdx::UserTokenA)?,
        user_token_b: account_at(accounts, AccIdx::UserTokenB)?,
        mint_a: account_at(accounts, AccIdx::MintA)?,
        mint_b: account_at(accounts, AccIdx::MintB)?,
        token_program_a: account_at(accounts, AccIdx::TokenProgramA)?,
        token_program_b: account_at(accounts, AccIdx::TokenProgramB)?,
        clock: account_at(accounts, AccIdx::Clock)?,
        instructions: account_at(accounts, AccIdx::Instructions)?,
        last_restart: account_at(accounts, AccIdx::LastRestart)?,
        source_authority: account_at(accounts, AccIdx::SourceAuthority)?,
    })
}

/// Load the pool and require it to be writable and the PDA of its seeds.
pub fn load_pool(
    pool_account: &AccountView,
    program_id: &Address,
) -> Result<LoadedPool, PropammError> {
    if !pool_account.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    let loaded = PoolAccount::load(pool_account, program_id)?;
    let pool = loaded.view()?;
    let loaded_pool = copy_pool(pool)?;
    require_pool_pda(pool_account, program_id, &loaded_pool, pool)?;
    Ok(loaded_pool)
}

/// Require both vaults to be writable, to match the pool, and to be vault PDAs.
pub fn require_vaults(
    accounts: &SwapAccounts<'_>,
    loaded: &LoadedPool,
    program_id: &Address,
) -> Result<(), PropammError> {
    require_vault(
        accounts.vault_a,
        &loaded.vault_a,
        accounts.pool,
        accounts.token_program_a,
        accounts.mint_a,
        program_id,
    )?;
    require_vault(
        accounts.vault_b,
        &loaded.vault_b,
        accounts.pool,
        accounts.token_program_b,
        accounts.mint_b,
        program_id,
    )
}

/// Require both mints to match the pool and to be owned by their token programs.
pub fn require_mints(
    accounts: &SwapAccounts<'_>,
    loaded: &LoadedPool,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(u8, u8), PropammError> {
    let mint_a_decimals = require_mint(
        accounts.mint_a,
        &loaded.mint_a,
        accounts.token_program_a,
        program_ids,
    )?;
    let mint_b_decimals = require_mint(
        accounts.mint_b,
        &loaded.mint_b,
        accounts.token_program_b,
        program_ids,
    )?;
    Ok((mint_a_decimals, mint_b_decimals))
}

/// Require both user token accounts, then select source and destination.
///
/// The source owner must sign. The pool address is rejected as that pull
/// authority, including when the pool is the source token account's delegate.
/// The user account is not required to sign.
pub fn require_user_tokens<'a>(
    accounts: &SwapAccounts<'a>,
    direction: &Direction,
    program_ids: &TokenProgramIds<'_>,
) -> Result<SwapSides<'a>, PropammError> {
    check_user_token_account(
        accounts.user_token_a,
        accounts.mint_a,
        accounts.token_program_a,
        program_ids,
    )?;
    check_user_token_account(
        accounts.user_token_b,
        accounts.mint_b,
        accounts.token_program_b,
        program_ids,
    )?;
    require_writable(accounts.user_token_a)?;
    require_writable(accounts.user_token_b)?;
    let sides = sides_for_direction(accounts, direction);
    require_source_owner(
        sides.source,
        accounts.source_authority,
        accounts.pool.address(),
    )?;
    Ok(sides)
}

fn sides_for_direction<'a>(accounts: &SwapAccounts<'a>, direction: &Direction) -> SwapSides<'a> {
    match direction {
        Direction::Zero => SwapSides {
            source: accounts.user_token_b,
            destination: accounts.user_token_a,
            source_mint: accounts.mint_b,
            destination_mint: accounts.mint_a,
            source_token_program: accounts.token_program_b,
            destination_token_program: accounts.token_program_a,
        },
        Direction::One => SwapSides {
            source: accounts.user_token_a,
            destination: accounts.user_token_b,
            source_mint: accounts.mint_a,
            destination_mint: accounts.mint_b,
            source_token_program: accounts.token_program_a,
            destination_token_program: accounts.token_program_b,
        },
    }
}

/// `COption::Some` tag for the token-account delegate.
const DELEGATE_PRESENT: u32 = 1;

/// Mint, owner, amount, and delegate prefix of a token account.
///
/// Packed so the 108-byte SPL prefix has no trailing alignment bytes.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct TokenAccountDelegate {
    _mint: [u8; 32],
    _owner: [u8; 32],
    _amount: u64,
    tag: u32,
    delegate: [u8; 32],
}

// SAFETY: `TokenAccountDelegate` is packed, every bit pattern is valid, and
// the fields occupy 108 bytes with no padding.
unsafe impl Zeroable for TokenAccountDelegate {}
unsafe impl Pod for TokenAccountDelegate {}

const _: () = assert!(size_of::<TokenAccountDelegate>() == 108);

fn require_source_owner(
    source: &AccountView,
    authority: &AccountView,
    pool: &Address,
) -> Result<(), PropammError> {
    if authority.address() == pool || pool_is_delegate(source, pool)? {
        return Err(PropammError::PoolPullAuthority);
    }
    if !authority.is_signer() {
        return Err(PropammError::AccountNotSigner);
    }
    let owner = token_account_owner(source)?;
    if authority.address() == &owner {
        Ok(())
    } else {
        Err(PropammError::WrongSourceOwner)
    }
}

fn pool_is_delegate(source: &AccountView, pool: &Address) -> Result<bool, PropammError> {
    let data = match source.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    if data.len() < size_of::<TokenAccountDelegate>() {
        return Err(PropammError::InvalidTokenAccountData);
    }
    let header = match bytemuck::try_pod_read_unaligned::<TokenAccountDelegate>(
        &data[..size_of::<TokenAccountDelegate>()],
    ) {
        Ok(header) => header,
        Err(_) => return Err(PropammError::InvalidTokenAccountData),
    };
    let tag = header.tag;
    let delegate = header.delegate;
    if tag != DELEGATE_PRESENT {
        return Ok(false);
    }
    Ok(Address::new_from_array(delegate) == *pool)
}

fn token_account_owner(account: &AccountView) -> Result<Address, PropammError> {
    let data = match account.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    if data.len() < pinocchio_token::state::TokenAccount::LEN
        || data.len() < size_of::<TokenAccountOwner>()
    {
        return Err(PropammError::InvalidTokenAccountData);
    }
    let header = match bytemuck::try_pod_read_unaligned::<TokenAccountOwner>(
        &data[..size_of::<TokenAccountOwner>()],
    ) {
        Ok(header) => header,
        Err(_) => return Err(PropammError::InvalidTokenAccountData),
    };
    Ok(Address::new_from_array(header.owner))
}

fn require_writable(account: &AccountView) -> Result<(), PropammError> {
    if account.is_writable() {
        Ok(())
    } else {
        Err(PropammError::TokenAccountNotWritable)
    }
}

fn require_mint(
    mint: &AccountView,
    expected: &Address,
    token_program: &AccountView,
    program_ids: &TokenProgramIds<'_>,
) -> Result<u8, PropammError> {
    if mint.address() != expected {
        return Err(PropammError::WrongMint);
    }
    check_mint(mint, token_program, program_ids)
}

fn require_vault(
    vault: &AccountView,
    expected: &Address,
    pool: &AccountView,
    token_program: &AccountView,
    mint: &AccountView,
    program_id: &Address,
) -> Result<(), PropammError> {
    if !vault.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    if vault.address() != expected {
        return Err(PropammError::WrongVaultAddress);
    }
    check_vault_pda(vault, pool, token_program, mint, program_id).map(|_| ())
}

fn copy_pool(pool: &Pool) -> Result<LoadedPool, PropammError> {
    let phase = match pool.phase() {
        Ok(phase) => phase,
        Err(_) => return Err(PropammError::InvalidPoolData),
    };
    Ok(LoadedPool {
        bump: pool.bump,
        phase,
        live_slot: pool.live_slot,
        quote_slot: pool.quote_slot,
        max_age: pool.max_age,
        mint_a: pool.mint_a.0,
        mint_b: pool.mint_b.0,
        vault_a: pool.vault_a.0,
        vault_b: pool.vault_b.0,
    })
}

fn require_pool_pda(
    pool_account: &AccountView,
    program_id: &Address,
    loaded: &LoadedPool,
    pool: &Pool,
) -> Result<(), PropammError> {
    let authority = pool.authority.0;
    let found = Address::try_find_program_address(
        &[
            POOL_SEED,
            authority.as_ref(),
            loaded.mint_b.as_ref(),
            loaded.mint_a.as_ref(),
        ],
        program_id,
    );
    let matches = match found {
        Some((expected, found_bump)) => {
            pool_account.address() == &expected && loaded.bump == found_bump
        }
        None => false,
    };
    if matches {
        Ok(())
    } else {
        Err(PropammError::WrongPoolPda)
    }
}

fn account_at(accounts: &[AccountView], slot: AccIdx) -> Result<&AccountView, PropammError> {
    match accounts.get(slot as usize) {
        Some(account) => Ok(account),
        None => Err(PropammError::InsufficientSwapAccounts),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_short_swap_body;
    use crate::error::PropammError;
    use propamm_core::Direction;

    #[test]
    fn parses_amount_and_direction() {
        let mut data = 1_000u64.to_le_bytes().to_vec();
        data.push(0);
        let (amount, direction) = parse_short_swap_body(&data).expect("direction 0");
        assert_eq!(amount, 1_000);
        assert_eq!(direction, Direction::Zero);

        data[8] = 1;
        let (_, direction) = parse_short_swap_body(&data).expect("direction 1");
        assert_eq!(direction, Direction::One);
    }

    #[test]
    fn rejects_bad_direction_and_bad_length() {
        let mut data = 1u64.to_le_bytes().to_vec();
        data.push(2);
        assert_eq!(
            parse_short_swap_body(&data),
            Err(PropammError::BadDirection)
        );
        assert_eq!(
            parse_short_swap_body(&data[..8]),
            Err(PropammError::InvalidSwapInstruction)
        );
        data.push(0);
        assert_eq!(
            parse_short_swap_body(&data),
            Err(PropammError::InvalidSwapInstruction)
        );
    }
}
