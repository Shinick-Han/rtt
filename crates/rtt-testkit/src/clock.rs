//! Deterministic manual clock for unit and integration tests.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rtt_core::{Clock, Timestamp};

/// Manually controllable [`Clock`] shared across clones.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now_ms: Arc<AtomicI64>,
}

impl ManualClock {
    /// Creates a manual clock initialized to `start`.
    #[must_use]
    pub fn new(start: Timestamp) -> Self {
        Self {
            now_ms: Arc::new(AtomicI64::new(start.as_millis())),
        }
    }

    /// Creates a manual clock initialized to `millis` Unix epoch milliseconds.
    #[must_use]
    pub fn from_millis(millis: i64) -> Self {
        Self::new(Timestamp::from_millis(millis))
    }

    /// Sets the clock to an exact timestamp.
    pub fn set(&self, ts: Timestamp) {
        self.now_ms.store(ts.as_millis(), Ordering::Release);
    }

    /// Advances the clock by `delta_ms` milliseconds (may be negative).
    pub fn advance_ms(&self, delta_ms: i64) {
        self.now_ms.fetch_add(delta_ms, Ordering::AcqRel);
    }

    /// Advances the clock by `duration`.
    pub fn advance(&self, duration: Duration) {
        let delta_ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
        self.advance_ms(delta_ms);
    }

    /// Returns the current timestamp on this manual clock.
    #[must_use]
    pub fn current(&self) -> Timestamp {
        Timestamp::from_millis(self.now_ms.load(Ordering::Acquire))
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::from_millis(0)
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_advances_and_shares_state_across_clones() {
        let clock = ManualClock::from_millis(1_700_000_000_000);
        let reader = clock.clone();

        assert_eq!(reader.now(), Timestamp::from_millis(1_700_000_000_000));

        clock.advance_ms(2_500);
        assert_eq!(reader.now(), Timestamp::from_millis(1_700_000_002_500));

        clock.advance(Duration::from_secs(60));
        assert_eq!(reader.now(), Timestamp::from_millis(1_700_000_062_500));

        clock.set(Timestamp::from_millis(42));
        assert_eq!(reader.now(), Timestamp::from_millis(42));
    }
}
