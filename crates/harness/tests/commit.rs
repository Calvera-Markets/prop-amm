//! Local SVM acceptance tests for commit curve and commit oracle.

use std::path::PathBuf;

use core::mem::offset_of;

use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, uninitialized_fixture, Harness,
    HarnessConfig, ProgramResult,
};
use program::{
    encode_commit_curve_request, encode_commit_oracle_request, encode_create_request,
    offsets::{CURVE_OFFSET, ORACLE_OFFSET},
    pod, Address, CommitCurveRequest, CommitOracleRequest, CreateRequest, ADMIN_KEY,
    COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN, CREATE_REQUEST_LEN, LANDING_SETUP,
};
use propamm_core::{
    constants::{CURVE_BAND_LEN, ORACLE_BAND_LEN},
    CurveBand, DivisorPair, Fp48, Instruction, LadderPair, OracleBand, PoolPhase, FP48_ONE,
    PHASE_OFFSET, POOL_SEED,
};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, native_loader, system_program, sysvar};

const TOKEN_PROGRAM: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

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

fn config(program_id: Pubkey) -> HarnessConfig {
    HarnessConfig {
        program_id,
        loader_id: bpf_loader_upgradeable::id(),
        program_name: String::from("program"),
        elf_path: None,
        elf_search_dirs: search_dirs(),
        clock_sysvar_id: sysvar::clock::id(),
        instructions_sysvar_id: sysvar::instructions::id(),
        last_restart_sysvar_id: sysvar::last_restart_slot::id(),
        sysvar_owner_id: sysvar::id(),
    }
}

struct CreateKeys {
    admin: Pubkey,
    fallback: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    pool: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
}

fn derive_keys(program_id: Pubkey) -> CreateKeys {
    let fallback = Pubkey::new_unique();
    let mint_a = Pubkey::new_unique();
    let mint_b = Pubkey::new_unique();
    let (pool, _) = Pubkey::find_program_address(
        &[
            POOL_SEED,
            fallback.as_ref(),
            mint_b.as_ref(),
            mint_a.as_ref(),
        ],
        &program_id,
    );
    let (vault_a, _) = Pubkey::find_program_address(
        &[pool.as_ref(), TOKEN_PROGRAM.as_ref(), mint_a.as_ref()],
        &program_id,
    );
    let (vault_b, _) = Pubkey::find_program_address(
        &[pool.as_ref(), TOKEN_PROGRAM.as_ref(), mint_b.as_ref()],
        &program_id,
    );
    CreateKeys {
        admin: Pubkey::new_from_array(*ADMIN_KEY.as_array()),
        fallback,
        mint_a,
        mint_b,
        pool,
        vault_a,
        vault_b,
    }
}

fn curve_band(low: i64, high: i64, mode: u8) -> CurveBand {
    CurveBand {
        coefficient: Fp48::new(FP48_ONE),
        low_edge: low,
        high_edge: high,
        mode,
        _pad: [0; 7],
    }
}

fn valid_curve(mode: u8) -> [CurveBand; 3] {
    [
        curve_band(-2_000_000, -1, mode),
        curve_band(0, 1_000_000, mode),
        curve_band(1_000_001, 2_000_000, mode),
    ]
}

fn replacement_curve(mode: u8) -> [CurveBand; 3] {
    [
        curve_band(-3_000_000, -1, mode),
        curve_band(0, 1_500_000, mode),
        curve_band(1_500_001, 3_000_000, mode),
    ]
}

fn oracle_band(low: u64, high: u64, coefficient: i128, addition: i128) -> OracleBand {
    OracleBand {
        coefficient: Fp48::new(coefficient),
        subtraction: Fp48::ZERO,
        addition: Fp48::new(addition),
        low_bound: low,
        high_bound: high,
        mode: 1,
        _pad: [0; 7],
    }
}

fn valid_oracle() -> [OracleBand; 3] {
    [
        oracle_band(0, 1_000_000, FP48_ONE, 0),
        oracle_band(1_000_000, 2_000_000, FP48_ONE, 0),
        oracle_band(2_000_000, 3_000_000, FP48_ONE, 0),
    ]
}

