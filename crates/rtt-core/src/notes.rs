//! Shared contracts for live notes, meeting summaries, and export destinations
//! (`notes-plan` section 4.1).

use std::fmt;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::{CancelToken, Lang, LlmError, Speaker, Timestamp, Usage};

/// Upper bound on transcript characters in one summary request (`notes-plan` 3.3).
pub const NOTES_MAX_TRANSCRIPT_CHARS: usize = 300_000;

/// One notes document (one live segment): local start time `YYYYMMDD-HHMMSS`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NoteId(pub String);

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One closed caption sentence used for notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteLine {
    /// UTC timestamp when the sentence was closed.
    pub at: Timestamp,
    /// Optional speaker attribution when microphone attribution is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Closed caption text.
    pub text: String,
}

/// One live key point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keynote {
    /// Timestamp of the last sentence in the batch that produced this key point.
    pub at: Timestamp,
    /// Single key point text without list markers.
    pub text: String,
}

/// Input payload for generating incremental live key points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeynoteRequest {
    /// Key points already written for this note, oldest first (at most 40).
    pub existing: Vec<String>,
    /// Closed sentences since the previous update, oldest first.
    pub lines: Vec<NoteLine>,
    /// Language the notes are written in (the translation target).
    pub target: Lang,
}

/// Output of a live key points generation call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeynoteOutput {
    /// New key points only, 0..=5 items, without list markers.
    pub items: Vec<String>,
    /// Token usage reported by the provider.
    pub usage: Usage,
}

/// Input payload for generating a one-page Markdown meeting summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryRequest {
    /// Note title (e.g. `RTT YYYY-MM-DD HH:MM`).
    pub title: String,
    /// All key points recorded for this note, oldest first.
    pub keynotes: Vec<String>,
    /// Closed sentences included in the summary, oldest first.
    pub lines: Vec<NoteLine>,
    /// True when the oldest lines were dropped to fit [`NOTES_MAX_TRANSCRIPT_CHARS`].
    pub truncated: bool,
    /// Language the summary is written in (the translation target).
    pub target: Lang,
}

/// Output of a meeting summary generation call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryOutput {
    /// Trimmed Markdown body (level-2 headings at most).
    pub markdown: String,
    /// Token usage reported by the provider.
    pub usage: Usage,
}

/// Synchronous notes generator; runs on a worker thread.
pub trait NoteTaker: Send + Sync {
    /// Generates new incremental key points from recent closed lines.
    fn keynotes(
        &self,
        req: &KeynoteRequest,
        cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError>;

    /// Generates a streaming summary; `on_delta` receives the full accumulated text so far.
    fn summarize(
        &self,
        req: &SummaryRequest,
        on_delta: &mut dyn FnMut(&str),
        cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError>;
}

/// Always returns `Err(LlmError::MissingKey)`. Default for tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullNoteTaker;

impl NoteTaker for NullNoteTaker {
    fn keynotes(
        &self,
        _req: &KeynoteRequest,
        _cancel: &CancelToken,
    ) -> Result<KeynoteOutput, LlmError> {
        Err(LlmError::MissingKey)
    }

    fn summarize(
        &self,
        _req: &SummaryRequest,
        _on_delta: &mut dyn FnMut(&str),
        _cancel: &CancelToken,
    ) -> Result<SummaryOutput, LlmError> {
        Err(LlmError::MissingKey)
    }
}

/// Events from the pipeline to the notes store/exporter, in order per note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteEvent {
    /// Emitted once immediately before the first keynote or summary of a note.
    Started {
        /// Unique note identifier.
        id: NoteId,
        /// Human-readable note title.
        title: String,
        /// UTC timestamp of the first closed sentence in this note.
        started_at: Timestamp,
    },
    /// Appends one batch of newly generated key points to a note.
    Keynotes {
        /// Target note identifier.
        id: NoteId,
        /// Newly produced key points in order.
        items: Vec<Keynote>,
    },
    /// Appends a completed summary to a note.
    Summary {
        /// Target note identifier.
        id: NoteId,
        /// UTC timestamp when the summary completed.
        at: Timestamp,
        /// Trimmed Markdown summary body.
        markdown: String,
    },
    /// Marks the end of a note segment (after segment clear or shutdown).
    Ended {
        /// Target note identifier.
        id: NoteId,
    },
}

/// Non-blocking receiver of [`NoteEvent`] values. Callable from any thread.
pub trait NoteSink: Send + Sync {
    /// Enqueues `event` without blocking the caller.
    fn send(&self, event: NoteEvent);
}

/// Drops every [`NoteEvent`].
#[derive(Debug, Default, Clone, Copy)]
pub struct NullNoteSink;

impl NoteSink for NullNoteSink {
    fn send(&self, _event: NoteEvent) {}
}

/// Current state of summary generation for the active note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SummaryState {
    /// No summary has been requested or generated yet.
    #[default]
    Idle,
    /// Summary is currently streaming from the LLM.
    Generating {
        /// Full accumulated summary text received so far.
        text: String,
    },
    /// Summary finished successfully.
    Done {
        /// UTC timestamp when the summary completed.
        at: Timestamp,
        /// Trimmed Markdown summary body.
        markdown: String,
    },
    /// Summary request failed or had no captions to summarize.
    Failed {
        /// User-facing failure message.
        message: String,
    },
}

