//! On-disk pool account layout for a single `bytemuck` cast.
//!
//! Solana account data is little-endian, so integer fields use native `u64` /
//! `i64`. Core structs keep the quote field definitions. Program-only account
//! fields live here. The [`pod`] module wraps core structs in a transparent
//! `Pod` type so the program can cast account bytes without a second field list.

use bytemuck::{Pod, Zeroable};
use core::mem::{align_of, size_of};
use pinocchio::Address;
use propamm_core::{
    constants::{CURVE_BAND_LEN, LADDER_PAIR_LEN, ORACLE_BAND_LEN},
    AccountDiscriminator, CoreError, CurveBand, DivisorPair, Fp48, LadderPair, OracleBand,
    PoolPhase, ADDRESS_LEN, CURVE_BAND_COUNT, LADDER_PAIR_COUNT, ORACLE_BAND_COUNT,
    POOL_ACCOUNT_LEN,
};

/// Stored base addend. Spec §6: only the low 16 bits are kept.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BaseAddend {
    /// Addend the quote uses when the program-header scan misses.
    pub value: u16,
    /// Unused high bytes of the stored field.
    pub _pad: [u8; 6],
}

/// Packed quote divisor. Spec §10: the bump uses the low half.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuoteDivisor {
    /// Low half. Finish divides by this value.
    pub bump: u32,
    /// High half. Toxic-flow keep contribution on the program side.
    pub keep: u32,
}

// SAFETY: these layout structs are `repr(C)`, every bit pattern is valid, and
// they have no implicit padding.
unsafe impl Zeroable for BaseAddend {}
unsafe impl Pod for BaseAddend {}
unsafe impl Zeroable for QuoteDivisor {}
unsafe impl Pod for QuoteDivisor {}

/// Bytemuck `Pod` forms of the core pool field types.
///
/// Each wrapper keeps the core name. `pod::CurveBand` is the same band as
/// [`propamm_core::CurveBand`], stored so the pool account can be cast.
pub mod pod {
    use bytemuck::{Pod, Zeroable};
    use core::ops::{Deref, DerefMut};

