//! Negative account tests for the core instructions.
//!
//! Each case breaks one account check. The instruction fails, and the pool,
//! vaults, mints, and token accounts keep the lamports, owner, and data they
//! had when the instruction was submitted.

use std::path::PathBuf;

use bytemuck::{bytes_of, try_pod_read_unaligned, Pod};
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, sysvar_fixture,
    uninitialized_fixture, vault_fixture, AccountFixture, Harness, HarnessConfig, ProgramResult,
    MINT_ACCOUNT_LEN, TOKEN_ACCOUNT_LEN,
};
use pinocchio::error::ProgramError;
use pinocchio::Address;
use program::{
    pod, AdvanceToLiveQuotesRequest, CommitCurveRequest, CommitOracleRequest, CreateRequest,
    DepositRequest, Instruction, Pool, PropammError, PublishRequest, SetBaseAddendRequest,
    SetDirectionScalesRequest, SetLadderRequest, SetLateScaleRequest, SetQuoteDivisorRequest,
    WithdrawRequest, ADMIN_KEY, CREATE_REQUEST_LEN, LANDING_LIVE, LANDING_SETUP, POOL_SEED,
};
use propamm_core::{
    CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, CURVE_BAND_COUNT, FP48_ONE,
    LADDER_PAIR_COUNT, ORACLE_BAND_COUNT, TOKEN_ACCOUNT_AMOUNT_OFFSET,
};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, native_loader, system_program, sysvar};

const SETUP_WRITE_COUNT: u8 = 5;
const VAULT_AMOUNT: u64 = 1_000_000;
const SOURCE_AMOUNT: u64 = 800_000;
const USER_AMOUNT: u64 = 10_000;
const CLOCK_SLOT: u64 = 80;

const SWAP_POOL: usize = 1;
const SWAP_VAULT_A: usize = 2;
const SWAP_USER_TOKEN_A: usize = 4;
const SWAP_TOKEN_PROGRAM_A: usize = 8;
const SWAP_CLOCK: usize = 10;
const SWAP_INSTRUCTIONS: usize = 11;
const SWAP_LAST_RESTART: usize = 12;
const SWAP_SOURCE_AUTHORITY: usize = 13;