/// Snapshot of the current note for the Notes tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesView {
    /// `None` until the first closed sentence of the segment.
    pub id: Option<NoteId>,
    /// Human-readable note title.
    pub title: String,
    /// Closed sentences in this note so far.
    pub lines: usize,
    /// Accumulated key points for this note, oldest first.
    pub keynotes: Vec<Keynote>,
    /// `true` while a keynote request is in flight.
    pub updating: bool,
    /// Current summary state for this note.
    pub summary: SummaryState,
}

/// Export status of the current note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportState {
    /// Export is off; the local file is up to date.
    Local,
    /// Local and remote export destination are up to date.
    Saved {
        /// Display label of the export target.
        target: String,
    },
    /// Remote export failed and will be retried later.
    Pending {
        /// Display label of the export target.
        target: String,
        /// Short sanitized failure explanation.
        message: String,
    },
}

/// Export destination stored in `config.json` as `notes_export`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "kebab-case")]
pub enum NotesExport {
    /// Local Markdown files only (default).
    #[default]
    Off,
    /// Export into an Obsidian vault via `@bitefoundry/obsidian`.
    Obsidian {
        /// CLI vault identifier.
        vault: String,
        /// Human-readable vault name shown in the UI.
        vault_name: String,
        /// Vault subfolder name (default `"RTT"`).
        folder: String,
    },
    /// Export under a Notion parent page via `@bitefoundry/notion`.
    Notion {
        /// Notion parent page identifier.
        parent: String,
        /// Human-readable parent page title shown in the UI.
        parent_title: String,
    },
}

impl NotesExport {
    /// Returns `"Off"`, `"Obsidian · {vault_name}"`, or `"Notion · {parent_title}"` (N-C11).
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Off => "Off".to_string(),
            Self::Obsidian { vault_name, .. } => format!("Obsidian · {vault_name}"),
            Self::Notion { parent_title, .. } => format!("Notion · {parent_title}"),
        }
    }
}

/// One selectable export destination returned by [`DestinationLister`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    /// Concrete export configuration stored when selected.
    pub export: NotesExport,
    /// User-facing display label.
    pub label: String,
}

/// Lists export destinations. Blocking (runs CLIs): call off the UI thread.
pub trait DestinationLister: Send + Sync {
    /// Returns available destinations and short user-facing problems (N-C12).
    fn list(&self) -> (Vec<Destination>, Vec<String>);
}

/// Runtime notes preferences shared between settings, pipeline, and exporter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSettings {
    /// Whether automatic live keynotes are enabled.
    pub enabled: bool,
    /// Whether clearing the live view triggers an automatic summary when eligible.
    pub auto_summary: bool,
    /// Active export destination applied when a new note starts.
    pub export: NotesExport,
}

/// Hot-swappable [`NotesSettings`] shared by settings, pipeline, and exporter.
#[derive(Debug, Clone)]
pub struct SharedNotesSettings {
    inner: Arc<RwLock<NotesSettings>>,
}

impl SharedNotesSettings {
    /// Creates a new shared settings wrapper initialized to `settings`.
    #[must_use]
    pub fn new(settings: NotesSettings) -> Self {
        Self {
            inner: Arc::new(RwLock::new(settings)),
        }
    }

    /// Returns a cloned snapshot of the current [`NotesSettings`].
    #[must_use]
    pub fn snapshot(&self) -> NotesSettings {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Updates whether automatic live keynotes are enabled.
    pub fn set_enabled(&self, on: bool) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.enabled = on;
    }

