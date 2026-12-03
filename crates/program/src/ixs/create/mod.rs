//! Create pool in both landing forms.
//!
//! Admin creates the pool and both vaults. The setup form lands on
//! `Created`. The live form lands on `LiveQuotes` and stores both quote
//! slots from the clock. Acceptance checks and the curve check run before any
//! account is created.

mod accounts;
mod layout;
mod system;

use pinocchio::{cpi::Seed, AccountView, Address};
use pinocchio_token::instructions::InitializeAccount3 as TokenInitializeAccount3;
use pinocchio_token_2022::instructions::InitializeAccount3 as Token2022InitializeAccount3;
use propamm_core::{
    accept_setup, AcceptanceInput, AccountDiscriminator, Fp48, PoolPhase, VaultBalances,
    POOL_ACCOUNT_LEN, POOL_SEED,
};

use crate::{
    error::PropammError,
    ixs::create::{
        accounts::{check_create_accounts, CreateAccounts},
        layout::{decode_create_request, CreateLanding, CreateRequest},
        system::create_pda_account,
    },
    pool::pool_layout::{pod, BaseAddend, QuoteDivisor},
    utils::token::{classify_token_program, TokenProgramIds, TokenProgramKind},
};

pub use accounts::{LIVE_ACCOUNT_COUNT, SETUP_ACCOUNT_COUNT};
pub use layout::{
    decode_create_request as decode_request, encode_create_request, CreateLanding as Landing,
    CreateRequest as Request, CREATE_REQUEST_LEN, LANDING_LIVE, LANDING_SETUP,
};

/// Create the pool and both vaults from `body`.
pub fn create_pool(
    program_id: &Address,
    accounts: &[AccountView],
    body: &[u8],
    admin_key: &Address,
    system_program_id: &Address,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let request = decode_create_request(body)?;
    let resolved = check_create_accounts(
        accounts,
        &request,
        program_id,
        admin_key,
        system_program_id,
        program_ids,
    )?;
    let landing_phase = landing_phase(request.landing_form()?);
    accept_create_request(&request, landing_phase)?;
    create_pool_account(program_id, &resolved, &request, system_program_id)?;
    create_and_init_vault(
        &resolved,
        resolved.vault_a,
        resolved.mint_a,
        resolved.token_program_a,
        resolved.vault_a_bump,
        program_ids,
        system_program_id,
    )?;
    create_and_init_vault(
        &resolved,
        resolved.vault_b,
        resolved.mint_b,
        resolved.token_program_b,
        resolved.vault_b_bump,
        program_ids,
        system_program_id,
    )?;
    write_pool(resolved.pool, &request, &resolved, landing_phase)
}

fn landing_phase(landing: CreateLanding) -> PoolPhase {
    match landing {
        CreateLanding::Setup => PoolPhase::Created,
        CreateLanding::Live => PoolPhase::LiveQuotes,
    }
}

fn accept_create_request(request: &CreateRequest, phase: PoolPhase) -> Result<(), PropammError> {
    let live_price = match phase {
        PoolPhase::LiveQuotes => request.live_price(),
        PoolPhase::Created | PoolPhase::DirectionScalesSet => Fp48::ZERO,
    };
    accept_setup(&AcceptanceInput {
        curve_bands: request.curve_bands(),
        oracle_bands: request.oracle_bands(),
        ladder: request.ladder_pairs(),
        vaults: Some(VaultBalances {
            vault_a: 0,
            vault_b: 0,
        }),
        published_price: request.published_price(),
        live_price,
        phase,
        inventory_mark: request.inventory_mark,
        divisors: request.divisors(),
    })
    .map_err(PropammError::from)
}

fn create_pool_account(
    program_id: &Address,
    resolved: &CreateAccounts<'_>,
    request: &CreateRequest,
    system_program_id: &Address,
) -> Result<(), PropammError> {
    let bump = [resolved.pool_bump];
    let seeds = [
        Seed::from(POOL_SEED),
        Seed::from(request.fallback.0.as_ref()),
        Seed::from(request.mint_b.0.as_ref()),
        Seed::from(request.mint_a.0.as_ref()),
        Seed::from(bump.as_ref()),
    ];
    create_pda_account(
        resolved.admin,
        resolved.pool,
        program_id,
        POOL_ACCOUNT_LEN,
        system_program_id,
        &seeds,
    )
}

