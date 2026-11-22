//! In-process SVM harness for propAMM program tests.
//!
//! The harness loads a compiled program ELF, funds accounts, submits
//! instructions, and returns the instruction result together with post-state.
//! Fixture helpers build pool, vault, mint, clock, instructions, and
//! last-restart accounts. Owner, signer, writable, address, discriminator,
//! mint, vault fields, and sysvar addresses can be changed independently.

mod config;
mod constants;
mod cu_budget;
mod elf;
mod error;
mod fixture;
mod harness;
mod sysvar;

pub use config::HarnessConfig;
pub use constants::{
    ACCOUNT_DISCRIMINATOR_OFFSET, MINT_ACCOUNT_LEN, PROGRAM_ELF_SUFFIX, TOKEN_ACCOUNT_LEN,
};
pub use cu_budget::{
    record_measurement, CuReport, RecordedCu, PUBLISH_AT_LIVE_QUOTES, PUBLISH_BELOW_LIVE_QUOTES,
    SHORT_SWAP_DIRECTION_0, SHORT_SWAP_DIRECTION_1,
};
pub use elf::{env_search_dir, find_program_elf, resolve_program_elf};
pub use error::HarnessError;
pub use fixture::{
    executable_program_fixture, mint_fixture, program_account_fixture, uninitialized_fixture,
    vault_fixture, AccountFixture,
};
pub use harness::{clock_from_store, last_restart_from_store, Harness};
pub use mollusk_svm::result::{InstructionResult, ProgramResult};
pub use propamm_core::{AccountDiscriminator, POOL_ACCOUNT_LEN};
pub use sysvar::{
    clock_sysvar_fixture, decode_clock, decode_last_restart_slot, instructions_sysvar_data,
    instructions_sysvar_fixture, last_restart_sysvar_fixture, sysvar_fixture,
};
