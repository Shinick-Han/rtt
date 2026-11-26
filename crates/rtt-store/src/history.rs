//! Daily caption history JSONL storage (`history/YYYY-MM-DD.jsonl`, section 6.6).

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};

use rtt_core::{EntryState, Lang, LogEntry, SentenceId, Speaker, Timestamp};
use serde::{Deserialize, Serialize};
use time::{Date, Month, UtcOffset};

use crate::{local_date_string, parse_rfc3339_timestamp, timestamp_to_offset_datetime, StoreError};

/// Base value for synthetic [`SentenceId`] values assigned to entries loaded from disk history.
///
/// Live session sentence IDs start from `1` and grow sequentially; placing historical entries in
/// the high-bit range avoids collisions with live `EntryUpsert` updates in the UI.
pub const HISTORY_ID_BASE: u64 = 1u64 << 63;

/// One serialized line in `history/YYYY-MM-DD.jsonl` (implementation plan section 6.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    /// Session-scoped sentence ID.
    pub id: u64,
    /// Session identifier used to deduplicate revisions within the same date and session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Local RFC 3339 timestamp with millisecond precision (e.g. `2026-11-24T20:45:12.345+09:00`).
    pub at: String,
    /// Original caption sentence text.
    pub source: String,
    /// Translated text (may be empty if recorded without translation).
    pub translation: String,
    /// Model name used to produce `translation`.
    pub model: String,
    /// Optional speaker attribution (`None` when speaker attribution was off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Optional heard language (`None` if unknown or legacy record, E-L6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
}

/// Result of loading recent caption history from disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryLoadResult {
    /// Loaded entries ordered oldest first, at most `limit` items.
    pub entries: Vec<LogEntry>,
    /// User-facing notices emitted if any history files or lines could not be read.
    pub notices: Vec<String>,
}

/// Appends `record` as a single JSON line to `<data_dir>/history/<YYYY-MM-DD>.jsonl`.
///
/// The filename date is computed from `at` in `offset` (local time).
pub fn append_history(
    data_dir: &Path,
    record: &HistoryRecord,
    at: Timestamp,
    offset: UtcOffset,
) -> Result<(), StoreError> {
    let history_dir = data_dir.join("history");
    fs::create_dir_all(&history_dir).map_err(|source| StoreError::Io {
        path: history_dir.clone(),
        source,
    })?;

    let date_key = local_date_string(at, offset);
    let path = history_dir.join(format!("{date_key}.jsonl"));
    let line = serde_json::to_string(record)?;

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|source| StoreError::Io {
            path: path.clone(),
            source,
        })?;

    writeln!(file, "{line}").map_err(|source| StoreError::Io {
        path: path.clone(),
        source,
    })?;
    file.flush()
        .map_err(|source| StoreError::Io { path, source })?;
    Ok(())
}

/// Loads up to `limit` most recent deduplicated history entries across daily JSONL files.
///
/// Within each daily file, multiple lines with the same `(session, id)` collapse in place to
/// the latest line. Returned entries are ordered oldest first and given unique synthetic
/// [`SentenceId`] values starting at [`HISTORY_ID_BASE`].
#[must_use]
pub fn load_recent_history(data_dir: &Path, limit: usize) -> HistoryLoadResult {
    if limit == 0 {
        return HistoryLoadResult::default();
    }

    let history_dir = data_dir.join("history");
    let dir_iter = match fs::read_dir(&history_dir) {
        Ok(it) => it,
        Err(err) if err.kind() == ErrorKind::NotFound => return HistoryLoadResult::default(),
        Err(err) => {
            log::warn!("failed to read history directory: {err}");
            return HistoryLoadResult {
                entries: Vec::new(),
                notices: vec![format!("Could not read history folder: {err}")],
            };
        }
    };

    let mut dated_files: Vec<(Date, PathBuf)> = Vec::new();
    for entry in dir_iter.flatten() {
        let path = entry.path();
        if let Some(date) = parse_history_filename(&path) {
            dated_files.push((date, path));
        }
    }

    // Read newest dates first so we stop once `limit` entries are collected.
    dated_files.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut chunks_newest_first: Vec<Vec<ParsedHistoryRow>> = Vec::new();
    let mut collected = 0usize;
    let mut notices = Vec::new();
    let mut skipped_lines = 0usize;

    for (_date, path) in dated_files {
        match read_daily_file(&path, &mut skipped_lines) {
            Ok(rows) => {
                collected += rows.len();
                chunks_newest_first.push(rows);
                if collected >= limit {
                    break;
                }
            }
            Err(err) => {
                log::warn!("failed to read history file {}: {err}", path.display());
                if notices.is_empty() {
                    notices.push(format!("Could not read some history files: {err}"));
                }
            }
        }
    }

    if skipped_lines > 0 {
        log::warn!("skipped {skipped_lines} malformed history JSONL lines");
        notices.push(format!("Skipped {skipped_lines} corrupted history lines."));
    }

    // Reassemble chronologically (oldest first), then keep the last `limit`.
    let mut all_rows: Vec<ParsedHistoryRow> = Vec::with_capacity(collected);
    for chunk in chunks_newest_first.into_iter().rev() {
        all_rows.extend(chunk);
    }
    if all_rows.len() > limit {
        let drop_count = all_rows.len() - limit;
        all_rows.drain(0..drop_count);
    }

    let entries = all_rows
        .into_iter()
        .enumerate()
        .map(|(idx, row)| {
            let translation = if row.translation.is_empty() {
                None
            } else {
                Some(row.translation)
            };
            LogEntry {
                id: SentenceId(HISTORY_ID_BASE.saturating_add(idx as u64)),
                at: row.at,
                source: row.source,
                translation,
                state: EntryState::Done,
                speaker: row.speaker,
                lang: row.lang,
            }
        })
        .collect();

    HistoryLoadResult { entries, notices }
}

