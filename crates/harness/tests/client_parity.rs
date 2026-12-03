//! Mollusk parity between the off-chain short-swap simulation and the program.
//!
//! Each case prices the same pool, vaults, direction, and clock on both sides.
//! A successful quote must pay that amount and store it on the receipt. A
//! rejected quote must fail on chain with the matching error and move no tokens.

use std::path::PathBuf;

use bytemuck::{bytes_of, try_pod_read_unaligned, Zeroable};
use client::{
    derive_pool_address, derive_vault_address, simulate_short_swap, Address as ClientAddress,
    CoreError, CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, PoolPhase, QuotePoolFields,
    ShortSwapSimulation, SimulatedQuote, SimulationError, LADDER_PAIR_COUNT,
};
use harness::{
    env_search_dir, executable_program_fixture, mint_fixture, program_account_fixture,
    vault_fixture, AccountDiscriminator, AccountFixture, Harness, HarnessConfig, ProgramResult,
    POOL_ACCOUNT_LEN,
};
use program::{
    pod, Address as ProgramAddress, BaseAddend, Instruction, Pool, PropammError, QuoteDivisor,
};
use propamm_core::{CURVE_BAND_COUNT, FP48_ONE, ORACLE_BAND_COUNT};
use solana_instruction::{AccountMeta, Instruction as SolanaInstruction};
use solana_pubkey::Pubkey;
use solana_sdk_ids::{bpf_loader, bpf_loader_upgradeable, sysvar};

const CLOCK_SLOT: u64 = 1_000;
const LAST_RESTART: u64 = 40;
const TOKEN_AMOUNT_OFFSET: usize = 64;
const SWEEP_LEN: usize = 64;
const SWEEP_SEED: u64 = 0x5A17_0C33;
const PRICE_TWO: i128 = 2 * FP48_ONE;

const PRICES: [i128; 5] = [
    FP48_ONE / 2,
    FP48_ONE,
    PRICE_TWO,
    3 * FP48_ONE,
    5 * FP48_ONE,
];
const VAULTS: [u64; 5] = [1_000_000, 5_000_000, 10_000_000, 20_000_000, 40_000_000];
const AMOUNTS: [u64; 6] = [1, 1_000, 50_000, 250_000, 1_000_000, 2_000_000];
const AGES: [u64; 4] = [0, 10, 20, 40];
const DIVISORS: [DivisorPair; 4] = [
    DivisorPair {
        first: 1,
        second: 1,
    },
    DivisorPair {
        first: 1,
        second: 2,
    },
    DivisorPair {
        first: 2,
        second: 3,
    },
    DivisorPair {
        first: 4,
        second: 1,
    },
];
const BASE_ADDENDS: [u16; 4] = [0, 25, 100, 1_000];
const SCALES: [i64; 4] = [0, 500, 2_000, 0];
const QUOTE_DIVISORS: [u32; 4] = [0, 100, 1_000, 0];
const COEFFICIENTS: [i64; 2] = [1_000, 2_000];

#[derive(Clone, Copy)]
struct PoolSpec {
    phase: PoolPhase,
    published: i128,
    live: i128,
    inventory_mark: u64,
    curve_threshold: u64,
    curve: CurveBand,
    oracle: OracleBand,
    divisors: DivisorPair,
    base_addend: u16,
    scale_coefficient: i64,
    late_scale: i64,
    quote_divisor: u32,
    direction_scale_0: i64,
    direction_scale_1: i64,
    ladder: [LadderPair; LADDER_PAIR_COUNT],
    live_slot: u64,
    quote_slot: u64,
    max_age: u64,
    last_restart_slot: u64,
}

struct SwapCase {
    label: &'static str,
    index: u16,
    direction: u8,
    amount_in: u64,
    vault_a: u64,
    vault_b: u64,
    pool: PoolSpec,
    expect: Expect,
}

enum Expect {
    Payout {
        amount_out: u64,
        price: i128,
    },
    LessThan {
        price: i128,
        bound: u64,
    },
    /// Successful quote at `price`. The payout is whatever both sides agree on.
    Price(i128),
    Reject(SimulationError),
    Agree,
}

enum Verdict {
    Paid,
    Rejected,
}

struct Balances {
    vault_a: u64,
    vault_b: u64,
    user_a: u64,
    user_b: u64,
}

struct ChainOutcome {
    code: Option<u32>,
    before: Balances,
    after: Balances,
    pool_before: Vec<u8>,
    pool_after: Vec<u8>,
}

struct World {
    harness: Harness,
    program_id: Pubkey,
    pool: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
    user_token_a: Pubkey,
    user_token_b: Pubkey,
    user: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    fallback: Pubkey,
    source_owner: Pubkey,
    bump: u8,
    metas: Vec<AccountMeta>,
    pool_lamports: u64,
    token_lamports: u64,
}

struct Mix {
    state: u64,
}