#[derive(Debug, PartialEq, Eq)]
struct Image {
    lamports: u64,
    owner: Pubkey,
    data: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Keys {
    admin: Pubkey,
    fallback: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    pool: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
    dest_a: Pubkey,
    dest_b: Pubkey,
    source: Pubkey,
    user: Pubkey,
    user_token_a: Pubkey,
    user_token_b: Pubkey,
    source_owner: Pubkey,
    stranger: Pubkey,
    empty_decoy: Pubkey,
    foreign_vault: Pubkey,
    token_program: Pubkey,
}

struct World {
    harness: Harness,
    keys: Keys,
    tracked: Vec<Pubkey>,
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

fn token_program_id() -> Pubkey {
    Pubkey::new_from_array(program::token_program_id().to_bytes())
}

fn token_2022_program_id() -> Pubkey {
    Pubkey::new_from_array(program::token_2022_program_id().to_bytes())
}

fn address_from_pubkey(key: Pubkey) -> Address {
    Address::new_from_array(key.to_bytes())
}

fn pubkey_from_address(address: &Address) -> Pubkey {
    Pubkey::new_from_array(address.to_bytes())
}

fn find_pda(seeds: &[&[u8]], program_id: &Pubkey) -> (Pubkey, u8) {
    let program = address_from_pubkey(*program_id);
    let (address, bump) = Address::try_find_program_address(seeds, &program).expect("pda");
    (pubkey_from_address(&address), bump)
}

fn image(world: &World, address: &Pubkey) -> Image {
    let account = world.harness.account(address).expect("funded account");
    Image {
        lamports: account.lamports,
        owner: account.owner,
        data: account.data.clone(),
    }
}

fn write_image(world: &mut World, address: Pubkey, image: &Image) {
    world.harness.fund(&AccountFixture::new(
        address,
        image.owner,
        image.lamports,
        image.data.clone(),
    ));
}

fn set_owner(world: &mut World, address: Pubkey, owner: Pubkey) {
    let current = image(world, &address);
    write_image(
        world,
        address,
        &Image {
            lamports: current.lamports,
            owner,
            data: current.data,
        },
    );
}

fn point_vault_a_at(world: &mut World, vault: Pubkey) {
    edit_pool(world, |pool| {
        pool.vault_a = pod::Address(address_from_pubkey(vault));
    });
}

fn edit_pool(world: &mut World, edit: impl FnOnce(&mut Pool)) {
    let current = image(world, &world.keys.pool);
    let mut pool: Pool = try_pod_read_unaligned(&current.data).expect("pool bytes");
    edit(&mut pool);
    write_image(
        world,
        world.keys.pool,
        &Image {
            lamports: current.lamports,
            owner: current.owner,
            data: bytes_of(&pool).to_vec(),
        },
    );
}

fn set_token_amount(world: &mut World, address: Pubkey, amount: u64) {
    let current = image(world, &address);
    let mut data = current.data;
    data[TOKEN_ACCOUNT_AMOUNT_OFFSET..TOKEN_ACCOUNT_AMOUNT_OFFSET + 8]
        .copy_from_slice(&amount.to_le_bytes());
    write_image(
        world,
        address,
        &Image {
            lamports: current.lamports,
            owner: current.owner,
            data,
        },
    );
}

fn pool_decoy(world: &mut World) -> Pubkey {
    let address = Pubkey::new_unique();
    let current = image(world, &world.keys.pool);
    write_image(world, address, &current);
    world.tracked.push(address);
    address
}

fn reject(world: &mut World, instruction: &SolanaInstruction, error: PropammError, label: &str) {
    let watched = world.tracked.clone();
    let mut before = Vec::with_capacity(watched.len());
    let mut index = 0usize;
    while index < watched.len() {
        before.push(image(world, &watched[index]));
        index += 1;
    }
    let result = world
        .harness
        .process_instruction(instruction)
        .expect(label)
        .program_result;
    assert_eq!(result, program_failure(error), "{label}");
    index = 0;
    while index < watched.len() {
        let after = image(world, &watched[index]);
        assert_eq!(after, before[index], "{label} changed account {index}");
        index += 1;
    }
}

fn accept(world: &mut World, instruction: &SolanaInstruction) {
    let result = world
        .harness
        .process_instruction(instruction)
        .expect("instruction submission")
        .program_result;
    assert_eq!(result, ProgramResult::Success);
}

fn instruction(
    program: Pubkey,
    discriminator: Instruction,
    body: &[u8],
    accounts: Vec<AccountMeta>,
) -> SolanaInstruction {
    let mut data = Vec::with_capacity(1 + body.len());
    data.push(discriminator.as_u8());
    data.extend_from_slice(body);
    SolanaInstruction::new_with_bytes(program, &data, accounts)
}

fn pod_body<T: Pod>(value: &T) -> Vec<u8> {
    bytes_of(value).to_vec()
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

fn symmetric_curve(mode: u8) -> [CurveBand; CURVE_BAND_COUNT] {
    [
        curve_band(-2_000_000, -1, mode, FP48_ONE),
        curve_band(0, 1_000_000, mode, FP48_ONE),
        curve_band(1_000_001, 2_000_000, mode, FP48_ONE),
    ]
}

fn contiguous_oracle() -> [OracleBand; ORACLE_BAND_COUNT] {
    [
        oracle_band(0, 1_000_000, 1, FP48_ONE, 0),
        oracle_band(1_000_000, 2_000_000, 1, FP48_ONE, 0),
        oracle_band(2_000_000, 3_000_000, 1, FP48_ONE, 0),
    ]
}

fn valid_ladder() -> [LadderPair; LADDER_PAIR_COUNT] {
    let mut ladder = [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT];
    let mut index = 0usize;
    while index < LADDER_PAIR_COUNT {
        ladder[index] = LadderPair {
            key: (index as u64) * 5_000,
            value: index as i64,
        };
        index += 1;
    }
    ladder
}

fn derive_keys(program_id: &Pubkey, token_program: Pubkey) -> Keys {
    let fallback = Pubkey::new_unique();
    let mint_a = Pubkey::new_unique();
    let mint_b = Pubkey::new_unique();
    let (pool, _) = find_pda(
        &[
            POOL_SEED,
            fallback.as_ref(),
            mint_b.as_ref(),
            mint_a.as_ref(),
        ],
        program_id,
    );
    let (vault_a, _) = find_pda(
        &[pool.as_ref(), token_program.as_ref(), mint_a.as_ref()],
        program_id,
    );
    let (vault_b, _) = find_pda(
        &[pool.as_ref(), token_program.as_ref(), mint_b.as_ref()],
        program_id,
    );
    Keys {
        admin: Pubkey::new_from_array(*ADMIN_KEY.as_array()),
        fallback,
        mint_a,
        mint_b,
        pool,
        vault_a,
        vault_b,
        dest_a: Pubkey::new_unique(),
        dest_b: Pubkey::new_unique(),
        source: Pubkey::new_unique(),
        user: Pubkey::new_unique(),
        user_token_a: Pubkey::new_unique(),
        user_token_b: Pubkey::new_unique(),
        source_owner: Pubkey::new_unique(),
        stranger: Pubkey::new_unique(),
        empty_decoy: Pubkey::new_unique(),
        foreign_vault: Pubkey::new_unique(),
        token_program,
    }
}

fn fund_signer(world: &mut World, key: Pubkey, lamports: u64) {
    world.harness.fund(
        &AccountFixture::new(key, system_program::id(), lamports, Vec::new())
            .with_signer(true)
            .with_writable(true),
    );
    world.tracked.push(key);
}

fn load_world(token_program: Pubkey) -> World {
    let program_id = Pubkey::new_unique();
    let harness = Harness::load(harness_config(program_id)).expect("program elf");
    let keys = derive_keys(&program_id, token_program);
    World {
        harness,
        keys,
        tracked: Vec::new(),
    }
}

fn fund_executables(world: &mut World) {
    world.harness.fund(&executable_program_fixture(
        token_program_id(),
        bpf_loader::id(),
        1,
    ));
    world.harness.fund(&executable_program_fixture(
        token_2022_program_id(),
        bpf_loader::id(),
        1,
    ));
    world.harness.fund(&executable_program_fixture(
        system_program::id(),
        native_loader::id(),
        1,
    ));
}

fn blank_world() -> World {
    let mut world = load_world(token_program_id());
    let keys = world.keys;
    let mint_lamports = world.harness.rent_exempt_lamports(MINT_ACCOUNT_LEN);
    fund_signer(&mut world, keys.admin, 10_000_000_000);
    fund_signer(&mut world, keys.fallback, 1_000_000);
    fund_signer(&mut world, keys.stranger, 1_000_000);
    world
        .harness
        .fund(&uninitialized_fixture(keys.pool, system_program::id()));
    world
        .harness
        .fund(&uninitialized_fixture(keys.vault_a, system_program::id()));
    world
        .harness
        .fund(&uninitialized_fixture(keys.vault_b, system_program::id()));
    world.harness.fund(&uninitialized_fixture(
        keys.empty_decoy,
        system_program::id(),
    ));
    world.harness.fund(&mint_fixture(
        keys.mint_a,
        keys.token_program,
        6,
        0,
        mint_lamports,
    ));
    world.harness.fund(&mint_fixture(
        keys.mint_b,
        keys.token_program,
        6,
        0,
        mint_lamports,
    ));
    fund_executables(&mut world);
    world.tracked.extend([
        keys.pool,
        keys.vault_a,
        keys.vault_b,
        keys.mint_a,
        keys.mint_b,
        keys.empty_decoy,
    ]);
    world
}

fn fund_token_account(
    world: &mut World,
    address: Pubkey,
    mint: Pubkey,
    token_owner: Pubkey,
    amount: u64,
) {
    let lamports = world.harness.rent_exempt_lamports(TOKEN_ACCOUNT_LEN);
    world.harness.fund(&vault_fixture(
        address,
        world.keys.token_program,
        mint,
        token_owner,
        amount,
        lamports,
    ));
    world.tracked.push(address);
}

fn ready_world() -> World {
    let mut world = blank_world();
    let keys = world.keys;
    let create = create_ix(&world, false, keys.admin);
    accept(&mut world, &create);
    set_token_amount(&mut world, keys.vault_a, VAULT_AMOUNT);
    set_token_amount(&mut world, keys.vault_b, VAULT_AMOUNT);
    fund_token_account(&mut world, keys.dest_a, keys.mint_a, keys.fallback, 50_000);
    fund_token_account(&mut world, keys.dest_b, keys.mint_b, keys.fallback, 50_000);
    fund_token_account(
        &mut world,
        keys.source,
        keys.mint_a,
        keys.fallback,
        SOURCE_AMOUNT,
    );
    fund_signer(&mut world, keys.user, 1_000_000);
    fund_signer(&mut world, keys.source_owner, 1_000_000);
    fund_token_account(
        &mut world,
        keys.user_token_a,
        keys.mint_a,
        keys.source_owner,
        USER_AMOUNT,
    );
    fund_token_account(
        &mut world,
        keys.user_token_b,
        keys.mint_b,
        keys.source_owner,
        USER_AMOUNT,
    );
    fund_token_account(
        &mut world,
        keys.foreign_vault,
        keys.mint_a,
        keys.source_owner,
        1,
    );
    world.harness.warp_clock_slot(CLOCK_SLOT).expect("warp");
    world
        .harness
        .set_last_restart_slot(1)
        .expect("last restart");
    world
}

fn create_request(keys: &Keys, live: bool) -> CreateRequest {
    CreateRequest {
        landing: if live { LANDING_LIVE } else { LANDING_SETUP },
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
        curve: symmetric_curve(1).map(pod::CurveBand),
        oracle: contiguous_oracle().map(pod::OracleBand),
        ladder: valid_ladder().map(pod::LadderPair),
        curve_threshold: 0,
    }
}

fn create_ix(world: &World, live: bool, admin: Pubkey) -> SolanaInstruction {
    let request = create_request(&world.keys, live);
    let mut body = vec![0u8; CREATE_REQUEST_LEN];
    program::encode_create_request(&request, &mut body).expect("encode create");
    let mut accounts = vec![
        AccountMeta::new(admin, true),
        AccountMeta::new(world.keys.pool, false),
        AccountMeta::new(world.keys.vault_a, false),
        AccountMeta::new(world.keys.vault_b, false),
        AccountMeta::new_readonly(world.keys.mint_a, false),
        AccountMeta::new_readonly(world.keys.mint_b, false),
        AccountMeta::new_readonly(world.keys.token_program, false),
        AccountMeta::new_readonly(world.keys.token_program, false),
        AccountMeta::new_readonly(system_program::id(), false),
    ];
    if live {
        accounts.push(AccountMeta::new_readonly(sysvar::clock::id(), false));
    }
    instruction(
        world.harness.program_id(),
        Instruction::CreatePool,
        &body,
        accounts,
    )
}

fn signer_and_pool(authority: Pubkey, pool: Pubkey) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(authority, true),
        AccountMeta::new(pool, false),
    ]
}

fn setup_ix(world: &World, kind: u8) -> SolanaInstruction {
    let program = world.harness.program_id();
    let accounts = signer_and_pool(world.keys.fallback, world.keys.pool);
    match kind {
        0 => {
            let body = pod_body(&SetBaseAddendRequest { value: 0x1_00ab });
            instruction(program, Instruction::SetBaseAddend, &body, accounts)
        }
        1 => {
            let body = pod_body(&SetLadderRequest {
                ladder: valid_ladder().map(pod::LadderPair),
            });
            instruction(program, Instruction::SetLadder, &body, accounts)
        }
        2 => {
            let body = pod_body(&SetLateScaleRequest { late_scale: 44 });
            instruction(program, Instruction::SetLateScale, &body, accounts)
        }
        3 => {
            let body = pod_body(&SetQuoteDivisorRequest {
                quote_divisor: 0x0000_0002_0000_0009,
            });
            instruction(program, Instruction::SetQuoteDivisor, &body, accounts)
        }
        _ => {
            let body = pod_body(&SetDirectionScalesRequest {
                direction_scale_0: 5,
                direction_scale_1: 6,
            });
            instruction(program, Instruction::SetDirectionScales, &body, accounts)
        }
    }
}

fn advance_ix(world: &World) -> SolanaInstruction {
    let body = pod_body(&AdvanceToLiveQuotesRequest {
        live_price: pod::Fp48(Fp48::new(3 * FP48_ONE)),
        quote_sequence: 8,
    });
    let mut accounts = signer_and_pool(world.keys.fallback, world.keys.pool);
    accounts.push(AccountMeta::new_readonly(sysvar::clock::id(), false));
    instruction(
        world.harness.program_id(),
        Instruction::AdvanceToLiveQuotes,
        &body,
        accounts,
    )
}

fn publish_ix(world: &World) -> SolanaInstruction {
    let body = pod_body(&PublishRequest {
        price: pod::Fp48(Fp48::new(2 * FP48_ONE)),
        inventory_mark: 1,
        sequence: 5,
        max_age: 40,
        deadline: 1_000,
        scale_coefficient: 11,
        late_scale: 13,
    });
    let mut accounts = signer_and_pool(world.keys.fallback, world.keys.pool);
    accounts.push(AccountMeta::new_readonly(sysvar::clock::id(), false));
    instruction(
        world.harness.program_id(),
        Instruction::PublishPrice,
        &body,
        accounts,
    )
}

fn clear_ix(world: &World) -> SolanaInstruction {
    instruction(
        world.harness.program_id(),
        Instruction::ClearQuoteSequence,
        &[],
        signer_and_pool(world.keys.fallback, world.keys.pool),
    )
}

fn commit_ix(world: &World, curve: bool, with_vaults: bool) -> SolanaInstruction {
    let mut accounts = signer_and_pool(world.keys.fallback, world.keys.pool);
    if with_vaults {
        accounts.push(AccountMeta::new_readonly(world.keys.vault_a, false));
        accounts.push(AccountMeta::new_readonly(world.keys.vault_b, false));
    }
    if curve {
        let body = pod_body(&CommitCurveRequest {
            curve: symmetric_curve(1).map(pod::CurveBand),
        });
        instruction(
            world.harness.program_id(),
            Instruction::CommitCurve,
            &body,
            accounts,
        )
    } else {
        let body = pod_body(&CommitOracleRequest {
            oracle: contiguous_oracle().map(pod::OracleBand),
        });
        instruction(
            world.harness.program_id(),
            Instruction::CommitOracle,
            &body,
            accounts,
        )
    }
}

fn withdraw_ix(world: &World) -> SolanaInstruction {
    let body = pod_body(&WithdrawRequest {
        amount_a: 1,
        amount_b: 1,
        inventory_mark: 1,
    });
    instruction(
        world.harness.program_id(),
        Instruction::Withdraw,
        &body,
        vec![
            AccountMeta::new_readonly(world.keys.fallback, true),
            AccountMeta::new(world.keys.pool, false),
            AccountMeta::new(world.keys.vault_a, false),
            AccountMeta::new(world.keys.vault_b, false),
            AccountMeta::new(world.keys.dest_a, false),
            AccountMeta::new(world.keys.dest_b, false),
            AccountMeta::new_readonly(world.keys.mint_a, false),
            AccountMeta::new_readonly(world.keys.mint_b, false),
            AccountMeta::new_readonly(world.keys.token_program, false),
            AccountMeta::new_readonly(world.keys.token_program, false),
        ],
    )
}

fn deposit_ix(world: &World) -> SolanaInstruction {
    let body = pod_body(&DepositRequest { amount: 1 });
    instruction(
        world.harness.program_id(),
        Instruction::Deposit,
        &body,
        vec![
            AccountMeta::new_readonly(world.keys.fallback, true),
            AccountMeta::new(world.keys.pool, false),
            AccountMeta::new(world.keys.vault_a, false),
            AccountMeta::new(world.keys.source, false),
            AccountMeta::new_readonly(world.keys.mint_a, false),
            AccountMeta::new_readonly(world.keys.token_program, false),
        ],
    )
}

fn swap_ix(world: &World) -> SolanaInstruction {
    let mut data = Vec::with_capacity(10);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&1_000u64.to_le_bytes());
    data.push(0);
    let keys = &world.keys;
    SolanaInstruction::new_with_bytes(
        world.harness.program_id(),
        &data,
        vec![
            AccountMeta::new_readonly(keys.user, false),
            AccountMeta::new(keys.pool, false),
            AccountMeta::new(keys.vault_a, false),
            AccountMeta::new(keys.vault_b, false),
            AccountMeta::new(keys.user_token_a, false),
            AccountMeta::new(keys.user_token_b, false),
            AccountMeta::new_readonly(keys.mint_a, false),
            AccountMeta::new_readonly(keys.mint_b, false),
            AccountMeta::new_readonly(keys.token_program, false),
            AccountMeta::new_readonly(keys.token_program, false),
            AccountMeta::new_readonly(sysvar::clock::id(), false),
            AccountMeta::new_readonly(sysvar::instructions::id(), false),
            AccountMeta::new_readonly(sysvar::last_restart_slot::id(), false),
            AccountMeta::new_readonly(keys.source_owner, true),
        ],
    )
}

