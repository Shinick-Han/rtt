//! Single-threaded pipeline state machine implementing T4.2-T4.6, P1-P11, and R1-R5.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtt_core::{
    Annotation, AudioOrigin, BriefOutput, BriefRequest, CancelToken, CaptionEvent, Clock,
    ComposeId, ComposeRequest, ComposeState, Config, ContextPair, EntryState, FixedAvailability,
    FixedLanguages, GlossaryEntry, KeynoteOutput, KeynoteRequest, Lang, LanguageSettings,
    LanguageView, LlmAvailability, LlmError, LogEntry, NoteId, NoteSink, Phase, PromptContext,
    ReplyBackend, ReplyOutput, ReplyRequest, ReplyState, SaveOutcome, SaveRange, SentenceId,
    SentenceUpdate, SharedNotesSettings, SharedPriceTable, Speaker, SpeakerEmbedder,
    SpeakerProfile, SpeakerProfileStore, StopToken, SttBackend, SummaryOutput, SummaryRequest,
    Timestamp, TranslateOutput, TranslateRequest, UiCommand, UiSink, UiUpdate,
};
use rtt_session_core::{
    CaptureSource, MicCaptionMode, MicCaptionsState, SharedSonioxKey, SpeakerParams,
};
use rtt_store::{
    local_date_string, local_day_bounds, DataStore, RangeSummaryFile, StoreError, UtcOffset,
    DEFAULT_USAGE_LOCK_TIMEOUT,
};

use crate::diarize::{DiarizeState, SpeakerTracker, MAX_EMBED_AUDIO_MS};
use crate::notes::{
    BriefDispatchCtx, BriefResultInput, EditNoteItemInput, KeynotesResultInput, NoteCallEffect,
    NotesDispatchCtx, NotesManager, SummaryResultInput,
};
use crate::range_summary::{RangeSummaryController, RangeSummaryRequestCtx};
use crate::speaker::{attribution_window, judge, SpeakerAttribution};
use crate::vault::{
    extract_query_terms, merge_prompt_glossary, VaultPhase, VaultState, QUERY_CAPTIONS,
    VAULT_MAX_QUERY_TERMS, VAULT_REFRESH_COOLDOWN_MS,
};
use crate::CostMeter;

/// Default number of recent history entries pushed to the UI at startup (T4.6).
pub const DEFAULT_HISTORY_LOAD_LIMIT: usize = 300;

/// Maximum number of older history entries returned per `UiCommand::LoadOlderHistory` request
/// (`keep-plan` 3.2).
pub const MAX_OLDER_HISTORY_LIMIT: usize = 500;

/// Maximum number of most recent persisted history lines seeded at startup for reply context
/// (`resume-plan` 3.2, R-1).
pub const REPLY_SEED_LIMIT: usize = 40;

/// Default maximum number of completed sentences retained in `PipelineEngine` memory.
///
/// At ~680 sentences/hour (~34 sentences per 3 minutes), 256 covers ~22 minutes of captions
/// (well beyond `reply_context_seconds = 180` and `reply_context_lines = 8`) while preventing
/// unbounded growth during multi-hour sessions.
pub const DEFAULT_MAX_RETAINED_SENTENCES: usize = 256;

/// Exact user-facing failure message required by R3 when no captions exist yet.
pub const NO_CAPTIONS_MESSAGE: &str = "No recent captions.";

/// Provider-neutral notice emitted once when no API key is available (I-2, E-1, E-2).
pub const MISSING_KEY_NOTICE: &str =
    "No API key. Add one in the Settings tab to turn on translation and reply suggestions. Transcription only for now.";

/// Provider-neutral reply failure message when no API key is available (E-2).
pub const MISSING_KEY_REPLY_MESSAGE: &str = "No API key.";

/// User-facing Say failure message when both user and listening languages are English (`say-plan` C-1).
pub const COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE: &str = "Set the listening language in F10 first.";

/// Maximum number of concurrent Say compose translations in flight (`say-plan` C-2).
pub const MAX_IN_FLIGHT_COMPOSE: usize = 2;

const COMPOSE_CONTEXT_LINES: usize = 4;
const CLOSED_RETRY_DEFAULT_DELAY_MS: u64 = 500;
const RATE_LIMIT_MAX_DELAY_MS: u64 = 10_000;
const BACKLOG_PAUSE_THRESHOLD: usize = 5;
const BACKLOG_RESUME_THRESHOLD: usize = 3;
const BUDGET_RECHECK_INTERVAL_MS: i64 = 5 * 60 * 1_000;
const REPLY_FALLBACK_LINES: usize = 6;
const REPLY_DELTA_MIN_INTERVAL_MS: u64 = 100;
const STATS_INTERVAL_MS: u64 = 1_000;
const USAGE_SAVE_INTERVAL_MS: u64 = 15_000;
/// Total lock wait shared by every unsaved day in the shutdown flush.
const SHUTDOWN_FLUSH_BUDGET: Duration = Duration::from_millis(250);

/// Resolves `(source, target)` for Say compose translation from current [`LanguageSettings`]
/// (`say-plan` 3.2, C-1).
///
/// - `source` is the user's language (`langs.target`).
/// - `target` is the heard conversation language (`langs.heard`) when present and different from
///   `source`, otherwise `Lang::En` unless `source` is already `Lang::En`.
/// - When `source == Lang::En` and `heard` is `None` or `Some(Lang::En)`, returns
///   `Err(COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE)`.
pub fn resolve_compose_languages(langs: LanguageSettings) -> Result<(Lang, Lang), &'static str> {
    let source = langs.target;
    let target = match langs.heard {
        Some(h) if h != source => h,
        _ if source != Lang::En => Lang::En,
        _ => return Err(COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE),
    };
    Ok((source, target))
}

fn format_budget_exceeded_message(hourly: f64, limit: f64) -> String {
    format!(
        "Estimated hourly cost (${hourly:.2}) exceeded limit (${limit:.2}); partial translation paused (rechecking in 5 min)."
    )
}

fn job_id_allocator(next_job_id: &mut u64) -> impl FnMut() -> u64 + '_ {
    move || {
        *next_job_id = next_job_id.saturating_add(1);
        *next_job_id
    }
}

/// Kind of translation request scheduled by [`PipelineEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateKind {
    /// Final translation for a `Phase::Closed` sentence (P1, P2, P7, P8).
    Closed,
    /// Speculative translation for a `Phase::Open` sentence without context (P3, P4, P6).
    Partial,
}

/// Shared runtime switch controlling whether [`PipelineEngine`] schedules translations (G-1, G-2).
///
/// Defaults to enabled (`true`). Cloning shares the same underlying atomic flag across threads.
#[derive(Debug, Clone)]
pub struct TranslationSwitch {
    enabled: Arc<AtomicBool>,
}

impl TranslationSwitch {
    /// Creates a new translation switch with the given initial state.
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
        }
    }

    /// Creates a switch initialized to enabled (`true`).
    #[must_use]
    pub fn enabled() -> Self {
        Self::new(true)
    }

    /// Sets whether translation is enabled.
    pub fn set(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
    }

    /// Returns whether translation is currently enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }
}

impl Default for TranslationSwitch {
    fn default() -> Self {
        Self::enabled()
    }
}

/// Unified input enum consumed by the single-threaded [`PipelineEngine`] (T4.2).
#[derive(Debug, Clone)]
pub enum PipelineInput {
    /// Event received from the caption source.
    Caption(CaptionEvent),
    /// Command initiated by the UI or global hotkey.
    Ui(UiCommand),
    /// Completed translation call returned from a worker.
    TranslateResult {
        /// Monotonic job identifier assigned when the call was dispatched.
        job_id: u64,
        /// Target sentence identifier.
        sentence_id: SentenceId,
        /// Sentence text sequence number associated with this request.
        seq: u64,
        /// Whether this was a closed or partial translation.
        kind: TranslateKind,
        /// Exact source text that was sent for translation.
        source_text: String,
        /// Attempt index (`0` for initial attempt, `1` for retry).
        attempt: u8,
        /// Outcome of `Translator::translate`.
        outcome: Result<TranslateOutput, LlmError>,
    },
    /// Cumulative streaming delta from `ReplySuggester::suggest`.
    ReplyDelta {
        /// Monotonic job identifier for the active reply call.
        job_id: u64,
        /// Full accumulated reply text so far.
        text: String,
    },
    /// Completed reply suggestion call returned from the reply worker.
    ReplyResult {
        /// Monotonic job identifier for the reply call.
        job_id: u64,
        /// Outcome of `ReplySuggester::suggest`.
        outcome: Result<ReplyOutput, LlmError>,
    },
    /// Completed live keynotes call returned from the notes worker (N-E3).
    KeynotesResult {
        /// Monotonic job identifier for the keynote call.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// Highest note-line sequence number included in this batch.
        batch_end_seq: u64,
        /// Timestamp of the last sentence in this batch (assigned to returned keynotes).
        last_line_at: Timestamp,
        /// Outcome of `NoteTaker::keynotes`.
        outcome: Result<KeynoteOutput, LlmError>,
    },
    /// Cumulative streaming delta from `NoteTaker::summarize` (N-E4).
    SummaryDelta {
        /// Monotonic job identifier for the summary call.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// Full accumulated summary text so far.
        text: String,
    },
    /// Completed summary call returned from the notes worker (N-E3, N-E5).
    SummaryResult {
        /// Monotonic job identifier for the summary call.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// `true` when triggered automatically by `ClearLive`.
        auto: bool,
        /// Human-readable note title (used for N-C4 notice on auto-summary success).
        title: String,
        /// Outcome of `NoteTaker::summarize`.
        outcome: Result<SummaryOutput, LlmError>,
    },
    /// Completed meeting brief call returned from the notes worker (`review-plan` 4.4, R-E1).
    BriefResult {
        /// Monotonic job identifier for the brief call.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// Outcome of `NoteTaker::brief`.
        outcome: Result<BriefOutput, LlmError>,
    },
    /// Completed Say compose translation call returned from a compose worker (`say-plan` C-2).
    ComposeResult {
        /// Monotonic job identifier assigned when the call was dispatched.
        job_id: u64,
        /// UI-assigned compose identifier.
        compose_id: ComposeId,
        /// Attempt index (`0` for initial attempt, `1` for retry).
        attempt: u8,
        /// Outcome of `Translator::compose`.
        outcome: Result<TranslateOutput, LlmError>,
    },
    /// Completed older history page loaded off the pipeline thread (`keep-plan` 3.2).
    OlderHistoryLoaded {
        /// Loaded older entries ordered oldest first.
        entries: Vec<LogEntry>,
        /// True when no older matching entries remain on disk.
        reached_start: bool,
    },
    /// Completed history range load for continuing a previous note (`resume-plan` 3.3).
    NoteLinesLoaded {
        /// Identifier of the resumed note waiting for its historical lines.
        note_id: NoteId,
        /// Loaded entries ordered oldest first, or a formatted storage error message.
        result: Result<Vec<LogEntry>, String>,
    },
    /// Completed live Markdown save operation finished off the pipeline thread (`keep-plan` 3.2).
    SaveLiveFinished(SaveOutcome),
    /// Completed history range load for an ad-hoc range summary (`timeline-plan` R-2).
    RangeLinesLoaded {
        /// Monotonic job identifier assigned when the range summary was requested.
        job_id: u64,
        /// Loaded entries ordered oldest first, or a formatted storage error message.
        result: Result<Vec<LogEntry>, String>,
    },
    /// Streaming text snapshot from an in-flight range summary call (`timeline-plan` R-6).
    RangeSummaryDelta {
        /// Monotonic job identifier for the range summary call.
        job_id: u64,
        /// Full accumulated summary text received so far.
        text: String,
    },
    /// Completed ad-hoc range summary call returned from the notes worker (`timeline-plan` R-6).
    RangeSummaryResult {
        /// Monotonic job identifier for the range summary call.
        job_id: u64,
        /// Outcome of `NoteTaker::summarize`.
        outcome: Result<SummaryOutput, LlmError>,
    },
    /// Completed off-thread scan of persisted note annotations for a timeline range (`annot-plan` H-1).
    AnnotationsLoaded {
        /// Annotations within the requested `[from, to]` range, ordered chronologically.
        annotations: Vec<Annotation>,
    },
    /// Startup vault glossary load finished on the I/O lane (`m2-obsidian-rag-plan` M2-C5).
    VaultGlossaryLoaded {
        /// Vault note titles and aliases in vault priority order.
        entries: Vec<GlossaryEntry>,
        /// User-facing notice when the configured vault could not be queried.
        notice: Option<String>,
    },
    /// Background vault search finished on the I/O lane (M2-C5).
    VaultContextLoaded {
        /// `ClearLive` generation the search was dispatched in.
        generation: u64,
        /// Background excerpts, most relevant first.
        background: Vec<String>,
    },
    /// Speaker model warm-up finished on the diarize lane (M3).
    DiarizerReady(Result<(), String>),
    /// Speaker embedding of one closed sentence computed on the diarize lane (M3).
    SentenceEmbedded {
        /// Embedded sentence.
        id: SentenceId,
        /// `ClearLive` generation the embedding was requested in.
        generation: u64,
        /// Speaker embedding of the sentence audio.
        embedding: Vec<f32>,
    },
    /// Periodic timer tick driving retries, stats snapshots, usage persistence, and budget rechecks.
    Tick,
    /// External one-line notice forwarded to the UI (e.g., hotkey failure or worker panic).
    Notice(String),
}

/// Side-effect command emitted by [`PipelineEngine`] for the runtime/spawner to execute.
#[derive(Debug, Clone)]
pub enum PipelineAction {
    /// Launch a translation worker call.
    StartTranslate {
        /// Monotonic job identifier.
        job_id: u64,
        /// Whether this is a closed or partial translation.
        kind: TranslateKind,
        /// Sentence text sequence number at dispatch time.
        seq: u64,
        /// Attempt index (`0` for initial, `1` for P8 retry).
        attempt: u8,
        /// Translation payload passed to `Translator::translate`.
        request: TranslateRequest,
        /// Cancellation token checked by `Translator::translate`.
        cancel: CancelToken,
    },
    /// Launch a streaming reply suggestion call on a dedicated reply thread (R5).
    StartReply {
        /// Monotonic job identifier.
        job_id: u64,
        /// Reply payload passed to `ReplySuggester::suggest_with_backend`.
        request: ReplyRequest,
        /// Coach selected when the pipeline accepted this request.
        target: ReplyBackend,
        /// Cancellation token checked by the reply worker.
        cancel: CancelToken,
    },
    /// Launch a non-streaming live keynotes call on the notes worker lane (N-E3).
    StartKeynotes {
        /// Monotonic job identifier.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// Highest note-line sequence number included in this batch.
        batch_end_seq: u64,
        /// Timestamp of the last sentence in this batch.
        last_line_at: Timestamp,
        /// Keynotes payload passed to `NoteTaker::keynotes`.
        request: KeynoteRequest,
        /// Cancellation token checked by `NoteTaker::keynotes`.
        cancel: CancelToken,
    },
    /// Launch a streaming summary call on the notes worker lane (N-E3, N-E5).
    StartSummary {
        /// Monotonic job identifier.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// `true` when triggered automatically by `ClearLive`.
        auto: bool,
        /// Human-readable note title.
        title: String,
        /// Summary payload passed to `NoteTaker::summarize`.
        request: SummaryRequest,
        /// Cancellation token checked by `NoteTaker::summarize`.
        cancel: CancelToken,
    },
    /// Launch a meeting brief extraction call on the notes worker lane (`review-plan` 4.4, R-E1).
    StartBrief {
        /// Monotonic job identifier.
        job_id: u64,
        /// Target note identifier.
        note_id: NoteId,
        /// Brief payload passed to `NoteTaker::brief`.
        request: BriefRequest,
    },
    /// Launch a Say compose translation call on the compose worker lane (`say-plan` C-2).
    StartCompose {
        /// Monotonic job identifier.
        job_id: u64,
        /// UI-assigned compose identifier.
        compose_id: ComposeId,
        /// Attempt index (`0` for initial, `1` for retry).
        attempt: u8,
        /// Compose payload passed to `Translator::compose`.
        request: ComposeRequest,
        /// Cancellation token checked by `Translator::compose`.
        cancel: CancelToken,
    },
    /// Load the vault glossary once on the I/O lane (`m2-obsidian-rag-plan` M2-C5).
    LoadVaultGlossary,
    /// Search the vault for background excerpts on the I/O lane (M2-C5).
    SearchVaultContext {
        /// `ClearLive` generation at dispatch; results from an older generation are dropped.
        generation: u64,
        /// Individual query terms (at most `VAULT_MAX_QUERY_TERMS`).
        terms: Vec<String>,
    },
    /// Launch an off-thread older history read (`keep-plan` 3.2).
    LoadOlderHistory {
        /// Data store handle targeting the history directory.
        store: DataStore,
        /// Exclusive upper timestamp bound.
        before: Timestamp,
        /// Clamped entry limit (`<= MAX_OLDER_HISTORY_LIMIT`).
        limit: usize,
    },
    /// Launch an off-thread history range read for continuing a previous note (`resume-plan` 3.3).
    LoadNoteLines {
        /// Data store handle targeting the history directory.
        store: DataStore,
        /// Identifier of the resumed note waiting for its historical lines.
        note_id: NoteId,
        /// Inclusive lower timestamp bound (previous note's `started_at`).
        from: Timestamp,
        /// Inclusive upper timestamp bound (current run's start timestamp).
        to: Timestamp,
    },
    /// Launch an off-thread live transcript Markdown export (`keep-plan` 3.2).
    SaveLive {
        /// Data store handle targeting the history directory and UTC offset.
        store: DataStore,
        /// Resolved destination directory for the Markdown file.
        saved_dir: PathBuf,
        /// Inclusive lower timestamp bound.
        from: Timestamp,
        /// Inclusive upper timestamp bound.
        to: Timestamp,
    },
    /// Launch an off-thread history range read for an ad-hoc range summary (`timeline-plan` R-2).
    LoadRangeLines {
        /// Monotonic job identifier assigned when the range summary was requested.
        job_id: u64,
        /// Data store handle targeting the history directory.
        store: DataStore,
        /// Inclusive lower timestamp bound.
        from: Timestamp,
        /// Inclusive upper timestamp bound.
        to: Timestamp,
    },
    /// Launch a streaming ad-hoc range summary call on the notes worker lane (`timeline-plan` R-3).
    StartRangeSummary {
        /// Monotonic job identifier for the range summary call.
        job_id: u64,
        /// Summary payload passed to `NoteTaker::summarize`.
        request: SummaryRequest,
        /// Cancellation token checked by `NoteTaker::summarize`.
        cancel: CancelToken,
    },
    /// Launch an off-thread Markdown save for the last completed range summary (`timeline-plan` R-7).
    SaveRangeSummary {
        /// Resolved destination directory for the Markdown file.
        saved_dir: PathBuf,
        /// Local UTC offset used to format the filename and metadata timestamps.
        offset: UtcOffset,
        /// Completed range summary snapshot to persist.
        summary: RangeSummaryFile,
    },
    /// Launch an off-thread notes folder scan for timeline annotations in `[from, to]` inclusive
    /// (`annot-plan` H-1).
    LoadAnnotations {
        /// Application data directory containing the `notes` subdirectory.
        data_dir: PathBuf,
        /// Inclusive lower UTC timestamp bound.
        from: Timestamp,
        /// Inclusive upper UTC timestamp bound.
        to: Timestamp,
    },
    /// Load or download the speaker model on the diarize lane (M3).
    WarmUpDiarizer,
    /// Compute the speaker embedding of one closed sentence on the diarize lane (M3).
    EmbedSentence {
        /// Sentence the audio belongs to.
        id: SentenceId,
        /// `ClearLive` generation at dispatch.
        generation: u64,
        /// 16 kHz mono system-output PCM of the sentence.
        pcm: Vec<f32>,
    },
    /// Persist speaker profiles on the I/O lane (M3).
    SaveSpeakerProfiles(Vec<SpeakerProfile>),
    /// Stop the pipeline loop cleanly (triggered by `UiCommand::Quit`).
    Shutdown,
}

