//! Local SVM acceptance tests for withdraw, deposit, and the inventory mark.

use std::path::PathBuf;

use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, uninitialized_fixture, vault_fixture,
    AccountFixture, Harness, HarnessConfig, ProgramResult, POOL_ACCOUNT_LEN, TOKEN_ACCOUNT_LEN,
};
use program::{
    encode_create_request, encode_deposit_request, encode_withdraw_request,
    offsets::INVENTORY_MARK_OFFSET, pod, Address, CreateRequest, DepositRequest, WithdrawRequest,
    ADMIN_KEY, CREATE_REQUEST_LEN, DEPOSIT_REQUEST_LEN, LANDING_SETUP, WITHDRAW_REQUEST_LEN,
};
use propamm_core::{
    CurveBand, DivisorPair, Fp48, Instruction, LadderPair, OracleBand, FP48_ONE, POOL_SEED,
    TOKEN_ACCOUNT_AMOUNT_OFFSET,
};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, native_loader, system_program, sysvar};

const TOKEN_PROGRAM: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

const VAULT_A_START: u64 = 1_000_000;
const VAULT_B_START: u64 = 2_000_000;
const DEST_START: u64 = 10;
const SOURCE_START: u64 = 500_000;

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
    other_mint: Pubkey,
    pool: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
    dest_a: Pubkey,
    dest_b: Pubkey,
    dest_wrong_mint: Pubkey,
    source: Pubkey,
}

