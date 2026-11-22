//! Publish price and clear quote sequence.
//!
//! The authority publishes a price. The new sequence must be strictly above
//! the stored sequence, and the clock slot must be on or before the deadline.
//! Below `LiveQuotes` the call stores the published price and the setup quote
//! fields. From `LiveQuotes` it stores the live price and both slots.
//! Clearing the sequence is allowed only below `LiveQuotes`.

mod accounts;
mod layout;

use pinocchio::{AccountView, Address};
use propamm_core::{accept_inventory_mark, PoolPhase};

use crate::{
    error::PropammError,
    ixs::publish::{
        accounts::{check_clear_accounts, check_loaded_pool, check_publish_accounts, load_pool},
        layout::{decode_publish_request, PublishRequest},
    },
    pool::pool_layout::Pool,
};

pub use accounts::{CLEAR_ACCOUNT_COUNT, PUBLISH_ACCOUNT_COUNT};
pub use layout::{
    decode_publish_request as decode_request, encode_publish_request, PublishRequest as Request,
    PUBLISH_REQUEST_LEN,
};

/// Publish a price from `body`.
pub fn publish_price(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
) -> Result<(), PropammError> {
    let request = decode_publish_request(body)?;
    let resolved = check_publish_accounts(accounts)?;
    let mut loaded = load_pool(resolved.pool, program_id)?;
    {
        let pool = loaded.view()?;
        check_loaded_pool(resolved.pool, pool, resolved.authority, program_id)?;
        accept_publish(pool, &request, resolved.clock_slot)?;
    }
    let pool = loaded.view_mut()?;
    write_publication(pool, &request, resolved.clock_slot)
}

/// Accept a clear-sequence body only when it is empty.
pub fn decode_clear_body(body: &[u8]) -> Result<(), PropammError> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(PropammError::InvalidClearRequest)
    }
}

/// Clear the stored quote sequence. Allowed only below `LiveQuotes`.
pub fn clear_quote_sequence(
    program_id: &Address,
    accounts: &[AccountView],
) -> Result<(), PropammError> {
    let resolved = check_clear_accounts(accounts)?;
    let mut loaded = load_pool(resolved.pool, program_id)?;
    {
        let pool = loaded.view()?;
        check_loaded_pool(resolved.pool, pool, resolved.authority, program_id)?;
        let phase = pool.phase().map_err(PropammError::from)?;
        if phase == PoolPhase::LiveQuotes {
            return Err(PropammError::ClearSequenceNotAllowed);
        }
    }
    let pool = loaded.view_mut()?;
    pool.quote_sequence = 0;
    Ok(())
}

fn accept_publish(
    pool: &Pool,
    request: &PublishRequest,
    clock_slot: u64,
) -> Result<(), PropammError> {
    accept_inventory_mark(request.inventory_mark).map_err(PropammError::from)?;
    if request.sequence <= pool.quote_sequence {
        return Err(PropammError::StaleQuoteSequence);
    }
    if clock_slot > request.deadline {
        return Err(PropammError::SlotAfterDeadline);
    }
    pool.phase().map_err(PropammError::from)?;
    Ok(())
}

fn write_publication(
    pool: &mut Pool,
    request: &PublishRequest,
    clock_slot: u64,
) -> Result<(), PropammError> {
    let phase = pool.phase().map_err(PropammError::from)?;
    pool.inventory_mark = request.inventory_mark as u64;
    pool.quote_sequence = request.sequence;
    pool.max_age = request.max_age;
    pool.quote_slot = clock_slot;
    pool.scale_coefficient = request.scale_coefficient;
    pool.late_scale = request.late_scale;
    match phase {
        PoolPhase::Created | PoolPhase::DirectionScalesSet => {
            pool.published_price = request.price;
        }
        PoolPhase::LiveQuotes => {
            pool.live_price = request.price;
            pool.live_slot = clock_slot;
        }
    }
    Ok(())
}
