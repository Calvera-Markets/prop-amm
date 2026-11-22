//! propAMM on-chain program.
//!
//! Pinocchio 0.10 native entrypoint, typed errors, pool layout, token checks,
//! create-pool in both landing forms, setup writes, the
//! phase machine, inventory withdrawals and deposits, publish price, clear
//! quote sequence, curve and oracle commits, and the short swap. The short
//! swap checks accounts and quote freshness, asks
//! `core` for the output, pays that amount from the output vault,
//! pulls the input amount, and writes the receipt. This crate must not grow
//! pricing math of its own.

#![cfg_attr(
    any(target_os = "solana", target_arch = "bpf", feature = "bpf-entrypoint"),
    no_std
)]

mod constants;
mod error;
mod ixs;
mod pool;
mod processor;
mod utils;

pub use constants::{ADMIN_KEY, MINT_INITIALIZED};
pub use error::PropammError;
pub use ixs::commit::{
    decode_curve_request, decode_oracle_request, encode_commit_curve_request,
    encode_commit_oracle_request, CommitCurveRequest, CommitOracleRequest, COMMIT_ACCOUNT_COUNT,
    COMMIT_ACCOUNT_COUNT_WITH_VAULTS, COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN,
};
pub use ixs::create::{
    decode_request, encode_create_request, Landing, Request as CreateRequest, CREATE_REQUEST_LEN,
    LANDING_LIVE, LANDING_SETUP, LIVE_ACCOUNT_COUNT, SETUP_ACCOUNT_COUNT,
};
pub use ixs::inventory::{
    decode_deposit, decode_withdraw, encode_deposit_request, encode_withdraw_request,
    DepositRequest, WithdrawRequest, DEPOSIT_ACCOUNT_COUNT, DEPOSIT_REQUEST_LEN,
    WITHDRAW_ACCOUNT_COUNT, WITHDRAW_REQUEST_LEN,
};
pub use ixs::publish::{
    decode_clear_body, decode_request as decode_publish_request, encode_publish_request,
    Request as PublishRequest, CLEAR_ACCOUNT_COUNT, PUBLISH_ACCOUNT_COUNT, PUBLISH_REQUEST_LEN,
};
pub use ixs::setup::{
    decode_advance_to_live_quotes, decode_set_base_addend, decode_set_direction_scales,
    decode_set_ladder, decode_set_late_scale, decode_set_quote_divisor,
    encode_advance_to_live_quotes, encode_set_base_addend, encode_set_direction_scales,
    encode_set_ladder, encode_set_late_scale, encode_set_quote_divisor, AdvanceToLiveQuotesRequest,
    SetBaseAddendRequest, SetDirectionScalesRequest, SetLadderRequest, SetLateScaleRequest,
    SetQuoteDivisorRequest, ADVANCE_ACCOUNT_COUNT, SETUP_WRITE_ACCOUNT_COUNT,
};
pub use ixs::swap::accounts::{
    parse_short_swap_body, AccIdx as SwapAccIdx, SHORT_SWAP_ACCOUNT_COUNT, SHORT_SWAP_BODY_LEN,
};
pub use ixs::swap::sysvar::LAST_RESTART_SLOT_ID;
pub use ixs::swap::CheckedSwap;
pub use pinocchio::Address;
pub use pool::pool_layout::{offsets, pod, BaseAddend, Pool, PoolReceipt, QuoteDivisor};
pub use pool::{PoolAccount, PoolAccountMut};
pub use processor::process_instruction;
pub use propamm_core::{
    crate_name as core_crate_name, AccountDiscriminator, Instruction, POOL_ACCOUNT_LEN, POOL_SEED,
};
pub use utils::token::{
    check_mint, check_user_token_account, check_vault_pda, pool_pda_signer_seeds, transfer_tokens,
    transfer_tokens_signed, TokenProgramIds, TokenTransfer,
};

/// System program address from the pinned `pinocchio-system` crate.
pub fn system_program_id() -> pinocchio::Address {
    pinocchio_system::id()
}

/// Token program address from the pinned `pinocchio-token` crate.
pub fn token_program_id() -> pinocchio::Address {
    pinocchio_token::id()
}

/// Token-2022 program address from the pinned `pinocchio-token-2022` crate.
pub fn token_2022_program_id() -> pinocchio::Address {
    pinocchio_token_2022::id()
}

