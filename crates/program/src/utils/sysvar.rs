//! Clock account checks shared by instructions that read the slot.
//!
//! The reader accepts only the clock sysvar. The account data must be at least
//! as long as the clock record and aligned for that record. A short or
//! misaligned account is rejected before the slot is read.

use core::mem::align_of;

use pinocchio::{
    sysvars::clock::{Clock, CLOCK_ID},
    AccountView,
};

use crate::error::PropammError;

/// Read the clock slot from `account`.
///
/// Fails when `account` is not the clock sysvar, when its data is shorter than
/// the clock record, or when that data is not aligned for the record.
pub fn read_clock_slot(account: &AccountView) -> Result<u64, PropammError> {
    if account.address() != &CLOCK_ID {
        return Err(PropammError::WrongClockSysvar);
    }
    let data = match account.try_borrow() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    if data.len() < Clock::LEN || data.as_ptr().align_offset(align_of::<Clock>()) != 0 {
        return Err(PropammError::WrongClockSysvar);
    }
    match Clock::from_bytes(&data) {
        Ok(decoded) => Ok(decoded.slot),
        Err(_) => Err(PropammError::WrongClockSysvar),
    }
}

#[cfg(test)]
mod tests {
    use super::read_clock_slot;
    use crate::error::PropammError;
    use core::mem::{align_of, size_of};
    use pinocchio::{
        account::{RuntimeAccount, NOT_BORROWED},
        sysvars::clock::{Clock, CLOCK_ID},
        AccountView, Address,
    };
    use std::vec;

    #[test]
    fn reads_slot_from_full_clock_record() {
        let mut account = ClockAccount::new(CLOCK_ID, Clock::LEN);
        account.write_slot(42);
        let view = account.view();
        let slot = read_clock_slot(&view).expect("full clock record");
        assert_eq!(slot, 42);
    }

    #[test]
    fn rejects_wrong_address() {
        let mut account = ClockAccount::new(Address::new_from_array([9u8; 32]), Clock::LEN);
        let view = account.view();
        let err = read_clock_slot(&view).unwrap_err();
        assert_eq!(err, PropammError::WrongClockSysvar);
    }

    #[test]
    fn rejects_short_record() {
        let mut empty = ClockAccount::new(CLOCK_ID, 0);
        let empty_view = empty.view();
        assert_eq!(
            read_clock_slot(&empty_view),
            Err(PropammError::WrongClockSysvar)
        );

        let mut short = ClockAccount::new(CLOCK_ID, 8);
        let short_view = short.view();
        assert_eq!(
            read_clock_slot(&short_view),
            Err(PropammError::WrongClockSysvar)
        );
    }

    struct ClockAccount {
        aligned: Vec<u64>,
        data_len: usize,
    }

    impl ClockAccount {
        fn new(address: Address, data_len: usize) -> Self {
            let byte_len = size_of::<RuntimeAccount>() + data_len;
            let aligned_len = byte_len.div_ceil(size_of::<u64>());
            let mut aligned = vec![0u64; aligned_len];
            {
                let bytes = aligned_as_bytes_mut(&mut aligned, byte_len);
                // SAFETY: `bytes` holds a `RuntimeAccount` header followed by `data_len` bytes.
                unsafe {
                    let raw = bytes.as_mut_ptr() as *mut RuntimeAccount;
                    (*raw).borrow_state = NOT_BORROWED;
                    (*raw).address = address;
                    (*raw).data_len = data_len as u64;
                }
            }
            let account = Self { aligned, data_len };
            assert_eq!(
                account.data_ptr().align_offset(align_of::<Clock>()),
                0,
                "a header-aligned account keeps the clock record aligned"
            );
            account
        }

        fn view(&mut self) -> AccountView {
            let allocated_len = self.allocated_len();
            let bytes = aligned_as_bytes_mut(&mut self.aligned, allocated_len);
            // SAFETY: header and data region match `data_len`.
            unsafe { AccountView::new_unchecked(bytes.as_mut_ptr() as *mut RuntimeAccount) }
        }

        fn write_slot(&mut self, slot: u64) {
            let allocated_len = self.allocated_len();
            let header_len = size_of::<RuntimeAccount>();
            let bytes = aligned_as_bytes_mut(&mut self.aligned, allocated_len);
            bytes[header_len..header_len + 8].copy_from_slice(&slot.to_le_bytes());
        }

        fn allocated_len(&self) -> usize {
            size_of::<RuntimeAccount>() + self.data_len
        }

        fn data_ptr(&self) -> *const u8 {
            let bytes = aligned_as_bytes(&self.aligned, self.allocated_len());
            bytes[size_of::<RuntimeAccount>()..].as_ptr()
        }
    }

    fn aligned_as_bytes(aligned: &[u64], byte_len: usize) -> &[u8] {
        // SAFETY: `aligned` is aligned for `u64` and `byte_len` fits in the allocation.
        unsafe { std::slice::from_raw_parts(aligned.as_ptr() as *const u8, byte_len) }
    }

    fn aligned_as_bytes_mut(aligned: &mut [u64], byte_len: usize) -> &mut [u8] {
        // SAFETY: `aligned` is aligned for `u64` and `byte_len` fits in the allocation.
        unsafe { std::slice::from_raw_parts_mut(aligned.as_mut_ptr() as *mut u8, byte_len) }
    }
}
