#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Local Markdown note storage and Obsidian/Notion export service (`notes-plan` sections 4.5, 5.3).

pub mod cli;
pub mod exporter;
pub mod format;
pub mod review;
pub mod storage;

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use rtt_core::config::{DEFAULT_REVIEW_POLL_S, MAX_REVIEW_POLL_S, MIN_REVIEW_POLL_S};
use rtt_core::{
    Destination, DestinationLister, ExportState, NoteEvent, NoteId, NoteSink, NotesExport,
    ReviewDatabase, ReviewDbLister, ReviewTrigger, SharedNotesSettings, UiSink, UiUpdate,
};
pub use time::UtcOffset;

pub use cli::{
    find_cli, is_disallowed_wrapper, parse_json_cli_output, sanitize_error_message, CliError,
    CliKind, CliOutput, CliRunner, ParsedCliFailure, SystemCliRunner, CLI_TIMEOUT, MAX_ERROR_CHARS,
    VERSION_TIMEOUT,
};
pub use exporter::{
    format_export_notice, format_notion_list_problem, format_obsidian_list_problem,
    list_destinations, DEFAULT_OBSIDIAN_FOLDER, PROBLEM_NOTION_NOT_FOUND,
    PROBLEM_OBSIDIAN_NOT_FOUND,
};
pub use format::{
    demote_summary_headings, filename_safe_title, format_keynote_line, format_local_hhmm,
    next_export_chunk, render_body, render_local_markdown, render_summary_block, split_chunks,
    NoteBlock, NoteExportRecord, NoteRecord, KEY_POINTS_HEADING, OBSIDIAN_MAX_CHUNK_CHARS,
    SUMMARY_HEADING_PREFIX,
};
pub use review::{
    note_brief_md_path, render_brief_markdown, send_review_state, send_review_status,
    send_review_update, Proposal, ProposalBackend, ProposalStatus, ReviewQueue, ReviewStore,
    REVIEWS_FILE_NAME, REVIEWS_LOCK_FILE_NAME,
};
pub use storage::{
    load_note_from_path, note_json_path, note_md_path, notes_dir, safe_note_stem, save_note,
    save_note_json, scan_recent_note_json_files, NotesStorageError, STARTUP_RETRY_MAX_AGE,
};

use exporter::{flush_pending_export_with_cache, CliCache, ExportOutcome};

enum QueuedItem {
    Started {
        id: NoteId,
        title: String,
        started_at: rtt_core::Timestamp,
        target: NotesExport,
    },
    Other(NoteEvent),
    CheckReviews,
}

struct QueueState {
    events: VecDeque<QueuedItem>,
    enqueued_seq: u64,
    processed_seq: u64,
    startup_done: bool,
    shutdown_deadline: Option<Instant>,
    local_flushed: bool,
    worker_done: bool,
}

