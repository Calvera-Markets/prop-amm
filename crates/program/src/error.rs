//! Typed program errors.

use pinocchio::error::ProgramError;
use propamm_core::CoreError;

/// Fail-closed errors raised by instruction decoding and account load.
///
/// Custom codes start at 0 so the runtime can distinguish them from builtin
/// `ProgramError` variants.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropammError {
    /// Instruction data was empty, so there is no discriminator.
    EmptyInstructionData = 0,
    /// The first instruction byte is not a known discriminator.
    UnknownDiscriminator = 1,
    /// The call supplied zero accounts.
    MissingAccounts = 2,
    /// The pool account owner is not this program.
    WrongPoolOwner = 3,
    /// The pool account length is not correct
    WrongPoolLength = 4,
    /// The first pool byte is not the pool discriminator.
    WrongPoolTypeTag = 5,
    /// The pool account data could not be borrowed.
    AccountBorrowFailed = 6,
    /// A loaded pool field failed to decode.
    InvalidPoolData = 7,
    /// The token program is neither Token nor Token-2022.
    WrongTokenProgram = 8,
    /// The mint owner is not the supplied token program.
    WrongMintOwner = 9,
    /// A token account owner is not the supplied token program.
    WrongTokenAccountOwner = 10,
    /// A token account mint does not match the supplied mint.
    WrongTokenAccountMint = 11,
    /// A vault address is not the PDA seeded by pool, token program, and mint.
    WrongVaultPda = 12,
    /// A source or destination token account is not writable.
    TokenAccountNotWritable = 13,
    /// Mint account data is missing or malformed.
    InvalidMintData = 14,
    /// Token-account data is missing or malformed.
    InvalidTokenAccountData = 15,
    /// The token program CPI failed.
    TokenCpiFailed = 16,
    /// The transfer authority did not sign and no PDA signer seeds were given.
    MissingTokenAuthoritySignature = 17,
    /// The signer is not the fixed admin key.
    NotAdmin = 18,
    /// A required account is not a signer.
    AccountNotSigner = 19,
    /// A required account is not writable.
    AccountNotWritable = 20,
    /// A create target already holds data.
    AccountAlreadyInitialized = 21,
    /// The pool address is not the PDA seeded by the authority, mint B, and mint A.
    WrongPoolPda = 22,
    /// A mint account address does not match the create request.
    WrongMint = 23,
    /// Create instruction data is missing or malformed.
    InvalidCreateRequest = 24,
    /// The create landing byte is neither the setup form nor the live form.
    InvalidLandingPhase = 25,
    /// A curve or oracle band mode is outside 0 through 3.
    InvalidMode = 26,
    /// The live create form omitted the clock sysvar.
    ClockMissing = 27,
    /// The supplied clock account is not the clock sysvar.
    WrongClockSysvar = 28,
    /// The supplied system program account is not the system program.
    WrongSystemProgram = 29,
    /// Create, publish, or withdrawal received a negative inventory mark.
    NegativeInventoryMark = 30,
    /// A band divisor half is zero or negative.
    NonPositiveDivisor = 31,
    /// The ladder failed acceptance.
    InvalidLadder = 32,
    /// The curve bands failed acceptance.
    InvalidCurveBands = 33,
    /// The oracle bands failed acceptance.
    InvalidOracleBands = 34,
    /// The curve check failed.
    CurveCheckFailed = 35,
    /// A system-program CPI that creates a pool or vault failed.
    CreateCpiFailed = 36,
    /// The rent sysvar could not be loaded.
    RentUnavailable = 37,
    /// Create supplied fewer accounts than the landing form requires.
    CreateAccountsMissing = 38,
    /// The signer is not the pool authority.
    WrongAuthority = 39,
    /// The stored phase does not allow this instruction.
    WrongPhase = 40,
    /// Setup-write or advance instruction data is missing or malformed.
    InvalidSetupRequest = 41,
    /// A setup write or advance supplied fewer accounts than required.
    SetupAccountsMissing = 42,
    /// Withdraw or deposit supplied fewer accounts than the instruction requires.
    InventoryAccountsMissing = 43,
    /// Withdraw instruction data is missing or malformed.
    InvalidWithdrawRequest = 44,
    /// Deposit instruction data is missing or malformed.
    InvalidDepositRequest = 45,
    /// A vault address does not match the pool vault field.
    WrongVault = 46,
    /// The deposit source is vault A or vault B.
    SourceIsVault = 47,
    /// Publish instruction data is missing or malformed.
    InvalidPublishRequest = 48,
    /// Publish supplied fewer accounts than the instruction requires.
    PublishAccountsMissing = 49,
    /// Clear quote sequence supplied fewer accounts than the instruction requires.
    ClearAccountsMissing = 50,
    /// The publication sequence is not strictly above the stored sequence.
    StaleQuoteSequence = 51,
    /// The clock slot is after the publication deadline.
    SlotAfterDeadline = 52,
    /// Clear quote sequence was called at `LiveQuotes`.
    ClearSequenceNotAllowed = 53,
    /// Clear quote sequence carried a non-empty request body.
    InvalidClearRequest = 54,
    /// Commit curve or commit oracle supplied an incomplete account list.
    CommitAccountsMissing = 55,
    /// Commit-curve instruction data is missing or malformed.
    InvalidCommitCurveRequest = 56,
    /// Commit-oracle instruction data is missing or malformed.
    InvalidCommitOracleRequest = 57,
    /// An oracle bound, subtraction, or mode changed on commit oracle.
    OracleFieldMustStay = 58,
    /// A supplied vault address does not equal the matching pool vault field.
    WrongVaultAddress = 59,
    /// Short-swap instruction data is not an amount plus a direction byte.
    InvalidSwapInstruction = 60,
    /// Short-swap direction is not 0 or 1.
    BadDirection = 61,
    /// The short swap is missing a required account.
    InsufficientSwapAccounts = 62,
    /// The short swap included an account past the required list.
    UnexpectedSwapAccount = 63,
    /// The instructions account is not the instructions sysvar.
    WrongInstructionsSysvar = 64,
    /// The last-restart account is not the last-restart sysvar.
    WrongLastRestartSysvar = 65,
    /// Last-restart sysvar data does not hold a slot.
    InvalidLastRestartSysvar = 66,
    /// Quote age is greater than the stored max age.
    QuoteTooOld = 67,
    /// The quote slot or the slot used for age is after the clock.
    QuoteSlotAfterClock = 68,
    /// The original quote slot is at or before the last restart.
    QuoteNotAfterRestart = 69,
    /// Phase is `LiveQuotes` and the live slot is 0.
    LiveSlotZero = 70,
    /// The signing source authority is not the source token account owner.
    WrongSourceOwner = 71,
    /// The quote engine rejected the swap. No tokens move.
    QuoteFailed = 72,
    /// The pool address is the pull authority, or it is the source delegate.
    PoolPullAuthority = 73,
    /// The input vault balance did not rise by the input amount.
    InputVaultShort = 74,
}

