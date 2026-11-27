//! Obsidian and Notion CLI export & destination listing (`notes-plan` N-X7, N-X8, N-X9, N-C6, N-C12).

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rtt_core::{Destination, NotesExport};
use serde_json::Value;
use time::UtcOffset;

use crate::cli::{
    find_cli, format_cli_run_error, parse_json_cli_output, sanitize_error_message, CliKind,
    CliRunner, ParsedCliFailure, CLI_TIMEOUT,
};
use crate::format::{filename_safe_title, next_export_chunk, NoteRecord, OBSIDIAN_MAX_CHUNK_CHARS};

/// N-C12 fixed problem text when the Obsidian CLI cannot be found.
pub const PROBLEM_OBSIDIAN_NOT_FOUND: &str = "Obsidian CLI not found";

/// N-C12 fixed problem text when the Notion CLI cannot be found.
pub const PROBLEM_NOTION_NOT_FOUND: &str = "Notion CLI not found";

/// Default folder inside an Obsidian vault (N-X9).
pub const DEFAULT_OBSIDIAN_FOLDER: &str = "RTT";

/// Maximum title-collision retries for Obsidian `notes create` (N-X7).
const MAX_OBSIDIAN_COLLISION_ATTEMPTS: usize = 20;

static NOTION_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Formats the N-C6 user notice for a note's first export failure.
#[must_use]
pub fn format_export_notice(target: &str, err: &str) -> String {
    let clean = sanitize_error_message(err);
    format!("Could not export notes to {target}: {clean}")
}

/// Formats the N-C12 problem string when listing Obsidian vaults fails.
#[must_use]
pub fn format_obsidian_list_problem(err: &str) -> String {
    let clean = sanitize_error_message(err);
    format!("Could not list Obsidian vaults: {clean}")
}

/// Formats the N-C12 problem string when listing Notion pages fails.
#[must_use]
pub fn format_notion_list_problem(err: &str) -> String {
    let clean = sanitize_error_message(err);
    format!("Could not list Notion pages: {clean}")
}

/// Lists available Obsidian vaults and Notion parent pages (N-X9, N-C12).
#[must_use]
pub fn list_destinations(
    runner: &dyn CliRunner,
    path_var: &OsStr,
) -> (Vec<Destination>, Vec<String>) {
    let mut destinations = Vec::new();
    let mut problems = Vec::new();

    match find_cli(CliKind::Obsidian, path_var, runner) {
        Some(bin) => {
            let args = vec![
                "vaults".to_string(),
                "list".to_string(),
                "--json".to_string(),
            ];
            match runner.run(&bin, &args, CLI_TIMEOUT) {
                Ok(out) => match parse_json_cli_output("obsidian vaults list", &out) {
                    Ok(val) => match parse_obsidian_vaults(&val) {
                        Ok(mut items) => destinations.append(&mut items),
                        Err(msg) => problems.push(format_obsidian_list_problem(&msg)),
                    },
                    Err(fail) => problems.push(format_obsidian_list_problem(&fail.message)),
                },
                Err(err) => {
                    let msg = format_cli_run_error("obsidian vaults list", &err);
                    problems.push(format_obsidian_list_problem(&msg));
                }
            }
        }
        None => problems.push(PROBLEM_OBSIDIAN_NOT_FOUND.to_string()),
    }

    match find_cli(CliKind::Notion, path_var, runner) {
        Some(bin) => {
            let args = vec![
                "pages".to_string(),
                "list".to_string(),
                "--json".to_string(),
                "--limit".to_string(),
                "100".to_string(),
            ];
            match runner.run(&bin, &args, CLI_TIMEOUT) {
                Ok(out) => match parse_json_cli_output("notion pages list", &out) {
                    Ok(val) => match parse_notion_pages(&val) {
                        Ok(mut items) => destinations.append(&mut items),
                        Err(msg) => problems.push(format_notion_list_problem(&msg)),
                    },
                    Err(fail) => problems.push(format_notion_list_problem(&fail.message)),
                },
                Err(err) => {
                    let msg = format_cli_run_error("notion pages list", &err);
                    problems.push(format_notion_list_problem(&msg));
                }
            }
        }
        None => problems.push(PROBLEM_NOTION_NOT_FOUND.to_string()),
    }

    (destinations, problems)
}

