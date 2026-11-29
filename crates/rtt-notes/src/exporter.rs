//! Obsidian and Notion CLI export & destination listing (`notes-plan` N-X7, N-X8, N-X9, N-C6, N-C12).

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rtt_core::{Destination, NotesExport};
use serde_json::Value;
use time::UtcOffset;

use crate::cli::{
    find_cli, format_cli_run_error, is_disallowed_wrapper, parse_json_cli_output,
    sanitize_error_message, CliError, CliKind, CliRunner, ParsedCliFailure, CLI_TIMEOUT,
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

/// Maximum pagination requests for Notion `blocks list` during item mutation (`annot-plan` D-5).
const MAX_NOTION_BLOCK_PAGES: usize = 50;

static NOTION_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Local item mutation action reported in D-5 remote-sync failure notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemMutationAction {
    /// Local item was removed.
    Removed,
    /// Local item was edited.
    Edited,
}

/// Formats the D-5 user notice when a local remove/edit succeeds but the remote copy cannot
/// be updated (`Removed locally. Obsidian copy unchanged: <reason>`, etc.).
#[must_use]
pub fn format_item_mutation_notice(
    action: ItemMutationAction,
    target: &NotesExport,
    err: &str,
) -> String {
    let verb = match action {
        ItemMutationAction::Removed => "Removed",
        ItemMutationAction::Edited => "Edited",
    };
    let dest = match target {
        NotesExport::Obsidian { .. } => "Obsidian",
        NotesExport::Notion { .. } => "Notion",
        NotesExport::Off => "Remote",
    };
    let clean = sanitize_error_message(err);
    format!("{verb} locally. {dest} copy unchanged: {clean}")
}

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
            review_db: None,
            review_db_title: None,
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

/// Worker-local cache of verified external CLI executable paths keyed by `PATH` value.
///
/// Only verified `Some(PathBuf)` results are cached so a newly installed CLI is picked up
/// immediately on the next export attempt. Cached paths are checked with `is_file()` and
/// invalidated if spawning fails.
#[derive(Default)]
pub(crate) struct CliCache {
    obsidian: Option<(OsString, PathBuf)>,
    notion: Option<(OsString, PathBuf)>,
}

impl CliCache {
    fn get(&self, kind: CliKind, path_var: &OsStr) -> Option<PathBuf> {
        let entry = match kind {
            CliKind::Obsidian => self.obsidian.as_ref(),
            CliKind::Notion => self.notion.as_ref(),
        }?;
        if entry.0.as_os_str() == path_var && entry.1.is_file() && !is_disallowed_wrapper(&entry.1)
        {
            Some(entry.1.clone())
        } else {
            None
        }
    }

    fn set(&mut self, kind: CliKind, path_var: &OsStr, bin: PathBuf) {
        let entry = Some((path_var.to_os_string(), bin));
        match kind {
            CliKind::Obsidian => self.obsidian = entry,
            CliKind::Notion => self.notion = entry,
        }
    }

    fn clear(&mut self, kind: CliKind) {
        match kind {
            CliKind::Obsidian => self.obsidian = None,
            CliKind::Notion => self.notion = None,
        }
    }
}

fn resolve_cli(
    kind: CliKind,
    path_var: &OsStr,
    runner: &dyn CliRunner,
    cache: Option<&mut CliCache>,
) -> Option<PathBuf> {
    if let Some(cache) = cache {
        if let Some(bin) = cache.get(kind, path_var) {
            return Some(bin);
        }
        cache.clear(kind);
        let found = find_cli(kind, path_var, runner)?;
        cache.set(kind, path_var, found.clone());
        return Some(found);
    }
    find_cli(kind, path_var, runner)
}

pub(crate) struct ExportRunCtx<'a> {
    pub(crate) bin: &'a Path,
    pub(crate) utc_offset: UtcOffset,
    pub(crate) runner: &'a dyn CliRunner,
    pub(crate) deadline: Option<Instant>,
    pub(crate) spawn_failed: &'a mut bool,
}