#[derive(Debug, Clone)]
struct SentenceState {
    id: SentenceId,
    at: Timestamp,
    first_at: Timestamp,
    last_growth_at: Timestamp,
    speech_window: Option<(Timestamp, Timestamp)>,
    detected_lang: Option<String>,
    latest_text: String,
    phase: Phase,
    latest_seq: u64,
    translation: Option<String>,
    translated_seq: u64,
    translated_source: Option<String>,
    last_closed_translated_source: Option<String>,
    last_closed_translated_seq: u64,
    entry_state: EntryState,
    speaker: Option<Speaker>,
    lang: Option<Lang>,
    last_partial_req_at: Option<Timestamp>,
    last_partial_req_text: Option<String>,
    persisted_seq: u64,
    completed_without_translation: bool,
    min_valid_translate_job_id: u64,
    speaker_label: Option<String>,
    diarize_requested: bool,
    persisted_model: String,
    audio_origin: Option<AudioOrigin>,
    source_speaker: Option<String>,
    native_translation: bool,
}

impl SentenceState {
    fn clear_skipped_translation(&mut self, streaming: bool) {
        self.translation = None;
        if streaming {
            // Revised language detection can make the same text eligible for translation again.
            self.translated_source = None;
            self.last_partial_req_text = None;
        }
    }

    fn audio_window(&self, params: &SpeakerParams) -> Option<(Timestamp, Timestamp, u64)> {
        if let Some((from, to)) = self.speech_window.filter(|(from, to)| to > from) {
            return Some((from, to, to.saturating_elapsed_ms(from)));
        }
        attribution_window(self.first_at, self.last_growth_at, params)
    }

    fn to_log_entry(&self) -> LogEntry {
        LogEntry {
            id: self.id,
            at: self.at,
            source: self.latest_text.clone(),
            translation: self.translation.clone(),
            state: self.entry_state,
            speaker: self.speaker,
            lang: self.lang,
            speaker_label: self.speaker_label.clone(),
        }
    }
}

#[derive(Debug, Clone)]
struct InFlightTranslate {
    job_id: u64,
    sentence_id: SentenceId,
    seq: u64,
    source_text: String,
    source_lang: Option<Lang>,
    target_lang: Lang,
    cancel: CancelToken,
}

#[derive(Debug, Clone)]
struct CompletedContext {
    id: SentenceId,
    source_lang: Option<Lang>,
    target_lang: Lang,
    pair: ContextPair,
}

fn strip_trailing_punct_and_space(text: &str) -> &str {
    text.trim_end_matches(|c: char| matches!(c, '.' | '?' | '!' | ',') || c.is_whitespace())
        .trim_start()
}

#[derive(Debug, Clone)]
struct PendingClosedRetry {
    sentence_id: SentenceId,
    seq: u64,
    ready_at: Timestamp,
    attempt: u8,
}

#[derive(Debug, Clone)]
struct QueuedCompose {
    compose_id: ComposeId,
    request: ComposeRequest,
}

#[derive(Debug, Clone)]
struct PendingComposeRetry {
    compose_id: ComposeId,
    request: ComposeRequest,
    ready_at: Timestamp,
    attempt: u8,
}

#[derive(Debug, Clone)]
struct InFlightCompose {
    job_id: u64,
    request: ComposeRequest,
    cancel: CancelToken,
}

#[derive(Debug, Clone)]
struct InFlightReply {
    job_id: u64,
    is_cli: bool,
    cancel: CancelToken,
    last_delta_sent_at: Option<Timestamp>,
    pending_delta: Option<String>,
}

#[derive(Debug, Clone)]
struct ReplySeedLine {
    at: Timestamp,
    speaker: Option<Speaker>,
    text: String,
    speaker_label: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct ReplyCandidate<'a> {
    speaker: Option<Speaker>,
    text: &'a str,
    label: Option<&'a str>,
}

#[derive(Debug, Clone)]
struct SentencePrevSnapshot {
    same_text: bool,
    phase: Phase,
    speaker: Option<Speaker>,
    entry_state: EntryState,
    translation: Option<String>,
    speaker_label: Option<String>,
}

#[derive(Debug, Clone)]
struct SentenceUpsertInfo {
    is_new: bool,
    prev: Option<SentencePrevSnapshot>,
}

impl SentenceUpsertInfo {
    fn should_emit_for_skipped(&self, phase: Phase, state: &SentenceState) -> bool {
        self.is_new
            || self.prev.as_ref().is_none_or(|prev| {
                !prev.same_text
                    || prev.phase != phase
                    || prev.speaker != state.speaker
                    || prev.entry_state != state.entry_state
                    || prev.translation != state.translation
                    || prev.speaker_label != state.speaker_label
            })
    }

    fn should_emit_upsert(&self, has_speaker_attribution: bool, state: &SentenceState) -> bool {
        if !has_speaker_attribution || self.is_new {
            return true;
        }
        self.prev.as_ref().is_none_or(|prev| {
            !prev.same_text
                || prev.phase != state.phase
                || prev.speaker != state.speaker
                || prev.entry_state != state.entry_state
                || prev.translation != state.translation
                || prev.speaker_label != state.speaker_label
        })
    }
}

pub(crate) struct TranslateResultInput {
    pub(crate) job_id: u64,
    pub(crate) sentence_id: SentenceId,
    pub(crate) seq: u64,
    pub(crate) kind: TranslateKind,
    pub(crate) source_text: String,
    pub(crate) attempt: u8,
    pub(crate) outcome: Result<TranslateOutput, LlmError>,
}

pub(crate) struct TranslationSuccess {
    pub(crate) sentence_id: SentenceId,
    pub(crate) seq: u64,
    pub(crate) kind: TranslateKind,
    pub(crate) source_text: String,
    pub(crate) source_lang: Option<Lang>,
    pub(crate) target_lang: Lang,
    pub(crate) output: TranslateOutput,
}

/// Single-threaded deterministic state machine for RTT's caption-to-translation-to-UI pipeline.
pub struct PipelineEngine {
    config: Config,
    clock: Arc<dyn Clock>,
    ui: Arc<dyn UiSink>,
    store: Option<DataStore>,
    shared_prices: SharedPriceTable,
    cost_meter: CostMeter,
    utc_offset: UtcOffset,

    startup_notices: Vec<String>,
    history_load_limit: usize,
    max_retained_sentences: usize,
    started: bool,

    next_seq: u64,
    next_job_id: u64,

    sentences: HashMap<SentenceId, SentenceState>,
    sentence_order: VecDeque<SentenceId>,
    open_sentences: VecDeque<SentenceId>,

    closed_queue: VecDeque<SentenceId>,
    in_flight_closed: Option<InFlightTranslate>,
    pending_closed_retry: Option<PendingClosedRetry>,

    in_flight_partial: Option<InFlightTranslate>,
    completed_closed_context: Vec<CompletedContext>,

    partial_paused_by_backlog: bool,
    partial_paused_by_budget: bool,
    budget_recheck_at: Option<Timestamp>,

    llm_available: Arc<dyn LlmAvailability>,
    last_llm_available: bool,
    latched_missing_key: bool,
    missing_key_notified: bool,

    translation_switch: TranslationSwitch,
    min_valid_translate_job_id: u64,
    languages: Arc<dyn LanguageView>,

    speaker_attribution: Option<SpeakerAttribution>,
    translate_me: Option<Arc<AtomicBool>>,
    meter_failure_notified: bool,

    in_flight_reply: Option<InFlightReply>,
    reply_floor: SentenceId,
    reply_seed: Vec<ReplySeedLine>,

    compose_queue: VecDeque<QueuedCompose>,
    compose_retries: VecDeque<PendingComposeRetry>,
    in_flight_compose: Vec<InFlightCompose>,

    last_stats_sent_at: Option<Timestamp>,
    last_usage_save_at: Timestamp,

    history_write_error_notified: bool,
    usage_write_error_notified: bool,
    stop: Option<StopToken>,
    flush_stop: Option<StopToken>,
    shutdown_flushed: bool,

    saved_dir: Option<PathBuf>,
    started_at: Option<Timestamp>,
    last_clear_at: Option<Timestamp>,

    notes: NotesManager,
    range_summary: RangeSummaryController,
    glossary: Vec<GlossaryEntry>,
    vault: VaultState,
    diarize: Option<DiarizeState>,

    mic_caption_mode: Arc<AtomicU8>,
    soniox_native_translate: Arc<AtomicBool>,
    soniox_key: SharedSonioxKey,
}

impl PipelineEngine {
    /// Creates a new [`PipelineEngine`]. Call [`PipelineEngine::start`] once before feeding inputs.
    #[must_use]
    pub fn new(
        config: Config,
        clock: Arc<dyn Clock>,
        ui: Arc<dyn UiSink>,
        store: Option<DataStore>,
        utc_offset: UtcOffset,
        has_api_key: bool,
        startup_notices: Vec<String>,
    ) -> Self {
        let now = clock.now();
        let max_retained_sentences = DEFAULT_MAX_RETAINED_SENTENCES.max(config.reply_context_lines);
        let shared_prices = SharedPriceTable::new(config.prices.clone());
        let cost_meter = CostMeter::with_shared_prices(shared_prices.clone(), utc_offset, now, 0.0);
        let notes = NotesManager::new(config.notes_interval_s, utc_offset);

        Self {
            config,
            clock,
            ui,
            store,
            shared_prices,
            cost_meter,
            utc_offset,
            startup_notices,
            history_load_limit: DEFAULT_HISTORY_LOAD_LIMIT,
            max_retained_sentences,
            started: false,
            next_seq: 0,
            next_job_id: 0,
            sentences: HashMap::new(),
            sentence_order: VecDeque::new(),
            open_sentences: VecDeque::new(),
            closed_queue: VecDeque::new(),
            in_flight_closed: None,
            pending_closed_retry: None,
            in_flight_partial: None,
            completed_closed_context: Vec::new(),
            partial_paused_by_backlog: false,
            partial_paused_by_budget: false,
            budget_recheck_at: None,
            llm_available: Arc::new(FixedAvailability(has_api_key)),
            last_llm_available: has_api_key,
            latched_missing_key: false,
            missing_key_notified: false,
            translation_switch: TranslationSwitch::enabled(),
            min_valid_translate_job_id: 0,
            languages: Arc::new(FixedLanguages(LanguageSettings::default())),
            speaker_attribution: None,
            translate_me: None,
            meter_failure_notified: false,
            in_flight_reply: None,
            reply_floor: SentenceId(0),
            reply_seed: Vec::new(),
            compose_queue: VecDeque::new(),
            compose_retries: VecDeque::new(),
            in_flight_compose: Vec::new(),
            last_stats_sent_at: None,
            last_usage_save_at: now,
            history_write_error_notified: false,
            usage_write_error_notified: false,
            stop: None,
            flush_stop: None,
            shutdown_flushed: false,
            saved_dir: None,
            started_at: None,
            last_clear_at: None,
            notes,
            range_summary: RangeSummaryController::new(),
            glossary: Vec::new(),
            vault: VaultState::new(false),
            diarize: None,
            mic_caption_mode: Arc::new(AtomicU8::new(MicCaptionMode::Off as u8)),
            soniox_native_translate: Arc::new(AtomicBool::new(false)),
            soniox_key: SharedSonioxKey::default(),
        }
    }

    /// Attaches shutdown tokens that cut short periodic `usage.json` lock waits (`flush_stop`
    /// fires immediately on `UiCommand::Quit` as well as `stop`).
    #[must_use]
    pub(crate) fn with_stop_tokens(mut self, stop: StopToken, flush_stop: StopToken) -> Self {
        self.stop = Some(stop);
        self.flush_stop = Some(flush_stop);
        self
    }

    /// Attaches the live [`MicCaptionMode`]; `Room` separates local speakers by voice.
    #[must_use]
    pub fn with_mic_caption_mode(mut self, mode: Arc<AtomicU8>) -> Self {
        self.mic_caption_mode = mode;
        self
    }

    /// Attaches the live native-translation flag and Soniox key; while both are set, captions
    /// need no LLM key.
    #[must_use]
    pub fn with_soniox_native(mut self, flag: Arc<AtomicBool>, key: SharedSonioxKey) -> Self {
        self.soniox_native_translate = flag;
        self.soniox_key = key;
        self
    }

    /// Overrides the startup history load limit (defaults to [`DEFAULT_HISTORY_LOAD_LIMIT`] = 300).
    #[must_use]
    pub fn with_history_load_limit(mut self, limit: usize) -> Self {
        self.history_load_limit = limit;
        self
    }

    /// Attaches a dynamic [`LlmAvailability`] probe queried before every translation/reply
    /// request (`onboard-plan` 3.4, 4.7 E-1).
    #[must_use]
    pub fn with_llm_available(mut self, llm_available: Arc<dyn LlmAvailability>) -> Self {
        self.last_llm_available = llm_available.available();
        self.latched_missing_key = false;
        self.llm_available = llm_available;
        self
    }

    /// Attaches a shared runtime switch that enables or disables translation (G-1, G-2).
    ///
    /// Defaults to enabled (`true`) when not configured.
    #[must_use]
    pub fn with_translation_switch(mut self, switch: TranslationSwitch) -> Self {
        self.translation_switch = switch;
        self
    }

    /// Attaches a [`LanguageView`] providing the current heard/target languages (`lang-plan` 3.4).
    #[must_use]
    pub fn with_languages(mut self, languages: Arc<dyn LanguageView>) -> Self {
        self.languages = languages;
        self
    }

    /// Attaches a hot-swappable [`SharedPriceTable`] read by [`CostMeter`] (`price-plan` P-8).
    #[must_use]
    pub fn with_shared_prices(mut self, shared_prices: SharedPriceTable) -> Self {
        let now = self.clock.now();
        let today = self.cost_meter.today_usd();
        self.cost_meter =
            CostMeter::with_shared_prices(shared_prices.clone(), self.utc_offset, now, today);
        self.shared_prices = shared_prices;
        self
    }

    /// Returns whether runtime translation is currently enabled via the shared switch.
    #[must_use]
    pub fn is_translation_enabled(&self) -> bool {
        self.translation_switch.is_enabled()
    }

    /// Attaches speaker attribution dependencies (`ActivityMeter`, `SpeakerParams`,
    /// `MicCaptionsSwitch`) per SP-1 and RT-2.
    #[must_use]
    pub fn with_speaker_attribution(mut self, attribution: SpeakerAttribution) -> Self {
        self.speaker_attribution = Some(attribution);
        self
    }