/// Native Pinocchio entrypoint. Host builds omit it so unit tests can call
/// [`process_instruction`] directly. SBF builds enable it through
/// `target_os = "solana"` or the `bpf-entrypoint` feature.
///
/// The crate is `no_std` on SBF, so the entrypoint, allocator, and panic
/// handler are installed separately.
#[cfg(any(target_os = "solana", target_arch = "bpf", feature = "bpf-entrypoint"))]
mod entrypoint {
    use pinocchio::{
        default_allocator, nostd_panic_handler, program_entrypoint, AccountView, Address,
        ProgramResult,
    };

    program_entrypoint!(process_instruction);
    default_allocator!();
    nostd_panic_handler!();

    pub fn process_instruction(
        program_id: &Address,
        accounts: &[AccountView],
        instruction_data: &[u8],
    ) -> ProgramResult {
        crate::processor::process_instruction(program_id, accounts, instruction_data)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        core_crate_name, process_instruction, AccountDiscriminator, Instruction, PropammError,
    };
    use pinocchio::{
        account::{RuntimeAccount, NOT_BORROWED},
        error::ProgramError,
        AccountView, Address,
    };
    use std::{mem::size_of, vec, vec::Vec};

    #[test]
    fn depends_on_propamm_core() {
        assert_eq!(core_crate_name(), "core");
    }

    #[test]
    fn type_tags_are_distinct() {
        let mut i = 0;
        while i < AccountDiscriminator::ALL.len() {
            let mut j = i + 1;
            while j < AccountDiscriminator::ALL.len() {
                assert_ne!(
                    AccountDiscriminator::ALL[i].as_u8(),
                    AccountDiscriminator::ALL[j].as_u8()
                );
                j += 1;
            }
            i += 1;
        }
        assert_eq!(AccountDiscriminator::ALL.len(), 1);
    }

    #[test]
    fn entrypoint_rejects_unknown_discriminator() {
        let mut account = DummyAccount::new();
        let view = account.view();
        let program_id = Address::new_from_array([7u8; 32]);
        let err = process_instruction(&program_id, &[view], &[255]).unwrap_err();
        assert_eq!(err, ProgramError::from(PropammError::UnknownDiscriminator));
    }

    #[test]
    fn entrypoint_rejects_empty_instruction_data() {
        let mut account = DummyAccount::new();
        let view = account.view();
        let program_id = Address::new_from_array([7u8; 32]);
        let err = process_instruction(&program_id, &[view], &[]).unwrap_err();
        assert_eq!(err, ProgramError::from(PropammError::EmptyInstructionData));
    }

    #[test]
    fn entrypoint_rejects_zero_accounts() {
        let program_id = Address::new_from_array([7u8; 32]);
        let err =
            process_instruction(&program_id, &[], &[Instruction::CreatePool.as_u8()]).unwrap_err();
        assert_eq!(err, ProgramError::from(PropammError::MissingAccounts));
    }

    #[test]
    fn known_discriminator_dispatches() {
        let mut account = DummyAccount::new();
        let view = account.view();
        let program_id = Address::new_from_array([7u8; 32]);
        let err = process_instruction(
            &program_id,
            &[view],
            &[Instruction::ClearQuoteSequence.as_u8()],
        )
        .unwrap_err();
        assert_ne!(err, ProgramError::from(PropammError::UnknownDiscriminator));
    }

    struct DummyAccount {
        bytes: Vec<u8>,
    }

    impl DummyAccount {
        fn new() -> Self {
            let mut bytes = vec![0u8; size_of::<RuntimeAccount>()];
            // SAFETY: `bytes` is large enough for `RuntimeAccount` and stays
            // alive for the lifetime of any `AccountView` created from it.
            unsafe {
                let raw = bytes.as_mut_ptr() as *mut RuntimeAccount;
                (*raw).borrow_state = NOT_BORROWED;
                (*raw).data_len = 0;
            }
            Self { bytes }
        }

        fn view(&mut self) -> AccountView {
            // SAFETY: `bytes` holds a well-formed `RuntimeAccount` header with
            // `data_len == 0`, matching the allocation.
            unsafe { AccountView::new_unchecked(self.bytes.as_mut_ptr() as *mut RuntimeAccount) }
        }
    }
}
