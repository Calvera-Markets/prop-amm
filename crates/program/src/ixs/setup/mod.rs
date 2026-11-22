//! Setup writes and the pool phase machine.
//!
//! The authority rewrites the base addend, ladder, late scale, quote divisor,
//! and direction scales. Those field writes leave the phase where it
//! is, except the first direction-scale write at `Created`, which moves the
//! phase to `DirectionScalesSet`. Advance to live quotes is allowed only from
//! `DirectionScalesSet`. It stores the live price and quote sequence, sets the
//! live slot to 0, and moves the phase to `LiveQuotes`. Phase only moves
//! forward.

mod accounts;
mod layout;

use pinocchio::{AccountView, Address};
use propamm_core::{accept_ladder, PoolPhase};

use crate::{
    error::PropammError,
    ixs::setup::accounts::{check_advance_accounts, check_setup_write_accounts, SetupAccounts},
    pool::pool_layout::{pod, BaseAddend, QuoteDivisor},
    pool::PoolAccountMut,
};

pub use accounts::{ADVANCE_ACCOUNT_COUNT, SETUP_WRITE_ACCOUNT_COUNT};
pub use layout::{
    decode_advance_to_live_quotes, decode_set_base_addend, decode_set_direction_scales,
    decode_set_ladder, decode_set_late_scale, decode_set_quote_divisor,
    encode_advance_to_live_quotes, encode_set_base_addend, encode_set_direction_scales,
    encode_set_ladder, encode_set_late_scale, encode_set_quote_divisor, AdvanceToLiveQuotesRequest,
    SetBaseAddendRequest, SetDirectionScalesRequest, SetLadderRequest, SetLateScaleRequest,
    SetQuoteDivisorRequest,
};

/// Store the low 16 bits of the request base addend. Phase stays.
pub fn set_base_addend(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_set_base_addend(body)?;
    let resolved = check_setup_write_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        pool.phase().map_err(PropammError::from)?;
        pool.base_addend = BaseAddend {
            value: (request.value & 0xffff) as u16,
            _pad: [0; 6],
        };
        Ok(())
    })
}

/// Replace the stored ladder after the ladder acceptance check. Phase stays.
pub fn set_ladder(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_set_ladder(body)?;
    accept_ladder(request.ladder_pairs()).map_err(PropammError::from)?;
    let resolved = check_setup_write_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        pool.phase().map_err(PropammError::from)?;
        pool.ladder = request.ladder;
        Ok(())
    })
}

/// Replace the stored late scale. Phase stays.
pub fn set_late_scale(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_set_late_scale(body)?;
    let resolved = check_setup_write_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        pool.phase().map_err(PropammError::from)?;
        pool.late_scale = request.late_scale;
        Ok(())
    })
}

/// Replace the packed quote divisor. Phase stays.
pub fn set_quote_divisor(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_set_quote_divisor(body)?;
    let resolved = check_setup_write_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        pool.phase().map_err(PropammError::from)?;
        pool.quote_divisor = QuoteDivisor {
            bump: request.quote_divisor as u32,
            keep: (request.quote_divisor >> 32) as u32,
        };
        Ok(())
    })
}

/// Store both direction scales.
///
/// At `Created` this write moves the phase to `DirectionScalesSet`. Later
/// writes leave the phase where it is.
pub fn set_direction_scales(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_set_direction_scales(body)?;
    let resolved = check_setup_write_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        let phase = pool.phase().map_err(PropammError::from)?;
        pool.direction_scale_0 = request.direction_scale_0;
        pool.direction_scale_1 = request.direction_scale_1;
        match phase {
            PoolPhase::Created => {
                pool.phase = pod::PoolPhase::from_phase(PoolPhase::DirectionScalesSet);
                Ok(())
            }
            PoolPhase::DirectionScalesSet | PoolPhase::LiveQuotes => Ok(()),
        }
    })
}

/// Move `DirectionScalesSet` to `LiveQuotes`.
///
/// Stores the live price and quote sequence from the request and sets the live
/// slot to 0. A later call fails because the phase is no longer
/// `DirectionScalesSet`.
pub fn advance_to_live_quotes(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_advance_to_live_quotes(body)?;
    let resolved = check_advance_accounts(accounts, program_id)?;
    with_pool_mut(&resolved, program_id, |pool| {
        let phase = pool.phase().map_err(PropammError::from)?;
        if phase != PoolPhase::DirectionScalesSet {
            return Err(PropammError::WrongPhase);
        }
        pool.live_price = request.live_price;
        pool.quote_sequence = request.quote_sequence;
        pool.live_slot = 0;
        pool.phase = pod::PoolPhase::from_phase(PoolPhase::LiveQuotes);
        Ok(())
    })
}

fn with_pool_mut(
    resolved: &SetupAccounts<'_>,
    program_id: &Address,
    write: impl FnOnce(&mut crate::pool::pool_layout::Pool) -> Result<(), PropammError>,
) -> Result<(), PropammError> {
    let mut loaded = PoolAccountMut::load(resolved.pool, program_id)?;
    let pool = loaded.view_mut()?;
    write(pool)
}
