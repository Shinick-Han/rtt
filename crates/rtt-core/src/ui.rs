//! UI update and command contract (W4 <-> W3).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    Annotation, ExportState, Lang, NoteId, NotesView, ReplyOutput, ReviewState, ReviewStatus,
    SentenceId, SourceStatus, Timestamp,
};

/// Identifier of a Say compose request, incrementing from 1 within a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComposeId(pub u64);

impl ComposeId {
    /// Returns the next sequential compose identifier.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl fmt::Display for ComposeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Lifecycle state of a single Say compose translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComposeState {
    /// Translation request is in flight.
    Translating,
    /// Translation succeeded.
    Done {
        /// Translated text in the conversation language.
        text: String,
        /// Target language the text was translated into.
        target: Lang,
    },
    /// Translation failed or could not be dispatched.
    Failed {
        /// User-facing failure message.
        message: String,
    },
}

/// Display state of a single caption log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntryState {
    /// Sentence is still open and not yet translated.
    Open,
    /// Translation request is in flight.
    Translating,
    /// Translation succeeded.
    Done,
    /// Translation failed after retry.
    Failed,
}

/// Who said a caption sentence. Set only when speaker attribution is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Speaker {
    /// Heard through the system output (the other side).
    Them,
    /// Captured by the user's microphone.
    Me,
    /// Attribution ran but could not decide.
    Unknown,
}

/// One row shown in the caption/translation history panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Sentence identifier.
    pub id: SentenceId,
    /// UTC timestamp of the sentence.
    pub at: Timestamp,
    /// Original source text.
    pub source: String,
    /// Translated text if available.
    pub translation: Option<String>,
    /// Current lifecycle state of this entry.
    pub state: EntryState,
    /// Speaker attribution; `None` when attribution is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Language the sentence was heard in (the `heard` value when the sentence first
    /// appeared); `None` if unknown. Stored, not displayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
    /// Display label of the other-side speaker (`"Speaker 1"`, `"Alice"`, `"Alice?"`);
    /// `None` when diarization is off or has not labelled this sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_label: Option<String>,
}

/// One other-side speaker detected in the current live session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerSummary {
    /// Session-local cluster identifier.
    pub cluster_id: u32,
    /// Display label (`"Speaker 1"`, `"Alice"`, `"Alice?"`).
    pub label: String,
    /// True when the label is a tentative profile match.
    pub tentative: bool,
    /// Most recent sentence text attributed to this speaker.
    pub sample_text: String,
}

/// State of the reply suggestion panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplyState {
    /// Waiting for user trigger; displays guidance copy.
    Idle,
    /// Streaming in progress; contains full text received so far.
    Generating {
        /// Full accumulated reply text received so far.
        text: String,
    },
    /// Completed reply suggestion output.
    Done(ReplyOutput),
    /// Reply generation failed or had no recent captions.
    Failed {
        /// User-facing failure message.
        message: String,
    },
}

/// Periodic usage and cost summary pushed to the UI once per second.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatsSnapshot {
    /// Accumulated cost in the current app session (USD).
    pub session_usd: f64,
    /// Accumulated cost for the current local day (USD).
    pub today_usd: f64,
    /// Extrapolated hourly spend rate based on the last 5 minutes (USD/hr).
    pub hourly_usd: f64,
    /// True if the most recently recorded usage had a model without configured pricing.
    pub unpriced_model_seen: bool,
    /// Total completed translation calls in this session.
    pub translate_calls: u64,
    /// Total input tokens consumed in this session.
    pub input_tokens: u64,
    /// Total output tokens consumed in this session.
    pub output_tokens: u64,
    /// Total errors encountered in this session.
    pub errors: u64,
    /// Whether partial (open-sentence) translation is currently active.
    pub partial_translation_on: bool,
}

/// Time range for saving live transcript history to a Markdown file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SaveRange {
    /// Save entries from the last `N` minutes up to now.
    LastMinutes(u32),
    /// Save entries since the last [`UiCommand::ClearLive`] in this run,
    /// or since the start of this run if never cleared.
    SinceClear,
    /// Save entries since local midnight today.
    Today,
    /// Save entries with timestamps in `[from, to]` inclusive.
    Between {
        /// Inclusive lower bound timestamp.
        from: Timestamp,
        /// Inclusive upper bound timestamp.
        to: Timestamp,
    },
}

/// Result of a [`UiCommand::SaveLive`] operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveOutcome {
    /// Transcript lines were written to `path`.
    Saved {
        /// Absolute path to the written Markdown file.
        path: String,
        /// Number of saved entries.
        lines: usize,
    },
    /// No entries matched the requested range; no file was created.
    Empty,
    /// Writing the file failed.
    Failed {
        /// User-facing failure message.
        message: String,
    },
}

/// Lifecycle state of an ad-hoc range summary (`timeline-plan` R-6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangeSummaryState {
    /// Loading saved captions in the requested range.
    Loading,
    /// Streaming summary text received so far.
    Writing(String),
    /// Completed summary markdown and completion timestamp.
    Done {
        /// Completed summary markdown body.
        text: String,
        /// UTC timestamp when generation finished.
        at: Timestamp,
    },
    /// Range summary failed or could not run.
    Failed(String),
}

/// Snapshot of an ad-hoc range summary displayed in the Live popup (`timeline-plan` R-6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangeSummaryView {
    /// Inclusive lower timestamp bound of the summarized range.
    pub from: Timestamp,
    /// Inclusive upper timestamp bound of the summarized range.
    pub to: Timestamp,
    /// Formatted range title (e.g. `"Range 14:02\u{2013}14:35"`).
    pub title: String,
    /// Current lifecycle state of the range summary.
    pub state: RangeSummaryState,
}

