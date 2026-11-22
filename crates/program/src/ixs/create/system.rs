//! System-program CPIs that allocate the pool and vault accounts.

use pinocchio::{
    cpi::{invoke_signed, Seed, Signer},
    instruction::{InstructionAccount, InstructionView},
    sysvars::{rent::Rent, Sysvar},
    AccountView, Address,
};

use propamm_core::{ADDRESS_LEN, U64_LEN};

use crate::error::PropammError;

const INSTRUCTION_LEN: usize = core::mem::size_of::<u32>();
const LAMPORTS_OFFSET: usize = INSTRUCTION_LEN;
const SPACE_OFFSET: usize = LAMPORTS_OFFSET + U64_LEN;
const OWNER_OFFSET: usize = SPACE_OFFSET + U64_LEN;
const CREATE_ACCOUNT_DATA_LEN: usize = OWNER_OFFSET + ADDRESS_LEN;
const SYSTEM_CREATE_ACCOUNT: u32 = 0;

const _: () = assert!(CREATE_ACCOUNT_DATA_LEN == 52);

/// Create `account` as a program-derived address owned by `owner`.
///
/// `account` must be writable, empty, and hold zero lamports. The payer funds
/// the rent-exempt minimum. `seeds` are the PDA seeds including the bump.
pub fn create_pda_account(
    payer: &AccountView,
    account: &AccountView,
    owner: &Address,
    space: usize,
    system_program: &Address,
    seeds: &[Seed],
) -> Result<(), PropammError> {
    if !payer.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    if !account.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    if !account.is_data_empty() {
        return Err(PropammError::AccountAlreadyInitialized);
    }
    if account.lamports() != 0 {
        return Err(PropammError::AccountAlreadyInitialized);
    }
    let rent = match Rent::get() {
        Ok(rent) => rent,
        Err(_) => return Err(PropammError::RentUnavailable),
    };
    let lamports = match rent.try_minimum_balance(space) {
        Ok(value) => value,
        Err(_) => return Err(PropammError::RentUnavailable),
    };
    let mut data = [0u8; CREATE_ACCOUNT_DATA_LEN];
    data[..INSTRUCTION_LEN].copy_from_slice(&SYSTEM_CREATE_ACCOUNT.to_le_bytes());
    data[LAMPORTS_OFFSET..SPACE_OFFSET].copy_from_slice(&lamports.to_le_bytes());
    data[SPACE_OFFSET..OWNER_OFFSET].copy_from_slice(&(space as u64).to_le_bytes());
    data[OWNER_OFFSET..CREATE_ACCOUNT_DATA_LEN].copy_from_slice(owner.as_ref());

    let instruction_accounts = [
        InstructionAccount::writable_signer(payer.address()),
        InstructionAccount::writable_signer(account.address()),
    ];
    let instruction = InstructionView {
        program_id: system_program,
        accounts: &instruction_accounts,
        data: &data,
    };
    let signer = Signer::from(seeds);
    match invoke_signed::<2>(&instruction, &[payer, account], &[signer]) {
        Ok(()) => Ok(()),
        Err(_) => Err(PropammError::CreateCpiFailed),
    }
}
