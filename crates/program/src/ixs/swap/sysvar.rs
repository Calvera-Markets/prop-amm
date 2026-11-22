//! Instructions and last-restart sysvar reads for the short swap.
//!
//! Each account must be that sysvar's address. The last-restart slot is the
//! record's only field, so the account must be exactly that long. The clock
//! slot is read by the shared clock reader.

use bytemuck::{Pod, Zeroable};
use core::mem::size_of;
use pinocchio::{sysvars::instructions::INSTRUCTIONS_ID, AccountView, Address};

use crate::error::PropammError;

/// Last-restart-slot sysvar address.
pub const LAST_RESTART_SLOT_ID: Address =
    Address::from_str_const("SysvarLastRestartS1ot1111111111111111111111");

/// Last-restart sysvar record. The account holds one slot.
#[repr(C)]
#[derive(Clone, Copy)]
struct LastRestartSlot {
    slot: u64,
}

// SAFETY: `LastRestartSlot` is one `u64`, so every bit pattern is valid and
// there is no padding.
unsafe impl Zeroable for LastRestartSlot {}
unsafe impl Pod for LastRestartSlot {}

/// Require the instructions sysvar address. The swap does not read the table.
pub fn require_instructions_sysvar(account: &AccountView) -> Result<(), PropammError> {
    if account.address() == &INSTRUCTIONS_ID {
        Ok(())
    } else {
        Err(PropammError::WrongInstructionsSysvar)
    }
}

/// Read the last restart slot. The account address must be that sysvar.
pub fn read_last_restart_slot(account: &AccountView) -> Result<u64, PropammError> {
    if account.address() != &LAST_RESTART_SLOT_ID {
        return Err(PropammError::WrongLastRestartSysvar);
    }
    let data = borrow_data(account)?;
    if data.len() != size_of::<LastRestartSlot>() {
        return Err(PropammError::InvalidLastRestartSysvar);
    }
    match bytemuck::try_pod_read_unaligned::<LastRestartSlot>(&data) {
        Ok(record) => Ok(record.slot),
        Err(_) => Err(PropammError::InvalidLastRestartSysvar),
    }
}

fn borrow_data<'a>(
    account: &'a AccountView,
) -> Result<pinocchio::account::Ref<'a, [u8]>, PropammError> {
    match account.try_borrow() {
        Ok(data) => Ok(data),
        Err(_) => Err(PropammError::AccountBorrowFailed),
    }
}
