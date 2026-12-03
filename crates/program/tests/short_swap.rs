//! Mollusk acceptance tests for short-swap quote, settlement, and receipt.
//!
//! Direction 0 pays vault A and collects vault B. Direction 1 pays vault B and
//! collects vault A. The receipt stores the user, the price, the direction,
//! the input amount, and the quoted output. A failed quote or a failed pull
//! leaves every balance where it started.

use std::path::PathBuf;

use bytemuck::{bytes_of, try_pod_read_unaligned, Zeroable};
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, program_account_fixture,
    record_measurement, vault_fixture, AccountDiscriminator, AccountFixture, CuReport, Harness,
    HarnessConfig, ProgramResult, POOL_ACCOUNT_LEN, SHORT_SWAP_DIRECTION_0, SHORT_SWAP_DIRECTION_1,
};
use pinocchio::Address;
use program::{pod, Instruction, Pool, PropammError};
use propamm_core::{CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, FP48_ONE};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, sysvar};

const CLOCK_SLOT: u64 = 100;
const QUOTE_SLOT: u64 = 100;
const LAST_RESTART_SLOT: u64 = 40;
const MAX_AGE: u64 = 20;

struct SwapSpec {
    direction: u8,
    amount_in: u64,
    vault_a: u64,
    vault_b: u64,
    user_a: u64,
    user_b: u64,
    quote: QuoteShape,
    /// Source token owner and the pull authority are the pool address.
    pool_owns_source: bool,
    /// Source token delegate is the pool address. The owner still signs.
    pool_is_delegate: bool,
    /// Append one extra body byte, which a minimum-out field would occupy.
    extra_body_byte: bool,
}

enum QuoteShape {
    Flat,
    Section10,
    NonPositivePrice,
    /// Vault B starts equal to the inventory mark, with a live identity curve.
    OnMark,
}

struct SwapOutcome {
    result: ProgramResult,
    vault_a_before: u64,
    vault_b_before: u64,
    vault_a_after: u64,
    vault_b_after: u64,
    user_a_before: u64,
    user_b_before: u64,
    user_a_after: u64,
    user_b_after: u64,
    pool_before: Vec<u8>,
    pool_after: Vec<u8>,
    user: Pubkey,
    compute_units: u64,
}

