//! Recorded compute-unit baselines and budgets for publish and short swap.
//!
//! A baseline is the compute-unit cost of one successful instruction, measured
//! by the Mollusk harness on fixed fixture addresses. The budget is that
//! baseline plus 20 percent, rounded up to the next 100 compute units. A
//! measured cost above the budget is an error.

use std::fmt;

use crate::error::HarnessError;

/// One recorded instruction cost.
pub struct RecordedCu {
    /// Stable name used in the compute-unit report.
    pub id: &'static str,
    /// Compute units measured for the successful instruction.
    pub baseline: u64,
    /// Maximum compute units accepted for this instruction.
    pub budget: u64,
}

/// Measured cost compared with a recorded baseline and budget.
pub struct CuReport {
    /// Recorded instruction name.
    pub id: &'static str,
    /// Compute units consumed by this run.
    pub measured: u64,
    /// Recorded baseline.
    pub baseline: u64,
    /// Recorded budget.
    pub budget: u64,
}

impl CuReport {
    /// Build a report from a measurement and its recorded budget.
    pub fn measured(measured: u64, recorded: &RecordedCu) -> Self {
        Self {
            id: recorded.id,
            measured,
            baseline: recorded.baseline,
            budget: recorded.budget,
        }
    }

    /// Accept the measurement when it does not exceed the budget.
    pub fn enforce(&self) -> Result<(), HarnessError> {
        if self.measured > self.budget {
            Err(HarnessError::ComputeBudgetExceeded {
                id: self.id,
                measured: self.measured,
                baseline: self.baseline,
                budget: self.budget,
            })
        } else {
            Ok(())
        }
    }
}

impl fmt::Display for CuReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} measured={} baseline={} budget={}",
            self.id, self.measured, self.baseline, self.budget
        )
    }
}

/// Print `report` and reject a cost above the budget.
pub fn record_measurement(report: &CuReport) -> Result<(), HarnessError> {
    println!("{report}");
    report.enforce()
}

/// Recorded budgets, in report order.
#[cfg(test)]
fn recorded_cus() -> [&'static RecordedCu; 4] {
    [
        &PUBLISH_BELOW_LIVE_QUOTES,
        &PUBLISH_AT_LIVE_QUOTES,
        &SHORT_SWAP_DIRECTION_0,
        &SHORT_SWAP_DIRECTION_1,
    ]
}

/// Publish below `LiveQuotes`, storing the published price.
pub const PUBLISH_BELOW_LIVE_QUOTES: RecordedCu = RecordedCu {
    id: "publish_below_live_quotes",
    baseline: 1_729,
    budget: 2_100,
};

/// Publish at `LiveQuotes`, storing the live price and both slots.
pub const PUBLISH_AT_LIVE_QUOTES: RecordedCu = RecordedCu {
    id: "publish_at_live_quotes",
    baseline: 1_738,
    budget: 2_100,
};

/// Short swap direction 0: pays vault A and collects vault B.
pub const SHORT_SWAP_DIRECTION_0: RecordedCu = RecordedCu {
    id: "short_swap_direction_0",
    baseline: 306_536,
    budget: 367_900,
};

/// Short swap direction 1: pays vault B and collects vault A.
pub const SHORT_SWAP_DIRECTION_1: RecordedCu = RecordedCu {
    id: "short_swap_direction_1",
    baseline: 310_669,
    budget: 372_900,
};

#[cfg(test)]
mod tests {
    use super::{recorded_cus, CuReport};
    use crate::HarnessError;

    const HEADROOM_NUMERATOR: u64 = 1;
    const HEADROOM_DENOMINATOR: u64 = 5;
    const BUDGET_ROUNDING: u64 = 100;

    fn budget_with_headroom(baseline: u64) -> Option<u64> {
        let extra = baseline.checked_mul(HEADROOM_NUMERATOR)? / HEADROOM_DENOMINATOR;
        let expanded = baseline.checked_add(extra)?;
        let remainder = expanded % BUDGET_ROUNDING;
        if remainder == 0 {
            Some(expanded)
        } else {
            expanded.checked_add(BUDGET_ROUNDING - remainder)
        }
    }

    #[test]
    fn cu_regression_fails_ci() {
        let recorded = recorded_cus();
        let mut index = 0;
        let mut failure: Option<String> = None;
        while index < recorded.len() {
            if failure.is_none() {
                failure = regression_failure(recorded[index]);
            }
            index += 1;
        }
        if let Some(message) = failure {
            panic!("{message}");
        }
    }

    fn regression_failure(entry: &super::RecordedCu) -> Option<String> {
        if entry.baseline == 0 {
            return Some(format!("{} baseline is unset", entry.id));
        }
        let Some(expected) = budget_with_headroom(entry.baseline) else {
            return Some(format!("{} headroom overflowed", entry.id));
        };
        if entry.budget != expected {
            return Some(format!(
                "{} budget {} does not match the headroom over baseline {} ({expected})",
                entry.id, entry.budget, entry.baseline
            ));
        }
        if CuReport::measured(entry.baseline, entry).enforce().is_err() {
            return Some(format!("{} rejects its baseline", entry.id));
        }
        if CuReport::measured(entry.budget, entry).enforce().is_err() {
            return Some(format!("{} rejects its own budget", entry.id));
        }
        let Some(over) = entry.budget.checked_add(1) else {
            return Some(format!("{} budget has no value above it", entry.id));
        };
        match CuReport::measured(over, entry).enforce() {
            Err(HarnessError::ComputeBudgetExceeded {
                id,
                measured,
                baseline,
                budget,
            }) if id == entry.id
                && measured == over
                && baseline == entry.baseline
                && budget == entry.budget =>
            {
                None
            }
            Ok(()) => Some(format!(
                "{} accepted {over} compute units above budget {}",
                entry.id, entry.budget
            )),
            Err(error) => Some(format!("{} over-budget result was {error}", entry.id)),
        }
    }
}
