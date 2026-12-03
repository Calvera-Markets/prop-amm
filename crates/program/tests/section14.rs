//! SVM coverage of the core spec section 14 state machines.
//!
//! Each matrix walks the passing transitions and the transitions that must
//! fail. A failed transition leaves the pool account and both vault accounts
//! where they were, including lamports, owner, and data.

use std::mem::size_of;
use std::path::PathBuf;

use bytemuck::{bytes_of, try_pod_read_unaligned, Zeroable};
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, program_account_fixture,
    uninitialized_fixture, vault_fixture, AccountDiscriminator, AccountFixture, Harness,
    HarnessConfig, ProgramResult, MINT_ACCOUNT_LEN, POOL_ACCOUNT_LEN, TOKEN_ACCOUNT_LEN,
};
use pinocchio::error::ProgramError;
use pinocchio::Address;
use program::{
    encode_advance_to_live_quotes, encode_commit_curve_request, encode_commit_oracle_request,
    encode_create_request, encode_deposit_request, encode_publish_request, encode_set_base_addend,
    encode_set_direction_scales, encode_set_ladder, encode_set_late_scale,
    encode_set_quote_divisor, encode_withdraw_request, pod, AdvanceToLiveQuotesRequest,
    CommitCurveRequest, CommitOracleRequest, CreateRequest, DepositRequest, Instruction, Landing,
    Pool, PropammError, PublishRequest, SetBaseAddendRequest, SetDirectionScalesRequest,
    SetLadderRequest, SetLateScaleRequest, SetQuoteDivisorRequest, WithdrawRequest, ADMIN_KEY,
    COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN, CREATE_REQUEST_LEN, DEPOSIT_REQUEST_LEN,
    LANDING_LIVE, LANDING_SETUP, PUBLISH_REQUEST_LEN, WITHDRAW_REQUEST_LEN,
};
use propamm_core::{
    finish_search, quote_pipeline, CurveBand, Direction, DivisorPair, Fp48, LadderPair,
    OptionalRulesResult, OracleBand, PoolPhase, QuoteInput, QuotePoolFields, FP48_ONE, POOL_SEED,
    TOKEN_ACCOUNT_AMOUNT_OFFSET,
};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, native_loader, system_program, sysvar};

const VAULT_A_START: u64 = 1_000_000;
const VAULT_B_START: u64 = 2_000_000;
const DEST_START: u64 = 50_000;
const SOURCE_START: u64 = 800_000;
const SWAP_CLOCK: u64 = 100;
const SWAP_RESTART: u64 = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Image {
    lamports: u64,
    owner: Pubkey,
    data: Vec<u8>,
}

struct Snapshot {
    pool: Image,
    vault_a: Image,
    vault_b: Image,
}

struct Keys {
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
    source_a: Pubkey,
    source_b: Pubkey,
}

struct World {
    harness: Harness,
    keys: Keys,
}

#[derive(Clone, Copy)]
enum QuoteInstall {
    Flat,
    Section10,
    MissingCurve,
    MissingOracle,
    ReverseCurveMiss,
    ReverseOracleMiss,
    ReverseFactor,
}

#[derive(Clone, Copy)]
struct SwapCase {
    direction: u8,
    amount_in: u64,
    vault_a: u64,
    vault_b: u64,
    user_a: u64,
    user_b: u64,
    phase: u64,
    published_raw: i128,
    live_raw: i128,
    live_slot: u64,
    quote_slot: u64,
    max_age: u64,
    clock_slot: u64,
    last_restart_slot: u64,
    inventory_mark: u64,
    quote: QuoteInstall,
    pool_owns_source: bool,
    pool_is_delegate: bool,
    extra_body_byte: bool,
    pool_writable: bool,
    wrong_vault: bool,
    clock_override: bool,
    instructions_override: bool,
    restart_override: bool,
}

struct SwapOutcome {
    result: ProgramResult,
    pool_before: Image,
    pool_after: Image,
    vault_a_before: Image,
    vault_a_after: Image,
    vault_b_before: Image,
    vault_b_after: Image,
    user_a_before: u64,
    user_a_after: u64,
    user_b_before: u64,
    user_b_after: u64,
    user: Pubkey,
}

