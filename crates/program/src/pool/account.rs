//! Pool account load and zero-copy field access.
//!
//! Load checks owner, length, and type tag, then casts the borrowed bytes to
//! [`Pool`] with `bytemuck`. The program id is supplied by the caller.

use pinocchio::{
    account::{Ref, RefMut},
    AccountView, Address,
};
use propamm_core::{AccountDiscriminator, CoreError, POOL_ACCOUNT_LEN};

use crate::error::PropammError;
use crate::pool::pool_layout::{pool_from_bytes, pool_from_bytes_mut, Pool};

/// Loaded pool account. The borrowed bytes are cast to [`Pool`] on view.
#[derive(Debug)]
pub struct PoolAccount<'a> {
    data: Ref<'a, [u8]>,
}

/// Mutably loaded pool account. The borrowed bytes are cast to [`Pool`].
#[derive(Debug)]
pub struct PoolAccountMut<'a> {
    data: RefMut<'a, [u8]>,
}

impl<'a> PoolAccount<'a> {
    /// Load a pool account owned by `program_id`.
    ///
    /// Fails when the owner is not `program_id`, the data length is not
    /// [`POOL_ACCOUNT_LEN`], or byte 0 is not the pool discriminator.
    pub fn load(account: &'a AccountView, program_id: &Address) -> Result<Self, PropammError> {
        if !account.owned_by(program_id) {
            return Err(PropammError::WrongPoolOwner);
        }
        if account.data_len() != POOL_ACCOUNT_LEN {
            return Err(PropammError::WrongPoolLength);
        }
        let data = match account.try_borrow() {
            Ok(data) => data,
            Err(_) => return Err(PropammError::AccountBorrowFailed),
        };
        check_discriminator(&data)?;
        match pool_from_bytes(&data) {
            Ok(_) => Ok(Self { data }),
            Err(_) => Err(PropammError::InvalidPoolData),
        }
    }

    /// Borrowed [`Pool`] over the loaded bytes.
    pub fn view(&self) -> Result<&Pool, PropammError> {
        pool_from_bytes(&self.data).map_err(|_| PropammError::InvalidPoolData)
    }

    /// Account bytes this load holds.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }
}

impl<'a> PoolAccountMut<'a> {
    /// Load a writable pool account owned by `program_id`.
    ///
    /// Uses the same owner, length, and discriminator checks as [`PoolAccount::load`],
    /// then casts with [`bytemuck::from_bytes_mut`].
    pub fn load(account: &'a AccountView, program_id: &Address) -> Result<Self, PropammError> {
        if !account.owned_by(program_id) {
            return Err(PropammError::WrongPoolOwner);
        }
        if account.data_len() != POOL_ACCOUNT_LEN {
            return Err(PropammError::WrongPoolLength);
        }
        let data = match account.try_borrow_mut() {
            Ok(data) => data,
            Err(_) => return Err(PropammError::AccountBorrowFailed),
        };
        check_discriminator(&data)?;
        match pool_from_bytes_mut_check(&data) {
            Ok(()) => Ok(Self { data }),
            Err(_) => Err(PropammError::InvalidPoolData),
        }
    }

    /// Borrowed [`Pool`] over the loaded bytes.
    pub fn view(&self) -> Result<&Pool, PropammError> {
        pool_from_bytes(&self.data).map_err(|_| PropammError::InvalidPoolData)
    }

    /// Mutable [`Pool`] over the loaded bytes.
    pub fn view_mut(&mut self) -> Result<&mut Pool, PropammError> {
        pool_from_bytes_mut(&mut self.data).map_err(|_| PropammError::InvalidPoolData)
    }
}

fn check_discriminator(data: &[u8]) -> Result<(), PropammError> {
    match data.first() {
        Some(tag) if *tag == AccountDiscriminator::Pool.as_u8() => Ok(()),
        Some(_) | None => Err(PropammError::WrongPoolTypeTag),
    }
}

