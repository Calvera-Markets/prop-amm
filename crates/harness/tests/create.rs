//! Local SVM acceptance tests for create pool in both landing forms.

use std::path::PathBuf;

use core::mem::{offset_of, size_of};

use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, uninitialized_fixture, Harness,
    HarnessConfig, ProgramResult, POOL_ACCOUNT_LEN,
};
use program::{
    encode_create_request,
    offsets::{AUTHORITY_OFFSET, CURVE_OFFSET, LIVE_SLOT_OFFSET, ORACLE_OFFSET, QUOTE_SLOT_OFFSET},
    pod, Address, CreateRequest, Landing, ADMIN_KEY, CREATE_REQUEST_LEN, LANDING_LIVE,
    LANDING_SETUP,
};
use propamm_core::{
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

fn curve_band(low: i64, high: i64) -> CurveBand {
    CurveBand {
        coefficient: Fp48::new(FP48_ONE),
        low_edge: low,
        high_edge: high,
        mode: 1,
        _pad: [0; 7],
    }
}

fn valid_curve() -> [CurveBand; 3] {
    [
        curve_band(-2_000_000, -1),
        curve_band(0, 1_000_000),
        curve_band(1_000_001, 2_000_000),
    ]
}

fn valid_oracle() -> [OracleBand; 3] {
    [
        OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 1_000_000,
            mode: 1,
            _pad: [0; 7],
        },
        OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 1_000_000,
            high_bound: 2_000_000,
            mode: 1,
            _pad: [0; 7],
        },
        OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 2_000_000,
            high_bound: 3_000_000,
            mode: 1,
            _pad: [0; 7],
        },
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

fn valid_request(keys: &CreateKeys, landing: Landing) -> CreateRequest {
    CreateRequest {
        landing: match landing {
            Landing::Setup => LANDING_SETUP,
            Landing::Live => LANDING_LIVE,
        },
        _pad_header: [0; 7],
        fallback: pod::Address(address_from_pubkey(keys.fallback)),
        mint_a: pod::Address(address_from_pubkey(keys.mint_a)),
        mint_b: pod::Address(address_from_pubkey(keys.mint_b)),
        inventory_mark: 1_000,
        published_price: pod::Fp48(Fp48::new(2 * FP48_ONE)),
        live_price: pod::Fp48(Fp48::new(3 * FP48_ONE)),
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
        curve: valid_curve().map(pod::CurveBand),
        oracle: valid_oracle().map(pod::OracleBand),
        ladder: valid_ladder().map(pod::LadderPair),
        curve_threshold: 0,
    }
}

fn address_from_pubkey(key: Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn load_and_fund(live: bool) -> (Harness, CreateKeys) {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(config(program_id)).expect("harness loads the program ELF");
    let keys = derive_keys(program_id);
    fund_create_accounts(&mut harness, &keys, live);
    (harness, keys)
}

fn fund_create_accounts(harness: &mut Harness, keys: &CreateKeys, live: bool) {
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
    if live {
        let clock = harness.clock_sysvar_fixture().expect("clock fixture");
        harness.fund(&clock);
    }
}

fn create_instruction(
    harness: &Harness,
    keys: &CreateKeys,
    request: &CreateRequest,
    admin: Pubkey,
    live: bool,
) -> SolanaInstruction {
    let mut body = [0u8; CREATE_REQUEST_LEN];
    encode_create_request(request, &mut body).expect("encode create request");
    let mut data = Vec::with_capacity(1 + CREATE_REQUEST_LEN);
    data.push(Instruction::CreatePool.as_u8());
    data.extend_from_slice(&body);

    let mut accounts = vec![
        AccountMeta::new(admin, true),
        AccountMeta::new(keys.pool, false),
        AccountMeta::new(keys.vault_a, false),
        AccountMeta::new(keys.vault_b, false),
        AccountMeta::new_readonly(keys.mint_a, false),
        AccountMeta::new_readonly(keys.mint_b, false),
        AccountMeta::new_readonly(TOKEN_PROGRAM, false),
        AccountMeta::new_readonly(TOKEN_PROGRAM, false),
        AccountMeta::new_readonly(system_program::id(), false),
    ];
    if live {
        accounts.push(AccountMeta::new_readonly(sysvar::clock::id(), false));
    }
    SolanaInstruction::new_with_bytes(harness.program_id(), &data, accounts)
}

fn submit_create(
    harness: &mut Harness,
    keys: &CreateKeys,
    request: &CreateRequest,
    live: bool,
) -> ProgramResult {
    let instruction = create_instruction(harness, keys, request, keys.admin, live);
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

fn read_address(data: &[u8], offset: usize) -> Pubkey {
    Pubkey::new_from_array(data[offset..offset + 32].try_into().expect("address field"))
}

#[test]
fn create_setup_form_lands_created() {
    let (mut harness, keys) = load_and_fund(false);
    let request = valid_request(&keys, Landing::Setup);
    let result = submit_create(&mut harness, &keys, &request, false);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(data.len(), POOL_ACCOUNT_LEN);
    assert_eq!(data[0], propamm_core::AccountDiscriminator::Pool.as_u8());
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::Created.as_u64());
}

#[test]
fn create_live_form_lands_live_quotes() {
    let (mut harness, keys) = load_and_fund(true);
    let request = valid_request(&keys, Landing::Live);
    let result = submit_create(&mut harness, &keys, &request, true);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::LiveQuotes.as_u64());
}

