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
    format_export_notice, format_item_mutation_notice, format_notion_list_problem,
    format_obsidian_list_problem, list_destinations, ItemMutationAction, DEFAULT_OBSIDIAN_FOLDER,
    PROBLEM_NOTION_NOT_FOUND, PROBLEM_OBSIDIAN_NOT_FOUND,
};
pub use format::{
    demote_summary_headings, filename_safe_title, format_keynote_content, format_keynote_line,
    format_local_hhmm, next_export_chunk, note_record_has_content, note_record_last_activity_at,
    note_record_to_view, render_body, render_local_markdown, render_summary_block, split_chunks,
    EditedNoteItem, NoteBlock, NoteExportRecord, NoteRecord, RemovedNoteItem, KEY_POINTS_HEADING,
    OBSIDIAN_MAX_CHUNK_CHARS, SUMMARY_HEADING_PREFIX,
};
pub use review::{
    format_notion_db_list_problem, list_review_databases, note_brief_md_path,
    render_brief_markdown, render_notion_brief_markdown, run_merge_reviews, send_review_state,
    send_review_status, send_review_update, validate_obsidian_rel_path, Proposal, ProposalBackend,
    ProposalStatus, ReviewLockGuard, ReviewQueue, ReviewStore, SyncOutcome, REVIEWS_FILE_NAME,
    REVIEWS_LOCK_FILE_NAME, STALE_LOCK_AGE,
};
pub use storage::{
    load_note_from_path, load_previous_note, load_previous_note_record, note_json_path,
    note_md_path, notes_dir, safe_note_stem, save_note, save_note_json,
    scan_recent_note_json_files, NotesStorageError, PREVIOUS_NOTE_MAX_AGE_MS,
    STARTUP_RETRY_MAX_AGE,
};

use exporter::{
    flush_pending_export_with_cache, sync_remote_item_mutation, CliCache, ExportOutcome,
    RemoteItemMutation, RemoteMutationKind,
};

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
            consecutive_review_failures: 0,
            review_failure_notified: false,
            queue: Arc::clone(&queue),
            notes: BTreeMap::new(),
            current_note_id: None,
            pending_remote_mutations: Vec::new(),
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
        let (_, cvar) = &*self.queue;
        cvar.notify_all();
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
        let path_var = self.effective_path_var();
        list_review_databases(self.runner.as_ref(), &path_var)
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
    review_queue: ReviewQueue,
    review_poll_s: Arc<AtomicU64>,
    consecutive_review_failures: u32,
    review_failure_notified: bool,
    queue: Arc<(Mutex<QueueState>, Condvar)>,
    notes: BTreeMap<NoteId, NoteRecord>,
    current_note_id: Option<NoteId>,
    pending_remote_mutations: Vec<RemoteItemMutation>,
}

enum NextWork {
    Item(QueuedItem, Option<Instant>),
    PeriodicReviewSync,
    Shutdown(Option<Instant>),
}

