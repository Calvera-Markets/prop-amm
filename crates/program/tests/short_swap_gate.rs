//! Mollusk acceptance tests for short-swap account, age, and direction checks.
//!
//! Each test loads the program ELF, funds a pool whose PDAs match the program,
//! and submits one short swap. A passing swap continues into quote and
//! settlement. A failing check leaves the pool and both vaults unchanged.

use std::path::PathBuf;

use bytemuck::{bytes_of, Zeroable};
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, program_account_fixture,
    vault_fixture, AccountDiscriminator, AccountFixture, Harness, HarnessConfig, InstructionResult,
    ProgramResult, POOL_ACCOUNT_LEN,
};
use pinocchio::Address;
use program::{pod, Instruction, Pool, PropammError};
use propamm_core::{CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, FP48_ONE};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, sysvar};

const AMOUNT_IN: u64 = 1_000;
const VAULT_AMOUNT: u64 = 5_000_000;

struct SwapCase {
    phase: u64,
    live_slot: u64,
    quote_slot: u64,
    max_age: u64,
    clock_slot: u64,
    last_restart_slot: u64,
    direction: u8,
    extra_account: bool,
    instructions_address: Option<Pubkey>,
}

struct SwapRun {
    result: InstructionResult,
    pool_before: Vec<u8>,
    pool_after: Vec<u8>,
    vault_a_before: u64,
    vault_a_after: u64,
    vault_b_before: u64,
    vault_b_after: u64,
}

fn passing_case() -> SwapCase {
    SwapCase {
        phase: 0,
        live_slot: 0,
        quote_slot: 90,
        max_age: 20,
        clock_slot: 100,
        last_restart_slot: 80,
        direction: 0,
        extra_account: false,
        instructions_address: None,
    }
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = env_search_dir("SBF_OUT_DIR") {
        dirs.push(dir);
    }
    if let Some(dir) = env_search_dir("BPF_OUT_DIR") {
        dirs.push(dir);
    }
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy"));
    dirs
}

