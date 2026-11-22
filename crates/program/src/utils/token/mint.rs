//! Mint owner and initialization checks.

use pinocchio::{AccountView, Address};

use crate::{
    constants::{MINT_DECIMALS_OFFSET, MINT_INITIALIZED, MINT_IS_INITIALIZED_OFFSET},
    error::PropammError,
};

use super::transfer::TokenProgramIds;

/// Accept a mint for transfer under `token_program`.
///
/// The token program must be Token or Token-2022, and the mint owner must be
/// that program. The mint must be initialized. A legacy Token mint must be
/// exactly the base mint length. A Token-2022 mint may be longer.
pub fn check_mint(
    mint: &AccountView,
    token_program: &AccountView,
    program_ids: &TokenProgramIds<'_>,
) -> Result<u8, PropammError> {
    let kind = classify_token_program(token_program.address(), program_ids)?;
    if !mint.owned_by(token_program.address()) {
        return Err(PropammError::WrongMintOwner);
    }
    let data = borrow_account(mint)?;
    check_mint_bytes(&data, kind)
}

/// Classify `token_program` as Token or Token-2022.
pub fn classify_token_program(
    token_program: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<TokenProgramKind, PropammError> {
    if token_program == program_ids.token {
        Ok(TokenProgramKind::Legacy)
    } else if token_program == program_ids.token_2022 {
        Ok(TokenProgramKind::Token2022)
    } else {
        Err(PropammError::WrongTokenProgram)
    }
}

/// Token program family selected by the mint owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenProgramKind {
    /// Legacy SPL Token.
    Legacy,
    /// Token-2022.
    Token2022,
}

fn check_mint_bytes(data: &[u8], kind: TokenProgramKind) -> Result<u8, PropammError> {
    if data.len() < pinocchio_token::state::Mint::LEN {
        return Err(PropammError::InvalidMintData);
    }
    if kind == TokenProgramKind::Legacy && data.len() != pinocchio_token::state::Mint::LEN {
        return Err(PropammError::InvalidMintData);
    }
    match data.get(MINT_IS_INITIALIZED_OFFSET) {
        Some(flag) if *flag == MINT_INITIALIZED => {}
        Some(_) | None => return Err(PropammError::InvalidMintData),
    }
    match data.get(MINT_DECIMALS_OFFSET) {
        Some(value) => Ok(*value),
        None => Err(PropammError::InvalidMintData),
    }
}

fn borrow_account(
    account: &AccountView,
) -> Result<pinocchio::account::Ref<'_, [u8]>, PropammError> {
    match account.try_borrow() {
        Ok(data) => Ok(data),
        Err(_) => Err(PropammError::AccountBorrowFailed),
    }
}
