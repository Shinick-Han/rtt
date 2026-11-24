//! Clock abstraction for deterministic time injection in tests.

use crate::Timestamp;

/// Source of UTC timestamps in Unix epoch milliseconds.
pub trait Clock: Send + Sync {
    /// Returns the current UTC timestamp.
    fn now(&self) -> Timestamp;
}

/// Real system wall clock backed by [`std::time::SystemTime`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now_utc()
    }
}