fn parse_obsidian_vaults(value: &Value) -> Result<Vec<Destination>, String> {
    let arr = if let Some(arr) = value.as_array() {
        arr
    } else if let Some(arr) = value.get("vaults").and_then(Value::as_array) {
        arr
    } else {
        return Err("invalid JSON response".to_string());
    };

    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj.get("exists").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let export = NotesExport::Obsidian {
            vault: id.to_string(),
            vault_name: name.to_string(),
            folder: DEFAULT_OBSIDIAN_FOLDER.to_string(),
        };
        let label = export.label();
        out.push(Destination { export, label });
    }
    Ok(out)
}

fn parse_notion_pages(value: &Value) -> Result<Vec<Destination>, String> {
    let arr = if let Some(arr) = value.get("pages").and_then(Value::as_array) {
        arr
    } else if let Some(arr) = value.as_array() {
        arr
    } else {
        return Err("invalid JSON response".to_string());
    };

    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj
            .get("archived")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled");
        let export = NotesExport::Notion {
            parent: id.to_string(),
            parent_title: title.to_string(),
        };
        let label = export.label();
        out.push(Destination { export, label });
    }
    Ok(out)
}

/// Outcome of attempting to flush pending export content for one note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportOutcome {
    /// Export target is `Off`.
    LocalOnly,
    /// All content is now up to date remotely.
    UpToDate,
    /// Export failed with a sanitized error message (<= 120 chars).
    Failed(String),
    /// Stopped early because the shutdown deadline elapsed before finishing.
    DeadlineReached,
}

