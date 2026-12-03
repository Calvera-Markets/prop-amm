//! Create-pool instruction, setup and live forms.
//!
//! Setup accounts: admin, pool, vault A, vault B, mint A, mint B, token
//! program A, token program B, system program. The live form appends the
//! clock sysvar. The admin signs and is writable. The pool and both vaults
//! are writable.

use bytemuck::{Pod, Zeroable};
use propamm_core::{
    CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, CURVE_BAND_COUNT, LADDER_PAIR_COUNT,
    ORACLE_BAND_COUNT,
};

use crate::account::{instruction, readonly, signer_writable, writable, ClientInstruction};
use crate::address::Address;
use crate::error::ClientError;
use crate::wire::{
    pod_bytes, wire_address, wire_curve, wire_ladder, wire_oracle, WireAddress, WireCurveBand,
    WireDivisorPair, WireFp48, WireLadderPair, WireOracleBand,
};

/// Account count of the setup create form.
pub const CREATE_SETUP_ACCOUNTS: usize = 9;

/// Account count of the live create form.
pub const CREATE_LIVE_ACCOUNTS: usize = 10;

/// Create landing form.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreateLanding {
    /// Lands on `Created`. Nine accounts, no clock.
    Setup,
    /// Lands on `LiveQuotes`. The clock sysvar follows the system program.
    Live,
}

impl CreateLanding {
    const fn as_u8(self) -> u8 {
        match self {
            Self::Setup => 0,
            Self::Live => 1,
        }
    }
}

/// Accounts for one create instruction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatePoolAccounts {
    /// Admin signer and rent payer.
    pub admin: Address,
    /// Uninitialized pool address.
    pub pool: Address,
    /// Uninitialized vault A address.
    pub vault_a: Address,
    /// Uninitialized vault B address.
    pub vault_b: Address,
    /// Mint A.
    pub mint_a: Address,
    /// Mint B.
    pub mint_b: Address,
    /// Token program that owns mint A.
    pub token_program_a: Address,
    /// Token program that owns mint B.
    pub token_program_b: Address,
    /// System program.
    pub system_program: Address,
    /// Clock sysvar. Present only for [`CreateLanding::Live`].
    pub clock: Option<Address>,
}

/// Packed fields of a create-pool request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatePoolRequest {
    /// Landing form.
    pub landing: CreateLanding,
    /// Fallback authority and the initial pool authority.
    pub fallback: Address,
    /// Mint A.
    pub mint_a: Address,
    /// Mint B.
    pub mint_b: Address,
    /// Inventory mark. A negative mark is rejected by the program.
    pub inventory_mark: i64,
    /// Published price.
    pub published_price: Fp48,
    /// Live price. The setup form stores zero on the pool.
    pub live_price: Fp48,
    /// Quote sequence.
    pub quote_sequence: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Original quote slot. The live form replaces this with the clock slot.
    pub quote_slot: u64,
    /// Base addend. The program stores the low 16 bits.
    pub base_addend: u64,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Late scale.
    pub late_scale: i64,
    /// Packed quote divisor.
    pub quote_divisor: u64,
    /// Direction-0 scale.
    pub direction_scale_0: i64,
    /// Direction-1 scale.
    pub direction_scale_1: i64,
    /// Band divisor pair.
    pub divisors: DivisorPair,
    /// Three curve bands.
    pub curve: [CurveBand; CURVE_BAND_COUNT],
    /// Three oracle bands.
    pub oracle: [OracleBand; ORACLE_BAND_COUNT],
    /// Ten ladder pairs.
    pub ladder: [LadderPair; LADDER_PAIR_COUNT],
    /// Curve threshold word stored on the pool. Zero turns the tangent path off.
    pub curve_threshold: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireCreateRequest {
    landing: u8,
    _pad_header: [u8; 7],
    fallback: WireAddress,
    mint_a: WireAddress,
    mint_b: WireAddress,
    inventory_mark: i64,
    published_price: WireFp48,
    live_price: WireFp48,
    quote_sequence: u64,
    max_age: u64,
    quote_slot: u64,
    base_addend: u64,
    scale_coefficient: i64,
    late_scale: i64,
    quote_divisor: u64,
    direction_scale_0: i64,
    direction_scale_1: i64,
    divisors: WireDivisorPair,
    curve: [WireCurveBand; CURVE_BAND_COUNT],
    oracle: [WireOracleBand; ORACLE_BAND_COUNT],
    ladder: [WireLadderPair; LADDER_PAIR_COUNT],
    curve_threshold: u64,
}

// SAFETY: `WireCreateRequest` is `repr(C)`, every field is `Pod`, and the
// explicit header padding removes the gap before the first address. Every bit
// pattern of those fields is valid.
unsafe impl Zeroable for WireCreateRequest {}
unsafe impl Pod for WireCreateRequest {}

