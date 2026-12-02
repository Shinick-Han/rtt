//! Live transcript Markdown export (`keep-plan` 3.2 `SaveLive`).

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rtt_core::{EntryState, LogEntry, SaveOutcome, Speaker, Timestamp};
use time::UtcOffset;

use crate::{timestamp_to_offset_datetime, StoreError};

static SAVE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Result of successfully writing a saved live transcript Markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedLiveFile {
    /// Path to the newly created Markdown file.
    pub path: PathBuf,
    /// Number of transcript entries written.
    pub lines: usize,
}

/// Input payload for saving a completed ad-hoc range summary to Markdown (`timeline-plan` R-7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeSummaryFile {
    /// Inclusive lower timestamp bound of the summarized range.
    pub from: Timestamp,
    /// Inclusive upper timestamp bound of the summarized range.
    pub to: Timestamp,
    /// Formatted range title (e.g. `"Range 14:02\u{2013}14:35"`).
    pub title: String,
    /// UTC timestamp when generation finished.
    pub created_at: Timestamp,
    /// Model identifier that produced the summary.
    pub model: String,
    /// Completed summary Markdown body.
    pub markdown: String,
}

/// Computes the default saved transcripts directory using the same `<Documents>` resolution
/// as session storage:
/// `%USERPROFILE%\Documents\RTT\Saved` when `%USERPROFILE%\Documents` exists,
/// otherwise `<data_dir>\Saved`.
#[must_use]
pub fn default_saved_dir(user_profile: Option<&Path>, data_dir: &Path) -> PathBuf {
    if let Some(profile) = user_profile {
        let documents = profile.join("Documents");
        if documents.is_dir() {
            return documents.join("RTT").join("Saved");
        }
    }
    data_dir.join("Saved")
}

/// Computes the default saved transcripts directory from the current process's `USERPROFILE`.
#[must_use]
pub fn resolve_default_saved_dir(data_dir: &Path) -> PathBuf {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    default_saved_dir(profile.as_deref(), data_dir)
}

/// Builds the base filename stem `Live YYYY-MM-DD HHMM-HHMM` from the first and last
/// entries' local timestamps in `offset`.
#[must_use]
pub fn live_save_file_stem(first_at: Timestamp, last_at: Timestamp, offset: UtcOffset) -> String {
    let start = timestamp_to_offset_datetime(first_at, offset);
    let end = timestamp_to_offset_datetime(last_at, offset);
    format!(
        "Live {:04}-{:02}-{:02} {:02}{:02}-{:02}{:02}",
        start.year(),
        u8::from(start.month()),
        start.day(),
        start.hour(),
        start.minute(),
        end.hour(),
        end.minute(),
    )
}

/// Renders `entries` (ordered oldest first) into Markdown per `keep-plan` 3.2.
///
/// Returns an empty string when `entries` is empty.
#[must_use]
pub fn render_live_markdown(entries: &[LogEntry], offset: UtcOffset) -> String {
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
        return String::new();
    };

    let start = timestamp_to_offset_datetime(first.at, offset);
    let end = timestamp_to_offset_datetime(last.at, offset);

    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Live {:04}-{:02}-{:02} {:02}:{:02}\u{2013}{:02}:{:02}",
        start.year(),
        u8::from(start.month()),
        start.day(),
        start.hour(),
        start.minute(),
        end.hour(),
        end.minute(),
    );
    out.push('\n');

    for entry in entries {
        let dt = timestamp_to_offset_datetime(entry.at, offset);
        let speaker_prefix = match (entry.speaker, entry.speaker_label.as_deref()) {
            (Some(Speaker::Me), _) => "(Me) ".to_string(),
            (_, Some(label)) if !label.is_empty() => format!("({label}) "),
            _ => String::new(),
        };
        let source = sanitize_single_line(&entry.source);
        let _ = writeln!(
            out,
            "- **{:02}:{:02}:{:02}** {speaker_prefix}{source}",
            dt.hour(),
            dt.minute(),
            dt.second(),
        );
        if entry.state != EntryState::Failed {
            if let Some(ref tr) = entry.translation {
                let clean_tr = sanitize_single_line(tr);
                if !clean_tr.is_empty() {
                    let _ = writeln!(out, "  {clean_tr}");
                }
            }
        }
    }

    out
}