    macro_rules! layout_wrapper {
        ($(#[$meta:meta])* $name:ident, $inner:ty) => {
            $(#[$meta])*
            #[repr(transparent)]
            #[derive(Clone, Copy, Debug, Eq, PartialEq)]
            pub struct $name(pub $inner);

            // SAFETY: the wrapper is `repr(transparent)` over a `repr(C)` core
            // struct whose every bit pattern is valid and which has no implicit
            // padding.
            unsafe impl Zeroable for $name {}
            unsafe impl Pod for $name {}

            impl Deref for $name {
                type Target = $inner;

                fn deref(&self) -> &Self::Target {
                    &self.0
                }
            }

            impl DerefMut for $name {
                fn deref_mut(&mut self) -> &mut Self::Target {
                    &mut self.0
                }
            }
        };
    }

    layout_wrapper!(
        /// Pod form of [`propamm_core::Fp48`].
        Fp48,
        propamm_core::Fp48
    );
    layout_wrapper!(
        /// Pod form of [`propamm_core::CurveBand`].
        CurveBand,
        propamm_core::CurveBand
    );
    layout_wrapper!(
        /// Pod form of [`propamm_core::OracleBand`].
        OracleBand,
        propamm_core::OracleBand
    );
    layout_wrapper!(
        /// Pod form of [`propamm_core::LadderPair`].
        LadderPair,
        propamm_core::LadderPair
    );
    layout_wrapper!(
        /// Pod form of [`propamm_core::DivisorPair`].
        DivisorPair,
        propamm_core::DivisorPair
    );
    layout_wrapper!(
        /// Pod form of [`pinocchio::Address`].
        Address,
        pinocchio::Address
    );

    /// Stored pool phase. Any account bits are representable.
    #[repr(transparent)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct PoolPhase(pub u64);

    /// Stored account discriminator. Any account bits are representable.
    #[repr(transparent)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct AccountDiscriminator(pub u8);

    // SAFETY: these wrappers are `repr(transparent)` over integers.
    unsafe impl Zeroable for PoolPhase {}
    unsafe impl Pod for PoolPhase {}
    unsafe impl Zeroable for AccountDiscriminator {}
    unsafe impl Pod for AccountDiscriminator {}

    impl PoolPhase {
        /// Decode the stored phase.
        pub const fn decode(self) -> Result<propamm_core::PoolPhase, propamm_core::CoreError> {
            propamm_core::PoolPhase::from_u64(self.0)
        }

        /// Store a validated phase.
        pub const fn from_phase(phase: propamm_core::PoolPhase) -> Self {
            Self(phase.as_u64())
        }
    }

    impl AccountDiscriminator {
        /// Decode the stored discriminator.
        pub const fn decode(self) -> Option<propamm_core::AccountDiscriminator> {
            propamm_core::AccountDiscriminator::from_u8(self.0)
        }
    }
}

/// Last successful swap receipt stored on the pool.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolReceipt {
    /// Receipt signer.
    pub signer: pod::Address,
    /// Price used by the swap.
    pub price: pod::Fp48,
    /// Input amount.
    pub input_amount: u64,
    /// Quoted output before any fee.
    pub quoted_output: u64,
    /// Swap direction.
    pub direction: u64,
}

// SAFETY: `PoolReceipt` is `repr(C)`, every bit pattern is valid, and it has
// no implicit padding.
unsafe impl Zeroable for PoolReceipt {}
unsafe impl Pod for PoolReceipt {}

/// The 888-byte pool account. One `bytemuck` cast covers every field group.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pool {
    /// Byte 0: [`AccountDiscriminator::Pool`].
    pub discriminator: pod::AccountDiscriminator,
    /// PDA bump stored at create.
    pub bump: u8,
    /// Pool authority. Create stores the request key here, and this key is a pool seed.
    pub authority: pod::Address,
    /// Mint A.
    pub mint_a: pod::Address,
    /// Mint B.
    pub mint_b: pod::Address,
    /// Vault A.
    pub vault_a: pod::Address,
    /// Vault B.
    pub vault_b: pod::Address,
    /// Aligns `curve` to an 8-byte boundary.
    pub _pad_align: [u8; 6],
    /// Three curve bands.
    pub curve: [pod::CurveBand; CURVE_BAND_COUNT],
    /// Three oracle bands.
    pub oracle: [pod::OracleBand; ORACLE_BAND_COUNT],
    /// Band divisor pair.
    pub divisors: pod::DivisorPair,
    /// Inventory mark in mint B units.
    pub inventory_mark: u64,
    /// Published price, used below `LiveQuotes`.
    pub published_price: pod::Fp48,
    /// Live price, used from `LiveQuotes`.
    pub live_price: pod::Fp48,
    /// Live slot.
    pub live_slot: u64,
    /// Quote sequence.
    pub quote_sequence: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Original quote slot.
    pub quote_slot: u64,
    /// Base addend. The quote uses the low 16 bits.
    pub base_addend: BaseAddend,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Ten ladder pairs. The quote borrows this array in place.
    pub ladder: [pod::LadderPair; LADDER_PAIR_COUNT],
    /// Late scale.
    pub late_scale: i64,
    /// Packed quote divisor.
    pub quote_divisor: QuoteDivisor,
    /// Direction-0 scale.
    pub direction_scale_0: i64,
    /// Direction-1 scale.
    pub direction_scale_1: i64,
    /// Last successful swap receipt.
    pub receipt: PoolReceipt,
    /// Curve threshold word. Zero turns the tangent path off.
    pub curve_threshold: u64,
    /// Phase. Last eight bytes of the account.
    pub phase: pod::PoolPhase,
}

// SAFETY: `Pool` is `repr(C)`, with explicit padding and no
// implicit gaps. Every bit pattern of the integer and wrapped core fields is
// valid. `Pod` requires `Copy`, so this layout type keeps `Clone` and `Copy`.
unsafe impl Zeroable for Pool {}
unsafe impl Pod for Pool {}

impl Pool {
    /// Published price.
    pub const fn published_price(&self) -> Fp48 {
        self.published_price.0
    }

    /// Live price.
    pub const fn live_price(&self) -> Fp48 {
        self.live_price.0
    }

    /// Band divisor pair.
    pub const fn divisors(&self) -> DivisorPair {
        self.divisors.0
    }

    /// Phase stored as the last field.
    pub const fn phase(&self) -> Result<PoolPhase, CoreError> {
        self.phase.decode()
    }