/// Background service storing live notes locally as Markdown/JSON and exporting them
/// to configured external destinations (`notes-plan` 4.5, 5.3).
pub struct NotesService {
    data_dir: PathBuf,
    settings: SharedNotesSettings,
    runner: Arc<dyn CliRunner>,
    path_override: Option<OsString>,
    review_poll_s: Arc<AtomicU64>,
    queue: Arc<(Mutex<QueueState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl fmt::Debug for NotesService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotesService")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl NotesService {
    /// Starts the background worker using the real system CLI runner. Never blocks on CLIs.
    #[must_use]
    pub fn start(
        data_dir: PathBuf,
        settings: SharedNotesSettings,
        ui: Arc<dyn UiSink>,
        utc_offset: UtcOffset,
    ) -> Arc<NotesService> {
        Self::start_with_runner(
            data_dir,
            settings,
            ui,
            utc_offset,
            Arc::new(SystemCliRunner),
            None,
        )
    }

    /// Starts the background worker with an injected [`CliRunner`] and optional `PATH` override
    /// for deterministic testing (N-X10). Never blocks on CLIs.
    #[must_use]
    pub fn start_with_runner(
        data_dir: PathBuf,
        settings: SharedNotesSettings,
        ui: Arc<dyn UiSink>,
        utc_offset: UtcOffset,
        runner: Arc<dyn CliRunner>,
        path_override: Option<OsString>,
    ) -> Arc<NotesService> {
        let queue = Arc::new((
            Mutex::new(QueueState {
                events: VecDeque::new(),
                enqueued_seq: 0,
                processed_seq: 0,
                startup_done: false,
                shutdown_deadline: None,
                local_flushed: false,
                worker_done: false,
            }),
            Condvar::new(),
        ));

        let review_poll_s = Arc::new(AtomicU64::new(DEFAULT_REVIEW_POLL_S));
        let review_queue = ReviewQueue::with_runner(
            Arc::clone(&runner),
            ReviewStore::new(data_dir.clone()),
            settings.clone(),
            path_override.clone(),
        );

        let worker_ctx = WorkerContext {
            data_dir: data_dir.clone(),
            ui,
            utc_offset,
            runner: Arc::clone(&runner),
            path_override: path_override.clone(),
            cli_cache: CliCache::default(),
            review_queue,
            review_poll_s: Arc::clone(&review_poll_s),
            queue: Arc::clone(&queue),
            notes: BTreeMap::new(),
            current_note_id: None,
        };

        let handle = thread::Builder::new()
            .name("rtt-notes".to_string())
            .spawn(move || worker_ctx.run())
            .ok();

        if handle.is_none() {
            let (lock, cvar) = &*queue;
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.startup_done = true;
            guard.local_flushed = true;
            guard.worker_done = true;
            cvar.notify_all();
        }

        Arc::new(Self {
            data_dir,
            settings,
            runner,
            path_override,
            review_poll_s,
            queue,
            worker: Mutex::new(handle),
        })
    }

    /// Configures the periodic review polling interval in seconds (clamped to `60..=3600`).
    pub fn set_review_poll_s(&self, seconds: u64) {
        self.review_poll_s.store(
            seconds.clamp(MIN_REVIEW_POLL_S, MAX_REVIEW_POLL_S),
            Ordering::Relaxed,
        );
    }

    /// Returns the configured periodic review polling interval in seconds.
    #[must_use]
    pub fn review_poll_s(&self) -> u64 {
        self.review_poll_s.load(Ordering::Relaxed)
    }

    /// Constructs a [`ReviewQueue`] bound to this service's data directory, settings, and CLI runner.
    #[must_use]
    pub fn review_queue(&self) -> ReviewQueue {
        ReviewQueue::with_runner(
            Arc::clone(&self.runner),
            ReviewStore::new(self.data_dir.clone()),
            self.settings.clone(),
            self.path_override.clone(),
        )
    }

    /// Waits up to `timeout` for startup retries and all currently queued events to finish
    /// processing. Returns `true` if the worker became idle before `timeout`.
    #[must_use]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cvar) = &*self.queue;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target_seq = guard.enqueued_seq;
        while !(guard.startup_done && guard.processed_seq >= target_seq) && !guard.worker_done {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next_guard, _) = cvar
                .wait_timeout(guard, deadline.saturating_duration_since(now))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = next_guard;
        }
        guard.startup_done && guard.processed_seq >= target_seq
    }

    /// Flushes local writes, then pending exports for at most `wait`.
    pub fn shutdown(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        let (lock, cvar) = &*self.queue;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.shutdown_deadline.is_none() {
            guard.shutdown_deadline = Some(deadline);
            cvar.notify_all();
        }

        let effective_deadline = guard.shutdown_deadline.unwrap_or(deadline);
        while !guard.worker_done {
            let now = Instant::now();
            if now >= effective_deadline && guard.local_flushed {
                break;
            }
            let wait_for = if now < effective_deadline {
                effective_deadline.saturating_duration_since(now)
            } else {
                Duration::from_millis(50)
            };
            let (next_guard, _) = cvar
                .wait_timeout(guard, wait_for)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = next_guard;
        }
        let finished = guard.worker_done;
        drop(guard);

        if finished {
            let mut worker_slot = self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(handle) = worker_slot.take() {
                let _ = handle.join();
            }
        }
    }

    fn effective_path_var(&self) -> OsString {
        self.path_override
            .clone()
            .unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default())
    }
}