impl From<PropammError> for ProgramError {
    fn from(error: PropammError) -> Self {
        ProgramError::Custom(error as u32)
    }
}

impl From<PropammError> for u32 {
    fn from(error: PropammError) -> Self {
        error as u32
    }
}

impl From<CoreError> for PropammError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::PoolAccountLength => Self::WrongPoolLength,
            CoreError::InvalidMode => Self::InvalidMode,
            CoreError::InvalidLadder => Self::InvalidLadder,
            CoreError::InvalidCurveBands => Self::InvalidCurveBands,
            CoreError::InvalidOracleBands | CoreError::OracleSanity => Self::InvalidOracleBands,
            CoreError::CurveCheckFailed | CoreError::BoundFitFailed => Self::CurveCheckFailed,
            CoreError::NegativeInventoryMark => Self::NegativeInventoryMark,
            CoreError::NonPositiveDivisor => Self::NonPositiveDivisor,
            CoreError::PoolFieldOutOfRange
            | CoreError::InvalidPoolPhase
            | CoreError::Overflow
            | CoreError::DivisionByZero
            | CoreError::OutOfRange
            | CoreError::NegativeSquareRoot
            | CoreError::NonPositivePrice
            | CoreError::ZeroRatio
            | CoreError::ZeroCurveStep
            | CoreError::ZeroShapedStep
            | CoreError::NegativeRemainder
            | CoreError::AmountExceedsSignedMax
            | CoreError::NegativeTradeStep
            | CoreError::MissingCurveBand
            | CoreError::MissingOracleBand
            | CoreError::NegativeTotal
            | CoreError::NegativeSidePair
            | CoreError::SidePairOutOfRange
            | CoreError::NonPositiveDenominator
            | CoreError::NegativeOutput
            | CoreError::RulesResultAbovePriced
            | CoreError::ReverseBandMiss
            | CoreError::ReverseFactorNonPositive
            | CoreError::ReverseDenominatorNonPositive
            | CoreError::CandidateAbovePayingVault
            | CoreError::VaultSumOverflow
            | CoreError::FinishSearchExhausted => Self::InvalidPoolData,
        }
    }
}
