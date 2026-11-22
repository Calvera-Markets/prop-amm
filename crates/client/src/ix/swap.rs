//! Short-swap instruction.
//!
//! Accounts: user, pool, vault A, vault B, user token A, user token B, mint A,
//! mint B, token program A, token program B, clock, instructions sysvar,
//! last-restart sysvar, source authority. The body is a little-endian amount
//! followed by a direction byte, 0 or 1.

use bytemuck::{Pod, Zeroable};
use propamm_core::Direction;

use crate::account::{instruction, readonly, signer, writable, ClientInstruction};
use crate::address::Address;
use crate::wire::pod_bytes;

/// Account count of a short swap.
pub const SHORT_SWAP_ACCOUNTS: usize = 14;

/// Accounts for one short swap.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShortSwapAccounts {
    /// User account. Not required to sign.
    pub user: Address,
    /// Pool account.
    pub pool: Address,
    /// Vault A.
    pub vault_a: Address,
    /// Vault B.
    pub vault_b: Address,
    /// User token account for mint A.
    pub user_token_a: Address,
    /// User token account for mint B.
    pub user_token_b: Address,
    /// Mint A.
    pub mint_a: Address,
    /// Mint B.
    pub mint_b: Address,
    /// Token program for mint A.
    pub token_program_a: Address,
    /// Token program for mint B.
    pub token_program_b: Address,
    /// Clock sysvar.
    pub clock: Address,
    /// Instructions sysvar.
    pub instructions: Address,
    /// Last-restart sysvar.
    pub last_restart: Address,
    /// Owner of the source token account. Must sign.
    pub source_authority: Address,
}

/// Packed short-swap body. One `bytemuck` write covers the amount and direction.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct ShortSwapBody {
    amount_in: u64,
    direction: u8,
}

// SAFETY: `ShortSwapBody` is packed, every bit pattern is valid, and the two
// fields occupy 9 bytes with no padding.
unsafe impl Zeroable for ShortSwapBody {}
unsafe impl Pod for ShortSwapBody {}

const _: () = assert!(core::mem::size_of::<ShortSwapBody>() == 9);

/// Build a short-swap instruction.
///
/// Direction 0 is byte 0 and direction 1 is byte 1.
pub fn build_short_swap(
    program_id: Address,
    accounts: ShortSwapAccounts,
    amount_in: u64,
    direction: &Direction,
) -> ClientInstruction {
    let ShortSwapAccounts {
        user,
        pool,
        vault_a,
        vault_b,
        user_token_a,
        user_token_b,
        mint_a,
        mint_b,
        token_program_a,
        token_program_b,
        clock,
        instructions,
        last_restart,
        source_authority,
    } = accounts;
    let mut metas = Vec::with_capacity(SHORT_SWAP_ACCOUNTS);
    metas.push(readonly(user));
    metas.push(writable(pool));
    metas.push(writable(vault_a));
    metas.push(writable(vault_b));
    metas.push(writable(user_token_a));
    metas.push(writable(user_token_b));
    metas.push(readonly(mint_a));
    metas.push(readonly(mint_b));
    metas.push(readonly(token_program_a));
    metas.push(readonly(token_program_b));
    metas.push(readonly(clock));
    metas.push(readonly(instructions));
    metas.push(readonly(last_restart));
    metas.push(signer(source_authority));
    let direction_byte = match direction {
        Direction::Zero => 0,
        Direction::One => 1,
    };
    let body = pod_bytes(&ShortSwapBody {
        amount_in,
        direction: direction_byte,
    });
    instruction(
        program_id,
        metas,
        propamm_core::Instruction::ShortSwap,
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::{build_short_swap, ShortSwapAccounts, SHORT_SWAP_ACCOUNTS};
    use crate::address::Address;
    use crate::test_util::assert_account;
    use propamm_core::Direction;

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    fn accounts() -> ShortSwapAccounts {
        ShortSwapAccounts {
            user: address(1),
            pool: address(2),
            vault_a: address(3),
            vault_b: address(4),
            user_token_a: address(5),
            user_token_b: address(6),
            mint_a: address(7),
            mint_b: address(8),
            token_program_a: address(9),
            token_program_b: address(10),
            clock: address(11),
            instructions: address(12),
            last_restart: address(13),
            source_authority: address(14),
        }
    }

    fn assert_prefix(built: &crate::account::ClientInstruction) {
        assert_eq!(built.data[0], propamm_core::Instruction::ShortSwap.as_u8());
        assert_eq!(built.program_id, address(20));
        assert_account(&built.accounts[0], &address(1), false, false);
        assert_account(&built.accounts[1], &address(2), false, true);
        assert_account(&built.accounts[2], &address(3), false, true);
        assert_account(&built.accounts[3], &address(4), false, true);
        assert_account(&built.accounts[4], &address(5), false, true);
        assert_account(&built.accounts[5], &address(6), false, true);
        assert_account(&built.accounts[6], &address(7), false, false);
        assert_account(&built.accounts[7], &address(8), false, false);
        assert_account(&built.accounts[8], &address(9), false, false);
        assert_account(&built.accounts[9], &address(10), false, false);
        assert_account(&built.accounts[10], &address(11), false, false);
        assert_account(&built.accounts[11], &address(12), false, false);
        assert_account(&built.accounts[12], &address(13), false, false);
        assert_account(&built.accounts[13], &address(14), true, false);
    }

    #[test]
    fn short_swap_packs_amount_and_direction() {
        let built = build_short_swap(address(20), accounts(), 1_000, &Direction::Zero);
        assert_eq!(built.accounts.len(), SHORT_SWAP_ACCOUNTS);
        assert_prefix(&built);
        assert_eq!(built.data.len(), 10);
        assert_eq!(&built.data[1..9], &1_000u64.to_le_bytes());
        assert_eq!(built.data[9], 0);

        let built = build_short_swap(address(20), accounts(), 2_000, &Direction::One);
        assert_eq!(&built.data[1..9], &2_000u64.to_le_bytes());
        assert_eq!(built.data[9], 1);
    }
}