impl NoteSink for NotesService {
    fn send(&self, event: NoteEvent) {
        // Snapshot export target immediately on Started so mid-note settings changes
        // cannot race with an asynchronous worker queue (notes-plan 3.4).
        let item = match event {
            NoteEvent::Started {
                id,
                title,
                started_at,
            } => QueuedItem::Started {
                id,
                title,
                started_at,
                target: self.settings.snapshot().export,
            },
            other => QueuedItem::Other(other),
        };
        let (lock, cvar) = &*self.queue;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.shutdown_deadline.is_some() {
            return;
        }
        guard.enqueued_seq = guard.enqueued_seq.saturating_add(1);
        guard.events.push_back(item);
        cvar.notify_all();
    }
}

impl DestinationLister for NotesService {
    fn list(&self) -> (Vec<Destination>, Vec<String>) {
        let path_var = self.effective_path_var();
        list_destinations(self.runner.as_ref(), &path_var)
    }
}

impl ReviewDbLister for NotesService {
    fn list(&self) -> (Vec<ReviewDatabase>, Vec<String>) {
        // M0 stub: W2 implements Notion database discovery and Status schema validation in M1.
        (Vec::new(), Vec::new())
    }
}

impl ReviewTrigger for NotesService {
    fn check_now(&self) {
        let (lock, cvar) = &*self.queue;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.shutdown_deadline.is_some() {
            return;
        }
        guard.enqueued_seq = guard.enqueued_seq.saturating_add(1);
        guard.events.push_back(QueuedItem::CheckReviews);
        cvar.notify_all();
    }
}

struct WorkerContext {
    data_dir: PathBuf,
    ui: Arc<dyn UiSink>,
    utc_offset: UtcOffset,
    runner: Arc<dyn CliRunner>,
    path_override: Option<OsString>,
    cli_cache: CliCache,
    #[allow(dead_code)]
    review_queue: ReviewQueue,
    #[allow(dead_code)]
    review_poll_s: Arc<AtomicU64>,
    queue: Arc<(Mutex<QueueState>, Condvar)>,
    notes: BTreeMap<NoteId, NoteRecord>,
    current_note_id: Option<NoteId>,
}

impl WorkerContext {
    fn run(mut self) {
        self.retry_recent_notes_on_startup();

        let queue = Arc::clone(&self.queue);
        let (lock, cvar) = &*queue;
        {
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.startup_done = true;
            cvar.notify_all();
        }

        let shutdown_deadline = loop {
            let (item, deadline) = {
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                loop {
                    if let Some(ev) = guard.events.pop_front() {
                        break (Some(ev), guard.shutdown_deadline);
                    }
                    if let Some(d) = guard.shutdown_deadline {
                        guard.local_flushed = true;
                        cvar.notify_all();
                        break (None, Some(d));
                    }
                    guard = cvar
                        .wait(guard)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };

            match item {
                Some(ev) => {
                    // During shutdown, flush every queued local write first before running exports.
                    let run_export_now = deadline.is_none();
                    self.handle_item(ev, run_export_now);
                    let mut guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.processed_seq = guard.processed_seq.saturating_add(1);
                    cvar.notify_all();
                }
                None => break deadline,
            }
        };

        if let Some(deadline) = shutdown_deadline {
            self.flush_pending_exports_on_shutdown(deadline);
        }

        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.local_flushed = true;
        guard.worker_done = true;
        cvar.notify_all();
    }

    fn effective_path_var(&self) -> OsString {
        self.path_override
            .clone()
            .unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default())
    }

