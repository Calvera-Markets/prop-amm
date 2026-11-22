//! Fixture layout sizes re-exported from `core`, plus the ELF suffix.

pub use propamm_core::{
    ACCOUNT_DISCRIMINATOR_OFFSET, MINT_ACCOUNT_LEN, MINT_DECIMALS_OFFSET,
    MINT_IS_INITIALIZED_OFFSET, MINT_SUPPLY_OFFSET, TOKEN_ACCOUNT_AMOUNT_OFFSET, TOKEN_ACCOUNT_LEN,
    TOKEN_ACCOUNT_MINT_OFFSET, TOKEN_ACCOUNT_OWNER_OFFSET, TOKEN_ACCOUNT_STATE_OFFSET,
};

/// Initialized token-account state value.
pub const TOKEN_ACCOUNT_STATE_INITIALIZED: u8 = 1;

/// ELF file suffix used by `cargo build-sbf`.
pub const PROGRAM_ELF_SUFFIX: &str = ".so";
