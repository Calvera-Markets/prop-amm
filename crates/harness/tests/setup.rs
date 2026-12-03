//! Local SVM acceptance tests for setup writes and the phase machine.

use std::path::PathBuf;

use core::mem::size_of;
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, uninitialized_fixture, Harness,
    HarnessConfig, ProgramResult,
};
use offsets::{
    BASE_ADDEND_OFFSET, DIRECTION_SCALE_0_OFFSET, DIRECTION_SCALE_1_OFFSET, LADDER_OFFSET,
    LATE_SCALE_OFFSET, LIVE_PRICE_OFFSET, LIVE_SLOT_OFFSET, QUOTE_DIVISOR_OFFSET,
    QUOTE_SEQUENCE_OFFSET,
};
use program::{
    encode_advance_to_live_quotes, encode_create_request, encode_set_base_addend,
    encode_set_direction_scales, encode_set_ladder, encode_set_late_scale,
    encode_set_quote_divisor, offsets, pod, Address, AdvanceToLiveQuotesRequest, CreateRequest,
    SetBaseAddendRequest, SetDirectionScalesRequest, SetLadderRequest, SetLateScaleRequest,
    SetQuoteDivisorRequest, ADMIN_KEY, CREATE_REQUEST_LEN, LANDING_SETUP,
};
use propamm_core::{
    constants::LADDER_PAIR_LEN, CurveBand, DivisorPair, Fp48, Instruction, LadderPair, OracleBand,
    PoolPhase, FP48_ONE, PHASE_OFFSET, POOL_SEED,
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
        curve: valid_curve().map(pod::CurveBand),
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
    let accounts = vec![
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
    SolanaInstruction::new_with_bytes(harness.program_id(), &data, accounts)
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

fn setup_accounts(keys: &CreateKeys, authority: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
    ]
}

fn advance_accounts(keys: &CreateKeys, authority: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
        AccountMeta::new_readonly(sysvar::clock::id(), false),
    ]
}

fn submit(
    harness: &mut Harness,
    discriminator: Instruction,
    body: &[u8],
    accounts: Vec<AccountMeta>,
) -> ProgramResult {
    let mut data = Vec::with_capacity(1 + body.len());
    data.push(discriminator.as_u8());
    data.extend_from_slice(body);
    let instruction = SolanaInstruction::new_with_bytes(harness.program_id(), &data, accounts);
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

fn read_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().expect("u16 field"))
}

fn phase_of(harness: &Harness, pool: &Pubkey) -> u64 {
    read_u64(pool_bytes(harness, pool), PHASE_OFFSET)
}

fn set_direction_scales(
    harness: &mut Harness,
    keys: &CreateKeys,
    authority: Pubkey,
    scale_0: i64,
    scale_1: i64,
) -> ProgramResult {
    let request = SetDirectionScalesRequest {
        direction_scale_0: scale_0,
        direction_scale_1: scale_1,
    };
    let mut body = [0u8; size_of::<SetDirectionScalesRequest>()];
    encode_set_direction_scales(&request, &mut body).expect("encode direction scales");
    submit(
        harness,
        Instruction::SetDirectionScales,
        &body,
        setup_accounts(keys, authority),
    )
}

fn advance(
    harness: &mut Harness,
    keys: &CreateKeys,
    authority: Pubkey,
    live_price: Fp48,
    quote_sequence: u64,
) -> ProgramResult {
    let request = AdvanceToLiveQuotesRequest {
        live_price: pod::Fp48(live_price),
        quote_sequence,
    };
    let mut body = [0u8; size_of::<AdvanceToLiveQuotesRequest>()];
    encode_advance_to_live_quotes(&request, &mut body).expect("encode advance");
    submit(
        harness,
        Instruction::AdvanceToLiveQuotes,
        &body,
        advance_accounts(keys, authority),
    )
}

#[test]
fn set_direction_scales_created_to_direction_scales_set() {
    let (mut harness, keys) = load_created_pool();
    assert_eq!(phase_of(&harness, &keys.pool), PoolPhase::Created.as_u64());
    let result = set_direction_scales(&mut harness, &keys, keys.fallback, 11, 12);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(
        read_u64(data, PHASE_OFFSET),
        PoolPhase::DirectionScalesSet.as_u64()
    );
    assert_eq!(read_i64(data, DIRECTION_SCALE_0_OFFSET), 11);
    assert_eq!(read_i64(data, DIRECTION_SCALE_1_OFFSET), 12);
}

#[test]
fn advance_direction_scales_set_to_live_quotes() {
    let (mut harness, keys) = load_created_pool();
    let result = set_direction_scales(&mut harness, &keys, keys.fallback, 11, 12);
    assert_eq!(result, ProgramResult::Success);
    let live_price = Fp48::new(3 * FP48_ONE);
    let result = advance(&mut harness, &keys, keys.fallback, live_price, 21);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_u64(data, PHASE_OFFSET), PoolPhase::LiveQuotes.as_u64());
    assert_eq!(read_i128(data, LIVE_PRICE_OFFSET), live_price.raw());
    assert_eq!(read_u64(data, QUOTE_SEQUENCE_OFFSET), 21);
    assert_eq!(read_u64(data, LIVE_SLOT_OFFSET), 0);
}