fn restore_pool(world: &mut World, saved: &Image) {
    write_image(world, world.keys.pool, saved);
}

#[test]
fn neg_create_wrong_admin() {
    let mut world = blank_world();
    let keys = world.keys;
    let ix = create_ix(&world, false, keys.stranger);
    reject(
        &mut world,
        &ix,
        PropammError::NotAdmin,
        "create wrong admin",
    );
}

#[test]
fn neg_create_account_checks() {
    let mut world = blank_world();
    let keys = world.keys;

    let mut missing = create_ix(&world, false, keys.admin);
    missing.accounts[0].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "create missing admin signer",
    );

    let mut admin_readonly = create_ix(&world, false, keys.admin);
    admin_readonly.accounts[0].is_writable = false;
    reject(
        &mut world,
        &admin_readonly,
        PropammError::AccountNotWritable,
        "create admin not writable",
    );

    let mut pool_readonly = create_ix(&world, false, keys.admin);
    pool_readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &pool_readonly,
        PropammError::AccountNotWritable,
        "create pool not writable",
    );

    let mut vault_readonly = create_ix(&world, false, keys.admin);
    vault_readonly.accounts[2].is_writable = false;
    reject(
        &mut world,
        &vault_readonly,
        PropammError::AccountNotWritable,
        "create vault not writable",
    );

    let mut wrong_pool = create_ix(&world, false, keys.admin);
    wrong_pool.accounts[1].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_pool,
        PropammError::WrongPoolPda,
        "create wrong pool pda",
    );

    let mut wrong_vault = create_ix(&world, false, keys.admin);
    wrong_vault.accounts[2].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_vault,
        PropammError::WrongVaultPda,
        "create wrong vault pda",
    );

    let mut wrong_program = create_ix(&world, false, keys.admin);
    wrong_program.accounts[6].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_program,
        PropammError::WrongTokenProgram,
        "create wrong token program",
    );

    let saved_mint = image(&world, &keys.mint_a);
    set_owner(&mut world, keys.mint_a, system_program::id());
    let wrong_mint_owner = create_ix(&world, false, keys.admin);
    reject(
        &mut world,
        &wrong_mint_owner,
        PropammError::WrongMintOwner,
        "create wrong mint owner",
    );
    write_image(&mut world, keys.mint_a, &saved_mint);

    let mut wrong_clock = create_ix(&world, true, keys.admin);
    let clock_index = wrong_clock.accounts.len() - 1;
    wrong_clock.accounts[clock_index].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_clock,
        PropammError::WrongClockSysvar,
        "create wrong clock",
    );

    let mut missing_clock = create_ix(&world, true, keys.admin);
    missing_clock.accounts.pop();
    reject(
        &mut world,
        &missing_clock,
        PropammError::ClockMissing,
        "create missing clock",
    );

    let mut wrong_mint = create_ix(&world, false, keys.admin);
    wrong_mint.accounts[4].pubkey = keys.mint_b;
    reject(
        &mut world,
        &wrong_mint,
        PropammError::WrongMint,
        "create mint does not match request",
    );

    let mut wrong_system = create_ix(&world, false, keys.admin);
    wrong_system.accounts[8].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_system,
        PropammError::WrongSystemProgram,
        "create wrong system program",
    );
}