#[derive(Clone, Copy)]
pub(crate) struct ObsidianTarget<'a> {
    pub(crate) vault: &'a str,
    pub(crate) folder: &'a str,
}

pub(crate) fn flush_pending_export_with_cache<F>(
    record: &mut NoteRecord,
    utc_offset: UtcOffset,
    runner: &dyn CliRunner,
    path_var: &OsStr,
    deadline: Option<Instant>,
    mut cli_cache: Option<&mut CliCache>,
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
            let Some(bin) = resolve_cli(
                CliKind::Obsidian,
                path_var,
                runner,
                cli_cache.as_deref_mut(),
            ) else {
                let msg = PROBLEM_OBSIDIAN_NOT_FOUND.to_string();
                record.export.last_error = Some(msg.clone());
                return ExportOutcome::Failed(msg);
            };
            let mut spawn_failed = false;
            let mut ctx = ExportRunCtx {
                bin: &bin,
                utc_offset,
                runner,
                deadline,
                spawn_failed: &mut spawn_failed,
            };
            let outcome = flush_obsidian(
                record,
                ObsidianTarget {
                    vault: &vault,
                    folder: &folder,
                },
                &mut ctx,
                &mut on_progress,
            );
            if spawn_failed {
                if let Some(cache) = cli_cache {
                    cache.clear(CliKind::Obsidian);
                }
            }
            outcome
        }
        NotesExport::Notion { parent, .. } => {
            if !record.has_pending_export() {
                record.export.last_error = None;
                return ExportOutcome::UpToDate;
            }
            if deadline_exceeded(deadline) {
                return ExportOutcome::DeadlineReached;
            }
            let Some(bin) =
                resolve_cli(CliKind::Notion, path_var, runner, cli_cache.as_deref_mut())
            else {
                let msg = PROBLEM_NOTION_NOT_FOUND.to_string();
                record.export.last_error = Some(msg.clone());
                return ExportOutcome::Failed(msg);
            };
            let mut spawn_failed = false;
            let mut ctx = ExportRunCtx {
                bin: &bin,
                utc_offset,
                runner,
                deadline,
                spawn_failed: &mut spawn_failed,
            };
            let outcome = flush_notion(record, &parent, &mut ctx, &mut on_progress);
            if spawn_failed {
                if let Some(cache) = cli_cache {
                    cache.clear(CliKind::Notion);
                }
            }
            outcome
        }
    }
}

