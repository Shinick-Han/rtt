//! Meeting brief review workflow contracts and M0 skeleton (`review-plan` sections 4.2, 5.3).
//!
//! M0 defines all persisted types, the [`ReviewStore`] and [`ReviewQueue`] skeletons,
//! [`render_brief_markdown`], and the UI-push helpers used by `NotesService` so W2 can
//! implement the review lifecycle in M1 without changing any public contract.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rtt_core::{
    BriefOutput, NoteId, ReviewState, ReviewStatus, SharedNotesSettings, Timestamp, UiSink,
    UiUpdate,
};
use serde::{Deserialize, Serialize};

use crate::cli::{CliRunner, SystemCliRunner};
use crate::storage::{notes_dir, safe_note_stem, NotesStorageError};

/// File name of the persisted proposal index under `<data_dir>/notes/`.
pub const REVIEWS_FILE_NAME: &str = "reviews.json";

/// Lock file name held while syncing pending proposals (`review-plan` R-S3).
pub const REVIEWS_LOCK_FILE_NAME: &str = "reviews.json.lock";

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
    /// M0 stub: returns an empty list without touching disk.
    pub fn load(&self) -> Result<Vec<Proposal>, NotesStorageError> {
        Ok(Vec::new())
    }

    /// Atomically saves tracked proposals to `<data_dir>/notes/reviews.json`.
    ///
    /// M0 stub: no-op.
    pub fn save(&self, _proposals: &[Proposal]) -> Result<(), NotesStorageError> {
        Ok(())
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

    /// Saves a brief locally and proposes it to the configured review destination (R-6..R-9).
    ///
    /// M0 stub: performs no I/O and returns [`ReviewState::Idle`].
    #[must_use]
    pub fn propose(
        &self,
        _id: &NoteId,
        _title: &str,
        _at: Timestamp,
        _brief: &BriefOutput,
    ) -> ReviewState {
        ReviewState::Idle
    }

    /// Checks tracked pending proposals and performs merges/rejections (R-10..R-15).
    ///
    /// M0 stub: performs no I/O and returns an empty change list.
    #[must_use]
    pub fn sync(&self) -> Vec<(NoteId, ReviewState)> {
        Vec::new()
    }

    /// Returns the number of proposals currently awaiting user approval.
    ///
    /// M0 stub: returns `0`.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        0
    }
}

/// Renders a meeting brief into its Markdown review document (`review-plan` 3.1 R-5, 4.2).
///
/// M0 stub: returns an empty string.
#[must_use]
pub fn render_brief_markdown(
    _title: &str,
    _note_id: &NoteId,
    _at: Timestamp,
    _brief: &BriefOutput,
    _merge_target: &str,
    _source_link: Option<&str>,
) -> String {
    String::new()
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use rtt_core::{NotesExport, NotesSettings};

    use super::*;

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
    fn m0_proposal_serde_and_stub_contract() {
        let proposal = Proposal {
            note_id: NoteId("20261127-120000".to_string()),
            title: "RTT 2026-11-27 12:00".to_string(),
            created: Timestamp::from_millis(1_700_000_000_000),
            backend: ProposalBackend::Obsidian {
                vault: "v1".to_string(),
                path: "RTT/Review/RTT 2026-11-27 12-00 — Brief.md".to_string(),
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

        let store = ReviewStore::new(PathBuf::from("data"));
        assert_eq!(
            store.path(),
            PathBuf::from("data").join("notes").join("reviews.json")
        );
        assert_eq!(
            store.lock_path(),
            PathBuf::from("data")
                .join("notes")
                .join("reviews.json.lock")
        );
        assert!(store.load().unwrap().is_empty());
        store.save(&[proposal]).unwrap();

        let settings = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            export: NotesExport::Off,
            review: true,
        });
        let queue = ReviewQueue::new(store, settings);
        let id = NoteId("20261127-120000".to_string());
        assert_eq!(
            queue.propose(
                &id,
                "RTT 2026-11-27 12:00",
                Timestamp::from_millis(1_000),
                &BriefOutput::default()
            ),
            ReviewState::Idle
        );
        assert!(queue.sync().is_empty());
        assert_eq!(queue.pending_count(), 0);
        assert!(render_brief_markdown(
            "RTT 2026-11-27 12:00",
            &id,
            Timestamp::from_millis(1_000),
            &BriefOutput::default(),
            "RTT/Decisions",
            None,
        )
        .is_empty());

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
}