fn valid_ladder() -> [LadderPair; 10] {
    let mut ladder = [LadderPair { key: 0, value: 0 }; 10];
    let mut index = 0usize;
    while index < 10 {
        ladder[index] = LadderPair {
            key: (index as u64) * 5_000,
            value: index as i64,
        };
        index += 1;
    }
    ladder
}

fn valid_request(keys: &CreateKeys) -> CreateRequest {
    CreateRequest {
        landing: LANDING_SETUP,
        _pad_header: [0; 7],
        fallback: pod::Address(address_from_pubkey(keys.fallback)),
        mint_a: pod::Address(address_from_pubkey(keys.mint_a)),
        mint_b: pod::Address(address_from_pubkey(keys.mint_b)),
        inventory_mark: 1_000,
        published_price: pod::Fp48(Fp48::new(2 * FP48_ONE)),
        live_price: pod::Fp48(Fp48::ZERO),
        quote_sequence: 4,
        max_age: 25,
        quote_slot: 9,
        base_addend: 7,
        scale_coefficient: 1,
        late_scale: 2,
        quote_divisor: 3,
        direction_scale_0: 5,
        direction_scale_1: 6,
        divisors: pod::DivisorPair(DivisorPair {
            first: 1,
            second: 1,
        }),
        curve: valid_curve(1).map(pod::CurveBand),
        oracle: valid_oracle().map(pod::OracleBand),
        ladder: valid_ladder().map(pod::LadderPair),
        curve_threshold: 0,
    }
}

