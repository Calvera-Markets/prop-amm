//! Short-swap settlement and receipt.
//!
//! Direction 0 pays mint A from vault A and collects mint B into vault B.
//! Direction 1 pays mint B from vault B and collects mint A into vault A.
//! The pool PDA signs the payout. The source owner signs the pull. The input
//! vault must then show an increase of exactly `amount_in`. The receipt stores
//! the user account, the price, the direction, the input amount, and the
//! quoted output.

use pinocchio::{cpi::Signer, AccountView, Address};
use propamm_core::{Direction, Fp48, POOL_SEED};

use crate::{
    error::PropammError,
    ixs::swap::{
        context::CheckedSwap,
        quote::{price_short_swap, SwapQuoteRequest},
    },
    pool::pool_layout::{pod, PoolReceipt},
    pool::PoolAccountMut,
    utils::token::{
        pool_pda_signer_seeds, token_account_amount, transfer_tokens, transfer_tokens_signed,
        TokenProgramIds, TokenTransfer,
    },
};

/// Quote, pay, pull, and write the receipt for one checked short swap.
///
/// A quote failure returns before either transfer. A pull that fails, or an
/// input vault that does not rise by `amount_in`, returns an error so the
/// runtime reverts the payout.
pub fn settle_short_swap(
    program_id: &Address,
    checked: &CheckedSwap<'_>,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let quoted = quote_checked(program_id, checked)?;
    let legs = legs_for(checked);
    pay_output(checked, &legs, quoted.amount_out, &quoted, program_ids)?;
    pull_input(checked, &legs, program_ids)?;
    write_receipt(
        checked.pool,
        program_id,
        checked.user.address(),
        quoted.price,
        checked.amount_in,
        quoted.amount_out,
        &checked.direction,
    )
}

struct Quoted {
    amount_out: u64,
    price: Fp48,
    authority: Address,
    mint_a: Address,
    mint_b: Address,
}

struct Legs<'a> {
    output_vault: &'a AccountView,
    input_vault: &'a AccountView,
    output_mint: &'a AccountView,
    input_mint: &'a AccountView,
    output_program: &'a AccountView,
    input_program: &'a AccountView,
}

fn quote_checked(program_id: &Address, checked: &CheckedSwap<'_>) -> Result<Quoted, PropammError> {
    let loaded = crate::pool::PoolAccount::load(checked.pool, program_id)?;
    let pool = loaded.view()?;
    let vault_a = token_account_amount(checked.vault_a)?;
    let vault_b = token_account_amount(checked.vault_b)?;
    let priced = price_short_swap(
        pool,
        vault_a,
        vault_b,
        &SwapQuoteRequest {
            amount_in: checked.amount_in,
            direction: &checked.direction,
            quote_age: checked.quote_age,
            table_adjust: checked.table_adjust,
            program_header_scan_hit: checked.program_header_scan_hit,
        },
    )?;
    Ok(Quoted {
        amount_out: priced.amount_out,
        price: priced.price,
        authority: pool.authority.0,
        mint_a: pool.mint_a.0,
        mint_b: pool.mint_b.0,
    })
}

fn legs_for<'a>(checked: &'a CheckedSwap<'a>) -> Legs<'a> {
    match &checked.direction {
        Direction::Zero => Legs {
            output_vault: checked.vault_a,
            input_vault: checked.vault_b,
            output_mint: checked.mint_a,
            input_mint: checked.mint_b,
            output_program: checked.token_program_a,
            input_program: checked.token_program_b,
        },
        Direction::One => Legs {
            output_vault: checked.vault_b,
            input_vault: checked.vault_a,
            output_mint: checked.mint_b,
            input_mint: checked.mint_a,
            output_program: checked.token_program_b,
            input_program: checked.token_program_a,
        },
    }
}

fn pay_output(
    checked: &CheckedSwap<'_>,
    legs: &Legs<'_>,
    amount_out: u64,
    quoted: &Quoted,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let bump = [checked.pool_bump];
    let seeds = pool_pda_signer_seeds(
        POOL_SEED,
        quoted.authority.as_ref(),
        quoted.mint_b.as_ref(),
        quoted.mint_a.as_ref(),
        &bump,
    );
    let signer = Signer::from(seeds.as_slice());
    transfer_tokens_signed(
        &TokenTransfer {
            source: legs.output_vault,
            dest: checked.destination,
            authority: checked.pool,
            mint: legs.output_mint,
            token_program: legs.output_program,
            amount: amount_out,
            program_ids: TokenProgramIds {
                token: program_ids.token,
                token_2022: program_ids.token_2022,
            },
        },
        &[signer],
    )?;
    Ok(())
}

fn pull_input(
    checked: &CheckedSwap<'_>,
    legs: &Legs<'_>,
    program_ids: &TokenProgramIds<'_>,
) -> Result<(), PropammError> {
    let before = token_account_amount(legs.input_vault)?;
    transfer_tokens(&TokenTransfer {
        source: checked.source,
        dest: legs.input_vault,
        authority: checked.source_authority,
        mint: legs.input_mint,
        token_program: legs.input_program,
        amount: checked.amount_in,
        program_ids: TokenProgramIds {
            token: program_ids.token,
            token_2022: program_ids.token_2022,
        },
    })?;
    let after = token_account_amount(legs.input_vault)?;
    require_input_vault_increase(before, after, checked.amount_in)
}

/// Require the input vault balance to rise by exactly `amount_in`.
///
/// A smaller credit, a larger credit, or an addition that overflows fails the
/// swap. The caller returns that error so the runtime reverts the payout.
pub fn require_input_vault_increase(
    before: u64,
    after: u64,
    amount_in: u64,
) -> Result<(), PropammError> {
    let expected = match before.checked_add(amount_in) {
        Some(sum) => sum,
        None => return Err(PropammError::InputVaultShort),
    };
    if after == expected {
        Ok(())
    } else {
        Err(PropammError::InputVaultShort)
    }
}

fn write_receipt(
    pool_account: &AccountView,
    program_id: &Address,
    signer: &Address,
    price: Fp48,
    input_amount: u64,
    quoted_output: u64,
    direction: &Direction,
) -> Result<(), PropammError> {
    let mut loaded = PoolAccountMut::load(pool_account, program_id)?;
    let pool = loaded.view_mut()?;
    pool.receipt = PoolReceipt {
        signer: pod::Address(*signer),
        price: pod::Fp48(price),
        input_amount,
        quoted_output,
        direction: direction_bits(direction),
    };
    Ok(())
}

fn direction_bits(direction: &Direction) -> u64 {
    match direction {
        Direction::Zero => 0,
        Direction::One => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::require_input_vault_increase;
    use crate::error::PropammError;

    #[test]
    fn exact_increase_passes() {
        require_input_vault_increase(5_000_000, 5_001_000, 1_000).expect("exact increase");
    }

    #[test]
    fn shortfall_fails() {
        let err = require_input_vault_increase(5_000_000, 5_000_900, 1_000).unwrap_err();
        assert_eq!(err, PropammError::InputVaultShort);
    }

    #[test]
    fn overage_fails() {
        let err = require_input_vault_increase(5_000_000, 5_001_100, 1_000).unwrap_err();
        assert_eq!(err, PropammError::InputVaultShort);
    }

    #[test]
    fn overflow_fails() {
        let err = require_input_vault_increase(u64::MAX, u64::MAX, 1).unwrap_err();
        assert_eq!(err, PropammError::InputVaultShort);
    }
}
