//! Withdraw, deposit, and inventory-mark instructions.
//!
//! Withdraw accounts: authority, pool, vault A, vault B, destination A,
//! destination B, mint A, mint B, token program A, token program B.
//! Deposit accounts: authority, pool, vault, source, mint, token program.
//! The authority signs and is not writable. The pool, vaults, destinations,
//! and deposit source are writable. Mints and token programs are read-only.

use bytemuck::{Pod, Zeroable};

use crate::account::{instruction, readonly, signer, writable, ClientInstruction};
use crate::address::Address;
use crate::wire::pod_bytes;

/// Account count of a withdraw call.
pub const WITHDRAW_ACCOUNTS: usize = 10;

/// Account count of a deposit call.
pub const DEPOSIT_ACCOUNTS: usize = 6;

/// Accounts for one withdraw.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WithdrawAccounts {
    /// Pool authority. Must sign.
    pub authority: Address,
    /// Pool account the instruction writes.
    pub pool: Address,
    /// Vault A.
    pub vault_a: Address,
    /// Vault B.
    pub vault_b: Address,
    /// Destination for the mint A withdrawal.
    pub destination_a: Address,
    /// Destination for the mint B withdrawal.
    pub destination_b: Address,
    /// Mint A.
    pub mint_a: Address,
    /// Mint B.
    pub mint_b: Address,
    /// Token program that owns mint A.
    pub token_program_a: Address,
    /// Token program that owns mint B.
    pub token_program_b: Address,
}

/// Amounts and the inventory mark stamped by withdraw.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WithdrawRequest {
    /// Amount withdrawn from vault A. Zero skips that vault.
    pub amount_a: u64,
    /// Amount withdrawn from vault B. Zero skips that vault.
    pub amount_b: u64,
    /// Inventory mark stamped after the transfers.
    pub inventory_mark: i64,
}

