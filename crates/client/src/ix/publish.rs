//! Publish-price and clear-quote-sequence instructions.
//!
//! Publish accounts: authority, pool, clock. Clear accounts: authority, pool.
//! The authority signs and is not writable. The pool is writable. The clock
//! is read-only. Clear quote sequence has an empty body.

use bytemuck::{Pod, Zeroable};
use propamm_core::Fp48;

use crate::account::{
    instruction, readonly, signer_and_pool, ClientInstruction, SignerPoolAccounts,
};
use crate::address::Address;
use crate::wire::{pod_bytes, WireFp48};

/// Account count of publish price.
pub const PUBLISH_ACCOUNTS: usize = 3;

/// Account count of clear quote sequence.
pub const CLEAR_ACCOUNTS: usize = 2;

/// Authority, pool, and the clock sysvar used by publish price.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishAccounts {
    /// Pool authority. Must sign.
    pub authority: Address,
    /// Pool account the instruction writes.
    pub pool: Address,
    /// Clock sysvar.
    pub clock: Address,
}

/// Fields written by publish price.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishPriceRequest {
    /// Price written as the published or live price, selected by phase.
    pub price: Fp48,
    /// Inventory mark. A negative mark is rejected by the program.
    pub inventory_mark: i64,
    /// Quote sequence. The program requires it to be above the stored sequence.
    pub sequence: u64,
    /// Maximum quote age in slots.
    pub max_age: u64,
    /// Publication deadline in slots.
    pub deadline: u64,
    /// Scale coefficient.
    pub scale_coefficient: i64,
    /// Late scale.
    pub late_scale: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WirePublish {
    price: WireFp48,
    inventory_mark: i64,
    sequence: u64,
    max_age: u64,
    deadline: u64,
    scale_coefficient: i64,
    late_scale: i64,
}

// SAFETY: `WirePublish` is `repr(C)` over a `Pod` price and integers, with no
// implicit padding. Every bit pattern is valid.
unsafe impl Zeroable for WirePublish {}
unsafe impl Pod for WirePublish {}

const _: () = assert!(core::mem::size_of::<WirePublish>() == 64);
const _: () = assert!(core::mem::align_of::<WirePublish>() == 8);
const _: () = assert!(core::mem::offset_of!(WirePublish, price) == 0);
const _: () = assert!(core::mem::offset_of!(WirePublish, inventory_mark) == 16);
const _: () = assert!(core::mem::offset_of!(WirePublish, sequence) == 24);
const _: () = assert!(core::mem::offset_of!(WirePublish, max_age) == 32);
const _: () = assert!(core::mem::offset_of!(WirePublish, deadline) == 40);
const _: () = assert!(core::mem::offset_of!(WirePublish, scale_coefficient) == 48);
const _: () = assert!(core::mem::offset_of!(WirePublish, late_scale) == 56);

/// Build a publish-price instruction.
///
/// Accounts, in order: authority, pool, clock.
pub fn build_publish_price(
    program_id: Address,
    accounts: PublishAccounts,
    request: &PublishPriceRequest,
) -> ClientInstruction {
    let mut metas = signer_and_pool(SignerPoolAccounts {
        signer: accounts.authority,
        pool: accounts.pool,
    });
    metas.push(readonly(accounts.clock));
    let body = pod_bytes(&WirePublish {
        price: WireFp48(request.price),
        inventory_mark: request.inventory_mark,
        sequence: request.sequence,
        max_age: request.max_age,
        deadline: request.deadline,
        scale_coefficient: request.scale_coefficient,
        late_scale: request.late_scale,
    });
    instruction(
        program_id,
        metas,
        propamm_core::Instruction::PublishPrice,
        &body,
    )
}

/// Build a clear-quote-sequence instruction.
///
/// Accounts, in order: authority, pool. The body is empty.
pub fn build_clear_quote_sequence(
    program_id: Address,
    accounts: SignerPoolAccounts,
) -> ClientInstruction {
    instruction(
        program_id,
        signer_and_pool(accounts),
        propamm_core::Instruction::ClearQuoteSequence,
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::{
        build_clear_quote_sequence, build_publish_price, PublishAccounts, PublishPriceRequest,
        CLEAR_ACCOUNTS, PUBLISH_ACCOUNTS,
    };
    use crate::account::SignerPoolAccounts;
    use crate::address::Address;
    use crate::test_util::{assert_account, assert_body};
    use program::{
        encode_publish_request, pod, PublishRequest, CLEAR_ACCOUNT_COUNT, PUBLISH_ACCOUNT_COUNT,
        PUBLISH_REQUEST_LEN,
    };
    use propamm_core::{Fp48, FP48_ONE};

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    #[test]
    fn publish_matches_program_bytes_and_account_order() {
        assert_eq!(PUBLISH_ACCOUNTS, PUBLISH_ACCOUNT_COUNT);
        let request = PublishPriceRequest {
            price: Fp48::new(2 * FP48_ONE),
            inventory_mark: 1_000,
            sequence: 7,
            max_age: 20,
            deadline: 40,
            scale_coefficient: 3,
            late_scale: 4,
        };
        let built = build_publish_price(
            address(9),
            PublishAccounts {
                authority: address(1),
                pool: address(2),
                clock: address(3),
            },
            &request,
        );
        let program = PublishRequest {
            price: pod::Fp48(request.price),
            inventory_mark: request.inventory_mark,
            sequence: request.sequence,
            max_age: request.max_age,
            deadline: request.deadline,
            scale_coefficient: request.scale_coefficient,
            late_scale: request.late_scale,
        };
        let mut encoded = [0u8; PUBLISH_REQUEST_LEN];
        encode_publish_request(&program, &mut encoded).expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::PublishPrice.as_u8(),
            &encoded,
        );
        assert_eq!(built.accounts.len(), PUBLISH_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_account(&built.accounts[2], &address(3), false, false);
    }

    #[test]
    fn clear_quote_sequence_has_empty_body() {
        assert_eq!(CLEAR_ACCOUNTS, CLEAR_ACCOUNT_COUNT);
        let built = build_clear_quote_sequence(
            address(9),
            SignerPoolAccounts {
                signer: address(1),
                pool: address(2),
            },
        );
        assert_body(
            &built,
            propamm_core::Instruction::ClearQuoteSequence.as_u8(),
            &[],
        );
        assert_eq!(built.accounts.len(), CLEAR_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
    }
}