#[test]
fn neg_setup_write_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;
    let mut kind = 0u8;
    while kind < SETUP_WRITE_COUNT {
        let mut missing = setup_ix(&world, kind);
        missing.accounts[0].is_signer = false;
        reject(
            &mut world,
            &missing,
            PropammError::AccountNotSigner,
            "setup write missing signer",
        );

        let mut wrong_authority = setup_ix(&world, kind);
        wrong_authority.accounts[0].pubkey = keys.stranger;
        reject(
            &mut world,
            &wrong_authority,
            PropammError::WrongAuthority,
            "setup write wrong authority",
        );

        let mut readonly = setup_ix(&world, kind);
        readonly.accounts[1].is_writable = false;
        reject(
            &mut world,
            &readonly,
            PropammError::AccountNotWritable,
            "setup write pool not writable",
        );

        let saved = image(&world, &keys.pool);
        set_owner(&mut world, keys.pool, system_program::id());
        let wrong_owner = setup_ix(&world, kind);
        reject(
            &mut world,
            &wrong_owner,
            PropammError::WrongPoolOwner,
            "setup write wrong owner",
        );
        restore_pool(&mut world, &saved);

        edit_pool(&mut world, |pool| {
            pool.discriminator = pod::AccountDiscriminator(2);
        });
        let wrong_tag = setup_ix(&world, kind);
        reject(
            &mut world,
            &wrong_tag,
            PropammError::WrongPoolTypeTag,
            "setup write wrong type tag",
        );
        restore_pool(&mut world, &saved);

        let decoy = pool_decoy(&mut world);
        let mut wrong_pda = setup_ix(&world, kind);
        wrong_pda.accounts[1].pubkey = decoy;
        reject(
            &mut world,
            &wrong_pda,
            PropammError::WrongPoolPda,
            "setup write wrong pool pda",
        );

        kind += 1;
    }
}

