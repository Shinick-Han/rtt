//! Live notes and meeting summary state management for [`crate::PipelineEngine`]
//! (`notes-plan` sections 3.1-3.3, 4.7, 5.2 N-E1..N-E7).

use std::collections::VecDeque;
use std::sync::Arc;

use rtt_core::config::MIN_NOTES_INTERVAL_S;
use rtt_core::{
    BriefOutput, BriefRequest, CancelToken, Keynote, KeynoteOutput, KeynoteRequest, Lang, LlmError,
    NoteEvent, NoteId, NoteLine, NoteSink, NotesExport, NotesSettings, NotesView, NullNoteSink,
    ReviewState, SentenceId, SharedNotesSettings, Speaker, SummaryOutput, SummaryRequest,
    SummaryState, Timestamp, UiSink, UiUpdate, Usage, NOTES_MAX_TRANSCRIPT_CHARS,
};
use rtt_store::{format_rfc3339_millis, UtcOffset};

use crate::engine::{PipelineAction, MISSING_KEY_REPLY_MESSAGE};

/// User-facing summary failure message when no captions exist in the current note (N-C3).
pub const NO_CAPTIONS_TO_SUMMARIZE_MESSAGE: &str = "No captions to summarize yet.";

/// Minimum number of new closed sentences before an automatic keynote request runs (3.2).
pub const KEYNOTE_MIN_NEW_LINES: usize = 5;

/// Number of new closed sentences that triggers a keynote request immediately without
/// waiting for `notes_interval_s` (3.2, D-1).
pub const KEYNOTE_FAST_NEW_LINES: usize = 40;

/// Maximum number of recent existing key points sent in a [`KeynoteRequest`] (3.2).
pub const KEYNOTE_EXISTING_LIMIT: usize = 40;

/// Minimum number of closed sentences required for automatic summary on `ClearLive` (3.3).
pub const AUTO_SUMMARY_MIN_LINES: usize = 20;

/// Number of consecutive keynote failures before emitting a notice once (3.2, N-C5).
pub const KEYNOTE_FAILURE_NOTICE_THRESHOLD: u32 = 3;

/// Maximum character length of `{err}` interpolated into user-facing note errors (4.7).
pub const MAX_NOTES_ERROR_CHARS: usize = 120;

const NOTES_LINES_UI_INTERVAL_MS: u64 = 1_000;
const SUMMARY_DELTA_MIN_INTERVAL_MS: u64 = 100;

/// Formats the N-C4 notice emitted when an ended note's automatic summary succeeds.
#[must_use]
pub fn format_summary_saved_notice(title: &str) -> String {
    format!("Summary saved: {title}")
}

/// Formats the N-C5 notice emitted when live keynote updates fail 3 times consecutively.
#[must_use]
pub fn format_notes_update_error_notice(err: &LlmError) -> String {
    format!("Could not update notes: {}", format_notes_error(err))
}

/// Sanitizes an [`LlmError`] into a single-line message capped at [`MAX_NOTES_ERROR_CHARS`] (4.7).
#[must_use]
pub fn format_notes_error(err: &LlmError) -> String {
    let raw = err.to_string();
    let single_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = single_line.chars().take(MAX_NOTES_ERROR_CHARS).collect();
    truncated.trim().to_string()
}

/// Formats a UTC [`Timestamp`] into `(NoteId, title)` in the local `utc_offset` (3.1).
///
/// - `id`: `YYYYMMDD-HHMMSS`
/// - `title`: `RTT YYYY-MM-DD HH:MM`
#[must_use]
pub fn format_note_id_and_title(at: Timestamp, utc_offset: UtcOffset) -> (NoteId, String) {
    let rfc = format_rfc3339_millis(at, utc_offset);
    if rfc.len() >= 19 && rfc.is_ascii() {
        let yyyy = &rfc[0..4];
        let mo = &rfc[5..7];
        let dd = &rfc[8..10];
        let hh = &rfc[11..13];
        let mi = &rfc[14..16];
        let ss = &rfc[17..19];
        return (
            NoteId(format!("{yyyy}{mo}{dd}-{hh}{mi}{ss}")),
            format!("RTT {yyyy}-{mo}-{dd} {hh}:{mi}"),
        );
    }
    (
        NoteId("19700101-000000".to_string()),
        "RTT 1970-01-01 00:00".to_string(),
    )
}

#[derive(Debug, Clone)]
struct StoredNoteLine {
    sentence_id: SentenceId,
    seq: u64,
    line: NoteLine,
    translation: Option<String>,
    char_len: usize,
}

#[derive(Debug, Clone)]
struct InFlightJob {
    job_id: u64,
    cancel: CancelToken,
}

#[derive(Debug, Clone)]
struct InFlightBrief {
    job_id: u64,
    superseded: bool,
}