fn create_and_init_vault(
    resolved: &CreateAccounts<'_>,
    vault: &AccountView,
    mint: &AccountView,
    token_program: &AccountView,
    vault_bump: u8,
    program_ids: &TokenProgramIds<'_>,
    system_program_id: &Address,
) -> Result<(), PropammError> {
    let bump = [vault_bump];
    let seeds = [
        Seed::from(resolved.pool.address().as_ref()),
        Seed::from(token_program.address().as_ref()),
        Seed::from(mint.address().as_ref()),
        Seed::from(bump.as_ref()),
    ];
    create_pda_account(
        resolved.admin,
        vault,
        token_program.address(),
        match classify_token_program(token_program.address(), program_ids)? {
            TokenProgramKind::Legacy => pinocchio_token::state::TokenAccount::LEN,
            TokenProgramKind::Token2022 => pinocchio_token_2022::state::TokenAccount::BASE_LEN,
        },
        system_program_id,
        &seeds,
    )?;
    initialize_vault(
        vault,
        mint,
        resolved.pool.address(),
        token_program,
        program_ids,
    )
}

fn initialize_vault(
    vault: &AccountView,
    mint: &AccountView,
    pool: &Address,
    token_program: &AccountView,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    match classify_token_program(token_program.address(), program_ids)? {
        TokenProgramKind::Legacy => match (TokenInitializeAccount3 {
            account: vault,
            mint,
            owner: pool,
        })
        .invoke()
        {
            Ok(()) => Ok(()),
            Err(_) => Err(PropammError::TokenCpiFailed),
        },
        TokenProgramKind::Token2022 => match (Token2022InitializeAccount3 {
            account: vault,
            mint,
            owner: pool,
            token_program: token_program.address(),
        })
        .invoke()
        {
            Ok(()) => Ok(()),
            Err(_) => Err(PropammError::TokenCpiFailed),
        },
    }
}

fn write_pool(
    pool_account: &AccountView,
    request: &CreateRequest,
    resolved: &CreateAccounts<'_>,
    phase: PoolPhase,
) -> Result<(), PropammError> {
    let mut data = match pool_account.try_borrow_mut() {
        Ok(data) => data,
        Err(_) => return Err(PropammError::AccountBorrowFailed),
    };
    let pool = match crate::pool::pool_layout::pool_from_bytes_mut(&mut data) {
        Ok(pool) => pool,
        Err(_) => return Err(PropammError::InvalidPoolData),
    };
    pool.discriminator = pod::AccountDiscriminator(AccountDiscriminator::Pool.as_u8());
    pool.bump = resolved.pool_bump;
    pool.authority = request.fallback;
    pool.mint_a = request.mint_a;
    pool.mint_b = request.mint_b;
    pool.vault_a = pod::Address(*resolved.vault_a.address());
    pool.vault_b = pod::Address(*resolved.vault_b.address());
    pool.curve = request.curve;
    pool.oracle = request.oracle;
    pool.divisors = request.divisors;
    pool.inventory_mark = request.inventory_mark as u64;
    pool.curve_threshold = request.curve_threshold;
    pool.published_price = request.published_price;
    match phase {
        PoolPhase::Created => {
            pool.live_price = pod::Fp48(Fp48::ZERO);
            pool.live_slot = 0;
            pool.quote_slot = request.quote_slot;
        }
        PoolPhase::LiveQuotes => {
            pool.live_price = request.live_price;
            pool.live_slot = resolved.clock_slot;
            pool.quote_slot = resolved.clock_slot;
        }
        PoolPhase::DirectionScalesSet => {
            return Err(PropammError::InvalidLandingPhase);
        }
    }
    pool.quote_sequence = request.quote_sequence;
    pool.max_age = request.max_age;
    pool.base_addend = BaseAddend {
        value: (request.base_addend & 0xffff) as u16,
        _pad: [0; 6],
    };
    pool.scale_coefficient = request.scale_coefficient;
    pool.ladder = request.ladder;
    pool.late_scale = request.late_scale;
    pool.quote_divisor = QuoteDivisor {
        bump: request.quote_divisor as u32,
        keep: (request.quote_divisor >> 32) as u32,
    };
    pool.direction_scale_0 = request.direction_scale_0;
    pool.direction_scale_1 = request.direction_scale_1;
    pool.phase = pod::PoolPhase::from_phase(phase);
    Ok(())
}
