//! Quote age and restart checks.
//!
//! Below `LiveQuotes` the age uses the original quote slot. From `LiveQuotes`
//! the age uses the live slot, and a live slot of 0 fails. The restart check
//! always uses the original quote slot.

use propamm_core::PoolPhase;

use crate::error::PropammError;

/// Quote age after the clock and restart checks.
#[derive(Debug)]
pub struct QuoteFreshness {
    /// Slots between the aged slot and the clock.
    pub quote_age: u64,
}

/// Compute quote age from the clock and apply the restart check.
///
/// Age equal to `max_age` passes. A greater age fails. The slot the swap ages
/// from, and the original quote slot, must be at or before the clock. The
/// original quote slot must be strictly after `last_restart_slot`. From
/// `LiveQuotes`, a live slot of 0 fails before those comparisons.
pub fn quote_freshness(
    phase: PoolPhase,
    live_slot: u64,
    quote_slot: u64,
    max_age: u64,
    clock_slot: u64,
    last_restart_slot: u64,
) -> Result<QuoteFreshness, PropammError> {
    let age_slot = match phase {
        PoolPhase::LiveQuotes => {
            if live_slot == 0 {
                return Err(PropammError::LiveSlotZero);
            }
            live_slot
        }
        PoolPhase::Created | PoolPhase::DirectionScalesSet => quote_slot,
    };
    if quote_slot > clock_slot {
        return Err(PropammError::QuoteSlotAfterClock);
    }
    let quote_age = match clock_slot.checked_sub(age_slot) {
        Some(age) => age,
        None => return Err(PropammError::QuoteSlotAfterClock),
    };
    if quote_age > max_age {
        return Err(PropammError::QuoteTooOld);
    }
    if quote_slot <= last_restart_slot {
        return Err(PropammError::QuoteNotAfterRestart);
    }
    Ok(QuoteFreshness { quote_age })
}

#[cfg(test)]
mod tests {
    use super::quote_freshness;
    use crate::error::PropammError;
    use propamm_core::PoolPhase;

    #[test]
    fn age_equal_to_max_age_passes() {
        let freshness =
            quote_freshness(PoolPhase::Created, 0, 90, 10, 100, 80).expect("age equal to max age");
        assert_eq!(freshness.quote_age, 10);
    }

    #[test]
    fn age_above_max_fails() {
        let err = quote_freshness(PoolPhase::Created, 0, 90, 9, 100, 80).unwrap_err();
        assert_eq!(err, PropammError::QuoteTooOld);
    }

    #[test]
    fn quote_slot_at_or_before_restart_fails() {
        let at_restart =
            quote_freshness(PoolPhase::DirectionScalesSet, 0, 80, 100, 100, 80).unwrap_err();
        assert_eq!(at_restart, PropammError::QuoteNotAfterRestart);
        let before_restart =
            quote_freshness(PoolPhase::DirectionScalesSet, 0, 79, 100, 100, 80).unwrap_err();
        assert_eq!(before_restart, PropammError::QuoteNotAfterRestart);
    }

    #[test]
    fn quote_slot_after_clock_fails() {
        let err = quote_freshness(PoolPhase::Created, 0, 101, 1_000, 100, 0).unwrap_err();
        assert_eq!(err, PropammError::QuoteSlotAfterClock);
    }

    #[test]
    fn live_slot_zero_fails_only_at_live_quotes() {
        let err = quote_freshness(PoolPhase::LiveQuotes, 0, 90, 100, 100, 50).unwrap_err();
        assert_eq!(err, PropammError::LiveSlotZero);
        let below = quote_freshness(PoolPhase::Created, 0, 90, 20, 100, 80).expect("below live");
        assert_eq!(below.quote_age, 10);
    }

    #[test]
    fn live_quotes_age_from_live_slot_and_restart_uses_original_slot() {
        let freshness = quote_freshness(PoolPhase::LiveQuotes, 90, 50, 10, 100, 40)
            .expect("age from the live slot");
        assert_eq!(freshness.quote_age, 10);

        let restart = quote_freshness(PoolPhase::LiveQuotes, 90, 40, 20, 100, 40).unwrap_err();
        assert_eq!(restart, PropammError::QuoteNotAfterRestart);
    }

    #[test]
    fn live_slot_after_clock_fails() {
        let err = quote_freshness(PoolPhase::LiveQuotes, 101, 90, 1_000, 100, 50).unwrap_err();
        assert_eq!(err, PropammError::QuoteSlotAfterClock);
    }
}