    fn current_shutdown_deadline(&self) -> Option<Instant> {
        let (lock, _) = &*self.queue;
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .shutdown_deadline
    }

    fn retry_recent_notes_on_startup(&mut self) {
        let files =
            scan_recent_note_json_files(&self.data_dir, SystemTime::now(), STARTUP_RETRY_MAX_AGE);
        if files.is_empty() {
            return;
        }
        let path_var = self.effective_path_var();
        for path in files {
            let deadline = self.current_shutdown_deadline();
            if deadline.is_some_and(|d| Instant::now() >= d) {
                break;
            }
            let mut record = match load_note_from_path(&path) {
                Ok(rec) => rec,
                Err(_) => {
                    log::warn!("notes startup scan skipped unreadable state file");
                    continue;
                }
            };
            if !record.has_pending_export() {
                continue;
            }

            let data_dir = self.data_dir.clone();
            let had_last_error = record.export.last_error.is_some();
            let mut persisted_progress = false;
            let outcome = flush_pending_export_with_cache(
                &mut record,
                self.utc_offset,
                self.runner.as_ref(),
                &path_var,
                deadline,
                Some(&mut self.cli_cache),
                |updated| {
                    persisted_progress = true;
                    if let Err(err) = save_note_json(&data_dir, updated) {
                        log::warn!("failed to persist note export progress: {err}");
                    }
                },
            );

            match outcome {
                ExportOutcome::Failed(err_msg) => {
                    if !record.export.failure_notified {
                        record.export.failure_notified = true;
                        let target = record.export.target.label();
                        self.ui
                            .send(UiUpdate::Notice(format_export_notice(&target, &err_msg)));
                    }
                    let _ = save_note_json(&self.data_dir, &record);
                }
                ExportOutcome::UpToDate => {
                    if !persisted_progress && had_last_error {
                        let _ = save_note_json(&self.data_dir, &record);
                    }
                }
                ExportOutcome::LocalOnly | ExportOutcome::DeadlineReached => {}
            }
        }
    }

    fn handle_item(&mut self, item: QueuedItem, run_export_now: bool) {
        match item {
            QueuedItem::Started {
                id,
                title,
                started_at,
                target,
            } => {
                let record = NoteRecord::new(id.clone(), title, started_at, target.clone());
                self.notes.insert(id.clone(), record);
                self.current_note_id = Some(id);
                if target == NotesExport::Off {
                    self.ui.send(UiUpdate::NotesExport(ExportState::Local));
                }
            }
            QueuedItem::Other(NoteEvent::Started { .. }) => {}
            QueuedItem::Other(NoteEvent::Keynotes { id, items }) => {
                if items.is_empty() {
                    return;
                }
                if !self.ensure_note_loaded(&id) {
                    log::warn!("received Keynotes for unknown note id");
                    return;
                }
                if let Some(rec) = self.notes.get_mut(&id) {
                    rec.push_keynotes(items);
                    if let Err(err) = save_note(&self.data_dir, rec, self.utc_offset) {
                        log::warn!("failed to save local note: {err}");
                    }
                }
                if run_export_now {
                    self.export_note(&id, None);
                }
            }
            QueuedItem::Other(NoteEvent::Summary { id, at, markdown }) => {
                if !self.ensure_note_loaded(&id) {
                    log::warn!("received Summary for unknown note id");
                    return;
                }
                if let Some(rec) = self.notes.get_mut(&id) {
                    rec.push_summary(at, markdown);
                    if let Err(err) = save_note(&self.data_dir, rec, self.utc_offset) {
                        log::warn!("failed to save local note: {err}");
                    }
                }
                if run_export_now {
                    self.export_note(&id, None);
                }
            }
            QueuedItem::Other(NoteEvent::Brief { .. }) => {
                // M0 stub: W2 implements local brief saving, ReviewQueue::propose, and UI push in M1.
            }
            QueuedItem::CheckReviews => {
                // M0 stub: W2 implements ReviewQueue::sync and UI push in M1.
            }
            QueuedItem::Other(NoteEvent::Ended { id }) => {
                let has_content = self
                    .notes
                    .get(&id)
                    .is_some_and(|rec| !rec.blocks.is_empty());
                if !has_content {
                    // 3.1: Notes with neither keynotes nor summary create no files or exports.
                    self.notes.remove(&id);
                    if self.current_note_id.as_ref() == Some(&id) {
                        self.current_note_id = None;
                    }
                    return;
                }
                if let Some(rec) = self.notes.get_mut(&id) {
                    rec.ended = true;
                    if let Err(err) = save_note_json(&self.data_dir, rec) {
                        log::warn!("failed to persist ended note state: {err}");
                    }
                }
                if run_export_now {
                    self.export_note(&id, None);
                    if self.current_note_id.as_ref() == Some(&id) {
                        self.current_note_id = None;
                    }
                }
            }
        }
    }

