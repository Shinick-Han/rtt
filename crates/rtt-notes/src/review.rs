//! Meeting brief review workflow implementation (`review-plan` sections 3.1-3.3, 4.2, 5.3).
//!
//! Handles brief Markdown rendering (R-5), atomic `reviews.json` persistence and lockfile
//! coordination (R-S3), Obsidian and Notion proposal/sync lifecycles (R-6..R-16), and
//! Notion review database discovery (`ReviewDbLister`, R-19).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rtt_core::{
    BriefOutput, NoteId, NotesExport, ReviewDatabase, ReviewState, ReviewStatus,
    SharedNotesSettings, Timestamp, UiSink, UiUpdate,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::cli::{
    find_cli, format_cli_run_error, parse_json_cli_output, sanitize_error_message, CliError,
    CliKind, CliOutput, CliRunner, ParsedCliFailure, SystemCliRunner, CLI_TIMEOUT,
};
use crate::exporter::{
    extract_notion_handle, extract_obsidian_rel_path, fallback_obsidian_rel_path,
    is_name_collision_error, TempMarkdownFile, DEFAULT_OBSIDIAN_FOLDER, PROBLEM_NOTION_NOT_FOUND,
    PROBLEM_OBSIDIAN_NOT_FOUND,
};
use crate::format::filename_safe_title;
use crate::storage::{
    load_note_from_path, note_json_path, notes_dir, safe_note_stem, write_atomic, NotesStorageError,
};

/// File name of the persisted proposal index under `<data_dir>/notes/`.
pub const REVIEWS_FILE_NAME: &str = "reviews.json";

/// Lock file name held while syncing pending proposals (`review-plan` R-S3).
pub const REVIEWS_LOCK_FILE_NAME: &str = "reviews.json.lock";

/// Age after which an abandoned `reviews.json.lock` is treated as stale and reclaimed (R-S3: 10 min).
pub const STALE_LOCK_AGE: Duration = Duration::from_secs(10 * 60);

/// Maximum title-collision retries for Obsidian create/move and Notion re-propose.
const MAX_COLLISION_ATTEMPTS: usize = 20;

/// Storage backend for a proposed meeting brief (`review-plan` 4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProposalBackend {
    /// Saved locally only (`<data_dir>/notes/<id>.brief.md`, R-8).
    Local,
    /// Uploaded into an Obsidian vault review folder (R-6).
    Obsidian {
        /// CLI vault identifier.
        vault: String,
        /// Vault-relative path to the review file (e.g. `RTT/Review/Title — Brief.md`).
        path: String,
    },
    /// Created as a row in a Notion review database (R-7).
    Notion {
        /// Notion review database identifier.
        db: String,
        /// Created Notion database row / page identifier.
        row: String,
    },
}

/// Lifecycle status of a tracked meeting brief proposal (`review-plan` 4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum ProposalStatus {
    /// Awaiting human review in the review destination.
    Pending,
    /// Approved and partially merged (Notion page created; row status update remaining, R-12).
    Merging {
        /// Notion page identifier created during merge, if page creation already succeeded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created_page: Option<String>,
    },
    /// Approved and merged into its final destination.
    Merged,
    /// Rejected by the reviewer.
    Rejected,
    /// Review document was removed or moved manually outside RTT (R-14).
    Gone,
    /// Last proposal or sync attempt failed with a sanitized message (R-15).
    Failed {
        /// Short sanitized failure explanation.
        message: String,
    },
}

/// One tracked meeting brief proposal persisted in `reviews.json` (`review-plan` 4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    /// Source note identifier.
    pub note_id: NoteId,
    /// Human-readable note title.
    pub title: String,
    /// UTC timestamp when the brief was created.
    pub created: Timestamp,
    /// Target backend where the proposal lives.
    pub backend: ProposalBackend,
    /// Current proposal lifecycle status.
    pub status: ProposalStatus,
}

impl Proposal {
    fn is_actionable(&self) -> bool {
        !matches!(self.backend, ProposalBackend::Local)
            && matches!(
                self.status,
                ProposalStatus::Pending | ProposalStatus::Merging { .. }
            )
    }

    fn matches_identity(&self, other: &Self) -> bool {
        self.note_id == other.note_id
            && self.created == other.created
            && self.backend == other.backend
    }
}

/// Detailed result of one [`ReviewQueue::sync_detailed`] pass (R-10..R-16, RV-12).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Per-note review state updates to push to the UI.
    pub changes: Vec<(NoteId, ReviewState)>,
    /// Formatted RV-12 lines for `rtt --merge-reviews` (excluding the trailing `pending {n}` line).
    pub lines: Vec<String>,
    /// Number of proposals still pending (or partially merging) after this pass.
    pub pending: usize,
    /// Number of proposals that encountered an error during this pass.
    pub failed: usize,
    /// `true` when this pass was skipped because another process holds `reviews.json.lock`.
    pub skipped_locked: bool,
}

/// RAII guard for `<data_dir>/notes/reviews.json.lock` (R-S3).
#[derive(Debug)]
pub struct ReviewLockGuard {
    path: PathBuf,
}

impl ReviewLockGuard {
    /// Returns the filesystem path of the held lock file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ReviewLockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Returns the local brief Markdown path `<data_dir>/notes/<id>.brief.md` (R-8).
#[must_use]
pub fn note_brief_md_path(data_dir: &Path, id: &NoteId) -> PathBuf {
    notes_dir(data_dir).join(format!("{}.brief.md", safe_note_stem(id)))
}

/// Persisted list of proposals at `<data_dir>/notes/reviews.json` (atomic write, R-S3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewStore {
    data_dir: PathBuf,
}

impl ReviewStore {
    /// Creates a store targeting `<data_dir>/notes/reviews.json`.
    #[must_use]
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// Returns the base RTT data directory passed to [`ReviewStore::new`].
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Returns `<data_dir>/notes/reviews.json`.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        notes_dir(&self.data_dir).join(REVIEWS_FILE_NAME)
    }

    /// Returns `<data_dir>/notes/reviews.json.lock`.
    #[must_use]
    pub fn lock_path(&self) -> PathBuf {
        notes_dir(&self.data_dir).join(REVIEWS_LOCK_FILE_NAME)
    }

    /// Loads tracked proposals from `<data_dir>/notes/reviews.json`.
    ///
    /// Returns an empty list if the file does not exist yet.
    pub fn load(&self) -> Result<Vec<Proposal>, NotesStorageError> {
        let path = self.path();
        match fs::read_to_string(&path) {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(Vec::new());
                }
                Ok(serde_json::from_str(&raw)?)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(source) => Err(NotesStorageError::Io { path, source }),
        }
    }

    /// Atomically saves tracked proposals to `<data_dir>/notes/reviews.json` (R-S3).
    pub fn save(&self, proposals: &[Proposal]) -> Result<(), NotesStorageError> {
        let mut json = serde_json::to_string_pretty(proposals)?;
        json.push('\n');
        write_atomic(&self.path(), json.as_bytes())
    }

    /// Attempts to acquire `<data_dir>/notes/reviews.json.lock` for one sync pass (R-S3).
    ///
    /// Returns `Ok(None)` if another process currently holds a non-stale lock (<= 10 min).
    /// Stale lock files older than [`STALE_LOCK_AGE`] are removed and re-acquired once.
    pub fn try_lock(&self) -> Result<Option<ReviewLockGuard>, NotesStorageError> {
        let lock_path = self.lock_path();
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent).map_err(|source| NotesStorageError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        for attempt in 0..2 {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "pid={}", std::process::id());
                    let _ = file.flush();
                    return Ok(Some(ReviewLockGuard { path: lock_path }));
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    if attempt == 0 && is_stale_lock(&lock_path, STALE_LOCK_AGE) {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    return Ok(None);
                }
                Err(source) => {
                    return Err(NotesStorageError::Io {
                        path: lock_path,
                        source,
                    });
                }
            }
        }

        Ok(None)
    }

    fn update_proposal_status(
        &self,
        target: &Proposal,
        new_status: ProposalStatus,
    ) -> Result<(), NotesStorageError> {
        let mut proposals = self.load()?;
        if let Some(existing) = proposals.iter_mut().find(|p| p.matches_identity(target)) {
            existing.status = new_status;
        } else {
            let mut updated = target.clone();
            updated.status = new_status;
            proposals.push(updated);
        }
        self.save(&proposals)
    }
}

fn is_stale_lock(lock_path: &Path, max_age: Duration) -> bool {
    let Ok(meta) = fs::metadata(lock_path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or(Duration::ZERO);
    age > max_age
}

/// Validates and normalizes an Obsidian vault-relative path (`review-plan` R-S4).
///
/// Rejects empty paths, absolute paths, drive prefixes, control characters, `.` and `..`.
pub fn validate_obsidian_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty Obsidian path".to_string());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("control character in Obsidian path".to_string());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err("absolute Obsidian path is not allowed".to_string());
    }

    // Reject Windows drive-letter prefixes such as `C:...` even on non-Windows hosts.
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err("drive-prefixed Obsidian path is not allowed".to_string());
    }
    if Path::new(trimmed).is_absolute() {
        return Err("absolute Obsidian path is not allowed".to_string());
    }

    let mut segments = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err("invalid segment in Obsidian path".to_string());
        }
        segments.push(seg);
    }

    if segments.is_empty() {
        return Err("empty Obsidian path".to_string());
    }

    let normalized = segments.join("/");
    for comp in Path::new(&normalized).components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err("non-relative Obsidian path is not allowed".to_string());
        }
    }

    Ok(normalized)
}