fn address_from_pubkey(key: Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn load_created_pool() -> (Harness, CreateKeys) {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(config(program_id)).expect("harness loads the program ELF");
    let keys = derive_keys(program_id);
    fund_create_accounts(&mut harness, &keys);
    let request = valid_request(&keys);
    let result = submit_create(&mut harness, &keys, &request);
    assert_eq!(result, ProgramResult::Success);
    fund_authority(&mut harness, keys.fallback);
    (harness, keys)
}

fn fund_create_accounts(harness: &mut Harness, keys: &CreateKeys) {
    let mint_lamports = harness.rent_exempt_lamports(harness::MINT_ACCOUNT_LEN);
    harness.fund(
        &harness::AccountFixture::new(keys.admin, system_program::id(), 10_000_000_000, Vec::new())
            .with_signer(true)
            .with_writable(true),
    );
    harness.fund(&uninitialized_fixture(keys.pool, system_program::id()));
    harness.fund(&uninitialized_fixture(keys.vault_a, system_program::id()));
    harness.fund(&uninitialized_fixture(keys.vault_b, system_program::id()));
    harness.fund(&mint_fixture(
        keys.mint_a,
        TOKEN_PROGRAM,
        6,
        0,
        mint_lamports,
    ));
    harness.fund(&mint_fixture(
        keys.mint_b,
        TOKEN_PROGRAM,
        6,
        0,
        mint_lamports,
    ));
    harness.fund(&executable_program_fixture(
        TOKEN_PROGRAM,
        bpf_loader::id(),
        1,
    ));
    harness.fund(&executable_program_fixture(
        system_program::id(),
        native_loader::id(),
        1,
    ));
}

fn fund_authority(harness: &mut Harness, authority: Pubkey) {
    harness.fund(
        &harness::AccountFixture::new(authority, system_program::id(), 10_000_000_000, Vec::new())
            .with_signer(true),
    );
}

fn create_instruction(
    harness: &Harness,
    keys: &CreateKeys,
    request: &CreateRequest,
) -> SolanaInstruction {
    let mut body = [0u8; CREATE_REQUEST_LEN];
    encode_create_request(request, &mut body).expect("encode create request");
    let mut data = Vec::with_capacity(1 + CREATE_REQUEST_LEN);
    data.push(Instruction::CreatePool.as_u8());
    data.extend_from_slice(&body);
    SolanaInstruction::new_with_bytes(
        harness.program_id(),
        &data,
        vec![
            AccountMeta::new(keys.admin, true),
            AccountMeta::new(keys.pool, false),
            AccountMeta::new(keys.vault_a, false),
            AccountMeta::new(keys.vault_b, false),
            AccountMeta::new_readonly(keys.mint_a, false),
            AccountMeta::new_readonly(keys.mint_b, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
    )
}

fn submit_create(
    harness: &mut Harness,
    keys: &CreateKeys,
    request: &CreateRequest,
) -> ProgramResult {
    let instruction = create_instruction(harness, keys, request);
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn commit_curve_instruction(
    harness: &Harness,
    keys: &CreateKeys,
    curve: [CurveBand; 3],
    authority: Pubkey,
    with_vaults: bool,
) -> SolanaInstruction {
    let request = CommitCurveRequest {
        curve: curve.map(pod::CurveBand),
    };
    let mut body = [0u8; COMMIT_CURVE_REQUEST_LEN];
    encode_commit_curve_request(&request, &mut body).expect("encode commit curve");
    let mut data = Vec::with_capacity(1 + COMMIT_CURVE_REQUEST_LEN);
    data.push(Instruction::CommitCurve.as_u8());
    data.extend_from_slice(&body);
    let mut accounts = vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
    ];
    if with_vaults {
        accounts.push(AccountMeta::new_readonly(keys.vault_a, false));
        accounts.push(AccountMeta::new_readonly(keys.vault_b, false));
    }
    SolanaInstruction::new_with_bytes(harness.program_id(), &data, accounts)
}

fn commit_oracle_instruction(
    harness: &Harness,
    keys: &CreateKeys,
    oracle: [OracleBand; 3],
    authority: Pubkey,
    with_vaults: bool,
) -> SolanaInstruction {
    let request = CommitOracleRequest {
        oracle: oracle.map(pod::OracleBand),
    };
    let mut body = [0u8; COMMIT_ORACLE_REQUEST_LEN];
    encode_commit_oracle_request(&request, &mut body).expect("encode commit oracle");
    let mut data = Vec::with_capacity(1 + COMMIT_ORACLE_REQUEST_LEN);
    data.push(Instruction::CommitOracle.as_u8());
    data.extend_from_slice(&body);
    let mut accounts = vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
    ];
    if with_vaults {
        accounts.push(AccountMeta::new_readonly(keys.vault_a, false));
        accounts.push(AccountMeta::new_readonly(keys.vault_b, false));
    }
    SolanaInstruction::new_with_bytes(harness.program_id(), &data, accounts)
}

fn submit_commit_curve(
    harness: &mut Harness,
    keys: &CreateKeys,
    curve: [CurveBand; 3],
    with_vaults: bool,
) -> ProgramResult {
    let instruction = commit_curve_instruction(harness, keys, curve, keys.fallback, with_vaults);
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn submit_commit_oracle(
    harness: &mut Harness,
    keys: &CreateKeys,
    oracle: [OracleBand; 3],
    with_vaults: bool,
) -> ProgramResult {
    let instruction = commit_oracle_instruction(harness, keys, oracle, keys.fallback, with_vaults);
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn pool_bytes<'a>(harness: &'a Harness, pool: &Pubkey) -> &'a [u8] {
    &harness.account(pool).expect("pool account").data
}

fn read_u64(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(data[offset..offset + 8].try_into().expect("u64 field"))
}

fn read_i64(data: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(data[offset..offset + 8].try_into().expect("i64 field"))
}

fn read_i128(data: &[u8], offset: usize) -> i128 {
    i128::from_le_bytes(data[offset..offset + 16].try_into().expect("i128 field"))
}

fn stored_curve_low(data: &[u8], index: usize) -> i64 {
    read_i64(
        data,
        CURVE_OFFSET + index * CURVE_BAND_LEN + offset_of!(CurveBand, low_edge),
    )
}

fn stored_curve_high(data: &[u8], index: usize) -> i64 {
    read_i64(
        data,
        CURVE_OFFSET + index * CURVE_BAND_LEN + offset_of!(CurveBand, high_edge),
    )
}

fn stored_curve_mode(data: &[u8], index: usize) -> u8 {
    data[CURVE_OFFSET + index * CURVE_BAND_LEN + offset_of!(CurveBand, mode)]
}

fn stored_oracle_coefficient(data: &[u8], index: usize) -> i128 {
    read_i128(
        data,
        ORACLE_OFFSET + index * ORACLE_BAND_LEN + offset_of!(OracleBand, coefficient),
    )
}

fn stored_oracle_addition(data: &[u8], index: usize) -> i128 {
    read_i128(
        data,
        ORACLE_OFFSET + index * ORACLE_BAND_LEN + offset_of!(OracleBand, addition),
    )
}

fn stored_oracle_low(data: &[u8], index: usize) -> u64 {
    read_u64(
        data,
        ORACLE_OFFSET + index * ORACLE_BAND_LEN + offset_of!(OracleBand, low_bound),
    )
}

#[test]
fn commit_curve_replaces_bands() {
    let (mut harness, keys) = load_created_pool();
    let next = replacement_curve(1);
    let result = submit_commit_curve(&mut harness, &keys, next, false);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(stored_curve_low(data, 0), next[0].low_edge);
    assert_eq!(stored_curve_high(data, 2), next[2].high_edge);
    assert_eq!(stored_curve_mode(data, 1), 1);
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::Created.as_u64());
}

#[test]
fn commit_curve_runs_check() {
    let (mut harness, keys) = load_created_pool();
    let next = replacement_curve(2);
    let result = submit_commit_curve(&mut harness, &keys, next, true);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(stored_curve_mode(data, 0), 2);
    assert_eq!(stored_curve_low(data, 0), next[0].low_edge);
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::Created.as_u64());
}

