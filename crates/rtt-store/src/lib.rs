#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Local configuration and glossary loading, daily caption history JSONL storage, and daily usage
//! persistence.
//!
//! All storage APIs take the data directory explicitly so tests never touch `%LOCALAPPDATA%\RTT`.

pub mod config;
pub mod dictate;
pub mod glossary;
pub mod history;
pub mod saved;
pub mod speakers;
pub mod usage;

use std::path::{Path, PathBuf};
use std::time::Duration;

use rtt_core::{Lang, LogEntry, SaveOutcome, SentenceId, Speaker, StopToken, Timestamp};
use thiserror::Error;
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime, Time};

pub use config::{load_config, parse_config_str, update_config_keys, ConfigLoadResult};
pub use dictate::{load_dictate_prefs, save_dictate_prefs, DictatePrefs, DictatePrefsLoadResult};
pub use glossary::{load_glossary, parse_glossary_str, GlossaryLoadResult, GLOSSARY_FILE_NAME};
pub use history::{
    append_history, load_history_in_range, load_older_history, load_recent_history, prune_history,
    HistoryLoadResult, HistoryRecord, OlderHistoryLoadResult, HISTORY_ID_BASE,
    HISTORY_OLDER_ID_BASE,
};
pub use saved::{
    default_saved_dir, live_save_file_stem, range_summary_file_stem, render_live_markdown,
    render_range_summary_markdown, resolve_default_saved_dir, save_live_entries,
    save_range_summary_markdown, write_live_markdown, write_range_summary_markdown,
    RangeSummaryFile, SavedLiveFile,
};
pub use speakers::{FileSpeakerStore, SPEAKERS_FILE_NAME};
pub use time::UtcOffset;
pub use usage::{
    add_day_cost, add_day_cost_within, load_day_cost_strict, load_day_cost_strict_within,
    load_usage, load_usage_strict, round_usd_6, save_day_cost, save_usage_map, UsageLoadResult,
    DEFAULT_USAGE_LOCK_TIMEOUT,
};

/// Errors returned by disk persistence operations in `rtt-store`.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Filesystem I/O failure.
    #[error("storage I/O error at {path}: {source}")]
    Io {
        /// Path associated with the failed operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// JSON serialization failure.
    #[error("storage serialization error: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Returns the default runtime data directory (`%LOCALAPPDATA%\RTT`) when `LOCALAPPDATA` is set.
#[must_use]
pub fn default_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("RTT"))
}

/// Returns the system's current local UTC offset, falling back to UTC if unavailable.
#[must_use]
pub fn local_utc_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// Converts a UTC [`Timestamp`] into a local `OffsetDateTime` using `offset`.
#[must_use]
pub fn timestamp_to_offset_datetime(at: Timestamp, offset: UtcOffset) -> OffsetDateTime {
    let nanos = i128::from(at.as_millis()).saturating_mul(1_000_000);
    OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset)
}

/// Formats the local calendar date (`YYYY-MM-DD`) for `at` in `offset`.
#[must_use]
pub fn local_date_string(at: Timestamp, offset: UtcOffset) -> String {
    let dt = timestamp_to_offset_datetime(at, offset);
    format_date(dt.date())
}

/// Returns inclusive `(start_of_day, end_of_day)` UTC [`Timestamp`] bounds covering the
/// entire local calendar date of `now` in `offset` (`00:00:00.000` through `23:59:59.999`).
#[must_use]
pub fn local_day_bounds(now: Timestamp, offset: UtcOffset) -> (Timestamp, Timestamp) {
    let dt = timestamp_to_offset_datetime(now, offset);
    let midnight = dt.replace_time(Time::MIDNIGHT);
    let from_ms = i64::try_from(midnight.unix_timestamp_nanos() / 1_000_000).unwrap_or(0);
    let to_ms = from_ms.saturating_add(86_400_000 - 1);
    (
        Timestamp::from_millis(from_ms),
        Timestamp::from_millis(to_ms),
    )
}

/// Formats a [`time::Date`] as `YYYY-MM-DD`.
#[must_use]
pub fn format_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Formats `at` as an RFC 3339 timestamp with millisecond precision and explicit offset
/// (e.g. `2026-11-24T20:45:12.345+09:00`).
#[must_use]
pub fn format_rfc3339_millis(at: Timestamp, offset: UtcOffset) -> String {
    let dt = timestamp_to_offset_datetime(at, offset);
    let date = dt.date();
    let time = dt.time();
    let total_offset_secs = offset.whole_seconds();
    let sign = if total_offset_secs >= 0 { '+' } else { '-' };
    let abs_secs = total_offset_secs.unsigned_abs();
    let off_hours = abs_secs / 3600;
    let off_mins = (abs_secs % 3600) / 60;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}{:02}:{:02}",
        date.year(),
        u8::from(date.month()),
        date.day(),
        time.hour(),
        time.minute(),
        time.second(),
        time.millisecond(),
        sign,
        off_hours,
        off_mins
    )
}