/// Bundled brief payload passed to internal `propose_*` helpers.
pub(crate) struct BriefProposalInput<'a> {
    pub(crate) id: &'a NoteId,
    pub(crate) title: &'a str,
    pub(crate) at: Timestamp,
    pub(crate) brief: &'a BriefOutput,
}

/// Notion review destination parameters for [`ReviewQueue::propose_notion`].
pub(crate) struct NotionReviewTarget<'a> {
    pub(crate) parent_title: &'a str,
    pub(crate) review_db: Option<&'a str>,
    pub(crate) review_db_title: Option<&'a str>,
}

/// Obsidian source/destination parameters for [`ReviewQueue::move_obsidian_proposal_with_retry`].
pub(crate) struct ObsidianMoveTarget<'a> {
    pub(crate) vault: &'a str,
    pub(crate) clean_src: &'a str,
    pub(crate) clean_decisions: &'a str,
    pub(crate) file_stem: &'a str,
}

enum CliJsonError {
    Run(String),
    Parse(ParsedCliFailure),
}

fn numbered_title(base: &str, attempt: usize) -> String {
    if attempt == 1 {
        base.to_string()
    } else {
        format!("{base} ({attempt})")
    }
}

/// Blocking review workflow coordinator running external CLIs (`review-plan` 4.2).
///
/// Call off the UI thread.
pub struct ReviewQueue {
    runner: Arc<dyn CliRunner>,
    store: ReviewStore,
    settings: SharedNotesSettings,
    path_override: Option<OsString>,
}

impl fmt::Debug for ReviewQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReviewQueue")
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

impl ReviewQueue {
    /// Creates a [`ReviewQueue`] backed by [`SystemCliRunner`] and the process `PATH`.
    #[must_use]
    pub fn new(store: ReviewStore, settings: SharedNotesSettings) -> Self {
        Self::with_runner(Arc::new(SystemCliRunner), store, settings, None)
    }

    /// Creates a [`ReviewQueue`] with an injected [`CliRunner`] and optional `PATH` override
    /// for deterministic offline testing (R-T1).
    #[must_use]
    pub fn with_runner(
        runner: Arc<dyn CliRunner>,
        store: ReviewStore,
        settings: SharedNotesSettings,
        path_override: Option<OsString>,
    ) -> Self {
        Self {
            runner,
            store,
            settings,
            path_override,
        }
    }

    /// Returns the injected [`CliRunner`].
    #[must_use]
    pub fn runner(&self) -> &dyn CliRunner {
        self.runner.as_ref()
    }

    /// Returns the underlying [`ReviewStore`].
    #[must_use]
    pub fn store(&self) -> &ReviewStore {
        &self.store
    }

    /// Returns the shared hot-swappable [`SharedNotesSettings`].
    #[must_use]
    pub fn settings(&self) -> &SharedNotesSettings {
        &self.settings
    }

    /// Returns the optional `PATH` override used for CLI discovery in tests.
    #[must_use]
    pub fn path_override(&self) -> Option<&OsStr> {
        self.path_override.as_deref()
    }