#[test]
fn commit_curve_mode2_without_vaults_fails() {
    let (mut harness, keys) = load_created_pool();
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let result = submit_commit_curve(&mut harness, &keys, replacement_curve(2), false);
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

#[test]
fn commit_oracle_forward_pair() {
    let (mut harness, keys) = load_created_pool();
    let mut next = valid_oracle();
    next[0].coefficient = Fp48::new(2 * FP48_ONE);
    next[1].addition = Fp48::new(FP48_ONE);
    let result = submit_commit_oracle(&mut harness, &keys, next, false);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(stored_oracle_coefficient(data, 0), 2 * FP48_ONE);
    assert_eq!(stored_oracle_addition(data, 1), FP48_ONE);
    assert_eq!(stored_oracle_low(data, 0), next[0].low_bound);
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::Created.as_u64());
}

#[test]
fn commit_oracle_backward_rechecks_curve() {
    let (mut harness, keys) = load_created_pool();
    let mode2 = submit_commit_curve(&mut harness, &keys, valid_curve(2), true);
    assert_eq!(mode2, ProgramResult::Success);

    let mut backward = valid_oracle();
    backward[0].coefficient = Fp48::new(FP48_ONE / 2);
    let without_vaults = submit_commit_oracle(&mut harness, &keys, backward, false);
    assert_ne!(without_vaults, ProgramResult::Success);
    assert_eq!(
        stored_oracle_coefficient(pool_bytes(&harness, &keys.pool), 0),
        FP48_ONE
    );

    let with_vaults = submit_commit_oracle(&mut harness, &keys, backward, true);
    assert_eq!(with_vaults, ProgramResult::Success);
    assert_eq!(
        stored_oracle_coefficient(pool_bytes(&harness, &keys.pool), 0),
        FP48_ONE / 2
    );
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), PHASE_OFFSET),
        PoolPhase::Created.as_u64()
    );
}

#[test]
fn commit_oracle_rejects_bound_change() {
    let (mut harness, keys) = load_created_pool();
    let mut next = valid_oracle();
    next[0].high_bound = 999_999;
    next[1].low_bound = 999_999;
    let result = submit_commit_oracle(&mut harness, &keys, next, false);
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(
        stored_oracle_low(pool_bytes(&harness, &keys.pool), 1),
        1_000_000
    );
}

#[test]
fn commit_rejects_wrong_authority() {
    let (mut harness, keys) = load_created_pool();
    let stranger = Pubkey::new_unique();
    fund_authority(&mut harness, stranger);
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let instruction =
        commit_curve_instruction(&harness, &keys, replacement_curve(1), stranger, false);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}