fn program_failure(error: PropammError) -> ProgramResult {
    ProgramResult::Failure(ProgramError::Custom(error as u32))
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

fn harness_config(program_id: Pubkey) -> HarnessConfig {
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

fn token_program() -> Pubkey {
    Pubkey::new_from_array(program::token_program_id().to_bytes())
}

fn address_from_pubkey(key: Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn image(harness: &Harness, address: &Pubkey) -> Image {
    let account = harness.account(address).expect("funded account");
    Image {
        lamports: account.lamports,
        owner: account.owner,
        data: account.data.clone(),
    }
}

fn snapshot(world: &World) -> Snapshot {
    Snapshot {
        pool: image(&world.harness, &world.keys.pool),
        vault_a: image(&world.harness, &world.keys.vault_a),
        vault_b: image(&world.harness, &world.keys.vault_b),
    }
}

fn assert_snapshot(world: &World, before: &Snapshot) {
    let after = snapshot(world);
    assert_eq!(after.pool, before.pool, "pool account changed");
    assert_eq!(after.vault_a, before.vault_a, "vault A changed");
    assert_eq!(after.vault_b, before.vault_b, "vault B changed");
}

fn assert_swap_unchanged(outcome: &SwapOutcome) {
    assert_eq!(
        outcome.pool_before, outcome.pool_after,
        "pool account changed"
    );
    assert_eq!(
        outcome.vault_a_before, outcome.vault_a_after,
        "vault A changed"
    );
    assert_eq!(
        outcome.vault_b_before, outcome.vault_b_after,
        "vault B changed"
    );
    assert_eq!(outcome.user_a_before, outcome.user_a_after);
    assert_eq!(outcome.user_b_before, outcome.user_b_after);
}

impl World {
    fn reject(&mut self, error: PropammError, instruction: SolanaInstruction) {
        let before = snapshot(self);
        let result = self
            .harness
            .process_instruction(&instruction)
            .expect("instruction submission")
            .program_result;
        assert_eq!(result, program_failure(error));
        assert_snapshot(self, &before);
    }

    fn accept(&mut self, instruction: SolanaInstruction) {
        let result = self
            .harness
            .process_instruction(&instruction)
            .expect("instruction submission")
            .program_result;
        assert_eq!(result, ProgramResult::Success);
    }
}

fn read_pool(harness: &Harness, pool: &Pubkey) -> Pool {
    let data = &harness.account(pool).expect("pool account").data;
    try_pod_read_unaligned(data).expect("pool bytes")
}

fn token_amount(harness: &Harness, address: &Pubkey) -> u64 {
    let data = &harness.account(address).expect("token account").data;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]);
    u64::from_le_bytes(buf)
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

fn fund_signer(harness: &mut Harness, key: Pubkey, lamports: u64) {
    harness.fund(
        &AccountFixture::new(key, system_program::id(), lamports, Vec::new())
            .with_signer(true)
            .with_writable(true),
    );
}

fn curve_band(low: i64, high: i64, mode: u8, coefficient: i128) -> CurveBand {
    CurveBand {
        coefficient: Fp48::new(coefficient),
        low_edge: low,
        high_edge: high,
        mode,
        _pad: [0; 7],
    }
}

fn oracle_band(low: u64, high: u64, mode: u8, coefficient: i128, addition: i128) -> OracleBand {
    OracleBand {
        coefficient: Fp48::new(coefficient),
        subtraction: Fp48::ZERO,
        addition: Fp48::new(addition),
        low_bound: low,
        high_bound: high,
        mode,
        _pad: [0; 7],
    }
}

fn symmetric_curve(mode: u8) -> [CurveBand; 3] {
    [
        curve_band(-2_000_000, -1, mode, FP48_ONE),
        curve_band(0, 1_000_000, mode, FP48_ONE),
        curve_band(1_000_001, 2_000_000, mode, FP48_ONE),
    ]
}

fn replacement_curve(mode: u8) -> [CurveBand; 3] {
    [
        curve_band(-3_000_000, -1, mode, FP48_ONE),
        curve_band(0, 1_500_000, mode, FP48_ONE),
        curve_band(1_500_001, 3_000_000, mode, FP48_ONE),
    ]
}

fn contiguous_oracle() -> [OracleBand; 3] {
    [
        oracle_band(0, 1_000_000, 1, FP48_ONE, 0),
        oracle_band(1_000_000, 2_000_000, 1, FP48_ONE, 0),
        oracle_band(2_000_000, 3_000_000, 1, FP48_ONE, 0),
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

fn zero_ladder_pairs() -> [LadderPair; 10] {
    let mut ladder = [LadderPair { key: 0, value: 0 }; 10];
    let mut index = 0usize;
    while index < 10 {
        ladder[index] = LadderPair {
            key: index as u64,
            value: 0,
        };
        index += 1;
    }
    ladder
}

fn derive_keys(program_id: Pubkey) -> Keys {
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
    let token_program = token_program();
    let (vault_a, _) = Pubkey::find_program_address(
        &[pool.as_ref(), token_program.as_ref(), mint_a.as_ref()],
        &program_id,
    );
    let (vault_b, _) = Pubkey::find_program_address(
        &[pool.as_ref(), token_program.as_ref(), mint_b.as_ref()],
        &program_id,
    );
    Keys {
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
        source_a: Pubkey::new_unique(),
        source_b: Pubkey::new_unique(),
    }
}

fn base_request(keys: &Keys, landing: Landing, published: i128, live: i128) -> CreateRequest {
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
        published_price: pod::Fp48(Fp48::new(published)),
        live_price: pod::Fp48(Fp48::new(live)),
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
        curve: symmetric_curve(1).map(pod::CurveBand),
        oracle: contiguous_oracle().map(pod::OracleBand),
        ladder: valid_ladder().map(pod::LadderPair),
        curve_threshold: 0,
    }
}

fn fund_world(live: bool) -> World {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(harness_config(program_id)).expect("program elf");
    let keys = derive_keys(program_id);
    let mint_lamports = harness.rent_exempt_lamports(MINT_ACCOUNT_LEN);
    fund_signer(&mut harness, keys.admin, 10_000_000_000);
    harness.fund(&uninitialized_fixture(keys.pool, system_program::id()));
    harness.fund(&uninitialized_fixture(keys.vault_a, system_program::id()));
    harness.fund(&uninitialized_fixture(keys.vault_b, system_program::id()));
    harness.fund(&mint_fixture(
        keys.mint_a,
        token_program(),
        6,
        0,
        mint_lamports,
    ));
    harness.fund(&mint_fixture(
        keys.mint_b,
        token_program(),
        6,
        0,
        mint_lamports,
    ));
    harness.fund(&mint_fixture(
        keys.other_mint,
        token_program(),
        6,
        0,
        mint_lamports,
    ));
    harness.fund(&executable_program_fixture(
        token_program(),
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
    World { harness, keys }
}

fn create_instruction(
    world: &World,
    request: &CreateRequest,
    admin: Pubkey,
    live: bool,
) -> SolanaInstruction {
    let mut body = [0u8; CREATE_REQUEST_LEN];
    encode_create_request(request, &mut body).expect("encode create");
    let mut data = Vec::with_capacity(1 + CREATE_REQUEST_LEN);
    data.push(Instruction::CreatePool.as_u8());
    data.extend_from_slice(&body);
    let mut accounts = vec![
        AccountMeta::new(admin, true),
        AccountMeta::new(world.keys.pool, false),
        AccountMeta::new(world.keys.vault_a, false),
        AccountMeta::new(world.keys.vault_b, false),
        AccountMeta::new_readonly(world.keys.mint_a, false),
        AccountMeta::new_readonly(world.keys.mint_b, false),
        AccountMeta::new_readonly(token_program(), false),
        AccountMeta::new_readonly(token_program(), false),
        AccountMeta::new_readonly(system_program::id(), false),
    ];
    if live {
        accounts.push(AccountMeta::new_readonly(sysvar::clock::id(), false));
    }
    SolanaInstruction::new_with_bytes(world.harness.program_id(), &data, accounts)
}

fn submit_encoded(
    world: &World,
    discriminator: Instruction,
    body: &[u8],
    accounts: Vec<AccountMeta>,
) -> SolanaInstruction {
    let mut data = Vec::with_capacity(1 + body.len());
    data.push(discriminator.as_u8());
    data.extend_from_slice(body);
    SolanaInstruction::new_with_bytes(world.harness.program_id(), &data, accounts)
}

fn setup_accounts(keys: &Keys, authority: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
    ]
}

fn advance_accounts(keys: &Keys, authority: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
        AccountMeta::new_readonly(sysvar::clock::id(), false),
    ]
}

fn publish_accounts(keys: &Keys, authority: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(keys.pool, false),
        AccountMeta::new_readonly(sysvar::clock::id(), false),
    ]
}

fn open_setup() -> World {
    let mut world = fund_world(false);
    let request = base_request(&world.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    let instruction = create_instruction(&world, &request, world.keys.admin, false);
    world.accept(instruction);
    fund_signer(&mut world.harness, world.keys.fallback, 1_000_000);
    world
}

fn open_live(slot: u64) -> World {
    let mut world = fund_world(true);
    world.harness.warp_clock_slot(slot).expect("warp");
    world
        .harness
        .set_last_restart_slot(0)
        .expect("last restart");
    let request = base_request(&world.keys, Landing::Live, 2 * FP48_ONE, 3 * FP48_ONE);
    let instruction = create_instruction(&world, &request, world.keys.admin, true);
    world.accept(instruction);
    fund_signer(&mut world.harness, world.keys.fallback, 1_000_000);
    world
}

fn direction_scales_ix(world: &World, scale_0: i64, scale_1: i64) -> SolanaInstruction {
    let request = SetDirectionScalesRequest {
        direction_scale_0: scale_0,
        direction_scale_1: scale_1,
    };
    let mut body = [0u8; size_of::<SetDirectionScalesRequest>()];
    encode_set_direction_scales(&request, &mut body).expect("encode scales");
    submit_encoded(
        world,
        Instruction::SetDirectionScales,
        &body,
        setup_accounts(&world.keys, world.keys.fallback),
    )
}

fn advance_ix(world: &World, live_raw: i128, sequence: u64) -> SolanaInstruction {
    let request = AdvanceToLiveQuotesRequest {
        live_price: pod::Fp48(Fp48::new(live_raw)),
        quote_sequence: sequence,
    };
    let mut body = [0u8; size_of::<AdvanceToLiveQuotesRequest>()];
    encode_advance_to_live_quotes(&request, &mut body).expect("encode advance");
    submit_encoded(
        world,
        Instruction::AdvanceToLiveQuotes,
        &body,
        advance_accounts(&world.keys, world.keys.fallback),
    )
}

fn publish_ix(world: &World, request: &PublishRequest, authority: Pubkey) -> SolanaInstruction {
    let mut body = [0u8; PUBLISH_REQUEST_LEN];
    encode_publish_request(request, &mut body).expect("encode publish");
    submit_encoded(
        world,
        Instruction::PublishPrice,
        &body,
        publish_accounts(&world.keys, authority),
    )
}

fn publish_request(sequence: u64, deadline: u64, price: i128, mark: i64) -> PublishRequest {
    PublishRequest {
        price: pod::Fp48(Fp48::new(price)),
        inventory_mark: mark,
        sequence,
        max_age: 40,
        deadline,
        scale_coefficient: 11,
        late_scale: 13,
    }
}

fn clear_ix(world: &World, authority: Pubkey) -> SolanaInstruction {
    SolanaInstruction::new_with_bytes(
        world.harness.program_id(),
        &[Instruction::ClearQuoteSequence.as_u8()],
        setup_accounts(&world.keys, authority),
    )
}

fn commit_curve_ix(
    world: &World,
    curve: [CurveBand; 3],
    authority: Pubkey,
    with_vaults: bool,
) -> SolanaInstruction {
    let request = CommitCurveRequest {
        curve: curve.map(pod::CurveBand),
    };
    let mut body = [0u8; COMMIT_CURVE_REQUEST_LEN];
    encode_commit_curve_request(&request, &mut body).expect("encode curve");
    let mut accounts = setup_accounts(&world.keys, authority);
    if with_vaults {
        accounts.push(AccountMeta::new_readonly(world.keys.vault_a, false));
        accounts.push(AccountMeta::new_readonly(world.keys.vault_b, false));
    }
    submit_encoded(world, Instruction::CommitCurve, &body, accounts)
}

fn commit_oracle_ix(
    world: &World,
    oracle: [OracleBand; 3],
    authority: Pubkey,
    with_vaults: bool,
) -> SolanaInstruction {
    let request = CommitOracleRequest {
        oracle: oracle.map(pod::OracleBand),
    };
    let mut body = [0u8; COMMIT_ORACLE_REQUEST_LEN];
    encode_commit_oracle_request(&request, &mut body).expect("encode oracle");
    let mut accounts = setup_accounts(&world.keys, authority);
    if with_vaults {
        accounts.push(AccountMeta::new_readonly(world.keys.vault_a, false));
        accounts.push(AccountMeta::new_readonly(world.keys.vault_b, false));
    }
    submit_encoded(world, Instruction::CommitOracle, &body, accounts)
}

fn fund_inventory(world: &mut World) {
    let lamports = world.harness.rent_exempt_lamports(TOKEN_ACCOUNT_LEN);
    set_token_amount(&mut world.harness, world.keys.vault_a, VAULT_A_START);
    set_token_amount(&mut world.harness, world.keys.vault_b, VAULT_B_START);
    world.harness.fund(&vault_fixture(
        world.keys.dest_a,
        token_program(),
        world.keys.mint_a,
        world.keys.fallback,
        DEST_START,
        lamports,
    ));
    world.harness.fund(&vault_fixture(
        world.keys.dest_b,
        token_program(),
        world.keys.mint_b,
        world.keys.fallback,
        DEST_START,
        lamports,
    ));
    world.harness.fund(&vault_fixture(
        world.keys.source_a,
        token_program(),
        world.keys.mint_a,
        world.keys.fallback,
        SOURCE_START,
        lamports,
    ));
    world.harness.fund(&vault_fixture(
        world.keys.source_b,
        token_program(),
        world.keys.mint_b,
        world.keys.fallback,
        SOURCE_START,
        lamports,
    ));
    let wrong = Pubkey::new_unique();
    world.harness.fund(&vault_fixture(
        wrong,
        token_program(),
        world.keys.other_mint,
        world.keys.fallback,
        DEST_START,
        lamports,
    ));
    world.keys.dest_a = wrong;
}

fn withdraw_ix(
    world: &World,
    amount_a: u64,
    amount_b: u64,
    mark: i64,
    dest_a: Pubkey,
) -> SolanaInstruction {
    let request = WithdrawRequest {
        amount_a,
        amount_b,
        inventory_mark: mark,
    };
    let mut body = [0u8; WITHDRAW_REQUEST_LEN];
    encode_withdraw_request(&request, &mut body).expect("encode withdraw");
    submit_encoded(
        world,
        Instruction::Withdraw,
        &body,
        vec![
            AccountMeta::new_readonly(world.keys.fallback, true),
            AccountMeta::new(world.keys.pool, false),
            AccountMeta::new(world.keys.vault_a, false),
            AccountMeta::new(world.keys.vault_b, false),
            AccountMeta::new(dest_a, false),
            AccountMeta::new(world.keys.dest_b, false),
            AccountMeta::new_readonly(world.keys.mint_a, false),
            AccountMeta::new_readonly(world.keys.mint_b, false),
            AccountMeta::new_readonly(token_program(), false),
            AccountMeta::new_readonly(token_program(), false),
        ],
    )
}

fn deposit_ix(
    world: &World,
    amount: u64,
    vault: Pubkey,
    source: Pubkey,
    mint: Pubkey,
) -> SolanaInstruction {
    let request = DepositRequest { amount };
    let mut body = [0u8; DEPOSIT_REQUEST_LEN];
    encode_deposit_request(&request, &mut body).expect("encode deposit");
    submit_encoded(
        world,
        Instruction::Deposit,
        &body,
        vec![
            AccountMeta::new_readonly(world.keys.fallback, true),
            AccountMeta::new(world.keys.pool, false),
            AccountMeta::new(vault, false),
            AccountMeta::new(source, false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new_readonly(token_program(), false),
        ],
    )
}

fn write_field_ix(world: &World, authority: Pubkey, which: u8) -> SolanaInstruction {
    match which {
        0 => {
            let mut body = [0u8; size_of::<SetBaseAddendRequest>()];
            encode_set_base_addend(&SetBaseAddendRequest { value: 0x1_00ab }, &mut body)
                .expect("encode addend");
            submit_encoded(
                world,
                Instruction::SetBaseAddend,
                &body,
                setup_accounts(&world.keys, authority),
            )
        }
        1 => {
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
            submit_encoded(
                world,
                Instruction::SetLadder,
                &body,
                setup_accounts(&world.keys, authority),
            )
        }
        2 => {
            let mut body = [0u8; size_of::<SetLateScaleRequest>()];
            encode_set_late_scale(&SetLateScaleRequest { late_scale: 44 }, &mut body)
                .expect("encode late scale");
            submit_encoded(
                world,
                Instruction::SetLateScale,
                &body,
                setup_accounts(&world.keys, authority),
            )
        }
        _ => {
            let mut body = [0u8; size_of::<SetQuoteDivisorRequest>()];
            encode_set_quote_divisor(
                &SetQuoteDivisorRequest {
                    quote_divisor: 0x0000_0002_0000_0009,
                },
                &mut body,
            )
            .expect("encode divisor");
            submit_encoded(
                world,
                Instruction::SetQuoteDivisor,
                &body,
                setup_accounts(&world.keys, authority),
            )
        }
    }
}

fn assert_field_writes(world: &mut World, phase: PoolPhase) {
    let mut which = 0u8;
    while which < 4 {
        let instruction = write_field_ix(world, world.keys.fallback, which);
        world.accept(instruction);
        which += 1;
    }
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), phase);
    assert_eq!(pool.base_addend.value, 0x00ab);
    assert_eq!(pool.ladder_pairs()[9].key, 50_000);
    assert_eq!(pool.late_scale, 44);
    let divisor = u64::from(pool.quote_divisor.bump) | (u64::from(pool.quote_divisor.keep) << 32);
    assert_eq!(divisor, 0x0000_0002_0000_0009);
}

fn flat_case() -> SwapCase {
    SwapCase {
        direction: 0,
        amount_in: 1_000,
        vault_a: 20_000_000,
        vault_b: 5_000_000,
        user_a: 10_000_000,
        user_b: 10_000_000,
        phase: PoolPhase::Created.as_u64(),
        published_raw: 2 * FP48_ONE,
        live_raw: 3 * FP48_ONE,
        live_slot: 0,
        quote_slot: SWAP_CLOCK,
        max_age: 20,
        clock_slot: SWAP_CLOCK,
        last_restart_slot: SWAP_RESTART,
        inventory_mark: 0,
        quote: QuoteInstall::Flat,
        pool_owns_source: false,
        pool_is_delegate: false,
        extra_body_byte: false,
        pool_writable: true,
        wrong_vault: false,
        clock_override: false,
        instructions_override: false,
        restart_override: false,
    }
}

fn section10_case() -> SwapCase {
    let mut case = flat_case();
    case.amount_in = 1_000_000;
    case.vault_a = 20_000_000;
    case.vault_b = 5_000_000;
    case.user_a = 0;
    case.user_b = 5_000_000;
    case.inventory_mark = 1_000_000;
    case.quote = QuoteInstall::Section10;
    case
}

fn install_ladder(pool: &mut Pool) {
    let ladder = zero_ladder_pairs();
    let mut index = 0usize;
    while index < pool.ladder.len() {
        pool.ladder[index] = pod::LadderPair(ladder[index]);
        index += 1;
    }
}

fn fill_curve(pool: &mut Pool, band: CurveBand) {
    pool.curve = [pod::CurveBand(band); 3];
}

fn fill_oracle(pool: &mut Pool, band: OracleBand) {
    pool.oracle = [pod::OracleBand(band); 3];
}

fn install_bands(pool: &mut Pool, quote: QuoteInstall) {
    match quote {
        QuoteInstall::Flat | QuoteInstall::MissingCurve | QuoteInstall::MissingOracle => {
            let curve = if matches!(quote, QuoteInstall::MissingCurve) {
                curve_band(10_000_000, 20_000_000, 1, 0)
            } else {
                curve_band(-100_000_000, 100_000_000, 1, 0)
            };
            let oracle = if matches!(quote, QuoteInstall::MissingOracle) {
                oracle_band(10_000_000, 20_000_000, 1, 0, 0)
            } else {
                oracle_band(0, 100_000_000, 1, 0, 0)
            };
            fill_curve(pool, curve);
            fill_oracle(pool, oracle);
        }
        QuoteInstall::Section10
        | QuoteInstall::ReverseCurveMiss
        | QuoteInstall::ReverseOracleMiss => {
            let curve = if matches!(quote, QuoteInstall::ReverseCurveMiss) {
                curve_band(0, 2_000_000, 3, FP48_ONE)
            } else {
                curve_band(-2_000_000, 2_000_000, 3, FP48_ONE)
            };
            let oracle = if matches!(quote, QuoteInstall::ReverseOracleMiss) {
                // Forward narrowed size is 2_000_000. Reverse narrowed size is
                // the priced output, 1_998_475.
                oracle_band(1_999_000, 3_000_000, 0, FP48_ONE, 0)
            } else {
                oracle_band(0, 3_000_000, 0, FP48_ONE, 0)
            };
            fill_curve(pool, curve);
            fill_oracle(pool, oracle);
        }
        QuoteInstall::ReverseFactor => {
            fill_curve(pool, curve_band(-2_000_000, 2_000_000, 3, FP48_ONE));
            pool.oracle = [
                pod::OracleBand(oracle_band(0, 1_998_475, 1, 0, -20_000 * FP48_ONE)),
                pod::OracleBand(oracle_band(1_998_476, 2_500_000, 0, FP48_ONE, 0)),
                pod::OracleBand(oracle_band(2_500_001, 3_000_000, 0, FP48_ONE, 0)),
            ];
        }
    }
}

fn apply_case(pool: &mut Pool, case: &SwapCase) {
    pool.published_price = pod::Fp48(Fp48::new(case.published_raw));
    pool.live_price = pod::Fp48(Fp48::new(case.live_raw));
    pool.phase = pod::PoolPhase(case.phase);
    pool.inventory_mark = case.inventory_mark;
    pool.curve_threshold = match case.quote {
        QuoteInstall::Section10
        | QuoteInstall::ReverseCurveMiss
        | QuoteInstall::ReverseOracleMiss
        | QuoteInstall::ReverseFactor => 1_000_000,
        QuoteInstall::Flat | QuoteInstall::MissingCurve | QuoteInstall::MissingOracle => 0,
    };
    pool.live_slot = case.live_slot;
    pool.quote_slot = case.quote_slot;
    pool.max_age = case.max_age;
    pool.divisors = pod::DivisorPair(match case.quote {
        QuoteInstall::Section10
        | QuoteInstall::ReverseCurveMiss
        | QuoteInstall::ReverseOracleMiss
        | QuoteInstall::ReverseFactor => DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        },
        QuoteInstall::Flat | QuoteInstall::MissingCurve | QuoteInstall::MissingOracle => {
            DivisorPair {
                first: 1,
                second: 1,
            }
        }
    });
    pool.scale_coefficient = 1_000;
    install_ladder(pool);
    install_bands(pool, case.quote);
}

fn core_fields(pool: &Pool) -> QuotePoolFields {
    QuotePoolFields {
        phase: pool.phase().expect("phase"),
        published_price: pool.published_price(),
        live_price: pool.live_price(),
        inventory_mark: pool.inventory_mark,
        curve_threshold: pool.curve_threshold,
        curve_bands: *pool.curve_bands(),
        oracle_bands: *pool.oracle_bands(),
        divisors: pool.divisors(),
        base_addend: u64::from(pool.base_addend.value),
        scale_coefficient: pool.scale_coefficient,
        late_scale: pool.late_scale,
        quote_divisor: u64::from(pool.quote_divisor.bump)
            | (u64::from(pool.quote_divisor.keep) << 32),
        direction_scale_0: pool.direction_scale_0,
        direction_scale_1: pool.direction_scale_1,
    }
}

fn direction_of(byte: u8) -> Direction {
    match byte {
        0 => Direction::Zero,
        _ => Direction::One,
    }
}

fn core_input<'a>(pool: &'a Pool, case: &SwapCase) -> QuoteInput<'a> {
    QuoteInput {
        amount_in: case.amount_in,
        direction: direction_of(case.direction),
        vault_a: case.vault_a,
        vault_b: case.vault_b,
        pool: core_fields(pool),
        ladder: pool.ladder_pairs(),
        table_adjust: Fp48::ZERO,
        program_header_scan_hit: false,
        side_pair: Fp48::ZERO,
        pair_flag: false,
        quote_age: 0,
        trailing_scale: 0,
        liquidity_scale: 1_000,
        rules_result: OptionalRulesResult::Absent,
    }
}

