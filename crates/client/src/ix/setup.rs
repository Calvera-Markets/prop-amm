//! Setup-write and advance-to-live-quotes instructions.
//!
//! Setup writes take the authority and the pool. Advance appends the clock
//! sysvar. The authority signs and is not writable. The pool is writable.
//! The clock is read-only.

use bytemuck::{Pod, Zeroable};
use propamm_core::{Fp48, LadderPair, LADDER_PAIR_COUNT};

use crate::account::{
    instruction, readonly, signer_and_pool, ClientInstruction, SignerPoolAccounts,
};
use crate::address::Address;
use crate::wire::{pod_bytes, wire_ladder, WireFp48, WireLadderPair};

/// Account count of a setup write.
pub const SETUP_WRITE_ACCOUNTS: usize = 2;

/// Account count of advance to live quotes.
pub const ADVANCE_ACCOUNTS: usize = 3;

/// Authority, pool, and the clock sysvar used by advance to live quotes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdvanceAccounts {
    /// Pool authority. Must sign.
    pub authority: Address,
    /// Pool account the instruction writes.
    pub pool: Address,
    /// Clock sysvar.
    pub clock: Address,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireBaseAddend {
    value: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireLadder {
    ladder: [WireLadderPair; LADDER_PAIR_COUNT],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireLateScale {
    late_scale: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireQuoteDivisor {
    quote_divisor: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireDirectionScales {
    direction_scale_0: i64,
    direction_scale_1: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireAdvance {
    live_price: WireFp48,
    quote_sequence: u64,
}

// SAFETY: each request is `repr(C)` over `Pod` fields with no implicit padding.
// Every bit pattern is valid.
unsafe impl Zeroable for WireBaseAddend {}
unsafe impl Pod for WireBaseAddend {}
unsafe impl Zeroable for WireLadder {}
unsafe impl Pod for WireLadder {}
unsafe impl Zeroable for WireLateScale {}
unsafe impl Pod for WireLateScale {}
unsafe impl Zeroable for WireQuoteDivisor {}
unsafe impl Pod for WireQuoteDivisor {}
unsafe impl Zeroable for WireDirectionScales {}
unsafe impl Pod for WireDirectionScales {}
unsafe impl Zeroable for WireAdvance {}
unsafe impl Pod for WireAdvance {}

const _: () = assert!(core::mem::size_of::<WireBaseAddend>() == 8);
const _: () = assert!(core::mem::size_of::<WireLadder>() == 160);
const _: () = assert!(core::mem::size_of::<WireLateScale>() == 8);
const _: () = assert!(core::mem::size_of::<WireQuoteDivisor>() == 8);
const _: () = assert!(core::mem::size_of::<WireDirectionScales>() == 16);
const _: () = assert!(core::mem::size_of::<WireAdvance>() == 24);
const _: () = assert!(core::mem::offset_of!(WireAdvance, live_price) == 0);
const _: () = assert!(core::mem::offset_of!(WireAdvance, quote_sequence) == 16);

fn setup_instruction(
    program_id: Address,
    accounts: SignerPoolAccounts,
    discriminator: propamm_core::Instruction,
    body: &[u8],
) -> ClientInstruction {
    instruction(program_id, signer_and_pool(accounts), discriminator, body)
}

/// Build a set-base-addend instruction. The program stores the low 16 bits.
pub fn build_set_base_addend(
    program_id: Address,
    accounts: SignerPoolAccounts,
    value: u64,
) -> ClientInstruction {
    let body = pod_bytes(&WireBaseAddend { value });
    setup_instruction(
        program_id,
        accounts,
        propamm_core::Instruction::SetBaseAddend,
        &body,
    )
}

/// Build a set-ladder instruction.
pub fn build_set_ladder(
    program_id: Address,
    accounts: SignerPoolAccounts,
    ladder: &[LadderPair; LADDER_PAIR_COUNT],
) -> ClientInstruction {
    let body = pod_bytes(&WireLadder {
        ladder: wire_ladder(ladder),
    });
    setup_instruction(
        program_id,
        accounts,
        propamm_core::Instruction::SetLadder,
        &body,
    )
}

/// Build a set-late-scale instruction.
pub fn build_set_late_scale(
    program_id: Address,
    accounts: SignerPoolAccounts,
    late_scale: i64,
) -> ClientInstruction {
    let body = pod_bytes(&WireLateScale { late_scale });
    setup_instruction(
        program_id,
        accounts,
        propamm_core::Instruction::SetLateScale,
        &body,
    )
}

/// Build a set-quote-divisor instruction.
pub fn build_set_quote_divisor(
    program_id: Address,
    accounts: SignerPoolAccounts,
    quote_divisor: u64,
) -> ClientInstruction {
    let body = pod_bytes(&WireQuoteDivisor { quote_divisor });
    setup_instruction(
        program_id,
        accounts,
        propamm_core::Instruction::SetQuoteDivisor,
        &body,
    )
}

/// Build a set-direction-scales instruction.
pub fn build_set_direction_scales(
    program_id: Address,
    accounts: SignerPoolAccounts,
    direction_scale_0: i64,
    direction_scale_1: i64,
) -> ClientInstruction {
    let body = pod_bytes(&WireDirectionScales {
        direction_scale_0,
        direction_scale_1,
    });
    setup_instruction(
        program_id,
        accounts,
        propamm_core::Instruction::SetDirectionScales,
        &body,
    )
}

/// Build an advance-to-live-quotes instruction.
///
/// Accounts, in order: authority, pool, clock.
pub fn build_advance_to_live_quotes(
    program_id: Address,
    accounts: AdvanceAccounts,
    live_price: Fp48,
    quote_sequence: u64,
) -> ClientInstruction {
    let mut metas = signer_and_pool(SignerPoolAccounts {
        signer: accounts.authority,
        pool: accounts.pool,
    });
    metas.push(readonly(accounts.clock));
    let body = pod_bytes(&WireAdvance {
        live_price: WireFp48(live_price),
        quote_sequence,
    });
    instruction(
        program_id,
        metas,
        propamm_core::Instruction::AdvanceToLiveQuotes,
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        build_advance_to_live_quotes, build_set_base_addend, build_set_direction_scales,
        build_set_ladder, build_set_late_scale, build_set_quote_divisor, AdvanceAccounts,
        ADVANCE_ACCOUNTS, SETUP_WRITE_ACCOUNTS,
    };
    use crate::account::SignerPoolAccounts;
    use crate::address::Address;
    use crate::test_util::{assert_account, assert_body};
    use core::mem::size_of;
    use program::{
        encode_advance_to_live_quotes, encode_set_base_addend, encode_set_direction_scales,
        encode_set_ladder, encode_set_late_scale, encode_set_quote_divisor, pod,
        AdvanceToLiveQuotesRequest, SetBaseAddendRequest, SetDirectionScalesRequest,
        SetLadderRequest, SetLateScaleRequest, SetQuoteDivisorRequest, ADVANCE_ACCOUNT_COUNT,
        SETUP_WRITE_ACCOUNT_COUNT,
    };
    use propamm_core::{Fp48, LadderPair, FP48_ONE};

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    fn accounts() -> SignerPoolAccounts {
        SignerPoolAccounts {
            signer: address(1),
            pool: address(2),
        }
    }

    fn assert_setup_accounts(built: &crate::account::ClientInstruction) {
        assert_eq!(built.accounts.len(), SETUP_WRITE_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_eq!(built.program_id, address(9));
    }

    #[test]
    fn setup_writes_match_program_bytes_and_account_order() {
        assert_eq!(SETUP_WRITE_ACCOUNTS, SETUP_WRITE_ACCOUNT_COUNT);
        let program_id = address(9);

        let value = 0x1_0005u64;
        let built = build_set_base_addend(program_id.clone(), accounts(), value);
        let mut encoded = [0u8; size_of::<SetBaseAddendRequest>()];
        encode_set_base_addend(&SetBaseAddendRequest { value }, &mut encoded).expect("base");
        assert_body(
            &built,
            propamm_core::Instruction::SetBaseAddend.as_u8(),
            &encoded,
        );
        assert_setup_accounts(&built);

        let ladder = [LadderPair { key: 1, value: 2 }; 10];
        let built = build_set_ladder(program_id.clone(), accounts(), &ladder);
        let mut encoded = [0u8; size_of::<SetLadderRequest>()];
        encode_set_ladder(
            &SetLadderRequest {
                ladder: [pod::LadderPair(ladder[0]); 10],
            },
            &mut encoded,
        )
        .expect("ladder");
        assert_body(
            &built,
            propamm_core::Instruction::SetLadder.as_u8(),
            &encoded,
        );
        assert_setup_accounts(&built);

        let late_scale = 4i64;
        let built = build_set_late_scale(program_id.clone(), accounts(), late_scale);
        let mut encoded = [0u8; size_of::<SetLateScaleRequest>()];
        encode_set_late_scale(&SetLateScaleRequest { late_scale }, &mut encoded).expect("late");
        assert_body(
            &built,
            propamm_core::Instruction::SetLateScale.as_u8(),
            &encoded,
        );
        assert_setup_accounts(&built);

        let quote_divisor = 9u64;
        let built = build_set_quote_divisor(program_id.clone(), accounts(), quote_divisor);
        let mut encoded = [0u8; size_of::<SetQuoteDivisorRequest>()];
        encode_set_quote_divisor(&SetQuoteDivisorRequest { quote_divisor }, &mut encoded)
            .expect("divisor");
        assert_body(
            &built,
            propamm_core::Instruction::SetQuoteDivisor.as_u8(),
            &encoded,
        );
        assert_setup_accounts(&built);

        let built = build_set_direction_scales(program_id, accounts(), 5, 6);
        let mut encoded = [0u8; size_of::<SetDirectionScalesRequest>()];
        encode_set_direction_scales(
            &SetDirectionScalesRequest {
                direction_scale_0: 5,
                direction_scale_1: 6,
            },
            &mut encoded,
        )
        .expect("scales");
        assert_body(
            &built,
            propamm_core::Instruction::SetDirectionScales.as_u8(),
            &encoded,
        );
        assert_setup_accounts(&built);
    }

    #[test]
    fn advance_appends_clock_and_matches_program_bytes() {
        assert_eq!(ADVANCE_ACCOUNTS, ADVANCE_ACCOUNT_COUNT);
        let live_price = Fp48::new(3 * FP48_ONE);
        let quote_sequence = 11u64;
        let built = build_advance_to_live_quotes(
            address(9),
            AdvanceAccounts {
                authority: address(1),
                pool: address(2),
                clock: address(3),
            },
            live_price,
            quote_sequence,
        );
        let mut encoded = [0u8; size_of::<AdvanceToLiveQuotesRequest>()];
        encode_advance_to_live_quotes(
            &AdvanceToLiveQuotesRequest {
                live_price: pod::Fp48(live_price),
                quote_sequence,
            },
            &mut encoded,
        )
        .expect("advance");
        assert_body(
            &built,
            propamm_core::Instruction::AdvanceToLiveQuotes.as_u8(),
            &encoded,
        );
        assert_eq!(built.accounts.len(), ADVANCE_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_account(&built.accounts[2], &address(3), false, false);
    }
}