    fn effective_path_var(&self) -> OsString {
        self.path_override
            .clone()
            .unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default())
    }

    /// Writes `<data_dir>/notes/<id>.brief.md` atomically without invoking any external CLI (R-8).
    pub fn save_local_brief(
        &self,
        id: &NoteId,
        title: &str,
        at: Timestamp,
        brief: &BriefOutput,
    ) -> Result<(), NotesStorageError> {
        let export = self.settings.snapshot().export;
        let (merge_target, source_link) = match &export {
            NotesExport::Off => ("local notes".to_string(), None),
            NotesExport::Obsidian { folder, .. } => {
                let decisions = obsidian_decisions_folder(folder)
                    .unwrap_or_else(|_| format!("{DEFAULT_OBSIDIAN_FOLDER}/Decisions"));
                let link = self.resolve_obsidian_source_link(id, title);
                (decisions, Some(link))
            }
            NotesExport::Notion { parent_title, .. } => (parent_title.clone(), None),
        };
        let md = render_brief_markdown(title, id, at, brief, &merge_target, source_link.as_deref());
        write_atomic(
            &note_brief_md_path(self.store.data_dir(), id),
            md.as_bytes(),
        )
    }

    /// Saves a brief locally and proposes it to the configured review destination (R-4, R-6..R-9).
    #[must_use]
    pub fn propose(
        &self,
        id: &NoteId,
        title: &str,
        at: Timestamp,
        brief: &BriefOutput,
    ) -> ReviewState {
        if brief.is_empty() {
            return ReviewState::Empty;
        }

        let input = BriefProposalInput {
            id,
            title,
            at,
            brief,
        };
        let export = self.settings.snapshot().export;
        match export {
            NotesExport::Off => match self.write_local_brief(&input, "local notes", None) {
                Ok(_) => ReviewState::Local,
                Err(failed) => failed,
            },
            NotesExport::Obsidian { vault, folder, .. } => {
                self.propose_obsidian(&input, &vault, &folder)
            }
            NotesExport::Notion {
                parent_title,
                review_db,
                review_db_title,
                ..
            } => self.propose_notion(
                &input,
                &NotionReviewTarget {
                    parent_title: &parent_title,
                    review_db: review_db.as_deref(),
                    review_db_title: review_db_title.as_deref(),
                },
            ),
        }
    }

    /// Checks tracked pending proposals and performs merges/rejections (R-10..R-15).
    #[must_use]
    pub fn sync(&self) -> Vec<(NoteId, ReviewState)> {
        self.sync_detailed().changes
    }

    /// Performs one full sync pass and returns detailed per-proposal results and RV-12 lines (R-10..R-16).
    #[must_use]
    pub fn sync_detailed(&self) -> SyncOutcome {
        let mut outcome = SyncOutcome::default();

        // Fast path: if reviews.json does not exist yet, avoid creating a lock file or probing CLIs.
        if !self.store.path().exists() {
            return outcome;
        }

        let _lock = match self.store.try_lock() {
            Ok(Some(guard)) => guard,
            Ok(None) => {
                outcome.skipped_locked = true;
                outcome.pending = self.pending_count();
                return outcome;
            }
            Err(err) => {
                log::warn!("could not acquire reviews lock: {err}");
                outcome.skipped_locked = true;
                outcome.pending = self.pending_count();
                return outcome;
            }
        };

        let proposals = match self.store.load() {
            Ok(list) => list,
            Err(err) => {
                log::warn!("could not read reviews.json: {err}");
                outcome.failed = 1;
                outcome
                    .lines
                    .push("failed reviews.json: could not read reviews index".to_string());
                return outcome;
            }
        };

        let actionable: Vec<Proposal> = proposals
            .into_iter()
            .filter(Proposal::is_actionable)
            .collect();
        if actionable.is_empty() {
            outcome.pending = 0;
            return outcome;
        }

        let path_var = self.effective_path_var();
        let mut obs_bin: Option<Option<PathBuf>> = None;
        let mut notion_bin: Option<Option<PathBuf>> = None;

        for proposal in actionable {
            match &proposal.backend {
                ProposalBackend::Local => {}
                ProposalBackend::Obsidian { vault, path } => {
                    let bin_ref = obs_bin.get_or_insert_with(|| {
                        find_cli(CliKind::Obsidian, &path_var, self.runner.as_ref())
                    });
                    self.sync_obsidian_proposal(
                        &proposal,
                        vault,
                        path,
                        bin_ref.as_deref(),
                        &mut outcome,
                    );
                }
                ProposalBackend::Notion { db, row } => {
                    let bin_ref = notion_bin.get_or_insert_with(|| {
                        find_cli(CliKind::Notion, &path_var, self.runner.as_ref())
                    });
                    self.sync_notion_proposal(&proposal, db, row, bin_ref.as_deref(), &mut outcome);
                }
            }
        }

        outcome.pending = self.pending_count();
        outcome
    }

    /// Returns the number of proposals currently awaiting user approval (or completing merge).
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.store
            .load()
            .map(|list| list.iter().filter(|p| p.is_actionable()).count())
            .unwrap_or(0)
    }

    fn resolve_obsidian_source_link(&self, id: &NoteId, title: &str) -> String {
        if let Ok(rec) = load_note_from_path(&note_json_path(self.store.data_dir(), id)) {
            if let Some(handle) = rec.export.remote_handle.as_deref() {
                if let Some(stem) = obsidian_note_stem(handle) {
                    return stem;
                }
            }
        }
        filename_safe_title(title)
    }

    fn write_local_brief(
        &self,
        input: &BriefProposalInput<'_>,
        merge_target: &str,
        source_link: Option<&str>,
    ) -> Result<String, ReviewState> {
        let md = render_brief_markdown(
            input.title,
            input.id,
            input.at,
            input.brief,
            merge_target,
            source_link,
        );
        if let Err(err) = write_atomic(
            &note_brief_md_path(self.store.data_dir(), input.id),
            md.as_bytes(),
        ) {
            log::warn!("failed to write local brief: {err}");
            return Err(ReviewState::Failed {
                message: "could not save local brief".to_string(),
            });
        }
        Ok(md)
    }

    fn find_review_cli(&self, kind: CliKind) -> Result<PathBuf, ReviewState> {
        let path_var = self.effective_path_var();
        find_cli(kind, &path_var, self.runner.as_ref()).ok_or_else(|| ReviewState::Failed {
            message: match kind {
                CliKind::Obsidian => PROBLEM_OBSIDIAN_NOT_FOUND.to_string(),
                CliKind::Notion => PROBLEM_NOTION_NOT_FOUND.to_string(),
            },
        })
    }

    fn run_cli_json(
        &self,
        bin: &Path,
        args: &[String],
        label: &str,
    ) -> Result<(CliOutput, Value), CliJsonError> {
        let output = self.runner.run(bin, args, CLI_TIMEOUT).map_err(|err| {
            CliJsonError::Run(sanitize_review_error(&format_cli_run_error(label, &err)))
        })?;
        let val = parse_json_cli_output(label, &output).map_err(CliJsonError::Parse)?;
        Ok((output, val))
    }

    fn record_cli_json_failure(
        &self,
        proposal: &Proposal,
        err: CliJsonError,
        gone_on_not_found: bool,
        outcome: &mut SyncOutcome,
    ) {
        match err {
            CliJsonError::Run(msg) => record_failure(proposal, msg, outcome),
            CliJsonError::Parse(fail) => {
                if gone_on_not_found && is_not_found_error(&fail) {
                    let _ = self
                        .store
                        .update_proposal_status(proposal, ProposalStatus::Gone);
                } else {
                    record_failure(proposal, sanitize_review_error(&fail.message), outcome);
                }
            }
        }
    }

    fn persist_new_proposal(
        &self,
        input: &BriefProposalInput<'_>,
        proposal_title: String,
        backend: ProposalBackend,
        target: String,
    ) -> ReviewState {
        let proposal = Proposal {
            note_id: input.id.clone(),
            title: proposal_title,
            created: input.at,
            backend,
            status: ProposalStatus::Pending,
        };
        if let Err(err) = self.append_proposal(proposal) {
            log::warn!("failed to persist review proposal: {err}");
            return ReviewState::Failed {
                message: "could not save reviews.json".to_string(),
            };
        }
        ReviewState::Proposed { target }
    }

    fn existing_pending_obsidian_paths(&self, vault: &str) -> HashSet<String> {
        self.store
            .load()
            .unwrap_or_default()
            .into_iter()
            .filter(Proposal::is_actionable)
            .filter_map(|p| match p.backend {
                ProposalBackend::Obsidian {
                    vault: existing_vault,
                    path,
                } if existing_vault == vault => Some(path.to_ascii_lowercase()),
                _ => None,
            })
            .collect()
    }

    fn create_obsidian_brief_with_retry(
        &self,
        bin: &Path,
        vault: &str,
        review_folder: &str,
        title: &str,
        md: &str,
        existing_pending_paths: &HashSet<String>,
    ) -> Result<(String, usize), ReviewState> {
        let base_title = format!("{} — Brief", filename_safe_title(title));
        for attempt in 1..=MAX_COLLISION_ATTEMPTS {
            let candidate_title = numbered_title(&base_title, attempt);
            let candidate_rel = fallback_obsidian_rel_path(review_folder, &candidate_title);
            if validate_obsidian_rel_path(&candidate_rel).is_err() {
                return Err(ReviewState::Failed {
                    message: "invalid vault path".to_string(),
                });
            }

            // R-9: Never reuse or overwrite the path of an already-pending proposal.
            if existing_pending_paths.contains(&candidate_rel.to_ascii_lowercase()) {
                continue;
            }

            let args = vec![
                "notes".to_string(),
                "create".to_string(),
                "--folder".to_string(),
                review_folder.to_string(),
                "--vault".to_string(),
                vault.to_string(),
                format!("--content={md}"),
                "--json".to_string(),
                "--".to_string(),
                candidate_title,
            ];

            match self.run_cli_json(bin, &args, "obsidian notes create") {
                Ok((_, val)) => {
                    let raw_rel_path = extract_obsidian_rel_path(&val).unwrap_or(candidate_rel);
                    let clean_rel_path =
                        validate_obsidian_rel_path(&raw_rel_path).map_err(|_| {
                            ReviewState::Failed {
                                message: "invalid vault path".to_string(),
                            }
                        })?;
                    return Ok((clean_rel_path, attempt));
                }
                Err(CliJsonError::Run(message)) => return Err(ReviewState::Failed { message }),
                Err(CliJsonError::Parse(fail)) => {
                    if is_name_collision_error(&fail) && attempt < MAX_COLLISION_ATTEMPTS {
                        continue;
                    }
                    return Err(ReviewState::Failed {
                        message: sanitize_review_error(&fail.message),
                    });
                }
            }
        }

        Err(ReviewState::Failed {
            message: "could not find a unique brief name".to_string(),
        })
    }

    fn propose_obsidian(
        &self,
        input: &BriefProposalInput<'_>,
        vault: &str,
        folder: &str,
    ) -> ReviewState {
        let (review_folder, decisions_folder) = match obsidian_review_and_decisions_folders(folder)
        {
            Ok(pair) => pair,
            Err(_) => {
                // Still persist local brief even when configured Obsidian folder is invalid.
                let fallback_md = render_brief_markdown(
                    input.title,
                    input.id,
                    input.at,
                    input.brief,
                    "Decisions",
                    None,
                );
                let _ = write_atomic(
                    &note_brief_md_path(self.store.data_dir(), input.id),
                    fallback_md.as_bytes(),
                );
                return ReviewState::Failed {
                    message: "invalid Obsidian folder path".to_string(),
                };
            }
        };

        let source_link = self.resolve_obsidian_source_link(input.id, input.title);
        let md = match self.write_local_brief(input, &decisions_folder, Some(&source_link)) {
            Ok(md) => md,
            Err(failed) => return failed,
        };

        let bin = match self.find_review_cli(CliKind::Obsidian) {
            Ok(bin) => bin,
            Err(failed) => return failed,
        };

        let existing_pending_paths = self.existing_pending_obsidian_paths(vault);
        let (clean_rel_path, attempt) = match self.create_obsidian_brief_with_retry(
            &bin,
            vault,
            &review_folder,
            input.title,
            &md,
            &existing_pending_paths,
        ) {
            Ok(res) => res,
            Err(failed) => return failed,
        };

        let proposal_title = numbered_title(input.title, attempt);
        self.persist_new_proposal(
            input,
            proposal_title,
            ProposalBackend::Obsidian {
                vault: vault.to_string(),
                path: clean_rel_path,
            },
            format!("Obsidian · {review_folder}"),
        )
    }

    fn pick_unique_notion_proposal_title(&self, db_id: &str, title: &str) -> (String, usize) {
        // R-9: If a pending proposal for the same title already exists in this DB, suffix ` (2)`, etc.
        let existing_pending_titles: HashSet<String> = self
            .store
            .load()
            .unwrap_or_default()
            .into_iter()
            .filter(Proposal::is_actionable)
            .filter_map(|p| match p.backend {
                ProposalBackend::Notion { db, .. } if db == db_id => {
                    Some(p.title.to_ascii_lowercase())
                }
                _ => None,
            })
            .collect();

        let mut attempt = 1usize;
        let proposal_title = loop {
            let candidate = numbered_title(title, attempt);
            if !existing_pending_titles.contains(&candidate.to_ascii_lowercase())
                || attempt >= MAX_COLLISION_ATTEMPTS
            {
                break candidate;
            }
            attempt += 1;
        };
        (proposal_title, attempt)
    }

    fn propose_notion(
        &self,
        input: &BriefProposalInput<'_>,
        target: &NotionReviewTarget<'_>,
    ) -> ReviewState {
        // R-8: Always save local `<id>.brief.md` regardless of remote export outcome.
        if let Err(failed) = self.write_local_brief(input, target.parent_title, None) {
            return failed;
        }

        let Some(db_id) = target.review_db.map(str::trim).filter(|s| !s.is_empty()) else {
            return ReviewState::Local;
        };

        let bin = match self.find_review_cli(CliKind::Notion) {
            Ok(bin) => bin,
            Err(failed) => return failed,
        };

        let (proposal_title, attempt) = self.pick_unique_notion_proposal_title(db_id, input.title);
        let item_title = numbered_title(&format!("{} — Brief", input.title), attempt);
        let body_md = render_notion_brief_markdown(input.title, input.brief, target.parent_title);

        let args = vec![
            "db".to_string(),
            "create-item".to_string(),
            "--title".to_string(),
            item_title,
            "--status".to_string(),
            "Pending".to_string(),
            "--body".to_string(),
            body_md,
            "--json".to_string(),
            "--".to_string(),
            db_id.to_string(),
        ];

        let val = match self.run_cli_json(&bin, &args, "notion db create-item") {
            Ok((_, v)) => v,
            Err(CliJsonError::Run(message)) => return ReviewState::Failed { message },
            Err(CliJsonError::Parse(fail)) => {
                return ReviewState::Failed {
                    message: sanitize_review_error(&fail.message),
                };
            }
        };

        let Some(row_id) = extract_notion_row_id(&val) else {
            return ReviewState::Failed {
                message: "missing row id from Notion CLI".to_string(),
            };
        };

        let db_label = target
            .review_db_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(db_id);
        self.persist_new_proposal(
            input,
            proposal_title,
            ProposalBackend::Notion {
                db: db_id.to_string(),
                row: row_id,
            },
            format!("Notion · {db_label}"),
        )
    }

    fn append_proposal(&self, proposal: Proposal) -> Result<(), NotesStorageError> {
        let mut proposals = self.store.load()?;
        proposals.push(proposal);
        self.store.save(&proposals)
    }

    fn sync_obsidian_proposal(
        &self,
        proposal: &Proposal,
        vault: &str,
        raw_path: &str,
        bin: Option<&Path>,
        outcome: &mut SyncOutcome,
    ) {
        let clean_path = match validate_obsidian_rel_path(raw_path) {
            Ok(p) => p,
            Err(_) => {
                let msg = "invalid vault path".to_string();
                let _ = self.store.update_proposal_status(
                    proposal,
                    ProposalStatus::Failed {
                        message: msg.clone(),
                    },
                );
                record_failure(proposal, msg, outcome);
                return;
            }
        };

        let Some(bin) = bin else {
            record_failure(proposal, PROBLEM_OBSIDIAN_NOT_FOUND.to_string(), outcome);
            return;
        };

        let read_args = vec![
            "notes".to_string(),
            "read".to_string(),
            "--vault".to_string(),
            vault.to_string(),
            "--json".to_string(),
            "--full".to_string(),
            "--".to_string(),
            clean_path.clone(),
        ];

        let read_out = match self.runner.run(bin, &read_args, CLI_TIMEOUT) {
            Ok(out) => out,
            Err(err) => {
                let msg = sanitize_review_error(&format_cli_run_error("obsidian notes read", &err));
                record_failure(proposal, msg, outcome);
                return;
            }
        };

        let read_val = match parse_json_cli_output("obsidian notes read", &read_out) {
            Ok(val) => val,
            Err(fail) => {
                if is_not_found_error(&fail) {
                    let _ = self
                        .store
                        .update_proposal_status(proposal, ProposalStatus::Gone);
                } else {
                    record_failure(proposal, sanitize_review_error(&fail.message), outcome);
                }
                return;
            }
        };

        let Some(raw_status) = extract_obsidian_frontmatter_status(&read_val) else {
            return;
        };
        let normalized = raw_status.trim().to_ascii_lowercase();

        match normalized.as_str() {
            "" | "pending" => {}
            "approved" => {
                self.merge_obsidian_proposal(
                    proposal,
                    vault,
                    &clean_path,
                    &raw_status,
                    bin,
                    outcome,
                );
            }
            "rejected" => {
                let del_args = vec![
                    "notes".to_string(),
                    "delete".to_string(),
                    "--vault".to_string(),
                    vault.to_string(),
                    "--yes".to_string(),
                    "--json".to_string(),
                    "--".to_string(),
                    clean_path,
                ];
                let del_out = match self.runner.run(bin, &del_args, CLI_TIMEOUT) {
                    Ok(out) => out,
                    Err(err) => {
                        let msg = sanitize_review_error(&format_cli_run_error(
                            "obsidian notes delete",
                            &err,
                        ));
                        record_failure(proposal, msg, outcome);
                        return;
                    }
                };
                match parse_json_cli_output("obsidian notes delete", &del_out) {
                    Ok(_) => {
                        let _ = self
                            .store
                            .update_proposal_status(proposal, ProposalStatus::Rejected);
                        outcome
                            .changes
                            .push((proposal.note_id.clone(), ReviewState::Rejected));
                        outcome.lines.push(format!("rejected {}", proposal.title));
                    }
                    Err(fail) => {
                        if is_not_found_error(&fail) {
                            let _ = self
                                .store
                                .update_proposal_status(proposal, ProposalStatus::Gone);
                        } else {
                            record_failure(proposal, sanitize_review_error(&fail.message), outcome);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn move_obsidian_proposal_with_retry(
        &self,
        proposal: &Proposal,
        target: &ObsidianMoveTarget<'_>,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) -> Option<String> {
        for attempt in 1..=MAX_COLLISION_ATTEMPTS {
            let dest_name = format!("{}.md", numbered_title(target.file_stem, attempt));
            let dest_rel = format!("{}/{dest_name}", target.clean_decisions);
            let Ok(clean_dest) = validate_obsidian_rel_path(&dest_rel) else {
                record_failure(proposal, "invalid vault path".to_string(), outcome);
                return None;
            };

            let move_args = vec![
                "notes".to_string(),
                "move".to_string(),
                "--vault".to_string(),
                target.vault.to_string(),
                "--json".to_string(),
                "--".to_string(),
                target.clean_src.to_string(),
                clean_dest.clone(),
            ];
            match self.run_cli_json(bin, &move_args, "obsidian notes move") {
                Ok((_, val)) => {
                    let reported = extract_obsidian_move_dest(&val)
                        .and_then(|p| validate_obsidian_rel_path(&p).ok())
                        .unwrap_or(clean_dest);
                    return Some(reported);
                }
                Err(CliJsonError::Parse(fail))
                    if is_name_collision_error(&fail) && attempt < MAX_COLLISION_ATTEMPTS =>
                {
                    continue;
                }
                Err(err) => {
                    self.record_cli_json_failure(proposal, err, true, outcome);
                    return None;
                }
            }
        }

        record_failure(
            proposal,
            "could not find a unique destination name".to_string(),
            outcome,
        );
        None
    }

    fn best_effort_mark_obsidian_merged(
        &self,
        bin: &Path,
        vault: &str,
        raw_status: &str,
        final_path: String,
    ) {
        // R-11: Best-effort frontmatter status update via `notes replace`.
        // If `notes replace` only operates on the Markdown body and cannot modify YAML
        // frontmatter, leave the moved document untouched (never rewrite it) and still
        // record `Merged` in `reviews.json`.
        let find_status = format!("rtt-status: {}", raw_status.trim());
        let replace_args = vec![
            "notes".to_string(),
            "replace".to_string(),
            "--vault".to_string(),
            vault.to_string(),
            "--find".to_string(),
            find_status,
            "--replace".to_string(),
            "rtt-status: merged".to_string(),
            "--json".to_string(),
            "--".to_string(),
            final_path,
        ];
        match self.runner.run(bin, &replace_args, CLI_TIMEOUT) {
            Ok(out) => {
                if let Err(fail) = parse_json_cli_output("obsidian notes replace", &out) {
                    log::debug!(
                        "obsidian notes replace did not update frontmatter (leaving file intact per R-11): code={:?}",
                        fail.code
                    );
                }
            }
            Err(err) => {
                log::debug!(
                    "obsidian notes replace failed after move (leaving file intact per R-11): {err}"
                );
            }
        }
    }

    fn merge_obsidian_proposal(
        &self,
        proposal: &Proposal,
        vault: &str,
        clean_src: &str,
        raw_status: &str,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) {
        let decisions_folder =
            derive_decisions_folder_from_review_path(clean_src, &self.settings.snapshot().export);
        let Ok(clean_decisions) = validate_obsidian_rel_path(&decisions_folder) else {
            record_failure(proposal, "invalid vault path".to_string(), outcome);
            return;
        };

        let file_stem = obsidian_note_stem(clean_src)
            .unwrap_or_else(|| format!("{} — Brief", filename_safe_title(&proposal.title)));

        let Some(final_path) = self.move_obsidian_proposal_with_retry(
            proposal,
            &ObsidianMoveTarget {
                vault,
                clean_src,
                clean_decisions: &clean_decisions,
                file_stem: &file_stem,
            },
            bin,
            outcome,
        ) else {
            return;
        };

        self.best_effort_mark_obsidian_merged(bin, vault, raw_status, final_path);

        let _ = self
            .store
            .update_proposal_status(proposal, ProposalStatus::Merged);
        outcome.changes.push((
            proposal.note_id.clone(),
            ReviewState::Merged {
                target: clean_decisions.clone(),
            },
        ));
        outcome
            .lines
            .push(format!("merged {} -> {clean_decisions}", proposal.title));
    }

    fn sync_notion_proposal(
        &self,
        proposal: &Proposal,
        _db: &str,
        row: &str,
        bin: Option<&Path>,
        outcome: &mut SyncOutcome,
    ) {
        let Some(bin) = bin else {
            record_failure(proposal, PROBLEM_NOTION_NOT_FOUND.to_string(), outcome);
            return;
        };

        // R-12 crash recovery: if the merged page was already created on an earlier attempt,
        // skip export/create and only finish updating the review row's status to Merged.
        if let ProposalStatus::Merging {
            created_page: Some(_),
        } = &proposal.status
        {
            let parent_title = self
                .resolve_notion_merge_parent(&proposal.note_id)
                .map(|(_, title)| title)
                .unwrap_or_else(|| "Notion".to_string());
            self.finish_notion_row_merge(proposal, row, &parent_title, bin, outcome);
            return;
        }

        // Check current Status of the review row in Notion.
        let get_args = vec![
            "pages".to_string(),
            "get".to_string(),
            "--json".to_string(),
            "--full".to_string(),
            "--".to_string(),
            row.to_string(),
        ];
        let get_out = match self.runner.run(bin, &get_args, CLI_TIMEOUT) {
            Ok(out) => out,
            Err(err) => {
                let msg = sanitize_review_error(&format_cli_run_error("notion pages get", &err));
                record_failure(proposal, msg, outcome);
                return;
            }
        };

        let get_val = match parse_json_cli_output("notion pages get", &get_out) {
            Ok(val) => val,
            Err(fail) => {
                if is_not_found_error(&fail) {
                    let _ = self
                        .store
                        .update_proposal_status(proposal, ProposalStatus::Gone);
                } else {
                    record_failure(proposal, sanitize_review_error(&fail.message), outcome);
                }
                return;
            }
        };

        if is_notion_archived_or_trashed(&get_val) {
            let _ = self
                .store
                .update_proposal_status(proposal, ProposalStatus::Gone);
            return;
        }

        let Some(raw_status) = extract_notion_status(&get_val) else {
            return;
        };
        let normalized = raw_status.trim().to_ascii_lowercase();

        match normalized.as_str() {
            "" | "pending" => {}
            "rejected" => {
                // R-13: Leave Notion row untouched; mark rejected in reviews.json only.
                let _ = self
                    .store
                    .update_proposal_status(proposal, ProposalStatus::Rejected);
                outcome
                    .changes
                    .push((proposal.note_id.clone(), ReviewState::Rejected));
                outcome.lines.push(format!("rejected {}", proposal.title));
            }
            "approved" => {
                let Some((parent_id, parent_title)) =
                    self.resolve_notion_merge_parent(&proposal.note_id)
                else {
                    record_failure(
                        proposal,
                        "Notion export parent is not configured".to_string(),
                        outcome,
                    );
                    return;
                };
                self.merge_notion_proposal(proposal, row, &parent_id, &parent_title, bin, outcome);
            }
            _ => {}
        }
    }

    fn export_notion_row_to_temp_file(
        &self,
        proposal: &Proposal,
        row: &str,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) -> Option<TempMarkdownFile> {
        // Step 1: Export human-edited Markdown body from the review database row.
        let tmp = match TempMarkdownFile::create("") {
            Ok(t) => t,
            Err(err) => {
                log::warn!("failed to create temp file for notion export: {err}");
                record_failure(
                    proposal,
                    "could not create temporary file".to_string(),
                    outcome,
                );
                return None;
            }
        };
        let tmp_str = tmp.path().to_string_lossy().into_owned();

        let export_args = vec![
            "pages".to_string(),
            "export".to_string(),
            "--out".to_string(),
            tmp_str,
            "--json".to_string(),
            "--".to_string(),
            row.to_string(),
        ];
        let (export_out, export_val) =
            match self.run_cli_json(bin, &export_args, "notion pages export") {
                Ok(res) => res,
                Err(err) => {
                    self.record_cli_json_failure(proposal, err, true, outcome);
                    return None;
                }
            };

        // Ensure the temp file holds the exported Markdown even if the CLI returned it in JSON/stdout.
        let file_empty = fs::read_to_string(tmp.path())
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if file_empty {
            let fallback_body = extract_notion_exported_markdown(&export_val)
                .or_else(|| {
                    let trimmed = export_out.stdout.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('{') {
                        Some(export_out.stdout.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            if let Err(err) = fs::write(tmp.path(), fallback_body.as_bytes()) {
                log::warn!("failed to populate exported Notion markdown temp file: {err}");
                record_failure(
                    proposal,
                    "could not write exported brief".to_string(),
                    outcome,
                );
                return None;
            }
        }

        Some(tmp)
    }

    fn create_notion_merged_page(
        &self,
        proposal: &Proposal,
        parent_id: &str,
        tmp: TempMarkdownFile,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) -> Option<String> {
        // Step 2: Create the final page under the configured Notion export parent page.
        let page_title = notion_merged_page_title(&proposal.title);
        let tmp_str = tmp.path().to_string_lossy().into_owned();
        let create_args = vec![
            "pages".to_string(),
            "create".to_string(),
            "--parent".to_string(),
            parent_id.to_string(),
            "--title".to_string(),
            page_title.clone(),
            "--file".to_string(),
            tmp_str,
            "--json".to_string(),
        ];
        let create_res = self.runner.run(bin, &create_args, CLI_TIMEOUT);
        drop(tmp);

        let create_out = match create_res {
            Ok(out) => out,
            Err(err) => {
                let msg = sanitize_review_error(&format_cli_run_error("notion pages create", &err));
                record_failure(proposal, msg, outcome);
                return None;
            }
        };

        let create_val = match parse_json_cli_output("notion pages create", &create_out) {
            Ok(val) => val,
            Err(fail) => {
                record_failure(proposal, sanitize_review_error(&fail.message), outcome);
                return None;
            }
        };

        Some(extract_notion_handle(&create_val).unwrap_or(page_title))
    }

    fn merge_notion_proposal(
        &self,
        proposal: &Proposal,
        row: &str,
        parent_id: &str,
        parent_title: &str,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) {
        let Some(tmp) = self.export_notion_row_to_temp_file(proposal, row, bin, outcome) else {
            return;
        };

        let Some(created_page) =
            self.create_notion_merged_page(proposal, parent_id, tmp, bin, outcome)
        else {
            return;
        };

        // Persist `Merging { created_page }` immediately before updating the row status so a
        // crash or failure in step 3 never creates a duplicate final page on the next sync (R-12).
        if let Err(err) = self.store.update_proposal_status(
            proposal,
            ProposalStatus::Merging {
                created_page: Some(created_page),
            },
        ) {
            log::warn!("failed to persist Notion merging checkpoint: {err}");
        }

        // Step 3: Mark the review row as Merged.
        self.finish_notion_row_merge(proposal, row, parent_title, bin, outcome);
    }

    fn finish_notion_row_merge(
        &self,
        proposal: &Proposal,
        row: &str,
        parent_title: &str,
        bin: &Path,
        outcome: &mut SyncOutcome,
    ) {
        let update_args = vec![
            "db".to_string(),
            "update-item".to_string(),
            "--status".to_string(),
            "Merged".to_string(),
            "--json".to_string(),
            "--".to_string(),
            row.to_string(),
        ];
        let update_out = match self.runner.run(bin, &update_args, CLI_TIMEOUT) {
            Ok(out) => out,
            Err(err) => {
                let msg =
                    sanitize_review_error(&format_cli_run_error("notion db update-item", &err));
                record_failure(proposal, msg, outcome);
                return;
            }
        };

        match parse_json_cli_output("notion db update-item", &update_out) {
            Ok(_) => {
                let _ = self
                    .store
                    .update_proposal_status(proposal, ProposalStatus::Merged);
                outcome.changes.push((
                    proposal.note_id.clone(),
                    ReviewState::Merged {
                        target: parent_title.to_string(),
                    },
                ));
                outcome
                    .lines
                    .push(format!("merged {} -> {parent_title}", proposal.title));
            }
            Err(fail) => {
                record_failure(proposal, sanitize_review_error(&fail.message), outcome);
            }
        }
    }

    fn resolve_notion_merge_parent(&self, note_id: &NoteId) -> Option<(String, String)> {
        if let NotesExport::Notion {
            parent,
            parent_title,
            ..
        } = self.settings.snapshot().export
        {
            if !parent.trim().is_empty() {
                return Some((parent, parent_title));
            }
        }
        if let Ok(rec) = load_note_from_path(&note_json_path(self.store.data_dir(), note_id)) {
            if let NotesExport::Notion {
                parent,
                parent_title,
                ..
            } = rec.export.target
            {
                if !parent.trim().is_empty() {
                    return Some((parent, parent_title));
                }
            }
        }
        None
    }
}

fn record_failure(proposal: &Proposal, message: String, outcome: &mut SyncOutcome) {
    outcome.failed = outcome.failed.saturating_add(1);
    outcome
        .lines
        .push(format!("failed {}: {message}", proposal.title));
    outcome
        .changes
        .push((proposal.note_id.clone(), ReviewState::Failed { message }));
}

/// Runs one headless `--merge-reviews` sync pass, writes RV-12 lines to `out`, and returns
/// `true` when exit code should be `0` (no failures) or `false` for exit code `1` (R-16, RV-12).
pub fn run_merge_reviews<W: Write>(queue: &ReviewQueue, out: &mut W) -> std::io::Result<bool> {
    let outcome = queue.sync_detailed();
    for line in &outcome.lines {
        writeln!(out, "{line}")?;
    }
    writeln!(out, "pending {}", outcome.pending)?;
    Ok(outcome.failed == 0)
}

/// Formats the problem string when listing Notion review databases fails.
#[must_use]
pub fn format_notion_db_list_problem(err: &str) -> String {
    let clean = sanitize_review_error(err);
    format!("Could not list Notion databases: {clean}")
}

/// Lists Notion databases and validates whether each has a `Status` property containing
/// `Pending`, `Approved`, `Rejected`, and `Merged` (`review-plan` 4.3, R-19).
#[must_use]
pub fn list_review_databases(
    runner: &dyn CliRunner,
    path_var: &OsStr,
) -> (Vec<ReviewDatabase>, Vec<String>) {
    let mut databases = Vec::new();
    let mut problems = Vec::new();

    let Some(bin) = find_cli(CliKind::Notion, path_var, runner) else {
        problems.push(PROBLEM_NOTION_NOT_FOUND.to_string());
        return (databases, problems);
    };

    let list_args = vec![
        "db".to_string(),
        "list".to_string(),
        "--json".to_string(),
        "--limit".to_string(),
        "100".to_string(),
    ];
    let list_out = match runner.run(&bin, &list_args, CLI_TIMEOUT) {
        Ok(out) => out,
        Err(err) => {
            let msg = format_cli_run_error("notion db list", &err);
            problems.push(format_notion_db_list_problem(&msg));
            return (databases, problems);
        }
    };

    let list_val = match parse_json_cli_output("notion db list", &list_out) {
        Ok(val) => val,
        Err(fail) => {
            problems.push(format_notion_db_list_problem(&fail.message));
            return (databases, problems);
        }
    };

    let raw_items = match extract_notion_database_array(&list_val) {
        Ok(arr) => arr,
        Err(msg) => {
            problems.push(format_notion_db_list_problem(&msg));
            return (databases, problems);
        }
    };

    for item in raw_items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if is_notion_archived_or_trashed(item) {
            continue;
        }
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let title = extract_notion_db_title(item);

        // If `db list` already includes `properties`, validate inline; otherwise call `db get`.
        let valid = if let Some(props) = extract_database_properties(item) {
            has_valid_review_status_schema(props)
        } else {
            let get_args = vec![
                "db".to_string(),
                "get".to_string(),
                "--json".to_string(),
                "--".to_string(),
                id.to_string(),
            ];
            match runner.run(&bin, &get_args, CLI_TIMEOUT) {
                Ok(out) => match parse_json_cli_output("notion db get", &out) {
                    Ok(schema_val) => extract_database_properties(&schema_val)
                        .is_some_and(has_valid_review_status_schema),
                    Err(_) => false,
                },
                Err(CliError::Timeout { .. } | CliError::Spawn(_) | CliError::Wait(_)) => false,
            }
        };

        databases.push(ReviewDatabase {
            id: id.to_string(),
            title,
            valid,
        });
    }

    (databases, problems)
}

/// Renders a meeting brief into its Obsidian/local Markdown review document with YAML
/// frontmatter (`review-plan` 3.1 R-5, 4.2, RV-11).
#[must_use]
pub fn render_brief_markdown(
    title: &str,
    note_id: &NoteId,
    at: Timestamp,
    brief: &BriefOutput,
    merge_target: &str,
    source_link: Option<&str>,
) -> String {
    let created = format_rfc3339_utc(at);
    let clean_note_id = sanitize_single_line(&note_id.0);
    let guidance = format!(
        "> Review and edit this document. Set `rtt-status` to `approved` to merge it into {target}, or `rejected` to discard it.",
        target = sanitize_single_line(merge_target)
    );
    let body = render_brief_body(title, brief, &guidance, source_link);
    format!(
        "---\nrtt-status: pending\nrtt-note: {clean_note_id}\nrtt-created: {created}\n---\n\n{body}"
    )
}

/// Renders a meeting brief body for Notion review database items without YAML frontmatter
/// and with Notion `Status` instructions (`review-plan` R-7, RV-11).
#[must_use]
pub fn render_notion_brief_markdown(
    title: &str,
    brief: &BriefOutput,
    merge_target: &str,
) -> String {
    let guidance = format!(
        "> Review and edit this document. Set `Status` to `Approved` to merge it into {target}, or `Rejected` to discard it.",
        target = sanitize_single_line(merge_target)
    );
    render_brief_body(title, brief, &guidance, None)
}

fn render_brief_body(
    title: &str,
    brief: &BriefOutput,
    guidance_line: &str,
    source_link: Option<&str>,
) -> String {
    let clean_title = sanitize_single_line(title);
    let mut out = String::new();
    out.push_str(&format!("# {clean_title} — Brief\n\n"));
    out.push_str(guidance_line);
    out.push_str("\n\n");

    out.push_str("## Decisions\n");
    let decisions: Vec<String> = brief
        .decisions
        .iter()
        .map(|s| sanitize_single_line(s))
        .filter(|s| !s.is_empty())
        .collect();
    if decisions.is_empty() {
        out.push_str("- None\n");
    } else {
        for item in decisions {
            out.push_str(&format!("- {item}\n"));
        }
    }

    out.push_str("\n## Action items\n");
    let actions: Vec<String> = brief
        .actions
        .iter()
        .filter_map(|item| {
            let task = sanitize_single_line(&item.task);
            if task.is_empty() {
                return None;
            }
            let mut line = format!("- [ ] {task}");
            if let Some(owner) = item
                .owner
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty())
            {
                line.push_str(" — ");
                line.push_str(&owner);
            }
            if let Some(due) = item
                .due
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty())
            {
                line.push_str(" — due ");
                line.push_str(&due);
            }
            Some(line)
        })
        .collect();
    if actions.is_empty() {
        out.push_str("- None\n");
    } else {
        for line in actions {
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push_str("\n## Open questions\n");
    let questions: Vec<String> = brief
        .questions
        .iter()
        .map(|s| sanitize_single_line(s))
        .filter(|s| !s.is_empty())
        .collect();
    if questions.is_empty() {
        out.push_str("- None\n");
    } else {
        for item in questions {
            out.push_str(&format!("- {item}\n"));
        }
    }

    if let Some(link) = source_link
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
    {
        out.push_str(&format!("\nSource: [[{link}]]\n"));
    }

    out
}

/// Pushes a single note's [`ReviewState`] to the UI via [`UiUpdate::NotesReview`] (`review-plan` 4.2).
pub fn send_review_state(ui: &dyn UiSink, id: NoteId, state: ReviewState) {
    ui.send(UiUpdate::NotesReview { id, state });
}

/// Pushes the global pending-review count to the UI via [`UiUpdate::ReviewStatus`] (`review-plan` 4.1).
pub fn send_review_status(ui: &dyn UiSink, pending: usize) {
    ui.send(UiUpdate::ReviewStatus(ReviewStatus { pending }));
}

/// Pushes both a note's [`ReviewState`] and the updated pending-review count to the UI (`review-plan` 4.2).
pub fn send_review_update(ui: &dyn UiSink, id: NoteId, state: ReviewState, pending: usize) {
    send_review_state(ui, id, state);
    send_review_status(ui, pending);
}

fn format_rfc3339_utc(at: Timestamp) -> String {
    let nanos = i128::from(at.as_millis()).saturating_mul(1_000_000);
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    dt.format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn sanitize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = true;
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else if ch.is_control() {
            continue;
        } else {
            out.push(ch);
            prev_ws = ch.is_whitespace();
        }
    }
    out.trim().to_string()
}

/// Sanitizes error strings for UI/CLI display while stripping tokens and full paths (R-15).
fn sanitize_review_error(raw: &str) -> String {
    let mut parts = Vec::new();
    for token in raw.split_whitespace() {
        if looks_like_secret_or_full_path(token) {
            parts.push("[redacted]");
        } else {
            parts.push(token);
        }
    }
    sanitize_error_message(&parts.join(" "))
}

fn looks_like_secret_or_full_path(token: &str) -> bool {
    let stripped = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ',' | ';'));
    let lower = stripped.to_ascii_lowercase();
    if lower.starts_with("sk-")
        || lower.starts_with("ntn_")
        || lower.starts_with("secret_")
        || lower.starts_with("bearer ")
    {
        return true;
    }
    let bytes = stripped.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if stripped.starts_with("\\\\")
        || (stripped.starts_with('/') && stripped.matches('/').count() >= 2)
    {
        return true;
    }
    false
}

fn obsidian_review_and_decisions_folders(folder: &str) -> Result<(String, String), String> {
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        return Ok(("Review".to_string(), "Decisions".to_string()));
    }
    let clean = validate_obsidian_rel_path(trimmed)?;
    Ok((format!("{clean}/Review"), format!("{clean}/Decisions")))
}

fn obsidian_decisions_folder(folder: &str) -> Result<String, String> {
    obsidian_review_and_decisions_folders(folder).map(|(_, decisions)| decisions)
}

fn obsidian_note_stem(rel_path: &str) -> Option<String> {
    let file_name = rel_path.rsplit(['/', '\\']).next()?;
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name)
        .trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn derive_decisions_folder_from_review_path(clean_src: &str, export: &NotesExport) -> String {
    if let Some((parent, _file)) = clean_src.rsplit_once('/') {
        if parent.eq_ignore_ascii_case("Review") {
            return "Decisions".to_string();
        }
        if let Some((grandparent, last_dir)) = parent.rsplit_once('/') {
            if last_dir.eq_ignore_ascii_case("Review") {
                return format!("{grandparent}/Decisions");
            }
        }
    }
    if let NotesExport::Obsidian { folder, .. } = export {
        if let Ok(decisions) = obsidian_decisions_folder(folder) {
            return decisions;
        }
    }
    format!("{DEFAULT_OBSIDIAN_FOLDER}/Decisions")
}

fn notion_merged_page_title(proposal_title: &str) -> String {
    if proposal_title.contains(" — Brief") {
        proposal_title.to_string()
    } else {
        format!("{proposal_title} — Brief")
    }
}

fn is_not_found_error(fail: &ParsedCliFailure) -> bool {
    if let Some(code) = &fail.code {
        let lower = code.to_ascii_lowercase();
        if lower.contains("not_found") || lower.contains("notfound") || lower == "enoent" {
            return true;
        }
    }
    let msg = fail.message.to_ascii_lowercase();
    msg.contains("not found")
        || msg.contains("does not exist")
        || msg.contains("no such file")
        || msg.contains("could not find")
        || msg.contains("object_not_found")
}

fn extract_obsidian_frontmatter_status(val: &Value) -> Option<String> {
    let candidates = [
        val.pointer("/summary/frontmatter"),
        val.pointer("/frontmatter"),
        val.pointer("/parsed/frontmatter"),
    ];
    for fm in candidates.into_iter().flatten() {
        let Some(obj) = fm.as_object() else {
            continue;
        };
        if let Some(v) = obj.get("rtt-status").and_then(Value::as_str) {
            return Some(v.to_string());
        }
        for (k, v) in obj {
            if k.eq_ignore_ascii_case("rtt-status") {
                if let Some(s) = v.as_str() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

fn extract_obsidian_move_dest(val: &Value) -> Option<String> {
    for key in ["dst", "dest", "to", "rel_path", "new_path"] {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

fn extract_notion_row_id(val: &Value) -> Option<String> {
    extract_notion_handle(val)
        .or_else(|| {
            val.get("item")
                .and_then(|v| v.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
        .or_else(|| {
            val.get("row")
                .and_then(|v| v.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn is_notion_archived_or_trashed(val: &Value) -> bool {
    let check = |obj: &Value| {
        obj.get("archived").and_then(Value::as_bool) == Some(true)
            || obj.get("in_trash").and_then(Value::as_bool) == Some(true)
    };
    check(val) || val.get("page").is_some_and(check)
}

fn extract_notion_status(val: &Value) -> Option<String> {
    if let Some(s) = val.get("status").and_then(extract_status_name_from_value) {
        return Some(s);
    }
    if let Some(s) = val
        .pointer("/page/status")
        .and_then(extract_status_name_from_value)
    {
        return Some(s);
    }

    let props_candidates = [val.get("properties"), val.pointer("/page/properties")];
    for props in props_candidates.into_iter().flatten() {
        let Some(obj) = props.as_object() else {
            continue;
        };
        if let Some(status_prop) = obj.get("Status") {
            if let Some(s) = extract_status_name_from_value(status_prop) {
                return Some(s);
            }
        }
        for (k, v) in obj {
            if k.eq_ignore_ascii_case("status") {
                if let Some(s) = extract_status_name_from_value(v) {
                    return Some(s);
                }
            }
        }
    }
    None
}

fn extract_status_name_from_value(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str().filter(|s| !s.trim().is_empty()) {
        return Some(s.to_string());
    }
    let obj = val.as_object()?;
    for key in ["name", "value"] {
        if let Some(s) = obj
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            return Some(s.to_string());
        }
    }
    for nested in ["status", "select"] {
        if let Some(sub) = obj.get(nested) {
            if let Some(s) = extract_status_name_from_value(sub) {
                return Some(s);
            }
        }
    }
    None
}

fn extract_notion_exported_markdown(val: &Value) -> Option<String> {
    for key in ["markdown", "content", "body"] {
        if let Some(s) = val.get(key).and_then(Value::as_str) {
            if !s.trim().is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn extract_notion_database_array(val: &Value) -> Result<&Vec<Value>, String> {
    if let Some(arr) = val.get("databases").and_then(Value::as_array) {
        Ok(arr)
    } else if let Some(arr) = val.get("results").and_then(Value::as_array) {
        Ok(arr)
    } else if let Some(arr) = val.as_array() {
        Ok(arr)
    } else {
        Err("invalid JSON response".to_string())
    }
}

fn extract_notion_db_title(item: &Value) -> String {
    if let Some(s) = item
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    if let Some(arr) = item.get("title").and_then(Value::as_array) {
        let joined: String = arr
            .iter()
            .filter_map(|el| {
                el.get("plain_text")
                    .and_then(Value::as_str)
                    .or_else(|| el.pointer("/text/content").and_then(Value::as_str))
            })
            .collect();
        if !joined.trim().is_empty() {
            return joined.trim().to_string();
        }
    }
    if let Some(s) = item
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    "Untitled".to_string()
}

fn extract_database_properties(val: &Value) -> Option<&serde_json::Map<String, Value>> {
    val.get("properties")
        .and_then(Value::as_object)
        .or_else(|| {
            val.pointer("/database/properties")
                .and_then(Value::as_object)
        })
        .or_else(|| val.pointer("/schema/properties").and_then(Value::as_object))
}

fn has_valid_review_status_schema(props: &serde_json::Map<String, Value>) -> bool {
    let status_prop = props.get("Status").or_else(|| {
        props
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("status"))
            .map(|(_, v)| v)
    });
    let Some(prop) = status_prop else {
        return false;
    };

    let options = prop
        .pointer("/status/options")
        .and_then(Value::as_array)
        .or_else(|| prop.pointer("/select/options").and_then(Value::as_array))
        .or_else(|| prop.get("options").and_then(Value::as_array));
    let Some(options) = options else {
        return false;
    };

    let names: HashSet<String> = options
        .iter()
        .filter_map(|opt| {
            opt.as_str()
                .or_else(|| opt.get("name").and_then(Value::as_str))
                .map(|s| s.trim().to_ascii_lowercase())
        })
        .collect();

    ["pending", "approved", "rejected", "merged"]
        .iter()
        .all(|required| names.contains(*required))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use rtt_core::{ActionItem, NotesExport, NotesSettings};

    use super::*;

    static UNIT_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct UnitTempDir(PathBuf);

    impl UnitTempDir {
        fn new(label: &str) -> Self {
            let seq = UNIT_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rtt-review-unit-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create unit temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for UnitTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct CapturingUi {
        updates: Mutex<Vec<UiUpdate>>,
    }

    impl UiSink for CapturingUi {
        fn send(&self, update: UiUpdate) {
            self.updates
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(update);
        }
    }

    #[test]
    fn proposal_serde_store_and_ui_push_contract() {
        let dir = UnitTempDir::new("contract");
        let proposal = Proposal {
            note_id: NoteId("20261127-120000".to_string()),
            title: "RTT 2026-11-27 12:00".to_string(),
            created: Timestamp::from_millis(1_700_000_000_000),
            backend: ProposalBackend::Obsidian {
                vault: "v1".to_string(),
                path: "RTT/Review/RTT 2026-11-27 1200 — Brief.md".to_string(),
            },
            status: ProposalStatus::Pending,
        };
        let json = serde_json::to_string(&proposal).unwrap();
        assert_eq!(serde_json::from_str::<Proposal>(&json).unwrap(), proposal);

        let merging = Proposal {
            backend: ProposalBackend::Notion {
                db: "db-1".to_string(),
                row: "row-1".to_string(),
            },
            status: ProposalStatus::Merging {
                created_page: Some("page-9".to_string()),
            },
            ..proposal.clone()
        };
        let merging_json = serde_json::to_string(&merging).unwrap();
        assert_eq!(
            serde_json::from_str::<Proposal>(&merging_json).unwrap(),
            merging
        );

        let store = ReviewStore::new(dir.path().to_path_buf());
        assert_eq!(store.path(), dir.path().join("notes").join("reviews.json"));
        assert_eq!(
            store.lock_path(),
            dir.path().join("notes").join("reviews.json.lock")
        );
        assert!(store.load().unwrap().is_empty());
        store.save(std::slice::from_ref(&proposal)).unwrap();
        assert_eq!(store.load().unwrap(), vec![proposal]);

        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            export: NotesExport::Off,
            review: true,
        });
        let queue = ReviewQueue::new(store, settings);
        let id = NoteId("20261127-120000".to_string());
        // Empty brief returns ReviewState::Empty (R-4).
        assert_eq!(
            queue.propose(
                &id,
                "RTT 2026-11-27 12:00",
                Timestamp::from_millis(1_000),
                &BriefOutput::default()
            ),
            ReviewState::Empty
        );
        // Non-empty brief with export Off saves locally and returns ReviewState::Local (R-8).
        let brief = BriefOutput {
            decisions: vec!["Use atomic persistence".to_string()],
            actions: vec![ActionItem {
                task: "Add unit tests".to_string(),
                owner: None,
                due: None,
            }],
            questions: Vec::new(),
        };
        assert_eq!(
            queue.propose(
                &id,
                "RTT 2026-11-27 12:00",
                Timestamp::from_millis(1_000),
                &brief
            ),
            ReviewState::Local
        );
        assert!(note_brief_md_path(dir.path(), &id).is_file());
        assert_eq!(queue.pending_count(), 1);

        let ui = CapturingUi::default();
        send_review_update(
            &ui,
            id.clone(),
            ReviewState::Proposed {
                target: "Obsidian · RTT/Review".to_string(),
            },
            1,
        );
        let updates = ui.updates.lock().unwrap();
        assert_eq!(
            *updates,
            vec![
                UiUpdate::NotesReview {
                    id,
                    state: ReviewState::Proposed {
                        target: "Obsidian · RTT/Review".to_string(),
                    },
                },
                UiUpdate::ReviewStatus(ReviewStatus { pending: 1 }),
            ]
        );
    }

    #[test]
    fn sanitize_review_error_redacts_secrets_and_full_paths() {
        let msg = sanitize_review_error(
            "failed reading C:\\Users\\alice\\vault\\secret.md with sk-live-123456 and ntn_abc123",
        );
        assert!(!msg.contains("C:\\Users"));
        assert!(!msg.contains("sk-live-123456"));
        assert!(!msg.contains("ntn_abc123"));
        assert!(msg.contains("[redacted]"));
    }

    struct ScriptedReviewRunner {
        calls: Mutex<Vec<Vec<String>>>,
        responses:
            Mutex<std::collections::VecDeque<Result<crate::cli::CliOutput, crate::cli::CliError>>>,
    }

    impl ScriptedReviewRunner {
        fn new(responses: Vec<Result<crate::cli::CliOutput, crate::cli::CliError>>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                responses: Mutex::new(responses.into()),
            }
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("lock").clone()
        }
    }

    impl CliRunner for ScriptedReviewRunner {
        fn run(
            &self,
            _bin: &Path,
            args: &[String],
            _timeout: Duration,
        ) -> Result<crate::cli::CliOutput, crate::cli::CliError> {
            self.calls.lock().expect("lock").push(args.to_vec());
            self.responses
                .lock()
                .expect("lock")
                .pop_front()
                .expect("scripted review response")
        }
    }

    fn ok_cli(stdout: &str) -> Result<crate::cli::CliOutput, crate::cli::CliError> {
        Ok(crate::cli::CliOutput {
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn err_cli(stdout: &str) -> Result<crate::cli::CliOutput, crate::cli::CliError> {
        Ok(crate::cli::CliOutput {
            exit_code: Some(1),
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn pin_brief() -> BriefOutput {
        BriefOutput {
            decisions: vec!["Ship split".to_string()],
            actions: Vec::new(),
            questions: Vec::new(),
        }
    }

    #[test]
    fn pin_propose_obsidian_invalid_folder_still_writes_local_brief() {
        let dir = UnitTempDir::new("pin-obs-invalid");
        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Obsidian {
                vault: "V".to_string(),
                vault_name: "V".to_string(),
                folder: "../escape".to_string(),
            },
            review: true,
        });
        let runner = Arc::new(ScriptedReviewRunner::new(Vec::new()));
        let queue = ReviewQueue::with_runner(
            runner.clone(),
            ReviewStore::new(dir.path().to_path_buf()),
            settings,
            None,
        );
        let id = NoteId("20261129-120001".to_string());

        let state = queue.propose(
            &id,
            "Bad Folder",
            Timestamp::from_millis(1_000),
            &pin_brief(),
        );
        assert_eq!(
            state,
            ReviewState::Failed {
                message: "invalid Obsidian folder path".to_string(),
            }
        );
        assert!(note_brief_md_path(dir.path(), &id).is_file());
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn pin_propose_notion_duplicate_title_suffix_and_missing_row_id() {
        let dir = UnitTempDir::new("pin-notion-dup");
        let exe = CliKind::Notion.executable_names()[0];
        let bin_path = dir
            .path()
            .join("node_modules")
            .join("@bitefoundry")
            .join(CliKind::Notion.npm_package())
            .join("bin")
            .join(exe);
        let bin_dir = bin_path.parent().expect("parent").to_path_buf();
        fs::create_dir_all(&bin_dir).expect("mkdir");
        fs::write(&bin_path, b"fake binary").expect("write");

        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Notion {
                parent: "parent-1".to_string(),
                parent_title: "Notes".to_string(),
                review_db: Some("db-1".to_string()),
                review_db_title: Some("Review DB".to_string()),
            },
            review: true,
        });
        let runner = Arc::new(ScriptedReviewRunner::new(vec![
            // find_cli --version
            ok_cli("notion 0.5.0"),
            // propose #1 succeeds
            ok_cli(r#"{"ok":true,"id":"row-1"}"#),
            // find_cli --version for propose #2
            ok_cli("notion 0.5.0"),
            // propose #2 succeeds with (2) suffix
            ok_cli(r#"{"ok":true,"id":"row-2"}"#),
            // find_cli --version for propose #3
            ok_cli("notion 0.5.0"),
            // propose #3 returns ok:true without id -> missing row id
            ok_cli(r#"{"ok":true}"#),
        ]));
        let queue = ReviewQueue::with_runner(
            runner.clone(),
            ReviewStore::new(dir.path().to_path_buf()),
            settings,
            Some(dir.path().as_os_str().to_os_string()),
        );

        let id1 = NoteId("20261129-120010".to_string());
        let id2 = NoteId("20261129-120011".to_string());
        let id3 = NoteId("20261129-120012".to_string());
        let ts = Timestamp::from_millis(2_000);

        let s1 = queue.propose(&id1, "Weekly", ts, &pin_brief());
        assert_eq!(
            s1,
            ReviewState::Proposed {
                target: "Notion · Review DB".to_string(),
            }
        );

        let s2 = queue.propose(&id2, "Weekly", ts, &pin_brief());
        assert_eq!(
            s2,
            ReviewState::Proposed {
                target: "Notion · Review DB".to_string(),
            }
        );

        let s3 = queue.propose(&id3, "Other", ts, &pin_brief());
        assert_eq!(
            s3,
            ReviewState::Failed {
                message: "missing row id from Notion CLI".to_string(),
            }
        );

        // Verify exact CLI arg ordering for create-item #1 and #2.
        let calls = runner.calls();
        assert_eq!(calls[1][0], "db");
        assert_eq!(calls[1][1], "create-item");
        assert_eq!(calls[1][2], "--title");
        assert_eq!(calls[1][3], "Weekly — Brief");
        assert_eq!(calls[1][4], "--status");
        assert_eq!(calls[1][5], "Pending");
        assert_eq!(calls[1][6], "--body");
        assert_eq!(calls[1][8], "--json");
        assert_eq!(calls[1][9], "--");
        assert_eq!(calls[1][10], "db-1");

        assert_eq!(calls[3][3], "Weekly — Brief (2)");
    }

    #[test]
    fn pin_merge_obsidian_and_notion_not_found_marks_gone_and_notion_fallback_body() {
        let dir = UnitTempDir::new("pin-merge-gone");
        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Obsidian {
                vault: "V".to_string(),
                vault_name: "V".to_string(),
                folder: "RTT".to_string(),
            },
            review: true,
        });

        // 1. Obsidian move returns not_found -> proposal marked Gone, no failure recorded.
        let obs_prop = Proposal {
            note_id: NoteId("20261129-120020".to_string()),
            title: "Gone Obs".to_string(),
            created: Timestamp::from_millis(3_000),
            backend: ProposalBackend::Obsidian {
                vault: "V".to_string(),
                path: "RTT/Review/Gone Obs — Brief.md".to_string(),
            },
            status: ProposalStatus::Pending,
        };
        let notion_prop = Proposal {
            note_id: NoteId("20261129-120021".to_string()),
            title: "Notion Fallback".to_string(),
            created: Timestamp::from_millis(3_000),
            backend: ProposalBackend::Notion {
                db: "db-1".to_string(),
                row: "row-99".to_string(),
            },
            status: ProposalStatus::Pending,
        };
        let notion_gone_prop = Proposal {
            note_id: NoteId("20261129-120022".to_string()),
            title: "Notion Gone".to_string(),
            created: Timestamp::from_millis(3_000),
            backend: ProposalBackend::Notion {
                db: "db-1".to_string(),
                row: "row-gone".to_string(),
            },
            status: ProposalStatus::Pending,
        };

        let runner = Arc::new(ScriptedReviewRunner::new(vec![
            // Obsidian move -> not found
            err_cli(r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"file not found"}}"#),
            // Notion export -> JSON fallback body (temp file stays empty)
            ok_cli(r###"{"ok":true,"markdown":"## Exported from JSON"}"###),
            // Notion create -> ok
            ok_cli(r#"{"ok":true,"id":"page-final"}"#),
            // Notion update-item -> ok
            ok_cli(r#"{"ok":true}"#),
            // Notion export gone -> not found
            err_cli(r#"{"ok":false,"error":{"code":"NOT_FOUND","message":"page not found"}}"#),
        ]));
        let queue = ReviewQueue::with_runner(
            runner.clone(),
            ReviewStore::new(dir.path().to_path_buf()),
            settings,
            None,
        );
        queue
            .store
            .save(&[
                obs_prop.clone(),
                notion_prop.clone(),
                notion_gone_prop.clone(),
            ])
            .expect("save");

        let bin = PathBuf::from("cli");
        let mut outcome = SyncOutcome::default();
        queue.merge_obsidian_proposal(
            &obs_prop,
            "V",
            "RTT/Review/Gone Obs — Brief.md",
            "approved",
            &bin,
            &mut outcome,
        );
        assert_eq!(outcome.failed, 0);

        queue.merge_notion_proposal(
            &notion_prop,
            "row-99",
            "parent-1",
            "Notes",
            &bin,
            &mut outcome,
        );
        assert_eq!(outcome.failed, 0);
        assert!(outcome.changes.iter().any(|(id, st)| {
            *id == notion_prop.note_id
                && *st
                    == ReviewState::Merged {
                        target: "Notes".to_string(),
                    }
        }));

        queue.merge_notion_proposal(
            &notion_gone_prop,
            "row-gone",
            "parent-1",
            "Notes",
            &bin,
            &mut outcome,
        );
        assert_eq!(outcome.failed, 0);

        let saved = queue.store.load().expect("load");
        assert_eq!(saved[0].status, ProposalStatus::Gone);
        assert_eq!(saved[1].status, ProposalStatus::Merged);
        assert_eq!(saved[2].status, ProposalStatus::Gone);

        // Verify exact CLI arg sequences for move, export, create, update-item.
        let calls = runner.calls();
        assert_eq!(
            calls[0][0..6],
            ["notes", "move", "--vault", "V", "--json", "--"]
        );
        assert_eq!(calls[1][0..3], ["pages", "export", "--out"]);
        assert_eq!(calls[1][4..7], ["--json", "--", "row-99"]);
        assert_eq!(
            calls[2][0..5],
            ["pages", "create", "--parent", "parent-1", "--title"]
        );
        assert_eq!(calls[2][6], "--file");
        assert_eq!(calls[2][8], "--json");
        assert_eq!(
            calls[3],
            vec![
                "db",
                "update-item",
                "--status",
                "Merged",
                "--json",
                "--",
                "row-99"
            ]
        );
    }
}
