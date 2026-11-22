//! Clock, instructions, and last-restart sysvar fixtures.

use solana_account::Account;
use solana_clock::Clock;
use solana_instruction::{BorrowedAccountMeta, BorrowedInstruction, Instruction};
use solana_instructions_sysvar::construct_instructions_data;
use solana_pubkey::Pubkey;
use solana_sysvar::last_restart_slot::LastRestartSlot;

use crate::{error::HarnessError, fixture::AccountFixture};

/// Build a sysvar fixture at `sysvar_id` with the supplied owner and data.
pub fn sysvar_fixture(
    sysvar_id: Pubkey,
    sysvar_owner_id: Pubkey,
    lamports: u64,
    data: Vec<u8>,
) -> AccountFixture {
    AccountFixture::new(sysvar_id, sysvar_owner_id, lamports, data)
}

/// Clock sysvar fixture. The address can be replaced after construction.
pub fn clock_sysvar_fixture(
    clock_sysvar_id: Pubkey,
    sysvar_owner_id: Pubkey,
    clock: &Clock,
    lamports: u64,
) -> Result<AccountFixture, HarnessError> {
    let data = encode_sysvar(clock)?;
    Ok(sysvar_fixture(
        clock_sysvar_id,
        sysvar_owner_id,
        lamports,
        data,
    ))
}

/// Last-restart-slot sysvar fixture. The address can be replaced after construction.
pub fn last_restart_sysvar_fixture(
    last_restart_sysvar_id: Pubkey,
    sysvar_owner_id: Pubkey,
    last_restart: &LastRestartSlot,
    lamports: u64,
) -> Result<AccountFixture, HarnessError> {
    let data = encode_sysvar(last_restart)?;
    Ok(sysvar_fixture(
        last_restart_sysvar_id,
        sysvar_owner_id,
        lamports,
        data,
    ))
}

/// Instructions sysvar fixture built from the supplied top-level instructions.
pub fn instructions_sysvar_fixture(
    instructions_sysvar_id: Pubkey,
    sysvar_owner_id: Pubkey,
    instructions: &[Instruction],
    lamports: u64,
) -> Result<AccountFixture, HarnessError> {
    let data = instructions_sysvar_data(instructions)?;
    Ok(sysvar_fixture(
        instructions_sysvar_id,
        sysvar_owner_id,
        lamports,
        data,
    ))
}

/// Serialize instructions into the instructions-sysvar account layout.
pub fn instructions_sysvar_data(instructions: &[Instruction]) -> Result<Vec<u8>, HarnessError> {
    let mut borrowed = Vec::with_capacity(instructions.len());
    let mut i = 0;
    while i < instructions.len() {
        borrowed.push(borrow_instruction(&instructions[i]));
        i += 1;
    }
    match construct_instructions_data(&borrowed) {
        Ok(data) => Ok(data),
        Err(_) => Err(HarnessError::InstructionsSysvar),
    }
}

/// Decode a clock sysvar account.
pub fn decode_clock(account: &Account) -> Result<Clock, HarnessError> {
    decode_sysvar(&account.data)
}

/// Decode a last-restart-slot sysvar account.
pub fn decode_last_restart_slot(account: &Account) -> Result<LastRestartSlot, HarnessError> {
    decode_sysvar(&account.data)
}

fn borrow_instruction(instruction: &Instruction) -> BorrowedInstruction<'_> {
    let mut accounts = Vec::with_capacity(instruction.accounts.len());
    let mut i = 0;
    while i < instruction.accounts.len() {
        let meta = &instruction.accounts[i];
        accounts.push(BorrowedAccountMeta {
            pubkey: &meta.pubkey,
            is_signer: meta.is_signer,
            is_writable: meta.is_writable,
        });
        i += 1;
    }
    BorrowedInstruction {
        program_id: &instruction.program_id,
        accounts,
        data: &instruction.data,
    }
}

fn encode_sysvar<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, HarnessError> {
    match bincode::serialize(value) {
        Ok(data) => Ok(data),
        Err(_) => Err(HarnessError::SysvarDecode),
    }
}

fn decode_sysvar<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T, HarnessError> {
    match bincode::deserialize(data) {
        Ok(value) => Ok(value),
        Err(_) => Err(HarnessError::SysvarDecode),
    }
}