#[test]
fn neg_advance_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut missing = advance_ix(&world);
    missing.accounts[0].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "advance missing signer",
    );

    let mut wrong_authority = advance_ix(&world);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        "advance wrong authority",
    );

    let mut readonly = advance_ix(&world);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "advance pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = advance_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "advance wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = advance_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "advance wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = advance_ix(&world);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(
        &mut world,
        &wrong_pda,
        PropammError::WrongPoolPda,
        "advance wrong pool pda",
    );

    let mut wrong_clock = advance_ix(&world);
    wrong_clock.accounts[2].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_clock,
        PropammError::WrongClockSysvar,
        "advance wrong clock",
    );

    let mut missing_clock = advance_ix(&world);
    missing_clock.accounts.pop();
    reject(
        &mut world,
        &missing_clock,
        PropammError::ClockMissing,
        "advance missing clock",
    );
}

#[test]
fn neg_publish_missing_authority() {
    let mut world = ready_world();
    let mut ix = publish_ix(&world);
    ix.accounts[0].is_signer = false;
    reject(
        &mut world,
        &ix,
        PropammError::AccountNotSigner,
        "publish missing authority",
    );
}

#[test]
fn neg_publish_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut wrong_authority = publish_ix(&world);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        "publish wrong authority",
    );

    let mut readonly = publish_ix(&world);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "publish pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = publish_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "publish wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = publish_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "publish wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = publish_ix(&world);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(
        &mut world,
        &wrong_pda,
        PropammError::WrongPoolPda,
        "publish wrong pool pda",
    );

    let mut wrong_clock = publish_ix(&world);
    wrong_clock.accounts[2].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_clock,
        PropammError::WrongClockSysvar,
        "publish wrong clock",
    );

    let mut missing_clock = publish_ix(&world);
    missing_clock.accounts.pop();
    reject(
        &mut world,
        &missing_clock,
        PropammError::ClockMissing,
        "publish missing clock",
    );
}