/// Deletes `history/YYYY-MM-DD.jsonl` files that are at least `retention_days` old relative to
/// `now` in `offset`.
///
/// Passing `retention_days == 0` disables pruning and removes 0 files.
/// Returns the number of deleted files.
pub fn prune_history(
    data_dir: &Path,
    now: Timestamp,
    offset: UtcOffset,
    retention_days: u32,
) -> Result<usize, StoreError> {
    if retention_days == 0 {
        return Ok(0);
    }

    let history_dir = data_dir.join("history");
    let dir_iter = match fs::read_dir(&history_dir) {
        Ok(it) => it,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(source) => {
            return Err(StoreError::Io {
                path: history_dir,
                source,
            })
        }
    };

    let today = timestamp_to_offset_datetime(now, offset).date();
    let retention = i64::from(retention_days);
    let mut removed = 0usize;
    let mut first_err: Option<StoreError> = None;

    for entry in dir_iter.flatten() {
        let path = entry.path();
        let Some(file_date) = parse_history_filename(&path) else {
            continue;
        };
        let age_days = (today - file_date).whole_days();
        if age_days >= retention {
            match fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(source) => {
                    log::warn!("failed to prune history file {}: {source}", path.display());
                    if first_err.is_none() {
                        first_err = Some(StoreError::Io { path, source });
                    }
                }
            }
        }
    }

    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(removed)
}

#[derive(Debug)]
struct ParsedHistoryRow {
    at: Timestamp,
    source: String,
    translation: String,
    speaker: Option<Speaker>,
    lang: Option<Lang>,
}

fn read_daily_file(
    path: &Path,
    skipped_lines: &mut usize,
) -> std::io::Result<Vec<ParsedHistoryRow>> {
    let file = fs::File::open(path)?;
    let reader = BufReader::new(file);

    let mut rows: Vec<ParsedHistoryRow> = Vec::new();
    let mut index_by_key: HashMap<(String, u64), usize> = HashMap::new();

    for line_res in reader.lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(record) = serde_json::from_str::<HistoryRecord>(trimmed) else {
            *skipped_lines += 1;
            continue;
        };
        let Some(at) = parse_rfc3339_timestamp(&record.at) else {
            *skipped_lines += 1;
            continue;
        };
        let key = (record.session.unwrap_or_default(), record.id);
        let row = ParsedHistoryRow {
            at,
            source: record.source,
            translation: record.translation,
            speaker: record.speaker,
            lang: record.lang,
        };
        if let Some(&idx) = index_by_key.get(&key) {
            rows[idx] = row;
        } else {
            let idx = rows.len();
            rows.push(row);
            index_by_key.insert(key, idx);
        }
    }

    Ok(rows)
}

/// Parses a filename of the exact form `YYYY-MM-DD.jsonl` into a [`time::Date`].
fn parse_history_filename(path: &Path) -> Option<Date> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".jsonl")?;
    parse_iso_date(stem)
}

fn parse_iso_date(s: &str) -> Option<Date> {
    let bytes = s.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = s[0..4].parse().ok()?;
    let month_num: u8 = s[5..7].parse().ok()?;
    let day: u8 = s[8..10].parse().ok()?;
    let month = Month::try_from(month_num).ok()?;
    Date::from_calendar_date(year, month, day).ok()
}