fn flush_obsidian<F>(
    record: &mut NoteRecord,
    target: ObsidianTarget<'_>,
    ctx: &mut ExportRunCtx<'_>,
    on_progress: &mut F,
) -> ExportOutcome
where
    F: FnMut(&NoteRecord),
{
    while let Some((chunk, next_blocks, next_items, next_summary_chars)) =
        next_export_chunk(record, ctx.utc_offset, Some(OBSIDIAN_MAX_CHUNK_CHARS))
    {
        let Some(timeout) = effective_timeout(ctx.deadline) else {
            return ExportOutcome::DeadlineReached;
        };

        if let Some(rel_path) = record.export.remote_handle.clone() {
            let args = vec![
                "notes".to_string(),
                "append".to_string(),
                "--vault".to_string(),
                target.vault.to_string(),
                "--json".to_string(),
                "--".to_string(),
                rel_path,
                chunk,
            ];
            match ctx.runner.run(ctx.bin, &args, timeout) {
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
                    if matches!(err, CliError::Spawn(_)) {
                        *ctx.spawn_failed = true;
                    }
                    let msg = format_cli_run_error("obsidian notes append", &err);
                    record.export.last_error = Some(msg.clone());
                    return ExportOutcome::Failed(msg);
                }
            }
        } else {
            match obsidian_create_with_collision_retry(&record.title, &chunk, target, ctx) {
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
    title: &str,
    content: &str,
    target: ObsidianTarget<'_>,
    ctx: &mut ExportRunCtx<'_>,
) -> Result<String, CreateError> {
    let base_title = filename_safe_title(title);

    for attempt in 1..=MAX_OBSIDIAN_COLLISION_ATTEMPTS {
        let Some(timeout) = effective_timeout(ctx.deadline) else {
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
            target.folder.to_string(),
            "--vault".to_string(),
            target.vault.to_string(),
            "--tags".to_string(),
            "rtt".to_string(),
            "--content".to_string(),
            content.to_string(),
            "--json".to_string(),
            "--".to_string(),
            candidate_title.clone(),
        ];
        if target.folder.is_empty() {
            // Keep `--folder ""` explicit only if non-empty; remove flag when empty.
            args.drain(2..4);
        }

        let output = ctx.runner.run(ctx.bin, &args, timeout).map_err(|err| {
            if matches!(err, CliError::Spawn(_)) {
                *ctx.spawn_failed = true;
            }
            CreateError::Failed(format_cli_run_error("obsidian notes create", &err))
        })?;

        match parse_json_cli_output("obsidian notes create", &output) {
            Ok(val) => {
                let rel_path = extract_obsidian_rel_path(&val)
                    .unwrap_or_else(|| fallback_obsidian_rel_path(target.folder, &candidate_title));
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

pub(crate) fn extract_obsidian_rel_path(val: &Value) -> Option<String> {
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

pub(crate) fn fallback_obsidian_rel_path(folder: &str, file_title: &str) -> String {
    let trimmed = folder.trim_matches(['/', '\\']);
    if trimmed.is_empty() {
        format!("{file_title}.md")
    } else {
        format!("{trimmed}/{file_title}.md")
    }
}

pub(crate) fn is_name_collision_error(fail: &ParsedCliFailure) -> bool {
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
    parent: &str,
    ctx: &mut ExportRunCtx<'_>,
    on_progress: &mut F,
) -> ExportOutcome
where
    F: FnMut(&NoteRecord),
{
    while let Some((chunk, next_blocks, next_items, next_summary_chars)) =
        next_export_chunk(record, ctx.utc_offset, None)
    {
        let Some(timeout) = effective_timeout(ctx.deadline) else {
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
            let res = ctx.runner.run(ctx.bin, &args, timeout);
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
                    if matches!(err, CliError::Spawn(_)) {
                        *ctx.spawn_failed = true;
                    }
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
            let res = ctx.runner.run(ctx.bin, &args, timeout);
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
                    if matches!(err, CliError::Spawn(_)) {
                        *ctx.spawn_failed = true;
                    }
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

pub(crate) fn extract_notion_handle(val: &Value) -> Option<String> {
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

/// Payload describing how to mirror an already-exported keynote mutation remotely (`annot-plan` D-5).
#[derive(Debug, Clone)]
pub(crate) enum RemoteMutationKind {
    Remove {
        old_line: String,
        old_content: String,
    },
    Edit {
        old_line: String,
        new_line: String,
        old_content: String,
        new_content: String,
    },
}

impl RemoteMutationKind {
    pub(crate) fn action(&self) -> ItemMutationAction {
        match self {
            Self::Remove { .. } => ItemMutationAction::Removed,
            Self::Edit { .. } => ItemMutationAction::Edited,
        }
    }

    fn old_line(&self) -> &str {
        match self {
            Self::Remove { old_line, .. } | Self::Edit { old_line, .. } => old_line,
        }
    }

    fn old_content(&self) -> &str {
        match self {
            Self::Remove { old_content, .. } | Self::Edit { old_content, .. } => old_content,
        }
    }
}

/// Remote destination and mutation details for [`sync_remote_item_mutation`].
#[derive(Debug, Clone)]
pub(crate) struct RemoteItemMutation {
    pub(crate) target: NotesExport,
    pub(crate) remote_handle: Option<String>,
    pub(crate) kind: RemoteMutationKind,
}

struct RemoteExecCtx<'a> {
    bin: &'a Path,
    runner: &'a dyn CliRunner,
    deadline: Option<Instant>,
    spawn_failed: &'a mut bool,
}

/// Mirrors a local remove or edit to an already-exported Obsidian or Notion note (`annot-plan` D-5).
///
/// Returns `Ok(())` when the target is `Off`, no remote document has been created yet, or the
/// remote CLI update succeeds. Returns `Err(reason)` with a sanitized error message on failure.
pub(crate) fn sync_remote_item_mutation(
    mutation: &RemoteItemMutation,
    runner: &dyn CliRunner,
    path_var: &OsStr,
    deadline: Option<Instant>,
    mut cli_cache: Option<&mut CliCache>,
) -> Result<(), String> {
    let Some(handle) = mutation.remote_handle.as_deref().filter(|h| !h.is_empty()) else {
        return Ok(());
    };

    match &mutation.target {
        NotesExport::Off => Ok(()),
        NotesExport::Obsidian { vault, .. } => {
            let Some(bin) = resolve_cli(
                CliKind::Obsidian,
                path_var,
                runner,
                cli_cache.as_deref_mut(),
            ) else {
                return Err(PROBLEM_OBSIDIAN_NOT_FOUND.to_string());
            };
            let mut spawn_failed = false;
            let mut ctx = RemoteExecCtx {
                bin: &bin,
                runner,
                deadline,
                spawn_failed: &mut spawn_failed,
            };
            let res = mutate_obsidian_item(vault, handle, &mutation.kind, &mut ctx);
            if spawn_failed {
                if let Some(cache) = cli_cache {
                    cache.clear(CliKind::Obsidian);
                }
            }
            res
        }
        NotesExport::Notion { .. } => {
            let Some(bin) =
                resolve_cli(CliKind::Notion, path_var, runner, cli_cache.as_deref_mut())
            else {
                return Err(PROBLEM_NOTION_NOT_FOUND.to_string());
            };
            let mut spawn_failed = false;
            let mut ctx = RemoteExecCtx {
                bin: &bin,
                runner,
                deadline,
                spawn_failed: &mut spawn_failed,
            };
            let res = mutate_notion_item(handle, &mutation.kind, &mut ctx);
            if spawn_failed {
                if let Some(cache) = cli_cache {
                    cache.clear(CliKind::Notion);
                }
            }
            res
        }
    }
}

fn mutate_obsidian_item(
    vault: &str,
    rel_path: &str,
    kind: &RemoteMutationKind,
    ctx: &mut RemoteExecCtx<'_>,
) -> Result<(), String> {
    let Some(timeout) = effective_timeout(ctx.deadline) else {
        return Err("timed out".to_string());
    };
    let (find, replace) = match kind {
        RemoteMutationKind::Remove { old_line, .. } => (old_line.as_str(), ""),
        RemoteMutationKind::Edit {
            old_line, new_line, ..
        } => (old_line.as_str(), new_line.as_str()),
    };

    let args = vec![
        "notes".to_string(),
        "replace".to_string(),
        "--vault".to_string(),
        vault.to_string(),
        "--json".to_string(),
        "--find".to_string(),
        find.to_string(),
        "--replace".to_string(),
        replace.to_string(),
        "--".to_string(),
        rel_path.to_string(),
    ];

    let output = ctx.runner.run(ctx.bin, &args, timeout).map_err(|err| {
        if matches!(err, CliError::Spawn(_)) {
            *ctx.spawn_failed = true;
        }
        format_cli_run_error("obsidian notes replace", &err)
    })?;
    parse_json_cli_output("obsidian notes replace", &output)
        .map(|_| ())
        .map_err(|fail| fail.message)
}

fn mutate_notion_item(
    page_id: &str,
    kind: &RemoteMutationKind,
    ctx: &mut RemoteExecCtx<'_>,
) -> Result<(), String> {
    let block_id =
        find_unique_notion_list_block(page_id, kind.old_line(), kind.old_content(), ctx)?;

    let Some(timeout) = effective_timeout(ctx.deadline) else {
        return Err("timed out".to_string());
    };

    let (cmd_label, args) = match kind {
        RemoteMutationKind::Remove { .. } => (
            "notion blocks delete",
            vec![
                "blocks".to_string(),
                "delete".to_string(),
                "--json".to_string(),
                "--".to_string(),
                block_id,
            ],
        ),
        RemoteMutationKind::Edit { new_content, .. } => (
            "notion blocks edit",
            vec![
                "blocks".to_string(),
                "edit".to_string(),
                "--json".to_string(),
                "--text".to_string(),
                new_content.clone(),
                "--".to_string(),
                block_id,
            ],
        ),
    };

    let output = ctx.runner.run(ctx.bin, &args, timeout).map_err(|err| {
        if matches!(err, CliError::Spawn(_)) {
            *ctx.spawn_failed = true;
        }
        format_cli_run_error(cmd_label, &err)
    })?;
    parse_json_cli_output(cmd_label, &output)
        .map(|_| ())
        .map_err(|fail| fail.message)
}

fn find_unique_notion_list_block(
    page_id: &str,
    old_line: &str,
    old_content: &str,
    ctx: &mut RemoteExecCtx<'_>,
) -> Result<String, String> {
    let mut matches = Vec::new();
    let mut cursor: Option<String> = None;

    for _ in 0..MAX_NOTION_BLOCK_PAGES {
        let Some(timeout) = effective_timeout(ctx.deadline) else {
            return Err("timed out".to_string());
        };
        let mut args = vec![
            "blocks".to_string(),
            "list".to_string(),
            "--json".to_string(),
            "--limit".to_string(),
            "100".to_string(),
        ];
        if let Some(ref cur) = cursor {
            args.push("--cursor".to_string());
            args.push(cur.clone());
        }
        args.push("--".to_string());
        args.push(page_id.to_string());

        let output = ctx.runner.run(ctx.bin, &args, timeout).map_err(|err| {
            if matches!(err, CliError::Spawn(_)) {
                *ctx.spawn_failed = true;
            }
            format_cli_run_error("notion blocks list", &err)
        })?;
        let val =
            parse_json_cli_output("notion blocks list", &output).map_err(|fail| fail.message)?;

        collect_matching_notion_blocks(&val, old_line, old_content, &mut matches)?;
        if matches.len() > 1 {
            return Err("multiple matching items found".to_string());
        }

        let has_more = val
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let next_cursor = val
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if has_more {
            if let Some(next) = next_cursor {
                if cursor.as_deref() != Some(next.as_str()) {
                    cursor = Some(next);
                    continue;
                }
            }
        }
        break;
    }

    match matches.len() {
        0 => Err("matching item not found".to_string()),
        1 => Ok(matches.remove(0)),
        _ => Err("multiple matching items found".to_string()),
    }
}

fn collect_matching_notion_blocks(
    value: &Value,
    old_line: &str,
    old_content: &str,
    matches: &mut Vec<String>,
) -> Result<(), String> {
    let arr = value
        .get("blocks")
        .and_then(Value::as_array)
        .or_else(|| value.get("results").and_then(Value::as_array))
        .or_else(|| value.as_array())
        .ok_or_else(|| "invalid JSON response".to_string())?;

    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj
            .get("archived")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || obj
                .get("in_trash")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        if let Some(block_type) = obj.get("type").and_then(Value::as_str) {
            if !is_notion_list_block_type(block_type) {
                continue;
            }
        }
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(text) = extract_notion_block_text(obj) else {
            continue;
        };
        let normalized = text.trim();
        if normalized == old_content || normalized == old_line {
            matches.push(id.to_string());
        }
    }
    Ok(())
}

fn is_notion_list_block_type(block_type: &str) -> bool {
    matches!(
        block_type,
        "bulleted_list_item" | "numbered_list_item" | "list_item"
    )
}

fn extract_notion_block_text(obj: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ["text", "content", "plain_text"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            return Some(s.to_string());
        }
    }
    if let Some(text) = obj.get("rich_text").and_then(extract_rich_text_array) {
        return Some(text);
    }
    if let Some(block_type) = obj.get("type").and_then(Value::as_str) {
        if let Some(inner) = obj.get(block_type).and_then(Value::as_object) {
            if let Some(text) = inner.get("rich_text").and_then(extract_rich_text_array) {
                return Some(text);
            }
            if let Some(s) = inner.get("text").and_then(Value::as_str) {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn extract_rich_text_array(val: &Value) -> Option<String> {
    let arr = val.as_array()?;
    let mut out = String::new();
    for span in arr {
        if let Some(plain) = span.get("plain_text").and_then(Value::as_str) {
            out.push_str(plain);
        } else if let Some(content) = span
            .get("text")
            .and_then(|t| t.get("content"))
            .and_then(Value::as_str)
        {
            out.push_str(content);
        }
    }
    Some(out)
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
pub(crate) struct TempMarkdownFile {
    path: PathBuf,
}

impl TempMarkdownFile {
    pub(crate) fn create(content: &str) -> std::io::Result<Self> {
        let seq = NOTION_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("rtt-notes-{}-{seq}.md", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut file = File::create(&path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        Ok(Self { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempMarkdownFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::CliOutput;
    use crate::format::{NoteBlock, NoteExportRecord};
    use rtt_core::{Keynote, NoteId, Timestamp};
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::sync::Mutex;

    struct ScriptedRunner {
        calls: Mutex<Vec<Vec<String>>>,
        responses: Mutex<VecDeque<Result<CliOutput, CliError>>>,
    }

    impl ScriptedRunner {
        fn new(responses: Vec<Result<CliOutput, CliError>>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                responses: Mutex::new(responses.into()),
            }
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("lock").clone()
        }
    }

    impl CliRunner for ScriptedRunner {
        fn run(
            &self,
            _bin: &Path,
            args: &[String],
            _timeout: Duration,
        ) -> Result<CliOutput, CliError> {
            self.calls.lock().expect("lock").push(args.to_vec());
            self.responses
                .lock()
                .expect("lock")
                .pop_front()
                .expect("scripted response")
        }
    }

    fn ok_json(stdout: &str) -> Result<CliOutput, CliError> {
        Ok(CliOutput {
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn spawn_err() -> Result<CliOutput, CliError> {
        Err(CliError::Spawn(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "missing",
        )))
    }

    fn sample_record(target: NotesExport) -> NoteRecord {
        let ts = Timestamp::from_millis(1_700_000_000_000);
        NoteRecord {
            id: NoteId("20261129-120000".to_string()),
            title: "RTT 2026-11-29 12:00".to_string(),
            started_at: ts,
            ended: false,
            blocks: vec![NoteBlock::Keynotes {
                items: vec![Keynote {
                    at: ts,
                    text: "Point A".to_string(),
                    kind: rtt_core::KeynoteKind::Auto,
                }],
            }],
            export: NoteExportRecord::new(target),
        }
    }

    fn utc() -> UtcOffset {
        UtcOffset::UTC
    }

    #[test]
    fn pin_obsidian_empty_folder_omits_folder_flag_and_append_args_exact() {
        let runner = ScriptedRunner::new(vec![
            ok_json(r#"{"ok":true,"rel_path":"RTT 2026-11-29 12-00.md"}"#),
            ok_json(r#"{"ok":true}"#),
        ]);
        let mut record = sample_record(NotesExport::Obsidian {
            vault: "MyVault".to_string(),
            vault_name: "MyVault".to_string(),
            folder: String::new(),
        });
        let bin = PathBuf::from("bitefoundry-obsidian");
        let mut spawn_failed = false;
        let mut progress_count = 0usize;

        let mut ctx = ExportRunCtx {
            bin: &bin,
            utc_offset: utc(),
            runner: &runner,
            deadline: None,
            spawn_failed: &mut spawn_failed,
        };
        let target = ObsidianTarget {
            vault: "MyVault",
            folder: "",
        };

        let out = flush_obsidian(&mut record, target, &mut ctx, &mut |_| progress_count += 1);
        assert_eq!(out, ExportOutcome::UpToDate);
        assert!(!*ctx.spawn_failed);
        assert_eq!(progress_count, 1);

        // Add a second keynote block so append runs.
        record.blocks.push(NoteBlock::Keynotes {
            items: vec![Keynote {
                at: Timestamp::from_millis(1_700_000_060_000),
                text: "Point B".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            }],
        });
        let out = flush_obsidian(&mut record, target, &mut ctx, &mut |_| progress_count += 1);
        assert_eq!(out, ExportOutcome::UpToDate);
        assert_eq!(progress_count, 2);

        let calls = runner.calls();
        assert_eq!(calls.len(), 2);
        // Empty folder must omit `--folder` and keep exact arg order.
        assert_eq!(calls[0][0], "notes");
        assert_eq!(calls[0][1], "create");
        assert_eq!(calls[0][2], "--vault");
        assert_eq!(calls[0][3], "MyVault");
        assert_eq!(calls[0][4], "--tags");
        assert_eq!(calls[0][5], "rtt");
        assert_eq!(calls[0][6], "--content");
        assert_eq!(calls[0][8], "--json");
        assert_eq!(calls[0][9], "--");
        assert_eq!(calls[0][10], "RTT 2026-11-29 1200");

        // Append exact arg order.
        assert_eq!(calls[1][0], "notes");
        assert_eq!(calls[1][1], "append");
        assert_eq!(calls[1][2], "--vault");
        assert_eq!(calls[1][3], "MyVault");
        assert_eq!(calls[1][4], "--json");
        assert_eq!(calls[1][5], "--");
        assert_eq!(calls[1][6], "RTT 2026-11-29 12-00.md");
    }

    #[test]
    fn pin_spawn_error_clears_cli_cache_for_obsidian_and_notion() {
        let path_var = OsString::from("C:\\fake");
        let obs_bin = PathBuf::from("C:\\fake\\obsidian.cmd");
        let notion_bin = PathBuf::from("C:\\fake\\notion.cmd");

        // Obsidian spawn failure clears cache.
        let mut cache = CliCache::default();
        cache.set(CliKind::Obsidian, &path_var, obs_bin);
        let runner = ScriptedRunner::new(vec![spawn_err()]);
        let mut rec = sample_record(NotesExport::Obsidian {
            vault: "V".to_string(),
            vault_name: "V".to_string(),
            folder: "RTT".to_string(),
        });
        let out = flush_pending_export_with_cache(
            &mut rec,
            utc(),
            &runner,
            &path_var,
            None,
            Some(&mut cache),
            |_| {},
        );
        assert!(matches!(out, ExportOutcome::Failed(_)));
        assert!(cache.get(CliKind::Obsidian, &path_var).is_none());

        // Notion spawn failure clears cache.
        cache.set(CliKind::Notion, &path_var, notion_bin);
        let runner = ScriptedRunner::new(vec![spawn_err()]);
        let mut rec = sample_record(NotesExport::Notion {
            parent: "parent-1".to_string(),
            parent_title: "Notes".to_string(),
            review_db: None,
            review_db_title: None,
        });
        let out = flush_pending_export_with_cache(
            &mut rec,
            utc(),
            &runner,
            &path_var,
            None,
            Some(&mut cache),
            |_| {},
        );
        assert!(matches!(out, ExportOutcome::Failed(_)));
        assert!(cache.get(CliKind::Notion, &path_var).is_none());
    }
}

#[cfg(test)]
mod pin_tests;