    /// Updates the export destination used for subsequent notes.
    pub fn set_export(&self, export: NotesExport) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.export = export;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ModelPurpose, UiCommand, UiUpdate, CONTRACT_VERSION};

    #[test]
    fn nt1_notes_export_serde_and_labels() {
        assert_eq!(NOTES_MAX_TRANSCRIPT_CHARS, 300_000);
        assert_eq!(CONTRACT_VERSION, 6);
        assert_eq!(NotesExport::default(), NotesExport::Off);
        assert_eq!(NotesExport::Off.label(), "Off");
        assert_eq!(
            serde_json::to_string(&NotesExport::Off).unwrap(),
            r#"{"target":"off"}"#
        );
        assert_eq!(
            serde_json::from_str::<NotesExport>(r#"{"target":"off"}"#).unwrap(),
            NotesExport::Off
        );

        let obsidian = NotesExport::Obsidian {
            vault: "vault-1".to_string(),
            vault_name: "Personal".to_string(),
            folder: "RTT".to_string(),
        };
        assert_eq!(obsidian.label(), "Obsidian · Personal");
        let obs_json = serde_json::to_string(&obsidian).unwrap();
        assert_eq!(
            obs_json,
            r#"{"target":"obsidian","vault":"vault-1","vault_name":"Personal","folder":"RTT"}"#
        );
        assert_eq!(
            serde_json::from_str::<NotesExport>(&obs_json).unwrap(),
            obsidian
        );

        let notion = NotesExport::Notion {
            parent: "page-42".to_string(),
            parent_title: "Meeting Hub".to_string(),
        };
        assert_eq!(notion.label(), "Notion · Meeting Hub");
        let not_json = serde_json::to_string(&notion).unwrap();
        assert_eq!(
            not_json,
            r#"{"target":"notion","parent":"page-42","parent_title":"Meeting Hub"}"#
        );
        assert_eq!(
            serde_json::from_str::<NotesExport>(&not_json).unwrap(),
            notion
        );
    }

    #[test]
    fn nt1_shared_notes_settings_and_defaults() {
        assert_eq!(SummaryState::default(), SummaryState::Idle);
        let view = NotesView::default();
        assert_eq!(view.id, None);
        assert!(view.title.is_empty());
        assert_eq!(view.lines, 0);
        assert!(view.keynotes.is_empty());
        assert!(!view.updating);
        assert_eq!(view.summary, SummaryState::Idle);

        let shared = SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: true,
            export: NotesExport::Off,
        });
        let handle = shared.clone();
        assert!(handle.snapshot().enabled);
        assert!(handle.snapshot().auto_summary);
        assert_eq!(handle.snapshot().export, NotesExport::Off);

        handle.set_enabled(false);
        assert!(!shared.snapshot().enabled);

        let dest = NotesExport::Obsidian {
            vault: "v".to_string(),
            vault_name: "Vault".to_string(),
            folder: "RTT".to_string(),
        };
        shared.set_export(dest.clone());
        assert_eq!(handle.snapshot().export, dest);
    }

    #[test]
    fn nt1_null_implementations_and_contract_roundtrip() {
        let cancel = CancelToken::new();
        let kn_req = KeynoteRequest {
            existing: vec!["Earlier point".to_string()],
            lines: vec![NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Them),
                text: "Let us finalize the schedule.".to_string(),
            }],
            target: Lang::Ko,
        };
        assert_eq!(
            NullNoteTaker.keynotes(&kn_req, &cancel),
            Err(LlmError::MissingKey)
        );

        let sum_req = SummaryRequest {
            title: "RTT 2026-11-27 12:00".to_string(),
            keynotes: vec!["Point one".to_string()],
            lines: kn_req.lines.clone(),
            truncated: false,
            target: Lang::Ko,
        };
        assert_eq!(
            NullNoteTaker.summarize(&sum_req, &mut |_| {}, &cancel),
            Err(LlmError::MissingKey)
        );

        let id = NoteId("20261127-120000".to_string());
        let events = [
            NoteEvent::Started {
                id: id.clone(),
                title: "RTT 2026-11-27 12:00".to_string(),
                started_at: Timestamp::from_millis(1_000),
            },
            NoteEvent::Keynotes {
                id: id.clone(),
                items: vec![Keynote {
                    at: Timestamp::from_millis(2_000),
                    text: "Schedule agreed".to_string(),
                }],
            },
            NoteEvent::Summary {
                id: id.clone(),
                at: Timestamp::from_millis(3_000),
                markdown: "## Overview\nDone.".to_string(),
            },
            NoteEvent::Ended { id },
        ];
        for ev in events {
            let json = serde_json::to_string(&ev).unwrap();
            assert_eq!(serde_json::from_str::<NoteEvent>(&json).unwrap(), ev);
            NullNoteSink.send(ev);
        }

        let cmd = UiCommand::RequestSummary;
        let cmd_json = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<UiCommand>(&cmd_json).unwrap(), cmd);

        let upd_notes = UiUpdate::Notes(NotesView::default());
        let upd_notes_json = serde_json::to_string(&upd_notes).unwrap();
        assert_eq!(
            serde_json::from_str::<UiUpdate>(&upd_notes_json).unwrap(),
            upd_notes
        );

        let upd_exp = UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Vault".to_string(),
        });
        let upd_exp_json = serde_json::to_string(&upd_exp).unwrap();
        assert_eq!(
            serde_json::from_str::<UiUpdate>(&upd_exp_json).unwrap(),
            upd_exp
        );

        let purpose_json = serde_json::to_string(&ModelPurpose::Notes).unwrap();
        assert_eq!(
            serde_json::from_str::<ModelPurpose>(&purpose_json).unwrap(),
            ModelPurpose::Notes
        );

        fn _assert_note_taker(_: Arc<dyn NoteTaker>) {}
        fn _assert_note_sink(_: Arc<dyn NoteSink>) {}
        fn _assert_destination_lister(_: Arc<dyn DestinationLister>) {}
    }
}