impl WorkerContext {
    fn run(mut self) {
        self.retry_recent_notes_on_startup();
        if self.review_queue.store().path().exists() && self.current_shutdown_deadline().is_none() {
            self.sync_reviews();
        }
        let mut last_review_sync = Instant::now();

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
            let next = {
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                loop {
                    if let Some(ev) = guard.events.pop_front() {
                        break NextWork::Item(ev, guard.shutdown_deadline);
                    }
                    if let Some(d) = guard.shutdown_deadline {
                        guard.local_flushed = true;
                        cvar.notify_all();
                        break NextWork::Shutdown(Some(d));
                    }
                    let poll_interval =
                        Duration::from_secs(self.review_poll_s.load(Ordering::Relaxed).max(1));
                    let elapsed = last_review_sync.elapsed();
                    if elapsed >= poll_interval {
                        break NextWork::PeriodicReviewSync;
                    }
                    let wait_for = poll_interval.saturating_sub(elapsed);
                    let (next_guard, _) = cvar
                        .wait_timeout(guard, wait_for)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard = next_guard;
                }
            };

            match next {
                NextWork::Item(ev, deadline) => {
                    let is_check_reviews = matches!(ev, QueuedItem::CheckReviews);
                    // During shutdown, flush every queued local write first before running exports.
                    let run_export_now = deadline.is_none();
                    self.handle_item(ev, run_export_now);
                    if is_check_reviews && run_export_now {
                        last_review_sync = Instant::now();
                    }
                    let mut guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.processed_seq = guard.processed_seq.saturating_add(1);
                    cvar.notify_all();
                }
                NextWork::PeriodicReviewSync => {
                    self.sync_reviews();
                    last_review_sync = Instant::now();
                }
                NextWork::Shutdown(deadline) => break deadline,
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
            QueuedItem::Other(NoteEvent::Resumed { id }) => {
                if !self.ensure_note_loaded(&id) {
                    log::warn!("received Resumed for unknown note id");
                    return;
                }
                let is_local = if let Some(rec) = self.notes.get_mut(&id) {
                    rec.ended = false;
                    if let Err(err) = save_note_json(&self.data_dir, rec) {
                        log::warn!("failed to persist resumed note state: {err}");
                    }
                    rec.export.target == NotesExport::Off
                } else {
                    false
                };
                self.current_note_id = Some(id);
                if is_local {
                    self.ui.send(UiUpdate::NotesExport(ExportState::Local));
                }
            }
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
            QueuedItem::Other(NoteEvent::Brief { id, at, brief }) => {
                let _ = self.ensure_note_loaded(&id);
                let title = self
                    .notes
                    .get(&id)
                    .map(|rec| rec.title.clone())
                    .unwrap_or_else(|| id.0.clone());
                if run_export_now {
                    let state = self.review_queue.propose(&id, &title, at, &brief);
                    let pending = self.review_queue.pending_count();
                    send_review_update(self.ui.as_ref(), id, state, pending);
                } else if !brief.is_empty() {
                    if let Err(err) = self.review_queue.save_local_brief(&id, &title, at, &brief) {
                        log::warn!("failed to save local brief during shutdown: {err}");
                    }
                }
            }
            QueuedItem::CheckReviews => {
                if run_export_now {
                    self.sync_reviews();
                }
            }
            QueuedItem::Other(NoteEvent::ItemRemoved { id, at, text }) => {
                self.handle_item_removed(id, at, text, run_export_now);
            }
            QueuedItem::Other(NoteEvent::ItemEdited {
                id,
                at,
                old_text,
                new_text,
            }) => {
                self.handle_item_edited(id, at, old_text, new_text, run_export_now);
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

    fn handle_item_removed(
        &mut self,
        id: NoteId,
        at: rtt_core::Timestamp,
        text: String,
        run_export_now: bool,
    ) {
        if !self.ensure_note_loaded(&id) {
            log::warn!("received ItemRemoved for unknown note id");
            return;
        }
        let remote_mutation = {
            let Some(rec) = self.notes.get_mut(&id) else {
                return;
            };
            let Some(removed) = rec.remove_item(at, &text, self.utc_offset) else {
                log::warn!("received ItemRemoved for missing keynote item");
                return;
            };
            if let Err(err) = save_note(&self.data_dir, rec, self.utc_offset) {
                log::warn!("failed to save local note after removal: {err}");
            }
            if removed.was_exported
                && rec.export.target != NotesExport::Off
                && rec.export.remote_handle.is_some()
            {
                Some(RemoteItemMutation {
                    target: rec.export.target.clone(),
                    remote_handle: rec.export.remote_handle.clone(),
                    kind: RemoteMutationKind::Remove {
                        old_line: removed.line,
                        old_content: removed.content,
                    },
                })
            } else {
                None
            }
        };

        if let Some(mutation) = remote_mutation {
            if run_export_now {
                self.apply_remote_mutation(&mutation, None);
            } else {
                self.pending_remote_mutations.push(mutation);
            }
        }
    }

    fn handle_item_edited(
        &mut self,
        id: NoteId,
        at: rtt_core::Timestamp,
        old_text: String,
        new_text: String,
        run_export_now: bool,
    ) {
        if !self.ensure_note_loaded(&id) {
            log::warn!("received ItemEdited for unknown note id");
            return;
        }
        let remote_mutation = {
            let Some(rec) = self.notes.get_mut(&id) else {
                return;
            };
            let Some(edited) = rec.edit_item(at, &old_text, &new_text, self.utc_offset) else {
                log::warn!("received ItemEdited for missing keynote item");
                return;
            };
            if let Err(err) = save_note(&self.data_dir, rec, self.utc_offset) {
                log::warn!("failed to save local note after edit: {err}");
            }
            if edited.was_exported
                && (edited.old_line != edited.new_line || edited.old_content != edited.new_content)
                && rec.export.target != NotesExport::Off
                && rec.export.remote_handle.is_some()
            {
                Some(RemoteItemMutation {
                    target: rec.export.target.clone(),
                    remote_handle: rec.export.remote_handle.clone(),
                    kind: RemoteMutationKind::Edit {
                        old_line: edited.old_line,
                        new_line: edited.new_line,
                        old_content: edited.old_content,
                        new_content: edited.new_content,
                    },
                })
            } else {
                None
            }
        };

        if let Some(mutation) = remote_mutation {
            if run_export_now {
                self.apply_remote_mutation(&mutation, None);
            } else {
                self.pending_remote_mutations.push(mutation);
            }
        }
    }

    fn apply_remote_mutation(&mut self, mutation: &RemoteItemMutation, deadline: Option<Instant>) {
        let path_var = self.effective_path_var();
        if let Err(err_msg) = sync_remote_item_mutation(
            mutation,
            self.runner.as_ref(),
            &path_var,
            deadline,
            Some(&mut self.cli_cache),
        ) {
            self.ui.send(UiUpdate::Notice(format_item_mutation_notice(
                mutation.kind.action(),
                &mutation.target,
                &err_msg,
            )));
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

    fn sync_reviews(&mut self) {
        let outcome = self.review_queue.sync_detailed();
        let mut first_failure_msg: Option<String> = None;

        for (id, state) in outcome.changes {
            if first_failure_msg.is_none() {
                if let rtt_core::ReviewState::Failed { ref message } = state {
                    first_failure_msg = Some(message.clone());
                }
            }
            send_review_state(self.ui.as_ref(), id, state);
        }

        if !outcome.skipped_locked {
            send_review_status(self.ui.as_ref(), outcome.pending);
            if outcome.failed > 0 {
                self.consecutive_review_failures =
                    self.consecutive_review_failures.saturating_add(1);
                if self.consecutive_review_failures >= 2 && !self.review_failure_notified {
                    self.review_failure_notified = true;
                    let msg = first_failure_msg.unwrap_or_else(|| "review sync failed".to_string());
                    self.ui
                        .send(UiUpdate::Notice(format!("Brief failed: {msg}")));
                }
            } else {
                self.consecutive_review_failures = 0;
                self.review_failure_notified = false;
            }
        }
    }

    fn flush_pending_exports_on_shutdown(&mut self, deadline: Instant) {
        let mutations = std::mem::take(&mut self.pending_remote_mutations);
        for mutation in mutations {
            if Instant::now() >= deadline {
                break;
            }
            self.apply_remote_mutation(&mutation, Some(deadline));
        }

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