#[derive(Debug, Clone)]
struct InFlightSummary {
    job_id: u64,
    cancel: CancelToken,
    last_delta_sent_at: Option<Timestamp>,
    pending_delta: Option<String>,
}

#[derive(Debug)]
struct ActiveNote {
    id: NoteId,
    title: String,
    started_at: Timestamp,
    started_emitted: bool,
    ended_emitted: bool,
    lines: VecDeque<StoredNoteLine>,
    total_lines: usize,
    total_chars: usize,
    truncated: bool,
    next_line_seq: u64,
    sent_up_to_seq: u64,
    keynotes: Vec<Keynote>,
    has_summary: bool,
    summary: SummaryState,
    review: ReviewState,
    last_done_summary: Option<(Timestamp, String)>,
    last_keynote_ref_at: Timestamp,
    consecutive_keynote_failures: u32,
    in_flight_keynotes: Option<InFlightJob>,
    in_flight_summary: Option<InFlightSummary>,
    in_flight_brief: Option<InFlightBrief>,
    pending_brief: Option<BriefRequest>,
}

impl ActiveNote {
    fn new(at: Timestamp, now: Timestamp, utc_offset: UtcOffset) -> Self {
        let (id, title) = format_note_id_and_title(at, utc_offset);
        Self {
            id,
            title,
            started_at: at,
            started_emitted: false,
            ended_emitted: false,
            lines: VecDeque::new(),
            total_lines: 0,
            total_chars: 0,
            truncated: false,
            next_line_seq: 1,
            sent_up_to_seq: 0,
            keynotes: Vec::new(),
            has_summary: false,
            summary: SummaryState::Idle,
            review: ReviewState::Idle,
            last_done_summary: None,
            last_keynote_ref_at: now,
            consecutive_keynote_failures: 0,
            in_flight_keynotes: None,
            in_flight_summary: None,
            in_flight_brief: None,
            pending_brief: None,
        }
    }

    fn upsert_line(
        &mut self,
        sentence_id: SentenceId,
        at: Timestamp,
        speaker: Option<Speaker>,
        text: String,
    ) {
        let new_len = text.chars().count();
        if let Some(existing) = self
            .lines
            .iter_mut()
            .rev()
            .find(|l| l.sentence_id == sentence_id)
        {
            self.total_chars = self
                .total_chars
                .saturating_sub(existing.char_len)
                .saturating_add(new_len);
            if existing.line.text != text {
                existing.translation = None;
            }
            existing.line.at = at;
            existing.line.speaker = speaker;
            existing.line.text = text;
            existing.char_len = new_len;
        } else {
            let seq = self.next_line_seq;
            self.next_line_seq = self.next_line_seq.saturating_add(1);
            self.lines.push_back(StoredNoteLine {
                sentence_id,
                seq,
                line: NoteLine { at, speaker, text },
                translation: None,
                char_len: new_len,
            });
            self.total_lines = self.total_lines.saturating_add(1);
            self.total_chars = self.total_chars.saturating_add(new_len);
        }

        // N-E1 / 3.3: Keep total retained characters bounded by NOTES_MAX_TRANSCRIPT_CHARS
        // by dropping the oldest lines and marking `truncated = true`.
        while self.total_chars > NOTES_MAX_TRANSCRIPT_CHARS && self.lines.len() > 1 {
            if let Some(dropped) = self.lines.pop_front() {
                self.total_chars = self.total_chars.saturating_sub(dropped.char_len);
                self.truncated = true;
            }
        }
    }

    fn set_translation(&mut self, sentence_id: SentenceId, translation: &str) {
        let trimmed = translation.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(existing) = self
            .lines
            .iter_mut()
            .rev()
            .find(|l| l.sentence_id == sentence_id)
        {
            existing.translation = Some(trimmed.to_string());
        }
    }

