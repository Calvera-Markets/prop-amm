//! Pool and vault program-address derivation.
//!
//! Pool seeds are `pool`, the authority, mint B, then mint A. Vault
//! seeds are the pool address, the mint's token program, then the mint. Both
//! match the seeds the program re-derives on chain.

use propamm_core::POOL_SEED;
use solana_address::Address as SolanaAddress;

use crate::address::Address;
use crate::error::ClientError;

/// Address and bump seed derived for one PDA.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DerivedAddress {
    /// Derived address.
    pub address: Address,
    /// Bump seed that produced `address`.
    pub bump: u8,
}

/// Derive the pool address for `program_id`.
///
/// Seed order is the literal `pool`, `authority`, `mint_b`, then `mint_a`.
pub fn derive_pool_address(
    program_id: &Address,
    authority: &Address,
    mint_b: &Address,
    mint_a: &Address,
) -> Result<DerivedAddress, ClientError> {
    let seeds: [&[u8]; 4] = [
        POOL_SEED,
        authority.as_ref(),
        mint_b.as_ref(),
        mint_a.as_ref(),
    ];
    find_address(&seeds, program_id)
}

/// Derive the vault address for one mint.
///
/// Seed order is `pool`, `token_program`, then `mint`.
pub fn derive_vault_address(
    program_id: &Address,
    pool: &Address,
    token_program: &Address,
    mint: &Address,
) -> Result<DerivedAddress, ClientError> {
    let seeds: [&[u8]; 3] = [pool.as_ref(), token_program.as_ref(), mint.as_ref()];
    find_address(&seeds, program_id)
}

fn find_address(seeds: &[&[u8]], program_id: &Address) -> Result<DerivedAddress, ClientError> {
    let program = SolanaAddress::new_from_array(*program_id.as_bytes());
    match SolanaAddress::try_find_program_address(seeds, &program) {
        Some((address, bump)) => Ok(DerivedAddress {
            address: Address::new(address.to_bytes()),
            bump,
        }),
        None => Err(ClientError::PdaBumpNotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::{derive_pool_address, derive_vault_address};
    use crate::address::Address;
    use program::Address as ProgramAddress;
    use propamm_core::POOL_SEED;

    fn address(byte: u8) -> Address {
        Address::new([byte; 32])
    }

    fn program_address(address: &Address) -> ProgramAddress {
        ProgramAddress::new_from_array(*address.as_bytes())
    }

    #[test]
    fn client_derives_pool_pda() {
        let program_id = address(9);
        let fallback = address(1);
        let mint_b = address(3);
        let mint_a = address(2);
        let derived =
            derive_pool_address(&program_id, &fallback, &mint_b, &mint_a).expect("pool pda");
        let (expected, bump) = ProgramAddress::try_find_program_address(
            &[
                POOL_SEED,
                fallback.as_ref(),
                mint_b.as_ref(),
                mint_a.as_ref(),
            ],
            &program_address(&program_id),
        )
        .expect("program pool pda");
        assert_eq!(derived.bump, bump);
        assert_eq!(derived.address.as_ref(), expected.as_ref());

        let other_program = address(8);
        let other = derive_pool_address(&other_program, &fallback, &mint_b, &mint_a)
            .expect("pool pda for the other program");
        assert_ne!(other.address, derived.address);

        let swapped_mints = derive_pool_address(&program_id, &fallback, &mint_a, &mint_b)
            .expect("pool pda with mints swapped");
        assert_ne!(swapped_mints.address, derived.address);
    }

    #[test]
    fn client_derives_vault_pdas() {
        let program_id = address(9);
        let pool = address(4);
        let token_program = address(5);
        let mint_a = address(2);
        let mint_b = address(3);
        let vault_a =
            derive_vault_address(&program_id, &pool, &token_program, &mint_a).expect("vault A");
        let vault_b =
            derive_vault_address(&program_id, &pool, &token_program, &mint_b).expect("vault B");
        let (expected_a, bump_a) = ProgramAddress::try_find_program_address(
            &[pool.as_ref(), token_program.as_ref(), mint_a.as_ref()],
            &program_address(&program_id),
        )
        .expect("program vault A");
        let (expected_b, bump_b) = ProgramAddress::try_find_program_address(
            &[pool.as_ref(), token_program.as_ref(), mint_b.as_ref()],
            &program_address(&program_id),
        )
        .expect("program vault B");
        assert_eq!(vault_a.bump, bump_a);
        assert_eq!(vault_b.bump, bump_b);
        assert_eq!(vault_a.address.as_ref(), expected_a.as_ref());
        assert_eq!(vault_b.address.as_ref(), expected_b.as_ref());
        assert_ne!(vault_a.address, vault_b.address);

        let other_token_program = address(6);
        let other = derive_vault_address(&program_id, &pool, &other_token_program, &mint_a)
            .expect("vault under the other token program");
        assert_ne!(other.address, vault_a.address);
    }
}
