//! Vault PDA checks.
//!
//! A vault address is derived under this program from the pool address, the
//! mint's token program, and the mint.

use pinocchio::{AccountView, Address};

use crate::error::PropammError;

/// Require `vault` to be the PDA of `program_id` seeded by `pool`,
/// `token_program`, and `mint`.
pub fn check_vault_pda(
    vault: &AccountView,
    pool: &AccountView,
    token_program: &AccountView,
    mint: &AccountView,
    program_id: &Address,
) -> Result<u8, PropammError> {
    match Address::try_find_program_address(
        &[
            pool.address().as_ref(),
            token_program.address().as_ref(),
            mint.address().as_ref(),
        ],
        program_id,
    ) {
        Some((expected, bump)) => {
            if vault.address() == &expected {
                Ok(bump)
            } else {
                Err(PropammError::WrongVaultPda)
            }
        }
        None => Err(PropammError::WrongVaultPda),
    }
}
