//! Commit-curve and commit-oracle instructions.
//!
//! Accounts: authority, pool, and optionally vault A then vault B. The two
//! vaults are present together. The authority signs and is not writable. The
//! pool is writable. The vaults are read-only because commit only reads their
//! balances.

use bytemuck::{Pod, Zeroable};
use propamm_core::{CurveBand, OracleBand, CURVE_BAND_COUNT, ORACLE_BAND_COUNT};

use crate::account::{
    instruction, readonly, signer_and_pool, ClientInstruction, SignerPoolAccounts,
};
use crate::address::Address;
use crate::wire::{pod_bytes, wire_curve, wire_oracle, WireCurveBand, WireOracleBand};

/// Account count when commit omits the vaults.
pub const COMMIT_ACCOUNTS: usize = 2;

/// Account count when commit includes both vaults.
pub const COMMIT_ACCOUNTS_WITH_VAULTS: usize = 4;

/// Vault A and vault B supplied together to a commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitVaults {
    /// Vault A. Read for its balance.
    pub vault_a: Address,
    /// Vault B. Read for its balance.
    pub vault_b: Address,
}

/// Accounts for one commit instruction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitAccounts {
    /// Pool authority. Must sign.
    pub authority: Address,
    /// Pool account the instruction writes.
    pub pool: Address,
    /// Both vaults, or neither.
    pub vaults: Option<CommitVaults>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireCommitCurve {
    curve: [WireCurveBand; CURVE_BAND_COUNT],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WireCommitOracle {
    oracle: [WireOracleBand; ORACLE_BAND_COUNT],
}

// SAFETY: each request is `repr(C)` over `Pod` bands. The band types include
// their own padding, so the arrays have no implicit gaps. Every bit pattern
// is valid.
unsafe impl Zeroable for WireCommitCurve {}
unsafe impl Pod for WireCommitCurve {}
unsafe impl Zeroable for WireCommitOracle {}
unsafe impl Pod for WireCommitOracle {}

const _: () = assert!(core::mem::size_of::<WireCommitCurve>() == 120);
const _: () = assert!(core::mem::size_of::<WireCommitOracle>() == 216);

fn commit_accounts(accounts: CommitAccounts) -> Vec<crate::account::AccountMeta> {
    let mut metas = signer_and_pool(SignerPoolAccounts {
        signer: accounts.authority,
        pool: accounts.pool,
    });
    if let Some(vaults) = accounts.vaults {
        metas.push(readonly(vaults.vault_a));
        metas.push(readonly(vaults.vault_b));
    }
    metas
}

/// Build a commit-curve instruction.
///
/// Accounts, in order: authority, pool, then vault A and vault B when `vaults`
/// is present.
pub fn build_commit_curve(
    program_id: Address,
    accounts: CommitAccounts,
    curve: &[CurveBand; CURVE_BAND_COUNT],
) -> ClientInstruction {
    let body = pod_bytes(&WireCommitCurve {
        curve: wire_curve(curve),
    });
    instruction(
        program_id,
        commit_accounts(accounts),
        propamm_core::Instruction::CommitCurve,
        &body,
    )
}

/// Build a commit-oracle instruction.
///
/// Accounts, in order: authority, pool, then vault A and vault B when `vaults`
/// is present.
pub fn build_commit_oracle(
    program_id: Address,
    accounts: CommitAccounts,
    oracle: &[OracleBand; ORACLE_BAND_COUNT],
) -> ClientInstruction {
    let body = pod_bytes(&WireCommitOracle {
        oracle: wire_oracle(oracle),
    });
    instruction(
        program_id,
        commit_accounts(accounts),
        propamm_core::Instruction::CommitOracle,
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        build_commit_curve, build_commit_oracle, CommitAccounts, CommitVaults, COMMIT_ACCOUNTS,
        COMMIT_ACCOUNTS_WITH_VAULTS,
    };
    use crate::address::Address;
    use crate::test_util::{assert_account, assert_body};
    use program::{
        encode_commit_curve_request, encode_commit_oracle_request, pod, CommitCurveRequest,
        CommitOracleRequest, COMMIT_ACCOUNT_COUNT, COMMIT_ACCOUNT_COUNT_WITH_VAULTS,
        COMMIT_CURVE_REQUEST_LEN, COMMIT_ORACLE_REQUEST_LEN,
    };
    use propamm_core::{CurveBand, Fp48, OracleBand, FP48_ONE};

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    fn accounts(vaults: bool) -> CommitAccounts {
        CommitAccounts {
            authority: address(1),
            pool: address(2),
            vaults: if vaults {
                Some(CommitVaults {
                    vault_a: address(3),
                    vault_b: address(4),
                })
            } else {
                None
            },
        }
    }

    fn curve() -> CurveBand {
        CurveBand {
            coefficient: Fp48::new(FP48_ONE),
            low_edge: -10,
            high_edge: 10,
            mode: 1,
            _pad: [0; 7],
        }
    }

    fn oracle() -> OracleBand {
        OracleBand {
            coefficient: Fp48::new(FP48_ONE),
            subtraction: Fp48::ZERO,
            addition: Fp48::ZERO,
            low_bound: 0,
            high_bound: 100,
            mode: 1,
            _pad: [0; 7],
        }
    }

    #[test]
    fn commit_curve_matches_program_bytes() {
        assert_eq!(COMMIT_ACCOUNTS, COMMIT_ACCOUNT_COUNT);
        assert_eq!(
            COMMIT_ACCOUNTS_WITH_VAULTS,
            COMMIT_ACCOUNT_COUNT_WITH_VAULTS
        );
        let bands = [curve(); 3];
        let without = build_commit_curve(address(9), accounts(false), &bands);
        let with = build_commit_curve(address(9), accounts(true), &bands);
        let mut encoded = [0u8; COMMIT_CURVE_REQUEST_LEN];
        encode_commit_curve_request(
            &CommitCurveRequest {
                curve: [pod::CurveBand(bands[0]); 3],
            },
            &mut encoded,
        )
        .expect("program encode");
        assert_body(
            &without,
            propamm_core::Instruction::CommitCurve.as_u8(),
            &encoded,
        );
        assert_body(
            &with,
            propamm_core::Instruction::CommitCurve.as_u8(),
            &encoded,
        );
        assert_eq!(without.accounts.len(), COMMIT_ACCOUNTS);
        assert_eq!(with.accounts.len(), COMMIT_ACCOUNTS_WITH_VAULTS);
        assert_account(&with.accounts[0], &address(1), true, false);
        assert_account(&with.accounts[1], &address(2), false, true);
        assert_account(&with.accounts[2], &address(3), false, false);
        assert_account(&with.accounts[3], &address(4), false, false);
    }

    #[test]
    fn commit_oracle_matches_program_bytes() {
        let bands = [oracle(); 3];
        let built = build_commit_oracle(address(9), accounts(true), &bands);
        let mut encoded = [0u8; COMMIT_ORACLE_REQUEST_LEN];
        encode_commit_oracle_request(
            &CommitOracleRequest {
                oracle: [pod::OracleBand(bands[0]); 3],
            },
            &mut encoded,
        )
        .expect("program encode");
        assert_body(
            &built,
            propamm_core::Instruction::CommitOracle.as_u8(),
            &encoded,
        );
        assert_eq!(built.accounts.len(), COMMIT_ACCOUNTS_WITH_VAULTS);
        assert_account(&built.accounts[2], &address(3), false, false);
        assert_account(&built.accounts[3], &address(4), false, false);
    }
}