    /// Last successful swap receipt.
    pub const fn receipt(&self) -> PoolReceipt {
        self.receipt
    }

    /// Stored curve bands, borrowed as the core type.
    pub fn curve_bands(&self) -> &[CurveBand; CURVE_BAND_COUNT] {
        const _: () = assert!(size_of::<pod::CurveBand>() == size_of::<CurveBand>());
        const _: () = assert!(align_of::<pod::CurveBand>() == align_of::<CurveBand>());
        // SAFETY: `pod::CurveBand` is `repr(transparent)` over `CurveBand`.
        unsafe {
            &*(&self.curve as *const [pod::CurveBand; CURVE_BAND_COUNT]
                as *const [CurveBand; CURVE_BAND_COUNT])
        }
    }

    /// Stored oracle bands, borrowed as the core type.
    pub fn oracle_bands(&self) -> &[OracleBand; ORACLE_BAND_COUNT] {
        const _: () = assert!(size_of::<pod::OracleBand>() == size_of::<OracleBand>());
        const _: () = assert!(align_of::<pod::OracleBand>() == align_of::<OracleBand>());
        // SAFETY: `pod::OracleBand` is `repr(transparent)` over `OracleBand`.
        unsafe {
            &*(&self.oracle as *const [pod::OracleBand; ORACLE_BAND_COUNT]
                as *const [OracleBand; ORACLE_BAND_COUNT])
        }
    }

    /// Stored ladder pairs, borrowed as the core type.
    pub fn ladder_pairs(&self) -> &[LadderPair; LADDER_PAIR_COUNT] {
        const _: () = assert!(size_of::<pod::LadderPair>() == size_of::<LadderPair>());
        const _: () = assert!(align_of::<pod::LadderPair>() == align_of::<LadderPair>());
        // SAFETY: `pod::LadderPair` is `repr(transparent)` over `LadderPair`.
        unsafe {
            &*(&self.ladder as *const [pod::LadderPair; LADDER_PAIR_COUNT]
                as *const [LadderPair; LADDER_PAIR_COUNT])
        }
    }
}

/// Cast checked pool bytes to [`Pool`]. Length and tag must already match.
pub fn pool_from_bytes(data: &[u8]) -> Result<&Pool, CoreError> {
    check_cast(data)?;
    Ok(bytemuck::from_bytes(data))
}

/// Cast checked pool bytes to a mutable [`Pool`]. Length and tag must already match.
pub fn pool_from_bytes_mut(data: &mut [u8]) -> Result<&mut Pool, CoreError> {
    check_cast(data)?;
    Ok(bytemuck::from_bytes_mut(data))
}

fn check_cast(data: &[u8]) -> Result<(), CoreError> {
    if data.len() != POOL_ACCOUNT_LEN {
        return Err(CoreError::PoolAccountLength);
    }
    if data.as_ptr().align_offset(align_of::<Pool>()) != 0 {
        return Err(CoreError::PoolFieldOutOfRange);
    }
    Ok(())
}

const _: () = assert!(size_of::<Fp48>() == 16);
const _: () = assert!(align_of::<Fp48>() == 8);
const _: () = assert!(size_of::<pod::Fp48>() == size_of::<Fp48>());
const _: () = assert!(size_of::<CurveBand>() == CURVE_BAND_LEN);
const _: () = assert!(size_of::<pod::CurveBand>() == CURVE_BAND_LEN);
const _: () = assert!(size_of::<OracleBand>() == ORACLE_BAND_LEN);
const _: () = assert!(size_of::<pod::OracleBand>() == ORACLE_BAND_LEN);
const _: () = assert!(size_of::<LadderPair>() == LADDER_PAIR_LEN);
const _: () = assert!(size_of::<pod::LadderPair>() == LADDER_PAIR_LEN);
const _: () = assert!(size_of::<pod::DivisorPair>() == size_of::<DivisorPair>());
const _: () = assert!(size_of::<PoolReceipt>() == 72);
const _: () = assert!(size_of::<Address>() == ADDRESS_LEN);
const _: () = assert!(size_of::<pod::Address>() == ADDRESS_LEN);
const _: () = assert!(size_of::<BaseAddend>() == 8);
const _: () = assert!(size_of::<QuoteDivisor>() == 8);
const _: () = assert!(size_of::<pod::PoolPhase>() == 8);
const _: () = assert!(size_of::<pod::AccountDiscriminator>() == 1);
const _: () = assert!(size_of::<Pool>() == POOL_ACCOUNT_LEN);
const _: () = assert!(align_of::<Pool>() == 8);