/// Writes `entries` to a uniquely named Markdown file inside `saved_dir` atomically
/// (temp file + rename), creating `saved_dir` if absent.
///
/// Caller must pass a non-empty `entries` slice; an empty slice returns `Ok(None)` without
/// touching the filesystem.
pub fn write_live_markdown(
    saved_dir: &Path,
    entries: &[LogEntry],
    offset: UtcOffset,
) -> Result<Option<SavedLiveFile>, StoreError> {
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
        return Ok(None);
    };

    fs::create_dir_all(saved_dir).map_err(|source| StoreError::Io {
        path: saved_dir.to_path_buf(),
        source,
    })?;

    let stem = live_save_file_stem(first.at, last.at, offset);
    let target_path = pick_unique_markdown_path(saved_dir, &stem);
    let markdown = render_live_markdown(entries, offset);

    write_file_atomic(&target_path, markdown.as_bytes())?;

    Ok(Some(SavedLiveFile {
        path: target_path,
        lines: entries.len(),
    }))
}

/// Converts a slice of `entries` into a [`SaveOutcome`] by writing them into `saved_dir`.
#[must_use]
pub fn save_live_entries(saved_dir: &Path, entries: &[LogEntry], offset: UtcOffset) -> SaveOutcome {
    match write_live_markdown(saved_dir, entries, offset) {
        Ok(Some(saved)) => SaveOutcome::Saved {
            path: saved.path.to_string_lossy().into_owned(),
            lines: saved.lines,
        },
        Ok(None) => SaveOutcome::Empty,
        Err(err) => SaveOutcome::Failed {
            message: err.to_string(),
        },
    }
}

/// Builds the base filename stem `Summary YYYY-MM-DD HHMM-HHMM` (or
/// `Summary YYYY-MM-DD HHMM-YYYY-MM-DD HHMM` when spanning multiple local dates) from
/// `[from, to]` in `offset` (`timeline-plan` R-7).
#[must_use]
pub fn range_summary_file_stem(from: Timestamp, to: Timestamp, offset: UtcOffset) -> String {
    let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
    let start = timestamp_to_offset_datetime(lo, offset);
    let end = timestamp_to_offset_datetime(hi, offset);
    if start.date() == end.date() {
        format!(
            "Summary {:04}-{:02}-{:02} {:02}{:02}-{:02}{:02}",
            start.year(),
            u8::from(start.month()),
            start.day(),
            start.hour(),
            start.minute(),
            end.hour(),
            end.minute(),
        )
    } else {
        format!(
            "Summary {:04}-{:02}-{:02} {:02}{:02}-{:04}-{:02}-{:02} {:02}{:02}",
            start.year(),
            u8::from(start.month()),
            start.day(),
            start.hour(),
            start.minute(),
            end.year(),
            u8::from(end.month()),
            end.day(),
            end.hour(),
            end.minute(),
        )
    }
}