fn flat_spec(direction: u8, amount_in: u64) -> SwapSpec {
    SwapSpec {
        direction,
        amount_in,
        vault_a: 20_000_000,
        vault_b: 5_000_000,
        user_a: 10_000_000,
        user_b: 10_000_000,
        quote: QuoteShape::Flat,
        pool_owns_source: false,
        pool_is_delegate: false,
        extra_body_byte: false,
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

struct SwapParties {
    program_id: Pubkey,
    fallback: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    user: Pubkey,
    source_owner: Pubkey,
}

fn unique_parties() -> SwapParties {
    SwapParties {
        program_id: Pubkey::new_unique(),
        fallback: Pubkey::new_unique(),
        mint_a: Pubkey::new_unique(),
        mint_b: Pubkey::new_unique(),
        user: Pubkey::new_unique(),
        source_owner: Pubkey::new_unique(),
    }
}

fn fixture_pubkey(tag: u8) -> Pubkey {
    let mut bytes = [0u8; 32];
    bytes[0] = tag;
    Pubkey::new_from_array(bytes)
}

fn measurement_parties() -> SwapParties {
    SwapParties {
        program_id: fixture_pubkey(1),
        fallback: fixture_pubkey(2),
        mint_a: fixture_pubkey(3),
        mint_b: fixture_pubkey(4),
        user: fixture_pubkey(5),
        source_owner: fixture_pubkey(6),
    }
}

fn run_swap(spec: &SwapSpec) -> SwapOutcome {
    run_swap_with(spec, &unique_parties())
}

fn run_swap_with(spec: &SwapSpec, parties: &SwapParties) -> SwapOutcome {
    let program_id = parties.program_id;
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
    harness.warp_clock_slot(CLOCK_SLOT).expect("clock warp");
    harness
        .set_last_restart_slot(LAST_RESTART_SLOT)
        .expect("last restart");

    let fallback = parties.fallback;
    let mint_a_key = parties.mint_a;
    let mint_b_key = parties.mint_b;
    let user_key = parties.user;
    let source_owner = parties.source_owner;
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
    let token_owner = if spec.pool_owns_source {
        pool_key
    } else {
        source_owner
    };

    let pool_lamports = harness.rent_exempt_lamports(POOL_ACCOUNT_LEN);
    let mint_lamports = harness.rent_exempt_lamports(harness::MINT_ACCOUNT_LEN);
    let token_lamports = harness.rent_exempt_lamports(harness::TOKEN_ACCOUNT_LEN);
    let empty_lamports = harness.rent_exempt_lamports(0);

    let mut pool_account = Pool::zeroed();
    pool_account.discriminator = pod::AccountDiscriminator(AccountDiscriminator::Pool.as_u8());
    pool_account.bump = pool_bump;
    pool_account.authority = pod::Address(address_from_pubkey(&fallback));
    pool_account.mint_a = pod::Address(address_from_pubkey(&mint_a_key));
    pool_account.mint_b = pod::Address(address_from_pubkey(&mint_b_key));
    pool_account.vault_a = pod::Address(address_from_pubkey(&vault_a_key));
    pool_account.vault_b = pod::Address(address_from_pubkey(&vault_b_key));
    pool_account.live_slot = 0;
    pool_account.max_age = MAX_AGE;
    pool_account.quote_slot = QUOTE_SLOT;
    pool_account.phase = pod::PoolPhase(0);
    install_quote(&mut pool_account, &spec.quote);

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
        spec.vault_a,
        token_lamports,
    );
    let vault_b = vault_fixture(
        vault_b_key,
        token_program,
        mint_b_key,
        pool_key,
        spec.vault_b,
        token_lamports,
    );
    let mut user_token_a = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_a_key,
        token_owner,
        spec.user_a,
        token_lamports,
    );
    let mut user_token_b = vault_fixture(
        Pubkey::new_unique(),
        token_program,
        mint_b_key,
        token_owner,
        spec.user_b,
        token_lamports,
    );
    if spec.pool_is_delegate {
        write_delegate(&mut user_token_a, &pool_key);
        write_delegate(&mut user_token_b, &pool_key);
    }
    let user = AccountFixture::new(user_key, system_program(), empty_lamports, Vec::new());
    let source_authority =
        AccountFixture::new(source_owner, system_program(), empty_lamports, Vec::new())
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
    if !spec.pool_owns_source {
        harness.fund(&source_authority);
    }
    harness.fund(&token_program_account);

    let authority_meta = if spec.pool_owns_source {
        AccountMeta {
            pubkey: pool_key,
            is_signer: true,
            is_writable: true,
        }
    } else {
        source_authority.meta()
    };
    let metas = vec![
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
        AccountMeta::new_readonly(sysvar::instructions::id(), false),
        AccountMeta::new_readonly(sysvar::last_restart_slot::id(), false),
        authority_meta,
    ];

    let pool_before = harness
        .account(&pool_key)
        .expect("pool funded")
        .data
        .clone();
    let vault_a_before = token_amount(&harness, &vault_a_key);
    let vault_b_before = token_amount(&harness, &vault_b_key);
    let user_a_before = token_amount(&harness, &user_token_a.address);
    let user_b_before = token_amount(&harness, &user_token_b.address);

    let mut data = Vec::with_capacity(11);
    data.push(Instruction::ShortSwap.as_u8());
    data.extend_from_slice(&spec.amount_in.to_le_bytes());
    data.push(spec.direction);
    if spec.extra_body_byte {
        data.push(0);
    }
    let instruction = SolanaInstruction::new_with_bytes(program_id, &data, metas);
    let result = harness
        .process_instruction(&instruction)
        .expect("instruction submission");

    SwapOutcome {
        result: result.program_result,
        vault_a_before,
        vault_b_before,
        vault_a_after: token_amount(&harness, &vault_a_key),
        vault_b_after: token_amount(&harness, &vault_b_key),
        user_a_before,
        user_b_before,
        user_a_after: token_amount(&harness, &user_token_a.address),
        user_b_after: token_amount(&harness, &user_token_b.address),
        pool_before,
        pool_after: harness
            .account(&pool_key)
            .expect("pool post-state")
            .data
            .clone(),
        user: user_key,
        compute_units: result.compute_units_consumed,
    }
}