fn quote_pool(case: &SwapCase) -> Pool {
    let mut pool = Pool::zeroed();
    apply_case(&mut pool, case);
    pool
}

fn assert_forward_err(case: &SwapCase, expected: propamm_core::CoreError) {
    let pool = quote_pool(case);
    let input = core_input(&pool, case);
    match quote_pipeline(&input) {
        Err(err) => assert_eq!(err, expected),
        Ok(output) => panic!("forward quote returned {}", output.amount_out),
    }
}

fn assert_reverse_err(case: &SwapCase, expected: propamm_core::CoreError) {
    let pool = quote_pool(case);
    let input = core_input(&pool, case);
    let priced = match quote_pipeline(&input) {
        Ok(output) => output,
        Err(err) => panic!("forward quote failed: {err:?}"),
    };
    let fields = core_fields(&pool);
    match finish_search(
        priced.amount_out,
        case.amount_in,
        &direction_of(case.direction),
        case.vault_a,
        case.vault_b,
        &fields,
    ) {
        Err(err) => assert_eq!(err, expected),
        Ok(amount) => panic!("finish returned {amount}"),
    }
}

fn assert_finished(case: &SwapCase, amount_out: u64) {
    let pool = quote_pool(case);
    let input = core_input(&pool, case);
    let priced = quote_pipeline(&input).expect("forward quote");
    let fields = core_fields(&pool);
    let finished = finish_search(
        priced.amount_out,
        case.amount_in,
        &direction_of(case.direction),
        case.vault_a,
        case.vault_b,
        &fields,
    )
    .expect("finish");
    assert_eq!(finished, amount_out);
}

