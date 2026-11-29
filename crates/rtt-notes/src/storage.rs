//! Atomic local persistence for `<data_dir>/notes/<id>.json` and `<id>.md` (`notes-plan` N-X2).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use rtt_core::{NoteId, NotesView, Timestamp};
use thiserror::Error;
use time::UtcOffset;

use crate::format::{
    note_record_has_content, note_record_last_activity_at, note_record_to_view,
    render_local_markdown, NoteRecord,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Maximum file age eligible for startup export retry (N-X4: 7 days).
pub const STARTUP_RETRY_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Maximum age in milliseconds for displaying a previous note at startup (`keep-plan` 3.2: 7 days).
pub const PREVIOUS_NOTE_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// Errors returned by local note storage operations.
#[derive(Debug, Error)]
pub enum NotesStorageError {
    /// Filesystem I/O failure.
    #[error("notes storage I/O error at {path}: {source}")]
    Io {
        /// Path associated with the failed operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// JSON serialization failure.
    #[error("notes JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Returns the `<data_dir>/notes` directory path.
#[must_use]
pub fn notes_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("notes")
}

/// Sanitizes a [`NoteId`] for safe use as a filename stem.
#[must_use]
pub fn safe_note_stem(id: &NoteId) -> String {
    id.0.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
}

/// Returns the JSON state file path for `id`.
#[must_use]
pub fn note_json_path(data_dir: &Path, id: &NoteId) -> PathBuf {
    notes_dir(data_dir).join(format!("{}.json", safe_note_stem(id)))
}

/// Returns the Markdown file path for `id`.
#[must_use]
pub fn note_md_path(data_dir: &Path, id: &NoteId) -> PathBuf {
    notes_dir(data_dir).join(format!("{}.md", safe_note_stem(id)))
}

/// Writes `bytes` atomically to `final_path` via a sibling temporary file + `flush` + `rename`.
pub fn write_atomic(final_path: &Path, bytes: &[u8]) -> Result<(), NotesStorageError> {
    if let Some(parent) = final_path.parent() {
        fs::create_dir_all(parent).map_err(|source| NotesStorageError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let file_name = final_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("note");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("{file_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = final_path.with_file_name(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(NotesStorageError::Io {
            path: tmp_path,
            source,
        });
    }

    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp_path, final_path) {
            Ok(()) => return Ok(()),
            Err(err) if attempt < 4 && err.kind() == std::io::ErrorKind::PermissionDenied => {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(NotesStorageError::Io {
                    path: final_path.to_path_buf(),
                    source: err,
                });
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(NotesStorageError::Io {
        path: final_path.to_path_buf(),
        source: last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "rename failed")
        }),
    })
}

/// Atomically persists `<id>.json` and `<id>.md` for `record` (N-X2).
pub fn save_note(
    data_dir: &Path,
    record: &NoteRecord,
    utc_offset: UtcOffset,
) -> Result<(), NotesStorageError> {
    save_note_json(data_dir, record)?;
    let md = render_local_markdown(record, utc_offset);
    write_atomic(&note_md_path(data_dir, &record.id), md.as_bytes())
}

/// Atomically persists only `<id>.json` (used after export cursor updates without body changes).
pub fn save_note_json(data_dir: &Path, record: &NoteRecord) -> Result<(), NotesStorageError> {
    let mut json = serde_json::to_string_pretty(record)?;
    json.push('\n');
    write_atomic(&note_json_path(data_dir, &record.id), json.as_bytes())
}

/// Loads a [`NoteRecord`] from a JSON path on disk.
pub fn load_note_from_path(path: &Path) -> Result<NoteRecord, NotesStorageError> {
    let raw = fs::read_to_string(path).map_err(|source| NotesStorageError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(serde_json::from_str(&raw)?)
}

/// Lists `<data_dir>/notes/*.json` paths modified within `max_age` of `now`, sorted by filename.
#[must_use]
pub fn scan_recent_note_json_files(
    data_dir: &Path,
    now: SystemTime,
    max_age: Duration,
) -> Vec<PathBuf> {
    let dir = notes_dir(data_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let is_reviews_index = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(crate::review::REVIEWS_FILE_NAME));
        if !is_json || is_reviews_index || !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
        if age <= max_age {
            paths.push(path);
        }
    }

    paths.sort();
    paths
}

/// Same selection rule as [`load_previous_note`], but returns the full [`NoteRecord`].
///
/// Read-only: never modifies or creates any file on disk (`resume-plan` 3.1).
#[must_use]
pub fn load_previous_note_record(
    data_dir: &Path,
    now: Timestamp,
    max_age_ms: i64,
    exclude_id: Option<&NoteId>,
) -> Option<NoteRecord> {
    if max_age_ms < 0 {
        return None;
    }
    let max_age_u64 = max_age_ms as u64;
    let dir = notes_dir(data_dir);
    let entries = fs::read_dir(&dir).ok()?;

    let mut best: Option<(Timestamp, Timestamp, NoteRecord)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let is_reviews_index = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(crate::review::REVIEWS_FILE_NAME));
        if !is_json || is_reviews_index || !path.is_file() {
            continue;
        }

        let record = match load_note_from_path(&path) {
            Ok(r) => r,
            Err(err) => {
                log::warn!("skipping unreadable note file {}: {err}", path.display());
                continue;
            }
        };

        if exclude_id.is_some_and(|id| id == &record.id) {
            continue;
        }
        if !note_record_has_content(&record) {
            continue;
        }

        let last_at = note_record_last_activity_at(&record);
        if now.saturating_elapsed_ms(last_at) > max_age_u64 {
            continue;
        }

        let is_newer = match &best {
            None => true,
            Some((best_last, best_started, best_rec)) => {
                (last_at, record.started_at, record.id.0.as_str())
                    > (*best_last, *best_started, best_rec.id.0.as_str())
            }
        };
        if is_newer {
            best = Some((last_at, record.started_at, record));
        }
    }

    best.map(|(_, _, record)| record)
}

/// Finds the most recent persisted note in `<data_dir>/notes/*.json` that:
/// - is not `exclude_id`,
/// - has at least one key point or non-empty summary, and
/// - had its last recorded activity within `max_age_ms` of `now`.
///
/// Read-only: never modifies or creates any file on disk (`keep-plan` 3.2).
#[must_use]
pub fn load_previous_note(
    data_dir: &Path,
    now: Timestamp,
    max_age_ms: i64,
    exclude_id: Option<&NoteId>,
) -> Option<NotesView> {
    load_previous_note_record(data_dir, now, max_age_ms, exclude_id)
        .map(|record| note_record_to_view(&record))
}