fn derive_keys(program_id: Pubkey) -> PoolKeys {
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
    PoolKeys {
        admin: Pubkey::new_from_array(*ADMIN_KEY.as_array()),
        fallback,
        mint_a,
        mint_b,
        other_mint: Pubkey::new_unique(),
        pool,
        vault_a,
        vault_b,
        dest_a: Pubkey::new_unique(),
        dest_b: Pubkey::new_unique(),
        dest_wrong_mint: Pubkey::new_unique(),
        source: Pubkey::new_unique(),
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

fn valid_create_request(keys: &PoolKeys) -> CreateRequest {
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

fn load_created_pool() -> (Harness, PoolKeys) {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(config(program_id)).expect("harness loads the program ELF");
    let keys = derive_keys(program_id);
    fund_create_accounts(&mut harness, &keys);
    let request = valid_create_request(&keys);
    let result = submit_create(&mut harness, &keys, &request);
    assert_eq!(result, ProgramResult::Success);
    fund_inventory_accounts(&mut harness, &keys);
    (harness, keys)
}

fn fund_create_accounts(harness: &mut Harness, keys: &PoolKeys) {
    let mint_lamports = harness.rent_exempt_lamports(harness::MINT_ACCOUNT_LEN);
    harness.fund(
        &AccountFixture::new(keys.admin, system_program::id(), 10_000_000_000, Vec::new())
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
    harness.fund(&mint_fixture(
        keys.other_mint,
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

fn fund_inventory_accounts(harness: &mut Harness, keys: &PoolKeys) {
    let token_lamports = harness.rent_exempt_lamports(TOKEN_ACCOUNT_LEN);
    set_token_amount(harness, keys.vault_a, VAULT_A_START);
    set_token_amount(harness, keys.vault_b, VAULT_B_START);
    harness.fund(
        &AccountFixture::new(
            keys.fallback,
            system_program::id(),
            10_000_000_000,
            Vec::new(),
        )
        .with_signer(true),
    );
    harness.fund(&vault_fixture(
        keys.dest_a,
        TOKEN_PROGRAM,
        keys.mint_a,
        keys.fallback,
        DEST_START,
        token_lamports,
    ));
    harness.fund(&vault_fixture(
        keys.dest_b,
        TOKEN_PROGRAM,
        keys.mint_b,
        keys.fallback,
        DEST_START,
        token_lamports,
    ));
    harness.fund(&vault_fixture(
        keys.dest_wrong_mint,
        TOKEN_PROGRAM,
        keys.other_mint,
        keys.fallback,
        DEST_START,
        token_lamports,
    ));
    harness.fund(&vault_fixture(
        keys.source,
        TOKEN_PROGRAM,
        keys.mint_a,
        keys.fallback,
        SOURCE_START,
        token_lamports,
    ));
}

fn set_token_amount(harness: &mut Harness, address: Pubkey, amount: u64) {
    let account = harness.account(&address).expect("token account").clone();
    let mut data = account.data;
    data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]
        .copy_from_slice(&amount.to_le_bytes());
    harness.fund(
        &AccountFixture::new(address, account.owner, account.lamports, data).with_writable(true),
    );
}

fn submit_create(harness: &mut Harness, keys: &PoolKeys, request: &CreateRequest) -> ProgramResult {
    let mut body = [0u8; CREATE_REQUEST_LEN];
    encode_create_request(request, &mut body).expect("encode create request");
    let mut data = Vec::with_capacity(1 + CREATE_REQUEST_LEN);
    data.push(Instruction::CreatePool.as_u8());
    data.extend_from_slice(&body);
    let instruction = SolanaInstruction::new_with_bytes(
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
    );
    harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result
}

fn withdraw_instruction(
    harness: &Harness,
    keys: &PoolKeys,
    request: &WithdrawRequest,
    dest_a: Pubkey,
    authority: Pubkey,
) -> SolanaInstruction {
    let mut body = [0u8; WITHDRAW_REQUEST_LEN];
    encode_withdraw_request(request, &mut body).expect("encode withdraw request");
    let mut data = Vec::with_capacity(1 + WITHDRAW_REQUEST_LEN);
    data.push(Instruction::Withdraw.as_u8());
    data.extend_from_slice(&body);
    SolanaInstruction::new_with_bytes(
        harness.program_id(),
        &data,
        vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(keys.pool, false),
            AccountMeta::new(keys.vault_a, false),
            AccountMeta::new(keys.vault_b, false),
            AccountMeta::new(dest_a, false),
            AccountMeta::new(keys.dest_b, false),
            AccountMeta::new_readonly(keys.mint_a, false),
            AccountMeta::new_readonly(keys.mint_b, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
        ],
    )
}

fn deposit_instruction(
    harness: &Harness,
    keys: &PoolKeys,
    request: &DepositRequest,
    vault: Pubkey,
    source: Pubkey,
    mint: Pubkey,
) -> SolanaInstruction {
    let mut body = [0u8; DEPOSIT_REQUEST_LEN];
    encode_deposit_request(request, &mut body).expect("encode deposit request");
    let mut data = Vec::with_capacity(1 + DEPOSIT_REQUEST_LEN);
    data.push(Instruction::Deposit.as_u8());
    data.extend_from_slice(&body);
    SolanaInstruction::new_with_bytes(
        harness.program_id(),
        &data,
        vec![
            AccountMeta::new_readonly(keys.fallback, true),
            AccountMeta::new(keys.pool, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(source, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
        ],
    )
}

fn token_amount(harness: &Harness, address: &Pubkey) -> u64 {
    let data = &harness.account(address).expect("token account").data;
    u64::from_le_bytes(
        data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]
            .try_into()
            .expect("token amount"),
    )
}

fn inventory_mark(harness: &Harness, pool: &Pubkey) -> u64 {
    let data = &harness.account(pool).expect("pool account").data;
    assert_eq!(data.len(), POOL_ACCOUNT_LEN);
    u64::from_le_bytes(
        data[INVENTORY_MARK_OFFSET..INVENTORY_MARK_OFFSET + 8]
            .try_into()
            .expect("inventory mark"),
    )
}

#[test]
fn withdraw_lowers_both_vaults_and_stamps_mark() {
    let (mut harness, keys) = load_created_pool();
    let request = WithdrawRequest {
        amount_a: 100,
        amount_b: 250,
        inventory_mark: 2_000,
    };
    let instruction = withdraw_instruction(&harness, &keys, &request, keys.dest_a, keys.fallback);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_eq!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START - 100);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START - 250);
    assert_eq!(token_amount(&harness, &keys.dest_a), DEST_START + 100);
    assert_eq!(token_amount(&harness, &keys.dest_b), DEST_START + 250);
    assert_eq!(inventory_mark(&harness, &keys.pool), 2_000);
}

#[test]
fn withdraw_zero_skips_vault() {
    let (mut harness, keys) = load_created_pool();
    let request = WithdrawRequest {
        amount_a: 0,
        amount_b: 250,
        inventory_mark: 3_000,
    };
    let instruction = withdraw_instruction(&harness, &keys, &request, keys.dest_a, keys.fallback);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_eq!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START - 250);
    assert_eq!(token_amount(&harness, &keys.dest_a), DEST_START);
    assert_eq!(token_amount(&harness, &keys.dest_b), DEST_START + 250);
    assert_eq!(inventory_mark(&harness, &keys.pool), 3_000);
}

#[test]
fn withdraw_rejects_negative_mark() {
    let (mut harness, keys) = load_created_pool();
    let request = WithdrawRequest {
        amount_a: 100,
        amount_b: 250,
        inventory_mark: -1,
    };
    let instruction = withdraw_instruction(&harness, &keys, &request, keys.dest_a, keys.fallback);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START);
    assert_eq!(inventory_mark(&harness, &keys.pool), 1_000);
}

#[test]
fn withdraw_rejects_dest_wrong_mint() {
    let (mut harness, keys) = load_created_pool();
    let request = WithdrawRequest {
        amount_a: 100,
        amount_b: 250,
        inventory_mark: 2_000,
    };
    let instruction = withdraw_instruction(
        &harness,
        &keys,
        &request,
        keys.dest_wrong_mint,
        keys.fallback,
    );
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START);
    assert_eq!(inventory_mark(&harness, &keys.pool), 1_000);
}

#[test]
fn deposit_raises_one_vault() {
    let (mut harness, keys) = load_created_pool();
    let request = DepositRequest { amount: 400 };
    let instruction = deposit_instruction(
        &harness,
        &keys,
        &request,
        keys.vault_a,
        keys.source,
        keys.mint_a,
    );
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_eq!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START + 400);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START);
    assert_eq!(token_amount(&harness, &keys.source), SOURCE_START - 400);
    assert_eq!(inventory_mark(&harness, &keys.pool), 1_000);
}

#[test]
fn deposit_rejects_vault_as_source() {
    let (mut harness, keys) = load_created_pool();
    let request = DepositRequest { amount: 400 };
    let instruction = deposit_instruction(
        &harness,
        &keys,
        &request,
        keys.vault_a,
        keys.vault_b,
        keys.mint_a,
    );
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_ne!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START);
    assert_eq!(token_amount(&harness, &keys.vault_b), VAULT_B_START);
}

#[test]
fn deposit_zero_skips_transfer() {
    let (mut harness, keys) = load_created_pool();
    let request = DepositRequest { amount: 0 };
    let instruction = deposit_instruction(
        &harness,
        &keys,
        &request,
        keys.vault_a,
        keys.source,
        keys.mint_a,
    );
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    assert_eq!(result, ProgramResult::Success);
    assert_eq!(token_amount(&harness, &keys.vault_a), VAULT_A_START);
    assert_eq!(token_amount(&harness, &keys.source), SOURCE_START);
}