/// Accounts for one deposit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DepositAccounts {
    /// Pool authority. Must sign, and must own the source token account.
    pub authority: Address,
    /// Pool account.
    pub pool: Address,
    /// Vault that receives the deposit.
    pub vault: Address,
    /// Source token account.
    pub source: Address,
    /// Mint of `vault` and `source`.
    pub mint: Address,
    /// Token program that owns `mint`.
    pub token_program: Address,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireWithdraw {
    amount_a: u64,
    amount_b: u64,
    inventory_mark: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireDeposit {
    amount: u64,
}

// SAFETY: both requests are `repr(C)` integers with no padding. Every bit
// pattern is valid.
unsafe impl Zeroable for WireWithdraw {}
unsafe impl Pod for WireWithdraw {}
unsafe impl Zeroable for WireDeposit {}
unsafe impl Pod for WireDeposit {}

const _: () = assert!(core::mem::size_of::<WireWithdraw>() == 24);
const _: () = assert!(core::mem::offset_of!(WireWithdraw, amount_a) == 0);
const _: () = assert!(core::mem::offset_of!(WireWithdraw, amount_b) == 8);
const _: () = assert!(core::mem::offset_of!(WireWithdraw, inventory_mark) == 16);
const _: () = assert!(core::mem::size_of::<WireDeposit>() == 8);

/// Build a withdraw instruction.
///
/// The request's inventory mark is the value the program stamps on the pool.
pub fn build_withdraw(
    program_id: Address,
    accounts: WithdrawAccounts,
    request: &WithdrawRequest,
) -> ClientInstruction {
    let metas = vec![
        signer(accounts.authority),
        writable(accounts.pool),
        writable(accounts.vault_a),
        writable(accounts.vault_b),
        writable(accounts.destination_a),
        writable(accounts.destination_b),
        readonly(accounts.mint_a),
        readonly(accounts.mint_b),
        readonly(accounts.token_program_a),
        readonly(accounts.token_program_b),
    ];
    let body = pod_bytes(&WireWithdraw {
        amount_a: request.amount_a,
        amount_b: request.amount_b,
        inventory_mark: request.inventory_mark,
    });
    instruction(
        program_id,
        metas,
        propamm_core::Instruction::Withdraw,
        &body,
    )
}

/// Build a deposit instruction.
///
/// A zero `amount` is encoded as given. The program skips the transfer.
pub fn build_deposit(
    program_id: Address,
    accounts: DepositAccounts,
    amount: u64,
) -> ClientInstruction {
    let metas = vec![
        signer(accounts.authority),
        writable(accounts.pool),
        writable(accounts.vault),
        writable(accounts.source),
        readonly(accounts.mint),
        readonly(accounts.token_program),
    ];
    let body = pod_bytes(&WireDeposit { amount });
    instruction(program_id, metas, propamm_core::Instruction::Deposit, &body)
}

#[cfg(test)]
mod tests {
    use super::{
        build_deposit, build_withdraw, DepositAccounts, WithdrawAccounts, WithdrawRequest,
        DEPOSIT_ACCOUNTS, WITHDRAW_ACCOUNTS,
    };
    use crate::address::Address;
    use crate::test_util::{assert_account, assert_body};
    use program::{
        encode_deposit_request, encode_withdraw_request, DepositRequest,
        WithdrawRequest as ProgramWithdraw, DEPOSIT_ACCOUNT_COUNT, DEPOSIT_REQUEST_LEN,
        WITHDRAW_ACCOUNT_COUNT, WITHDRAW_REQUEST_LEN,
    };

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    #[test]
    fn withdraw_matches_program_bytes_and_account_order() {
        assert_eq!(WITHDRAW_ACCOUNTS, WITHDRAW_ACCOUNT_COUNT);
        let request = WithdrawRequest {
            amount_a: 11,
            amount_b: 22,
            inventory_mark: 33,
        };
        let built = build_withdraw(
            address(9),
            WithdrawAccounts {
                authority: address(1),
                pool: address(2),
                vault_a: address(3),
                vault_b: address(4),
                destination_a: address(5),
                destination_b: address(6),
                mint_a: address(7),
                mint_b: address(8),
                token_program_a: address(10),
                token_program_b: address(11),
            },
            &request,
        );
        let mut encoded = [0u8; WITHDRAW_REQUEST_LEN];
        encode_withdraw_request(
            &ProgramWithdraw {
                amount_a: 11,
                amount_b: 22,
                inventory_mark: 33,
            },
            &mut encoded,
        )
        .expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::Withdraw.as_u8(),
            &encoded,
        );
        assert_eq!(built.accounts.len(), WITHDRAW_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_account(&built.accounts[2], &address(3), false, true);
        assert_account(&built.accounts[3], &address(4), false, true);
        assert_account(&built.accounts[4], &address(5), false, true);
        assert_account(&built.accounts[5], &address(6), false, true);
        assert_account(&built.accounts[6], &address(7), false, false);
        assert_account(&built.accounts[7], &address(8), false, false);
        assert_account(&built.accounts[8], &address(10), false, false);
        assert_account(&built.accounts[9], &address(11), false, false);
    }

    #[test]
    fn deposit_matches_program_bytes_and_account_order() {
        assert_eq!(DEPOSIT_ACCOUNTS, DEPOSIT_ACCOUNT_COUNT);
        let built = build_deposit(
            address(9),
            DepositAccounts {
                authority: address(1),
                pool: address(2),
                vault: address(3),
                source: address(4),
                mint: address(5),
                token_program: address(6),
            },
            44,
        );
        let mut encoded = [0u8; DEPOSIT_REQUEST_LEN];
        encode_deposit_request(&DepositRequest { amount: 44 }, &mut encoded)
            .expect("program encode");
        assert_body(&built, propamm_core::Instruction::Deposit.as_u8(), &encoded);
        assert_eq!(built.accounts.len(), DEPOSIT_ACCOUNTS);
        assert_account(&built.accounts[0], &address(1), true, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_account(&built.accounts[2], &address(3), false, true);
        assert_account(&built.accounts[3], &address(4), false, true);
        assert_account(&built.accounts[4], &address(5), false, false);
        assert_account(&built.accounts[5], &address(6), false, false);
    }

    #[test]
    fn withdraw_encodes_a_negative_mark() {
        let request = WithdrawRequest {
            amount_a: 0,
            amount_b: 0,
            inventory_mark: -1,
        };
        let built = build_withdraw(
            address(9),
            WithdrawAccounts {
                authority: address(1),
                pool: address(2),
                vault_a: address(3),
                vault_b: address(4),
                destination_a: address(5),
                destination_b: address(6),
                mint_a: address(7),
                mint_b: address(8),
                token_program_a: address(10),
                token_program_b: address(11),
            },
            &request,
        );
        let mut encoded = [0u8; WITHDRAW_REQUEST_LEN];
        encode_withdraw_request(
            &ProgramWithdraw {
                amount_a: 0,
                amount_b: 0,
                inventory_mark: -1,
            },
            &mut encoded,
        )
        .expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::Withdraw.as_u8(),
            &encoded,
        );
    }
}
