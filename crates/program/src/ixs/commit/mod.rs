//! Commit curve and commit oracle.
//!
//! The authority replaces the stored curve or oracle bands. Curve commit runs
//! acceptance and the curve check. Oracle commit keeps bounds, subtraction,
//! and mode, and rechecks the stored curve when a coefficient or addition
//! moves backward. Optional vault accounts feed the curve check and bound
//! fit. Phase stays where it is.

mod accounts;
mod layout;

use pinocchio::{AccountView, Address};
use propamm_core::{
    accept_curve_bands, accept_oracle_bands, curve_check, CurveBand, CurveCheckInput, OracleBand,
    VaultBalances, CURVE_BAND_COUNT, ORACLE_BAND_COUNT,
};

use crate::{
    error::PropammError,
    ixs::commit::{
        accounts::{check_commit_accounts, AccIdx as CommitAccIdx},
        layout::{decode_commit_curve_request, decode_commit_oracle_request},
    },
    pool::pool_layout::Pool,
    pool::PoolAccountMut,
    utils::token::TokenProgramIds,
};

pub use accounts::{COMMIT_ACCOUNT_COUNT, COMMIT_ACCOUNT_COUNT_WITH_VAULTS};
pub use layout::{
    decode_commit_curve_request as decode_curve_request,
    decode_commit_oracle_request as decode_oracle_request, encode_commit_curve_request,
    encode_commit_oracle_request, CommitCurveRequest, CommitOracleRequest,
    COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN,
};

/// Replace the stored curve bands from `body`.
pub fn commit_curve(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let request = decode_commit_curve_request(body)?;
    let (mut loaded, vaults) = load_commit_pool(program_id, accounts, program_ids)?;
    let pool = loaded.view_mut()?;
    accept_curve_bands(request.curve_bands()).map_err(PropammError::from)?;
    run_curve_check(pool, request.curve_bands(), pool.oracle_bands(), vaults)?;
    pool.curve = request.curve;
    Ok(())
}

/// Replace the stored oracle bands from `body`.
pub fn commit_oracle(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let request = decode_commit_oracle_request(body)?;
    let (mut loaded, vaults) = load_commit_pool(program_id, accounts, program_ids)?;
    let pool = loaded.view_mut()?;
    accept_oracle_bands(request.oracle_bands()).map_err(PropammError::from)?;
    require_oracle_fields_stay(pool.oracle_bands(), request.oracle_bands())?;
    if oracle_pair_moved_backward(pool.oracle_bands(), request.oracle_bands()) {
        run_curve_check(pool, pool.curve_bands(), request.oracle_bands(), vaults)?;
    }
    pool.oracle = request.oracle;
    Ok(())
}

fn load_commit_pool<'a>(
    program_id: &Address,
    accounts: &'a [AccountView],
    program_ids: &TokenProgramIds<'_>,
) -> Result<(PoolAccountMut<'a>, Option<VaultBalances>), PropammError> {
    if accounts.len() < COMMIT_ACCOUNT_COUNT {
        return Err(PropammError::CommitAccountsMissing);
    }
    let pool_account = &accounts[CommitAccIdx::Pool as usize];
    if !pool_account.is_writable() {
        return Err(PropammError::AccountNotWritable);
    }
    let loaded = PoolAccountMut::load(pool_account, program_id)?;
    let vaults = {
        let pool = loaded.view()?;
        check_commit_accounts(accounts, pool, pool_account, program_id, program_ids)?
    };
    Ok((loaded, vaults))
}

fn run_curve_check(
    pool: &Pool,
    curve_bands: &[CurveBand; CURVE_BAND_COUNT],
    oracle_bands: &[OracleBand; ORACLE_BAND_COUNT],
    vaults: Option<VaultBalances>,
) -> Result<(), PropammError> {
    let phase = match pool.phase() {
        Ok(phase) => phase,
        Err(_) => return Err(PropammError::InvalidPoolData),
    };
    let inventory_mark = match i64::try_from(pool.inventory_mark) {
        Ok(mark) => mark,
        Err(_) => return Err(PropammError::InvalidPoolData),
    };
    curve_check(&CurveCheckInput {
        curve_bands,
        oracle_bands,
        vaults,
        published_price: pool.published_price(),
        live_price: pool.live_price(),
        phase,
        inventory_mark,
        divisors: pool.divisors(),
    })
    .map_err(PropammError::from)
}

fn require_oracle_fields_stay(
    stored: &[OracleBand; ORACLE_BAND_COUNT],
    next: &[OracleBand; ORACLE_BAND_COUNT],
) -> Result<(), PropammError> {
    let mut failure = None;
    let mut index = 0usize;
    while index < ORACLE_BAND_COUNT {
        let previous = stored[index];
        let proposed = next[index];
        if previous.low_bound != proposed.low_bound && failure.is_none() {
            failure = Some(PropammError::OracleFieldMustStay);
        }
        if previous.high_bound != proposed.high_bound && failure.is_none() {
            failure = Some(PropammError::OracleFieldMustStay);
        }
        if previous.subtraction != proposed.subtraction && failure.is_none() {
            failure = Some(PropammError::OracleFieldMustStay);
        }
        if previous.mode != proposed.mode && failure.is_none() {
            failure = Some(PropammError::OracleFieldMustStay);
        }
        index += 1;
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn oracle_pair_moved_backward(
    stored: &[OracleBand; ORACLE_BAND_COUNT],
    next: &[OracleBand; ORACLE_BAND_COUNT],
) -> bool {
    let mut backward = false;
    let mut index = 0usize;
    while index < ORACLE_BAND_COUNT {
        if next[index].coefficient.raw() < stored[index].coefficient.raw() {
            backward = true;
        }
        if next[index].addition.raw() < stored[index].addition.raw() {
            backward = true;
        }
        index += 1;
    }
    backward
}