fn write_delegate(account: &mut AccountFixture, delegate: &Pubkey) {
    let data = &mut account.data;
    data[72..76].copy_from_slice(&1u32.to_le_bytes());
    data[76..108].copy_from_slice(delegate.as_ref());
}

fn run_swap(case: &SwapCase) -> SwapOutcome {
    let program_id = Pubkey::new_unique();
    let mut harness = Harness::load(harness_config(program_id)).expect("program elf");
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
    let source_owner = Pubkey::new_unique();
    let token_program = token_program();
    let program_address = address_from_pubkey(program_id);
    let (pool_address, pool_bump) = Address::try_find_program_address(
        &[
            POOL_SEED,
            fallback.as_ref(),
            mint_b_key.as_ref(),
            mint_a_key.as_ref(),
        ],
        &program_address,
    )
    .expect("pool pda");
    let pool_key = Pubkey::new_from_array(pool_address.to_bytes());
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
    let vault_a_key = Pubkey::new_from_array(vault_a_address.to_bytes());
    let vault_b_key = Pubkey::new_from_array(vault_b_address.to_bytes());
    let token_owner = if case.pool_owns_source {
        pool_key
    } else {
        source_owner
    };

    let pool_lamports = harness.rent_exempt_lamports(POOL_ACCOUNT_LEN);
    let mint_lamports = harness.rent_exempt_lamports(MINT_ACCOUNT_LEN);
    let token_lamports = harness.rent_exempt_lamports(TOKEN_ACCOUNT_LEN);
    let empty_lamports = harness.rent_exempt_lamports(0);

    let mut pool_account = Pool::zeroed();
    pool_account.discriminator = pod::AccountDiscriminator(AccountDiscriminator::Pool.as_u8());
    pool_account.bump = pool_bump;
    pool_account.authority = pod::Address(address_from_pubkey(fallback));
    pool_account.mint_a = pod::Address(address_from_pubkey(mint_a_key));
    pool_account.mint_b = pod::Address(address_from_pubkey(mint_b_key));
    pool_account.vault_a = pod::Address(address_from_pubkey(vault_a_key));
    pool_account.vault_b = pod::Address(address_from_pubkey(vault_b_key));
    apply_case(&mut pool_account, case);

    let pool = program_account_fixture(
        pool_key,
        program_id,
        AccountDiscriminator::Pool,
        POOL_ACCOUNT_LEN,
        pool_lamports,
    )
    .expect("pool fixture")
    .with_data(bytes_of(&pool_account).to_vec());
    let mint_a = mint_fixture(mint_a_key, token_program, 6, 0, mint_lamports);
    let mint_b = mint_fixture(mint_b_key, token_program, 6, 0, mint_lamports);
    let vault_a = vault_fixture(
        vault_a_key,
        token_program,
        mint_a_key,
        pool_key,
        case.vault_a,
        token_lamports,
    );
    let vault_b = vault_fixture(
        vault_b_key,
        token_program,
        mint_b_key,
        pool_key,
        case.vault_b,
        token_lamports,
    );
    let decoy = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_a_key,
        pool_key,
        case.vault_a,
        token_lamports,
    );
    let mut user_token_a = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_a_key,
        token_owner,
        case.user_a,
        token_lamports,
    );
    let mut user_token_b = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_b_key,
        token_owner,
        case.user_b,
        token_lamports,
    );
    if case.pool_is_delegate {
        write_delegate(&mut user_token_a, &pool_key);
        write_delegate(&mut user_token_b, &pool_key);
    }
    let user = AccountFixture::new(user_key, system_program::id(), empty_lamports, Vec::new());
    let source_authority = AccountFixture::new(
        source_owner,
        system_program::id(),
        empty_lamports,
        Vec::new(),
    )
    .with_signer(true);
    let token_program_account = executable_program_fixture(token_program, bpf_loader::id(), 1);
    let wrong_sysvar = AccountFixture::new(
        Pubkey::new_unique(),
        system_program::id(),
        empty_lamports,
        Vec::new(),
    );

    harness.fund(&pool);
    harness.fund(&mint_a);
    harness.fund(&mint_b);
    harness.fund(&vault_a);
    harness.fund(&vault_b);
    harness.fund(&decoy);
    harness.fund(&user_token_a);
    harness.fund(&user_token_b);
    harness.fund(&user);
    if !case.pool_owns_source {
        harness.fund(&source_authority);
    }
    harness.fund(&token_program_account);
    harness.fund(&wrong_sysvar);

    let mut pool_meta = pool.meta();
    pool_meta.is_writable = case.pool_writable;
    let vault_a_meta = if case.wrong_vault {
        decoy.meta()
    } else {
        vault_a.meta()
    };
    let authority_meta = if case.pool_owns_source {
        AccountMeta {
            pubkey: pool_key,
            is_signer: true,
            is_writable: true,
        }
    } else {
        source_authority.meta()
    };
    let clock = if case.clock_override {
        wrong_sysvar.address
    } else {
        sysvar::clock::id()
    };
    let instructions = if case.instructions_override {
        wrong_sysvar.address
    } else {
        sysvar::instructions::id()
    };
    let restart = if case.restart_override {
        wrong_sysvar.address
    } else {
        sysvar::last_restart_slot::id()
    };
    let metas = vec![
        user.meta(),
        pool_meta,
        vault_a_meta,
        vault_b.meta(),
        user_token_a.meta(),
        user_token_b.meta(),
        mint_a.meta(),
        mint_b.meta(),
        token_program_account.meta(),
        token_program_account.meta(),
        AccountMeta::new_readonly(clock, false),
        AccountMeta::new_readonly(instructions, false),
        AccountMeta::new_readonly(restart, false),
        authority_meta,
    ];

    let pool_before = image(&harness, &pool_key);
    let vault_a_before = image(&harness, &vault_a_key);
    let vault_b_before = image(&harness, &vault_b_key);
    let user_a_before = token_amount(&harness, &user_token_a.address);
    let user_b_before = token_amount(&harness, &user_token_b.address);

    let mut data = Vec::with_capacity(11);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&case.amount_in.to_le_bytes());
    data.push(case.direction);
    if case.extra_body_byte {
        data.push(0);
    }
    let instruction = SolanaInstruction::new_with_bytes(program_id, &data, metas);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;

    SwapOutcome {
        result,
        pool_before,
        pool_after: image(&harness, &pool_key),
        vault_a_before,
        vault_a_after: image(&harness, &vault_a_key),
        vault_b_before,
        vault_b_after: image(&harness, &vault_b_key),
        user_a_before,
        user_a_after: token_amount(&harness, &user_token_a.address),
        user_b_before,
        user_b_after: token_amount(&harness, &user_token_b.address),
        user: user_key,
    }
}