    fn unsent_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| l.seq > self.sent_up_to_seq)
            .count()
    }

    fn build_keynote_batch(&self, target: Lang) -> Option<(KeynoteRequest, u64, Timestamp)> {
        let mut batch_lines = Vec::new();
        let mut batch_end_seq = self.sent_up_to_seq;
        let mut last_line_at = self.started_at;
        for entry in &self.lines {
            if entry.seq > self.sent_up_to_seq {
                batch_lines.push(entry.line.clone());
                batch_end_seq = entry.seq;
                last_line_at = entry.line.at;
            }
        }
        if batch_lines.is_empty() {
            return None;
        }

        let start = self.keynotes.len().saturating_sub(KEYNOTE_EXISTING_LIMIT);
        let existing = self.keynotes[start..]
            .iter()
            .map(|k| k.text.clone())
            .collect();

        Some((
            KeynoteRequest {
                existing,
                lines: batch_lines,
                target,
            },
            batch_end_seq,
            last_line_at,
        ))
    }

    fn build_summary_request(&self, target: Lang) -> SummaryRequest {
        // Ensure the summary payload strictly respects NOTES_MAX_TRANSCRIPT_CHARS even if a
        // single synthetic line exceeded the cap.
        let mut truncated = self.truncated;
        let mut selected: Vec<NoteLine> = Vec::with_capacity(self.lines.len());
        let mut kept_chars: usize = 0;

        for entry in self.lines.iter().rev() {
            if kept_chars.saturating_add(entry.char_len) > NOTES_MAX_TRANSCRIPT_CHARS {
                truncated = true;
                if selected.is_empty() {
                    let mut line = entry.line.clone();
                    line.text = line.text.chars().take(NOTES_MAX_TRANSCRIPT_CHARS).collect();
                    selected.push(line);
                }
                break;
            }
            kept_chars = kept_chars.saturating_add(entry.char_len);
            selected.push(entry.line.clone());
        }
        selected.reverse();

        SummaryRequest {
            title: self.title.clone(),
            keynotes: self.keynotes.iter().map(|k| k.text.clone()).collect(),
            lines: selected,
            truncated,
            target,
        }
    }

    fn build_brief_lines(&self) -> Vec<NoteLine> {
        let mut selected: Vec<NoteLine> = Vec::with_capacity(self.lines.len());
        let mut kept_chars: usize = 0;

        for entry in self.lines.iter().rev() {
            let combined = match &entry.translation {
                Some(tr) if !tr.is_empty() => format!("{} / {}", entry.line.text, tr),
                _ => entry.line.text.clone(),
            };
            let len = combined.chars().count();
            if kept_chars.saturating_add(len) > NOTES_MAX_TRANSCRIPT_CHARS {
                if selected.is_empty() {
                    selected.push(NoteLine {
                        at: entry.line.at,
                        speaker: entry.line.speaker,
                        text: combined.chars().take(NOTES_MAX_TRANSCRIPT_CHARS).collect(),
                    });
                }
                break;
            }
            kept_chars = kept_chars.saturating_add(len);
            selected.push(NoteLine {
                at: entry.line.at,
                speaker: entry.line.speaker,
                text: combined,
            });
        }
        selected.reverse();
        selected
    }

    fn build_brief_request(&self, summary_markdown: String, target: Lang) -> BriefRequest {
        BriefRequest {
            title: self.title.clone(),
            target,
            summary_markdown,
            keynotes: self.keynotes.clone(),
            lines: self.build_brief_lines(),
        }
    }

    fn emit_started_if_needed(&mut self, sink: &dyn NoteSink) {
        if !self.started_emitted {
            self.started_emitted = true;
            sink.send(NoteEvent::Started {
                id: self.id.clone(),
                title: self.title.clone(),
                started_at: self.started_at,
            });
        }
    }

    fn to_view(&self) -> NotesView {
        NotesView {
            id: Some(self.id.clone()),
            title: self.title.clone(),
            lines: self.total_lines,
            keynotes: self.keynotes.clone(),
            updating: self.in_flight_keynotes.is_some(),
            summary: self.summary.clone(),
            review: self.review.clone(),
        }
    }
}

#[derive(Debug)]
struct EndingNote {
    id: NoteId,
    title: String,
    started_at: Timestamp,
    started_emitted: bool,
    ended_emitted: bool,
    keynotes: Vec<Keynote>,
    brief_lines: Vec<NoteLine>,
    target: Lang,
    in_flight_keynotes: Option<InFlightJob>,
    in_flight_summary: Option<InFlightJob>,
    in_flight_brief: Option<InFlightBrief>,
    pending_brief: Option<BriefRequest>,
}

impl EndingNote {
    fn emit_started_if_needed(&mut self, sink: &dyn NoteSink) {
        if !self.started_emitted {
            self.started_emitted = true;
            sink.send(NoteEvent::Started {
                id: self.id.clone(),
                title: self.title.clone(),
                started_at: self.started_at,
            });
        }
    }

    fn build_brief_request(&self, summary_markdown: String) -> BriefRequest {
        BriefRequest {
            title: self.title.clone(),
            target: self.target,
            summary_markdown,
            keynotes: self.keynotes.clone(),
            lines: self.brief_lines.clone(),
        }
    }

    fn has_pending_jobs(&self) -> bool {
        self.in_flight_keynotes.is_some()
            || self.in_flight_summary.is_some()
            || self.in_flight_brief.is_some()
            || self.pending_brief.is_some()
    }

    fn emit_ended_if_needed(&mut self, sink: &dyn NoteSink) {
        if self.started_emitted && !self.ended_emitted {
            self.ended_emitted = true;
            sink.send(NoteEvent::Ended {
                id: self.id.clone(),
            });
        }
    }
}