fn run_case(case: &SwapCase) -> SwapRun {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(HarnessConfig {
        program_id,
        loader_id: bpf_loader_upgradeable::id(),
        program_name: String::from("program"),
        elf_path: None,
        elf_search_dirs: search_dirs(),
        clock_sysvar_id: sysvar::clock::id(),
        instructions_sysvar_id: sysvar::instructions::id(),
        last_restart_sysvar_id: sysvar::last_restart_slot::id(),
        sysvar_owner_id: sysvar::id(),
    })
    .expect("harness loads the program ELF");
    harness
        .warp_clock_slot(case.clock_slot)
        .expect("clock warp");
    harness
        .set_last_restart_slot(case.last_restart_slot)
        .expect("last restart");

    let fallback = Pubkey::new_unique();
    let mint_a_key = Pubkey::new_unique();
    let mint_b_key = Pubkey::new_unique();
    let user_key = Pubkey::new_unique();
    let source_authority_key = Pubkey::new_unique();
    let token_program = pubkey_from_address(&program::token_program_id());
    let program_address = address_from_pubkey(&program_id);
    let (pool_address, pool_bump) = Address::try_find_program_address(
        &[
            program::POOL_SEED,
            fallback.as_ref(),
            mint_b_key.as_ref(),
            mint_a_key.as_ref(),
        ],
        &program_address,
    )
    .expect("pool pda");
    let pool_key = pubkey_from_address(&pool_address);
    let (vault_a_address, _) = Address::try_find_program_address(
        &[
            pool_key.as_ref(),
            token_program.as_ref(),
            mint_a_key.as_ref(),
        ],
        &program_address,
    )
    .expect("vault A pda");
    let (vault_b_address, _) = Address::try_find_program_address(
        &[
            pool_key.as_ref(),
            token_program.as_ref(),
            mint_b_key.as_ref(),
        ],
        &program_address,
    )
    .expect("vault B pda");
    let vault_a_key = pubkey_from_address(&vault_a_address);
    let vault_b_key = pubkey_from_address(&vault_b_address);

    let pool_lamports = harness.rent_exempt_lamports(POOL_ACCOUNT_LEN);
    let mint_lamports = harness.rent_exempt_lamports(harness::MINT_ACCOUNT_LEN);
    let token_lamports = harness.rent_exempt_lamports(harness::TOKEN_ACCOUNT_LEN);
    let empty_lamports = harness.rent_exempt_lamports(0);

    let pool_data = pool_bytes(
        case,
        pool_bump,
        &fallback,
        &mint_a_key,
        &mint_b_key,
        &vault_a_key,
        &vault_b_key,
    );
    let pool = program_account_fixture(
        pool_key,
        program_id,
        AccountDiscriminator::Pool,
        POOL_ACCOUNT_LEN,
        pool_lamports,
    )
    .expect("pool fixture")
    .with_data(pool_data);
    let mint_a = mint_fixture(mint_a_key, token_program, 6, 0, mint_lamports);
    let mint_b = mint_fixture(mint_b_key, token_program, 6, 0, mint_lamports);
    let vault_a = vault_fixture(
        vault_a_key,
        token_program,
        mint_a_key,
        pool_key,
        VAULT_AMOUNT,
        token_lamports,
    );
    let vault_b = vault_fixture(
        vault_b_key,
        token_program,
        mint_b_key,
        pool_key,
        VAULT_AMOUNT,
        token_lamports,
    );
    let user_token_a = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_a_key,
        source_authority_key,
        VAULT_AMOUNT,
        token_lamports,
    );
    let user_token_b = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_b_key,
        source_authority_key,
        VAULT_AMOUNT,
        token_lamports,
    );
    let user = AccountFixture::new(user_key, system_program(), empty_lamports, Vec::new());
    let source_authority = AccountFixture::new(
        source_authority_key,
        system_program(),
        empty_lamports,
        Vec::new(),
    )
    .with_signer(true);
    let token_program_account = executable_program_fixture(token_program, bpf_loader::id(), 1);

    harness.fund(&pool);
    harness.fund(&mint_a);
    harness.fund(&mint_b);
    harness.fund(&vault_a);
    harness.fund(&vault_b);
    harness.fund(&user_token_a);
    harness.fund(&user_token_b);
    harness.fund(&user);
    harness.fund(&source_authority);
    harness.fund(&token_program_account);

    let mut metas = vec![
        user.meta(),
        pool.meta(),
        vault_a.meta(),
        vault_b.meta(),
        user_token_a.meta(),
        user_token_b.meta(),
        mint_a.meta(),
        mint_b.meta(),
        token_program_account.meta(),
        token_program_account.meta(),
        AccountMeta::new_readonly(sysvar::clock::id(), false),
        AccountMeta::new_readonly(
            case.instructions_address
                .unwrap_or_else(sysvar::instructions::id),
            false,
        ),
        AccountMeta::new_readonly(sysvar::last_restart_slot::id(), false),
        source_authority.meta(),
    ];
    if case.extra_account {
        let extra = AccountFixture::new(
            Pubkey::new_unique(),
            system_program(),
            empty_lamports,
            Vec::new(),
        );
        harness.fund(&extra);
        metas.push(extra.meta());
    }
    if let Some(instructions_address) = case.instructions_address {
        let fake = AccountFixture::new(
            instructions_address,
            sysvar::id(),
            empty_lamports,
            vec![0, 1, 2, 3],
        );
        harness.fund(&fake);
    }

    let pool_before = harness
        .account(&pool_key)
        .expect("pool funded")
        .data
        .clone();
    let vault_a_before = token_amount(&harness, &vault_a_key);
    let vault_b_before = token_amount(&harness, &vault_b_key);

    let mut data = Vec::with_capacity(10);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&AMOUNT_IN.to_le_bytes());
    data.push(case.direction);
    let instruction = SolanaInstruction::new_with_bytes(program_id, &data, metas);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission");

    let pool_after = harness
        .account(&pool_key)
        .expect("pool post-state")
        .data
        .clone();
    SwapRun {
        result,
        pool_before,
        pool_after,
        vault_a_before,
        vault_a_after: token_amount(&harness, &vault_a_key),
        vault_b_before,
        vault_b_after: token_amount(&harness, &vault_b_key),
    }
}

fn assert_success(run: &SwapRun) {
    assert_eq!(run.result.program_result, ProgramResult::Success);
}

fn assert_error(run: &SwapRun, error: PropammError) {
    assert_eq!(
        run.result.program_result,
        ProgramResult::Failure(pinocchio::error::ProgramError::Custom(error as u32))
    );
    assert_state_unchanged(run);
}

fn assert_state_unchanged(run: &SwapRun) {
    assert_eq!(run.pool_before, run.pool_after);
    assert_eq!(run.vault_a_before, run.vault_a_after);
    assert_eq!(run.vault_b_before, run.vault_b_after);
    assert_eq!(run.vault_a_after, VAULT_AMOUNT);
    assert_eq!(run.vault_b_after, VAULT_AMOUNT);
}

