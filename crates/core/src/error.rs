//! Typed errors for `core` layout, decode, and checked arithmetic.

/// Fail-closed errors raised by core layout, field decode, and arithmetic.
#[derive(Debug, Eq, PartialEq)]
pub enum CoreError {
    /// Account data length is not the pool account size.
    PoolAccountLength,
    /// A field offset sits outside the account bytes, or the buffer is unaligned.
    PoolFieldOutOfRange,
    /// The stored phase is not a known [`crate::PoolPhase`].
    InvalidPoolPhase,
    /// A checked arithmetic step overflowed the destination integer.
    Overflow,
    /// A divisor was zero.
    DivisionByZero,
    /// A conversion result does not fit the named destination type.
    OutOfRange,
    /// The integer square root of a negative value is undefined.
    NegativeSquareRoot,
    /// The curve or oracle mode is outside 0 through 3.
    InvalidMode,
    /// A ladder key is outside 0 through 50,000, keys are not strictly
    /// increasing, or a rising key has a falling value.
    InvalidLadder,
    /// Curve edges are unordered, leave a gap, fail to cover a symmetric
    /// interval around 0, or a coefficient is negative.
    InvalidCurveBands,
    /// Oracle bounds are unordered, a later band starts before the previous
    /// high bound, or a coefficient is negative.
    InvalidOracleBands,
    /// The packed oracle subtraction fails the band sanity bound.
    OracleSanity,
    /// A selected curve-check side failed the mode screen.
    CurveCheckFailed,
    /// Vault B is nonzero and the priced vault-B value plus vault A does not fit.
    BoundFitFailed,
    /// The inventory mark is negative.
    NegativeInventoryMark,
    /// A band divisor half is not strictly positive.
    NonPositiveDivisor,
    /// The selected price is zero or negative.
    NonPositivePrice,
    /// The curve ratio `trunc_div(abs_before << 48, divisor)` is zero.
    ZeroRatio,
    /// The curve step quotient `q_step` is zero.
    ZeroCurveStep,
    /// The shaped curve step `v_step` is zero.
    ZeroShapedStep,
    /// The oracle remainder after subtraction is negative.
    NegativeRemainder,
    /// `amount_in` exceeds the signed 64-bit maximum.
    AmountExceedsSignedMax,
    /// The converted trade step is negative.
    NegativeTradeStep,
    /// No curve band contains the curve key.
    MissingCurveBand,
    /// No oracle band contains the narrowed size.
    MissingOracleBand,
    /// The finished running total is negative.
    NegativeTotal,
    /// A clear pair flag was given a negative side pair.
    NegativeSidePair,
    /// A set pair flag was given a side pair outside `0` through `1`.
    SidePairOutOfRange,
    /// The direction-1 payout denominator is zero or negative.
    NonPositiveDenominator,
    /// The priced output is negative.
    NegativeOutput,
    /// The rules callback returned an amount above the priced output.
    RulesResultAbovePriced,
    /// A reverse curve key or reverse narrowed size missed every band.
    ReverseBandMiss,
    /// The reverse quote factor is zero or negative.
    ReverseFactorNonPositive,
    /// The reverse direction-1 denominator is zero or negative.
    ReverseDenominatorNonPositive,
    /// The finish candidate is above the vault that pays the swap.
    CandidateAbovePayingVault,
    /// Applying the finish candidate overflowed a vault sum.
    VaultSumOverflow,
    /// Finish ran four steps and no candidate fit.
    FinishSearchExhausted,
}