fn expect_swap_error(case: &SwapCase, error: PropammError) {
    let outcome = run_swap(case);
    assert_eq!(outcome.result, program_failure(error));
    assert_swap_unchanged(&outcome);
}

fn expect_swap_ok(case: &SwapCase) -> SwapOutcome {
    let outcome = run_swap(case);
    assert_eq!(outcome.result, ProgramResult::Success);
    outcome
}

fn amount_of(image: &Image) -> u64 {
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&image.data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]);
    u64::from_le_bytes(buf)
}

fn receipt_of(outcome: &SwapOutcome) -> program::PoolReceipt {
    let pool: Pool = try_pod_read_unaligned(&outcome.pool_after.data).expect("pool");
    pool.receipt
}

fn fund_swap_balances(world: &mut World) {
    set_token_amount(&mut world.harness, world.keys.vault_a, 20_000_000);
    set_token_amount(&mut world.harness, world.keys.vault_b, 5_000_000);
}

fn created_swap(world: &mut World, amount_in: u64) -> (ProgramResult, u64, u64) {
    let lamports = world.harness.rent_exempt_lamports(TOKEN_ACCOUNT_LEN);
    let empty = world.harness.rent_exempt_lamports(0);
    let user_key = Pubkey::new_unique();
    let source_owner = Pubkey::new_unique();
    let user_a = vault_fixture(
        Pubkey::new_unique(),
        token_program(),
        world.keys.mint_a,
        source_owner,
        0,
        lamports,
    );
    let user_b = vault_fixture(
        Pubkey::new_unique(),
        token_program(),
        world.keys.mint_b,
        source_owner,
        5_000_000,
        lamports,
    );
    let user = AccountFixture::new(user_key, system_program::id(), empty, Vec::new());
    let source = AccountFixture::new(source_owner, system_program::id(), empty, Vec::new())
        .with_signer(true);
    world.harness.fund(&user_a);
    world.harness.fund(&user_b);
    world.harness.fund(&user);
    world.harness.fund(&source);
    world
        .harness
        .set_last_restart_slot(0)
        .expect("last restart");
    let vault_a_before = token_amount(&world.harness, &world.keys.vault_a);
    let vault_b_before = token_amount(&world.harness, &world.keys.vault_b);
    let mut data = Vec::with_capacity(10);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&amount_in.to_le_bytes());
    data.push(0);
    let instruction = SolanaInstruction::new_with_bytes(
        world.harness.program_id(),
        &data,
        vec![
            user.meta(),
            AccountMeta::new(world.keys.pool, false),
            AccountMeta::new(world.keys.vault_a, false),
            AccountMeta::new(world.keys.vault_b, false),
            user_a.meta(),
            user_b.meta(),
            AccountMeta::new_readonly(world.keys.mint_a, false),
            AccountMeta::new_readonly(world.keys.mint_b, false),
            AccountMeta::new_readonly(token_program(), false),
            AccountMeta::new_readonly(token_program(), false),
            AccountMeta::new_readonly(sysvar::clock::id(), false),
            AccountMeta::new_readonly(sysvar::instructions::id(), false),
            AccountMeta::new_readonly(sysvar::last_restart_slot::id(), false),
            source.meta(),
        ],
    );
    let result = world
        .harness
        .process_instruction(&instruction)
        .expect("instruction submission")
        .program_result;
    let vault_a_after = token_amount(&world.harness, &world.keys.vault_a);
    let paid = vault_a_before - vault_a_after;
    let collected = token_amount(&world.harness, &world.keys.vault_b) - vault_b_before;
    (result, paid, collected)
}

fn phase_failures() {
    let mut world = fund_world(false);
    let stranger = Pubkey::new_unique();
    fund_signer(&mut world.harness, stranger, 10_000_000_000);
    let request = base_request(&world.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    world.reject(
        PropammError::NotAdmin,
        create_instruction(&world, &request, stranger, false),
    );

    let mut negative = request;
    negative.inventory_mark = -1;
    world.reject(
        PropammError::NegativeInventoryMark,
        create_instruction(&world, &negative, world.keys.admin, false),
    );

    let mut asymmetric = request;
    asymmetric.curve[2].high_edge = 1_999_999;
    world.reject(
        PropammError::InvalidCurveBands,
        create_instruction(&world, &asymmetric, world.keys.admin, false),
    );

    let mut bad_landing = request;
    bad_landing.landing = 9;
    world.reject(
        PropammError::InvalidLandingPhase,
        create_instruction(&world, &bad_landing, world.keys.admin, false),
    );

    let mut world = open_setup();
    world.reject(
        PropammError::WrongPhase,
        advance_ix(&world, 3 * FP48_ONE, 21),
    );
    let stranger = Pubkey::new_unique();
    fund_signer(&mut world.harness, stranger, 1_000_000);
    world.reject(
        PropammError::WrongAuthority,
        write_field_ix(&world, stranger, 0),
    );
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
    world.reject(
        PropammError::InvalidLadder,
        submit_encoded(
            &world,
            Instruction::SetLadder,
            &body,
            setup_accounts(&world.keys, world.keys.fallback),
        ),
    );
    let repeat = base_request(&world.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    world.reject(
        PropammError::AccountAlreadyInitialized,
        create_instruction(&world, &repeat, world.keys.admin, false),
    );

    world.accept(direction_scales_ix(&world, 11, 12));
    world.accept(advance_ix(&world, 3 * FP48_ONE, 21));
    world.reject(
        PropammError::WrongPhase,
        advance_ix(&world, 4 * FP48_ONE, 22),
    );
}

fn phase_passes() {
    let world = open_setup();
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);
    assert_eq!(pool.live_price().raw(), 0);
    assert_eq!(pool.live_slot, 0);
    assert_eq!(pool.published_price().raw(), 2 * FP48_ONE);
    assert_eq!(pool.inventory_mark, 1_000);

    let mut live = fund_world(true);
    live.harness.warp_clock_slot(250).expect("warp");
    let request = base_request(&live.keys, Landing::Live, 2 * FP48_ONE, 3 * FP48_ONE);
    let instruction = create_instruction(&live, &request, live.keys.admin, true);
    live.accept(instruction);
    let pool = read_pool(&live.harness, &live.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.live_slot, 250);
    assert_eq!(pool.quote_slot, 250);
    assert_eq!(pool.live_price().raw(), 3 * FP48_ONE);

    let mut world = open_setup();
    assert_field_writes(&mut world, PoolPhase::Created);
    world.accept(direction_scales_ix(&world, 11, 12));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::DirectionScalesSet);
    assert_eq!(pool.direction_scale_0, 11);
    assert_eq!(pool.direction_scale_1, 12);
    assert_field_writes(&mut world, PoolPhase::DirectionScalesSet);
    world.accept(direction_scales_ix(&world, 31, 32));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::DirectionScalesSet);
    assert_eq!(pool.direction_scale_0, 31);
    assert_eq!(pool.direction_scale_1, 32);
    world.accept(advance_ix(&world, 4 * FP48_ONE, 21));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.live_price().raw(), 4 * FP48_ONE);
    assert_eq!(pool.quote_sequence, 21);
    assert_eq!(pool.live_slot, 0);
    assert_field_writes(&mut world, PoolPhase::LiveQuotes);
    world.accept(direction_scales_ix(&world, 41, 42));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.direction_scale_0, 41);
    assert_eq!(pool.direction_scale_1, 42);
}

fn authority_set_at_create() {
    let world = open_setup();
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.authority.as_ref(), world.keys.fallback.as_ref());
}

fn price_book_failures() {
    let mut world = open_setup();
    world.harness.warp_clock_slot(10).expect("warp");
    world.reject(
        PropammError::StaleQuoteSequence,
        publish_ix(
            &world,
            &publish_request(4, 10, 5 * FP48_ONE, 2_000),
            world.keys.fallback,
        ),
    );
    world.reject(
        PropammError::NegativeInventoryMark,
        publish_ix(
            &world,
            &publish_request(5, 10, 5 * FP48_ONE, -1),
            world.keys.fallback,
        ),
    );
    world.reject(
        PropammError::SlotAfterDeadline,
        publish_ix(
            &world,
            &publish_request(5, 9, 5 * FP48_ONE, 2_000),
            world.keys.fallback,
        ),
    );
    let stranger = Pubkey::new_unique();
    fund_signer(&mut world.harness, stranger, 1_000_000);
    world.reject(
        PropammError::WrongAuthority,
        publish_ix(
            &world,
            &publish_request(5, 10, 5 * FP48_ONE, 2_000),
            stranger,
        ),
    );

    world.accept(publish_ix(
        &world,
        &publish_request(5, 10, 5 * FP48_ONE, 2_000),
        world.keys.fallback,
    ));
    world.reject(
        PropammError::StaleQuoteSequence,
        publish_ix(
            &world,
            &publish_request(5, 10, 6 * FP48_ONE, 2_000),
            world.keys.fallback,
        ),
    );
    world.accept(clear_ix(&world, world.keys.fallback));
    world.reject(
        PropammError::StaleQuoteSequence,
        publish_ix(
            &world,
            &publish_request(0, 10, 6 * FP48_ONE, 2_000),
            world.keys.fallback,
        ),
    );

    world.accept(direction_scales_ix(&world, 11, 12));
    world.accept(advance_ix(&world, 4 * FP48_ONE, 50));
    world.reject(
        PropammError::ClearSequenceNotAllowed,
        clear_ix(&world, world.keys.fallback),
    );
    world.reject(
        PropammError::StaleQuoteSequence,
        publish_ix(
            &world,
            &publish_request(50, 10, 7 * FP48_ONE, 3_000),
            world.keys.fallback,
        ),
    );
    world.reject(
        PropammError::SlotAfterDeadline,
        publish_ix(
            &world,
            &publish_request(51, 9, 7 * FP48_ONE, 3_000),
            world.keys.fallback,
        ),
    );
}