/// Outcome returned to [`crate::PipelineEngine`] when a notes LLM call completes so the
/// engine can update [`crate::CostMeter`] and missing-key mode.
pub(crate) enum NoteCallEffect {
    None,
    Usage(Usage),
    MissingKey,
    Error,
}

/// Encapsulated notes state machine driven by [`crate::PipelineEngine`] (N-E1).
pub(crate) struct NotesManager {
    note_sink: Arc<dyn NoteSink>,
    settings: SharedNotesSettings,
    utc_offset: UtcOffset,
    interval_ms: u64,

    current: Option<ActiveNote>,
    ending: Vec<EndingNote>,

    last_lines_ui_sent_at: Option<Timestamp>,
    lines_ui_dirty: bool,
}

impl NotesManager {
    pub(crate) fn new(notes_interval_s: u64, utc_offset: UtcOffset) -> Self {
        let clamped_s = notes_interval_s.max(MIN_NOTES_INTERVAL_S);
        Self {
            note_sink: Arc::new(NullNoteSink),
            settings: SharedNotesSettings::new(NotesSettings {
                enabled: false,
                auto_summary: false,
                export: NotesExport::Off,
                review: false,
            }),
            utc_offset,
            interval_ms: clamped_s.saturating_mul(1_000),
            current: None,
            ending: Vec::new(),
            last_lines_ui_sent_at: None,
            lines_ui_dirty: false,
        }
    }

    pub(crate) fn set_note_sink(&mut self, note_sink: Arc<dyn NoteSink>) {
        self.note_sink = note_sink;
    }

    pub(crate) fn set_settings(&mut self, settings: SharedNotesSettings) {
        self.settings = settings;
    }