#[test]
fn create_stores_fallback_as_authority() {
    let (mut harness, keys) = load_and_fund(false);
    let request = valid_request(&keys, Landing::Setup);
    let result = submit_create(&mut harness, &keys, &request, false);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_address(data, AUTHORITY_OFFSET), keys.fallback);
}

#[test]
fn create_live_form_sets_both_slots_from_clock() {
    let (mut harness, keys) = load_and_fund(true);
    let target = harness.clock().slot + 250;
    harness.warp_clock_slot(target).expect("clock warp");
    let request = valid_request(&keys, Landing::Live);
    let result = submit_create(&mut harness, &keys, &request, true);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_u64(data, LIVE_SLOT_OFFSET), target);
    assert_eq!(read_u64(data, QUOTE_SLOT_OFFSET), target);
}

#[test]
fn create_stores_curve_and_oracle() {
    let (mut harness, keys) = load_and_fund(false);
    let request = valid_request(&keys, Landing::Setup);
    let result = submit_create(&mut harness, &keys, &request, false);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    let curve_low = CURVE_OFFSET + offset_of!(CurveBand, low_edge);
    let curve_high = CURVE_OFFSET + offset_of!(CurveBand, high_edge);
    let oracle_low = ORACLE_OFFSET + offset_of!(OracleBand, low_bound);
    let oracle_high = ORACLE_OFFSET + offset_of!(OracleBand, high_bound);
    assert_eq!(
        i64::from_le_bytes(
            data[curve_low..curve_low + size_of::<i64>()]
                .try_into()
                .expect("low")
        ),
        request.curve[0].low_edge
    );
    assert_eq!(
        i64::from_le_bytes(
            data[curve_high..curve_high + size_of::<i64>()]
                .try_into()
                .expect("high")
        ),
        request.curve[0].high_edge
    );
    assert_eq!(
        u64::from_le_bytes(
            data[oracle_low..oracle_low + size_of::<u64>()]
                .try_into()
                .expect("oracle low")
        ),
        request.oracle[0].low_bound
    );
    assert_eq!(
        u64::from_le_bytes(
            data[oracle_high..oracle_high + size_of::<u64>()]
                .try_into()
                .expect("oracle high")
        ),
        request.oracle[0].high_bound
    );
}

#[test]
fn create_rejects_negative_mark() {
    let (mut harness, keys) = load_and_fund(false);
    let mut request = valid_request(&keys, Landing::Setup);
    request.inventory_mark = -1;
    let result = submit_create(&mut harness, &keys, &request, false);
    assert_ne!(result, ProgramResult::Success);
}

#[test]
fn create_rejects_asymmetric_curve() {
    let (mut harness, keys) = load_and_fund(false);
    let mut request = valid_request(&keys, Landing::Setup);
    request.curve[2].high_edge = 1_999_999;
    let result = submit_create(&mut harness, &keys, &request, false);
    assert_ne!(result, ProgramResult::Success);
}

#[test]
fn create_rejects_non_admin() {
    let (mut harness, keys) = load_and_fund(false);
    let request = valid_request(&keys, Landing::Setup);
    let stranger = Pubkey::new_unique();
    harness.fund(
        &harness::AccountFixture::new(stranger, system_program::id(), 10_000_000_000, Vec::new())
            .with_signer(true)
            .with_writable(true),
    );
    let instruction = create_instruction(&harness, &keys, &request, stranger, false);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
}
