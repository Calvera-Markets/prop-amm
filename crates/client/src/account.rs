//! Built instruction and its account metas.

use crate::address::Address;

/// One account passed to a program instruction, in processor order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountMeta {
    /// Account address.
    pub address: Address,
    /// Whether the transaction must sign for this account.
    pub is_signer: bool,
    /// Whether the instruction writes this account.
    pub is_writable: bool,
}

/// Instruction the client can submit to the program.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientInstruction {
    /// Program that executes the instruction.
    pub program_id: Address,
    /// Accounts in the order the processor reads them.
    pub accounts: Vec<AccountMeta>,
    /// Discriminator byte followed by the packed request body.
    pub data: Vec<u8>,
}

/// Read-only signer and the writable pool that follows it.
///
/// Setup writes, clear quote sequence, and the other authority instructions
/// use the pool authority as the signer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignerPoolAccounts {
    /// Account that must sign.
    pub signer: Address,
    /// Pool account the instruction writes.
    pub pool: Address,
}

pub(crate) fn signer_writable(address: Address) -> AccountMeta {
    AccountMeta {
        address,
        is_signer: true,
        is_writable: true,
    }
}

pub(crate) fn signer(address: Address) -> AccountMeta {
    AccountMeta {
        address,
        is_signer: true,
        is_writable: false,
    }
}

pub(crate) fn writable(address: Address) -> AccountMeta {
    AccountMeta {
        address,
        is_signer: false,
        is_writable: true,
    }
}

pub(crate) fn readonly(address: Address) -> AccountMeta {
    AccountMeta {
        address,
        is_signer: false,
        is_writable: false,
    }
}

pub(crate) fn instruction(
    program_id: Address,
    accounts: Vec<AccountMeta>,
    discriminator: propamm_core::Instruction,
    body: &[u8],
) -> ClientInstruction {
    let mut data = Vec::with_capacity(1 + body.len());
    data.push(discriminator.as_u8());
    data.extend_from_slice(body);
    ClientInstruction {
        program_id,
        accounts,
        data,
    }
}

pub(crate) fn signer_and_pool(accounts: SignerPoolAccounts) -> Vec<AccountMeta> {
    vec![signer(accounts.signer), writable(accounts.pool)]
}
