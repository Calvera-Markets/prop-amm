//! SPL Token mint and token-account byte layout.
//!
//! Lengths and field offsets are `size_of` and `offset_of` of the layouts
//! below. A mint is 82 bytes. A token account is 165 bytes.

use core::mem::{offset_of, size_of};

use crate::constants::{ADDRESS_LEN, U64_LEN};

const COPTION_TAG_LEN: usize = size_of::<u32>();

/// `COption` tag plus an address.
const COPTION_ADDRESS_LEN: usize = COPTION_TAG_LEN + ADDRESS_LEN;

/// `COption` tag plus a `u64`.
const COPTION_U64_LEN: usize = COPTION_TAG_LEN + U64_LEN;

#[repr(C)]
struct MintLayout {
    mint_authority: [u8; COPTION_ADDRESS_LEN],
    supply: [u8; U64_LEN],
    decimals: u8,
    is_initialized: u8,
    freeze_authority: [u8; COPTION_ADDRESS_LEN],
}

#[repr(C)]
struct TokenAccountLayout {
    mint: [u8; ADDRESS_LEN],
    owner: [u8; ADDRESS_LEN],
    amount: [u8; U64_LEN],
    delegate: [u8; COPTION_ADDRESS_LEN],
    state: u8,
    is_native: [u8; COPTION_U64_LEN],
    delegated_amount: [u8; U64_LEN],
    close_authority: [u8; COPTION_ADDRESS_LEN],
}

/// Serialized SPL Token mint account length.
pub const MINT_ACCOUNT_LEN: usize = size_of::<MintLayout>();

/// Serialized SPL Token account length.
pub const TOKEN_ACCOUNT_LEN: usize = size_of::<TokenAccountLayout>();

/// Offset of the mint address inside a token account.
pub const TOKEN_ACCOUNT_MINT_OFFSET: usize = offset_of!(TokenAccountLayout, mint);

/// Offset of the token-account owner inside a token account.
pub const TOKEN_ACCOUNT_OWNER_OFFSET: usize = offset_of!(TokenAccountLayout, owner);

/// Offset of the token amount inside a token account.
pub const TOKEN_ACCOUNT_AMOUNT_OFFSET: usize = offset_of!(TokenAccountLayout, amount);

/// Offset of the token-account state byte.
pub const TOKEN_ACCOUNT_STATE_OFFSET: usize = offset_of!(TokenAccountLayout, state);

/// Offset of mint supply.
pub const MINT_SUPPLY_OFFSET: usize = offset_of!(MintLayout, supply);

/// Offset of mint decimals.
pub const MINT_DECIMALS_OFFSET: usize = offset_of!(MintLayout, decimals);

/// Offset of the mint initialized flag.
pub const MINT_IS_INITIALIZED_OFFSET: usize = offset_of!(MintLayout, is_initialized);

/// Offset of the freeze-authority `COption` flag in a mint.
pub const MINT_FREEZE_AUTHORITY_FLAG_OFFSET: usize = offset_of!(MintLayout, freeze_authority);

const _: () = assert!(MINT_ACCOUNT_LEN == 82);
const _: () = assert!(TOKEN_ACCOUNT_LEN == 165);
const _: () = assert!(TOKEN_ACCOUNT_MINT_OFFSET == 0);
const _: () = assert!(TOKEN_ACCOUNT_OWNER_OFFSET == 32);
const _: () = assert!(TOKEN_ACCOUNT_AMOUNT_OFFSET == 64);
const _: () = assert!(TOKEN_ACCOUNT_STATE_OFFSET == 108);
const _: () = assert!(MINT_SUPPLY_OFFSET == 36);
const _: () = assert!(MINT_DECIMALS_OFFSET == 44);
const _: () = assert!(MINT_IS_INITIALIZED_OFFSET == 45);
const _: () = assert!(MINT_FREEZE_AUTHORITY_FLAG_OFFSET == 46);
