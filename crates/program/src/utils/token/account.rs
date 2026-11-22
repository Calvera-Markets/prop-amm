//! Token-account owner and mint checks.

use pinocchio::{AccountView, Address};

use crate::{
    constants::{TOKEN_ACCOUNT_AMOUNT_OFFSET, TOKEN_ACCOUNT_MINT_OFFSET},
    error::PropammError,
};

use super::mint::{classify_token_program, TokenProgramKind};
use super::transfer::TokenProgramIds;

/// Check a user token account against the mint.
///
/// The account owner must be `token_program` and the stored mint must equal
/// `mint`. A legacy Token account must be exactly the base token-account
/// length. A Token-2022 account may be longer.
pub fn check_user_token_account(
    token_account: &AccountView,
    mint: &AccountView,
    token_program: &AccountView,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let kind = classify_token_program(token_program.address(), program_ids)?;
    check_token_account_owner_and_mint(token_account, mint.address(), token_program.address())?;
    let data = match token_account.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    check_user_token_account_bytes(&data, kind)
}

/// Check that `token_account` is owned by `token_program` and stores `mint`.
pub fn check_token_account_owner_and_mint(
    token_account: &AccountView,
    mint: &Address,
    token_program: &Address,
) -> Result<(), PropammError> {
    if !token_account.owned_by(token_program) {
        return Err(PropammError::WrongTokenAccountOwner);
    }
    let data = match token_account.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    if data.len() < pinocchio_token::state::TokenAccount::LEN {
        return Err(PropammError::InvalidTokenAccountData);
    }
    match data.get(TOKEN_ACCOUNT_MINT_OFFSET..TOKEN_ACCOUNT_MINT_OFFSET + 32) {
        Some(stored) if stored == mint.as_ref() => Ok(()),
        Some(_) | None => Err(PropammError::WrongTokenAccountMint),
    }
}

/// Read the token amount stored on `token_account`.
pub fn token_account_amount(token_account: &AccountView) -> Result<u64, PropammError> {
    let data = match token_account.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    if data.len() < pinocchio_token::state::TokenAccount::LEN {
        return Err(PropammError::InvalidTokenAccountData);
    }
    match data.get(TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8) {
        Some(bytes) => match bytes.try_into() {
            Ok(array) => Ok(u64::from_le_bytes(array)),
            Err(_) => Err(PropammError::InvalidTokenAccountData),
        },
        None => Err(PropammError::InvalidTokenAccountData),
    }
}

/// Require `token_account` to be writable.
pub fn check_token_account_writable(token_account: &AccountView) -> Result<(), PropammError> {
    if token_account.is_writable() {
        Ok(())
    } else {
        Err(PropammError::TokenAccountNotWritable)
    }
}

fn check_user_token_account_bytes(data: &[u8], kind: TokenProgramKind) -> Result<(), PropammError> {
    if kind == TokenProgramKind::Legacy && data.len() != pinocchio_token::state::TokenAccount::LEN {
        return Err(PropammError::InvalidTokenAccountData);
    }
    Ok(())
}
