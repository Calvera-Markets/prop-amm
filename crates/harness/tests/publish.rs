//! Local SVM acceptance tests for publish price and clear quote sequence.

use std::path::PathBuf;

use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, record_measurement,
    uninitialized_fixture, CuReport, Harness, HarnessConfig, ProgramResult, PUBLISH_AT_LIVE_QUOTES,
    PUBLISH_BELOW_LIVE_QUOTES,
};
use program::{
    encode_create_request, encode_publish_request,
    offsets::{
        INVENTORY_MARK_OFFSET, LATE_SCALE_OFFSET, LIVE_PRICE_OFFSET, LIVE_SLOT_OFFSET,
        MAX_AGE_OFFSET, PUBLISHED_PRICE_OFFSET, QUOTE_SEQUENCE_OFFSET, QUOTE_SLOT_OFFSET,
        SCALE_COEFFICIENT_OFFSET,
    },
    pod, Address, CreateRequest, Landing, PublishRequest, ADMIN_KEY, CREATE_REQUEST_LEN,
    LANDING_LIVE, LANDING_SETUP, PUBLISH_REQUEST_LEN,
};
use propamm_core::{
    CurveBand, DivisorPair, Fp48, Instruction, LadderPair, OracleBand, FP48_ONE, POOL_SEED,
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

struct PoolKeys {
    admin: Pubkey,
    fallback: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    pool: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
}

fn fixture_pubkey(tag: u8) -> Pubkey {
    let mut bytes = [0u8; 32];
    bytes[0] = tag;
    Pubkey::new_from_array(bytes)
}

fn derive_keys(program_id: Pubkey) -> PoolKeys {
    derive_pool_keys(
        program_id,
        Pubkey::new_unique(),
        Pubkey::new_unique(),
        Pubkey::new_unique(),
    )
}

fn derive_pool_keys(
    program_id: Pubkey,
    fallback: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
) -> PoolKeys {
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
    PoolKeys {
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

fn valid_create_request(keys: &PoolKeys, landing: Landing) -> CreateRequest {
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

fn publish_request(sequence: u64, deadline: u64) -> PublishRequest {
    PublishRequest {
        price: pod::Fp48(Fp48::new(5 * FP48_ONE)),
        inventory_mark: 2_000,
        sequence,
        max_age: 40,
        deadline,
        scale_coefficient: 11,
        late_scale: 13,
    }
}

fn address_from_pubkey(key: Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn load_created_pool(live: bool) -> (Harness, PoolKeys) {
    let program_id = Pubkey::new_unique();
    load_created_pool_with(live, program_id, derive_keys(program_id))
}

fn load_created_pool_with(live: bool, program_id: Pubkey, keys: PoolKeys) -> (Harness, PoolKeys) {
    let mut harness = Harness::load(config(program_id)).expect("harness loads the program ELF");
    fund_create_accounts(&mut harness, &keys, live);
    let request = valid_create_request(&keys, if live { Landing::Live } else { Landing::Setup });
    let result = submit_create(&mut harness, &keys, &request, live);
    assert_eq!(result, ProgramResult::Success);
    fund_authority(&mut harness, keys.fallback);
    (harness, keys)
}

fn fund_create_accounts(harness: &mut Harness, keys: &PoolKeys, live: bool) {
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

fn fund_authority(harness: &mut Harness, authority: Pubkey) {
    harness.fund(
        &harness::AccountFixture::new(authority, system_program::id(), 1_000_000, Vec::new())
            .with_signer(true),
    );
}

fn create_instruction(
    harness: &Harness,
    keys: &PoolKeys,
    request: &CreateRequest,
    live: bool,
) -> SolanaInstruction {
    let mut body = [0u8; CREATE_REQUEST_LEN];
    encode_create_request(request, &mut body).expect("encode create request");
    let mut data = Vec::with_capacity(1 + CREATE_REQUEST_LEN);
    data.push(Instruction::CreatePool.as_u8());
    data.extend_from_slice(&body);

    let mut accounts = vec![
        AccountMeta::new(keys.admin, true),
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
    keys: &PoolKeys,
    request: &CreateRequest,
    live: bool,
) -> ProgramResult {
    let instruction = create_instruction(harness, keys, request, live);
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn publish_instruction(
    harness: &Harness,
    keys: &PoolKeys,
    request: &PublishRequest,
    authority: Pubkey,
) -> SolanaInstruction {
    let mut body = [0u8; PUBLISH_REQUEST_LEN];
    encode_publish_request(request, &mut body).expect("encode publish request");
    let mut data = Vec::with_capacity(1 + PUBLISH_REQUEST_LEN);
    data.push(Instruction::PublishPrice.as_u8());
    data.extend_from_slice(&body);
    SolanaInstruction::new_with_bytes(
        harness.program_id(),
        &data,
        vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(keys.pool, false),
            AccountMeta::new_readonly(sysvar::clock::id(), false),
        ],
    )
}

fn submit_publish(
    harness: &mut Harness,
    keys: &PoolKeys,
    request: &PublishRequest,
) -> ProgramResult {
    let instruction = publish_instruction(harness, keys, request, keys.fallback);
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn clear_instruction(harness: &Harness, keys: &PoolKeys, authority: Pubkey) -> SolanaInstruction {
    SolanaInstruction::new_with_bytes(
        harness.program_id(),
        &[Instruction::ClearQuoteSequence.as_u8()],
        vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(keys.pool, false),
        ],
    )
}

fn submit_clear(harness: &mut Harness, keys: &PoolKeys) -> ProgramResult {
    let instruction = clear_instruction(harness, keys, keys.fallback);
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

fn deadline_at_clock(harness: &Harness) -> u64 {
    harness.clock().slot
}

#[test]
fn publish_below_live_stores_setup_quote() {
    let (mut harness, keys) = load_created_pool(false);
    let request = publish_request(5, deadline_at_clock(&harness));
    let result = submit_publish(&mut harness, &keys, &request);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_i128(data, PUBLISHED_PRICE_OFFSET), 5 * FP48_ONE);
    assert_eq!(read_u64(data, INVENTORY_MARK_OFFSET), 2_000);
    assert_eq!(read_u64(data, QUOTE_SEQUENCE_OFFSET), 5);
    assert_eq!(read_u64(data, MAX_AGE_OFFSET), 40);
    assert_eq!(read_u64(data, QUOTE_SLOT_OFFSET), harness.clock().slot);
    assert_eq!(read_i64(data, SCALE_COEFFICIENT_OFFSET), 11);
    assert_eq!(read_i64(data, LATE_SCALE_OFFSET), 13);
}

#[test]
fn publish_later_requires_higher_sequence() {
    let (mut harness, keys) = load_created_pool(false);
    let first = publish_request(5, deadline_at_clock(&harness));
    assert_eq!(
        submit_publish(&mut harness, &keys, &first),
        ProgramResult::Success
    );

    let stale = publish_request(5, deadline_at_clock(&harness));
    assert_ne!(
        submit_publish(&mut harness, &keys, &stale),
        ProgramResult::Success
    );
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), QUOTE_SEQUENCE_OFFSET),
        5
    );

    let later = publish_request(6, deadline_at_clock(&harness));
    assert_eq!(
        submit_publish(&mut harness, &keys, &later),
        ProgramResult::Success
    );
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), QUOTE_SEQUENCE_OFFSET),
        6
    );
}

#[test]
fn clear_sequence_only_below_live() {
    let (mut harness, keys) = load_created_pool(false);
    let request = publish_request(5, deadline_at_clock(&harness));
    assert_eq!(
        submit_publish(&mut harness, &keys, &request),
        ProgramResult::Success
    );
    assert_eq!(submit_clear(&mut harness, &keys), ProgramResult::Success);
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), QUOTE_SEQUENCE_OFFSET),
        0
    );

    let (mut live_harness, live_keys) = load_created_pool(true);
    assert_ne!(
        submit_clear(&mut live_harness, &live_keys),
        ProgramResult::Success
    );
    assert_eq!(
        read_u64(
            pool_bytes(&live_harness, &live_keys.pool),
            QUOTE_SEQUENCE_OFFSET
        ),
        4
    );
}