#[test]
fn neg_clear_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut missing = clear_ix(&world);
    missing.accounts[0].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "clear missing signer",
    );

    let mut wrong_authority = clear_ix(&world);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        "clear wrong authority",
    );

    let mut readonly = clear_ix(&world);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "clear pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = clear_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "clear wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = clear_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "clear wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = clear_ix(&world);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(
        &mut world,
        &wrong_pda,
        PropammError::WrongPoolPda,
        "clear wrong pool pda",
    );
}

fn commit_account_checks(curve: bool) {
    let mut world = ready_world();
    let keys = world.keys;
    let label = if curve {
        "commit curve"
    } else {
        "commit oracle"
    };

    let mut missing = commit_ix(&world, curve, false);
    missing.accounts[0].is_signer = false;
    reject(&mut world, &missing, PropammError::AccountNotSigner, label);

    let mut wrong_authority = commit_ix(&world, curve, false);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        label,
    );

    let mut readonly = commit_ix(&world, curve, false);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        label,
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = commit_ix(&world, curve, false);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        label,
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = commit_ix(&world, curve, false);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        label,
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = commit_ix(&world, curve, false);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(&mut world, &wrong_pda, PropammError::WrongPoolPda, label);

    let mut wrong_vault = commit_ix(&world, curve, true);
    wrong_vault.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault,
        PropammError::WrongVaultAddress,
        label,
    );

    point_vault_a_at(&mut world, keys.foreign_vault);
    let mut wrong_vault_pda = commit_ix(&world, curve, true);
    wrong_vault_pda.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault_pda,
        PropammError::WrongVaultPda,
        label,
    );
    restore_pool(&mut world, &saved);

    let saved_vault = image(&world, &keys.vault_a);
    set_owner(&mut world, keys.vault_a, system_program::id());
    let wrong_program = commit_ix(&world, curve, true);
    reject(
        &mut world,
        &wrong_program,
        PropammError::WrongTokenAccountOwner,
        label,
    );
    write_image(&mut world, keys.vault_a, &saved_vault);
}

#[test]
fn neg_commit_curve_account_checks() {
    commit_account_checks(true);
}

#[test]
fn neg_commit_oracle_account_checks() {
    commit_account_checks(false);
}

#[test]
fn neg_withdraw_wrong_token_program() {
    let mut world = ready_world();
    let keys = world.keys;
    let mut ix = withdraw_ix(&world);
    ix.accounts[8].pubkey = keys.stranger;
    reject(
        &mut world,
        &ix,
        PropammError::WrongTokenProgram,
        "withdraw wrong token program",
    );
}

#[test]
fn neg_withdraw_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut missing = withdraw_ix(&world);
    missing.accounts[0].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "withdraw missing signer",
    );

    let mut wrong_authority = withdraw_ix(&world);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        "withdraw wrong authority",
    );

    let mut readonly = withdraw_ix(&world);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "withdraw pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = withdraw_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "withdraw wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = withdraw_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "withdraw wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = withdraw_ix(&world);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(
        &mut world,
        &wrong_pda,
        PropammError::WrongPoolPda,
        "withdraw wrong pool pda",
    );

    let mut wrong_vault = withdraw_ix(&world);
    wrong_vault.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault,
        PropammError::WrongVault,
        "withdraw wrong vault",
    );

    let mut vault_readonly = withdraw_ix(&world);
    vault_readonly.accounts[2].is_writable = false;
    reject(
        &mut world,
        &vault_readonly,
        PropammError::TokenAccountNotWritable,
        "withdraw vault not writable",
    );

    let mut dest_readonly = withdraw_ix(&world);
    dest_readonly.accounts[4].is_writable = false;
    reject(
        &mut world,
        &dest_readonly,
        PropammError::TokenAccountNotWritable,
        "withdraw destination not writable",
    );

    point_vault_a_at(&mut world, keys.foreign_vault);
    let mut wrong_vault_pda = withdraw_ix(&world);
    wrong_vault_pda.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault_pda,
        PropammError::WrongVaultPda,
        "withdraw wrong vault pda",
    );
    restore_pool(&mut world, &saved);
}