fn price_book_passes() {
    let world = open_setup();
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.published_price().raw(), 2 * FP48_ONE);
    assert_eq!(pool.inventory_mark, 1_000);
    assert_eq!(pool.live_price().raw(), 0);
    assert_eq!(pool.live_slot, 0);
    assert_eq!(pool.quote_sequence, 4);
    assert_eq!(pool.quote_slot, 9);

    let mut world = open_setup();
    world.harness.warp_clock_slot(10).expect("warp");
    world.accept(publish_ix(
        &world,
        &publish_request(5, 10, 5 * FP48_ONE, 2_000),
        world.keys.fallback,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);
    assert_eq!(pool.published_price().raw(), 5 * FP48_ONE);
    assert_eq!(pool.inventory_mark, 2_000);
    assert_eq!(pool.quote_sequence, 5);
    assert_eq!(pool.max_age, 40);
    assert_eq!(pool.quote_slot, 10);
    assert_eq!(pool.scale_coefficient, 11);
    assert_eq!(pool.late_scale, 13);
    assert_eq!(pool.live_price().raw(), 0);
    assert_eq!(pool.live_slot, 0);

    world.accept(publish_ix(
        &world,
        &publish_request(6, 10, 6 * FP48_ONE, 2_500),
        world.keys.fallback,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.published_price().raw(), 6 * FP48_ONE);
    assert_eq!(pool.quote_sequence, 6);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);

    world.accept(clear_ix(&world, world.keys.fallback));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.quote_sequence, 0);
    assert_eq!(pool.published_price().raw(), 6 * FP48_ONE);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);

    world.accept(publish_ix(
        &world,
        &publish_request(1, 10, 7 * FP48_ONE, 2_600),
        world.keys.fallback,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.quote_sequence, 1);
    assert_eq!(pool.published_price().raw(), 7 * FP48_ONE);

    world.accept(direction_scales_ix(&world, 11, 12));
    world.accept(advance_ix(&world, 4 * FP48_ONE, 50));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.live_price().raw(), 4 * FP48_ONE);
    assert_eq!(pool.quote_sequence, 50);
    assert_eq!(pool.live_slot, 0);
    let published_before = pool.published_price().raw();

    world.accept(publish_ix(
        &world,
        &publish_request(51, 10, 8 * FP48_ONE, 3_000),
        world.keys.fallback,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.live_price().raw(), 8 * FP48_ONE);
    assert_eq!(pool.live_slot, 10);
    assert_eq!(pool.quote_slot, 10);
    assert_eq!(pool.quote_sequence, 51);
    assert_eq!(pool.max_age, 40);
    assert_eq!(pool.inventory_mark, 3_000);
    assert_eq!(pool.scale_coefficient, 11);
    assert_eq!(pool.late_scale, 13);
    assert_eq!(pool.published_price().raw(), published_before);

    world.accept(publish_ix(
        &world,
        &publish_request(52, 10, 9 * FP48_ONE, 3_100),
        world.keys.fallback,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.live_price().raw(), 9 * FP48_ONE);
    assert_eq!(pool.quote_sequence, 52);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);

    let live = open_live(80);
    let pool = read_pool(&live.harness, &live.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::LiveQuotes);
    assert_eq!(pool.live_price().raw(), 3 * FP48_ONE);
    assert_eq!(pool.live_slot, 80);
    assert_eq!(pool.quote_slot, 80);
    assert_eq!(pool.quote_sequence, 4);
    assert_eq!(pool.inventory_mark, 1_000);
}

fn price_age_rows() {
    let mut below = flat_case();
    below.live_slot = 0;
    below.quote_slot = 90;
    below.clock_slot = 100;
    below.max_age = 10;
    below.last_restart_slot = 40;
    let outcome = expect_swap_ok(&below);
    let receipt = receipt_of(&outcome);
    assert_eq!(receipt.quoted_output, 2_000);

    let mut aged = below;
    aged.max_age = 9;
    expect_swap_error(&aged, PropammError::QuoteTooOld);

    let mut at_restart = below;
    at_restart.quote_slot = 80;
    at_restart.last_restart_slot = 80;
    at_restart.max_age = 100;
    expect_swap_error(&at_restart, PropammError::QuoteNotAfterRestart);

    let mut before_restart = at_restart;
    before_restart.quote_slot = 79;
    expect_swap_error(&before_restart, PropammError::QuoteNotAfterRestart);

    let mut after_clock = below;
    after_clock.quote_slot = 101;
    after_clock.max_age = 1_000;
    after_clock.last_restart_slot = 0;
    expect_swap_error(&after_clock, PropammError::QuoteSlotAfterClock);

    let mut live = flat_case();
    live.phase = PoolPhase::LiveQuotes.as_u64();
    live.live_slot = 0;
    live.quote_slot = 90;
    live.max_age = 100;
    live.last_restart_slot = 40;
    expect_swap_error(&live, PropammError::LiveSlotZero);

    let mut live_age = flat_case();
    live_age.phase = PoolPhase::LiveQuotes.as_u64();
    live_age.published_raw = 2 * FP48_ONE;
    live_age.live_raw = 2 * FP48_ONE;
    live_age.live_slot = 80;
    live_age.quote_slot = 95;
    live_age.clock_slot = 100;
    live_age.max_age = 10;
    live_age.last_restart_slot = 40;
    expect_swap_error(&live_age, PropammError::QuoteTooOld);

    let mut live_ok = live_age;
    live_ok.max_age = 20;
    let outcome = expect_swap_ok(&live_ok);
    assert_eq!(receipt_of(&outcome).quoted_output, 2_000);

    let mut restart_uses_original = live_ok;
    restart_uses_original.quote_slot = 40;
    restart_uses_original.last_restart_slot = 40;
    restart_uses_original.live_slot = 90;
    restart_uses_original.max_age = 100;
    expect_swap_error(&restart_uses_original, PropammError::QuoteNotAfterRestart);

    let mut live_after_clock = live_ok;
    live_after_clock.live_slot = 101;
    live_after_clock.quote_slot = 90;
    live_after_clock.max_age = 1_000;
    expect_swap_error(&live_after_clock, PropammError::QuoteSlotAfterClock);
}