    /// Attaches a live `speaker.translate_me` flag read before `SpeakerParams.translate_me` (LF-M1).
    #[must_use]
    pub fn with_translate_me(mut self, flag: Arc<AtomicBool>) -> Self {
        self.translate_me = Some(flag);
        self
    }

    /// Attaches a [`NoteSink`] for receiving note lifecycle events (`notes-plan` 4.6).
    #[must_use]
    pub fn with_note_sink(mut self, note_sink: Arc<dyn NoteSink>) -> Self {
        self.notes.set_note_sink(note_sink);
        self
    }

    /// Attaches hot-swappable [`SharedNotesSettings`] (`notes-plan` 4.6).
    #[must_use]
    pub fn with_notes_settings(mut self, notes: SharedNotesSettings) -> Self {
        self.notes.set_settings(notes);
        self
    }

    /// Attaches local `glossary.json` entries fed into live prompts (`m1-context-plan` M1-C4).
    #[must_use]
    pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self {
        self.glossary = glossary;
        self
    }

    /// Enables background vault glossary loading and context searches (`m2-obsidian-rag-plan`
    /// M2-C5); the runtime must then serve `LoadVaultGlossary` and `SearchVaultContext`.
    #[must_use]
    pub fn with_vault_context_enabled(mut self, enabled: bool) -> Self {
        self.vault = VaultState::new(enabled);
        self
    }

    /// Attaches the speaker embedder and profile store (M3); the runtime must then serve
    /// `WarmUpDiarizer`, `EmbedSentence` and `SaveSpeakerProfiles`.
    #[must_use]
    pub fn with_diarizer(
        mut self,
        embedder: Arc<dyn SpeakerEmbedder>,
        store: Arc<dyn SpeakerProfileStore>,
    ) -> Self {
        self.diarize = Some(DiarizeState {
            embedder,
            store,
            tracker: SpeakerTracker::default(),
            warm_up_sent: false,
            downloading: false,
            ready: false,
            generation: 0,
        });
        self
    }

    /// Returns whether all SP-1 speaker attribution preconditions currently hold.
    #[must_use]
    pub fn is_speaker_attribution_active(&self) -> bool {
        let Some(ref attr) = self.speaker_attribution else {
            return false;
        };
        attr.mic_switch.desired()
            && attr.mic_switch.state() == MicCaptionsState::On
            && attr.meter.is_running(CaptureSource::SystemOutput)
            && attr.meter.is_running(CaptureSource::Microphone)
    }

    /// Runs startup initialization: emits startup notices, loads persisted `usage.json`,
    /// prunes old history, and emits `UiUpdate::HistoryLoaded` (T4.6).
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let now = self.clock.now();
        self.started_at = Some(now);

        for notice in std::mem::take(&mut self.startup_notices) {
            self.ui.send(UiUpdate::Notice(notice));
        }

        if let Some(ref store) = self.store {
            let usage_res = store.load_usage();
            for notice in usage_res.notices {
                self.ui.send(UiUpdate::Notice(notice));
            }
            let today = local_date_string(now, store.utc_offset());
            let initial_today = usage_res.days.get(&today).copied().unwrap_or(0.0);
            self.cost_meter = CostMeter::with_shared_prices(
                self.shared_prices.clone(),
                store.utc_offset(),
                now,
                initial_today,
            );
        }

        if self.config.history_enabled {
            if let Some(ref store) = self.store {
                if let Err(err) = store.prune_history(now, self.config.history_retention_days) {
                    log::warn!("history retention cleanup failed: {err}");
                    if !self.history_write_error_notified {
                        self.history_write_error_notified = true;
                        self.ui.send(UiUpdate::Notice(format!(
                            "Could not prune old history: {err}"
                        )));
                    }
                }
                let loaded = store.load_recent_history(self.history_load_limit);
                for notice in loaded.notices {
                    self.ui.send(UiUpdate::Notice(notice));
                }
                self.ui.send(UiUpdate::HistoryLoaded(loaded.entries));

                let seed = store.load_older_history(now, REPLY_SEED_LIMIT);
                self.reply_seed = seed
                    .entries
                    .into_iter()
                    .filter(|e| !e.source.trim().is_empty())
                    .map(|e| ReplySeedLine {
                        at: e.at,
                        speaker: e.speaker,
                        text: e.source,
                        speaker_label: e.speaker_label,
                    })
                    .collect();
            } else {
                self.ui.send(UiUpdate::HistoryLoaded(Vec::new()));
            }
        } else {
            self.ui.send(UiUpdate::HistoryLoaded(Vec::new()));
        }

        if self.notes.is_enabled() {
            if let Some(ref store) = self.store {
                if let Some(rec) = rtt_notes::load_previous_note_record(
                    store.data_dir(),
                    now,
                    rtt_notes::PREVIOUS_NOTE_MAX_AGE_MS,
                    self.notes.current_id(),
                ) {
                    let prev = rtt_notes::note_record_to_view(&rec);
                    self.notes.set_resume_candidate(rec);
                    self.ui.send(UiUpdate::PreviousNote(prev));
                }
            }
        }

        if !self.sync_llm_availability() && !self.native_translation_configured() {
            self.notify_missing_key_once();
        }