fn pool_from_bytes_mut_check(data: &[u8]) -> Result<(), CoreError> {
    pool_from_bytes(data).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::{PoolAccount, PoolAccountMut};
    use crate::error::PropammError;
    use crate::pool::pool_layout::Pool;
    use pinocchio::{
        account::{RuntimeAccount, NOT_BORROWED},
        AccountView, Address,
    };
    use propamm_core::{
        AccountDiscriminator, CurveBand, Fp48, LadderPair, PoolPhase, PHASE_OFFSET,
        POOL_ACCOUNT_LEN, U64_LEN,
    };
    use std::{mem::size_of, vec, vec::Vec};

    const PROGRAM_ID: Address = Address::new_from_array([7u8; 32]);
    const OTHER_OWNER: Address = Address::new_from_array([9u8; 32]);

    #[test]
    fn pool_layout_is_880_bytes() {
        assert_eq!(POOL_ACCOUNT_LEN, 880);
        assert_eq!(size_of::<Pool>(), 880);
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        let view = account.view();
        let loaded = PoolAccount::load(&view, &PROGRAM_ID).expect("valid pool account");
        assert_eq!(loaded.as_bytes().len(), 880);
        assert_eq!(
            loaded.view().expect("pool view").discriminator.decode(),
            Some(AccountDiscriminator::Pool)
        );
    }

    #[test]
    fn pool_rejects_wrong_type_tag() {
        let mut account = DummyAccount::pool(PROGRAM_ID, POOL_ACCOUNT_LEN, 2);
        let view = account.view();
        let err = PoolAccount::load(&view, &PROGRAM_ID).unwrap_err();
        assert_eq!(err, PropammError::WrongPoolTypeTag);
    }

    #[test]
    fn pool_phase_is_last_field() {
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        account.write_u64(PHASE_OFFSET, PoolPhase::DirectionScalesSet.as_u64());
        let view = account.view();
        let loaded = PoolAccount::load(&view, &PROGRAM_ID).expect("valid pool account");
        let pool = loaded.view().expect("pool view");
        assert_eq!(pool.phase.decode(), Ok(PoolPhase::DirectionScalesSet));
        assert_eq!(pool.phase(), Ok(PoolPhase::DirectionScalesSet));
        assert_eq!(PHASE_OFFSET, POOL_ACCOUNT_LEN - U64_LEN);
        assert_eq!(core::mem::offset_of!(Pool, phase), PHASE_OFFSET);
    }

    #[test]
    fn pool_rejects_wrong_length() {
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN - 1,
            AccountDiscriminator::Pool.as_u8(),
        );
        let view = account.view();
        let err = PoolAccount::load(&view, &PROGRAM_ID).unwrap_err();
        assert_eq!(err, PropammError::WrongPoolLength);
    }

    #[test]
    fn pool_rejects_wrong_owner() {
        let mut account = DummyAccount::pool(
            OTHER_OWNER,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        let view = account.view();
        let err = PoolAccount::load(&view, &PROGRAM_ID).unwrap_err();
        assert_eq!(err, PropammError::WrongPoolOwner);
    }

    #[test]
    fn loaded_ladder_is_borrowed_in_place() {
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        let ladder_offset = core::mem::offset_of!(Pool, ladder);
        account.write_u64(ladder_offset, 12);
        account.write_u64(ladder_offset + U64_LEN, 4);
        let view = account.view();
        let loaded = PoolAccount::load(&view, &PROGRAM_ID).expect("valid pool account");
        let pool = loaded.view().expect("pool view");
        assert_eq!(pool.ladder_pairs()[0], LadderPair { key: 12, value: 4 });
        assert_eq!(pool.ladder[0].key, 12);
    }

    #[test]
    fn named_fields_are_read_from_the_cast() {
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        account.data_bytes_mut()[1] = 254;
        let price = core::mem::offset_of!(Pool, published_price);
        let curve = core::mem::offset_of!(Pool, curve);
        account.write_i128(price, 2 << 48);
        account.write_i64(curve + core::mem::offset_of!(CurveBand, low_edge), -20);
        account.data_bytes_mut()[curve + core::mem::offset_of!(CurveBand, mode)] = 3;
        let view = account.view();
        let loaded = PoolAccount::load(&view, &PROGRAM_ID).expect("valid pool account");
        let pool = loaded.view().expect("pool view");
        assert_eq!(pool.bump, 254);
        assert_eq!(pool.published_price(), Fp48::new(2 << 48));
        assert_eq!(
            pool.curve_bands()[0],
            CurveBand {
                coefficient: Fp48::new(0),
                low_edge: -20,
                high_edge: 0,
                mode: 3,
                _pad: [0; 7],
            }
        );
        assert_eq!(pool.curve[0].coefficient, Fp48::new(0));
    }

    #[test]
    fn load_mut_writes_through_the_cast() {
        let mut account = DummyAccount::pool(
            PROGRAM_ID,
            POOL_ACCOUNT_LEN,
            AccountDiscriminator::Pool.as_u8(),
        );
        let view = account.view();
        {
            let mut loaded = PoolAccountMut::load(&view, &PROGRAM_ID).expect("valid pool account");
            let pool = loaded.view_mut().expect("pool view");
            pool.inventory_mark = 1_000;
            pool.phase =
                crate::pool::pool_layout::pod::PoolPhase::from_phase(PoolPhase::LiveQuotes);
        }
        let mark = core::mem::offset_of!(Pool, inventory_mark);
        assert_eq!(
            u64::from_le_bytes(
                account.data_bytes()[mark..mark + U64_LEN]
                    .try_into()
                    .expect("inventory mark")
            ),
            1_000
        );
        assert_eq!(
            u64::from_le_bytes(
                account.data_bytes()[PHASE_OFFSET..POOL_ACCOUNT_LEN]
                    .try_into()
                    .expect("phase")
            ),
            PoolPhase::LiveQuotes.as_u64()
        );
    }

    struct DummyAccount {
        aligned: Vec<u64>,
        data_len: usize,
    }

    impl DummyAccount {
        fn pool(owner: Address, data_len: usize, discriminator: u8) -> Self {
            let byte_len = size_of::<RuntimeAccount>() + data_len;
            let aligned_len = byte_len.div_ceil(size_of::<u64>());
            let mut aligned = vec![0u64; aligned_len];
            {
                let bytes = aligned_as_bytes_mut(&mut aligned, byte_len);
                // SAFETY: `bytes` holds a `RuntimeAccount` header followed by `data_len` bytes.
                unsafe {
                    let raw = bytes.as_mut_ptr() as *mut RuntimeAccount;
                    (*raw).borrow_state = NOT_BORROWED;
                    (*raw).is_writable = 1;
                    (*raw).owner = owner;
                    (*raw).data_len = data_len as u64;
                }
                if data_len > 0 {
                    bytes[size_of::<RuntimeAccount>()] = discriminator;
                }
            }
            Self { aligned, data_len }
        }

        fn view(&mut self) -> AccountView {
            let allocated_len = self.allocated_len();
            let bytes = aligned_as_bytes_mut(&mut self.aligned, allocated_len);
            // SAFETY: header and data region match `data_len`.
            unsafe { AccountView::new_unchecked(bytes.as_mut_ptr() as *mut RuntimeAccount) }
        }

        fn allocated_len(&self) -> usize {
            size_of::<RuntimeAccount>() + self.data_len
        }

        fn data_bytes(&self) -> &[u8] {
            let bytes = aligned_as_bytes(&self.aligned, self.allocated_len());
            &bytes[size_of::<RuntimeAccount>()..]
        }

        fn data_bytes_mut(&mut self) -> &mut [u8] {
            let allocated_len = self.allocated_len();
            let header_len = size_of::<RuntimeAccount>();
            let bytes = aligned_as_bytes_mut(&mut self.aligned, allocated_len);
            &mut bytes[header_len..]
        }

        fn write_u64(&mut self, offset: usize, value: u64) {
            self.data_bytes_mut()[offset..offset + U64_LEN].copy_from_slice(&value.to_le_bytes());
        }

        fn write_i64(&mut self, offset: usize, value: i64) {
            self.data_bytes_mut()[offset..offset + U64_LEN].copy_from_slice(&value.to_le_bytes());
        }

        fn write_i128(&mut self, offset: usize, value: i128) {
            self.data_bytes_mut()[offset..offset + 16].copy_from_slice(&value.to_le_bytes());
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