/// Flushes all pending export chunks for `record`, calling `on_progress` after every
/// successful remote CLI step so the cursor is persisted immediately (N-X4, N-X7, N-X8).
pub fn flush_pending_export<F>(
    record: &mut NoteRecord,
    utc_offset: UtcOffset,
    runner: &dyn CliRunner,
    path_var: &OsStr,
    deadline: Option<Instant>,
    mut on_progress: F,
) -> ExportOutcome
where
    F: FnMut(&NoteRecord),
{
    record.normalize_export_cursor();

    let target = record.export.target.clone();
    match target {
        NotesExport::Off => ExportOutcome::LocalOnly,
        NotesExport::Obsidian { vault, folder, .. } => {
            if !record.has_pending_export() {
                record.export.last_error = None;
                return ExportOutcome::UpToDate;
            }
            if deadline_exceeded(deadline) {
                return ExportOutcome::DeadlineReached;
            }
            let Some(bin) = find_cli(CliKind::Obsidian, path_var, runner) else {
                let msg = PROBLEM_OBSIDIAN_NOT_FOUND.to_string();
                record.export.last_error = Some(msg.clone());
                return ExportOutcome::Failed(msg);
            };
            flush_obsidian(
                record,
                &bin,
                &vault,
                &folder,
                utc_offset,
                runner,
                deadline,
                &mut on_progress,
            )
        }
        NotesExport::Notion { parent, .. } => {
            if !record.has_pending_export() {
                record.export.last_error = None;
                return ExportOutcome::UpToDate;
            }
            if deadline_exceeded(deadline) {
                return ExportOutcome::DeadlineReached;
            }
            let Some(bin) = find_cli(CliKind::Notion, path_var, runner) else {
                let msg = PROBLEM_NOTION_NOT_FOUND.to_string();
                record.export.last_error = Some(msg.clone());
                return ExportOutcome::Failed(msg);
            };
            flush_notion(
                record,
                &bin,
                &parent,
                utc_offset,
                runner,
                deadline,
                &mut on_progress,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn flush_obsidian<F>(
    record: &mut NoteRecord,
    bin: &Path,
    vault: &str,
    folder: &str,
    utc_offset: UtcOffset,
    runner: &dyn CliRunner,
    deadline: Option<Instant>,
    on_progress: &mut F,
) -> ExportOutcome
where
    F: FnMut(&NoteRecord),
{
    while let Some((chunk, next_blocks, next_items, next_summary_chars)) =
        next_export_chunk(record, utc_offset, Some(OBSIDIAN_MAX_CHUNK_CHARS))
    {
        let Some(timeout) = effective_timeout(deadline) else {
            return ExportOutcome::DeadlineReached;
        };

        if let Some(rel_path) = record.export.remote_handle.clone() {
            let args = vec![
                "notes".to_string(),
                "append".to_string(),
                "--vault".to_string(),
                vault.to_string(),
                "--json".to_string(),
                "--".to_string(),
                rel_path,
                chunk,
            ];
            match runner.run(bin, &args, timeout) {
                Ok(out) => match parse_json_cli_output("obsidian notes append", &out) {
                    Ok(_) => {
                        record.export.exported_blocks = next_blocks;
                        record.export.exported_items_in_block = next_items;
                        record.export.exported_summary_chars = next_summary_chars;
                        record.export.last_error = None;
                        record.normalize_export_cursor();
                        on_progress(record);
                    }
                    Err(fail) => {
                        record.export.last_error = Some(fail.message.clone());
                        return ExportOutcome::Failed(fail.message);
                    }
                },
                Err(err) => {
                    let msg = format_cli_run_error("obsidian notes append", &err);
                    record.export.last_error = Some(msg.clone());
                    return ExportOutcome::Failed(msg);
                }
            }
        } else {
            match obsidian_create_with_collision_retry(
                bin,
                &record.title,
                folder,
                vault,
                &chunk,
                runner,
                deadline,
            ) {
                Ok(rel_path) => {
                    record.export.remote_handle = Some(rel_path);
                    record.export.exported_blocks = next_blocks;
                    record.export.exported_items_in_block = next_items;
                    record.export.exported_summary_chars = next_summary_chars;
                    record.export.last_error = None;
                    record.normalize_export_cursor();
                    on_progress(record);
                }
                Err(CreateError::DeadlineReached) => return ExportOutcome::DeadlineReached,
                Err(CreateError::Failed(msg)) => {
                    record.export.last_error = Some(msg.clone());
                    return ExportOutcome::Failed(msg);
                }
            }
        }
    }

    record.export.last_error = None;
    ExportOutcome::UpToDate
}

enum CreateError {
    DeadlineReached,
    Failed(String),
}

fn obsidian_create_with_collision_retry(
    bin: &Path,
    title: &str,
    folder: &str,
    vault: &str,
    content: &str,
    runner: &dyn CliRunner,
    deadline: Option<Instant>,
) -> Result<String, CreateError> {
    let base_title = filename_safe_title(title);

    for attempt in 1..=MAX_OBSIDIAN_COLLISION_ATTEMPTS {
        let Some(timeout) = effective_timeout(deadline) else {
            return Err(CreateError::DeadlineReached);
        };
        let candidate_title = if attempt == 1 {
            base_title.clone()
        } else {
            format!("{base_title} ({attempt})")
        };

        let mut args = vec![
            "notes".to_string(),
            "create".to_string(),
            "--folder".to_string(),
            folder.to_string(),
            "--vault".to_string(),
            vault.to_string(),
            "--tags".to_string(),
            "rtt".to_string(),
            "--content".to_string(),
            content.to_string(),
            "--json".to_string(),
            "--".to_string(),
            candidate_title.clone(),
        ];
        if folder.is_empty() {
            // Keep `--folder ""` explicit only if non-empty; remove flag when empty.
            args.drain(2..4);
        }

        let output = runner.run(bin, &args, timeout).map_err(|err| {
            CreateError::Failed(format_cli_run_error("obsidian notes create", &err))
        })?;

        match parse_json_cli_output("obsidian notes create", &output) {
            Ok(val) => {
                let rel_path = extract_obsidian_rel_path(&val)
                    .unwrap_or_else(|| fallback_obsidian_rel_path(folder, &candidate_title));
                return Ok(rel_path);
            }
            Err(fail) => {
                if is_name_collision_error(&fail) && attempt < MAX_OBSIDIAN_COLLISION_ATTEMPTS {
                    continue;
                }
                return Err(CreateError::Failed(fail.message));
            }
        }
    }

    Err(CreateError::Failed(
        "could not find a unique note name".to_string(),
    ))
}

fn extract_obsidian_rel_path(val: &Value) -> Option<String> {
    val.get("rel_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            val.get("note")
                .and_then(|n| n.get("rel_path"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(ToOwned::to_owned)
}

fn fallback_obsidian_rel_path(folder: &str, file_title: &str) -> String {
    let trimmed = folder.trim_matches(['/', '\\']);
    if trimmed.is_empty() {
        format!("{file_title}.md")
    } else {
        format!("{trimmed}/{file_title}.md")
    }
}

fn is_name_collision_error(fail: &ParsedCliFailure) -> bool {
    if let Some(code) = &fail.code {
        let lower = code.to_ascii_lowercase();
        if lower.contains("exists") || lower.contains("conflict") || lower.contains("duplicate") {
            return true;
        }
    }
    let msg_lower = fail.message.to_ascii_lowercase();
    msg_lower.contains("already exists")
        || msg_lower.contains("file exists")
        || msg_lower.contains("note exists")
        || msg_lower.contains("duplicate")
}

fn flush_notion<F>(
    record: &mut NoteRecord,
    bin: &Path,
    parent: &str,
    utc_offset: UtcOffset,
    runner: &dyn CliRunner,
    deadline: Option<Instant>,
    on_progress: &mut F,
) -> ExportOutcome
where
    F: FnMut(&NoteRecord),
{
    while let Some((chunk, next_blocks, next_items, next_summary_chars)) =
        next_export_chunk(record, utc_offset, None)
    {
        let Some(timeout) = effective_timeout(deadline) else {
            return ExportOutcome::DeadlineReached;
        };

        let tmp = match TempMarkdownFile::create(&chunk) {
            Ok(t) => t,
            Err(err) => {
                let msg = sanitize_error_message(&err.to_string());
                record.export.last_error = Some(msg.clone());
                return ExportOutcome::Failed(msg);
            }
        };
        let tmp_str = tmp.path().to_string_lossy().into_owned();

        if let Some(handle) = record.export.remote_handle.clone() {
            let args = vec![
                "pages".to_string(),
                "append".to_string(),
                "--file".to_string(),
                tmp_str,
                "--json".to_string(),
                "--".to_string(),
                handle,
            ];
            let res = runner.run(bin, &args, timeout);
            drop(tmp);
            match res {
                Ok(out) => match parse_json_cli_output("notion pages append", &out) {
                    Ok(_) => {
                        record.export.exported_blocks = next_blocks;
                        record.export.exported_items_in_block = next_items;
                        record.export.exported_summary_chars = next_summary_chars;
                        record.export.last_error = None;
                        record.normalize_export_cursor();
                        on_progress(record);
                    }
                    Err(fail) => {
                        record.export.last_error = Some(fail.message.clone());
                        return ExportOutcome::Failed(fail.message);
                    }
                },
                Err(err) => {
                    let msg = format_cli_run_error("notion pages append", &err);
                    record.export.last_error = Some(msg.clone());
                    return ExportOutcome::Failed(msg);
                }
            }
        } else {
            let args = vec![
                "pages".to_string(),
                "create".to_string(),
                "--parent".to_string(),
                parent.to_string(),
                "--title".to_string(),
                record.title.clone(),
                "--file".to_string(),
                tmp_str,
                "--json".to_string(),
            ];
            let res = runner.run(bin, &args, timeout);
            drop(tmp);
            match res {
                Ok(out) => match parse_json_cli_output("notion pages create", &out) {
                    Ok(val) => {
                        let handle =
                            extract_notion_handle(&val).unwrap_or_else(|| record.title.clone());
                        record.export.remote_handle = Some(handle);
                        record.export.exported_blocks = next_blocks;
                        record.export.exported_items_in_block = next_items;
                        record.export.exported_summary_chars = next_summary_chars;
                        record.export.last_error = None;
                        record.normalize_export_cursor();
                        on_progress(record);
                    }
                    Err(fail) => {
                        record.export.last_error = Some(fail.message.clone());
                        return ExportOutcome::Failed(fail.message);
                    }
                },
                Err(err) => {
                    let msg = format_cli_run_error("notion pages create", &err);
                    record.export.last_error = Some(msg.clone());
                    return ExportOutcome::Failed(msg);
                }
            }
        }
    }

    record.export.last_error = None;
    ExportOutcome::UpToDate
}

fn extract_notion_handle(val: &Value) -> Option<String> {
    val.get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            val.get("page")
                .and_then(|p| p.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(ToOwned::to_owned)
}

fn deadline_exceeded(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

fn effective_timeout(deadline: Option<Instant>) -> Option<Duration> {
    match deadline {
        None => Some(CLI_TIMEOUT),
        Some(d) => {
            let now = Instant::now();
            if now >= d {
                None
            } else {
                Some(CLI_TIMEOUT.min(d.saturating_duration_since(now)))
            }
        }
    }
}

/// RAII temporary Markdown file created in the OS temp directory and deleted on drop (N-X8).
struct TempMarkdownFile {
    path: PathBuf,
}

impl TempMarkdownFile {
    fn create(content: &str) -> std::io::Result<Self> {
        let seq = NOTION_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("rtt-notes-{}-{seq}.md", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut file = File::create(&path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempMarkdownFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