#[test]
fn neg_deposit_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut missing = deposit_ix(&world);
    missing.accounts[0].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "deposit missing signer",
    );

    let mut wrong_authority = deposit_ix(&world);
    wrong_authority.accounts[0].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_authority,
        PropammError::WrongAuthority,
        "deposit wrong authority",
    );

    let mut readonly = deposit_ix(&world);
    readonly.accounts[1].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "deposit pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = deposit_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "deposit wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = deposit_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "deposit wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let decoy = pool_decoy(&mut world);
    let mut wrong_pda = deposit_ix(&world);
    wrong_pda.accounts[1].pubkey = decoy;
    reject(
        &mut world,
        &wrong_pda,
        PropammError::WrongPoolPda,
        "deposit wrong pool pda",
    );

    let mut wrong_vault = deposit_ix(&world);
    wrong_vault.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault,
        PropammError::WrongVault,
        "deposit wrong vault",
    );

    let mut vault_readonly = deposit_ix(&world);
    vault_readonly.accounts[2].is_writable = false;
    reject(
        &mut world,
        &vault_readonly,
        PropammError::TokenAccountNotWritable,
        "deposit vault not writable",
    );

    let mut source_readonly = deposit_ix(&world);
    source_readonly.accounts[3].is_writable = false;
    reject(
        &mut world,
        &source_readonly,
        PropammError::TokenAccountNotWritable,
        "deposit source not writable",
    );

    let mut source_is_vault = deposit_ix(&world);
    source_is_vault.accounts[3].pubkey = keys.vault_b;
    reject(
        &mut world,
        &source_is_vault,
        PropammError::SourceIsVault,
        "deposit source is vault",
    );

    let mut wrong_program = deposit_ix(&world);
    wrong_program.accounts[5].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_program,
        PropammError::WrongTokenProgram,
        "deposit wrong token program",
    );

    point_vault_a_at(&mut world, keys.foreign_vault);
    let mut wrong_vault_pda = deposit_ix(&world);
    wrong_vault_pda.accounts[2].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault_pda,
        PropammError::WrongVaultPda,
        "deposit wrong vault pda",
    );
    restore_pool(&mut world, &saved);
}

#[test]
fn neg_swap_wrong_pool_pda() {
    let mut world = ready_world();
    let decoy = pool_decoy(&mut world);
    let mut ix = swap_ix(&world);
    ix.accounts[SWAP_POOL].pubkey = decoy;
    reject(
        &mut world,
        &ix,
        PropammError::WrongPoolPda,
        "swap wrong pool pda",
    );
}

#[test]
fn neg_swap_wrong_vault() {
    let mut world = ready_world();
    let keys = world.keys;
    let mut ix = swap_ix(&world);
    ix.accounts[SWAP_VAULT_A].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &ix,
        PropammError::WrongVaultAddress,
        "swap wrong vault",
    );
}

#[test]
fn neg_swap_wrong_clock() {
    let mut world = ready_world();
    let keys = world.keys;
    let mut ix = swap_ix(&world);
    ix.accounts[SWAP_CLOCK].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &ix,
        PropammError::WrongClockSysvar,
        "swap wrong clock",
    );
}

#[test]
fn neg_swap_wrong_instructions_sysvar() {
    let mut world = ready_world();
    let keys = world.keys;
    let mut ix = swap_ix(&world);
    ix.accounts[SWAP_INSTRUCTIONS].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &ix,
        PropammError::WrongInstructionsSysvar,
        "swap wrong instructions sysvar",
    );
}