#[test]
fn publish_after_clear_stores_sequence_above_zero() {
    let (mut harness, keys) = load_created_pool(false);
    let first = publish_request(5, deadline_at_clock(&harness));
    assert_eq!(
        submit_publish(&mut harness, &keys, &first),
        ProgramResult::Success
    );
    assert_eq!(submit_clear(&mut harness, &keys), ProgramResult::Success);

    let after_clear = publish_request(1, deadline_at_clock(&harness));
    assert_eq!(
        submit_publish(&mut harness, &keys, &after_clear),
        ProgramResult::Success
    );
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), QUOTE_SEQUENCE_OFFSET),
        1
    );
}

#[test]
fn publish_at_live_stores_live_quote() {
    let (mut harness, keys) = load_created_pool(true);
    let published_before = read_i128(pool_bytes(&harness, &keys.pool), PUBLISHED_PRICE_OFFSET);
    let request = publish_request(5, deadline_at_clock(&harness));
    let result = submit_publish(&mut harness, &keys, &request);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_i128(data, LIVE_PRICE_OFFSET), 5 * FP48_ONE);
    assert_eq!(read_i128(data, PUBLISHED_PRICE_OFFSET), published_before);
    assert_eq!(read_u64(data, LIVE_SLOT_OFFSET), harness.clock().slot);
    assert_eq!(read_u64(data, QUOTE_SLOT_OFFSET), harness.clock().slot);
    assert_eq!(read_u64(data, QUOTE_SEQUENCE_OFFSET), 5);
    assert_eq!(read_u64(data, MAX_AGE_OFFSET), 40);
    assert_eq!(read_u64(data, INVENTORY_MARK_OFFSET), 2_000);
    assert_eq!(read_i64(data, SCALE_COEFFICIENT_OFFSET), 11);
    assert_eq!(read_i64(data, LATE_SCALE_OFFSET), 13);
}