fn settlement_rows() {
    let paid = expect_swap_ok(&flat_case());
    assert_eq!(
        amount_of(&paid.vault_a_before) - amount_of(&paid.vault_a_after),
        2_000
    );
    assert_eq!(
        amount_of(&paid.vault_b_after) - amount_of(&paid.vault_b_before),
        1_000
    );
    assert_eq!(paid.user_a_after - paid.user_a_before, 2_000);
    assert_eq!(paid.user_b_before - paid.user_b_after, 1_000);
    let stored = receipt_of(&paid);
    assert_eq!(stored.signer.as_ref(), paid.user.as_ref());
    assert_eq!(stored.price.raw(), 2 * FP48_ONE);
    assert_eq!(stored.direction, 0);
    assert_eq!(stored.input_amount, 1_000);
    assert_eq!(stored.quoted_output, 2_000);

    let mut other = flat_case();
    other.direction = 1;
    other.amount_in = 2_000;
    let paid = expect_swap_ok(&other);
    assert_eq!(
        amount_of(&paid.vault_b_before) - amount_of(&paid.vault_b_after),
        1_000
    );
    assert_eq!(
        amount_of(&paid.vault_a_after) - amount_of(&paid.vault_a_before),
        2_000
    );
    assert_eq!(receipt_of(&paid).direction, 1);
    assert_eq!(receipt_of(&paid).quoted_output, 1_000);

    let mut bad_direction = flat_case();
    bad_direction.direction = 2;
    expect_swap_error(&bad_direction, PropammError::BadDirection);

    let mut locked = flat_case();
    locked.pool_writable = false;
    expect_swap_error(&locked, PropammError::AccountNotWritable);

    let mut wrong_vault = flat_case();
    wrong_vault.wrong_vault = true;
    expect_swap_error(&wrong_vault, PropammError::WrongVaultAddress);

    let mut wrong_clock = flat_case();
    wrong_clock.clock_override = true;
    expect_swap_error(&wrong_clock, PropammError::WrongClockSysvar);

    let mut wrong_instructions = flat_case();
    wrong_instructions.instructions_override = true;
    expect_swap_error(&wrong_instructions, PropammError::WrongInstructionsSysvar);

    let mut wrong_restart = flat_case();
    wrong_restart.restart_override = true;
    expect_swap_error(&wrong_restart, PropammError::WrongLastRestartSysvar);

    let mut stale = flat_case();
    stale.max_age = 0;
    stale.quote_slot = SWAP_CLOCK - 1;
    expect_swap_error(&stale, PropammError::QuoteTooOld);

    let mut restarted = flat_case();
    restarted.quote_slot = SWAP_RESTART;
    restarted.last_restart_slot = SWAP_RESTART;
    restarted.max_age = 1_000;
    expect_swap_error(&restarted, PropammError::QuoteNotAfterRestart);

    let mut unpriced = flat_case();
    unpriced.published_raw = 0;
    assert_forward_err(&unpriced, propamm_core::CoreError::NonPositivePrice);
    expect_swap_error(&unpriced, PropammError::QuoteFailed);

    let mut missing_curve = flat_case();
    missing_curve.quote = QuoteInstall::MissingCurve;
    assert_forward_err(&missing_curve, propamm_core::CoreError::MissingCurveBand);
    expect_swap_error(&missing_curve, PropammError::QuoteFailed);

    let mut reverse_curve = section10_case();
    reverse_curve.quote = QuoteInstall::ReverseCurveMiss;
    assert_reverse_err(&reverse_curve, propamm_core::CoreError::ReverseBandMiss);
    expect_swap_error(&reverse_curve, PropammError::QuoteFailed);

    let mut reverse_factor = section10_case();
    reverse_factor.quote = QuoteInstall::ReverseFactor;
    assert_reverse_err(
        &reverse_factor,
        propamm_core::CoreError::ReverseFactorNonPositive,
    );
    expect_swap_error(&reverse_factor, PropammError::QuoteFailed);

    let mut short_pull = flat_case();
    short_pull.user_b = 0;
    let outcome = run_swap(&short_pull);
    assert_ne!(outcome.result, ProgramResult::Success);
    assert_swap_unchanged(&outcome);

    let mut minimum_out = flat_case();
    minimum_out.extra_body_byte = true;
    expect_swap_error(&minimum_out, PropammError::InvalidSwapInstruction);

    let mut owned = flat_case();
    owned.pool_owns_source = true;
    expect_swap_error(&owned, PropammError::PoolPullAuthority);
    let mut delegated = flat_case();
    delegated.pool_is_delegate = true;
    expect_swap_error(&delegated, PropammError::PoolPullAuthority);
}

fn inventory_rows() {
    let world = open_setup();
    assert_eq!(
        read_pool(&world.harness, &world.keys.pool).inventory_mark,
        1_000
    );
    let mut negative = fund_world(false);
    let mut request = base_request(&negative.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    request.inventory_mark = -1;
    negative.reject(
        PropammError::NegativeInventoryMark,
        create_instruction(&negative, &request, negative.keys.admin, false),
    );

    let mut world = open_setup();
    world.harness.warp_clock_slot(10).expect("warp");
    world.reject(
        PropammError::NegativeInventoryMark,
        publish_ix(
            &world,
            &publish_request(5, 10, 5 * FP48_ONE, -1),
            world.keys.fallback,
        ),
    );
    world.accept(publish_ix(
        &world,
        &publish_request(5, 10, 5 * FP48_ONE, 2_000),
        world.keys.fallback,
    ));
    assert_eq!(
        read_pool(&world.harness, &world.keys.pool).inventory_mark,
        2_000
    );

    let mut world = open_setup();
    let good_dest_a = world.keys.dest_a;
    fund_inventory(&mut world);
    let wrong_dest = world.keys.dest_a;
    world.reject(
        PropammError::NegativeInventoryMark,
        withdraw_ix(&world, 100, 250, -1, good_dest_a),
    );
    world.reject(
        PropammError::WrongTokenAccountMint,
        withdraw_ix(&world, 100, 250, 2_000, wrong_dest),
    );
    world.accept(withdraw_ix(&world, 100, 250, 4_000, good_dest_a));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_a),
        VAULT_A_START - 100
    );
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_b),
        VAULT_B_START - 250
    );
    assert_eq!(
        read_pool(&world.harness, &world.keys.pool).inventory_mark,
        4_000
    );
    world.accept(withdraw_ix(&world, 0, 10, 4_100, good_dest_a));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_a),
        VAULT_A_START - 100
    );
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_b),
        VAULT_B_START - 260
    );
    world.accept(withdraw_ix(&world, 10, 0, 4_200, good_dest_a));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_a),
        VAULT_A_START - 110
    );
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_b),
        VAULT_B_START - 260
    );

    world.reject(
        PropammError::SourceIsVault,
        deposit_ix(
            &world,
            400,
            world.keys.vault_a,
            world.keys.vault_a,
            world.keys.mint_a,
        ),
    );
    world.accept(deposit_ix(
        &world,
        400,
        world.keys.vault_a,
        world.keys.source_a,
        world.keys.mint_a,
    ));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_a),
        VAULT_A_START - 110 + 400
    );
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_b),
        VAULT_B_START - 260
    );
    world.accept(deposit_ix(
        &world,
        125,
        world.keys.vault_b,
        world.keys.source_b,
        world.keys.mint_b,
    ));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_b),
        VAULT_B_START - 260 + 125
    );
    let vault_a_before_zero = token_amount(&world.harness, &world.keys.vault_a);
    world.accept(deposit_ix(
        &world,
        0,
        world.keys.vault_a,
        world.keys.source_a,
        world.keys.mint_a,
    ));
    assert_eq!(
        token_amount(&world.harness, &world.keys.vault_a),
        vault_a_before_zero
    );

    let paid = expect_swap_ok(&flat_case());
    assert!(amount_of(&paid.vault_a_after) < amount_of(&paid.vault_a_before));
    assert!(amount_of(&paid.vault_b_after) > amount_of(&paid.vault_b_before));
    let mut other = flat_case();
    other.direction = 1;
    other.amount_in = 2_000;
    let paid = expect_swap_ok(&other);
    assert!(amount_of(&paid.vault_b_after) < amount_of(&paid.vault_b_before));
    assert!(amount_of(&paid.vault_a_after) > amount_of(&paid.vault_a_before));

    let mut above = flat_case();
    above.inventory_mark = above.vault_b + 100;
    assert_finished(&above, 2_000);
    let paid = expect_swap_ok(&above);
    assert_eq!(
        amount_of(&paid.vault_a_before) - amount_of(&paid.vault_a_after),
        2_000
    );
    let pool: Pool = try_pod_read_unaligned(&paid.pool_after.data).expect("pool");
    assert_eq!(pool.inventory_mark, above.inventory_mark);

    let mut overflow = flat_case();
    overflow.inventory_mark = (i64::MAX as u64) + 1;
    assert_forward_err(&overflow, propamm_core::CoreError::Overflow);
    expect_swap_error(&overflow, PropammError::QuoteFailed);
}

