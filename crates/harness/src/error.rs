//! Errors returned by harness setup, fixture construction, and instruction submission.

use std::{fmt, path::PathBuf};

use solana_pubkey::Pubkey;

/// Failure while loading the program, building a fixture, or submitting an instruction.
#[derive(Debug, Eq, PartialEq)]
pub enum HarnessError {
    /// The program ELF could not be found in the configured search paths.
    ProgramElfNotFound {
        /// File name that was searched for, including the `.so` suffix.
        file_name: String,
        /// Directories that were checked.
        searched: Vec<PathBuf>,
    },
    /// An explicit ELF path was provided but the file is missing.
    ProgramElfMissing {
        /// Path that was requested.
        path: PathBuf,
    },
    /// The program ELF could not be read.
    ProgramElfRead {
        /// Path that failed to read.
        path: PathBuf,
        /// Underlying I/O error text.
        message: String,
    },
    /// A fixture account has no data bytes, so a discriminator cannot be written.
    EmptyAccountData,
    /// Account data is shorter than the layout the helper needs to edit.
    AccountDataTooShort {
        /// Bytes required.
        needed: usize,
        /// Bytes present.
        actual: usize,
    },
    /// A requested account length is zero.
    ZeroAccountLength,
    /// An instruction referenced an account that has not been funded.
    MissingAccount {
        /// Address that was missing from the harness store.
        address: Pubkey,
    },
    /// Clock warp requested a slot earlier than the current clock slot.
    WarpBackwards {
        /// Current clock slot.
        current: u64,
        /// Requested clock slot.
        requested: u64,
    },
    /// Instructions sysvar data could not be constructed.
    InstructionsSysvar,
    /// Sysvar account bytes could not be decoded.
    SysvarDecode,
    /// A measured compute-unit cost is above its recorded budget.
    ComputeBudgetExceeded {
        /// Recorded instruction name.
        id: &'static str,
        /// Compute units consumed by the measurement.
        measured: u64,
        /// Recorded baseline for this instruction.
        baseline: u64,
        /// Recorded maximum for this instruction.
        budget: u64,
    },
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProgramElfNotFound {
                file_name,
                searched,
            } => {
                write!(f, "program ELF {file_name} was not found in")?;
                let mut i = 0;
                while i < searched.len() {
                    write!(f, " {}", searched[i].display())?;
                    i += 1;
                }
                Ok(())
            }
            Self::ProgramElfMissing { path } => {
                write!(f, "program ELF {} does not exist", path.display())
            }
            Self::ProgramElfRead { path, message } => {
                write!(
                    f,
                    "failed to read program ELF {}: {message}",
                    path.display()
                )
            }
            Self::EmptyAccountData => write!(f, "account data is empty"),
            Self::AccountDataTooShort { needed, actual } => {
                write!(
                    f,
                    "account data is {actual} bytes, need at least {needed} bytes"
                )
            }
            Self::ZeroAccountLength => write!(f, "account length must be greater than zero"),
            Self::MissingAccount { address } => {
                write!(f, "account {address} has not been funded")
            }
            Self::WarpBackwards { current, requested } => {
                write!(
                    f,
                    "cannot warp clock backwards from slot {current} to slot {requested}"
                )
            }
            Self::InstructionsSysvar => {
                write!(f, "failed to construct instructions sysvar data")
            }
            Self::SysvarDecode => write!(f, "failed to decode sysvar account data"),
            Self::ComputeBudgetExceeded {
                id,
                measured,
                baseline,
                budget,
            } => {
                write!(
                    f,
                    "{id} consumed {measured} compute units, baseline {baseline}, budget {budget}"
                )
            }
        }
    }
}

impl std::error::Error for HarnessError {}