#[test]
fn publish_rejects_negative_mark() {
    let (mut harness, keys) = load_created_pool(false);
    let mut request = publish_request(5, deadline_at_clock(&harness));
    request.inventory_mark = -1;
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let result = submit_publish(&mut harness, &keys, &request);
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

#[test]
fn publish_rejects_slot_after_deadline() {
    let (mut harness, keys) = load_created_pool(false);
    let slot = harness.clock().slot;
    harness.warp_clock_slot(slot + 10).expect("clock warp");
    let request = publish_request(5, slot + 9);
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let result = submit_publish(&mut harness, &keys, &request);
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

fn measure_publish(live: bool) -> u64 {
    let program_id = fixture_pubkey(1);
    let keys = derive_pool_keys(
        program_id,
        fixture_pubkey(2),
        fixture_pubkey(3),
        fixture_pubkey(4),
    );
    let (mut harness, keys) = load_created_pool_with(live, program_id, keys);
    let request = publish_request(5, deadline_at_clock(&harness));
    let instruction = publish_instruction(&harness, &keys, &request, keys.fallback);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission");
    assert_eq!(result.program_result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    if live {
        assert_eq!(read_i128(data, LIVE_PRICE_OFFSET), 5 * FP48_ONE);
    } else {
        assert_eq!(read_i128(data, PUBLISHED_PRICE_OFFSET), 5 * FP48_ONE);
    }
    result.compute_units_consumed
}

#[test]
fn cu_publish_recorded() {
    let below = measure_publish(false);
    let live = measure_publish(true);
    assert!(
        below > 0,
        "publish below LiveQuotes reported no compute units"
    );
    assert!(live > 0, "publish at LiveQuotes reported no compute units");
    record_measurement(&CuReport::measured(below, &PUBLISH_BELOW_LIVE_QUOTES))
        .expect("publish below LiveQuotes is within its compute-unit budget");
    record_measurement(&CuReport::measured(live, &PUBLISH_AT_LIVE_QUOTES))
        .expect("publish at LiveQuotes is within its compute-unit budget");
}

#[test]
fn publish_rejects_wrong_authority() {
    let (mut harness, keys) = load_created_pool(false);
    let stranger = Pubkey::new_unique();
    fund_authority(&mut harness, stranger);
    let request = publish_request(5, deadline_at_clock(&harness));
    let instruction = publish_instruction(&harness, &keys, &request, stranger);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(
        read_u64(pool_bytes(&harness, &keys.pool), QUOTE_SEQUENCE_OFFSET),
        4
    );
}