        if let Some(d) = self.diarize.as_mut() {
            let (profiles, notices) = d.store.load();
            d.tracker = SpeakerTracker::new(profiles);
            for notice in notices {
                self.ui.send(UiUpdate::Notice(notice));
            }
            if !d.embedder.is_model_cached() {
                d.downloading = true;
                self.ui.send(UiUpdate::Notice(
                    "Downloading speaker model (6.5 MB)...".to_string(),
                ));
            }
        }
    }

    /// Handles a single [`PipelineInput`] and returns any side-effect [`PipelineAction`]s.
    pub fn handle(&mut self, input: PipelineInput) -> Vec<PipelineAction> {
        if !self.started {
            self.start();
        }
        self.enforce_translation_disabled();

        let mut actions = Vec::new();
        if self.vault.phase == VaultPhase::Idle {
            self.vault.phase = VaultPhase::Loading;
            actions.push(PipelineAction::LoadVaultGlossary);
        }
        if let Some(d) = self.diarize.as_mut().filter(|d| !d.warm_up_sent) {
            d.warm_up_sent = true;
            actions.push(PipelineAction::WarmUpDiarizer);
        }
        match input {
            PipelineInput::Caption(ev) => self.on_caption_event(ev, &mut actions),
            PipelineInput::Ui(cmd) => self.on_ui_command(cmd, &mut actions),
            PipelineInput::TranslateResult {
                job_id,
                sentence_id,
                seq,
                kind,
                source_text,
                attempt,
                outcome,
            } => self.on_translate_result(
                TranslateResultInput {
                    job_id,
                    sentence_id,
                    seq,
                    kind,
                    source_text,
                    attempt,
                    outcome,
                },
                &mut actions,
            ),
            PipelineInput::ReplyDelta { job_id, text } => self.on_reply_delta(job_id, text),
            PipelineInput::ReplyResult { job_id, outcome } => {
                self.on_reply_result(job_id, outcome);
            }
            PipelineInput::KeynotesResult {
                job_id,
                note_id,
                batch_end_seq,
                last_line_at,
                outcome,
            } => self.on_keynotes_result(job_id, note_id, batch_end_seq, last_line_at, outcome),
            PipelineInput::SummaryDelta {
                job_id,
                note_id,
                text,
            } => self.on_summary_delta(job_id, &note_id, text),
            PipelineInput::SummaryResult {
                job_id,
                note_id,
                auto,
                title,
                outcome,
            } => self.on_summary_result(job_id, note_id, auto, title, outcome, &mut actions),
            PipelineInput::BriefResult {
                job_id,
                note_id,
                outcome,
            } => self.on_brief_result(job_id, note_id, outcome, &mut actions),
            PipelineInput::ComposeResult {
                job_id,
                compose_id,
                attempt,
                outcome,
            } => self.on_compose_result(job_id, compose_id, attempt, outcome, &mut actions),
            PipelineInput::OlderHistoryLoaded {
                entries,
                reached_start,
            } => self.ui.send(UiUpdate::HistoryOlder {
                entries,
                reached_start,
            }),
            PipelineInput::NoteLinesLoaded { note_id, result } => {
                self.on_note_lines_loaded(note_id, result, &mut actions);
            }
            PipelineInput::SaveLiveFinished(outcome) => {
                self.ui.send(UiUpdate::SaveResult(outcome));
            }
            PipelineInput::RangeLinesLoaded { job_id, result } => {
                self.on_range_lines_loaded(job_id, result, &mut actions);
            }
            PipelineInput::RangeSummaryDelta { job_id, text } => {
                let now = self.clock.now();
                self.range_summary
                    .on_delta(job_id, text, now, self.ui.as_ref());
            }
            PipelineInput::RangeSummaryResult { job_id, outcome } => {
                let now = self.clock.now();
                let fallback_model = self.config.effective_notes_model().0.to_string();
                let effect = self.range_summary.on_result(
                    job_id,
                    outcome,
                    &fallback_model,
                    now,
                    self.ui.as_ref(),
                );
                self.apply_note_call_effect(effect, now);
            }
            PipelineInput::AnnotationsLoaded { annotations } => {
                self.ui.send(UiUpdate::Annotations(annotations));
            }
            PipelineInput::VaultGlossaryLoaded { entries, notice } => {
                if let Some(msg) = notice {
                    self.ui.send(UiUpdate::Notice(msg));
                    self.vault.phase = VaultPhase::Off;
                } else {
                    self.vault.glossary = entries;
                    self.vault.phase = VaultPhase::Ready;
                    self.maybe_dispatch_vault_search(&mut actions);
                }
            }
            PipelineInput::VaultContextLoaded {
                generation,
                background,
            } => {
                self.vault.in_flight = false;
                if generation == self.vault.generation {
                    self.vault.background = background;
                }
            }
            PipelineInput::DiarizerReady(result) => self.on_diarizer_ready(result),
            PipelineInput::SentenceEmbedded {
                id,
                generation,
                embedding,
            } => self.on_sentence_embedded(id, generation, embedding, &mut actions),
            PipelineInput::Tick => self.on_tick(&mut actions),
            PipelineInput::Notice(msg) => self.ui.send(UiUpdate::Notice(msg)),
        }
        actions
    }

    /// Cancels any in-flight work and flushes unsaved `usage.json` to disk on the first call.
    pub fn shutdown(&mut self) {
        if let Some(ref c) = self.in_flight_closed {
            c.cancel.cancel();
        }
        if let Some(ref p) = self.in_flight_partial {
            p.cancel.cancel();
        }
        if let Some(ref r) = self.in_flight_reply {
            r.cancel.cancel();
        }
        for c in &self.in_flight_compose {
            c.cancel.cancel();
        }
        self.notes.shutdown();
        self.range_summary.shutdown();
        if !self.shutdown_flushed {
            self.shutdown_flushed = true;
            let deadline = Instant::now() + SHUTDOWN_FLUSH_BUDGET;
            self.cost_meter.check_rollover(self.clock.now());
            self.flush_usage_days(false, Some(deadline));
        }
    }

    /// Returns whether partial translation is currently active (respecting config, P9, P10, P11, G-1, E-L2, E-1).
    #[must_use]
    pub fn is_partial_translation_active(&self) -> bool {
        self.config.partial_translation
            && !self.partial_paused_by_backlog
            && !self.partial_paused_by_budget
            && self.is_llm_available()
            && self.is_translation_enabled()
            && !self.caption_languages().same_language()
    }

    /// Returns the number of closed sentences currently waiting in the FIFO queue.
    #[must_use]
    pub fn queued_closed_count(&self) -> usize {
        self.closed_queue.len()
    }

    /// Returns the number of Say compose requests currently in flight.
    #[must_use]
    pub fn in_flight_compose_count(&self) -> usize {
        self.in_flight_compose.len()
    }

    /// Returns the number of Say compose requests waiting in the queue.
    #[must_use]
    pub fn queued_compose_count(&self) -> usize {
        self.compose_queue.len()
    }

    /// Returns the number of sentences currently retained in the engine's map.
    #[must_use]
    pub fn retained_sentence_count(&self) -> usize {
        self.sentences.len()
    }

    /// Returns the number of entries currently retained in `sentence_order`.
    #[must_use]
    pub fn sentence_order_len(&self) -> usize {
        self.sentence_order.len()
    }

    /// Returns a read-only reference to the internal [`CostMeter`].
    #[must_use]
    pub fn cost_meter(&self) -> &CostMeter {
        &self.cost_meter
    }

    fn alloc_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
    }

    fn alloc_job_id(&mut self) -> u64 {
        job_id_allocator(&mut self.next_job_id)()
    }

    fn drop_queued_closed(&mut self, id: SentenceId) {
        self.closed_queue.retain(|&queued_id| queued_id != id);
        if self
            .pending_closed_retry
            .as_ref()
            .is_some_and(|r| r.sentence_id == id)
        {
            self.pending_closed_retry = None;
        }
        self.update_backlog_guard();
    }

    fn on_caption_event(&mut self, event: CaptionEvent, actions: &mut Vec<PipelineAction>) {
        match event {
            CaptionEvent::Status(status) => {
                log::info!("caption source status changed");
                self.ui.send(UiUpdate::Source(status));
            }
            CaptionEvent::AudioBilled { usd_micros, .. } => {
                let now = self.clock.now();
                let usd = usd_micros as f64 / 1_000_000.0;
                if self.cost_meter.record_direct_usd(usd, now).is_some() {
                    self.flush_usage_days(true, None);
                }
                self.evaluate_budget_guard(now);
                self.emit_stats(now);
            }
            CaptionEvent::Sentence(update) => self.on_sentence_update(update, actions),
        }
    }

    fn on_sentence_update(&mut self, update: SentenceUpdate, actions: &mut Vec<PipelineAction>) {
        let seq = self.alloc_seq();
        let id = update.id;
        let phase = update.phase;
        let text_len = update.text.chars().count();
        log::debug!("sentence update id={id} phase={phase:?} len={text_len} seq={seq}");

        let langs = self.caption_languages();
        let same_language = langs.same_language();
        let translation_enabled = self.is_translation_enabled();
        let llm_available = self.sync_llm_availability();
        if !llm_available && !self.native_translation_configured() {
            self.notify_missing_key_once();
        }
        let translation_off = !llm_available || !translation_enabled || same_language;

        let upsert =
            self.upsert_sentence_state(update, seq, langs, llm_available, translation_enabled);

        self.record_sentence_phase(id, phase, actions);
        self.apply_source_speaker(id);

        if self
            .sentences
            .get(&id)
            .is_some_and(|s| s.native_translation)
        {
            self.handle_native_translation(id, seq, phase, &upsert);
            return;
        }

        if self.sentences.get(&id).is_some_and(|s| {
            self.should_skip_translation_for_speaker(s.speaker)
                || self.should_skip_same_language_sentence(s, langs.target)
        }) {
            self.handle_skipped_sentence(id, seq, phase, &upsert, actions);
            return;
        }

        // P11 / G-1: When API key is missing or runtime translation is disabled,
        // record captions without invoking any Translator call.
        if translation_off {
            self.handle_translation_off_sentence(id, seq, phase, &upsert);
            return;
        }

        match phase {
            Phase::Open => self.handle_open_sentence_translation(id, &upsert, actions),
            Phase::Closed => self.handle_closed_sentence_translation(id, seq, &upsert, actions),
        }
    }

    fn upsert_sentence_state(
        &mut self,
        update: SentenceUpdate,
        seq: u64,
        langs: LanguageSettings,
        llm_available: bool,
        translation_enabled: bool,
    ) -> SentenceUpsertInfo {
        let id = update.id;
        let phase = update.phase;
        let same_language = langs.same_language();
        let translation_off = !llm_available || !translation_enabled || same_language;

        let is_new = !self.sentences.contains_key(&id);
        let prev = self.sentences.get(&id).map(|s| SentencePrevSnapshot {
            same_text: s.latest_text == update.text,
            phase: s.phase,
            speaker: s.speaker,
            entry_state: s.entry_state,
            translation: s.translation.clone(),
            speaker_label: s.speaker_label.clone(),
        });
        let native_translation = update.native_translation;
        let translation = update.translation;
        if is_new {
            self.sentence_order.push_back(id);
            let initial_state = if translation_off && phase == Phase::Closed {
                EntryState::Done
            } else {
                EntryState::Open
            };
            self.sentences.insert(
                id,
                SentenceState {
                    id,
                    at: update.at,
                    first_at: update.at,
                    last_growth_at: update.at,
                    speech_window: update.speech_window,
                    detected_lang: update.detected_lang,
                    latest_text: update.text,
                    phase,
                    latest_seq: seq,
                    translation: None,
                    translated_seq: 0,
                    translated_source: None,
                    last_closed_translated_source: None,
                    last_closed_translated_seq: 0,
                    entry_state: initial_state,
                    speaker: update.speaker,
                    // E-L4: Capture `heard` once when the sentence first appears; never mutate later.
                    lang: langs.heard,
                    last_partial_req_at: None,
                    last_partial_req_text: None,
                    persisted_seq: 0,
                    completed_without_translation: translation_off && phase == Phase::Closed,
                    min_valid_translate_job_id: 0,
                    speaker_label: None,
                    diarize_requested: false,
                    persisted_model: String::new(),
                    audio_origin: update.audio_origin,
                    source_speaker: update.source_speaker,
                    native_translation,
                },
            );
        } else if let Some(state) = self.sentences.get_mut(&id) {
            if state.latest_text != update.text {
                state.last_growth_at = update.at;
            }
            state.at = update.at;
            if update.speech_window.is_some() {
                state.speech_window = update.speech_window;
            }
            if update.detected_lang.is_some() {
                state.detected_lang = update.detected_lang;
            }
            if update.speaker.is_some() {
                state.speaker = update.speaker;
            }
            if update.source_speaker.is_some() {
                state.source_speaker = update.source_speaker;
            }
            // Always replaced: clears the origin Room mode judged for the previous revision.
            state.audio_origin = update.audio_origin;
            state.native_translation = native_translation;
            state.latest_text = update.text;
            state.phase = phase;
            state.latest_seq = seq;
            if !llm_available {
                if phase == Phase::Closed {
                    state.entry_state = EntryState::Done;
                    state.completed_without_translation = true;
                } else {
                    state.entry_state = EntryState::Open;
                    state.completed_without_translation = false;
                }
            } else if !translation_enabled || same_language {
                if phase == Phase::Closed {
                    state.translation = None;
                    state.entry_state = EntryState::Done;
                    state.completed_without_translation = true;
                } else {
                    state.entry_state = EntryState::Open;
                    state.completed_without_translation = false;
                }
            } else {
                state.completed_without_translation = false;
                if phase == Phase::Open && state.translation.is_none() {
                    state.entry_state = EntryState::Open;
                }
            }
        }
        if native_translation {
            if let Some(state) = self.sentences.get_mut(&id) {
                state.translation = translation;
            }
        }

        SentenceUpsertInfo { is_new, prev }
    }

    fn record_sentence_phase(
        &mut self,
        id: SentenceId,
        phase: Phase,
        actions: &mut Vec<PipelineAction>,
    ) {
        // SP-1..SP-5, SP-9: Evaluate speaker attribution on every sentence update when active.
        self.evaluate_speaker_for_sentence(id);

        match phase {
            Phase::Open => self.mark_open(id),
            Phase::Closed => {
                self.mark_closed(id);
                // N-E2: Record closed sentences (excluding pre-clear IDs and HistoryLoaded)
                // into the active note regardless of translation mode or history retention cap.
                if id >= self.reply_floor {
                    self.vault.dirty = true;
                    if let Some((at, speaker, text)) = self
                        .sentences
                        .get(&id)
                        .map(|s| (s.at, s.speaker, s.latest_text.clone()))
                    {
                        let now = self.clock.now();
                        self.notes.record_closed_sentence(
                            id,
                            at,
                            now,
                            speaker,
                            &text,
                            self.ui.as_ref(),
                        );
                        self.maybe_dispatch_notes_keynotes(actions);
                    }
                    self.maybe_dispatch_embedding(id, actions);
                }
            }
        }
    }

    /// Completes a sentence the transcription source translates itself, without any LLM call.
    /// A late translation closes the same sentence again.
    fn handle_native_translation(
        &mut self,
        id: SentenceId,
        seq: u64,
        phase: Phase,
        upsert: &SentenceUpsertInfo,
    ) {
        let Some(state) = self.sentences.get_mut(&id) else {
            return;
        };
        let source = state.latest_text.clone();
        let translation = state.translation.clone();
        if phase == Phase::Closed {
            state.entry_state = EntryState::Done;
            state.translated_seq = seq;
            state.translated_source = Some(source.clone());
            state.last_closed_translated_seq = seq;
            state.last_closed_translated_source = Some(source.clone());
            state.completed_without_translation = translation.is_none();
        } else {
            state.entry_state = EntryState::Open;
        }
        if upsert.should_emit_upsert(true, state) {
            self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
        }
        if phase == Phase::Closed {
            if let Some(ref tr) = translation {
                self.notes.record_closed_translation(id, tr);
            }
            let model = if translation.is_some() {
                "soniox-rt"
            } else {
                ""
            };
            self.persist_closed_sentence(
                id,
                seq,
                &source,
                translation.as_deref().unwrap_or_default(),
                model,
            );
            self.evict_old_sentences();
        }
    }

    fn handle_skipped_sentence(
        &mut self,
        id: SentenceId,
        seq: u64,
        phase: Phase,
        upsert: &SentenceUpsertInfo,
        actions: &mut Vec<PipelineAction>,
    ) {
        // SP-6 / A3: cancel superseded jobs before saving a source-only caption.
        let next_valid = self.next_job_id.saturating_add(1);
        if self
            .in_flight_closed
            .as_ref()
            .is_some_and(|c| c.sentence_id == id)
        {
            if let Some(c) = self.in_flight_closed.take() {
                c.cancel.cancel();
            }
        }
        if self
            .in_flight_partial
            .as_ref()
            .is_some_and(|p| p.sentence_id == id)
        {
            if let Some(p) = self.in_flight_partial.take() {
                p.cancel.cancel();
            }
        }
        self.drop_queued_closed(id);

        let mut source_for_history = None;
        if let Some(state) = self.sentences.get_mut(&id) {
            if state.min_valid_translate_job_id < next_valid {
                state.min_valid_translate_job_id = next_valid;
            }
            state.clear_skipped_translation(self.config.stt_backend.is_streaming());
            state.entry_state = if phase == Phase::Closed {
                EntryState::Done
            } else {
                EntryState::Open
            };
            state.completed_without_translation = phase == Phase::Closed;
            if upsert.should_emit_for_skipped(phase, state) {
                self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            }
            source_for_history = Some(state.latest_text.clone());
        }
        if phase == Phase::Closed {
            if let Some(source) = source_for_history {
                self.persist_closed_sentence(id, seq, &source, "", "");
            }
        }
        self.maybe_dispatch_closed(actions);
        self.maybe_dispatch_partial(actions);
        self.evict_old_sentences();
    }

    fn handle_translation_off_sentence(
        &mut self,
        id: SentenceId,
        seq: u64,
        phase: Phase,
        upsert: &SentenceUpsertInfo,
    ) {
        let has_speaker_attribution = self.speaker_attribution.is_some();
        let source_for_history = self.sentences.get(&id).map(|state| {
            if upsert.should_emit_upsert(has_speaker_attribution, state) {
                self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            }
            state.latest_text.clone()
        });
        if phase == Phase::Closed {
            if let Some(source) = source_for_history {
                self.persist_closed_sentence(id, seq, &source, "", "");
            }
        }
        self.evict_old_sentences();
    }

    fn handle_open_sentence_translation(
        &mut self,
        id: SentenceId,
        upsert: &SentenceUpsertInfo,
        actions: &mut Vec<PipelineAction>,
    ) {
        let has_speaker_attribution = self.speaker_attribution.is_some();
        // If a previously closed sentence reverted to Open (S4), remove from closed queue/retry.
        self.drop_queued_closed(id);

        if let Some(state) = self.sentences.get(&id) {
            if upsert.should_emit_upsert(has_speaker_attribution, state) {
                self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            }
        }
        self.maybe_dispatch_closed(actions);
        self.maybe_dispatch_partial(actions);
        self.evict_old_sentences();
    }

    fn handle_closed_sentence_translation(
        &mut self,
        id: SentenceId,
        seq: u64,
        upsert: &SentenceUpsertInfo,
        actions: &mut Vec<PipelineAction>,
    ) {
        let has_speaker_attribution = self.speaker_attribution.is_some();
        // P6: Cancel any in-flight partial translation for this sentence ID unless its
        // source text already matches the closed text (ignoring trailing punct/space).
        if let Some(ref partial) = self.in_flight_partial {
            if partial.sentence_id == id {
                let closed_stripped = self
                    .sentences
                    .get(&id)
                    .map(|s| strip_trailing_punct_and_space(&s.latest_text))
                    .unwrap_or("");
                if strip_trailing_punct_and_space(&partial.source_text) != closed_stripped {
                    partial.cancel.cancel();
                }
            }
        }

        let already_up_to_date = self
            .sentences
            .get(&id)
            .is_some_and(Self::is_closed_translation_up_to_date);

        if already_up_to_date {
            // Same text re-closed (ignoring surrounding whitespace): keep Done and do not re-translate.
            self.drop_queued_closed(id);
            if let Some(state) = self.sentences.get_mut(&id) {
                state.entry_state = EntryState::Done;
                if upsert.should_emit_upsert(has_speaker_attribution, state) {
                    self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
                }
            }
            self.maybe_dispatch_closed(actions);
            self.evict_old_sentences();
            return;
        }

        let latest_trimmed = self
            .sentences
            .get(&id)
            .map(|s| s.latest_text.trim().to_string())
            .unwrap_or_default();

        let same_closed_in_flight = self.in_flight_closed.as_ref().is_some_and(|closed| {
            closed.sentence_id == id && closed.source_text.trim() == latest_trimmed
        });

        if !same_closed_in_flight {
            // If an older revision of this same ID with different text is already being
            // closed-translated, cancel it and enqueue this ID so the revised text is
            // translated next (P7).
            if let Some(ref closed) = self.in_flight_closed {
                if closed.sentence_id == id && closed.seq < seq {
                    closed.cancel.cancel();
                }
            }

            // If this ID was waiting for a retry with older text, drop the stale retry and enqueue fresh.
            if self
                .pending_closed_retry
                .as_ref()
                .is_some_and(|r| r.sentence_id == id && r.seq < seq)
            {
                self.pending_closed_retry = None;
            }

            if !self.closed_queue.contains(&id) {
                self.closed_queue.push_back(id);
            }
        }

        self.update_backlog_guard();

        if let Some(state) = self.sentences.get(&id) {
            if upsert.should_emit_upsert(has_speaker_attribution, state) {
                self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            }
        }

        self.maybe_dispatch_closed(actions);
        self.evict_old_sentences();
    }

    fn on_ui_command(&mut self, cmd: UiCommand, actions: &mut Vec<PipelineAction>) {
        match cmd {
            UiCommand::CancelReply => self.cancel_reply(),
            UiCommand::RequestReply => self.on_request_reply(actions),
            UiCommand::RequestSummary => self.on_request_summary(actions),
            UiCommand::Quit => {
                self.shutdown();
                actions.push(PipelineAction::Shutdown);
            }
            UiCommand::ClearLive { keep_from } => self.on_clear_live(keep_from, actions),
            UiCommand::Compose { id, text } => self.on_compose(id, text, actions),
            UiCommand::LoadOlderHistory { before, limit } => {
                self.on_load_older_history(before, limit, actions);
            }
            UiCommand::SaveLive { range } => self.on_save_live(range, actions),
            UiCommand::RequestRangeSummary { from, to } => {
                self.on_request_range_summary(from, to, actions);
            }
            UiCommand::SaveRangeSummary => self.on_save_range_summary(actions),
            UiCommand::AddMemo { at, text } => {
                let now = self.clock.now();
                self.notes.on_add_memo(at, &text, now, self.ui.as_ref());
                self.vault.dirty = true;
            }
            UiCommand::PinKeynote { at, text } => {
                let now = self.clock.now();
                self.notes.on_pin_keynote(at, &text, now, self.ui.as_ref());
                self.vault.dirty = true;
            }
            UiCommand::RemoveNoteItem { note, at, text } => {
                let now = self.clock.now();
                self.notes
                    .on_remove_note_item(note, at, text, now, self.ui.as_ref());
            }
            UiCommand::EditNoteItem {
                note,
                at,
                old_text,
                new_text,
            } => {
                let now = self.clock.now();
                self.notes.on_edit_note_item(
                    EditNoteItemInput {
                        note_id: note,
                        at,
                        old_text,
                        new_text,
                    },
                    now,
                    self.ui.as_ref(),
                );
                self.vault.dirty = true;
            }
            UiCommand::LoadAnnotations { from, to } => {
                self.on_load_annotations(from, to, actions);
            }
            UiCommand::RenameSpeaker { cluster_id, name } => {
                self.on_rename_speaker(cluster_id, &name, actions);
            }
        }
    }

    fn on_load_annotations(
        &mut self,
        from: Timestamp,
        to: Timestamp,
        actions: &mut Vec<PipelineAction>,
    ) {
        if from > to {
            self.ui.send(UiUpdate::Annotations(Vec::new()));
            return;
        }
        let Some(ref store) = self.store else {
            self.ui.send(UiUpdate::Annotations(Vec::new()));
            return;
        };
        actions.push(PipelineAction::LoadAnnotations {
            data_dir: store.data_dir().to_path_buf(),
            from,
            to,
        });
    }

    fn on_load_older_history(
        &mut self,
        before: Timestamp,
        limit: u32,
        actions: &mut Vec<PipelineAction>,
    ) {
        if !self.config.history_enabled {
            self.ui.send(UiUpdate::HistoryOlder {
                entries: Vec::new(),
                reached_start: true,
            });
            return;
        }
        let Some(ref store) = self.store else {
            self.ui.send(UiUpdate::HistoryOlder {
                entries: Vec::new(),
                reached_start: true,
            });
            return;
        };

        let clamped_limit = (limit as usize).min(MAX_OLDER_HISTORY_LIMIT);
        actions.push(PipelineAction::LoadOlderHistory {
            store: store.clone(),
            before,
            limit: clamped_limit,
        });
    }

    fn on_save_live(&mut self, range: SaveRange, actions: &mut Vec<PipelineAction>) {
        let Some(ref store) = self.store else {
            self.ui.send(UiUpdate::SaveResult(SaveOutcome::Empty));
            return;
        };

        let now = self.clock.now();
        let (from, to) = self.resolve_save_range(range, now);
        let saved_dir = self.saved_dir.clone().unwrap_or_else(|| store.saved_dir());

        actions.push(PipelineAction::SaveLive {
            store: store.clone(),
            saved_dir,
            from,
            to,
        });
    }

    fn on_request_range_summary(
        &mut self,
        from: Timestamp,
        to: Timestamp,
        actions: &mut Vec<PipelineAction>,
    ) {
        let now = self.clock.now();
        let llm_available = self.sync_llm_availability();
        if self.config.history_enabled && self.store.is_some() && !llm_available {
            self.notify_missing_key_once();
        }
        let job_id = self.alloc_job_id();
        self.range_summary.on_request(RangeSummaryRequestCtx {
            from,
            to,
            now,
            utc_offset: self.utc_offset,
            job_id,
            store: self.store.as_ref(),
            history_enabled: self.config.history_enabled,
            llm_available,
            ui: self.ui.as_ref(),
            actions,
        });
    }

    fn on_range_lines_loaded(
        &mut self,
        job_id: u64,
        result: Result<Vec<LogEntry>, String>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let llm_available = self.sync_llm_availability();
        if !llm_available {
            self.notify_missing_key_once();
        }
        let target = self.languages.current().target;
        self.range_summary.on_lines_loaded(
            job_id,
            result,
            target,
            llm_available,
            self.ui.as_ref(),
            actions,
        );
    }

    fn on_save_range_summary(&mut self, actions: &mut Vec<PipelineAction>) {
        let Some(summary) = self.range_summary.last_done().cloned() else {
            self.ui.send(UiUpdate::SaveResult(SaveOutcome::Empty));
            return;
        };
        let Some(saved_dir) = self
            .saved_dir
            .clone()
            .or_else(|| self.store.as_ref().map(DataStore::saved_dir))
        else {
            self.ui.send(UiUpdate::SaveResult(SaveOutcome::Empty));
            return;
        };
        actions.push(PipelineAction::SaveRangeSummary {
            saved_dir,
            offset: self.utc_offset,
            summary,
        });
    }

    fn resolve_save_range(&self, range: SaveRange, now: Timestamp) -> (Timestamp, Timestamp) {
        match range {
            SaveRange::LastMinutes(minutes) => {
                let delta_ms = i64::from(minutes).saturating_mul(60_000);
                let from = Timestamp::from_millis(now.as_millis().saturating_sub(delta_ms));
                (from, now)
            }
            SaveRange::SinceClear => {
                let from = self.last_clear_at.or(self.started_at).unwrap_or(now);
                (from, now)
            }
            SaveRange::Today => local_day_bounds(now, self.utc_offset),
            SaveRange::Between { from, to } => (from, to),
        }
    }

    /// Topic hint, note items, glossary (manual plus session-promoted vault entries), and vault
    /// background shared by live translate, reply, and Say prompts (M1-C4, M2-C5); `None` when
    /// all are empty.
    fn build_prompt_context(&self) -> Option<PromptContext> {
        let topic = self.config.context_hint.trim();
        let notes = self.notes.context_notes();
        let mut glossary = if self.vault.glossary.is_empty() {
            self.glossary.clone()
        } else {
            let active = format!(
                "{topic}\n{}\n{}",
                notes.join("\n"),
                self.recent_caption_texts().join("\n")
            );
            merge_prompt_glossary(&self.glossary, &self.vault.glossary, &active)
        };
        // M3: the active named speaker's profile note leads the glossary unless glossary.json
        // already defines that name.
        if let Some((name, Some(note))) = self.active_confirmed_speaker() {
            if !self
                .glossary
                .iter()
                .any(|e| e.term.eq_ignore_ascii_case(name))
            {
                glossary.retain(|e| !e.term.eq_ignore_ascii_case(name));
                glossary.insert(
                    0,
                    GlossaryEntry {
                        term: name.to_string(),
                        aliases: Vec::new(),
                        note: Some(note.to_string()),
                    },
                );
            }
        }
        let ctx = PromptContext {
            topic: (!topic.is_empty()).then(|| topic.to_string()),
            notes,
            glossary,
            background: self.vault.background.clone(),
        };
        (!ctx.is_empty()).then_some(ctx)
    }

    /// Newest non-empty caption lines since the last `ClearLive`, oldest-first.
    fn recent_caption_texts(&self) -> Vec<String> {
        let mut texts: Vec<String> = self
            .sentence_order
            .iter()
            .rev()
            .filter(|id| **id >= self.reply_floor)
            .filter_map(|id| self.sentences.get(id))
            .map(|s| s.latest_text.trim())
            .filter(|t| !t.is_empty())
            .take(QUERY_CAPTIONS)
            .map(str::to_string)
            .collect();
        texts.reverse();
        texts
    }

    /// Dispatches one background vault search when new session signals changed the extracted
    /// query and the cooldown has passed (M2-C5).
    fn maybe_dispatch_vault_search(&mut self, actions: &mut Vec<PipelineAction>) {
        let now = self.clock.now();
        if self.vault.phase != VaultPhase::Ready
            || self.vault.in_flight
            || !self.vault.dirty
            || self
                .vault
                .last_query_at
                .is_some_and(|prev| now.saturating_elapsed_ms(prev) < VAULT_REFRESH_COOLDOWN_MS)
        {
            return;
        }
        self.vault.dirty = false;
        let known: Vec<GlossaryEntry> = self
            .glossary
            .iter()
            .chain(&self.vault.glossary)
            .cloned()
            .collect();
        let topic = self.config.context_hint.trim();
        let mut terms = extract_query_terms(
            (!topic.is_empty()).then_some(topic),
            &self.notes.context_notes(),
            &self.recent_caption_texts(),
            &known,
        );
        // M3: the active named speaker is always the first search term.
        if let Some((name, _)) = self.active_confirmed_speaker() {
            terms.retain(|t| !t.eq_ignore_ascii_case(name));
            terms.insert(0, name.to_string());
            terms.truncate(VAULT_MAX_QUERY_TERMS);
        }
        let mut key: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        key.sort();
        let key = key.join("\n");
        if key.is_empty() || key == self.vault.last_query_key {
            return;
        }
        self.vault.in_flight = true;
        self.vault.last_query_at = Some(now);
        self.vault.last_query_key = key;
        actions.push(PipelineAction::SearchVaultContext {
            generation: self.vault.generation,
            terms,
        });
    }

    /// Name and profile note of the most recent session speaker when it is a confirmed saved
    /// profile (M3).
    fn active_confirmed_speaker(&self) -> Option<(&str, Option<&str>)> {
        self.diarize
            .as_ref()
            .and_then(|d| d.tracker.active_confirmed_speaker())
    }

    /// Dispatches one speaker embedding for a closed sentence not spoken by the user once the speaker model is
    /// ready (M3). Uses the attached meter even while Me/Them attribution is off.
    fn maybe_dispatch_embedding(&mut self, id: SentenceId, actions: &mut Vec<PipelineAction>) {
        let (Some(d), Some(attr)) = (self.diarize.as_ref(), self.speaker_attribution.as_ref())
        else {
            return;
        };
        let Some(state) = self.sentences.get_mut(&id) else {
            return;
        };
        if !d.ready || state.diarize_requested || state.speaker == Some(Speaker::Me) {
            return;
        }
        let Some((from, to, _)) = state.audio_window(&attr.params) else {
            return;
        };
        let source = if state.audio_origin == Some(AudioOrigin::Mic) {
            CaptureSource::Microphone
        } else {
            CaptureSource::SystemOutput
        };
        let pcm = attr.meter.pcm_16k(source, from, to, MAX_EMBED_AUDIO_MS);
        if pcm.is_empty() {
            return;
        }
        state.diarize_requested = true;
        actions.push(PipelineAction::EmbedSentence {
            id,
            generation: d.generation,
            pcm,
        });
    }

    fn on_diarizer_ready(&mut self, result: Result<(), String>) {
        let Some(d) = self.diarize.as_mut() else {
            return;
        };
        match result {
            Ok(()) => {
                d.ready = true;
                if d.downloading {
                    self.ui
                        .send(UiUpdate::Notice("Speaker separation ready.".to_string()));
                }
            }
            Err(err) => self.ui.send(UiUpdate::Notice(format!(
                "Speaker separation unavailable: {err}"
            ))),
        }
    }

    fn on_sentence_embedded(
        &mut self,
        id: SentenceId,
        generation: u64,
        embedding: Vec<f32>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let (Some(d), Some(state)) = (self.diarize.as_mut(), self.sentences.get(&id)) else {
            return;
        };
        if generation != d.generation {
            return;
        }
        let text = state.latest_text.trim().to_string();
        if let Some(outcome) = d.tracker.assign(id, embedding, text, state.at) {
            if let Some(profiles) = outcome.profiles_to_save {
                actions.push(PipelineAction::SaveSpeakerProfiles(profiles));
            }
            self.apply_speaker_label(&outcome.updated_sentences, &outcome.label);
        }
    }

    /// Labels a sentence from the speaker id its transcription source reported.
    fn apply_source_speaker(&mut self, id: SentenceId) {
        let (Some(d), Some(state)) = (self.diarize.as_mut(), self.sentences.get(&id)) else {
            return;
        };
        let Some(ref hint) = state.source_speaker else {
            return;
        };
        if id < self.reply_floor || state.speaker == Some(Speaker::Me) {
            return;
        }
        let text = state.latest_text.trim().to_string();
        let outcome = d.tracker.assign_hint(id, hint, text, state.at);
        // The note line and the final sample text exist only once the sentence is closed.
        if state.phase == Phase::Closed
            || state.speaker_label.as_deref() != Some(outcome.label.as_str())
        {
            self.apply_speaker_label(&outcome.updated_sentences, &outcome.label);
        }
    }

    fn on_rename_speaker(
        &mut self,
        cluster_id: u32,
        name: &str,
        actions: &mut Vec<PipelineAction>,
    ) {
        let now = self.clock.now();
        let Some(outcome) = self
            .diarize
            .as_mut()
            .and_then(|d| d.tracker.rename_cluster(cluster_id, name, now))
        else {
            return;
        };
        actions.push(PipelineAction::SaveSpeakerProfiles(outcome.profiles));
        self.apply_speaker_label(&outcome.updated_sentences, &outcome.label);
    }

    /// Shows `label` on the given live rows, note lines and history records, then refreshes
    /// the speaker list and the vault query (M3).
    fn apply_speaker_label(&mut self, ids: &[SentenceId], label: &str) {
        for &id in ids {
            let Some(state) = self.sentences.get_mut(&id) else {
                continue;
            };
            let changed = state.speaker_label.as_deref() != Some(label);
            self.notes.set_speaker_label(id, label);
            if !changed {
                continue;
            }
            state.speaker_label = Some(label.to_string());
            self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            if state.persisted_seq == 0 || !self.config.history_enabled {
                continue;
            }
            let Some(ref store) = self.store else {
                continue;
            };
            // Same (session, id): history loading keeps only this newest record.
            if let Err(err) = store.append_history_with_speaker_label(
                id,
                state.at,
                state.latest_text.clone(),
                state.translation.clone().unwrap_or_default(),
                state.persisted_model.as_str(),
                state.speaker,
                state.lang,
                state.speaker_label.clone(),
            ) {
                log::warn!("failed to append history id={id}: {err}");
            }
        }
        if let Some(d) = self.diarize.as_ref() {
            self.ui.send(UiUpdate::Speakers(d.tracker.summaries()));
        }
        self.vault.dirty = true;
    }

    fn on_compose(&mut self, id: ComposeId, text: String, actions: &mut Vec<PipelineAction>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }

        if !self.sync_llm_availability() {
            self.notify_missing_key_once();
            self.ui.send(UiUpdate::Compose {
                id,
                state: ComposeState::Failed {
                    message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                },
            });
            return;
        }

        let now = self.clock.now();
        self.evaluate_budget_guard(now);
        if self.partial_paused_by_budget {
            if let Some(limit) = self.config.max_hourly_usd {
                let hourly = self.cost_meter.hourly_usd(now);
                self.ui.send(UiUpdate::Compose {
                    id,
                    state: ComposeState::Failed {
                        message: format_budget_exceeded_message(hourly, limit),
                    },
                });
                return;
            }
        }

        let (source, target) = match resolve_compose_languages(self.languages.current()) {
            Ok(pair) => pair,
            Err(message) => {
                self.ui.send(UiUpdate::Compose {
                    id,
                    state: ComposeState::Failed {
                        message: message.to_string(),
                    },
                });
                return;
            }
        };

        let request = ComposeRequest {
            text: trimmed.to_string(),
            context: self.collect_compose_context(),
            source,
            target,
            prompt_context: self.build_prompt_context(),
        };
        self.ui.send(UiUpdate::Compose {
            id,
            state: ComposeState::Translating,
        });
        self.compose_queue.push_back(QueuedCompose {
            compose_id: id,
            request,
        });
        self.maybe_dispatch_compose(actions);
    }

    fn collect_compose_context(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .sentence_order
            .iter()
            .rev()
            .filter(|&&id| id >= self.reply_floor)
            .filter_map(|id| self.sentences.get(id))
            .filter(|s| !s.latest_text.trim().is_empty())
            .take(COMPOSE_CONTEXT_LINES)
            .map(|s| s.latest_text.clone())
            .collect();
        lines.reverse();
        lines
    }

    fn has_waiting_compose(&self, now: Timestamp) -> bool {
        !self.compose_queue.is_empty()
            || self
                .compose_retries
                .iter()
                .any(|r| now.as_millis() >= r.ready_at.as_millis())
    }

    fn fail_pending_compose(&mut self, message: &str) {
        for retry in self.compose_retries.drain(..) {
            self.ui.send(UiUpdate::Compose {
                id: retry.compose_id,
                state: ComposeState::Failed {
                    message: message.to_string(),
                },
            });
        }
        for queued in self.compose_queue.drain(..) {
            self.ui.send(UiUpdate::Compose {
                id: queued.compose_id,
                state: ComposeState::Failed {
                    message: message.to_string(),
                },
            });
        }
    }

    fn maybe_dispatch_compose(&mut self, actions: &mut Vec<PipelineAction>) {
        if self.compose_retries.is_empty() && self.compose_queue.is_empty() {
            return;
        }
        let now = self.clock.now();
        if !self.sync_llm_availability() {
            self.notify_missing_key_once();
            self.fail_pending_compose(MISSING_KEY_REPLY_MESSAGE);
            return;
        }
        if self.partial_paused_by_budget {
            if let Some(limit) = self.config.max_hourly_usd {
                let hourly = self.cost_meter.hourly_usd(now);
                let msg = format_budget_exceeded_message(hourly, limit);
                self.fail_pending_compose(&msg);
                return;
            }
        }

        while self.in_flight_compose.len() < MAX_IN_FLIGHT_COMPOSE {
            if let Some(pos) = self
                .compose_retries
                .iter()
                .position(|r| now.as_millis() >= r.ready_at.as_millis())
            {
                if let Some(retry) = self.compose_retries.remove(pos) {
                    self.dispatch_compose(retry.compose_id, retry.request, retry.attempt, actions);
                    continue;
                }
            }
            if let Some(queued) = self.compose_queue.pop_front() {
                self.dispatch_compose(queued.compose_id, queued.request, 0, actions);
                continue;
            }
            break;
        }
    }

    fn dispatch_compose(
        &mut self,
        compose_id: ComposeId,
        request: ComposeRequest,
        attempt: u8,
        actions: &mut Vec<PipelineAction>,
    ) {
        let job_id = self.alloc_job_id();
        let cancel = CancelToken::new();
        self.in_flight_compose.push(InFlightCompose {
            job_id,
            request: request.clone(),
            cancel: cancel.clone(),
        });
        actions.push(PipelineAction::StartCompose {
            job_id,
            compose_id,
            attempt,
            request,
            cancel,
        });
    }

    fn on_compose_result(
        &mut self,
        job_id: u64,
        compose_id: ComposeId,
        attempt: u8,
        outcome: Result<TranslateOutput, LlmError>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let Some(pos) = self
            .in_flight_compose
            .iter()
            .position(|c| c.job_id == job_id)
        else {
            return;
        };
        let finished = self.in_flight_compose.remove(pos);
        let now = self.clock.now();

        match outcome {
            Ok(output) => {
                if self
                    .cost_meter
                    .record_usage(&output.usage, now, true)
                    .is_some()
                {
                    self.flush_usage_days(true, None);
                }
                self.evaluate_budget_guard(now);
                self.ui.send(UiUpdate::Compose {
                    id: compose_id,
                    state: ComposeState::Done {
                        text: output.text,
                        target: finished.request.target,
                    },
                });
            }
            Err(LlmError::Cancelled) => {
                log::debug!("compose cancelled id={compose_id} job_id={job_id}");
            }
            Err(LlmError::MissingKey) => {
                self.activate_missing_key_mode();
                self.ui.send(UiUpdate::Compose {
                    id: compose_id,
                    state: ComposeState::Failed {
                        message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                    },
                });
                return;
            }
            Err(err) => {
                self.cost_meter.record_error();
                log::warn!("compose failed id={compose_id} attempt={attempt}: {err}");
                if attempt == 0 {
                    let delay_ms = match err {
                        LlmError::RateLimited { retry_after_ms } => retry_after_ms
                            .unwrap_or(CLOSED_RETRY_DEFAULT_DELAY_MS)
                            .min(RATE_LIMIT_MAX_DELAY_MS),
                        _ => CLOSED_RETRY_DEFAULT_DELAY_MS,
                    };
                    self.compose_retries.push_back(PendingComposeRetry {
                        compose_id,
                        request: finished.request,
                        ready_at: now.add_ms(i64::try_from(delay_ms).unwrap_or(i64::MAX)),
                        attempt: 1,
                    });
                } else {
                    self.ui.send(UiUpdate::Compose {
                        id: compose_id,
                        state: ComposeState::Failed {
                            message: err.to_string(),
                        },
                    });
                }
            }
        }

        self.maybe_dispatch_compose(actions);
        self.maybe_dispatch_closed(actions);
        self.maybe_dispatch_partial(actions);
    }

    fn on_clear_live(&mut self, keep_from: SentenceId, actions: &mut Vec<PipelineAction>) {
        // C-1: Monotonic floor for reply and translation context.
        if keep_from > self.reply_floor {
            self.reply_floor = keep_from;
        }
        let floor = self.reply_floor;

        // resume-plan 3.2: Drop startup history reply seed regardless of keep_from.
        self.reply_seed.clear();

        // C-3: Drop pre-clear pairs from closed translation context.
        self.completed_closed_context.retain(|c| c.id >= floor);

        // M2-C5: Drop vault background and stale in-flight results; keep the vault glossary.
        self.vault.clear_live();

        // M3: Forget session speakers and drop in-flight embeddings; keep saved profiles.
        if let Some(d) = self.diarize.as_mut() {
            d.generation += 1;
            d.tracker.clear_session();
            self.ui.send(UiUpdate::Speakers(Vec::new()));
        }

        // C-4: Cancel any in-flight reply and emit ReplyState::Idle; late deltas/results
        // from the cancelled worker are ignored by job_id matching.
        self.cancel_reply();

        // N-E5: End the current note (triggering automatic summary when eligible) and
        // immediately emit an empty NotesView for the new segment.
        let now = self.clock.now();
        self.last_clear_at = Some(now);
        let llm_available = self.sync_llm_availability();
        let target = self.languages.current().target;
        self.notes.on_clear_live(NotesDispatchCtx {
            now,
            llm_available,
            target,
            alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
            ui: self.ui.as_ref(),
            actions,
        });
    }

    fn on_request_summary(&mut self, actions: &mut Vec<PipelineAction>) {
        let now = self.clock.now();
        let llm_available = self.sync_llm_availability();
        if !llm_available {
            self.notify_missing_key_once();
        }
        let target = self.languages.current().target;
        let resume_source = if self.config.history_enabled {
            self.store
                .as_ref()
                .map(|store| (store.clone(), self.started_at.unwrap_or(now)))
        } else {
            None
        };
        self.notes.on_request_summary_with_resume(
            resume_source,
            NotesDispatchCtx {
                now,
                llm_available,
                target,
                alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
                ui: self.ui.as_ref(),
                actions,
            },
        );
    }

    fn on_note_lines_loaded(
        &mut self,
        note_id: NoteId,
        result: Result<Vec<LogEntry>, String>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let now = self.clock.now();
        let llm_available = self.sync_llm_availability();
        if !llm_available {
            self.notify_missing_key_once();
        }
        let target = self.languages.current().target;
        self.notes.on_note_lines_loaded(
            note_id,
            result,
            NotesDispatchCtx {
                now,
                llm_available,
                target,
                alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
                ui: self.ui.as_ref(),
                actions,
            },
        );
    }

    fn maybe_dispatch_notes_keynotes(&mut self, actions: &mut Vec<PipelineAction>) {
        let now = self.clock.now();
        let translation_enabled = self.is_translation_enabled();
        let llm_available = self.sync_llm_availability();
        let target = self.languages.current().target;
        self.notes.maybe_dispatch_keynotes(
            translation_enabled,
            NotesDispatchCtx {
                now,
                llm_available,
                target,
                alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
                ui: self.ui.as_ref(),
                actions,
            },
        );
    }

    fn on_keynotes_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        batch_end_seq: u64,
        last_line_at: Timestamp,
        outcome: Result<KeynoteOutput, LlmError>,
    ) {
        let now = self.clock.now();
        let effect = self.notes.on_keynotes_result(
            KeynotesResultInput {
                job_id,
                note_id,
                batch_end_seq,
                last_line_at,
                outcome,
            },
            now,
            self.ui.as_ref(),
        );
        self.apply_note_call_effect(effect, now);
        self.vault.dirty = true;
    }

    fn on_summary_delta(&mut self, job_id: u64, note_id: &NoteId, text: String) {
        let now = self.clock.now();
        self.notes
            .on_summary_delta(job_id, note_id, text, now, self.ui.as_ref());
    }

    fn on_summary_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        auto: bool,
        title: String,
        outcome: Result<SummaryOutput, LlmError>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let now = self.clock.now();
        let llm_available = self.sync_llm_availability();
        let target = self.languages.current().target;
        let effect = self.notes.on_summary_result(
            SummaryResultInput {
                job_id,
                note_id,
                auto,
                title,
                outcome,
            },
            NotesDispatchCtx {
                now,
                llm_available,
                target,
                alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
                ui: self.ui.as_ref(),
                actions,
            },
        );
        self.apply_note_call_effect(effect, now);
    }

    fn on_brief_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        outcome: Result<BriefOutput, LlmError>,
        actions: &mut Vec<PipelineAction>,
    ) {
        let now = self.clock.now();
        let effect = self.notes.on_brief_result(
            BriefResultInput {
                job_id,
                note_id,
                outcome,
            },
            BriefDispatchCtx {
                now,
                alloc_job_id: &mut job_id_allocator(&mut self.next_job_id),
                ui: self.ui.as_ref(),
                actions,
            },
        );
        self.apply_note_call_effect(effect, now);
    }

    fn apply_note_call_effect(&mut self, effect: NoteCallEffect, now: Timestamp) {
        match effect {
            NoteCallEffect::None => {}
            NoteCallEffect::Usage(usage) => {
                if self.cost_meter.record_usage(&usage, now, false).is_some() {
                    self.flush_usage_days(true, None);
                }
            }
            NoteCallEffect::MissingKey => {
                self.activate_missing_key_mode();
            }
            NoteCallEffect::Error => {
                self.cost_meter.record_error();
            }
        }
    }

    fn cancel_reply(&mut self) {
        if let Some(reply) = self.in_flight_reply.take() {
            reply.cancel.cancel();
            self.ui.send(UiUpdate::Reply(ReplyState::Idle));
        }
    }

    fn on_request_reply(&mut self, actions: &mut Vec<PipelineAction>) {
        // R1: Ignore while a reply is already being generated.
        if self.in_flight_reply.is_some() {
            return;
        }

        let target = self.llm_available.active_reply_backend();
        if !target.is_cli() && !self.sync_llm_availability() {
            self.notify_missing_key_once();
            self.ui.send(UiUpdate::Reply(ReplyState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            }));
            return;
        }

        // R2 + R3: Build transcript context lines.
        let lines = self.collect_reply_lines();
        if lines.is_empty() {
            self.ui.send(UiUpdate::Reply(ReplyState::Failed {
                message: NO_CAPTIONS_MESSAGE.to_string(),
            }));
            return;
        }

        let job_id = self.alloc_job_id();
        let cancel = CancelToken::new();
        self.in_flight_reply = Some(InFlightReply {
            job_id,
            is_cli: target.is_cli(),
            cancel: cancel.clone(),
            last_delta_sent_at: None,
            pending_delta: None,
        });

        self.ui.send(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));

        let langs = self.languages.current();
        actions.push(PipelineAction::StartReply {
            job_id,
            target,
            request: ReplyRequest {
                lines,
                conversation: langs.heard,
                gloss: langs.target,
                prompt_context: self.build_prompt_context(),
            },
            cancel,
        });
    }

    fn collect_reply_lines(&self) -> Vec<String> {
        let now = self.clock.now();
        let max_age_ms = self.config.reply_context_seconds.saturating_mul(1_000);

        let mut all: Vec<ReplyCandidate<'_>> =
            Vec::with_capacity(self.reply_seed.len() + self.sentence_order.len());
        let mut fresh: Vec<ReplyCandidate<'_>> = Vec::new();

        for seed in &self.reply_seed {
            let cand = ReplyCandidate {
                speaker: seed.speaker,
                text: seed.text.as_str(),
                label: seed.speaker_label.as_deref(),
            };
            all.push(cand);
            if now.saturating_elapsed_ms(seed.at) <= max_age_ms {
                fresh.push(cand);
            }
        }

        for id in &self.sentence_order {
            if *id < self.reply_floor {
                continue;
            }
            if let Some(s) = self.sentences.get(id) {
                if s.latest_text.trim().is_empty() {
                    continue;
                }
                let cand = ReplyCandidate {
                    speaker: s.speaker,
                    text: s.latest_text.as_str(),
                    label: s.speaker_label.as_deref(),
                };
                all.push(cand);
                if now.saturating_elapsed_ms(s.at) <= max_age_ms {
                    fresh.push(cand);
                }
            }
        }

        if all.is_empty() {
            return Vec::new();
        }

        let selected: &[ReplyCandidate<'_>] = if !fresh.is_empty() {
            let keep = self.config.reply_context_lines;
            let start = fresh.len().saturating_sub(keep);
            &fresh[start..]
        } else {
            let start = all.len().saturating_sub(REPLY_FALLBACK_LINES);
            &all[start..]
        };

        // SP-7: When speaker attribution is inactive and no line has a diarization label (M3),
        // preserve exact byte-for-byte behavior.
        if !self.is_speaker_attribution_active() && selected.iter().all(|c| c.label.is_none()) {
            return selected.iter().map(|c| c.text.to_string()).collect();
        }

        // SP-7: Trim trailing Me lines after the last Them/Unknown/None line; fail if none.
        let Some(last_them_idx) = selected
            .iter()
            .rposition(|c| !matches!(c.speaker, Some(Speaker::Me)))
        else {
            return Vec::new();
        };

        selected[..=last_them_idx]
            .iter()
            .map(|c| {
                let prefix = match (c.speaker, c.label) {
                    (Some(Speaker::Me), _) => "Me",
                    (_, Some(label)) => label,
                    _ => "Them",
                };
                format!("{prefix}: {}", c.text)
            })
            .collect()
    }

    fn on_reply_delta(&mut self, job_id: u64, text: String) {
        let now = self.clock.now();
        let Some(ref mut reply) = self.in_flight_reply else {
            return;
        };
        if reply.job_id != job_id {
            return;
        }

        let can_send = match reply.last_delta_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= REPLY_DELTA_MIN_INTERVAL_MS,
        };

        if can_send {
            reply.last_delta_sent_at = Some(now);
            reply.pending_delta = None;
            self.ui
                .send(UiUpdate::Reply(ReplyState::Generating { text }));
        } else {
            reply.pending_delta = Some(text);
        }
    }

    fn on_reply_result(&mut self, job_id: u64, outcome: Result<ReplyOutput, LlmError>) {
        let Some(reply) = self.in_flight_reply.take_if(|r| r.job_id == job_id) else {
            return;
        };

        let now = self.clock.now();
        match outcome {
            Ok(output) => {
                if reply.is_cli {
                    if self.cost_meter.check_rollover(now).is_some() {
                        self.flush_usage_days(true, None);
                    }
                } else {
                    if self
                        .cost_meter
                        .record_usage(&output.usage, now, false)
                        .is_some()
                    {
                        self.flush_usage_days(true, None);
                    }
                    self.evaluate_budget_guard(now);
                }
                self.ui.send(UiUpdate::Reply(ReplyState::Done(output)));
            }
            Err(LlmError::Cancelled) => {
                self.ui.send(UiUpdate::Reply(ReplyState::Idle));
            }
            Err(LlmError::MissingKey) => {
                self.activate_missing_key_mode();
                self.ui.send(UiUpdate::Reply(ReplyState::Failed {
                    message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                }));
            }
            Err(err) => {
                self.cost_meter.record_error();
                log::warn!("reply suggestion failed: {err}");
                self.ui.send(UiUpdate::Reply(ReplyState::Failed {
                    message: err.to_string(),
                }));
            }
        }
    }

    fn on_translate_result(
        &mut self,
        result: TranslateResultInput,
        actions: &mut Vec<PipelineAction>,
    ) {
        let TranslateResultInput {
            job_id,
            sentence_id,
            seq,
            kind,
            source_text,
            attempt,
            outcome,
        } = result;
        let now = self.clock.now();

        let mut finished_langs: Option<(Option<Lang>, Lang)> = None;
        match kind {
            TranslateKind::Closed => {
                if self
                    .in_flight_closed
                    .as_ref()
                    .is_some_and(|c| c.job_id == job_id)
                {
                    if let Some(c) = self.in_flight_closed.take() {
                        finished_langs = Some((c.source_lang, c.target_lang));
                    }
                }
            }
            TranslateKind::Partial => {
                if self
                    .in_flight_partial
                    .as_ref()
                    .is_some_and(|p| p.job_id == job_id)
                {
                    if let Some(p) = self.in_flight_partial.take() {
                        finished_langs = Some((p.source_lang, p.target_lang));
                    }
                }
            }
        }

        // G-2 / SP-6: Drop translation results while translation is disabled, from jobs
        // predating a disable/Me toggle, or for a sentence currently suppressed as Me.
        let dropped_for_me = self.sentences.get(&sentence_id).is_some_and(|s| {
            self.should_skip_translation_for_speaker(s.speaker)
                || job_id < s.min_valid_translate_job_id
        });
        if !self.is_translation_enabled()
            || job_id < self.min_valid_translate_job_id
            || dropped_for_me
        {
            if let Ok(output) = outcome {
                if self
                    .cost_meter
                    .record_usage(&output.usage, now, true)
                    .is_some()
                {
                    self.flush_usage_days(true, None);
                }
                self.evaluate_budget_guard(now);
            }
            log::debug!(
                "dropping translation result from disabled switch or Me speaker id={sentence_id} kind={kind:?} job_id={job_id}"
            );
            self.update_backlog_guard();
            self.maybe_dispatch_compose(actions);
            self.maybe_dispatch_closed(actions);
            self.maybe_dispatch_partial(actions);
            self.evict_old_sentences();
            return;
        }

        match outcome {
            Ok(output) => {
                if self
                    .cost_meter
                    .record_usage(&output.usage, now, true)
                    .is_some()
                {
                    self.flush_usage_days(true, None);
                }
                self.evaluate_budget_guard(now);
                let (source_lang, target_lang) = finished_langs.unwrap_or_else(|| {
                    let cur = self.caption_languages();
                    (cur.heard, cur.target)
                });
                self.apply_translation_success(TranslationSuccess {
                    sentence_id,
                    seq,
                    kind,
                    source_text,
                    source_lang,
                    target_lang,
                    output,
                });
            }
            Err(LlmError::Cancelled) => {
                log::debug!("translation cancelled id={sentence_id} kind={kind:?} seq={seq}");
            }
            Err(LlmError::MissingKey) => {
                self.activate_missing_key_mode();
                if kind == TranslateKind::Closed {
                    if let Some(state) = self.sentences.get_mut(&sentence_id) {
                        if state.phase == Phase::Closed {
                            state.entry_state = EntryState::Done;
                            state.completed_without_translation = true;
                            self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
                        }
                    }
                    self.persist_closed_sentence(sentence_id, seq, &source_text, "", "");
                }
                return;
            }
            Err(err) => {
                self.cost_meter.record_error();
                log::warn!(
                    "translation failed id={sentence_id} kind={kind:?} attempt={attempt}: {err}"
                );
                if kind == TranslateKind::Closed {
                    self.handle_closed_failure(sentence_id, seq, attempt, &err, now);
                }
            }
        }

        self.update_backlog_guard();
        self.maybe_dispatch_compose(actions);
        self.maybe_dispatch_closed(actions);
        self.maybe_dispatch_partial(actions);
        self.evict_old_sentences();
    }

    fn apply_translation_success(&mut self, success: TranslationSuccess) {
        let TranslationSuccess {
            sentence_id,
            seq,
            kind,
            source_text,
            source_lang,
            target_lang,
            output,
        } = success;
        let Some(state) = self.sentences.get_mut(&sentence_id) else {
            return;
        };

        // P5: Drop stale results when a newer text's translation has already been applied,
        // or when a late partial arrives after a Closed translation was already applied.
        if seq < state.translated_seq {
            log::debug!(
                "dropping stale translation id={sentence_id} seq={seq} < translated_seq={}",
                state.translated_seq
            );
            return;
        }
        if kind == TranslateKind::Partial {
            if seq <= state.last_closed_translated_seq {
                log::debug!(
                    "dropping late partial predating closed translation id={sentence_id} seq={seq}"
                );
                return;
            }
            if state.phase == Phase::Closed {
                let matches_closed_text = strip_trailing_punct_and_space(&source_text)
                    == strip_trailing_punct_and_space(&state.latest_text);
                if Self::is_closed_translation_up_to_date(state)
                    || state.entry_state == EntryState::Failed
                    || !matches_closed_text
                {
                    log::debug!(
                        "dropping late partial for closed sentence id={sentence_id} seq={seq}"
                    );
                    return;
                }
            }
        }
        if kind == TranslateKind::Closed && seq <= state.last_closed_translated_seq {
            return;
        }

        // Preserve any existing displayed translation if a provider returns an empty string.
        if !output.text.trim().is_empty() || state.translation.is_none() {
            state.translation = Some(output.text.clone());
        }
        state.translated_seq = seq;
        state.translated_source = Some(source_text.clone());
        if kind == TranslateKind::Closed {
            state.last_closed_translated_source = Some(source_text.clone());
            state.last_closed_translated_seq = seq;
            state.entry_state = EntryState::Done;
        } else if state.phase == Phase::Closed {
            // Pre-close matching partial displayed while Closed translation is still pending.
            state.entry_state = EntryState::Translating;
        } else {
            state.entry_state = EntryState::Done;
        }

        let entry = state.to_log_entry();
        self.ui.send(UiUpdate::EntryUpsert(entry));

        if kind == TranslateKind::Closed {
            self.notes
                .record_closed_translation(sentence_id, &output.text);
            self.persist_closed_sentence(
                sentence_id,
                seq,
                &source_text,
                &output.text,
                &output.usage.model,
            );
            self.upsert_closed_context(
                sentence_id,
                source_lang,
                target_lang,
                ContextPair {
                    source: source_text,
                    translation: output.text,
                },
            );
        }
    }

    fn handle_closed_failure(
        &mut self,
        sentence_id: SentenceId,
        seq: u64,
        attempt: u8,
        err: &LlmError,
        now: Timestamp,
    ) {
        let still_relevant = self
            .sentences
            .get(&sentence_id)
            .is_some_and(|s| s.phase == Phase::Closed && s.latest_seq == seq);
        if !still_relevant {
            return;
        }

        // P8: Retry once after 500ms (or retry_after_ms capped at 10s for RateLimited).
        if attempt == 0 {
            let delay_ms = match err {
                LlmError::RateLimited { retry_after_ms } => retry_after_ms
                    .unwrap_or(CLOSED_RETRY_DEFAULT_DELAY_MS)
                    .min(RATE_LIMIT_MAX_DELAY_MS),
                _ => CLOSED_RETRY_DEFAULT_DELAY_MS,
            };
            self.pending_closed_retry = Some(PendingClosedRetry {
                sentence_id,
                seq,
                ready_at: now.add_ms(i64::try_from(delay_ms).unwrap_or(i64::MAX)),
                attempt: 1,
            });
            return;
        }

        // Retry also failed: mark entry Failed and proceed to the next closed sentence.
        if let Some(state) = self.sentences.get_mut(&sentence_id) {
            if state.latest_seq == seq && state.phase == Phase::Closed {
                state.entry_state = EntryState::Failed;
                self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
            }
        }
    }

    fn on_tick(&mut self, actions: &mut Vec<PipelineAction>) {
        let now = self.clock.now();

        // Check midnight rollover on every tick (A4.5).
        if self.cost_meter.check_rollover(now).is_some() {
            self.flush_usage_days(true, None);
        }

        // RT-3: Poll activity meter for asynchronous failures and notify once.
        if let Some(ref attr) = self.speaker_attribution {
            if let Some(err) = attr.meter.take_failure() {
                log::warn!("activity meter failed: {err}");
                if !self.meter_failure_notified {
                    self.meter_failure_notified = true;
                    let reason = if err.message.trim().is_empty() {
                        err.to_string()
                    } else {
                        err.message
                    };
                    self.ui.send(UiUpdate::Notice(format!(
                        "Speaker detection stopped: {reason}"
                    )));
                }
            }
        }

        // Flush throttled reply delta if 100ms has elapsed (R4).
        if let Some(ref mut reply) = self.in_flight_reply {
            if reply.pending_delta.is_some() {
                let can_send = match reply.last_delta_sent_at {
                    None => true,
                    Some(prev) => now.saturating_elapsed_ms(prev) >= REPLY_DELTA_MIN_INTERVAL_MS,
                };
                if can_send {
                    if let Some(text) = reply.pending_delta.take() {
                        reply.last_delta_sent_at = Some(now);
                        self.ui
                            .send(UiUpdate::Reply(ReplyState::Generating { text }));
                    }
                }
            }
        }

        // Flush throttled summary deltas (100ms) and note line counts (1s) (N-E4).
        self.notes.on_tick_flush_ui(now, self.ui.as_ref());
        self.range_summary.on_tick_flush(now, self.ui.as_ref());

        // Re-evaluate hourly budget pause after 5 minutes (P10).
        self.evaluate_budget_guard(now);

        // Dispatch pending compose (C-2 priority), closed retry (P8), queued closed/partial translation, and live keynotes.
        self.maybe_dispatch_compose(actions);
        self.maybe_dispatch_closed(actions);
        self.maybe_dispatch_partial(actions);
        self.maybe_dispatch_notes_keynotes(actions);
        self.maybe_dispatch_vault_search(actions);

        // Push StatsSnapshot once per second (T4.5).
        let should_send_stats = match self.last_stats_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= STATS_INTERVAL_MS,
        };
        if should_send_stats {
            self.emit_stats(now);
        }

        // Save unsaved spend to usage.json every 15 seconds (T4.5).
        if now.saturating_elapsed_ms(self.last_usage_save_at) >= USAGE_SAVE_INTERVAL_MS
            && self.flush_usage_days(false, None)
        {
            self.last_usage_save_at = now;
        }
    }

    fn emit_stats(&mut self, now: Timestamp) {
        let partial_on = self.is_partial_translation_active();
        let snapshot = self.cost_meter.snapshot(now, partial_on);
        self.ui.send(UiUpdate::Stats(snapshot));
        self.last_stats_sent_at = Some(now);
    }

    fn maybe_dispatch_closed(&mut self, actions: &mut Vec<PipelineAction>) {
        if !self.is_translation_enabled() || self.in_flight_closed.is_some() {
            return;
        }
        let now = self.clock.now();
        if self.has_waiting_compose(now) {
            return;
        }
        if !self.sync_llm_availability() {
            if !self.closed_queue.is_empty() || self.pending_closed_retry.is_some() {
                self.flush_pending_without_key();
            }
            return;
        }

        let langs = self.caption_languages();

        // P8: Honor an active closed retry before advancing to later queued sentences.
        if let Some(ref retry) = self.pending_closed_retry {
            if now.as_millis() < retry.ready_at.as_millis() {
                return;
            }
            let retry = self.pending_closed_retry.take();
            if let Some(retry) = retry {
                let valid = self
                    .sentences
                    .get(&retry.sentence_id)
                    .is_some_and(|s| s.phase == Phase::Closed && s.latest_seq == retry.seq);
                if valid {
                    if self.skip_closed_for_language(retry.sentence_id, langs) {
                        self.complete_closed_without_translation(retry.sentence_id);
                    } else {
                        self.dispatch_closed_sentence(
                            retry.sentence_id,
                            retry.attempt,
                            langs,
                            actions,
                        );
                        return;
                    }
                }
            }
        }

        // P1: Pop next valid closed sentence in FIFO order.
        while let Some(id) = self.closed_queue.pop_front() {
            self.update_backlog_guard();
            let needs_translate = self.sentences.get(&id).is_some_and(|s| {
                s.phase == Phase::Closed && !Self::is_closed_translation_up_to_date(s)
            });
            if needs_translate {
                if self.skip_closed_for_language(id, langs) {
                    self.complete_closed_without_translation(id);
                } else {
                    self.dispatch_closed_sentence(id, 0, langs, actions);
                    return;
                }
            }
        }
    }

    fn skip_closed_for_language(&self, id: SentenceId, langs: LanguageSettings) -> bool {
        langs.same_language()
            || self
                .sentences
                .get(&id)
                .is_some_and(|s| self.should_skip_same_language_sentence(s, langs.target))
    }

    fn complete_closed_without_translation(&mut self, id: SentenceId) {
        if let Some((seq, source, entry)) = self.sentences.get_mut(&id).and_then(|s| {
            if s.phase == Phase::Closed
                && !Self::is_closed_translation_up_to_date(s)
                && !s.completed_without_translation
            {
                let streaming = self.config.stt_backend.is_streaming();
                s.clear_skipped_translation(streaming);
                if streaming {
                    s.min_valid_translate_job_id = self.next_job_id.saturating_add(1);
                }
                s.entry_state = EntryState::Done;
                s.completed_without_translation = true;
                Some((s.latest_seq, s.latest_text.clone(), s.to_log_entry()))
            } else {
                None
            }
        }) {
            self.ui.send(UiUpdate::EntryUpsert(entry));
            self.persist_closed_sentence(id, seq, &source, "", "");
        }
    }

    fn is_closed_translation_up_to_date(s: &SentenceState) -> bool {
        let target = s.latest_text.trim();
        s.last_closed_translated_source
            .as_deref()
            .is_some_and(|prev| prev.trim() == target)
            && s.translated_source
                .as_deref()
                .is_some_and(|cur| cur.trim() == target)
    }

    fn dispatch_closed_sentence(
        &mut self,
        id: SentenceId,
        attempt: u8,
        langs: LanguageSettings,
        actions: &mut Vec<PipelineAction>,
    ) {
        let context = self.build_closed_context(id, langs.heard, langs.target);
        let Some((seq, text, entry)) = self.sentences.get_mut(&id).map(|s| {
            s.entry_state = EntryState::Translating;
            (s.latest_seq, s.latest_text.clone(), s.to_log_entry())
        }) else {
            return;
        };

        self.ui.send(UiUpdate::EntryUpsert(entry));

        let job_id = self.alloc_job_id();
        let cancel = CancelToken::new();
        self.in_flight_closed = Some(InFlightTranslate {
            job_id,
            sentence_id: id,
            seq,
            source_text: text.clone(),
            source_lang: langs.heard,
            target_lang: langs.target,
            cancel: cancel.clone(),
        });

        actions.push(PipelineAction::StartTranslate {
            job_id,
            kind: TranslateKind::Closed,
            seq,
            attempt,
            request: TranslateRequest {
                id,
                text,
                context,
                source: langs.heard,
                target: langs.target,
                prompt_context: self.build_prompt_context(),
            },
            cancel,
        });
    }

    fn maybe_dispatch_partial(&mut self, actions: &mut Vec<PipelineAction>) {
        // P3, P4, P9, P10, P11, E-L2, E-L5, E-1, C-2
        let now = self.clock.now();
        if !self.sync_llm_availability()
            || !self.is_partial_translation_active()
            || self.in_flight_partial.is_some()
            || self.open_sentences.is_empty()
            || self.has_waiting_compose(now)
        {
            return;
        }

        let langs = self.caption_languages();
        if langs.same_language() {
            return;
        }
        // E-L5: Dense scripts (CJK/Hangul) use ceil(partial_min_chars / 2).
        let min_chars = if langs.heard.is_some_and(Lang::dense) {
            self.config.partial_min_chars.div_ceil(2)
        } else {
            self.config.partial_min_chars
        };

        // Pick the most recently updated open sentence eligible under P3 (O(1) when few open).
        let candidate_id = self.open_sentences.iter().rev().copied().find(|id| {
            self.sentences.get(id).is_some_and(|s| {
                if s.phase != Phase::Open
                    || s.native_translation
                    || self.should_skip_translation_for_speaker(s.speaker)
                    || self.should_skip_same_language_sentence(s, langs.target)
                    || s.latest_text.chars().count() < min_chars
                    || s.last_partial_req_text.as_deref() == Some(s.latest_text.as_str())
                    || !s.last_partial_req_at.is_none_or(|prev| {
                        now.saturating_elapsed_ms(prev) >= self.config.partial_interval_ms
                    })
                {
                    return false;
                }

                // Skip partial when the reopened text only differs by trailing punctuation/space
                // from the already-applied translation or an in-flight Closed translation.
                let stripped = strip_trailing_punct_and_space(&s.latest_text);
                if s.translated_source
                    .as_deref()
                    .is_some_and(|prev| strip_trailing_punct_and_space(prev) == stripped)
                {
                    return false;
                }
                if self.in_flight_closed.as_ref().is_some_and(|c| {
                    c.sentence_id == *id
                        && strip_trailing_punct_and_space(&c.source_text) == stripped
                }) {
                    return false;
                }

                true
            })
        });

        let Some(id) = candidate_id else {
            return;
        };

        let Some((seq, text, entry)) = self.sentences.get_mut(&id).map(|s| {
            s.last_partial_req_at = Some(now);
            s.last_partial_req_text = Some(s.latest_text.clone());
            if s.translation.is_none() {
                s.entry_state = EntryState::Translating;
            }
            (s.latest_seq, s.latest_text.clone(), s.to_log_entry())
        }) else {
            return;
        };

        self.ui.send(UiUpdate::EntryUpsert(entry));

        let job_id = self.alloc_job_id();
        let cancel = CancelToken::new();
        self.in_flight_partial = Some(InFlightTranslate {
            job_id,
            sentence_id: id,
            seq,
            source_text: text.clone(),
            source_lang: langs.heard,
            target_lang: langs.target,
            cancel: cancel.clone(),
        });

        actions.push(PipelineAction::StartTranslate {
            job_id,
            kind: TranslateKind::Partial,
            seq,
            attempt: 0,
            request: TranslateRequest {
                id,
                text,
                context: Vec::new(), // P3: no context for partial translations
                source: langs.heard,
                target: langs.target,
                prompt_context: self.build_prompt_context(),
            },
            cancel,
        });
    }

    fn build_closed_context(
        &self,
        target_id: SentenceId,
        source_lang: Option<Lang>,
        target_lang: Lang,
    ) -> Vec<ContextPair> {
        let limit = self.config.context_pairs;
        if limit == 0 {
            return Vec::new();
        }
        let mut pairs: Vec<ContextPair> = self
            .completed_closed_context
            .iter()
            .rev()
            .filter(|c| {
                c.id != target_id
                    && c.id >= self.reply_floor
                    && c.source_lang == source_lang
                    && c.target_lang == target_lang
            })
            .take(limit)
            .map(|c| c.pair.clone())
            .collect();
        pairs.reverse();
        pairs
    }

    fn upsert_closed_context(
        &mut self,
        id: SentenceId,
        source_lang: Option<Lang>,
        target_lang: Lang,
        pair: ContextPair,
    ) {
        if id < self.reply_floor {
            return;
        }
        if let Some(existing) = self
            .completed_closed_context
            .iter_mut()
            .find(|c| c.id == id)
        {
            existing.source_lang = source_lang;
            existing.target_lang = target_lang;
            existing.pair = pair;
        } else {
            self.completed_closed_context.push(CompletedContext {
                id,
                source_lang,
                target_lang,
                pair,
            });
            let keep = self.config.context_pairs.saturating_add(4).max(8);
            if self.completed_closed_context.len() > keep {
                let drop_count = self.completed_closed_context.len() - keep;
                self.completed_closed_context.drain(0..drop_count);
            }
        }
    }

    fn update_backlog_guard(&mut self) {
        // P9: Pause partial when waiting closed sentences > 5; resume when <= 3.
        let waiting = self.closed_queue.len();
        if waiting > BACKLOG_PAUSE_THRESHOLD {
            self.partial_paused_by_backlog = true;
        } else if waiting <= BACKLOG_RESUME_THRESHOLD {
            self.partial_paused_by_backlog = false;
        }
    }

    fn evaluate_budget_guard(&mut self, now: Timestamp) {
        let Some(limit) = self.config.max_hourly_usd else {
            return;
        };

        if !self.partial_paused_by_budget {
            let hourly = self.cost_meter.hourly_usd(now);
            if hourly > limit {
                self.partial_paused_by_budget = true;
                self.budget_recheck_at = Some(now.add_ms(BUDGET_RECHECK_INTERVAL_MS));
                log::warn!(
                    "hourly cost (${hourly:.4}) exceeded max_hourly_usd (${limit:.4}); pausing partial translation for 5 minutes"
                );
                self.ui
                    .send(UiUpdate::Notice(format_budget_exceeded_message(
                        hourly, limit,
                    )));
            }
        } else if self
            .budget_recheck_at
            .is_some_and(|recheck_at| now.as_millis() >= recheck_at.as_millis())
        {
            let hourly = self.cost_meter.hourly_usd(now);
            if hourly <= limit {
                self.partial_paused_by_budget = false;
                self.budget_recheck_at = None;
                log::info!(
                    "hourly cost (${hourly:.4}) back within max_hourly_usd (${limit:.4}); resuming partial translation"
                );
            } else {
                self.budget_recheck_at = Some(now.add_ms(BUDGET_RECHECK_INTERVAL_MS));
            }
        }
    }

    fn caption_languages(&self) -> LanguageSettings {
        let mut langs = self.languages.current();
        if self.config.stt_backend.is_streaming() {
            // The configured Live Captions locale is independent of the language of an STT turn.
            langs.heard = None;
        }
        langs
    }

    fn should_skip_same_language_sentence(&self, state: &SentenceState, target: Lang) -> bool {
        self.config.stt_backend.is_streaming()
            && crate::lang_skip::should_skip_same_language(
                &state.latest_text,
                state.detected_lang.as_deref(),
                target,
            )
    }

    fn should_skip_translation_for_speaker(&self, speaker: Option<Speaker>) -> bool {
        if speaker != Some(Speaker::Me) {
            return false;
        }
        if let Some(ref flag) = self.translate_me {
            return !flag.load(Ordering::Acquire);
        }
        self.speaker_attribution
            .as_ref()
            .is_some_and(|attr| !attr.params.translate_me)
    }

    fn evaluate_speaker_for_sentence(&mut self, id: SentenceId) {
        if !self.is_speaker_attribution_active() {
            return;
        }
        let Some(ref attr) = self.speaker_attribution else {
            return;
        };
        let Some(state) = self.sentences.get(&id) else {
            return;
        };
        // The source already knows which stream this is; loudness must not overrule it.
        if state.audio_origin.is_some() {
            return;
        }

        let (window_ms, sys_voiced_ms, mic_voiced_ms, judged) =
            match state.audio_window(&attr.params) {
                None => (0, 0, 0, Speaker::Unknown),
                Some((from, to, window_ms)) => {
                    let s = attr.meter.activity(CaptureSource::SystemOutput, from, to);
                    let m = attr.meter.activity(CaptureSource::Microphone, from, to);
                    let res = judge(window_ms, s, m, &attr.params);
                    (window_ms, s.voiced_ms, m.voiced_ms, res)
                }
            };

        // SP-9: Debug log contains only id, window length, voiced durations, and result (never text).
        log::debug!(
            "speaker judge id={id} window_ms={window_ms} sys_voiced_ms={sys_voiced_ms} mic_voiced_ms={mic_voiced_ms} result={judged:?}"
        );

        if let Some(state) = self.sentences.get_mut(&id) {
            let mic_mode = MicCaptionMode::from_u8(self.mic_caption_mode.load(Ordering::Acquire));
            if judged == Speaker::Me && mic_mode == MicCaptionMode::Room {
                state.audio_origin = Some(AudioOrigin::Mic);
                state.speaker = None;
            } else {
                state.speaker = Some(judged);
            }
        }
    }

    /// Whether Soniox is set up to translate captions, so a missing LLM key is not a problem.
    fn native_translation_configured(&self) -> bool {
        self.config.stt_backend == SttBackend::Soniox
            && self.soniox_native_translate.load(Ordering::Acquire)
            && self.soniox_key.has_key()
    }

    fn enforce_translation_disabled(&mut self) {
        if self.is_translation_enabled() {
            return;
        }

        let next_valid = self.next_job_id.saturating_add(1);
        if self.min_valid_translate_job_id < next_valid {
            self.min_valid_translate_job_id = next_valid;
        }

        let mut to_finalize: Vec<SentenceId> = Vec::new();

        if let Some(closed) = self.in_flight_closed.take() {
            closed.cancel.cancel();
            to_finalize.push(closed.sentence_id);
        }

        if let Some(partial) = self.in_flight_partial.take() {
            partial.cancel.cancel();
            if let Some(state) = self.sentences.get_mut(&partial.sentence_id) {
                if state.phase == Phase::Open && state.entry_state == EntryState::Translating {
                    state.entry_state = EntryState::Open;
                    self.ui.send(UiUpdate::EntryUpsert(state.to_log_entry()));
                }
            }
        }

        if let Some(retry) = self.pending_closed_retry.take() {
            to_finalize.push(retry.sentence_id);
        }

        while let Some(id) = self.closed_queue.pop_front() {
            to_finalize.push(id);
        }

        for id in to_finalize {
            self.complete_closed_without_translation(id);
        }

        self.update_backlog_guard();
        self.evict_old_sentences();
    }

    fn is_llm_available(&self) -> bool {
        let live = self.llm_available.available();
        if !live {
            return false;
        }
        if !self.last_llm_available {
            return true;
        }
        !self.latched_missing_key
    }

    fn sync_llm_availability(&mut self) -> bool {
        let live = self.llm_available.available();
        if !self.last_llm_available && live {
            self.latched_missing_key = false;
        }
        self.last_llm_available = live;
        live && !self.latched_missing_key
    }

    fn flush_pending_without_key(&mut self) {
        self.notify_missing_key_once();
        self.pending_closed_retry = None;
        self.fail_pending_compose(MISSING_KEY_REPLY_MESSAGE);

        // Flush any queued closed sentences as caption-only records.
        let queued: Vec<SentenceId> = self.closed_queue.drain(..).collect();
        for id in queued {
            if let Some((seq, source, entry)) = self.sentences.get_mut(&id).map(|s| {
                s.entry_state = EntryState::Done;
                s.completed_without_translation = true;
                (s.latest_seq, s.latest_text.clone(), s.to_log_entry())
            }) {
                self.ui.send(UiUpdate::EntryUpsert(entry));
                self.persist_closed_sentence(id, seq, &source, "", "");
            }
        }
        self.update_backlog_guard();
    }

    fn activate_missing_key_mode(&mut self) {
        self.last_llm_available = self.llm_available.available();
        self.latched_missing_key = true;
        self.flush_pending_without_key();
    }

    fn notify_missing_key_once(&mut self) {
        if !self.missing_key_notified {
            self.missing_key_notified = true;
            let message = if self.llm_available.active_reply_backend().is_cli() {
                "No API key. Add one in Settings for translation. CLI reply suggestions are available."
            } else {
                MISSING_KEY_NOTICE
            };
            self.ui.send(UiUpdate::Notice(message.to_string()));
        }
    }

    fn persist_closed_sentence(
        &mut self,
        id: SentenceId,
        seq: u64,
        source: &str,
        translation: &str,
        model: &str,
    ) {
        if !self.config.history_enabled {
            return;
        }
        let Some(ref store) = self.store else {
            return;
        };
        let Some((at, speaker, lang, label, already_persisted)) =
            self.sentences.get(&id).map(|s| {
                (
                    s.at,
                    s.speaker,
                    s.lang,
                    s.speaker_label.clone(),
                    s.persisted_seq >= seq,
                )
            })
        else {
            return;
        };
        if already_persisted {
            return;
        }

        match store.append_history_with_speaker_label(
            id,
            at,
            source,
            translation,
            model,
            speaker,
            lang,
            label,
        ) {
            Ok(()) => {
                if let Some(s) = self.sentences.get_mut(&id) {
                    s.persisted_seq = seq;
                    s.persisted_model = model.to_string();
                }
            }
            Err(err) => {
                log::warn!("failed to append history id={id}: {err}");
                if !self.history_write_error_notified {
                    self.history_write_error_notified = true;
                    self.ui.send(UiUpdate::Notice(format!(
                        "Could not save history file: {err}"
                    )));
                }
            }
        }
    }

    fn mark_open(&mut self, id: SentenceId) {
        self.open_sentences.retain(|&x| x != id);
        self.open_sentences.push_back(id);
    }

    fn mark_closed(&mut self, id: SentenceId) {
        self.open_sentences.retain(|&x| x != id);
    }

    fn is_sentence_evictable(&self, id: SentenceId) -> bool {
        let Some(state) = self.sentences.get(&id) else {
            return true;
        };
        if state.phase != Phase::Closed {
            return false;
        }
        let finished = if !self.is_llm_available() {
            state.entry_state == EntryState::Done || state.entry_state == EntryState::Failed
        } else {
            Self::is_closed_translation_up_to_date(state)
                || state.completed_without_translation
                || state.entry_state == EntryState::Failed
        };
        if !finished {
            return false;
        }
        if self
            .in_flight_closed
            .as_ref()
            .is_some_and(|c| c.sentence_id == id)
        {
            return false;
        }
        if self
            .in_flight_partial
            .as_ref()
            .is_some_and(|p| p.sentence_id == id)
        {
            return false;
        }
        if self
            .pending_closed_retry
            .as_ref()
            .is_some_and(|r| r.sentence_id == id)
        {
            return false;
        }
        if self.closed_queue.contains(&id) {
            return false;
        }
        true
    }

    fn evict_old_sentences(&mut self) {
        while self.sentences.len() > self.max_retained_sentences {
            if let Some(&front_id) = self.sentence_order.front() {
                if self.is_sentence_evictable(front_id) {
                    self.sentence_order.pop_front();
                    self.sentences.remove(&front_id);
                    continue;
                }
            }
            let evict_pos = self
                .sentence_order
                .iter()
                .position(|&id| self.is_sentence_evictable(id));
            if let Some(pos) = evict_pos {
                if let Some(id) = self.sentence_order.remove(pos) {
                    self.sentences.remove(&id);
                }
            } else {
                break;
            }
        }
    }

    fn flush_cancelled(&self) -> bool {
        self.stop.as_ref().is_some_and(StopToken::is_stopped)
            || self.flush_stop.as_ref().is_some_and(StopToken::is_stopped)
    }

    fn add_day_cost_cancelable(
        &self,
        store: &DataStore,
        day: &str,
        delta_usd: f64,
    ) -> Result<f64, StoreError> {
        const SLICE: Duration = Duration::from_millis(25);
        let deadline = Instant::now() + DEFAULT_USAGE_LOCK_TIMEOUT;
        let stop = self.flush_stop.as_ref().or(self.stop.as_ref());
        loop {
            if self.flush_cancelled() {
                return Err(StoreError::Io {
                    path: store.data_dir().join("usage.json.lock"),
                    source: std::io::Error::new(ErrorKind::Interrupted, "cancelled"),
                });
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            match store.add_day_cost_within(day, delta_usd, rem.min(SLICE), stop) {
                Err(StoreError::Io { source, .. })
                    if source.kind() == ErrorKind::TimedOut && Instant::now() < deadline => {}
                other => return other,
            }
        }
    }

    /// Adds unsaved spend to `usage.json` day by day, leaving whatever fails for the next flush.
    fn flush_usage_days(&mut self, past_only: bool, shutdown_deadline: Option<Instant>) -> bool {
        let pending = self.cost_meter.pending_flushes(past_only);
        let Some(store) = (!pending.is_empty()).then(|| self.store.clone()).flatten() else {
            return false;
        };
        let mut attempted = false;
        for (day, delta_micros) in pending {
            if shutdown_deadline.is_none() && self.flush_cancelled() {
                break;
            }
            attempted = true;
            let delta_usd = delta_micros as f64 / 1_000_000.0;
            let saved = match shutdown_deadline {
                Some(deadline) => {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        self.report_usage_write_error("timed out during shutdown");
                        break;
                    }
                    store.add_day_cost_within(&day, delta_usd, rem, None)
                }
                None => self.add_day_cost_cancelable(&store, &day, delta_usd),
            };
            match saved {
                Ok(updated) => {
                    self.cost_meter.mark_day_saved(&day, delta_micros);
                    if day == self.cost_meter.current_day() {
                        self.cost_meter.sync_today_usd(updated);
                    }
                }
                Err(StoreError::Io { source, .. })
                    if source.kind() == ErrorKind::Interrupted
                        || (shutdown_deadline.is_none() && self.flush_cancelled()) =>
                {
                    break;
                }
                Err(err) => self.report_usage_write_error(&err.to_string()),
            }
        }
        attempted
    }

    fn report_usage_write_error(&mut self, reason: &str) {
        log::warn!("failed to save usage.json: {reason}");
        if !self.usage_write_error_notified {
            self.usage_write_error_notified = true;
            self.ui.send(UiUpdate::Notice(format!(
                "Could not save usage file: {reason}"
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::Usage;
    use rtt_testkit::{ManualClock, RecordingUiSink};

    struct ToggleAvailability(AtomicBool);

    impl ToggleAvailability {
        fn new(initial: bool) -> Self {
            Self(AtomicBool::new(initial))
        }

        fn set(&self, available: bool) {
            self.0.store(available, Ordering::Release);
        }
    }

    impl LlmAvailability for ToggleAvailability {
        fn available(&self) -> bool {
            self.0.load(Ordering::Acquire)
        }
    }

    fn base_ts() -> Timestamp {
        Timestamp::from_millis(1_700_000_000_000)
    }

    fn make_engine(
        clock: Arc<ManualClock>,
        ui: Arc<RecordingUiSink>,
        avail: Arc<ToggleAvailability>,
        switch: TranslationSwitch,
    ) -> PipelineEngine {
        let cfg = Config {
            partial_translation: true,
            partial_min_chars: 5,
            partial_interval_ms: 0,
            history_enabled: false,
            ..Config::default()
        };
        let mut engine = PipelineEngine::new(
            cfg,
            clock,
            ui,
            None,
            UtcOffset::from_whole_seconds(9 * 3600).expect("kst"),
            avail.available(),
            Vec::new(),
        )
        .with_llm_available(avail)
        .with_translation_switch(switch);
        engine.start();
        engine
    }

    fn feed_sentence(
        engine: &mut PipelineEngine,
        id: u64,
        text: &str,
        phase: Phase,
        at: Timestamp,
    ) -> Vec<PipelineAction> {
        engine.handle(PipelineInput::Caption(CaptionEvent::Sentence(
            SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(id),
                text: text.to_string(),
                phase,
                at,
            },
        )))
    }

    #[test]
    fn pin_on_sentence_update_llm_unavailable_vs_disabled_existing_translation() {
        let clock = Arc::new(ManualClock::new(base_ts()));
        let ui = Arc::new(RecordingUiSink::new());
        let avail = Arc::new(ToggleAvailability::new(true));
        let switch = TranslationSwitch::enabled();
        let mut engine = make_engine(clock.clone(), ui.clone(), avail.clone(), switch.clone());

        // Sentence 1: receives a partial translation, then llm_available flips false before Close.
        let actions = feed_sentence(&mut engine, 1, "Hello world", Phase::Open, clock.now());
        let (job_id, seq) = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    job_id,
                    kind: TranslateKind::Partial,
                    seq,
                    ..
                } => Some((*job_id, *seq)),
                _ => None,
            })
            .expect("partial dispatched");
        let _ = engine.handle(PipelineInput::TranslateResult {
            job_id,
            sentence_id: SentenceId(1),
            seq,
            kind: TranslateKind::Partial,
            source_text: "Hello world".to_string(),
            attempt: 0,
            outcome: Ok(TranslateOutput {
                text: "partial-1".to_string(),
                usage: Usage::default(),
                latency_ms: 0,
            }),
        });

        avail.set(false);
        let actions = feed_sentence(&mut engine, 1, "Hello world.", Phase::Closed, clock.now());
        assert!(actions.is_empty());
        let s1 = engine.sentences.get(&SentenceId(1)).expect("s1");
        assert_eq!(s1.entry_state, EntryState::Done);
        assert!(s1.completed_without_translation);
        assert_eq!(s1.translation.as_deref(), Some("partial-1"));

        // Sentence 2: llm_available is true, receives a partial translation, then switch turns off before Close.
        avail.set(true);
        let actions = feed_sentence(&mut engine, 2, "Second line", Phase::Open, clock.now());
        let (job_id, seq) = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    job_id,
                    kind: TranslateKind::Partial,
                    seq,
                    ..
                } => Some((*job_id, *seq)),
                _ => None,
            })
            .expect("partial dispatched");
        let _ = engine.handle(PipelineInput::TranslateResult {
            job_id,
            sentence_id: SentenceId(2),
            seq,
            kind: TranslateKind::Partial,
            source_text: "Second line".to_string(),
            attempt: 0,
            outcome: Ok(TranslateOutput {
                text: "partial-2".to_string(),
                usage: Usage::default(),
                latency_ms: 0,
            }),
        });

        switch.set(false);
        let actions = feed_sentence(&mut engine, 2, "Second line.", Phase::Closed, clock.now());
        assert!(actions.is_empty());
        let s2 = engine.sentences.get(&SentenceId(2)).expect("s2");
        assert_eq!(s2.entry_state, EntryState::Done);
        assert!(s2.completed_without_translation);
        assert_eq!(s2.translation, None);
    }

    #[test]
    fn pin_on_sentence_update_reopen_and_revised_close_clear_pending_retry() {
        let clock = Arc::new(ManualClock::new(base_ts()));
        let ui = Arc::new(RecordingUiSink::new());
        let avail = Arc::new(ToggleAvailability::new(true));
        let switch = TranslationSwitch::enabled();
        let mut engine = make_engine(clock.clone(), ui, avail, switch);

        // Case A: Closed fails attempt 0 -> pending_closed_retry set; reverting to Open clears it.
        let actions = feed_sentence(
            &mut engine,
            10,
            "Initial closed.",
            Phase::Closed,
            clock.now(),
        );
        let (job_id, seq) = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    job_id,
                    kind: TranslateKind::Closed,
                    seq,
                    ..
                } => Some((*job_id, *seq)),
                _ => None,
            })
            .expect("closed dispatched");
        let _ = engine.handle(PipelineInput::TranslateResult {
            job_id,
            sentence_id: SentenceId(10),
            seq,
            kind: TranslateKind::Closed,
            source_text: "Initial closed.".to_string(),
            attempt: 0,
            outcome: Err(LlmError::Timeout),
        });
        assert!(engine
            .pending_closed_retry
            .as_ref()
            .is_some_and(|r| r.sentence_id == SentenceId(10)));

        let _ = feed_sentence(
            &mut engine,
            10,
            "Initial closed and growing",
            Phase::Open,
            clock.now(),
        );
        assert!(engine.pending_closed_retry.is_none());
        assert!(!engine.closed_queue.contains(&SentenceId(10)));

        // Case B: Revised Closed drops stale pending_closed_retry and immediately dispatches fresh closed translation.
        let actions = feed_sentence(&mut engine, 11, "First text.", Phase::Closed, clock.now());
        let (job_id, seq) = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    job_id,
                    kind: TranslateKind::Closed,
                    seq,
                    ..
                } => Some((*job_id, *seq)),
                _ => None,
            })
            .expect("closed dispatched");
        let _ = engine.handle(PipelineInput::TranslateResult {
            job_id,
            sentence_id: SentenceId(11),
            seq,
            kind: TranslateKind::Closed,
            source_text: "First text.".to_string(),
            attempt: 0,
            outcome: Err(LlmError::Timeout),
        });
        assert!(engine
            .pending_closed_retry
            .as_ref()
            .is_some_and(|r| r.sentence_id == SentenceId(11)));

        let actions = feed_sentence(
            &mut engine,
            11,
            "First text revised.",
            Phase::Closed,
            clock.now(),
        );
        assert!(engine.pending_closed_retry.is_none());
        assert!(actions.iter().any(|a| matches!(
            a,
            PipelineAction::StartTranslate {
                kind: TranslateKind::Closed,
                attempt: 0,
                request,
                ..
            } if request.id == SentenceId(11) && request.text == "First text revised."
        )));
    }

    #[test]
    fn pin_on_sentence_update_closed_cancels_partial_only_when_stripped_text_differs() {
        let clock = Arc::new(ManualClock::new(base_ts()));
        let ui = Arc::new(RecordingUiSink::new());
        let avail = Arc::new(ToggleAvailability::new(true));
        let switch = TranslationSwitch::enabled();
        let mut engine = make_engine(clock.clone(), ui, avail, switch);

        // Case A: Same text ignoring trailing punctuation -> partial is NOT cancelled.
        let actions = feed_sentence(&mut engine, 20, "Hello world", Phase::Open, clock.now());
        let cancel_keep = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    kind: TranslateKind::Partial,
                    cancel,
                    ..
                } => Some(cancel.clone()),
                _ => None,
            })
            .expect("partial dispatched");
        let _ = feed_sentence(&mut engine, 20, "Hello world.", Phase::Closed, clock.now());
        assert!(!cancel_keep.is_cancelled());

        // Clear in-flight state by simulating partial cancellation/completion for clean Case B.
        engine.in_flight_partial = None;
        engine.in_flight_closed = None;

        // Case B: Different text on Close -> partial IS cancelled.
        let actions = feed_sentence(&mut engine, 21, "Hello world", Phase::Open, clock.now());
        let cancel_drop = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    kind: TranslateKind::Partial,
                    cancel,
                    ..
                } => Some(cancel.clone()),
                _ => None,
            })
            .expect("partial dispatched");
        let _ = feed_sentence(
            &mut engine,
            21,
            "Hello world again.",
            Phase::Closed,
            clock.now(),
        );
        assert!(cancel_drop.is_cancelled());
    }

    #[test]
    fn pin_on_sentence_update_same_closed_in_flight_does_not_cancel_or_requeue() {
        let clock = Arc::new(ManualClock::new(base_ts()));
        let ui = Arc::new(RecordingUiSink::new());
        let avail = Arc::new(ToggleAvailability::new(true));
        let switch = TranslationSwitch::enabled();
        let mut engine = make_engine(clock.clone(), ui, avail, switch);

        let actions = feed_sentence(&mut engine, 30, "Hello.", Phase::Closed, clock.now());
        let cancel = actions
            .iter()
            .find_map(|a| match a {
                PipelineAction::StartTranslate {
                    kind: TranslateKind::Closed,
                    cancel,
                    ..
                } => Some(cancel.clone()),
                _ => None,
            })
            .expect("closed dispatched");

        // Same trimmed text re-closed while in-flight: must NOT cancel or re-enqueue.
        let actions = feed_sentence(&mut engine, 30, "  Hello.  ", Phase::Closed, clock.now());
        assert!(actions.is_empty());
        assert!(!cancel.is_cancelled());
        assert!(engine.closed_queue.is_empty());

        // Different text re-closed while in-flight: MUST cancel old and enqueue ID.
        let actions = feed_sentence(&mut engine, 30, "Hello again.", Phase::Closed, clock.now());
        assert!(actions.is_empty());
        assert!(cancel.is_cancelled());
        assert!(engine.closed_queue.contains(&SentenceId(30)));
    }
}