    /// Records a closed caption sentence for the active note (N-E2).
    pub(crate) fn record_closed_sentence(
        &mut self,
        sentence_id: SentenceId,
        at: Timestamp,
        now: Timestamp,
        speaker: Option<Speaker>,
        text: &str,
        ui: &dyn UiSink,
    ) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }

        let utc_offset = self.utc_offset;
        let note = self
            .current
            .get_or_insert_with(|| ActiveNote::new(at, now, utc_offset));
        note.upsert_line(sentence_id, at, speaker, trimmed.to_string());
        self.lines_ui_dirty = true;
        self.maybe_flush_lines_ui(now, ui);
    }

    /// Attaches a completed closed-sentence translation to the active note for brief input (R-2).
    pub(crate) fn record_closed_translation(&mut self, sentence_id: SentenceId, translation: &str) {
        if let Some(ref mut note) = self.current {
            note.set_translation(sentence_id, translation);
        }
    }

    /// Checks whether an automatic keynote update should be dispatched (3.2).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn maybe_dispatch_keynotes(
        &mut self,
        now: Timestamp,
        translation_enabled: bool,
        llm_available: bool,
        target: Lang,
        alloc_job_id: &mut dyn FnMut() -> u64,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) {
        if !self.settings.snapshot().enabled || !translation_enabled || !llm_available {
            return;
        }
        let Some(ref mut note) = self.current else {
            return;
        };
        if note.in_flight_keynotes.is_some() {
            return;
        }

        let unsent = note.unsent_count();
        if unsent < KEYNOTE_MIN_NEW_LINES {
            return;
        }

        let elapsed = now.saturating_elapsed_ms(note.last_keynote_ref_at);
        let interval_due = elapsed >= self.interval_ms;
        // After a failure, retry on the next interval rather than spinning immediately on >= 40 lines.
        let fast_due = note.consecutive_keynote_failures == 0 && unsent >= KEYNOTE_FAST_NEW_LINES;
        if !interval_due && !fast_due {
            return;
        }

        let Some((request, batch_end_seq, last_line_at)) = note.build_keynote_batch(target) else {
            return;
        };

        let job_id = alloc_job_id();
        let cancel = CancelToken::new();
        note.last_keynote_ref_at = now;
        note.in_flight_keynotes = Some(InFlightJob {
            job_id,
            cancel: cancel.clone(),
        });
        let note_id = note.id.clone();

        self.push_current_view_now(now, ui);

        actions.push(PipelineAction::StartKeynotes {
            job_id,
            note_id,
            batch_end_seq,
            last_line_at,
            request,
            cancel,
        });
    }

    /// Handles `UiCommand::RequestSummary` (F8, 3.3).
    pub(crate) fn on_request_summary(
        &mut self,
        now: Timestamp,
        llm_available: bool,
        target: Lang,
        alloc_job_id: &mut dyn FnMut() -> u64,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) {
        // Ignore F8 while a summary for the current note is already in flight.
        if self
            .current
            .as_ref()
            .is_some_and(|n| n.in_flight_summary.is_some())
        {
            return;
        }

        if !llm_available {
            let failed = SummaryState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            };
            if let Some(ref mut note) = self.current {
                note.summary = failed;
                self.push_current_view_now(now, ui);
            } else {
                ui.send(UiUpdate::Notes(NotesView {
                    summary: failed,
                    ..NotesView::default()
                }));
            }
            return;
        }

        let Some(ref mut note) = self.current else {
            ui.send(UiUpdate::Notes(NotesView {
                summary: SummaryState::Failed {
                    message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
                },
                ..NotesView::default()
            }));
            return;
        };

        if note.total_lines == 0 {
            note.summary = SummaryState::Failed {
                message: NO_CAPTIONS_TO_SUMMARIZE_MESSAGE.to_string(),
            };
            self.push_current_view_now(now, ui);
            return;
        }

        let job_id = alloc_job_id();
        let cancel = CancelToken::new();
        let request = note.build_summary_request(target);
        let note_id = note.id.clone();
        let title = note.title.clone();

        note.summary = SummaryState::Generating {
            text: String::new(),
        };
        if note.in_flight_brief.is_none() {
            note.review = ReviewState::Idle;
        }
        note.in_flight_summary = Some(InFlightSummary {
            job_id,
            cancel: cancel.clone(),
            last_delta_sent_at: None,
            pending_delta: None,
        });

        self.push_current_view_now(now, ui);

        actions.push(PipelineAction::StartSummary {
            job_id,
            note_id,
            auto: false,
            title,
            request,
            cancel,
        });
    }

    /// Handles `UiCommand::ClearLive` (3.3, N-E5).
    pub(crate) fn on_clear_live(
        &mut self,
        now: Timestamp,
        llm_available: bool,
        target: Lang,
        alloc_job_id: &mut dyn FnMut() -> u64,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) {
        if let Some(note) = self.current.take() {
            let auto_enabled = self.settings.snapshot().auto_summary;
            let should_auto_summarize = auto_enabled
                && note.total_lines >= AUTO_SUMMARY_MIN_LINES
                && !note.has_summary
                && note.in_flight_summary.is_none()
                && llm_available;

            let brief_lines = note.build_brief_lines();
            let summary_job = if should_auto_summarize {
                let job_id = alloc_job_id();
                let cancel = CancelToken::new();
                let request = note.build_summary_request(target);
                actions.push(PipelineAction::StartSummary {
                    job_id,
                    note_id: note.id.clone(),
                    auto: true,
                    title: note.title.clone(),
                    request,
                    cancel: cancel.clone(),
                });
                Some(InFlightJob { job_id, cancel })
            } else {
                note.in_flight_summary.map(|s| InFlightJob {
                    job_id: s.job_id,
                    cancel: s.cancel,
                })
            };

            let mut ending = EndingNote {
                id: note.id,
                title: note.title,
                started_at: note.started_at,
                started_emitted: note.started_emitted,
                ended_emitted: note.ended_emitted,
                keynotes: note.keynotes,
                brief_lines,
                target,
                in_flight_keynotes: note.in_flight_keynotes,
                in_flight_summary: summary_job,
                in_flight_brief: note.in_flight_brief,
                pending_brief: note.pending_brief,
            };

            if ending.has_pending_jobs() {
                self.ending.push(ending);
            } else {
                ending.emit_ended_if_needed(self.note_sink.as_ref());
            }
        }

        // N-E5: Immediately emit an empty NotesView for the new segment.
        self.lines_ui_dirty = false;
        self.last_lines_ui_sent_at = Some(now);
        ui.send(UiUpdate::Notes(NotesView::default()));
    }

    /// Handles a completed keynote request (N-E3, N-E7, 3.2).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_keynotes_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        batch_end_seq: u64,
        last_line_at: Timestamp,
        outcome: Result<KeynoteOutput, LlmError>,
        now: Timestamp,
        ui: &dyn UiSink,
    ) -> NoteCallEffect {
        // 1. Check if this matches the currently active note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_keynotes
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });

        if matches_current {
            let Some(ref mut note) = self.current else {
                return NoteCallEffect::None;
            };
            note.in_flight_keynotes = None;

            let effect = match outcome {
                Ok(output) => {
                    note.consecutive_keynote_failures = 0;
                    if batch_end_seq > note.sent_up_to_seq {
                        note.sent_up_to_seq = batch_end_seq;
                    }
                    let new_items: Vec<Keynote> = output
                        .items
                        .into_iter()
                        .map(|text| Keynote {
                            at: last_line_at,
                            text,
                        })
                        .collect();
                    if !new_items.is_empty() {
                        note.emit_started_if_needed(self.note_sink.as_ref());
                        note.keynotes.extend(new_items.clone());
                        self.note_sink.send(NoteEvent::Keynotes {
                            id: note.id.clone(),
                            items: new_items,
                        });
                    }
                    NoteCallEffect::Usage(output.usage)
                }
                Err(LlmError::Cancelled) => NoteCallEffect::None,
                Err(LlmError::MissingKey) => NoteCallEffect::MissingKey,
                Err(err) => {
                    note.consecutive_keynote_failures =
                        note.consecutive_keynote_failures.saturating_add(1);
                    log::warn!(
                        "keynotes update failed (consecutive={}): {err}",
                        note.consecutive_keynote_failures
                    );
                    if note.consecutive_keynote_failures == KEYNOTE_FAILURE_NOTICE_THRESHOLD {
                        ui.send(UiUpdate::Notice(format_notes_update_error_notice(&err)));
                    }
                    NoteCallEffect::Error
                }
            };

            self.push_current_view_now(now, ui);
            return effect;
        }

        // 2. Otherwise check ended notes still awaiting a late keynote result (N-E3).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_keynotes
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            let effect = {
                let ending = &mut self.ending[pos];
                ending.in_flight_keynotes = None;
                let eff = match outcome {
                    Ok(output) => {
                        let new_items: Vec<Keynote> = output
                            .items
                            .into_iter()
                            .map(|text| Keynote {
                                at: last_line_at,
                                text,
                            })
                            .collect();
                        if !new_items.is_empty() {
                            ending.emit_started_if_needed(self.note_sink.as_ref());
                            ending.keynotes.extend(new_items.clone());
                            self.note_sink.send(NoteEvent::Keynotes {
                                id: ending.id.clone(),
                                items: new_items,
                            });
                        }
                        NoteCallEffect::Usage(output.usage)
                    }
                    Err(LlmError::Cancelled) => NoteCallEffect::None,
                    Err(LlmError::MissingKey) => NoteCallEffect::MissingKey,
                    Err(err) => {
                        log::warn!("late keynotes update for ended note failed: {err}");
                        NoteCallEffect::Error
                    }
                };
                if !ending.has_pending_jobs() {
                    ending.emit_ended_if_needed(self.note_sink.as_ref());
                }
                eff
            };
            if !self.ending[pos].has_pending_jobs() {
                self.ending.remove(pos);
            }
            return effect;
        }

        NoteCallEffect::None
    }

    /// Handles a streaming summary delta (throttled to 100 ms, N-E4).
    pub(crate) fn on_summary_delta(
        &mut self,
        job_id: u64,
        note_id: &NoteId,
        text: String,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        let Some(ref mut note) = self.current else {
            return;
        };
        if note.id != *note_id {
            return;
        }
        let Some(ref mut summary_job) = note.in_flight_summary else {
            return;
        };
        if summary_job.job_id != job_id {
            return;
        }

        let can_send = match summary_job.last_delta_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= SUMMARY_DELTA_MIN_INTERVAL_MS,
        };

        if can_send {
            summary_job.last_delta_sent_at = Some(now);
            summary_job.pending_delta = None;
            note.summary = SummaryState::Generating { text };
            self.push_current_view_now(now, ui);
        } else {
            summary_job.pending_delta = Some(text);
        }
    }

    /// Handles a completed summary request (N-E3, N-E5, N-E7, 3.3, `review-plan` 4.4 / R-E1).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_summary_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        auto: bool,
        title: String,
        outcome: Result<SummaryOutput, LlmError>,
        now: Timestamp,
        llm_available: bool,
        target: Lang,
        alloc_job_id: &mut dyn FnMut() -> u64,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) -> NoteCallEffect {
        // 1. Check current note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_summary
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });

        if matches_current {
            let review_enabled = self.settings.snapshot().review;
            let Some(ref mut note) = self.current else {
                return NoteCallEffect::None;
            };
            note.in_flight_summary = None;

            let effect = match outcome {
                Ok(output) => {
                    note.has_summary = true;
                    note.emit_started_if_needed(self.note_sink.as_ref());
                    self.note_sink.send(NoteEvent::Summary {
                        id: note.id.clone(),
                        at: now,
                        markdown: output.markdown.clone(),
                    });
                    note.last_done_summary = Some((now, output.markdown.clone()));
                    note.summary = SummaryState::Done {
                        at: now,
                        markdown: output.markdown.clone(),
                    };
                    if review_enabled && llm_available {
                        let brief_req = note.build_brief_request(output.markdown, target);
                        note.review = ReviewState::Drafting;
                        if let Some(ref mut active_brief) = note.in_flight_brief {
                            // R-E1: Never run two briefs concurrently for the same note;
                            // discard the older result and queue the fresh request.
                            active_brief.superseded = true;
                            note.pending_brief = Some(brief_req);
                        } else {
                            let brief_job_id = alloc_job_id();
                            note.in_flight_brief = Some(InFlightBrief {
                                job_id: brief_job_id,
                                superseded: false,
                            });
                            actions.push(PipelineAction::StartBrief {
                                job_id: brief_job_id,
                                note_id: note.id.clone(),
                                request: brief_req,
                            });
                        }
                    }
                    NoteCallEffect::Usage(output.usage)
                }
                Err(LlmError::Cancelled) => {
                    note.summary = match &note.last_done_summary {
                        Some((at, md)) => SummaryState::Done {
                            at: *at,
                            markdown: md.clone(),
                        },
                        None => SummaryState::Idle,
                    };
                    NoteCallEffect::None
                }
                Err(LlmError::MissingKey) => {
                    note.summary = SummaryState::Failed {
                        message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                    };
                    NoteCallEffect::MissingKey
                }
                Err(err) => {
                    log::warn!("summary failed: {err}");
                    note.summary = SummaryState::Failed {
                        message: format_notes_error(&err),
                    };
                    NoteCallEffect::Error
                }
            };

            self.push_current_view_now(now, ui);
            return effect;
        }

        // 2. Check ending notes (e.g., ClearLive auto-summary or late F8 summary, N-E3 / N-E5).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_summary
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            let review_enabled = self.settings.snapshot().review;
            let effect = {
                let ending = &mut self.ending[pos];
                ending.in_flight_summary = None;
                let eff = match outcome {
                    Ok(output) => {
                        ending.emit_started_if_needed(self.note_sink.as_ref());
                        self.note_sink.send(NoteEvent::Summary {
                            id: ending.id.clone(),
                            at: now,
                            markdown: output.markdown.clone(),
                        });
                        if auto {
                            ui.send(UiUpdate::Notice(format_summary_saved_notice(&title)));
                        }
                        if review_enabled && llm_available {
                            let brief_req = ending.build_brief_request(output.markdown);
                            if let Some(ref mut active_brief) = ending.in_flight_brief {
                                active_brief.superseded = true;
                                ending.pending_brief = Some(brief_req);
                            } else {
                                let brief_job_id = alloc_job_id();
                                ending.in_flight_brief = Some(InFlightBrief {
                                    job_id: brief_job_id,
                                    superseded: false,
                                });
                                actions.push(PipelineAction::StartBrief {
                                    job_id: brief_job_id,
                                    note_id: ending.id.clone(),
                                    request: brief_req,
                                });
                            }
                        }
                        NoteCallEffect::Usage(output.usage)
                    }
                    Err(LlmError::Cancelled) => NoteCallEffect::None,
                    Err(LlmError::MissingKey) => NoteCallEffect::MissingKey,
                    Err(err) => {
                        log::warn!("summary for ended note failed: {err}");
                        NoteCallEffect::Error
                    }
                };
                if !ending.has_pending_jobs() {
                    ending.emit_ended_if_needed(self.note_sink.as_ref());
                }
                eff
            };
            if !self.ending[pos].has_pending_jobs() {
                self.ending.remove(pos);
            }
            return effect;
        }

        NoteCallEffect::None
    }

    /// Handles a completed meeting brief request (`review-plan` 4.4, R-E1).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_brief_result(
        &mut self,
        job_id: u64,
        note_id: NoteId,
        outcome: Result<BriefOutput, LlmError>,
        now: Timestamp,
        alloc_job_id: &mut dyn FnMut() -> u64,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) -> NoteCallEffect {
        // 1. Check current note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_brief
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });

        if matches_current {
            let Some(ref mut note) = self.current else {
                return NoteCallEffect::None;
            };
            let superseded = note.in_flight_brief.take().is_some_and(|j| j.superseded);

            if superseded {
                if let Some(next_req) = note.pending_brief.take() {
                    let next_id = alloc_job_id();
                    note.in_flight_brief = Some(InFlightBrief {
                        job_id: next_id,
                        superseded: false,
                    });
                    note.review = ReviewState::Drafting;
                    actions.push(PipelineAction::StartBrief {
                        job_id: next_id,
                        note_id: note.id.clone(),
                        request: next_req,
                    });
                }
                return NoteCallEffect::None;
            }

            let (effect, push_ui) = match outcome {
                Ok(brief) => {
                    if brief.is_empty() {
                        note.review = ReviewState::Empty;
                        (NoteCallEffect::None, true)
                    } else {
                        note.emit_started_if_needed(self.note_sink.as_ref());
                        self.note_sink.send(NoteEvent::Brief {
                            id: note.id.clone(),
                            at: now,
                            brief,
                        });
                        (NoteCallEffect::None, false)
                    }
                }
                Err(LlmError::Cancelled) => {
                    note.review = ReviewState::Idle;
                    (NoteCallEffect::None, true)
                }
                Err(LlmError::MissingKey) => {
                    note.review = ReviewState::Failed {
                        message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                    };
                    (NoteCallEffect::MissingKey, true)
                }
                Err(err) => {
                    log::warn!("brief generation failed: {err}");
                    note.review = ReviewState::Failed {
                        message: format_notes_error(&err),
                    };
                    (NoteCallEffect::Error, true)
                }
            };

            if push_ui {
                self.push_current_view_now(now, ui);
            }
            return effect;
        }

        // 2. Check ending notes (e.g., ClearLive happened while brief was in flight, 4.4).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_brief
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            let effect = {
                let ending = &mut self.ending[pos];
                let superseded = ending.in_flight_brief.take().is_some_and(|j| j.superseded);

                let eff = if superseded {
                    if let Some(next_req) = ending.pending_brief.take() {
                        let next_id = alloc_job_id();
                        ending.in_flight_brief = Some(InFlightBrief {
                            job_id: next_id,
                            superseded: false,
                        });
                        actions.push(PipelineAction::StartBrief {
                            job_id: next_id,
                            note_id: ending.id.clone(),
                            request: next_req,
                        });
                    }
                    NoteCallEffect::None
                } else {
                    match outcome {
                        Ok(brief) => {
                            if !brief.is_empty() {
                                ending.emit_started_if_needed(self.note_sink.as_ref());
                                self.note_sink.send(NoteEvent::Brief {
                                    id: ending.id.clone(),
                                    at: now,
                                    brief,
                                });
                            }
                            NoteCallEffect::None
                        }
                        Err(LlmError::Cancelled) => NoteCallEffect::None,
                        Err(LlmError::MissingKey) => NoteCallEffect::MissingKey,
                        Err(err) => {
                            log::warn!("brief for ended note failed: {err}");
                            NoteCallEffect::Error
                        }
                    }
                };

                if !ending.has_pending_jobs() {
                    ending.emit_ended_if_needed(self.note_sink.as_ref());
                }
                eff
            };
            if !self.ending[pos].has_pending_jobs() {
                self.ending.remove(pos);
            }
            return effect;
        }

        NoteCallEffect::None
    }

    /// Flushes throttled summary deltas (100 ms) and line-count updates (1 s) on tick (N-E4).
    pub(crate) fn on_tick_flush_ui(&mut self, now: Timestamp, ui: &dyn UiSink) {
        let mut flushed_delta = false;
        if let Some(ref mut note) = self.current {
            if let Some(ref mut summary_job) = note.in_flight_summary {
                if summary_job.pending_delta.is_some() {
                    let can_send = match summary_job.last_delta_sent_at {
                        None => true,
                        Some(prev) => {
                            now.saturating_elapsed_ms(prev) >= SUMMARY_DELTA_MIN_INTERVAL_MS
                        }
                    };
                    if can_send {
                        if let Some(text) = summary_job.pending_delta.take() {
                            summary_job.last_delta_sent_at = Some(now);
                            note.summary = SummaryState::Generating { text };
                            flushed_delta = true;
                        }
                    }
                }
            }
        }
        if flushed_delta {
            self.push_current_view_now(now, ui);
            return;
        }
        self.maybe_flush_lines_ui(now, ui);
    }

    /// Cancels all in-flight note calls and emits `NoteEvent::Ended` for any note whose
    /// `Started` was already sent (N-E6). Never triggers an automatic summary (3.3).
    pub(crate) fn shutdown(&mut self) {
        if let Some(mut note) = self.current.take() {
            if let Some(ref k) = note.in_flight_keynotes {
                k.cancel.cancel();
            }
            if let Some(ref s) = note.in_flight_summary {
                s.cancel.cancel();
            }
            if note.started_emitted && !note.ended_emitted {
                note.ended_emitted = true;
                self.note_sink.send(NoteEvent::Ended { id: note.id });
            }
        }

        for mut ending in self.ending.drain(..) {
            if let Some(ref k) = ending.in_flight_keynotes {
                k.cancel.cancel();
            }
            if let Some(ref s) = ending.in_flight_summary {
                s.cancel.cancel();
            }
            ending.emit_ended_if_needed(self.note_sink.as_ref());
        }
    }

    fn maybe_flush_lines_ui(&mut self, now: Timestamp, ui: &dyn UiSink) {
        if !self.lines_ui_dirty {
            return;
        }
        let can_send = match self.last_lines_ui_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= NOTES_LINES_UI_INTERVAL_MS,
        };
        if can_send {
            self.push_current_view_now(now, ui);
        }
    }

    fn push_current_view_now(&mut self, now: Timestamp, ui: &dyn UiSink) {
        self.lines_ui_dirty = false;
        self.last_lines_ui_sent_at = Some(now);
        let view = match &self.current {
            Some(note) => note.to_view(),
            None => NotesView::default(),
        };
        ui.send(UiUpdate::Notes(view));
    }
}
