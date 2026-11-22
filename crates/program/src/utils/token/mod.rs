//! Token and Token-2022 account checks and transfer CPIs.
//!
//! Callers supply the Token and Token-2022 program addresses. Transfers check
//! mint initialization, owners, mints, and writable flags, then invoke
//! `TransferChecked`. A legacy account must be the base length. A Token-2022
//! account may be longer. Vault addresses are checked against PDAs seeded by
//! the pool, the mint's token program, and the mint.

mod account;
mod mint;
mod transfer;
mod vault;

pub use account::{
    check_token_account_owner_and_mint, check_user_token_account, token_account_amount,
};
pub use mint::{check_mint, classify_token_program, TokenProgramKind};
pub use transfer::{
    pool_pda_signer_seeds, transfer_tokens, transfer_tokens_signed, TokenProgramIds, TokenTransfer,
};
pub use vault::check_vault_pda;