    fn ensure_note_loaded(&mut self, id: &NoteId) -> bool {
        if self.notes.contains_key(id) {
            return true;
        }
        let path = note_json_path(&self.data_dir, id);
        if let Ok(rec) = load_note_from_path(&path) {
            self.notes.insert(id.clone(), rec);
            return true;
        }
        false
    }

    fn export_note(&mut self, id: &NoteId, deadline: Option<Instant>) {
        let is_current = self.current_note_id.as_ref() == Some(id);
        let path_var = self.effective_path_var();
        let data_dir = self.data_dir.clone();
        let utc_offset = self.utc_offset;

        let Some(rec) = self.notes.get_mut(id) else {
            return;
        };
        if rec.blocks.is_empty() {
            return;
        }

        let had_last_error = rec.export.last_error.is_some();
        let mut persisted_progress = false;
        let outcome = flush_pending_export_with_cache(
            rec,
            utc_offset,
            self.runner.as_ref(),
            &path_var,
            deadline,
            Some(&mut self.cli_cache),
            |updated| {
                persisted_progress = true;
                if let Err(err) = save_note_json(&data_dir, updated) {
                    log::warn!("failed to persist note export progress: {err}");
                }
            },
        );

        let target_label = rec.export.target.label();
        match outcome {
            ExportOutcome::LocalOnly => {
                if is_current {
                    self.ui.send(UiUpdate::NotesExport(ExportState::Local));
                }
            }
            ExportOutcome::UpToDate => {
                if !persisted_progress && had_last_error {
                    let _ = save_note_json(&data_dir, rec);
                }
                if is_current {
                    self.ui.send(UiUpdate::NotesExport(ExportState::Saved {
                        target: target_label,
                    }));
                }
            }
            ExportOutcome::Failed(err_msg) => {
                if !rec.export.failure_notified {
                    rec.export.failure_notified = true;
                    self.ui.send(UiUpdate::Notice(format_export_notice(
                        &target_label,
                        &err_msg,
                    )));
                }
                let _ = save_note_json(&data_dir, rec);
                if is_current {
                    self.ui.send(UiUpdate::NotesExport(ExportState::Pending {
                        target: target_label,
                        message: err_msg,
                    }));
                }
            }
            ExportOutcome::DeadlineReached => {}
        }
    }

    fn flush_pending_exports_on_shutdown(&mut self, deadline: Instant) {
        let ids: Vec<NoteId> = self.notes.keys().cloned().collect();
        for id in ids {
            if Instant::now() >= deadline {
                break;
            }
            let pending = self
                .notes
                .get(&id)
                .is_some_and(NoteRecord::has_pending_export);
            if pending {
                self.export_note(&id, Some(deadline));
            }
        }
    }
}
