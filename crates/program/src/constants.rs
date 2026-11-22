//! Shared program constants.
//!
//! Mint and token-account field offsets come from [`propamm_core::spl_layout`].

use propamm_core::{MINT_ACCOUNT_LEN, TOKEN_ACCOUNT_LEN};

pub use propamm_core::{
    MINT_DECIMALS_OFFSET, MINT_IS_INITIALIZED_OFFSET, TOKEN_ACCOUNT_AMOUNT_OFFSET,
    TOKEN_ACCOUNT_MINT_OFFSET,
};

const _: () = assert!(pinocchio_token::state::Mint::LEN == MINT_ACCOUNT_LEN);
const _: () = assert!(pinocchio_token_2022::state::Mint::BASE_LEN == MINT_ACCOUNT_LEN);
const _: () = assert!(pinocchio_token::state::TokenAccount::LEN == TOKEN_ACCOUNT_LEN);
const _: () = assert!(pinocchio_token_2022::state::TokenAccount::BASE_LEN == TOKEN_ACCOUNT_LEN);

/// Initialized mint flag.
pub const MINT_INITIALIZED: u8 = 1;

/// Fixed admin signer.
pub const ADMIN_KEY: pinocchio::Address =
    pinocchio::Address::from_str_const("Dyv1vpumRRVsz8t1F5QhWbf7K3V2fFQRQy2mMr8aUd8J");