#[test]
fn advance_cannot_repeat() {
    let (mut harness, keys) = load_created_pool();
    assert_eq!(
        set_direction_scales(&mut harness, &keys, keys.fallback, 11, 12),
        ProgramResult::Success
    );
    assert_eq!(
        advance(
            &mut harness,
            &keys,
            keys.fallback,
            Fp48::new(3 * FP48_ONE),
            21
        ),
        ProgramResult::Success
    );
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let result = advance(
        &mut harness,
        &keys,
        keys.fallback,
        Fp48::new(4 * FP48_ONE),
        22,
    );
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

#[test]
fn setup_writes_leave_phase() {
    let (mut harness, keys) = load_created_pool();
    let phase_before = phase_of(&harness, &keys.pool);

    let mut body = [0u8; size_of::<SetBaseAddendRequest>()];
    encode_set_base_addend(&SetBaseAddendRequest { value: 0x1_00ab }, &mut body)
        .expect("encode base addend");
    assert_eq!(
        submit(
            &mut harness,
            Instruction::SetBaseAddend,
            &body,
            setup_accounts(&keys, keys.fallback),
        ),
        ProgramResult::Success
    );

    let mut ladder = valid_ladder();
    ladder[9] = LadderPair {
        key: 50_000,
        value: 20,
    };
    let mut body = [0u8; size_of::<SetLadderRequest>()];
    encode_set_ladder(
        &SetLadderRequest {
            ladder: ladder.map(pod::LadderPair),
        },
        &mut body,
    )
    .expect("encode ladder");
    assert_eq!(
        submit(
            &mut harness,
            Instruction::SetLadder,
            &body,
            setup_accounts(&keys, keys.fallback),
        ),
        ProgramResult::Success
    );

    let mut body = [0u8; size_of::<SetLateScaleRequest>()];
    encode_set_late_scale(&SetLateScaleRequest { late_scale: 44 }, &mut body)
        .expect("encode late scale");
    assert_eq!(
        submit(
            &mut harness,
            Instruction::SetLateScale,
            &body,
            setup_accounts(&keys, keys.fallback),
        ),
        ProgramResult::Success
    );

    let mut body = [0u8; size_of::<SetQuoteDivisorRequest>()];
    encode_set_quote_divisor(
        &SetQuoteDivisorRequest {
            quote_divisor: 0x0000_0002_0000_0009,
        },
        &mut body,
    )
    .expect("encode quote divisor");
    assert_eq!(
        submit(
            &mut harness,
            Instruction::SetQuoteDivisor,
            &body,
            setup_accounts(&keys, keys.fallback),
        ),
        ProgramResult::Success
    );

    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(read_u64(data, PHASE_OFFSET), phase_before);
    assert_eq!(read_u16(data, BASE_ADDEND_OFFSET), 0x00ab);
    assert_eq!(read_u64(data, LADDER_OFFSET + 9 * LADDER_PAIR_LEN), 50_000);
    assert_eq!(read_i64(data, LATE_SCALE_OFFSET), 44);
    assert_eq!(read_u64(data, QUOTE_DIVISOR_OFFSET), 0x0000_0002_0000_0009);
}

#[test]
fn direction_scales_rewrite_from_direction_scales_set() {
    let (mut harness, keys) = load_created_pool();
    assert_eq!(
        set_direction_scales(&mut harness, &keys, keys.fallback, 11, 12),
        ProgramResult::Success
    );
    assert_eq!(
        phase_of(&harness, &keys.pool),
        PoolPhase::DirectionScalesSet.as_u64()
    );
    let result = set_direction_scales(&mut harness, &keys, keys.fallback, 31, 32);
    assert_eq!(result, ProgramResult::Success);
    let data = pool_bytes(&harness, &keys.pool);
    assert_eq!(
        read_u64(data, PHASE_OFFSET),
        PoolPhase::DirectionScalesSet.as_u64()
    );
    assert_eq!(read_i64(data, DIRECTION_SCALE_0_OFFSET), 31);
    assert_eq!(read_i64(data, DIRECTION_SCALE_1_OFFSET), 32);
}

#[test]
fn setup_write_rejects_wrong_authority() {
    let (mut harness, keys) = load_created_pool();
    let stranger = Pubkey::new_unique();
    fund_authority(&mut harness, stranger);
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let mut body = [0u8; size_of::<SetBaseAddendRequest>()];
    encode_set_base_addend(&SetBaseAddendRequest { value: 9 }, &mut body)
        .expect("encode base addend");
    let result = submit(
        &mut harness,
        Instruction::SetBaseAddend,
        &body,
        setup_accounts(&keys, stranger),
    );
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

#[test]
fn ladder_write_rejects_repeated_key() {
    let (mut harness, keys) = load_created_pool();
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let mut ladder = valid_ladder();
    ladder[1].key = ladder[0].key;
    let mut body = [0u8; size_of::<SetLadderRequest>()];
    encode_set_ladder(
        &SetLadderRequest {
            ladder: ladder.map(pod::LadderPair),
        },
        &mut body,
    )
    .expect("encode ladder");
    let result = submit(
        &mut harness,
        Instruction::SetLadder,
        &body,
        setup_accounts(&keys, keys.fallback),
    );
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}

#[test]
fn advance_rejects_created() {
    let (mut harness, keys) = load_created_pool();
    let before = pool_bytes(&harness, &keys.pool).to_vec();
    let result = advance(
        &mut harness,
        &keys,
        keys.fallback,
        Fp48::new(3 * FP48_ONE),
        21,
    );
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(pool_bytes(&harness, &keys.pool), before.as_slice());
}