fn regime_rows() {
    let mut setup = flat_case();
    setup.published_raw = 2 * FP48_ONE;
    setup.live_raw = 3 * FP48_ONE;
    setup.phase = PoolPhase::Created.as_u64();
    assert_finished(&setup, 2_000);
    let paid = expect_swap_ok(&setup);
    assert_eq!(receipt_of(&paid).price.raw(), 2 * FP48_ONE);
    assert_eq!(receipt_of(&paid).quoted_output, 2_000);

    setup.phase = PoolPhase::DirectionScalesSet.as_u64();
    assert_finished(&setup, 2_000);
    let paid = expect_swap_ok(&setup);
    assert_eq!(receipt_of(&paid).price.raw(), 2 * FP48_ONE);

    let mut live = setup;
    live.phase = PoolPhase::LiveQuotes.as_u64();
    live.live_slot = SWAP_CLOCK;
    live.live_raw = 3 * FP48_ONE;
    assert_finished(&live, 3_000);
    let paid = expect_swap_ok(&live);
    assert_eq!(receipt_of(&paid).price.raw(), 3 * FP48_ONE);
    assert_eq!(receipt_of(&paid).quoted_output, 3_000);

    live.live_raw = 4 * FP48_ONE;
    assert_finished(&live, 4_000);
    let paid = expect_swap_ok(&live);
    assert_eq!(receipt_of(&paid).quoted_output, 4_000);

    live.live_raw = 0;
    assert_forward_err(&live, propamm_core::CoreError::NonPositivePrice);
    expect_swap_error(&live, PropammError::QuoteFailed);

    let mut armed = flat_case();
    armed.phase = PoolPhase::LiveQuotes.as_u64();
    armed.live_slot = 0;
    armed.live_raw = 3 * FP48_ONE;
    armed.published_raw = 2 * FP48_ONE;
    expect_swap_error(&armed, PropammError::LiveSlotZero);

    let mut setup_pool = open_setup();
    setup_pool.harness.warp_clock_slot(9).expect("warp");
    fund_swap_balances(&mut setup_pool);
    let (result, paid_published, _) = created_swap(&mut setup_pool, 1_000);
    assert_eq!(result, ProgramResult::Success);
    assert!(paid_published > 0);

    let mut other_published = fund_world(false);
    let request = base_request(
        &other_published.keys,
        Landing::Setup,
        4 * FP48_ONE,
        3 * FP48_ONE,
    );
    let instruction = create_instruction(
        &other_published,
        &request,
        other_published.keys.admin,
        false,
    );
    other_published.accept(instruction);
    fund_signer(
        &mut other_published.harness,
        other_published.keys.fallback,
        1_000_000,
    );
    other_published.harness.warp_clock_slot(9).expect("warp");
    fund_swap_balances(&mut other_published);
    let (result, paid_other, _) = created_swap(&mut other_published, 1_000);
    assert_eq!(result, ProgramResult::Success);
    assert_ne!(paid_published, paid_other);

    let mut live_pool = open_live(100);
    fund_swap_balances(&mut live_pool);
    let (result, paid_live, _) = created_swap(&mut live_pool, 1_000);
    assert_eq!(result, ProgramResult::Success);

    let mut same_live = fund_world(true);
    same_live.harness.warp_clock_slot(100).expect("warp");
    let request = base_request(&same_live.keys, Landing::Live, 4 * FP48_ONE, 3 * FP48_ONE);
    let instruction = create_instruction(&same_live, &request, same_live.keys.admin, true);
    same_live.accept(instruction);
    fund_signer(&mut same_live.harness, same_live.keys.fallback, 1_000_000);
    fund_swap_balances(&mut same_live);
    let (result, paid_same_live, _) = created_swap(&mut same_live, 1_000);
    assert_eq!(result, ProgramResult::Success);
    assert_eq!(paid_live, paid_same_live);

    let mut other_live = fund_world(true);
    other_live.harness.warp_clock_slot(100).expect("warp");
    let request = base_request(&other_live.keys, Landing::Live, 2 * FP48_ONE, 4 * FP48_ONE);
    let instruction = create_instruction(&other_live, &request, other_live.keys.admin, true);
    other_live.accept(instruction);
    fund_signer(&mut other_live.harness, other_live.keys.fallback, 1_000_000);
    fund_swap_balances(&mut other_live);
    let (result, paid_other_live, _) = created_swap(&mut other_live, 1_000);
    assert_eq!(result, ProgramResult::Success);
    assert_ne!(paid_live, paid_other_live);

    let mut advanced = open_setup();
    advanced.harness.warp_clock_slot(9).expect("warp");
    advanced.accept(direction_scales_ix(&advanced, 11, 12));
    advanced.accept(advance_ix(&advanced, 3 * FP48_ONE, 80));
    fund_swap_balances(&mut advanced);
    let before = snapshot(&advanced);
    let (result, _, _) = created_swap(&mut advanced, 1_000);
    assert_eq!(result, program_failure(PropammError::LiveSlotZero));
    assert_snapshot(&advanced, &before);
    advanced.accept(publish_ix(
        &advanced,
        &publish_request(81, 9, 4 * FP48_ONE, 1_000),
        advanced.keys.fallback,
    ));
    fund_swap_balances(&mut advanced);
    let (result, paid_advanced, _) = created_swap(&mut advanced, 1_000);
    assert_eq!(result, ProgramResult::Success);
    assert!(paid_advanced > 0);
}

fn band_rows() {
    let world = open_setup();
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);
    assert_eq!(pool.curve_bands()[0].low_edge, -2_000_000);
    assert_eq!(pool.curve_bands()[2].high_edge, 2_000_000);
    assert_eq!(pool.oracle_bands()[0].low_bound, 0);
    assert_eq!(pool.oracle_bands()[2].high_bound, 3_000_000);

    let mut rejected = fund_world(false);
    let mut request = base_request(&rejected.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    request.curve[0].coefficient = Fp48::new(-FP48_ONE);
    rejected.reject(
        PropammError::InvalidCurveBands,
        create_instruction(&rejected, &request, rejected.keys.admin, false),
    );
    request = base_request(&rejected.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    request.curve[1].mode = 4;
    rejected.reject(
        PropammError::InvalidMode,
        create_instruction(&rejected, &request, rejected.keys.admin, false),
    );
    request = base_request(&rejected.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    request.oracle[0].mode = 4;
    rejected.reject(
        PropammError::InvalidMode,
        create_instruction(&rejected, &request, rejected.keys.admin, false),
    );
    request = base_request(&rejected.keys, Landing::Setup, 2 * FP48_ONE, 3 * FP48_ONE);
    request.oracle[1].low_bound = 500_000;
    rejected.reject(
        PropammError::InvalidOracleBands,
        create_instruction(&rejected, &request, rejected.keys.admin, false),
    );

    let mut world = open_setup();
    let stranger = Pubkey::new_unique();
    fund_signer(&mut world.harness, stranger, 1_000_000);
    world.reject(
        PropammError::WrongAuthority,
        commit_curve_ix(&world, replacement_curve(1), stranger, false),
    );
    let mut bad = replacement_curve(1);
    bad[2].high_edge = 2_999_999;
    world.reject(
        PropammError::InvalidCurveBands,
        commit_curve_ix(&world, bad, world.keys.fallback, false),
    );
    world.reject(
        PropammError::CurveCheckFailed,
        commit_curve_ix(&world, replacement_curve(2), world.keys.fallback, false),
    );
    world.accept(commit_curve_ix(
        &world,
        replacement_curve(1),
        world.keys.fallback,
        false,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);
    assert_eq!(pool.curve_bands()[0].low_edge, -3_000_000);
    assert_eq!(pool.curve_bands()[2].high_edge, 3_000_000);

    world.accept(commit_curve_ix(
        &world,
        symmetric_curve(2),
        world.keys.fallback,
        true,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.curve_bands()[0].mode, 2);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);

    let mut forward = contiguous_oracle();
    forward[0].coefficient = Fp48::new(2 * FP48_ONE);
    forward[1].addition = Fp48::new(FP48_ONE);
    world.accept(commit_oracle_ix(
        &world,
        forward,
        world.keys.fallback,
        false,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.oracle_bands()[0].coefficient.raw(), 2 * FP48_ONE);
    assert_eq!(pool.oracle_bands()[1].addition.raw(), FP48_ONE);
    assert_eq!(pool.oracle_bands()[0].low_bound, 0);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);

    let mut bounds = forward;
    bounds[0].high_bound = 999_999;
    bounds[1].low_bound = 999_999;
    world.reject(
        PropammError::OracleFieldMustStay,
        commit_oracle_ix(&world, bounds, world.keys.fallback, false),
    );
    let mut mode_change = forward;
    mode_change[0].mode = 0;
    world.reject(
        PropammError::OracleFieldMustStay,
        commit_oracle_ix(&world, mode_change, world.keys.fallback, false),
    );
    let mut subtraction = forward;
    subtraction[0].subtraction = Fp48::new(1);
    world.reject(
        PropammError::OracleFieldMustStay,
        commit_oracle_ix(&world, subtraction, world.keys.fallback, false),
    );

    let mut backward = forward;
    backward[0].coefficient = Fp48::new(FP48_ONE / 2);
    world.reject(
        PropammError::CurveCheckFailed,
        commit_oracle_ix(&world, backward, world.keys.fallback, false),
    );
    world.accept(commit_oracle_ix(
        &world,
        backward,
        world.keys.fallback,
        true,
    ));
    let pool = read_pool(&world.harness, &world.keys.pool);
    assert_eq!(pool.oracle_bands()[0].coefficient.raw(), FP48_ONE / 2);
    assert_eq!(pool.phase().expect("phase"), PoolPhase::Created);

    let mut missing_curve = flat_case();
    missing_curve.quote = QuoteInstall::MissingCurve;
    assert_forward_err(&missing_curve, propamm_core::CoreError::MissingCurveBand);
    expect_swap_error(&missing_curve, PropammError::QuoteFailed);

    let mut missing_oracle = flat_case();
    missing_oracle.quote = QuoteInstall::MissingOracle;
    assert_forward_err(&missing_oracle, propamm_core::CoreError::MissingOracleBand);
    expect_swap_error(&missing_oracle, PropammError::QuoteFailed);

    let mut reverse_curve = section10_case();
    reverse_curve.quote = QuoteInstall::ReverseCurveMiss;
    assert_reverse_err(&reverse_curve, propamm_core::CoreError::ReverseBandMiss);
    expect_swap_error(&reverse_curve, PropammError::QuoteFailed);

    let mut reverse_oracle = section10_case();
    reverse_oracle.quote = QuoteInstall::ReverseOracleMiss;
    assert_reverse_err(&reverse_oracle, propamm_core::CoreError::ReverseBandMiss);
    expect_swap_error(&reverse_oracle, PropammError::QuoteFailed);
}

#[test]
fn matrix_14_1_all_rows() {
    phase_failures();
    phase_passes();
}

#[test]
fn matrix_14_2_all_rows() {
    authority_set_at_create();
}

#[test]
fn matrix_14_3_core_rows() {
    price_book_failures();
    price_book_passes();
    price_age_rows();
}

#[test]
fn matrix_14_5_core_rows() {
    settlement_rows();
}

#[test]
fn matrix_14_6_all_rows() {
    inventory_rows();
}

#[test]
fn matrix_14_12_all_rows() {
    regime_rows();
}

#[test]
fn matrix_14_13_all_rows() {
    band_rows();
}

#[test]
fn failed_transition_leaves_state() {
    phase_failures();
    price_book_failures();
    price_age_rows();
    settlement_rows();
    inventory_rows();
    regime_rows();
    band_rows();
}