const _: () = assert!(core::mem::size_of::<WireCreateRequest>() == 736);
const _: () = assert!(core::mem::align_of::<WireCreateRequest>() == 8);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, landing) == 0);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, fallback) == 8);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, inventory_mark) == 104);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, published_price) == 112);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, curve) == 232);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, oracle) == 352);
const _: () = assert!(core::mem::offset_of!(WireCreateRequest, ladder) == 568);

/// Build a create-pool instruction.
///
/// Returns [`ClientError::CreateClockMismatch`] when a setup request carries a
/// clock or a live request omits one.
pub fn build_create_pool(
    program_id: Address,
    accounts: CreatePoolAccounts,
    request: &CreatePoolRequest,
) -> Result<ClientInstruction, ClientError> {
    let CreatePoolAccounts {
        admin,
        pool,
        vault_a,
        vault_b,
        mint_a,
        mint_b,
        token_program_a,
        token_program_b,
        system_program,
        clock,
    } = accounts;
    let clock = match (request.landing, clock) {
        (CreateLanding::Setup, None) => None,
        (CreateLanding::Live, Some(clock)) => Some(clock),
        (CreateLanding::Setup, Some(_)) | (CreateLanding::Live, None) => {
            return Err(ClientError::CreateClockMismatch);
        }
    };
    let capacity = match clock {
        Some(_) => CREATE_LIVE_ACCOUNTS,
        None => CREATE_SETUP_ACCOUNTS,
    };
    let mut metas = Vec::with_capacity(capacity);
    metas.push(signer_writable(admin));
    metas.push(writable(pool));
    metas.push(writable(vault_a));
    metas.push(writable(vault_b));
    metas.push(readonly(mint_a));
    metas.push(readonly(mint_b));
    metas.push(readonly(token_program_a));
    metas.push(readonly(token_program_b));
    metas.push(readonly(system_program));
    if let Some(clock) = clock {
        metas.push(readonly(clock));
    }
    let body = encode_create(request);
    Ok(instruction(
        program_id,
        metas,
        propamm_core::Instruction::CreatePool,
        &body,
    ))
}

fn encode_create(request: &CreatePoolRequest) -> Vec<u8> {
    let wire = WireCreateRequest {
        landing: request.landing.as_u8(),
        _pad_header: [0; 7],
        fallback: wire_address(&request.fallback),
        mint_a: wire_address(&request.mint_a),
        mint_b: wire_address(&request.mint_b),
        inventory_mark: request.inventory_mark,
        published_price: WireFp48(request.published_price),
        live_price: WireFp48(request.live_price),
        quote_sequence: request.quote_sequence,
        max_age: request.max_age,
        quote_slot: request.quote_slot,
        base_addend: request.base_addend,
        scale_coefficient: request.scale_coefficient,
        late_scale: request.late_scale,
        quote_divisor: request.quote_divisor,
        direction_scale_0: request.direction_scale_0,
        direction_scale_1: request.direction_scale_1,
        divisors: WireDivisorPair(request.divisors),
        curve: wire_curve(&request.curve),
        oracle: wire_oracle(&request.oracle),
        ladder: wire_ladder(&request.ladder),
        curve_threshold: request.curve_threshold,
    };
    pod_bytes(&wire)
}

#[cfg(test)]
mod tests {
    use super::{
        build_create_pool, CreateLanding, CreatePoolAccounts, CreatePoolRequest,
        CREATE_LIVE_ACCOUNTS, CREATE_SETUP_ACCOUNTS,
    };
    use crate::account::AccountMeta;
    use crate::address::Address;
    use crate::error::ClientError;
    use crate::test_util::{assert_account, assert_body, pod_address};
    use program::{
        encode_create_request, pod, CreateRequest, CREATE_REQUEST_LEN, LANDING_LIVE, LANDING_SETUP,
        LIVE_ACCOUNT_COUNT, SETUP_ACCOUNT_COUNT,
    };
    use propamm_core::{CurveBand, DivisorPair, Fp48, LadderPair, OracleBand, FP48_ONE};

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    fn sample_accounts(clock: Option<Address>) -> CreatePoolAccounts {
        CreatePoolAccounts {
            admin: address(1),
            pool: address(2),
            vault_a: address(3),
            vault_b: address(4),
            mint_a: address(5),
            mint_b: address(6),
            token_program_a: address(7),
            token_program_b: address(8),
            system_program: address(9),
            clock,
        }
    }