/// Update message pushed from the pipeline to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UiUpdate {
    /// Replace an existing entry with the same `id`, or append at the end if absent.
    EntryUpsert(LogEntry),
    /// Initial history load emitted once at startup, ordered oldest first.
    HistoryLoaded(Vec<LogEntry>),
    /// Reply suggestion panel state update.
    Reply(ReplyState),
    /// Usage/cost statistics snapshot (typically once per second).
    Stats(StatsSnapshot),
    /// Caption source connectivity status update.
    Source(SourceStatus),
    /// One-line user notice (e.g., hotkey registration failure or budget guard).
    Notice(String),
    /// Snapshot of the current note for the Notes tab.
    Notes(NotesView),
    /// Export status of the current note.
    NotesExport(ExportState),
    /// Brief review state update for a specific note (`review-plan` 4.1, 4.2).
    NotesReview {
        /// Identifier of the note whose brief review state changed.
        id: NoteId,
        /// Latest review state produced off the pipeline thread.
        state: ReviewState,
    },
    /// Pending-review count update for the Live status bar (`review-plan` 4.1, R-18).
    ReviewStatus(ReviewStatus),
    /// State update for a Say compose translation request.
    Compose {
        /// Identifier of the compose request.
        id: ComposeId,
        /// Latest translation state.
        state: ComposeState,
    },
    /// Older history page fetched on demand, ordered oldest first with all `at < before`.
    HistoryOlder {
        /// Loaded older entries, ordered oldest first.
        entries: Vec<LogEntry>,
        /// True when no older entries remain on disk.
        reached_start: bool,
    },
    /// Read-only snapshot of the most recent previous note from a prior run.
    PreviousNote(NotesView),
    /// Result of saving live transcript entries to Markdown.
    SaveResult(SaveOutcome),
    /// Ad-hoc range summary snapshot (`timeline-plan` R-6).
    RangeSummary(RangeSummaryView),
    /// Persisted note annotations loaded for a requested timeline range (`annot-plan` H-1).
    Annotations(Vec<Annotation>),
    /// Other-side speakers detected in the current live session.
    Speakers(Vec<SpeakerSummary>),
}

/// User-initiated command sent from the UI to the pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UiCommand {
    /// Trigger reply suggestion generation.
    RequestReply,
    /// Cancel the active reply generation.
    CancelReply,
    /// Trigger summary generation for the current note (F8).
    RequestSummary,
    /// Request graceful application shutdown.
    Quit,
    /// Clears the live view. Sentences with `id < keep_from` leave the reply and
    /// translation context; nothing stored is deleted.
    ClearLive {
        /// Lowest sentence identifier retained in post-clear context.
        keep_from: SentenceId,
    },
    /// Translate what the user wants to say (Say pane).
    Compose {
        /// Identifier assigned by the UI.
        id: ComposeId,
        /// User-authored text to translate.
        text: String,
    },
    /// Load older persisted history entries strictly older than `before`.
    LoadOlderHistory {
        /// Exclusive upper timestamp bound.
        before: Timestamp,
        /// Maximum number of entries to return.
        limit: u32,
    },
    /// Save live transcript entries in `range` to a Markdown file.
    SaveLive {
        /// Range of entries to save.
        range: SaveRange,
    },
    /// Request an ad-hoc summary for saved captions in `[from, to]` inclusive (`timeline-plan` R-1).
    RequestRangeSummary {
        /// Inclusive lower timestamp bound.
        from: Timestamp,
        /// Inclusive upper timestamp bound.
        to: Timestamp,
    },
    /// Save the last completed range summary to Markdown (`timeline-plan` R-7).
    SaveRangeSummary,
    /// Add a user-authored personal memo anchored at `at` (`annot-plan` A-1).
    AddMemo {
        /// Anchor UTC timestamp for the memo.
        at: Timestamp,
        /// Memo body text.
        text: String,
    },
    /// Pin a user-selected key point anchored at `at` (`annot-plan` A-2).
    PinKeynote {
        /// Anchor UTC timestamp for the pinned key point.
        at: Timestamp,
        /// Selected key point text.
        text: String,
    },
    /// Remove the first note item matching `(at, text)` from `note` (`annot-plan` D-4).
    RemoveNoteItem {
        /// Identifier of the target note (active or previous).
        note: NoteId,
        /// Timestamp of the item to remove.
        at: Timestamp,
        /// Exact text of the item to remove.
        text: String,
    },
    /// Edit the first note item matching `(at, old_text)` in `note` (`annot-plan` D-4).
    EditNoteItem {
        /// Identifier of the target note (active or previous).
        note: NoteId,
        /// Timestamp of the item to edit.
        at: Timestamp,
        /// Existing text of the item to match.
        old_text: String,
        /// New text replacing `old_text`.
        new_text: String,
    },
    /// Load persisted note annotations with timestamps in `[from, to]` inclusive (`annot-plan` H-1).
    LoadAnnotations {
        /// Inclusive lower UTC timestamp bound.
        from: Timestamp,
        /// Inclusive upper UTC timestamp bound.
        to: Timestamp,
    },
    /// Name (or confirm) a session speaker cluster; merges into an existing profile of that name.
    RenameSpeaker {
        /// Session-local cluster identifier.
        cluster_id: u32,
        /// New display name.
        name: String,
    },
}

/// Non-blocking sink for pushing [`UiUpdate`] values to the UI thread.
pub trait UiSink: Send + Sync {
    /// Callable from any thread. Never blocks.
    fn send(&self, update: UiUpdate);
}

/// Non-blocking callback receiving [`UiCommand`] values from the UI.
pub type UiCommandSink = Box<dyn Fn(UiCommand) + Send>;