impl Mix {
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.state
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[(self.next() as usize) % items.len()]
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

fn fresh_pool() -> PoolSpec {
    PoolSpec {
        phase: PoolPhase::Created,
        published: PRICE_TWO,
        live: PRICE_TWO,
        inventory_mark: 0,
        curve_threshold: 0,
        curve: flat_curve(),
        oracle: flat_oracle(),
        divisors: DivisorPair {
            first: 1,
            second: 1,
        },
        base_addend: 0,
        scale_coefficient: 1_000,
        late_scale: 0,
        quote_divisor: 0,
        direction_scale_0: 0,
        direction_scale_1: 0,
        ladder: zero_ladder(),
        live_slot: 0,
        quote_slot: CLOCK_SLOT,
        max_age: 40,
        last_restart_slot: LAST_RESTART,
    }
}

fn flat_curve() -> CurveBand {
    CurveBand {
        coefficient: Fp48::ZERO,
        low_edge: -2_000_000,
        high_edge: 2_000_000,
        mode: 1,
        _pad: [0; 7],
    }
}

fn flat_oracle() -> OracleBand {
    OracleBand {
        coefficient: Fp48::ZERO,
        subtraction: Fp48::ZERO,
        addition: Fp48::ZERO,
        low_bound: 0,
        high_bound: 3_000_000,
        mode: 1,
        _pad: [0; 7],
    }
}

fn section10_curve() -> CurveBand {
    CurveBand {
        coefficient: Fp48::new(FP48_ONE),
        low_edge: -2_000_000,
        high_edge: 2_000_000,
        mode: 3,
        _pad: [0; 7],
    }
}

fn section10_oracle() -> OracleBand {
    OracleBand {
        coefficient: Fp48::new(FP48_ONE),
        subtraction: Fp48::ZERO,
        addition: Fp48::ZERO,
        low_bound: 0,
        high_bound: 3_000_000,
        mode: 0,
        _pad: [0; 7],
    }
}

fn zero_ladder() -> [LadderPair; LADDER_PAIR_COUNT] {
    let mut ladder = [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT];
    let mut index = 0;
    while index < LADDER_PAIR_COUNT {
        ladder[index].key = index as u64;
        index += 1;
    }
    ladder
}

fn section10_pool() -> PoolSpec {
    let mut spec = fresh_pool();
    spec.inventory_mark = 1_000_000;
    spec.curve_threshold = 1_000_000;
    spec.curve = section10_curve();
    spec.oracle = section10_oracle();
    spec.divisors = DivisorPair {
        first: 1i64 << 33,
        second: 1i64 << 33,
    };
    spec
}

fn with_age(spec: &mut PoolSpec, age: u64) {
    spec.quote_slot = CLOCK_SLOT - age;
    spec.max_age = 40;
}

fn quote_fields(spec: &PoolSpec) -> QuotePoolFields {
    QuotePoolFields {
        phase: spec.phase,
        published_price: Fp48::new(spec.published),
        live_price: Fp48::new(spec.live),
        inventory_mark: spec.inventory_mark,
        curve_threshold: spec.curve_threshold,
        curve_bands: [spec.curve; CURVE_BAND_COUNT],
        oracle_bands: [spec.oracle; ORACLE_BAND_COUNT],
        divisors: spec.divisors,
        base_addend: u64::from(spec.base_addend),
        scale_coefficient: spec.scale_coefficient,
        late_scale: spec.late_scale,
        quote_divisor: u64::from(spec.quote_divisor),
        direction_scale_0: spec.direction_scale_0,
        direction_scale_1: spec.direction_scale_1,
    }
}

struct Legs {
    amount_in: u64,
    vault_a: u64,
    vault_b: u64,
}

fn legs(amount_in: u64, vault_a: u64, vault_b: u64) -> Legs {
    Legs {
        amount_in,
        vault_a,
        vault_b,
    }
}

fn push(
    cases: &mut Vec<SwapCase>,
    label: &'static str,
    direction: u8,
    trade: Legs,
    pool: PoolSpec,
    expect: Expect,
) {
    cases.push(SwapCase {
        label,
        index: 0,
        direction,
        amount_in: trade.amount_in,
        vault_a: trade.vault_a,
        vault_b: trade.vault_b,
        pool,
        expect,
    });
}

fn push_both(
    cases: &mut Vec<SwapCase>,
    label: &'static str,
    trade: Legs,
    pool: PoolSpec,
    expect: fn() -> Expect,
) {
    push(
        cases,
        label,
        0,
        legs(trade.amount_in, trade.vault_a, trade.vault_b),
        pool,
        expect(),
    );
    push(cases, label, 1, trade, pool, expect());
}

fn section10_cases() -> Vec<SwapCase> {
    let mut cases = Vec::new();
    let flat = fresh_pool();
    push(
        &mut cases,
        "worked direction 0",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        flat,
        Expect::Payout {
            amount_out: 2_000_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "worked direction 1",
        1,
        legs(2_000_000, 10_000_000, 5_000_000),
        flat,
        Expect::Payout {
            amount_out: 1_000_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "worked direction 0 mirrored reserves",
        0,
        legs(1_000_000, 10_000_000, 5_000_000),
        flat,
        Expect::Payout {
            amount_out: 2_000_000,
            price: PRICE_TWO,
        },
    );

    let mut spread = flat;
    spread.quote_divisor = 1_000;
    with_age(&mut spread, 25);
    push(
        &mut cases,
        "worked direction 0 at 25 basis points",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        spread,
        Expect::Payout {
            amount_out: 1_995_012,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "worked direction 1 at 25 basis points",
        1,
        legs(2_000_000, 10_000_000, 5_000_000),
        spread,
        Expect::LessThan {
            price: PRICE_TWO,
            bound: 1_000_000,
        },
    );

    let curve = section10_pool();
    push(
        &mut cases,
        "curve and oracle direction 0",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        curve,
        Expect::Payout {
            amount_out: 1_998_475,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "curve and oracle direction 1",
        1,
        legs(2_000_000, 20_000_000, 5_000_000),
        curve,
        Expect::Price(PRICE_TWO),
    );

    let mut live = flat;
    live.phase = PoolPhase::LiveQuotes;
    live.published = FP48_ONE;
    live.live = PRICE_TWO;
    live.live_slot = CLOCK_SLOT;
    push(
        &mut cases,
        "live price direction 0",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        live,
        Expect::Payout {
            amount_out: 2_000_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "live price direction 1",
        1,
        legs(2_000_000, 10_000_000, 5_000_000),
        live,
        Expect::Payout {
            amount_out: 1_000_000,
            price: PRICE_TWO,
        },
    );

    let mut scales = flat;
    scales.phase = PoolPhase::DirectionScalesSet;
    scales.published = PRICE_TWO;
    scales.live = 5 * FP48_ONE;
    push(
        &mut cases,
        "published price below live quotes direction 0",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        scales,
        Expect::Payout {
            amount_out: 2_000_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "published price below live quotes direction 1",
        1,
        legs(2_000_000, 10_000_000, 5_000_000),
        scales,
        Expect::Payout {
            amount_out: 1_000_000,
            price: PRICE_TWO,
        },
    );

    let mut on_mark = flat;
    on_mark.inventory_mark = 5_000_000;
    on_mark.curve.coefficient = Fp48::new(FP48_ONE);
    push(
        &mut cases,
        "direction 0 starts on the inventory mark",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        on_mark,
        Expect::Payout {
            amount_out: 1_999_800,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "direction 1 starts on the inventory mark",
        1,
        legs(2_000_000, 20_000_000, 5_000_000),
        on_mark,
        Expect::Payout {
            amount_out: 999_900,
            price: PRICE_TWO,
        },
    );
    cases
}

fn failure_cases() -> Vec<SwapCase> {
    let mut cases = Vec::new();
    let flat = fresh_pool();
    let amount = 1_000u64;
    let vault = 5_000_000u64;

    let mut stale = flat;
    with_age(&mut stale, 41);
    push_both(
        &mut cases,
        "stale quote",
        legs(amount, vault, vault),
        stale,
        || Expect::Reject(SimulationError::QuoteTooOld),
    );

    let mut at_max = flat;
    with_age(&mut at_max, 40);
    push(
        &mut cases,
        "age equal to max direction 0",
        0,
        legs(amount, vault, vault),
        at_max,
        Expect::Payout {
            amount_out: 2_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "age equal to max direction 1",
        1,
        legs(amount, vault, vault),
        at_max,
        Expect::Payout {
            amount_out: 500,
            price: PRICE_TWO,
        },
    );

    let mut after_clock = flat;
    after_clock.quote_slot = CLOCK_SLOT + 1;
    push_both(
        &mut cases,
        "quote slot after clock",
        legs(amount, vault, vault),
        after_clock,
        || Expect::Reject(SimulationError::QuoteSlotAfterClock),
    );

    let mut at_restart = flat;
    at_restart.quote_slot = 980;
    at_restart.last_restart_slot = 980;
    at_restart.max_age = 100;
    push_both(
        &mut cases,
        "quote slot at last restart",
        legs(amount, vault, vault),
        at_restart,
        || Expect::Reject(SimulationError::QuoteNotAfterRestart),
    );

    let mut before_restart = flat;
    before_restart.quote_slot = 970;
    before_restart.last_restart_slot = 980;
    before_restart.max_age = 100;
    push_both(
        &mut cases,
        "quote slot before last restart",
        legs(amount, vault, vault),
        before_restart,
        || Expect::Reject(SimulationError::QuoteNotAfterRestart),
    );

    let mut stale_and_restart = flat;
    stale_and_restart.quote_slot = 100;
    stale_and_restart.last_restart_slot = 100;
    stale_and_restart.max_age = 10;
    push_both(
        &mut cases,
        "stale quote before restart check",
        legs(amount, vault, vault),
        stale_and_restart,
        || Expect::Reject(SimulationError::QuoteTooOld),
    );

    let mut live_zero = flat;
    live_zero.phase = PoolPhase::LiveQuotes;
    live_zero.live_slot = 0;
    live_zero.published = FP48_ONE;
    live_zero.live = PRICE_TWO;
    push_both(
        &mut cases,
        "live slot zero",
        legs(amount, vault, vault),
        live_zero,
        || Expect::Reject(SimulationError::LiveSlotZero),
    );

    push(
        &mut cases,
        "live slot zero below live quotes direction 0",
        0,
        legs(amount, vault, vault),
        flat,
        Expect::Payout {
            amount_out: 2_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "live slot zero below live quotes direction 1",
        1,
        legs(amount, vault, vault),
        flat,
        Expect::Payout {
            amount_out: 500,
            price: PRICE_TWO,
        },
    );

    let mut live_stale = flat;
    live_stale.phase = PoolPhase::LiveQuotes;
    live_stale.live_slot = CLOCK_SLOT - 30;
    live_stale.quote_slot = CLOCK_SLOT;
    live_stale.max_age = 20;
    live_stale.published = FP48_ONE;
    live_stale.live = PRICE_TWO;
    push_both(
        &mut cases,
        "live quotes age from the live slot",
        legs(amount, vault, vault),
        live_stale,
        || Expect::Reject(SimulationError::QuoteTooOld),
    );

    let mut live_after = flat;
    live_after.phase = PoolPhase::LiveQuotes;
    live_after.live_slot = CLOCK_SLOT + 5;
    live_after.quote_slot = CLOCK_SLOT;
    live_after.max_age = 100;
    push_both(
        &mut cases,
        "live slot after clock",
        legs(amount, vault, vault),
        live_after,
        || Expect::Reject(SimulationError::QuoteSlotAfterClock),
    );

    let mut live_zero_and_future = live_zero;
    live_zero_and_future.quote_slot = CLOCK_SLOT + 1;
    push_both(
        &mut cases,
        "live slot zero before the clock check",
        legs(amount, vault, vault),
        live_zero_and_future,
        || Expect::Reject(SimulationError::LiveSlotZero),
    );

    push(
        &mut cases,
        "direction 2",
        2,
        legs(amount, vault, vault),
        flat,
        Expect::Reject(SimulationError::BadDirection),
    );
    push(
        &mut cases,
        "direction 255",
        255,
        legs(amount, vault, vault),
        flat,
        Expect::Reject(SimulationError::BadDirection),
    );
    push_both(
        &mut cases,
        "zero amount",
        legs(0, vault, vault),
        flat,
        || Expect::Reject(SimulationError::Quote(CoreError::ZeroCurveStep)),
    );
    push_both(
        &mut cases,
        "amount above signed maximum",
        legs((i64::MAX as u64) + 1, vault, vault),
        flat,
        || Expect::Reject(SimulationError::Quote(CoreError::AmountExceedsSignedMax)),
    );

    let mut zero_price = flat;
    zero_price.published = 0;
    zero_price.live = PRICE_TWO;
    push_both(
        &mut cases,
        "zero price",
        legs(amount, vault, vault),
        zero_price,
        || Expect::Reject(SimulationError::Quote(CoreError::NonPositivePrice)),
    );
    let mut negative_price = flat;
    negative_price.published = -FP48_ONE;
    negative_price.live = PRICE_TWO;
    push_both(
        &mut cases,
        "negative price",
        legs(amount, vault, vault),
        negative_price,
        || Expect::Reject(SimulationError::Quote(CoreError::NonPositivePrice)),
    );
    let mut live_zero_price = flat;
    live_zero_price.phase = PoolPhase::LiveQuotes;
    live_zero_price.live_slot = CLOCK_SLOT;
    live_zero_price.published = PRICE_TWO;
    live_zero_price.live = 0;
    push_both(
        &mut cases,
        "live price zero",
        legs(amount, vault, vault),
        live_zero_price,
        || Expect::Reject(SimulationError::Quote(CoreError::NonPositivePrice)),
    );

    let mut missing_curve = flat;
    missing_curve.curve.low_edge = 10_000_000;
    missing_curve.curve.high_edge = 20_000_000;
    push_both(
        &mut cases,
        "missing curve band",
        legs(amount, vault, vault),
        missing_curve,
        || Expect::Reject(SimulationError::Quote(CoreError::MissingCurveBand)),
    );
    let mut missing_oracle = flat;
    missing_oracle.oracle.low_bound = 10_000_000;
    missing_oracle.oracle.high_bound = 20_000_000;
    push_both(
        &mut cases,
        "missing oracle band",
        legs(amount, vault, vault),
        missing_oracle,
        || Expect::Reject(SimulationError::Quote(CoreError::MissingOracleBand)),
    );

    let mut zero_divisor = flat;
    zero_divisor.divisors = DivisorPair {
        first: 0,
        second: 1,
    };
    push_both(
        &mut cases,
        "zero divisor",
        legs(amount, vault, vault),
        zero_divisor,
        || Expect::Reject(SimulationError::Quote(CoreError::NonPositiveDivisor)),
    );
    let mut negative_divisor = flat;
    negative_divisor.divisors = DivisorPair {
        first: 1,
        second: -1,
    };
    push_both(
        &mut cases,
        "negative divisor",
        legs(amount, vault, vault),
        negative_divisor,
        || Expect::Reject(SimulationError::Quote(CoreError::NonPositiveDivisor)),
    );

    let mut reverse_curve = section10_pool();
    reverse_curve.curve.low_edge = 0;
    push(
        &mut cases,
        "reverse curve band miss",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        reverse_curve,
        Expect::Reject(SimulationError::Quote(CoreError::ReverseBandMiss)),
    );
    push(
        &mut cases,
        "forward curve band miss on the reverse side",
        1,
        legs(1_000_000, 20_000_000, 5_000_000),
        reverse_curve,
        Expect::Agree,
    );

    let mut reverse_oracle = section10_pool();
    // Forward narrowed size is 2_000_000. The reverse narrowed size is the
    // priced output, 1_998_475, so the bound sits between them.
    reverse_oracle.oracle.low_bound = 1_999_000;
    push(
        &mut cases,
        "reverse oracle band miss",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        reverse_oracle,
        Expect::Reject(SimulationError::Quote(CoreError::ReverseBandMiss)),
    );

    push(
        &mut cases,
        "vault A below the narrowed size",
        0,
        legs(1_000_000, 1_000, vault),
        flat,
        Expect::Reject(SimulationError::Quote(CoreError::OutOfRange)),
    );
    push(
        &mut cases,
        "payout above vault B",
        1,
        legs(1_000_000, 20_000_000, 100),
        flat,
        Expect::Reject(SimulationError::Quote(CoreError::CandidateAbovePayingVault)),
    );

    let mut bad_mode = flat;
    bad_mode.curve.mode = 4;
    push_both(
        &mut cases,
        "curve mode outside 0 through 3",
        legs(amount, vault, vault),
        bad_mode,
        || Expect::Reject(SimulationError::Quote(CoreError::InvalidMode)),
    );

    let mut subtraction = flat;
    subtraction.oracle.subtraction = Fp48::new(FP48_ONE * 1_000_000);
    push_both(
        &mut cases,
        "oracle remainder below zero",
        legs(amount, vault, vault),
        subtraction,
        || Expect::Reject(SimulationError::Quote(CoreError::NegativeRemainder)),
    );

    let mut negative_curve = flat;
    negative_curve.curve.coefficient = Fp48::new(-FP48_ONE);
    push(
        &mut cases,
        "negative curve coefficient",
        0,
        legs(1_000_000, 20_000_000, 5_000_000),
        negative_curve,
        Expect::Payout {
            amount_out: 2_000_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "negative curve coefficient",
        1,
        legs(1_000_000, 20_000_000, 5_000_000),
        negative_curve,
        Expect::Payout {
            amount_out: 499_950,
            price: PRICE_TWO,
        },
    );

    let mut on_the_mark = flat;
    on_the_mark.inventory_mark = vault;
    push(
        &mut cases,
        "vault B on the inventory mark",
        0,
        legs(amount, vault, vault),
        on_the_mark,
        Expect::Payout {
            amount_out: 2_000,
            price: PRICE_TWO,
        },
    );
    push(
        &mut cases,
        "vault B on the inventory mark",
        1,
        legs(amount, vault, vault),
        on_the_mark,
        Expect::Payout {
            amount_out: 500,
            price: PRICE_TWO,
        },
    );
    cases
}

fn sweep_cases() -> Vec<SwapCase> {
    let phases = [
        PoolPhase::Created,
        PoolPhase::DirectionScalesSet,
        PoolPhase::LiveQuotes,
    ];
    let mut mix = Mix { state: SWEEP_SEED };
    let mut cases = Vec::with_capacity(SWEEP_LEN);
    let mut index = 0usize;
    while index < SWEEP_LEN {
        let age = AGES[index % AGES.len()];
        let phase = phases[index % phases.len()];
        let published = mix.pick(&PRICES);
        let live = mix.pick(&PRICES);
        let vault_a = mix.pick(&VAULTS);
        let vault_b = mix.pick(&VAULTS);
        let mark = if mix.next().is_multiple_of(2) {
            0
        } else {
            vault_b / 5
        };
        let mut pool = fresh_pool();
        pool.phase = phase;
        pool.published = published;
        pool.live = live;
        pool.inventory_mark = mark;
        pool.curve = sweep_curve(index, &mut mix);
        pool.oracle = sweep_oracle(index, &mut mix);
        pool.divisors = mix.pick(&DIVISORS);
        pool.base_addend = mix.pick(&BASE_ADDENDS);
        pool.scale_coefficient = mix.pick(&COEFFICIENTS);
        pool.direction_scale_0 = mix.pick(&SCALES);
        pool.direction_scale_1 = mix.pick(&SCALES);
        pool.quote_divisor = mix.pick(&QUOTE_DIVISORS);
        pool.ladder = sweep_ladder(&mut mix);
        pool.quote_slot = CLOCK_SLOT - age;
        pool.live_slot = CLOCK_SLOT - age;
        pool.max_age = 40;
        cases.push(SwapCase {
            label: "sweep",
            index: index as u16,
            direction: (index % 2) as u8,
            amount_in: mix.pick(&AMOUNTS),
            vault_a,
            vault_b,
            pool,
            expect: Expect::Agree,
        });
        index += 1;
    }
    cases
}

fn sweep_curve(index: usize, mix: &mut Mix) -> CurveBand {
    let miss = index.is_multiple_of(5);
    let (low_edge, high_edge) = if miss {
        (40_000_000, 50_000_000)
    } else {
        (-100_000_000, 100_000_000)
    };
    CurveBand {
        coefficient: sweep_coefficient(mix),
        low_edge,
        high_edge,
        mode: (mix.next() % 4) as u8,
        _pad: [0; 7],
    }
}

fn sweep_oracle(index: usize, mix: &mut Mix) -> OracleBand {
    let miss = index.is_multiple_of(6);
    let (low_bound, high_bound) = if miss {
        (80_000_000, 90_000_000)
    } else {
        (0, 100_000_000)
    };
    OracleBand {
        coefficient: sweep_coefficient(mix),
        subtraction: Fp48::ZERO,
        addition: Fp48::ZERO,
        low_bound,
        high_bound,
        mode: (mix.next() % 4) as u8,
        _pad: [0; 7],
    }
}

fn sweep_coefficient(mix: &mut Mix) -> Fp48 {
    if mix.next().is_multiple_of(2) {
        Fp48::ZERO
    } else {
        Fp48::new(FP48_ONE)
    }
}

fn sweep_ladder(mix: &mut Mix) -> [LadderPair; LADDER_PAIR_COUNT] {
    let mut ladder = [LadderPair { key: 0, value: 0 }; LADDER_PAIR_COUNT];
    let mut index = 0usize;
    let mut value = 0i64;
    while index < LADDER_PAIR_COUNT {
        value += (mix.next() % 3) as i64;
        ladder[index] = LadderPair {
            key: (index as u64) * 6_214,
            value,
        };
        index += 1;
    }
    ladder
}

fn client_of(case: &SwapCase) -> Result<SimulatedQuote, SimulationError> {
    let fields = quote_fields(&case.pool);
    let swap = ShortSwapSimulation {
        amount_in: case.amount_in,
        direction: case.direction,
        vault_a: case.vault_a,
        vault_b: case.vault_b,
        pool: &fields,
        ladder: &case.pool.ladder,
        live_slot: case.pool.live_slot,
        quote_slot: case.pool.quote_slot,
        max_age: case.pool.max_age,
        clock_slot: CLOCK_SLOT,
        last_restart_slot: case.pool.last_restart_slot,
    };
    simulate_short_swap(&swap)
}

fn chain_code(error: &SimulationError) -> u32 {
    let program = match error {
        SimulationError::BadDirection => PropammError::BadDirection,
        SimulationError::QuoteTooOld => PropammError::QuoteTooOld,
        SimulationError::QuoteSlotAfterClock => PropammError::QuoteSlotAfterClock,
        SimulationError::QuoteNotAfterRestart => PropammError::QuoteNotAfterRestart,
        SimulationError::LiveSlotZero => PropammError::LiveSlotZero,
        SimulationError::Quote(_) => PropammError::QuoteFailed,
    };
    program as u32
}

fn describe(case: &SwapCase) -> String {
    if case.index == 0 && case.label != "sweep" {
        format!("{} dir {}", case.label, case.direction)
    } else {
        format!("{} {} dir {}", case.label, case.index, case.direction)
    }
}

fn check(world: &mut World, case: &SwapCase) -> Result<Verdict, String> {
    let name = describe(case);
    let client = client_of(case);
    let chain = world.execute(case)?;
    agree(&name, &world.user, case, &client, &chain)?;
    expect_case(&name, case, &client)?;
    match client {
        Ok(_) => Ok(Verdict::Paid),
        Err(_) => Ok(Verdict::Rejected),
    }
}

fn agree(
    name: &str,
    user: &Pubkey,
    case: &SwapCase,
    client: &Result<SimulatedQuote, SimulationError>,
    chain: &ChainOutcome,
) -> Result<(), String> {
    match client {
        Ok(priced) => match chain.code {
            None => check_paid(name, user, case, priced, chain),
            Some(code) => Err(format!(
                "{name}: client paid {} but the program failed with {code}",
                priced.amount_out
            )),
        },
        Err(error) => match chain.code {
            Some(code) if code == chain_code(error) => unchanged(name, chain),
            Some(code) => Err(format!(
                "{name}: client failed with {error:?} but the program failed with {code}"
            )),
            None => Err(format!(
                "{name}: client failed with {error:?} but the program paid"
            )),
        },
    }
}

fn expect_case(
    name: &str,
    case: &SwapCase,
    client: &Result<SimulatedQuote, SimulationError>,
) -> Result<(), String> {
    match &case.expect {
        Expect::Agree => Ok(()),
        Expect::Payout { amount_out, price } => match client {
            Ok(priced) if priced.amount_out == *amount_out && priced.price.raw() == *price => {
                Ok(())
            }
            Ok(priced) => Err(format!(
                "{name}: paid {} at price {}, expected {amount_out} at {price}",
                priced.amount_out,
                priced.price.raw()
            )),
            Err(error) => Err(format!(
                "{name}: expected a payout, client returned {error:?}"
            )),
        },
        Expect::LessThan { price, bound } => match client {
            Ok(priced) if priced.price.raw() == *price && priced.amount_out < *bound => Ok(()),
            Ok(priced) => Err(format!(
                "{name}: paid {} at price {}, expected less than {bound} at {price}",
                priced.amount_out,
                priced.price.raw()
            )),
            Err(error) => Err(format!(
                "{name}: expected a payout, client returned {error:?}"
            )),
        },
        Expect::Price(price) => match client {
            Ok(priced) if priced.price.raw() == *price && priced.amount_out > 0 => Ok(()),
            Ok(priced) => Err(format!(
                "{name}: paid {} at price {}, expected a positive payout at {price}",
                priced.amount_out,
                priced.price.raw()
            )),
            Err(error) => Err(format!(
                "{name}: expected a payout, client returned {error:?}"
            )),
        },
        Expect::Reject(expected) => match client {
            Err(actual) if actual == expected => Ok(()),
            Err(actual) => Err(format!("{name}: client {actual:?} != {expected:?}")),
            Ok(priced) => Err(format!(
                "{name}: expected {expected:?}, client paid {}",
                priced.amount_out
            )),
        },
    }
}

fn check_paid(
    name: &str,
    user: &Pubkey,
    case: &SwapCase,
    priced: &SimulatedQuote,
    chain: &ChainOutcome,
) -> Result<(), String> {
    let stored = match try_pod_read_unaligned::<Pool>(&chain.pool_after) {
        Ok(pool) => pool.receipt,
        Err(_) => return Err(format!("{name}: pool account did not decode")),
    };
    if stored.signer.as_ref() != user.as_ref() {
        return Err(format!("{name}: receipt signer"));
    }
    if stored.price.raw() != priced.price.raw() {
        return Err(format!(
            "{name}: receipt price {} != {}",
            stored.price.raw(),
            priced.price.raw()
        ));
    }
    if stored.direction != u64::from(case.direction) {
        return Err(format!(
            "{name}: receipt direction {} != {}",
            stored.direction, case.direction
        ));
    }
    if stored.input_amount != case.amount_in || stored.quoted_output != priced.amount_out {
        return Err(format!(
            "{name}: receipt input {} output {}, expected {} and {}",
            stored.input_amount, stored.quoted_output, case.amount_in, priced.amount_out
        ));
    }
    check_balances(name, case, priced.amount_out, chain)
}

fn check_balances(
    name: &str,
    case: &SwapCase,
    amount_out: u64,
    chain: &ChainOutcome,
) -> Result<(), String> {
    let before = &chain.before;
    let after = &chain.after;
    match case.direction {
        0 => {
            require_delta(
                name,
                "vault A",
                before.vault_a,
                after.vault_a,
                amount_out,
                true,
            )?;
            require_delta(
                name,
                "vault B",
                before.vault_b,
                after.vault_b,
                case.amount_in,
                false,
            )?;
            require_delta(
                name,
                "user A",
                before.user_a,
                after.user_a,
                amount_out,
                false,
            )?;
            require_delta(
                name,
                "user B",
                before.user_b,
                after.user_b,
                case.amount_in,
                true,
            )?;
            Ok(())
        }
        1 => {
            require_delta(
                name,
                "vault B",
                before.vault_b,
                after.vault_b,
                amount_out,
                true,
            )?;
            require_delta(
                name,
                "vault A",
                before.vault_a,
                after.vault_a,
                case.amount_in,
                false,
            )?;
            require_delta(
                name,
                "user B",
                before.user_b,
                after.user_b,
                amount_out,
                false,
            )?;
            require_delta(
                name,
                "user A",
                before.user_a,
                after.user_a,
                case.amount_in,
                true,
            )?;
            Ok(())
        }
        _ => Err(format!("{name}: paid direction {}", case.direction)),
    }
}

fn require_delta(
    name: &str,
    label: &str,
    before: u64,
    after: u64,
    expected: u64,
    decrease: bool,
) -> Result<(), String> {
    let actual = if decrease {
        match before.checked_sub(after) {
            Some(delta) => delta,
            None => return Err(format!("{name}: {label} rose from {before} to {after}")),
        }
    } else {
        match after.checked_sub(before) {
            Some(delta) => delta,
            None => return Err(format!("{name}: {label} fell from {before} to {after}")),
        }
    };
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{name}: {label} moved by {actual}, expected {expected}"
        ))
    }
}

fn unchanged(name: &str, chain: &ChainOutcome) -> Result<(), String> {
    if chain.pool_before != chain.pool_after {
        return Err(format!("{name}: pool changed on a failed swap"));
    }
    if chain.before.vault_a != chain.after.vault_a
        || chain.before.vault_b != chain.after.vault_b
        || chain.before.user_a != chain.after.user_a
        || chain.before.user_b != chain.after.user_b
    {
        return Err(format!("{name}: balances changed on a failed swap"));
    }
    Ok(())
}

fn run_all(world: &mut World, cases: &[SwapCase]) {
    let mut failures = Vec::new();
    let mut index = 0;
    while index < cases.len() {
        match check(world, &cases[index]) {
            Ok(_) => {}
            Err(message) => failures.push(message),
        }
        index += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn run_sweep(world: &mut World, cases: &[SwapCase]) {
    let mut failures = Vec::new();
    let mut paid = 0u32;
    let mut rejected = 0u32;
    let mut index = 0;
    while index < cases.len() {
        match check(world, &cases[index]) {
            Ok(Verdict::Paid) => paid += 1,
            Ok(Verdict::Rejected) => rejected += 1,
            Err(message) => failures.push(message),
        }
        index += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(paid > 0, "sweep priced no swaps");
    assert!(rejected > 0, "sweep rejected no swaps");
}

impl World {
    fn open() -> Self {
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
        .expect("program elf");
        harness.warp_clock_slot(CLOCK_SLOT).expect("clock");

        let fallback = Pubkey::new_unique();
        let mint_a = Pubkey::new_unique();
        let mint_b = Pubkey::new_unique();
        let user = Pubkey::new_unique();
        let source_owner = Pubkey::new_unique();
        let token_program = pubkey_of_program(&program::token_program_id());
        let program = client_address(&program_id);
        let derived = derive_pool_address(
            &program,
            &client_address(&fallback),
            &client_address(&mint_b),
            &client_address(&mint_a),
        )
        .expect("pool address");
        let pool = pubkey_of_client(&derived.address);
        let vault_a_derived = derive_vault_address(
            &program,
            &derived.address,
            &client_address(&token_program),
            &client_address(&mint_a),
        )
        .expect("vault A");
        let vault_b_derived = derive_vault_address(
            &program,
            &derived.address,
            &client_address(&token_program),
            &client_address(&mint_b),
        )
        .expect("vault B");
        let vault_a = pubkey_of_client(&vault_a_derived.address);
        let vault_b = pubkey_of_client(&vault_b_derived.address);
        let user_token_a = Pubkey::new_unique();
        let user_token_b = Pubkey::new_unique();

        let pool_lamports = harness.rent_exempt_lamports(POOL_ACCOUNT_LEN);
        let mint_lamports = harness.rent_exempt_lamports(harness::MINT_ACCOUNT_LEN);
        let token_lamports = harness.rent_exempt_lamports(harness::TOKEN_ACCOUNT_LEN);
        let empty_lamports = harness.rent_exempt_lamports(0);
        harness.fund(&mint_fixture(mint_a, token_program, 6, 0, mint_lamports));
        harness.fund(&mint_fixture(mint_b, token_program, 6, 0, mint_lamports));
        harness.fund(&AccountFixture::new(
            user,
            system_program(),
            empty_lamports,
            Vec::new(),
        ));
        harness.fund(
            &AccountFixture::new(source_owner, system_program(), empty_lamports, Vec::new())
                .with_signer(true),
        );
        harness.fund(&executable_program_fixture(
            token_program,
            bpf_loader::id(),
            1,
        ));

        let metas = vec![
            AccountMeta::new_readonly(user, false),
            AccountMeta::new(pool, false),
            AccountMeta::new(vault_a, false),
            AccountMeta::new(vault_b, false),
            AccountMeta::new(user_token_a, false),
            AccountMeta::new(user_token_b, false),
            AccountMeta::new_readonly(mint_a, false),
            AccountMeta::new_readonly(mint_b, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new_readonly(token_program, false),
            AccountMeta::new_readonly(sysvar::clock::id(), false),
            AccountMeta::new_readonly(sysvar::instructions::id(), false),
            AccountMeta::new_readonly(sysvar::last_restart_slot::id(), false),
            AccountMeta::new_readonly(source_owner, true),
        ];

        Self {
            harness,
            program_id,
            pool,
            vault_a,
            vault_b,
            user_token_a,
            user_token_b,
            user,
            mint_a,
            mint_b,
            fallback,
            source_owner,
            bump: derived.bump,
            metas,
            pool_lamports,
            token_lamports,
        }
    }

    fn execute(&mut self, case: &SwapCase) -> Result<ChainOutcome, String> {
        let name = describe(case);
        if let Err(error) = self
            .harness
            .set_last_restart_slot(case.pool.last_restart_slot)
        {
            return Err(format!("{name}: last restart: {error}"));
        }
        self.fund_case(case);
        let before = self.balances(&name)?;
        let pool_before = self.pool_data(&name)?;
        let mut data = Vec::with_capacity(10);
        data.push(Instruction::ShortSwap.as_u8());
        data.extend_from_slice(&case.amount_in.to_le_bytes());
        data.push(case.direction);
        let instruction =
            SolanaInstruction::new_with_bytes(self.program_id, &data, self.metas.clone());
        let result = match self.harness.process_instruction(&instruction) {
            Ok(result) => result,
            Err(error) => return Err(format!("{name}: submit: {error}")),
        };
        let code = custom_code(&name, &result.program_result)?;
        let after = self.balances(&name)?;
        let pool_after = self.pool_data(&name)?;
        Ok(ChainOutcome {
            code,
            before,
            after,
            pool_before,
            pool_after,
        })
    }

    fn fund_case(&mut self, case: &SwapCase) {
        let token_program = pubkey_of_program(&program::token_program_id());
        let user_amount = funded_user(case.amount_in);
        let pool = fill_pool(self, &case.pool);
        let pool_account = program_account_fixture(
            self.pool,
            self.program_id,
            AccountDiscriminator::Pool,
            POOL_ACCOUNT_LEN,
            self.pool_lamports,
        )
        .expect("pool fixture")
        .with_data(bytes_of(&pool).to_vec());
        self.harness.fund(&pool_account);
        self.harness.fund(&vault_fixture(
            self.vault_a,
            token_program,
            self.mint_a,
            self.pool,
            case.vault_a,
            self.token_lamports,
        ));
        self.harness.fund(&vault_fixture(
            self.vault_b,
            token_program,
            self.mint_b,
            self.pool,
            case.vault_b,
            self.token_lamports,
        ));
        self.harness.fund(&vault_fixture(
            self.user_token_a,
            token_program,
            self.mint_a,
            self.source_owner,
            user_amount,
            self.token_lamports,
        ));
        self.harness.fund(&vault_fixture(
            self.user_token_b,
            token_program,
            self.mint_b,
            self.source_owner,
            user_amount,
            self.token_lamports,
        ));
    }

    fn balances(&self, name: &str) -> Result<Balances, String> {
        Ok(Balances {
            vault_a: token_amount(&self.harness, &self.vault_a, name)?,
            vault_b: token_amount(&self.harness, &self.vault_b, name)?,
            user_a: token_amount(&self.harness, &self.user_token_a, name)?,
            user_b: token_amount(&self.harness, &self.user_token_b, name)?,
        })
    }

    fn pool_data(&self, name: &str) -> Result<Vec<u8>, String> {
        match self.harness.account(&self.pool) {
            Some(account) => Ok(account.data.clone()),
            None => Err(format!("{name}: pool account missing")),
        }
    }
}

fn fill_pool(world: &World, spec: &PoolSpec) -> Pool {
    let mut pool = Pool::zeroed();
    pool.discriminator = pod::AccountDiscriminator(AccountDiscriminator::Pool.as_u8());
    pool.bump = world.bump;
    pool.authority = pod::Address(program_address(&world.fallback));
    pool.mint_a = pod::Address(program_address(&world.mint_a));
    pool.mint_b = pod::Address(program_address(&world.mint_b));
    pool.vault_a = pod::Address(program_address(&world.vault_a));
    pool.vault_b = pod::Address(program_address(&world.vault_b));
    pool.published_price = pod::Fp48(Fp48::new(spec.published));
    pool.live_price = pod::Fp48(Fp48::new(spec.live));
    pool.inventory_mark = spec.inventory_mark;
    pool.curve_threshold = spec.curve_threshold;
    pool.live_slot = spec.live_slot;
    pool.max_age = spec.max_age;
    pool.quote_slot = spec.quote_slot;
    pool.phase = pod::PoolPhase::from_phase(spec.phase);
    pool.divisors = pod::DivisorPair(spec.divisors);
    pool.base_addend = BaseAddend {
        value: spec.base_addend,
        _pad: [0; 6],
    };
    pool.scale_coefficient = spec.scale_coefficient;
    pool.late_scale = spec.late_scale;
    pool.quote_divisor = QuoteDivisor {
        bump: spec.quote_divisor,
        keep: 0,
    };
    pool.direction_scale_0 = spec.direction_scale_0;
    pool.direction_scale_1 = spec.direction_scale_1;
    pool.curve = [pod::CurveBand(spec.curve); CURVE_BAND_COUNT];
    pool.oracle = [pod::OracleBand(spec.oracle); ORACLE_BAND_COUNT];
    let mut index = 0;
    while index < LADDER_PAIR_COUNT {
        pool.ladder[index] = pod::LadderPair(spec.ladder[index]);
        index += 1;
    }
    pool
}

fn custom_code(name: &str, result: &ProgramResult) -> Result<Option<u32>, String> {
    match result {
        ProgramResult::Success => Ok(None),
        ProgramResult::Failure(error) => match error {
            pinocchio::error::ProgramError::Custom(code) => Ok(Some(*code)),
            other => Err(format!("{name}: program error {other:?}")),
        },
        ProgramResult::UnknownError(error) => {
            Err(format!("{name}: unknown program error {error:?}"))
        }
    }
}

fn token_amount(harness: &Harness, address: &Pubkey, name: &str) -> Result<u64, String> {
    let account = match harness.account(address) {
        Some(account) => account,
        None => return Err(format!("{name}: missing token account {address}")),
    };
    if account.data.len() < TOKEN_AMOUNT_OFFSET + 8 {
        return Err(format!("{name}: short token account"));
    }
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&account.data[TOKEN_AMOUNT_OFFSET..TOKEN_AMOUNT_OFFSET + 8]);
    Ok(u64::from_le_bytes(buf))
}

fn funded_user(amount_in: u64) -> u64 {
    let floor = 1_000_000_000_000u64;
    if amount_in > floor {
        amount_in
    } else {
        floor
    }
}

fn client_address(key: &Pubkey) -> ClientAddress {
    ClientAddress::new(key.to_bytes())
}

fn pubkey_of_client(address: &ClientAddress) -> Pubkey {
    Pubkey::new_from_array(*address.as_bytes())
}

fn pubkey_of_program(address: &ProgramAddress) -> Pubkey {
    Pubkey::new_from_array(address.to_bytes())
}

fn program_address(key: &Pubkey) -> ProgramAddress {
    ProgramAddress::new_from_array(key.to_bytes())
}

fn system_program() -> Pubkey {
    Pubkey::new_from_array([0u8; 32])
}

#[test]
fn client_parity_section10_vectors() {
    let mut world = World::open();
    run_all(&mut world, &section10_cases());
}

#[test]
fn client_parity_random_swaps() {
    let mut world = World::open();
    run_sweep(&mut world, &sweep_cases());
}

#[test]
fn client_parity_quote_failures() {
    let mut world = World::open();
    run_all(&mut world, &failure_cases());
}
