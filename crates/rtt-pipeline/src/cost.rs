//! Session, daily, and 5-minute rolling hourly USD cost metering (T4.5, A4.5).

use std::collections::{BTreeMap, VecDeque};

use rtt_core::{PriceTable, SharedPriceTable, StatsSnapshot, Timestamp, Usage};
use rtt_store::{local_date_string, UtcOffset};

const HOURLY_WINDOW_MAX_MS: u64 = 300_000;
const HOURLY_WINDOW_MIN_SECS: f64 = 30.0;
const HOURLY_WINDOW_MAX_SECS: f64 = 300.0;

/// One local day's spend by this process, kept apart from spend other processes add on disk.
#[derive(Debug, Clone, Default)]
struct DayLedger {
    own_usd: f64,
    persisted_micros: u64,
}

impl DayLedger {
    fn unsaved_micros(&self) -> u64 {
        usd_to_micros(self.own_usd).saturating_sub(self.persisted_micros)
    }
}

fn usd_to_micros(usd: f64) -> u64 {
    (usd * 1_000_000.0).round() as u64
}

/// Tracks session cost, local-day cost (with midnight rollover), 5-minute extrapolated
/// hourly spend rate, and token/call/error counters.
#[derive(Debug, Clone)]
pub struct CostMeter {
    prices: SharedPriceTable,
    utc_offset: UtcOffset,
    started_at: Timestamp,
    current_day: String,
    session_usd: f64,
    today_usd: f64,
    recent: VecDeque<(Timestamp, f64)>,
    unpriced_model_seen: bool,
    translate_calls: u64,
    input_tokens: u64,
    output_tokens: u64,
    errors: u64,
    dirty: bool,
    pending_days: BTreeMap<String, DayLedger>,
}

impl CostMeter {
    /// Creates a new cost meter initialized at `started_at` with optional persisted `today_usd`.
    #[must_use]
    pub fn new(
        prices: PriceTable,
        utc_offset: UtcOffset,
        started_at: Timestamp,
        initial_today_usd: f64,
    ) -> Self {
        Self::with_shared_prices(
            SharedPriceTable::new(prices),
            utc_offset,
            started_at,
            initial_today_usd,
        )
    }

    /// Creates a new cost meter backed by a hot-swappable [`SharedPriceTable`] (`price-plan` P-8).
    #[must_use]
    pub fn with_shared_prices(
        prices: SharedPriceTable,
        utc_offset: UtcOffset,
        started_at: Timestamp,
        initial_today_usd: f64,
    ) -> Self {
        let current_day = local_date_string(started_at, utc_offset);
        Self {
            prices,
            utc_offset,
            started_at,
            current_day,
            session_usd: 0.0,
            today_usd: if initial_today_usd.is_finite() && initial_today_usd >= 0.0 {
                initial_today_usd
            } else {
                0.0
            },
            recent: VecDeque::new(),
            unpriced_model_seen: false,
            translate_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            errors: 0,
            dirty: false,
            pending_days: BTreeMap::new(),
        }
    }

    /// Checks whether the local date has crossed midnight relative to `now`.
    ///
    /// If the day changed, returns `Some((previous_day, previous_today_usd))` when there were
    /// unsaved changes (or a non-zero total) to flush, and resets `today_usd` to `0.0` for the
    /// new day.
    pub fn check_rollover(&mut self, now: Timestamp) -> Option<(String, f64)> {
        let new_day = local_date_string(now, self.utc_offset);
        if new_day == self.current_day {
            return None;
        }
        let prev = if self.dirty || self.today_usd > 0.0 {
            Some((self.current_day.clone(), self.today_usd))
        } else {
            None
        };
        self.current_day = new_day;
        self.today_usd = 0.0;
        self.dirty = false;
        self.pending_days.retain(|_, l| l.unsaved_micros() > 0);
        prev
    }

    /// Records token usage from a completed translation or reply call at `now`.
    ///
    /// Returns `Some((previous_day, previous_today_usd))` if a midnight rollover happened first
    /// so the caller can persist the previous day's total before continuing.
    pub fn record_usage(
        &mut self,
        usage: &Usage,
        now: Timestamp,
        is_translation: bool,
    ) -> Option<(String, f64)> {
        let rollover = self.check_rollover(now);

        if is_translation {
            self.translate_calls = self.translate_calls.saturating_add(1);
        }
        self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);

        match self.prices.cost_usd(usage) {
            Some(cost) if cost.is_finite() && cost >= 0.0 => {
                self.add_cost(cost, now);
                self.unpriced_model_seen = false;
            }
            Some(_) => {}
            None => {
                self.unpriced_model_seen = true;
            }
        }