/// Byte offsets of [`Pool`] and [`PoolReceipt`] fields.
///
/// Each value is `offset_of` of that field. The asserts pin the on-disk
/// positions.
pub mod offsets {
    use super::{Pool, PoolReceipt};
    use propamm_core::{ACCOUNT_DISCRIMINATOR_OFFSET, PHASE_OFFSET};

    /// [`Pool::discriminator`].
    pub const DISCRIMINATOR_OFFSET: usize = core::mem::offset_of!(Pool, discriminator);
    /// [`Pool::bump`].
    pub const BUMP_OFFSET: usize = core::mem::offset_of!(Pool, bump);
    /// [`Pool::authority`].
    pub const AUTHORITY_OFFSET: usize = core::mem::offset_of!(Pool, authority);
    /// [`Pool::mint_a`].
    pub const MINT_A_OFFSET: usize = core::mem::offset_of!(Pool, mint_a);
    /// [`Pool::mint_b`].
    pub const MINT_B_OFFSET: usize = core::mem::offset_of!(Pool, mint_b);
    /// [`Pool::vault_a`].
    pub const VAULT_A_OFFSET: usize = core::mem::offset_of!(Pool, vault_a);
    /// [`Pool::vault_b`].
    pub const VAULT_B_OFFSET: usize = core::mem::offset_of!(Pool, vault_b);
    /// [`Pool::_pad_align`].
    pub const ALIGN_PAD_OFFSET: usize = core::mem::offset_of!(Pool, _pad_align);
    /// [`Pool::curve`].
    pub const CURVE_OFFSET: usize = core::mem::offset_of!(Pool, curve);
    /// [`Pool::oracle`].
    pub const ORACLE_OFFSET: usize = core::mem::offset_of!(Pool, oracle);
    /// [`Pool::divisors`].
    pub const DIVISORS_OFFSET: usize = core::mem::offset_of!(Pool, divisors);
    /// [`Pool::inventory_mark`].
    pub const INVENTORY_MARK_OFFSET: usize = core::mem::offset_of!(Pool, inventory_mark);
    /// [`Pool::published_price`].
    pub const PUBLISHED_PRICE_OFFSET: usize = core::mem::offset_of!(Pool, published_price);
    /// [`Pool::live_price`].
    pub const LIVE_PRICE_OFFSET: usize = core::mem::offset_of!(Pool, live_price);
    /// [`Pool::live_slot`].
    pub const LIVE_SLOT_OFFSET: usize = core::mem::offset_of!(Pool, live_slot);
    /// [`Pool::quote_sequence`].
    pub const QUOTE_SEQUENCE_OFFSET: usize = core::mem::offset_of!(Pool, quote_sequence);
    /// [`Pool::max_age`].
    pub const MAX_AGE_OFFSET: usize = core::mem::offset_of!(Pool, max_age);
    /// [`Pool::quote_slot`].
    pub const QUOTE_SLOT_OFFSET: usize = core::mem::offset_of!(Pool, quote_slot);
    /// [`Pool::base_addend`].
    pub const BASE_ADDEND_OFFSET: usize = core::mem::offset_of!(Pool, base_addend);
    /// [`Pool::scale_coefficient`].
    pub const SCALE_COEFFICIENT_OFFSET: usize = core::mem::offset_of!(Pool, scale_coefficient);
    /// [`Pool::ladder`].
    pub const LADDER_OFFSET: usize = core::mem::offset_of!(Pool, ladder);
    /// [`Pool::late_scale`].
    pub const LATE_SCALE_OFFSET: usize = core::mem::offset_of!(Pool, late_scale);
    /// [`Pool::quote_divisor`].
    pub const QUOTE_DIVISOR_OFFSET: usize = core::mem::offset_of!(Pool, quote_divisor);
    /// [`Pool::direction_scale_0`].
    pub const DIRECTION_SCALE_0_OFFSET: usize = core::mem::offset_of!(Pool, direction_scale_0);
    /// [`Pool::direction_scale_1`].
    pub const DIRECTION_SCALE_1_OFFSET: usize = core::mem::offset_of!(Pool, direction_scale_1);
    /// [`Pool::receipt`].
    pub const RECEIPT_OFFSET: usize = core::mem::offset_of!(Pool, receipt);
    /// [`Pool::curve_threshold`].
    pub const CURVE_THRESHOLD_OFFSET: usize = core::mem::offset_of!(Pool, curve_threshold);
    /// [`PoolReceipt::signer`].
    pub const RECEIPT_SIGNER_OFFSET: usize = core::mem::offset_of!(PoolReceipt, signer);
    /// [`PoolReceipt::price`].
    pub const RECEIPT_PRICE_OFFSET: usize = core::mem::offset_of!(PoolReceipt, price);
    /// [`PoolReceipt::input_amount`].
    pub const RECEIPT_INPUT_AMOUNT_OFFSET: usize = core::mem::offset_of!(PoolReceipt, input_amount);
    /// [`PoolReceipt::quoted_output`].
    pub const RECEIPT_QUOTED_OUTPUT_OFFSET: usize =
        core::mem::offset_of!(PoolReceipt, quoted_output);
    /// [`PoolReceipt::direction`].
    pub const RECEIPT_DIRECTION_OFFSET: usize = core::mem::offset_of!(PoolReceipt, direction);

