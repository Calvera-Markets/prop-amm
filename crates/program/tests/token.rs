//! Mint acceptance tests.

use pinocchio::{
    account::{RuntimeAccount, NOT_BORROWED},
    AccountView, Address,
};

use program::{check_mint, TokenProgramIds};
use propamm_core::{
    MINT_DECIMALS_OFFSET, MINT_FREEZE_AUTHORITY_FLAG_OFFSET, MINT_IS_INITIALIZED_OFFSET,
};

const TOKEN_PROGRAM: Address = pinocchio_token::ID;
const MINT_ADDRESS: Address = Address::new_from_array([3u8; 32]);
const FREEZE_AUTHORITY: Address = Address::new_from_array([5u8; 32]);
/// `COption` flag value that means the optional field is present.
const COPTION_SOME: u8 = 1;

fn program_ids() -> TokenProgramIds<'static> {
    TokenProgramIds {
        token: &TOKEN_PROGRAM,
        token_2022: &pinocchio_token_2022::ID,
    }
}

#[test]
fn legacy_token_allows_freeze_authority() {
    let mut mint = DummyAccount::mint(TOKEN_PROGRAM, mint_bytes_with_freeze());
    let mut token_program = DummyAccount::program(TOKEN_PROGRAM);
    let decimals = check_mint(&mint.view(), &token_program.view(), &program_ids())
        .expect("legacy mint with a freeze authority is accepted");
    assert_eq!(decimals, 6);
}

fn initialized_mint_bytes() -> Vec<u8> {
    let mut data = vec![0u8; pinocchio_token::state::Mint::LEN];
    data[MINT_DECIMALS_OFFSET] = 6;
    data[MINT_IS_INITIALIZED_OFFSET] = 1;
    data
}

fn mint_bytes_with_freeze() -> Vec<u8> {
    let mut data = initialized_mint_bytes();
    data[MINT_FREEZE_AUTHORITY_FLAG_OFFSET] = COPTION_SOME;
    data[MINT_FREEZE_AUTHORITY_FLAG_OFFSET + 4..MINT_FREEZE_AUTHORITY_FLAG_OFFSET + 36]
        .copy_from_slice(FREEZE_AUTHORITY.as_ref());
    data
}

struct DummyAccount {
    words: Vec<u64>,
    data_len: usize,
}

impl DummyAccount {
    fn mint(owner: Address, data: Vec<u8>) -> Self {
        Self::with_data(MINT_ADDRESS, owner, data, false)
    }

    fn program(address: Address) -> Self {
        Self::with_data(
            address,
            Address::new_from_array([0u8; 32]),
            Vec::new(),
            false,
        )
    }

    fn with_data(address: Address, owner: Address, data: Vec<u8>, writable: bool) -> Self {
        let data_len = data.len();
        let byte_len = core::mem::size_of::<RuntimeAccount>() + data_len;
        let word_len = byte_len.div_ceil(core::mem::size_of::<u64>());
        let mut words = vec![0u64; word_len];
        {
            let bytes = words_as_bytes_mut(&mut words, byte_len);
            // SAFETY: `bytes` holds a `RuntimeAccount` header followed by `data_len` bytes.
            unsafe {
                let raw = bytes.as_mut_ptr() as *mut RuntimeAccount;
                (*raw).borrow_state = NOT_BORROWED;
                (*raw).is_writable = u8::from(writable);
                (*raw).address = address;
                (*raw).owner = owner;
                (*raw).data_len = data_len as u64;
            }
            if data_len > 0 {
                bytes[core::mem::size_of::<RuntimeAccount>()..byte_len].copy_from_slice(&data);
            }
        }
        Self { words, data_len }
    }

    fn view(&mut self) -> AccountView {
        let allocated_len = core::mem::size_of::<RuntimeAccount>() + self.data_len;
        let bytes = words_as_bytes_mut(&mut self.words, allocated_len);
        // SAFETY: header and data region match `data_len`.
        unsafe { AccountView::new_unchecked(bytes.as_mut_ptr() as *mut RuntimeAccount) }
    }
}

fn words_as_bytes_mut(words: &mut [u64], byte_len: usize) -> &mut [u8] {
    // SAFETY: `words` is aligned for `u64` and `byte_len` fits in the allocation.
    unsafe { core::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, byte_len) }
}
