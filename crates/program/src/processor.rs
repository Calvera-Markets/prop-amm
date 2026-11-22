//! Instruction routing.
//!
//! Pinocchio has no decode framework. The entrypoint splits the first
//! instruction byte and matches it. Create, setup writes, advance to live
//! quotes, withdraw, deposit, publish price, clear quote sequence,
//! commit curve, commit oracle, and short swap are implemented here.

use pinocchio::{AccountView, Address, ProgramResult};
use propamm_core::Instruction;

use crate::{
    constants::ADMIN_KEY,
    error::PropammError,
    ixs::{
        commit::{commit_curve, commit_oracle},
        create::create_pool,
        inventory::{deposit, withdraw},
        publish::{clear_quote_sequence, decode_clear_body, publish_price},
        setup::{
            advance_to_live_quotes, set_base_addend, set_direction_scales, set_ladder,
            set_late_scale, set_quote_divisor,
        },
    },
    utils::token::TokenProgramIds,
};

/// Route instruction data by its first-byte discriminator.
///
/// Fail closed: empty instruction data, zero accounts, and unknown
/// discriminators all return an error. Create initializes the pool and
/// vaults. Setup writes and advance to live quotes update a created pool.
/// Withdraw and deposit move
/// inventory. Publish writes the price book. Clear quote sequence zeros the
/// stored sequence below `LiveQuotes`. Commit curve and commit oracle
/// replace the stored bands. Short swap checks accounts and quote
/// freshness, prices the swap, pays the user, pulls the input, and writes the
/// receipt.
pub fn process_instruction(
    program_id: &Address,
    accounts: &[AccountView],
    instruction_data: &[u8],
) -> ProgramResult {
    let (discriminator, body) = instruction_data
        .split_first()
        .ok_or(PropammError::EmptyInstructionData)?;

    if accounts.is_empty() {
        return Err(PropammError::MissingAccounts.into());
    }

    match Instruction::from_u8(*discriminator) {
        Some(Instruction::CreatePool) => {
            let system_program_id = pinocchio_system::id();
            let token_program = pinocchio_token::id();
            let token_2022_program = pinocchio_token_2022::id();
            create_pool(
                program_id,
                accounts,
                body,
                &ADMIN_KEY,
                &system_program_id,
                &TokenProgramIds {
                    token: &token_program,
                    token_2022: &token_2022_program,
                },
            )
            .map_err(Into::into)
        }
        Some(Instruction::SetBaseAddend) => {
            set_base_addend(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::SetLadder) => set_ladder(program_id, accounts, body).map_err(Into::into),
        Some(Instruction::SetLateScale) => {
            set_late_scale(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::SetQuoteDivisor) => {
            set_quote_divisor(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::SetDirectionScales) => {
            set_direction_scales(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::AdvanceToLiveQuotes) => {
            advance_to_live_quotes(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::Withdraw) => {
            let token_program = pinocchio_token::id();
            let token_2022_program = pinocchio_token_2022::id();
            withdraw(
                program_id,
                accounts,
                body,
                &TokenProgramIds {
                    token: &token_program,
                    token_2022: &token_2022_program,
                },
            )
            .map_err(Into::into)
        }
        Some(Instruction::Deposit) => {
            let token_program = pinocchio_token::id();
            let token_2022_program = pinocchio_token_2022::id();
            deposit(
                program_id,
                accounts,
                body,
                &TokenProgramIds {
                    token: &token_program,
                    token_2022: &token_2022_program,
                },
            )
            .map_err(Into::into)
        }
        Some(Instruction::PublishPrice) => {
            publish_price(program_id, accounts, body).map_err(Into::into)
        }
        Some(Instruction::ClearQuoteSequence) => {
            decode_clear_body(body)?;
            clear_quote_sequence(program_id, accounts).map_err(Into::into)
        }
        Some(Instruction::CommitCurve) => {
            let token_program = pinocchio_token::id();
            let token_2022_program = pinocchio_token_2022::id();
            commit_curve(
                program_id,
                accounts,
                body,
                &TokenProgramIds {
                    token: &token_program,
                    token_2022: &token_2022_program,
                },
            )
            .map_err(Into::into)
        }
        Some(Instruction::CommitOracle) => {
            let token_program = pinocchio_token::id();
            let token_2022_program = pinocchio_token_2022::id();
            commit_oracle(
                program_id,
                accounts,
                body,
                &TokenProgramIds {
                    token: &token_program,
                    token_2022: &token_2022_program,
                },
            )
            .map_err(Into::into)
        }
        Some(Instruction::ShortSwap) => {
            crate::ixs::swap::process_short_swap(program_id, accounts, body)
        }
        None => Err(PropammError::UnknownDiscriminator.into()),
    }
}