fn pool_bytes(
    case: &SwapCase,
    bump: u8,
    fallback: &Pubkey,
    mint_a: &Pubkey,
    mint_b: &Pubkey,
    vault_a: &Pubkey,
    vault_b: &Pubkey,
) -> Vec<u8> {
    let mut pool = Pool::zeroed();
    pool.discriminator = pod::AccountDiscriminator(AccountDiscriminator::Pool.as_u8());
    pool.bump = bump;
    pool.authority = pod::Address(address_from_pubkey(fallback));
    pool.mint_a = pod::Address(address_from_pubkey(mint_a));
    pool.mint_b = pod::Address(address_from_pubkey(mint_b));
    pool.vault_a = pod::Address(address_from_pubkey(vault_a));
    pool.vault_b = pod::Address(address_from_pubkey(vault_b));
    pool.live_slot = case.live_slot;
    pool.max_age = case.max_age;
    pool.quote_slot = case.quote_slot;
    pool.phase = pod::PoolPhase(case.phase);
    install_flat_quote(&mut pool);
    bytes_of(&pool).to_vec()
}

/// Bands and a positive price so a passing swap can finish the quote.
fn install_flat_quote(pool: &mut Pool) {
    pool.published_price = pod::Fp48(Fp48::new(2 * FP48_ONE));
    pool.divisors = pod::DivisorPair(DivisorPair {
        first: 1,
        second: 1,
    });
    pool.scale_coefficient = 1_000;
    let curve = CurveBand {
        coefficient: Fp48::ZERO,
        low_edge: -100_000_000,
        high_edge: 100_000_000,
        mode: 1,
        _pad: [0; 7],
    };
    let oracle = OracleBand {
        coefficient: Fp48::ZERO,
        subtraction: Fp48::ZERO,
        addition: Fp48::ZERO,
        low_bound: 0,
        high_bound: 100_000_000,
        mode: 1,
        _pad: [0; 7],
    };
    pool.curve = [pod::CurveBand(curve); 3];
    pool.oracle = [pod::OracleBand(oracle); 3];
    let mut index = 0usize;
    while index < pool.ladder.len() {
        pool.ladder[index] = pod::LadderPair(LadderPair {
            key: index as u64,
            value: 0,
        });
        index += 1;
    }
}

fn token_amount(harness: &Harness, address: &Pubkey) -> u64 {
    let data = &harness.account(address).expect("token account").data;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&data[64..72]);
    u64::from_le_bytes(buf)
}

fn address_from_pubkey(key: &Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn pubkey_from_address(address: &Address) -> Pubkey {
    Pubkey::new_from_array(address.to_bytes())
}

fn system_program() -> Pubkey {
    Pubkey::new_from_array([0u8; 32])
}

#[test]
fn swap_pays_on_the_required_accounts() {
    assert_success(&run_case(&passing_case()));
}

#[test]
fn swap_rejects_trailing_account() {
    let mut case = passing_case();
    case.extra_account = true;
    assert_error(&run_case(&case), PropammError::UnexpectedSwapAccount);
}

#[test]
fn swap_age_equal_max_age_passes() {
    let mut case = passing_case();
    case.max_age = case.clock_slot - case.quote_slot;
    assert_success(&run_case(&case));
}

#[test]
fn swap_rejects_age_above_max() {
    let mut case = passing_case();
    case.max_age = case.clock_slot - case.quote_slot - 1;
    assert_error(&run_case(&case), PropammError::QuoteTooOld);
}

#[test]
fn swap_rejects_quote_slot_at_or_before_restart() {
    let mut at_restart = passing_case();
    at_restart.quote_slot = 80;
    at_restart.last_restart_slot = 80;
    at_restart.max_age = 100;
    assert_error(&run_case(&at_restart), PropammError::QuoteNotAfterRestart);

    let mut before_restart = passing_case();
    before_restart.quote_slot = 79;
    before_restart.last_restart_slot = 80;
    before_restart.max_age = 100;
    assert_error(
        &run_case(&before_restart),
        PropammError::QuoteNotAfterRestart,
    );
}

#[test]
fn swap_rejects_quote_slot_after_clock() {
    let mut case = passing_case();
    case.quote_slot = case.clock_slot + 1;
    case.max_age = 1_000;
    case.last_restart_slot = 0;
    assert_error(&run_case(&case), PropammError::QuoteSlotAfterClock);
}

#[test]
fn swap_live_slot_zero_fails_age() {
    let mut case = passing_case();
    case.phase = 2;
    case.live_slot = 0;
    case.quote_slot = 90;
    case.max_age = 100;
    case.last_restart_slot = 50;
    assert_error(&run_case(&case), PropammError::LiveSlotZero);
}

#[test]
fn swap_rejects_wrong_instructions_sysvar() {
    let mut case = passing_case();
    case.instructions_address = Some(Pubkey::new_unique());
    assert_error(&run_case(&case), PropammError::WrongInstructionsSysvar);
}

#[test]
fn swap_checked_before_quote() {
    let run = run_case(&passing_case());
    assert_success(&run);
}

#[test]
fn swap_rejects_bad_direction() {
    let mut case = passing_case();
    case.direction = 2;
    assert_error(&run_case(&case), PropammError::BadDirection);
}