/// Parses an RFC 3339 timestamp string into a UTC [`Timestamp`].
#[must_use]
pub fn parse_rfc3339_timestamp(raw: &str) -> Option<Timestamp> {
    let dt = OffsetDateTime::parse(raw, &Rfc3339).ok()?;
    let millis = dt.unix_timestamp_nanos() / 1_000_000;
    i64::try_from(millis).ok().map(Timestamp::from_millis)
}

/// Internal parameter bundle for appending a single history record (P-1/P-4).
pub(crate) struct HistoryEntryInput {
    pub(crate) id: SentenceId,
    pub(crate) at: Timestamp,
    pub(crate) source: String,
    pub(crate) translation: String,
    pub(crate) model: String,
    pub(crate) speaker: Option<Speaker>,
    pub(crate) lang: Option<Lang>,
    pub(crate) speaker_label: Option<String>,
}

/// Handle bound to a single RTT data directory, session identifier, and local UTC offset.
#[derive(Debug, Clone)]
pub struct DataStore {
    data_dir: PathBuf,
    utc_offset: UtcOffset,
    session_id: String,
    saved_dir: Option<PathBuf>,
}

impl DataStore {
    /// Creates a new [`DataStore`] targeting `data_dir` with the system's local UTC offset.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>, session_id: impl Into<String>) -> Self {
        Self::with_offset(data_dir, session_id, local_utc_offset())
    }

    /// Creates a new [`DataStore`] with an explicit [`UtcOffset`] for deterministic tests.
    #[must_use]
    pub fn with_offset(
        data_dir: impl Into<PathBuf>,
        session_id: impl Into<String>,
        utc_offset: UtcOffset,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            utc_offset,
            session_id: session_id.into(),
            saved_dir: None,
        }
    }

    /// Overrides the destination directory used by live Markdown export (`SaveLive`).
    #[must_use]
    pub fn with_saved_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.saved_dir = Some(dir.into());
        self
    }

    /// Returns the configured destination directory for saved live Markdown files,
    /// falling back to `<Documents>\RTT\Saved` (or `<data_dir>\Saved`).
    #[must_use]
    pub fn saved_dir(&self) -> PathBuf {
        self.saved_dir
            .clone()
            .unwrap_or_else(|| resolve_default_saved_dir(&self.data_dir))
    }

    /// Returns the configured data directory path.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Returns the configured UTC offset used for local day keys and RFC 3339 formatting.
    #[must_use]
    pub fn utc_offset(&self) -> UtcOffset {
        self.utc_offset
    }

    /// Loads `usage.json` with resilient parsing.
    #[must_use]
    pub fn load_usage(&self) -> UsageLoadResult {
        load_usage(&self.data_dir)
    }

    /// Persists the accumulated cost for `day` (`YYYY-MM-DD`) into `usage.json` atomically.
    pub fn save_day_cost(&self, day: &str, usd: f64) -> Result<(), StoreError> {
        save_day_cost(&self.data_dir, day, usd)
    }

    /// Adds `delta_usd` to `day` in `usage.json` and returns the day's new total
    /// (see [`add_day_cost`]).
    pub fn add_day_cost(&self, day: &str, delta_usd: f64) -> Result<f64, StoreError> {
        add_day_cost(&self.data_dir, day, delta_usd)
    }

    /// Adds `delta_usd` to `day` with an explicit lock wait bound (see [`add_day_cost_within`]).
    pub fn add_day_cost_within(
        &self,
        day: &str,
        delta_usd: f64,
        lock_timeout: Duration,
        stop: Option<&StopToken>,
    ) -> Result<f64, StoreError> {
        add_day_cost_within(&self.data_dir, day, delta_usd, lock_timeout, stop)
    }

    /// Appends one closed sentence record to `history/YYYY-MM-DD.jsonl` without speaker attribution.
    pub fn append_history(
        &self,
        id: SentenceId,
        at: Timestamp,
        source: impl Into<String>,
        translation: impl Into<String>,
        model: impl Into<String>,
    ) -> Result<(), StoreError> {
        self.append_history_entry(HistoryEntryInput {
            id,
            at,
            source: source.into(),
            translation: translation.into(),
            model: model.into(),
            speaker: None,
            lang: None,
            speaker_label: None,
        })
    }

    /// Appends one closed sentence record to `history/YYYY-MM-DD.jsonl` with optional speaker (SP-8).
    pub fn append_history_with_speaker(
        &self,
        id: SentenceId,
        at: Timestamp,
        source: impl Into<String>,
        translation: impl Into<String>,
        model: impl Into<String>,
        speaker: Option<Speaker>,
    ) -> Result<(), StoreError> {
        self.append_history_entry(HistoryEntryInput {
            id,
            at,
            source: source.into(),
            translation: translation.into(),
            model: model.into(),
            speaker,
            lang: None,
            speaker_label: None,
        })
    }

    /// Appends one closed sentence record to `history/YYYY-MM-DD.jsonl` with optional speaker
    /// and heard language (SP-8, E-L6).
    // Thin public adapter preserving the P-1 signature (internal callers use `append_history_entry`).
    #[allow(clippy::too_many_arguments)]
    pub fn append_history_with_meta(
        &self,
        id: SentenceId,
        at: Timestamp,
        source: impl Into<String>,
        translation: impl Into<String>,
        model: impl Into<String>,
        speaker: Option<Speaker>,
        lang: Option<Lang>,
    ) -> Result<(), StoreError> {
        self.append_history_entry(HistoryEntryInput {
            id,
            at,
            source: source.into(),
            translation: translation.into(),
            model: model.into(),
            speaker,
            lang,
            speaker_label: None,
        })
    }

    /// Appends one closed sentence record with optional speaker, heard language and
    /// diarization speaker label (M3).
    #[allow(clippy::too_many_arguments)]
    pub fn append_history_with_speaker_label(
        &self,
        id: SentenceId,
        at: Timestamp,
        source: impl Into<String>,
        translation: impl Into<String>,
        model: impl Into<String>,
        speaker: Option<Speaker>,
        lang: Option<Lang>,
        speaker_label: Option<String>,
    ) -> Result<(), StoreError> {
        self.append_history_entry(HistoryEntryInput {
            id,
            at,
            source: source.into(),
            translation: translation.into(),
            model: model.into(),
            speaker,
            lang,
            speaker_label,
        })
    }

    pub(crate) fn append_history_entry(&self, entry: HistoryEntryInput) -> Result<(), StoreError> {
        let record = HistoryRecord {
            id: entry.id.0,
            session: Some(self.session_id.clone()),
            at: format_rfc3339_millis(entry.at, self.utc_offset),
            source: entry.source,
            translation: entry.translation,
            model: entry.model,
            speaker: entry.speaker,
            lang: entry.lang,
            speaker_label: entry.speaker_label,
        };
        append_history(&self.data_dir, &record, entry.at, self.utc_offset)
    }

    /// Loads up to `limit` most recent deduplicated history entries, ordered oldest first.
    #[must_use]
    pub fn load_recent_history(&self, limit: usize) -> HistoryLoadResult {
        load_recent_history(&self.data_dir, limit)
    }

    /// Loads up to `limit` newest deduplicated history entries with `at < before`, ordered oldest first.
    #[must_use]
    pub fn load_older_history(&self, before: Timestamp, limit: usize) -> OlderHistoryLoadResult {
        load_older_history(&self.data_dir, before, limit)
    }

    /// Loads all deduplicated history entries in `[from, to]` inclusive, ordered oldest first.
    pub fn load_history_in_range(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<Vec<LogEntry>, StoreError> {
        load_history_in_range(&self.data_dir, from, to)
    }

    /// Loads history entries in `[from, to]` inclusive and writes them to `saved_dir` as Markdown.
    #[must_use]
    pub fn save_live_range_to(
        &self,
        saved_dir: &Path,
        from: Timestamp,
        to: Timestamp,
    ) -> SaveOutcome {
        let entries = match self.load_history_in_range(from, to) {
            Ok(entries) => entries,
            Err(err) => {
                return SaveOutcome::Failed {
                    message: err.to_string(),
                };
            }
        };
        save_live_entries(saved_dir, &entries, self.utc_offset)
    }

    /// Deletes daily history files older than `retention_days` relative to `now`.
    pub fn prune_history(&self, now: Timestamp, retention_days: u32) -> Result<usize, StoreError> {
        prune_history(&self.data_dir, now, self.utc_offset, retention_days)
    }
}