fn install_quote(pool: &mut Pool, shape: &QuoteShape) {
    pool.published_price = pod::Fp48(match shape {
        QuoteShape::NonPositivePrice => Fp48::ZERO,
        QuoteShape::Flat | QuoteShape::Section10 | QuoteShape::OnMark => Fp48::new(2 * FP48_ONE),
    });
    pool.divisors = pod::DivisorPair(match shape {
        QuoteShape::Section10 => DivisorPair {
            first: 1i64 << 33,
            second: 1i64 << 33,
        },
        QuoteShape::Flat | QuoteShape::NonPositivePrice | QuoteShape::OnMark => DivisorPair {
            first: 1,
            second: 1,
        },
    });
    pool.scale_coefficient = 1_000;
    if matches!(shape, QuoteShape::Section10) {
        pool.inventory_mark = 1_000_000;
        pool.curve_threshold = 1_000_000;
    }
    if matches!(shape, QuoteShape::OnMark) {
        pool.inventory_mark = 5_000_000;
    }
    let curve = match shape {
        QuoteShape::Section10 => CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 3,
            _pad: [0; 7],
        },
        QuoteShape::OnMark => CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -2_000_000,
            high_edge: 2_000_000,
            mode: 1,
            _pad: [0; 7],
        },
        QuoteShape::Flat | QuoteShape::NonPositivePrice => CurveBand {
            coefficient: Fp48::ZERO,
            low_edge: -100_000_000,
            high_edge: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        },
    };
    let oracle = match shape {
        QuoteShape::Section10 => OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 3_000_000,
            mode: 0,
            _pad: [0; 7],
        },
        QuoteShape::Flat | QuoteShape::NonPositivePrice | QuoteShape::OnMark => OracleBand {
            coefficient: Fp48::ZERO,
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100_000_000,
            mode: 1,
            _pad: [0; 7],
        },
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

fn write_delegate(account: &mut AccountFixture, delegate: &Pubkey) {
    let data = &mut account.data;
    data[72..76].copy_from_slice(&1u32.to_le_bytes());
    data[76..108].copy_from_slice(delegate.as_ref());
}

fn assert_success(outcome: &SwapOutcome) {
    assert_eq!(outcome.result, ProgramResult::Success);
}

fn assert_error(outcome: &SwapOutcome, error: PropammError) {
    assert_eq!(
        outcome.result,
        ProgramResult::Failure(pinocchio::error::ProgramError::Custom(error as u32))
    );
    assert_unchanged(outcome);
}

fn assert_unchanged(outcome: &SwapOutcome) {
    assert_eq!(outcome.pool_before, outcome.pool_after);
    assert_eq!(outcome.vault_a_before, outcome.vault_a_after);
    assert_eq!(outcome.vault_b_before, outcome.vault_b_after);
    assert_eq!(outcome.user_a_before, outcome.user_a_after);
    assert_eq!(outcome.user_b_before, outcome.user_b_after);
}