    fn sample(landing: CreateLanding) -> (CreatePoolRequest, CreateRequest) {
        let curve = CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -10,
            high_edge: 10,
            mode: 1,
            _pad: [0; 7],
        };
        let oracle = OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100,
            mode: 1,
            _pad: [0; 7],
        };
        let ladder = [LadderPair { key: 1, value: 2 }; 10];
        let fallback = address(11);
        let mint_a = address(12);
        let mint_b = address(13);
        let published = Fp48::new(2 * FP48_ONE);
        let live = Fp48::new(3 * FP48_ONE);
        let divisors = DivisorPair {
            first: 1,
            second: 2,
        };
        let landing_byte = match landing {
            CreateLanding::Setup => LANDING_SETUP,
            CreateLanding::Live => LANDING_LIVE,
        };
        let client = CreatePoolRequest {
            landing,
            fallback: fallback.clone(),
            mint_a: mint_a.clone(),
            mint_b: mint_b.clone(),
            inventory_mark: 1_000,
            published_price: published,
            live_price: live,
            quote_sequence: 7,
            max_age: 20,
            quote_slot: 11,
            base_addend: 0x1_0005,
            scale_coefficient: 3,
            late_scale: 4,
            quote_divisor: 9,
            direction_scale_0: 5,
            direction_scale_1: 6,
            divisors,
            curve: [curve; 3],
            oracle: [oracle; 3],
            ladder,
            curve_threshold: 0,
        };
        let program = CreateRequest {
            landing: landing_byte,
            _pad_header: [0; 7],
            fallback: pod_address(&fallback),
            mint_a: pod_address(&mint_a),
            mint_b: pod_address(&mint_b),
            inventory_mark: 1_000,
            published_price: pod::Fp48(published),
            live_price: pod::Fp48(live),
            quote_sequence: 7,
            max_age: 20,
            quote_slot: 11,
            base_addend: 0x1_0005,
            scale_coefficient: 3,
            late_scale: 4,
            quote_divisor: 9,
            direction_scale_0: 5,
            direction_scale_1: 6,
            divisors: pod::DivisorPair(divisors),
            curve: [pod::CurveBand(curve); 3],
            oracle: [pod::OracleBand(oracle); 3],
            ladder: [pod::LadderPair(ladder[0]); 10],
            curve_threshold: 0,
        };
        (client, program)
    }

    fn assert_create_accounts(accounts: &[AccountMeta], with_clock: bool) {
        let keys = sample_accounts(if with_clock { Some(address(15)) } else { None });
        assert_account(&accounts[0], &keys.admin, true, true);
        assert_account(&accounts[1], &keys.pool, false, true);
        assert_account(&accounts[2], &keys.vault_a, false, true);
        assert_account(&accounts[3], &keys.vault_b, false, true);
        assert_account(&accounts[4], &keys.mint_a, false, false);
        assert_account(&accounts[5], &keys.mint_b, false, false);
        assert_account(&accounts[6], &keys.token_program_a, false, false);
        assert_account(&accounts[7], &keys.token_program_b, false, false);
        assert_account(&accounts[8], &keys.system_program, false, false);
        if with_clock {
            assert_account(&accounts[9], &address(15), false, false);
            assert_eq!(accounts.len(), CREATE_LIVE_ACCOUNTS);
        } else {
            assert_eq!(accounts.len(), CREATE_SETUP_ACCOUNTS);
        }
    }

    #[test]
    fn create_setup_matches_program_bytes_and_account_order() {
        assert_eq!(CREATE_SETUP_ACCOUNTS, SETUP_ACCOUNT_COUNT);
        let (request, program) = sample(CreateLanding::Setup);
        let built = build_create_pool(address(20), sample_accounts(None), &request).expect("setup");
        let mut encoded = [0u8; CREATE_REQUEST_LEN];
        encode_create_request(&program, &mut encoded).expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::CreatePool.as_u8(),
            &encoded,
        );
        assert_eq!(built.program_id, address(20));
        assert_create_accounts(&built.accounts, false);
    }

    #[test]
    fn create_live_appends_clock_and_matches_program_bytes() {
        assert_eq!(CREATE_LIVE_ACCOUNTS, LIVE_ACCOUNT_COUNT);
        let (request, program) = sample(CreateLanding::Live);
        let built = build_create_pool(address(20), sample_accounts(Some(address(15))), &request)
            .expect("live");
        let mut encoded = [0u8; CREATE_REQUEST_LEN];
        encode_create_request(&program, &mut encoded).expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::CreatePool.as_u8(),
            &encoded,
        );
        assert_create_accounts(&built.accounts, true);
    }

    #[test]
    fn create_rejects_clock_that_disagrees_with_landing() {
        let (setup, _) = sample(CreateLanding::Setup);
        let err = build_create_pool(address(20), sample_accounts(Some(address(15))), &setup)
            .expect_err("setup with clock");
        assert_eq!(err, ClientError::CreateClockMismatch);

        let (live, _) = sample(CreateLanding::Live);
        let err = build_create_pool(address(20), sample_accounts(None), &live)
            .expect_err("live without clock");
        assert_eq!(err, ClientError::CreateClockMismatch);
    }
}