/// Renders a completed [`RangeSummaryFile`] into Markdown containing title, range, creation
/// timestamp, model, and summary body (`timeline-plan` R-7).
#[must_use]
pub fn render_range_summary_markdown(summary: &RangeSummaryFile, offset: UtcOffset) -> String {
    let (lo, hi) = if summary.from <= summary.to {
        (summary.from, summary.to)
    } else {
        (summary.to, summary.from)
    };
    let start = timestamp_to_offset_datetime(lo, offset);
    let end = timestamp_to_offset_datetime(hi, offset);
    let created = timestamp_to_offset_datetime(summary.created_at, offset);
    let title = sanitize_single_line(&summary.title);
    let model = sanitize_single_line(&summary.model);
    let body = summary.markdown.trim();

    let mut out = String::new();
    let _ = writeln!(out, "# {title}");
    out.push('\n');
    if start.date() == end.date() {
        let _ = writeln!(
            out,
            "- Range: {:04}-{:02}-{:02} {:02}:{:02}\u{2013}{:02}:{:02}",
            start.year(),
            u8::from(start.month()),
            start.day(),
            start.hour(),
            start.minute(),
            end.hour(),
            end.minute(),
        );
    } else {
        let _ = writeln!(
            out,
            "- Range: {:04}-{:02}-{:02} {:02}:{:02}\u{2013}{:04}-{:02}-{:02} {:02}:{:02}",
            start.year(),
            u8::from(start.month()),
            start.day(),
            start.hour(),
            start.minute(),
            end.year(),
            u8::from(end.month()),
            end.day(),
            end.hour(),
            end.minute(),
        );
    }
    let _ = writeln!(
        out,
        "- Created: {:04}-{:02}-{:02} {:02}:{:02}",
        created.year(),
        u8::from(created.month()),
        created.day(),
        created.hour(),
        created.minute(),
    );
    let _ = writeln!(out, "- Model: {model}");
    out.push('\n');
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }
    out
}

/// Writes `summary` to a uniquely named Markdown file inside `saved_dir` atomically
/// (`timeline-plan` R-7).
pub fn write_range_summary_markdown(
    saved_dir: &Path,
    summary: &RangeSummaryFile,
    offset: UtcOffset,
) -> Result<SavedLiveFile, StoreError> {
    fs::create_dir_all(saved_dir).map_err(|source| StoreError::Io {
        path: saved_dir.to_path_buf(),
        source,
    })?;

    let stem = range_summary_file_stem(summary.from, summary.to, offset);
    let target_path = pick_unique_markdown_path(saved_dir, &stem);
    let markdown = render_range_summary_markdown(summary, offset);
    let lines = markdown.lines().count();

    write_file_atomic(&target_path, markdown.as_bytes())?;

    Ok(SavedLiveFile {
        path: target_path,
        lines,
    })
}

/// Saves a completed [`RangeSummaryFile`] into `saved_dir` and returns a [`SaveOutcome`]
/// (`timeline-plan` R-7).
#[must_use]
pub fn save_range_summary_markdown(
    saved_dir: &Path,
    summary: &RangeSummaryFile,
    offset: UtcOffset,
) -> SaveOutcome {
    match write_range_summary_markdown(saved_dir, summary, offset) {
        Ok(saved) => SaveOutcome::Saved {
            path: saved.path.to_string_lossy().into_owned(),
            lines: saved.lines,
        },
        Err(err) => SaveOutcome::Failed {
            message: err.to_string(),
        },
    }
}

fn pick_unique_markdown_path(saved_dir: &Path, stem: &str) -> PathBuf {
    let first = saved_dir.join(format!("{stem}.md"));
    if !first.exists() {
        return first;
    }
    let mut n = 2u32;
    loop {
        let candidate = saved_dir.join(format!("{stem} ({n}).md"));
        if !candidate.exists() {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

pub(crate) fn write_file_atomic(final_path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let seq = SAVE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".live-save.tmp.{}.{seq}", std::process::id());
    let tmp_path = final_path.with_file_name(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io {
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
                return Err(StoreError::Io {
                    path: final_path.to_path_buf(),
                    source: err,
                });
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(StoreError::Io {
        path: final_path.to_path_buf(),
        source: last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "rename failed")
        }),
    })
}

fn sanitize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_nl = false;
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            if !prev_nl {
                out.push(' ');
                prev_nl = true;
            }
        } else {
            out.push(ch);
            prev_nl = false;
        }
    }
    out.trim().to_string()
}