fn receipt(outcome: &SwapOutcome) -> program::PoolReceipt {
    let pool: Pool = try_pod_read_unaligned(&outcome.pool_after).expect("pool bytes");
    pool.receipt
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
fn cu_short_swap_both_directions_recorded() {
    let parties = measurement_parties();
    let direction_0 = run_swap_with(&flat_spec(0, 1_000), &parties);
    assert_success(&direction_0);
    assert_eq!(
        direction_0.vault_a_before - direction_0.vault_a_after,
        2_000
    );
    assert_eq!(
        direction_0.vault_b_after - direction_0.vault_b_before,
        1_000
    );
    assert!(
        direction_0.compute_units > 0,
        "short swap direction 0 reported no compute units"
    );
    record_measurement(&CuReport::measured(
        direction_0.compute_units,
        &SHORT_SWAP_DIRECTION_0,
    ))
    .expect("short swap direction 0 is within its compute-unit budget");

    let direction_1 = run_swap_with(&flat_spec(1, 2_000), &parties);
    assert_success(&direction_1);
    assert_eq!(
        direction_1.vault_b_before - direction_1.vault_b_after,
        1_000
    );
    assert_eq!(
        direction_1.vault_a_after - direction_1.vault_a_before,
        2_000
    );
    assert!(
        direction_1.compute_units > 0,
        "short swap direction 1 reported no compute units"
    );
    record_measurement(&CuReport::measured(
        direction_1.compute_units,
        &SHORT_SWAP_DIRECTION_1,
    ))
    .expect("short swap direction 1 is within its compute-unit budget");
}

#[test]
fn short_swap_direction0_pays_vault_a() {
    let outcome = run_swap(&flat_spec(0, 1_000));
    assert_success(&outcome);
    assert_eq!(outcome.vault_a_before - outcome.vault_a_after, 2_000);
    assert_eq!(outcome.vault_b_after - outcome.vault_b_before, 1_000);
    assert_eq!(outcome.user_a_after - outcome.user_a_before, 2_000);
    assert_eq!(outcome.user_b_before - outcome.user_b_after, 1_000);
    assert_eq!(receipt(&outcome).direction, 0);
    assert_eq!(receipt(&outcome).quoted_output, 2_000);
}

#[test]
fn short_swap_direction1_pays_vault_b() {
    let outcome = run_swap(&flat_spec(1, 2_000));
    assert_success(&outcome);
    assert_eq!(outcome.vault_b_before - outcome.vault_b_after, 1_000);
    assert_eq!(outcome.vault_a_after - outcome.vault_a_before, 2_000);
    assert_eq!(outcome.user_b_after - outcome.user_b_before, 1_000);
    assert_eq!(outcome.user_a_before - outcome.user_a_after, 2_000);
    assert_eq!(receipt(&outcome).direction, 1);
    assert_eq!(receipt(&outcome).quoted_output, 1_000);
}

#[test]
fn short_swap_writes_receipt() {
    let outcome = run_swap(&flat_spec(0, 1_000));
    assert_success(&outcome);
    let stored = receipt(&outcome);
    assert_eq!(stored.signer.as_ref(), outcome.user.as_ref());
    assert_eq!(stored.price.raw(), 2 * FP48_ONE);
    assert_eq!(stored.direction, 0);
    assert_eq!(stored.input_amount, 1_000);
    assert_eq!(stored.quoted_output, 2_000);
}

#[test]
fn short_swap_quote_fail_moves_no_tokens() {
    let mut spec = flat_spec(0, 1_000);
    spec.quote = QuoteShape::NonPositivePrice;
    assert_error(&run_swap(&spec), PropammError::QuoteFailed);
}

#[test]
fn short_swap_pull_fail_reverts_payout() {
    let mut spec = flat_spec(0, 1_000);
    spec.user_b = 0;
    // The token program rejects the short pull. That failure ends the
    // instruction, so the runtime restores the payout.
    let outcome = run_swap(&spec);
    assert_ne!(outcome.result, ProgramResult::Success);
    assert_unchanged(&outcome);
}

#[test]
fn short_swap_input_vault_must_increase_by_amount_in() {
    let spec = flat_spec(0, 1_000);
    let outcome = run_swap(&spec);
    assert_success(&outcome);
    assert_eq!(
        outcome.vault_b_after - outcome.vault_b_before,
        spec.amount_in
    );
    assert_eq!(outcome.user_b_before - outcome.user_b_after, spec.amount_in);
}

#[test]
fn short_swap_rejects_pool_as_pull_authority() {
    let mut owned = flat_spec(0, 1_000);
    owned.pool_owns_source = true;
    assert_error(&run_swap(&owned), PropammError::PoolPullAuthority);

    let mut delegated = flat_spec(0, 1_000);
    delegated.pool_is_delegate = true;
    assert_error(&run_swap(&delegated), PropammError::PoolPullAuthority);
}

#[test]
fn short_swap_no_minimum_out() {
    let paid = run_swap(&flat_spec(0, 1_000));
    assert_success(&paid);
    let stored = receipt(&paid);
    assert_eq!(paid.user_a_after - paid.user_a_before, stored.quoted_output);
    assert_eq!(
        paid.vault_a_before - paid.vault_a_after,
        stored.quoted_output
    );

    let mut extra = flat_spec(0, 1_000);
    extra.extra_body_byte = true;
    assert_error(&run_swap(&extra), PropammError::InvalidSwapInstruction);
}

#[test]
fn short_swap_matches_section10_vector_on_chain() {
    let mut spec = flat_spec(0, 1_000_000);
    spec.quote = QuoteShape::Section10;
    spec.vault_a = 20_000_000;
    spec.vault_b = 5_000_000;
    spec.user_a = 0;
    spec.user_b = 5_000_000;
    let outcome = run_swap(&spec);
    assert_success(&outcome);
    assert_eq!(outcome.vault_a_after, 20_000_000 - 1_998_475);
    assert_eq!(outcome.vault_b_after, 5_000_000 + 1_000_000);
    assert_eq!(outcome.user_a_after, 1_998_475);
    assert_eq!(outcome.user_b_after, 5_000_000 - 1_000_000);
    let stored = receipt(&outcome);
    assert_eq!(stored.signer.as_ref(), outcome.user.as_ref());
    assert_eq!(stored.price.raw(), 2 * FP48_ONE);
    assert_eq!(stored.direction, 0);
    assert_eq!(stored.input_amount, 1_000_000);
    assert_eq!(stored.quoted_output, 1_998_475);
}

fn starting_mark(outcome: &SwapOutcome) -> u64 {
    let pool: Pool = try_pod_read_unaligned(&outcome.pool_before).expect("pool bytes");
    pool.inventory_mark
}

#[test]
fn short_swap_direction0_starts_on_the_inventory_mark() {
    let mut spec = flat_spec(0, 1_000_000);
    spec.quote = QuoteShape::OnMark;
    let outcome = run_swap(&spec);
    assert_success(&outcome);
    assert_eq!(starting_mark(&outcome), outcome.vault_b_before);
    assert_eq!(outcome.vault_a_before - outcome.vault_a_after, 1_999_800);
    assert_eq!(outcome.vault_b_after - outcome.vault_b_before, 1_000_000);
    assert_eq!(outcome.user_a_after - outcome.user_a_before, 1_999_800);
    assert_eq!(outcome.user_b_before - outcome.user_b_after, 1_000_000);
    assert_eq!(receipt(&outcome).quoted_output, 1_999_800);
}

#[test]
fn short_swap_direction1_starts_on_the_inventory_mark() {
    let mut spec = flat_spec(1, 2_000_000);
    spec.quote = QuoteShape::OnMark;
    let outcome = run_swap(&spec);
    assert_success(&outcome);
    assert_eq!(starting_mark(&outcome), outcome.vault_b_before);
    assert_eq!(outcome.vault_b_before - outcome.vault_b_after, 999_900);
    assert_eq!(outcome.vault_a_after - outcome.vault_a_before, 2_000_000);
    assert_eq!(outcome.user_b_after - outcome.user_b_before, 999_900);
    assert_eq!(outcome.user_a_before - outcome.user_a_after, 2_000_000);
    assert_eq!(receipt(&outcome).quoted_output, 999_900);
}