#[test]
fn neg_swap_account_checks() {
    let mut world = ready_world();
    let keys = world.keys;

    let mut readonly = swap_ix(&world);
    readonly.accounts[SWAP_POOL].is_writable = false;
    reject(
        &mut world,
        &readonly,
        PropammError::AccountNotWritable,
        "swap pool not writable",
    );

    let saved = image(&world, &keys.pool);
    set_owner(&mut world, keys.pool, system_program::id());
    let wrong_owner = swap_ix(&world);
    reject(
        &mut world,
        &wrong_owner,
        PropammError::WrongPoolOwner,
        "swap wrong owner",
    );
    restore_pool(&mut world, &saved);

    edit_pool(&mut world, |pool| {
        pool.discriminator = pod::AccountDiscriminator(2);
    });
    let wrong_tag = swap_ix(&world);
    reject(
        &mut world,
        &wrong_tag,
        PropammError::WrongPoolTypeTag,
        "swap wrong type tag",
    );
    restore_pool(&mut world, &saved);

    let mut vault_readonly = swap_ix(&world);
    vault_readonly.accounts[SWAP_VAULT_A].is_writable = false;
    reject(
        &mut world,
        &vault_readonly,
        PropammError::AccountNotWritable,
        "swap vault not writable",
    );

    point_vault_a_at(&mut world, keys.foreign_vault);
    let mut wrong_vault_pda = swap_ix(&world);
    wrong_vault_pda.accounts[SWAP_VAULT_A].pubkey = keys.foreign_vault;
    reject(
        &mut world,
        &wrong_vault_pda,
        PropammError::WrongVaultPda,
        "swap wrong vault pda",
    );
    restore_pool(&mut world, &saved);

    // The vault PDA is seeded by the token program, so a foreign program fails there.
    let mut wrong_program = swap_ix(&world);
    wrong_program.accounts[SWAP_TOKEN_PROGRAM_A].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_program,
        PropammError::WrongVaultPda,
        "swap wrong token program",
    );

    let saved_mint = image(&world, &keys.mint_a);
    set_owner(&mut world, keys.mint_a, system_program::id());
    let wrong_mint_owner = swap_ix(&world);
    reject(
        &mut world,
        &wrong_mint_owner,
        PropammError::WrongMintOwner,
        "swap wrong mint owner",
    );
    write_image(&mut world, keys.mint_a, &saved_mint);

    let mut user_readonly = swap_ix(&world);
    user_readonly.accounts[SWAP_USER_TOKEN_A].is_writable = false;
    reject(
        &mut world,
        &user_readonly,
        PropammError::TokenAccountNotWritable,
        "swap user token not writable",
    );

    let saved_user = image(&world, &keys.user_token_a);
    set_owner(&mut world, keys.user_token_a, system_program::id());
    let wrong_user_owner = swap_ix(&world);
    reject(
        &mut world,
        &wrong_user_owner,
        PropammError::WrongTokenAccountOwner,
        "swap wrong user token owner",
    );
    write_image(&mut world, keys.user_token_a, &saved_user);

    let mut missing = swap_ix(&world);
    missing.accounts[SWAP_SOURCE_AUTHORITY].is_signer = false;
    reject(
        &mut world,
        &missing,
        PropammError::AccountNotSigner,
        "swap missing source signer",
    );

    let mut wrong_source = swap_ix(&world);
    wrong_source.accounts[SWAP_SOURCE_AUTHORITY].pubkey = keys.stranger;
    reject(
        &mut world,
        &wrong_source,
        PropammError::WrongSourceOwner,
        "swap wrong source authority",
    );

    let mut wrong_restart = swap_ix(&world);
    wrong_restart.accounts[SWAP_LAST_RESTART].pubkey = keys.empty_decoy;
    reject(
        &mut world,
        &wrong_restart,
        PropammError::WrongLastRestartSysvar,
        "swap wrong last-restart sysvar",
    );
}

fn fund_sysvar_record(world: &mut World, address: Pubkey, data: Vec<u8>) {
    world
        .harness
        .fund(&sysvar_fixture(address, sysvar::id(), 1, data));
}

#[test]
fn neg_clock_record_too_short() {
    let mut create_world = blank_world();
    fund_sysvar_record(&mut create_world, sysvar::clock::id(), vec![1, 2, 3, 4]);
    let create = create_ix(&create_world, true, create_world.keys.admin);
    reject(
        &mut create_world,
        &create,
        PropammError::WrongClockSysvar,
        "create short clock",
    );

    let mut publish_world = ready_world();
    fund_sysvar_record(&mut publish_world, sysvar::clock::id(), vec![1, 2, 3, 4]);
    let publish = publish_ix(&publish_world);
    reject(
        &mut publish_world,
        &publish,
        PropammError::WrongClockSysvar,
        "publish short clock",
    );

    let mut advance_world = ready_world();
    fund_sysvar_record(&mut advance_world, sysvar::clock::id(), vec![1, 2, 3, 4]);
    let advance = advance_ix(&advance_world);
    reject(
        &mut advance_world,
        &advance,
        PropammError::WrongClockSysvar,
        "advance short clock",
    );

    let mut swap_world = ready_world();
    fund_sysvar_record(&mut swap_world, sysvar::clock::id(), vec![1, 2, 3, 4]);
    let swap = swap_ix(&swap_world);
    reject(
        &mut swap_world,
        &swap,
        PropammError::WrongClockSysvar,
        "swap short clock",
    );
}

#[test]
fn neg_swap_last_restart_record_length() {
    let mut world = ready_world();
    fund_sysvar_record(
        &mut world,
        sysvar::last_restart_slot::id(),
        vec![1, 2, 3, 4],
    );
    let short = swap_ix(&world);
    reject(
        &mut world,
        &short,
        PropammError::InvalidLastRestartSysvar,
        "swap short last restart",
    );

    fund_sysvar_record(&mut world, sysvar::last_restart_slot::id(), vec![0u8; 16]);
    let long = swap_ix(&world);
    reject(
        &mut world,
        &long,
        PropammError::InvalidLastRestartSysvar,
        "swap long last restart",
    );
}

#[test]
fn neg_commit_rejects_single_vault() {
    let mut world = ready_world();
    let mut curve = commit_ix(&world, true, true);
    curve.accounts.pop();
    reject(
        &mut world,
        &curve,
        PropammError::CommitAccountsMissing,
        "commit curve one vault",
    );

    let mut oracle = commit_ix(&world, false, true);
    oracle.accounts.pop();
    reject(
        &mut world,
        &oracle,
        PropammError::CommitAccountsMissing,
        "commit oracle one vault",
    );
}