        rollover
    }

    /// Records a direct provider charge and returns any previous day's total to persist.
    pub fn record_direct_usd(&mut self, usd: f64, now: Timestamp) -> Option<(String, f64)> {
        let rollover = self.check_rollover(now);
        if usd.is_finite() && usd > 0.0 {
            self.add_cost(usd, now);
        }
        rollover
    }

    fn add_cost(&mut self, usd: f64, now: Timestamp) {
        self.session_usd += usd;
        self.today_usd += usd;
        self.pending_days
            .entry(self.current_day.clone())
            .or_default()
            .own_usd += usd;
        self.recent.push_back((now, usd));
        self.prune_recent(now);
        self.dirty = true;
    }

    /// Increments the error counter by 1.
    pub fn record_error(&mut self) {
        self.errors = self.errors.saturating_add(1);
    }

    /// Computes the extrapolated hourly spend rate (USD/hr) based on the last 5 minutes.
    pub fn hourly_usd(&mut self, now: Timestamp) -> f64 {
        self.prune_recent(now);
        let elapsed_secs = (now.saturating_elapsed_ms(self.started_at) as f64) / 1_000.0;
        let window_secs = elapsed_secs.clamp(HOURLY_WINDOW_MIN_SECS, HOURLY_WINDOW_MAX_SECS);
        let recent_sum: f64 = self.recent.iter().map(|(_, c)| *c).sum();
        recent_sum / window_secs * 3_600.0
    }

    /// Builds a [`StatsSnapshot`] at `now`.
    pub fn snapshot(&mut self, now: Timestamp, partial_translation_on: bool) -> StatsSnapshot {
        let hourly_usd = self.hourly_usd(now);
        StatsSnapshot {
            session_usd: self.session_usd,
            today_usd: self.today_usd,
            hourly_usd,
            unpriced_model_seen: self.unpriced_model_seen,
            translate_calls: self.translate_calls,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            errors: self.errors,
            partial_translation_on,
        }
    }

    /// Returns the current local date string (`YYYY-MM-DD`).
    #[must_use]
    pub fn current_day(&self) -> &str {
        &self.current_day
    }

    /// Returns the accumulated USD cost for the current local day.
    #[must_use]
    pub fn today_usd(&self) -> f64 {
        self.today_usd
    }

    /// Returns the accumulated USD cost for the current session.
    #[must_use]
    pub fn session_usd(&self) -> f64 {
        self.session_usd
    }

    /// Returns the total error count recorded in this session.
    #[must_use]
    pub fn errors(&self) -> u64 {
        self.errors
    }

    /// Returns `true` if there are unsaved changes for the current day.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Marks the current day's cost as persisted.
    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// Returns `(day, unsaved micro-USD)` for each day with unsaved spend, oldest first.
    pub(crate) fn pending_flushes(&self, past_only: bool) -> Vec<(String, u64)> {
        self.pending_days
            .iter()
            .filter(|(day, _)| !past_only || **day != self.current_day)
            .map(|(day, ledger)| (day.clone(), ledger.unsaved_micros()))
            .filter(|(_, micros)| *micros > 0)
            .collect()
    }

    /// Records that `flushed_micros` of `day`'s spend reached disk.
    pub(crate) fn mark_day_saved(&mut self, day: &str, flushed_micros: u64) {
        let Some(ledger) = self.pending_days.get_mut(day) else {
            return;
        };
        ledger.persisted_micros += flushed_micros;
        if ledger.unsaved_micros() == 0 {
            if day == self.current_day {
                self.dirty = false;
            } else {
                self.pending_days.remove(day);
            }
        }
    }

    /// Raises today's total to the on-disk total, which includes other processes' spend.
    pub(crate) fn sync_today_usd(&mut self, disk_today_usd: f64) {
        if disk_today_usd.is_finite() && disk_today_usd > self.today_usd {
            self.today_usd = disk_today_usd;
        }
    }

    fn prune_recent(&mut self, now: Timestamp) {
        while let Some(&(ts, _)) = self.recent.front() {
            if now.saturating_elapsed_ms(ts) > HOURLY_WINDOW_MAX_MS {
                self.recent.pop_front();
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: i64 = 86_400_000;

    fn meter() -> CostMeter {
        CostMeter::new(PriceTable::default(), UtcOffset::UTC, Timestamp(0), 0.5)
    }

    #[test]
    fn rollover_prunes_settled_days_and_keeps_unsaved_ones() {
        let mut m = meter();
        m.record_direct_usd(0.001, Timestamp(0));
        assert_eq!(
            m.pending_flushes(false),
            [("1970-01-01".to_string(), 1_000)]
        );
        assert!(m.pending_flushes(true).is_empty());
        m.mark_day_saved("1970-01-01", 1_000);
        assert!(!m.is_dirty());
        assert_eq!(m.pending_days.len(), 1);

        // Day 1 is settled, so the rollover drops it; day 2 is not, so the next one keeps it.
        m.record_direct_usd(0.002, Timestamp(DAY_MS));
        assert!(!m.pending_days.contains_key("1970-01-01"));
        assert_eq!(
            m.check_rollover(Timestamp(2 * DAY_MS)),
            Some(("1970-01-02".to_string(), 0.002))
        );
        assert!(!m.is_dirty());
        assert_eq!(m.pending_flushes(true), [("1970-01-02".to_string(), 2_000)]);
        m.mark_day_saved("1970-01-02", 2_000);
        assert!(m.pending_days.is_empty());
    }

    #[test]
    fn sync_today_only_raises_the_total_and_leaves_the_ledger_alone() {
        let mut m = meter();
        m.record_direct_usd(0.001, Timestamp(0));
        for disk in [0.1, f64::NAN, f64::INFINITY] {
            m.sync_today_usd(disk);
            assert_eq!(m.today_usd(), 0.501);
        }
        m.sync_today_usd(0.75);
        assert_eq!(m.today_usd(), 0.75);
        assert_eq!(m.session_usd(), 0.001);
        assert_eq!(
            m.pending_flushes(false),
            [("1970-01-01".to_string(), 1_000)]
        );
    }
}