    const _: () = assert!(DISCRIMINATOR_OFFSET == ACCOUNT_DISCRIMINATOR_OFFSET);
    const _: () = assert!(BUMP_OFFSET == 1);
    const _: () = assert!(AUTHORITY_OFFSET == 2);
    const _: () = assert!(MINT_A_OFFSET == 34);
    const _: () = assert!(MINT_B_OFFSET == 66);
    const _: () = assert!(VAULT_A_OFFSET == 98);
    const _: () = assert!(VAULT_B_OFFSET == 130);
    const _: () = assert!(ALIGN_PAD_OFFSET == 162);
    const _: () = assert!(CURVE_OFFSET == 168);
    const _: () = assert!(ORACLE_OFFSET == 288);
    const _: () = assert!(DIVISORS_OFFSET == 504);
    const _: () = assert!(INVENTORY_MARK_OFFSET == 520);
    const _: () = assert!(PUBLISHED_PRICE_OFFSET == 528);
    const _: () = assert!(LIVE_PRICE_OFFSET == 544);
    const _: () = assert!(LIVE_SLOT_OFFSET == 560);
    const _: () = assert!(QUOTE_SEQUENCE_OFFSET == 568);
    const _: () = assert!(MAX_AGE_OFFSET == 576);
    const _: () = assert!(QUOTE_SLOT_OFFSET == 584);
    const _: () = assert!(BASE_ADDEND_OFFSET == 592);
    const _: () = assert!(SCALE_COEFFICIENT_OFFSET == 600);
    const _: () = assert!(LADDER_OFFSET == 608);
    const _: () = assert!(LATE_SCALE_OFFSET == 768);
    const _: () = assert!(QUOTE_DIVISOR_OFFSET == 776);
    const _: () = assert!(DIRECTION_SCALE_0_OFFSET == 784);
    const _: () = assert!(DIRECTION_SCALE_1_OFFSET == 792);
    const _: () = assert!(RECEIPT_OFFSET == 800);
    const _: () = assert!(CURVE_THRESHOLD_OFFSET == 872);
    const _: () = assert!(RECEIPT_SIGNER_OFFSET == 0);
    const _: () = assert!(RECEIPT_PRICE_OFFSET == 32);
    const _: () = assert!(RECEIPT_INPUT_AMOUNT_OFFSET == 48);
    const _: () = assert!(RECEIPT_QUOTED_OUTPUT_OFFSET == 56);
    const _: () = assert!(RECEIPT_DIRECTION_OFFSET == 64);
    const _: () = assert!(core::mem::offset_of!(Pool, phase) == PHASE_OFFSET);
}
const _: () = assert!(AccountDiscriminator::Pool.as_u8() == 1);
const _: () = assert!(align_of::<Address>() == 1);

#[cfg(target_endian = "big")]
compile_error!("pool account layout assumes a little-endian target");
