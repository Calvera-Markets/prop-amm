//! Errors raised while building instructions, deriving addresses, or simulating a short swap.

use core::fmt;

use propamm_core::CoreError;

/// A client operation failed before a quote was attempted.
#[derive(Debug, Eq, PartialEq)]
pub enum ClientError {
    /// The create landing form and the clock account do not agree.
    ///
    /// The setup form takes nine accounts and no clock. The live form takes
    /// those nine accounts and then the clock sysvar.
    CreateClockMismatch,
    /// No bump produces a valid program address for these seeds.
    PdaBumpNotFound,
}

impl fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateClockMismatch => {
                formatter.write_str("create landing form and clock account do not match")
            }
            Self::PdaBumpNotFound => {
                formatter.write_str("no valid program address bump for these seeds")
            }
        }
    }
}

impl std::error::Error for ClientError {}

/// Why an off-chain short-swap simulation refused the inputs.
///
/// The variants follow the order the on-chain short swap checks them: direction,
/// then quote age, then the quote engine.
#[derive(Debug, Eq, PartialEq)]
pub enum SimulationError {
    /// The direction byte is not 0 or 1.
    BadDirection,
    /// Quote age is greater than the stored maximum age.
    QuoteTooOld,
    /// The quote slot, or the slot used for age, is after the clock.
    QuoteSlotAfterClock,
    /// The original quote slot is at or before the last restart.
    QuoteNotAfterRestart,
    /// The pool is at the live-quotes phase and the live slot is 0.
    LiveSlotZero,
    /// The quote engine rejected the swap.
    Quote(CoreError),
}

impl fmt::Display for SimulationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadDirection => formatter.write_str("direction is not 0 or 1"),
            Self::QuoteTooOld => formatter.write_str("quote age is above the stored maximum"),
            Self::QuoteSlotAfterClock => {
                formatter.write_str("quote slot or age slot is after the clock")
            }
            Self::QuoteNotAfterRestart => {
                formatter.write_str("quote slot is at or before the last restart")
            }
            Self::LiveSlotZero => formatter.write_str("live-quotes phase has a live slot of 0"),
            Self::Quote(_) => formatter.write_str("quote rejected the swap"),
        }
    }
}

impl std::error::Error for SimulationError {}
