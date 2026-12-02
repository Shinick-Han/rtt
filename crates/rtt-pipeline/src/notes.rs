//! Live notes and meeting summary state management for [`crate::PipelineEngine`]
//! (`notes-plan` sections 3.1-3.3, 4.7, 5.2 N-E1..N-E7).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use rtt_core::config::MIN_NOTES_INTERVAL_S;
use rtt_core::{
    Annotation, BriefOutput, BriefRequest, CancelToken, Keynote, KeynoteKind, KeynoteOutput,
    KeynoteRequest, Lang, LlmError, LogEntry, NoteEvent, NoteId, NoteLine, NoteSink, NotesExport,
    NotesSettings, NotesView, NullNoteSink, ReviewState, SentenceId, SharedNotesSettings, Speaker,
    SummaryOutput, SummaryRequest, SummaryState, Timestamp, UiSink, UiUpdate, Usage,
    NOTES_MAX_TRANSCRIPT_CHARS,
};
use rtt_notes::{NoteBlock, NoteRecord};
use rtt_store::{format_rfc3339_millis, DataStore, UtcOffset, HISTORY_ID_BASE};

use crate::engine::{PipelineAction, MISSING_KEY_REPLY_MESSAGE};

/// User-facing summary failure message when no captions exist in the current note (N-C3).
pub const NO_CAPTIONS_TO_SUMMARIZE_MESSAGE: &str = "No captions to summarize yet.";

/// User-facing summary failure message when continuing a previous note finds neither saved
/// historical captions nor current-run captions (`resume-plan` 3.3).
pub const NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE: &str = "No saved captions for this note.";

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

/// Maximum character length of a personal memo (`annot-plan` A-1).
pub const MEMO_MAX_CHARS: usize = 500;

/// Maximum character length of a user-pinned key point (`annot-plan` A-2).
pub const PIN_MAX_CHARS: usize = 300;

/// Most recent active-note items fed into live prompts (`m1-context-plan` M1-C4).
pub(crate) const ACTIVE_CONTEXT_MAX_NOTES: usize = 10;

/// Most recent previous-note items fed into live prompts until the active note has items (M1-C4).
pub(crate) const PREVIOUS_NOTE_CONTEXT_MAX_NOTES: usize = 6;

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
    loading_lines: bool,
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
            loading_lines: false,
        }
    }

    fn from_resumed_record(record: NoteRecord, now: Timestamp) -> Self {
        let mut keynotes = Vec::new();
        let mut last_done_summary: Option<(Timestamp, String)> = None;
        for block in record.blocks {
            match block {
                NoteBlock::Keynotes { items } => keynotes.extend(items),
                NoteBlock::Summary { at, markdown } => {
                    if !markdown.trim().is_empty() {
                        last_done_summary = Some((at, markdown));
                    }
                }
            }
        }
        let has_summary = last_done_summary.is_some();
        Self {
            id: record.id,
            title: record.title,
            started_at: record.started_at,
            started_emitted: true,
            ended_emitted: false,
            lines: VecDeque::new(),
            total_lines: 0,
            total_chars: 0,
            truncated: false,
            next_line_seq: 1,
            sent_up_to_seq: 0,
            keynotes,
            has_summary,
            summary: SummaryState::Generating {
                text: String::new(),
            },
            review: ReviewState::Idle,
            last_done_summary,
            last_keynote_ref_at: now,
            consecutive_keynote_failures: 0,
            in_flight_keynotes: None,
            in_flight_summary: None,
            in_flight_brief: None,
            pending_brief: None,
            loading_lines: false,
        }
    }

    fn absorb_lines_from(&mut self, other: ActiveNote) {
        if other.truncated {
            self.truncated = true;
        }
        for mut stored in other.lines {
            let seq = self.next_line_seq;
            self.next_line_seq = self.next_line_seq.saturating_add(1);
            stored.seq = seq;
            self.total_chars = self.total_chars.saturating_add(stored.char_len);
            self.lines.push_back(stored);
        }
        self.total_lines = self.total_lines.saturating_add(other.total_lines);
        self.enforce_char_limit();
    }

    fn prepend_historical_lines(&mut self, entries: Vec<LogEntry>) {
        let mut historical: VecDeque<StoredNoteLine> = VecDeque::new();
        let mut hist_chars: usize = 0;

        for entry in entries {
            let trimmed = entry.source.trim();
            if trimmed.is_empty() {
                continue;
            }
            let idx = historical.len() as u64;
            let seq = idx.saturating_add(1);
            let text = trimmed.to_string();
            let char_len = text.chars().count();
            let translation = entry
                .translation
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string);
            hist_chars = hist_chars.saturating_add(char_len);
            historical.push_back(StoredNoteLine {
                sentence_id: SentenceId(HISTORY_ID_BASE.saturating_add(idx)),
                seq,
                line: NoteLine {
                    at: entry.at,
                    speaker: entry.speaker,
                    text,
                    speaker_label: None,
                },
                translation,
                char_len,
            });
        }

        let added = historical.len();
        if added == 0 {
            return;
        }

        let offset = added as u64;
        let existing = std::mem::take(&mut self.lines);
        for mut live in existing {
            live.seq = live.seq.saturating_add(offset);
            historical.push_back(live);
        }

        self.lines = historical;
        self.total_lines = self.total_lines.saturating_add(added);
        self.total_chars = self.total_chars.saturating_add(hist_chars);
        self.next_line_seq = self.next_line_seq.saturating_add(offset);
        self.sent_up_to_seq = self.sent_up_to_seq.saturating_add(offset);
        self.enforce_char_limit();
    }

    fn enforce_char_limit(&mut self) {
        // N-E1 / 3.3: Keep total retained characters bounded by NOTES_MAX_TRANSCRIPT_CHARS
        // by dropping the oldest lines and marking `truncated = true`.
        while self.total_chars > NOTES_MAX_TRANSCRIPT_CHARS && self.lines.len() > 1 {
            if let Some(dropped) = self.lines.pop_front() {
                self.total_chars = self.total_chars.saturating_sub(dropped.char_len);
                self.truncated = true;
            }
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
                line: NoteLine {
                    at,
                    speaker,
                    text,
                    speaker_label: None,
                },
                translation: None,
                char_len: new_len,
            });
            self.total_lines = self.total_lines.saturating_add(1);
            self.total_chars = self.total_chars.saturating_add(new_len);
        }

        self.enforce_char_limit();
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

        let eligible: Vec<&Keynote> = self
            .keynotes
            .iter()
            .filter(|k| matches!(k.kind, KeynoteKind::Auto | KeynoteKind::Pinned))
            .collect();
        let start = eligible.len().saturating_sub(KEYNOTE_EXISTING_LIMIT);
        let existing = eligible[start..].iter().map(|k| k.text.clone()).collect();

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
                        speaker_label: entry.line.speaker_label.clone(),
                    });
                }
                break;
            }
            kept_chars = kept_chars.saturating_add(len);
            selected.push(NoteLine {
                at: entry.line.at,
                speaker: entry.line.speaker,
                text: combined,
                speaker_label: entry.line.speaker_label.clone(),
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

/// Shared runtime dispatch context passed from [`crate::PipelineEngine`] to [`NotesManager`].
pub(crate) struct NotesDispatchCtx<'a> {
    pub(crate) now: Timestamp,
    pub(crate) llm_available: bool,
    pub(crate) target: Lang,
    pub(crate) alloc_job_id: &'a mut dyn FnMut() -> u64,
    pub(crate) ui: &'a dyn UiSink,
    pub(crate) actions: &'a mut Vec<PipelineAction>,
}

/// Dispatch context for [`NotesManager::on_brief_result`].
pub(crate) struct BriefDispatchCtx<'a> {
    pub(crate) now: Timestamp,
    pub(crate) alloc_job_id: &'a mut dyn FnMut() -> u64,
    pub(crate) ui: &'a dyn UiSink,
    pub(crate) actions: &'a mut Vec<PipelineAction>,
}

/// Payload for [`NotesManager::on_keynotes_result`].
pub(crate) struct KeynotesResultInput {
    pub(crate) job_id: u64,
    pub(crate) note_id: NoteId,
    pub(crate) batch_end_seq: u64,
    pub(crate) last_line_at: Timestamp,
    pub(crate) outcome: Result<KeynoteOutput, LlmError>,
}

/// Payload for [`NotesManager::on_summary_result`].
pub(crate) struct SummaryResultInput {
    pub(crate) job_id: u64,
    pub(crate) note_id: NoteId,
    pub(crate) auto: bool,
    pub(crate) title: String,
    pub(crate) outcome: Result<SummaryOutput, LlmError>,
}

/// Payload for [`NotesManager::on_brief_result`].
pub(crate) struct BriefResultInput {
    pub(crate) job_id: u64,
    pub(crate) note_id: NoteId,
    pub(crate) outcome: Result<BriefOutput, LlmError>,
}

/// Payload for [`NotesManager::on_edit_note_item`] (`annot-plan` D-4).
pub(crate) struct EditNoteItemInput {
    pub(crate) note_id: NoteId,
    pub(crate) at: Timestamp,
    pub(crate) old_text: String,
    pub(crate) new_text: String,
}

fn sanitize_memo_text(raw: &str) -> String {
    let single_line: String = raw
        .chars()
        .map(|c| match c {
            '\r' | '\n' => ' ',
            other => other,
        })
        .collect();
    let trimmed = single_line.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let capped: String = trimmed.chars().take(MEMO_MAX_CHARS).collect();
    capped.trim().to_string()
}

fn sanitize_pin_text(raw: &str) -> String {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return String::new();
    }
    let capped: String = normalized.chars().take(PIN_MAX_CHARS).collect();
    capped.trim().to_string()
}

fn remove_item_from_record(record: &mut NoteRecord, at: Timestamp, text: &str) -> bool {
    for block in &mut record.blocks {
        if let NoteBlock::Keynotes { items } = block {
            if let Some(pos) = items.iter().position(|k| k.at == at && k.text == text) {
                items.remove(pos);
                return true;
            }
        }
    }
    false
}

/// Mutates the first matching `(at, old_text)` item in `record`.
/// Returns `Some(true)` if edited, `Some(false)` if matched an uneditable `Auto` item,
/// or `None` if not found.
fn edit_item_in_record(
    record: &mut NoteRecord,
    at: Timestamp,
    old_text: &str,
    new_text: &str,
) -> Option<bool> {
    for block in &mut record.blocks {
        if let NoteBlock::Keynotes { items } = block {
            if let Some(item) = items.iter_mut().find(|k| k.at == at && k.text == old_text) {
                if item.kind == KeynoteKind::Auto {
                    return Some(false);
                }
                item.text = new_text.to_string();
                return Some(true);
            }
        }
    }
    None
}

/// Scans persisted `<data_dir>/notes/*.json` files and returns all key points and memos
/// whose timestamp falls within `[from, to]` inclusive, sorted chronologically (`annot-plan` H-1).
#[must_use]
pub fn load_annotations_in_range(
    data_dir: &Path,
    from: Timestamp,
    to: Timestamp,
) -> Vec<Annotation> {
    if from > to {
        return Vec::new();
    }
    let dir = rtt_notes::notes_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut annotations = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let is_reviews_index = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(rtt_notes::REVIEWS_FILE_NAME));
        if !is_json || is_reviews_index || !path.is_file() {
            continue;
        }
        let record = match rtt_notes::load_note_from_path(&path) {
            Ok(rec) => rec,
            Err(err) => {
                log::warn!(
                    "skipping unreadable note file while loading annotations {}: {err}",
                    path.display()
                );
                continue;
            }
        };
        for block in record.blocks {
            if let NoteBlock::Keynotes { items } = block {
                for item in items {
                    if item.at >= from && item.at <= to {
                        annotations.push(Annotation {
                            at: item.at,
                            kind: item.kind,
                            text: item.text,
                            note: record.id.clone(),
                        });
                    }
                }
            }
        }
    }

    annotations.sort_by(|a, b| {
        a.at.cmp(&b.at)
            .then_with(|| a.note.cmp(&b.note))
            .then_with(|| a.text.cmp(&b.text))
    });
    annotations
}

fn schedule_or_supersede_brief(
    note_id: &NoteId,
    in_flight_brief: &mut Option<InFlightBrief>,
    pending_brief: &mut Option<BriefRequest>,
    brief_req: BriefRequest,
    alloc_job_id: &mut dyn FnMut() -> u64,
    actions: &mut Vec<PipelineAction>,
) {
    if let Some(ref mut active_brief) = *in_flight_brief {
        // R-E1: Never run two briefs concurrently for the same note;
        // discard the older result and queue the fresh request.
        active_brief.superseded = true;
        *pending_brief = Some(brief_req);
    } else {
        let brief_job_id = alloc_job_id();
        *in_flight_brief = Some(InFlightBrief {
            job_id: brief_job_id,
            superseded: false,
        });
        actions.push(PipelineAction::StartBrief {
            job_id: brief_job_id,
            note_id: note_id.clone(),
            request: brief_req,
        });
    }
}

fn dispatch_pending_brief(
    note_id: &NoteId,
    in_flight_brief: &mut Option<InFlightBrief>,
    pending_brief: &mut Option<BriefRequest>,
    alloc_job_id: &mut dyn FnMut() -> u64,
    actions: &mut Vec<PipelineAction>,
) -> bool {
    if let Some(next_req) = pending_brief.take() {
        let next_id = alloc_job_id();
        *in_flight_brief = Some(InFlightBrief {
            job_id: next_id,
            superseded: false,
        });
        actions.push(PipelineAction::StartBrief {
            job_id: next_id,
            note_id: note_id.clone(),
            request: next_req,
        });
        return true;
    }
    false
}

fn notes_view_has_content(view: &NotesView) -> bool {
    !view.keynotes.is_empty()
        || !matches!(view.summary, SummaryState::Idle)
        || !matches!(view.review, ReviewState::Idle)
}

fn ended_note_error_effect(err: LlmError, what: &str) -> NoteCallEffect {
    match err {
        LlmError::Cancelled => NoteCallEffect::None,
        LlmError::MissingKey => NoteCallEffect::MissingKey,
        err => {
            log::warn!("{what} for ended note failed: {err}");
            NoteCallEffect::Error
        }
    }
}

/// Encapsulated notes state machine driven by [`crate::PipelineEngine`] (N-E1).
pub(crate) struct NotesManager {
    note_sink: Arc<dyn NoteSink>,
    settings: SharedNotesSettings,
    utc_offset: UtcOffset,
    interval_ms: u64,

    current: Option<ActiveNote>,
    ending: Vec<EndingNote>,
    resume_candidate: Option<NoteRecord>,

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
            resume_candidate: None,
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

    pub(crate) fn set_resume_candidate(&mut self, record: NoteRecord) {
        self.resume_candidate = Some(record);
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.settings.snapshot().enabled
    }

    pub(crate) fn current_id(&self) -> Option<&NoteId> {
        self.current.as_ref().map(|note| &note.id)
    }

    /// Note items for the live prompt context, oldest-first (M1-C4): the active note's last
    /// items, or the previous note's last items until the active note has any.
    pub(crate) fn context_notes(&self) -> Vec<String> {
        if let Some(note) = self.current.as_ref().filter(|n| !n.keynotes.is_empty()) {
            let skip = note.keynotes.len().saturating_sub(ACTIVE_CONTEXT_MAX_NOTES);
            return note.keynotes[skip..]
                .iter()
                .map(|k| k.text.clone())
                .collect();
        }
        let Some(record) = &self.resume_candidate else {
            return Vec::new();
        };
        let texts: Vec<&str> = record
            .blocks
            .iter()
            .filter_map(|block| match block {
                NoteBlock::Keynotes { items } => Some(items),
                NoteBlock::Summary { .. } => None,
            })
            .flatten()
            .map(|k| k.text.as_str())
            .filter(|text| !text.trim().is_empty())
            .collect();
        let skip = texts.len().saturating_sub(PREVIOUS_NOTE_CONTEXT_MAX_NOTES);
        texts[skip..]
            .iter()
            .map(|text| (*text).to_string())
            .collect()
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

    /// Sets the diarization speaker label of a sentence already in the active note (M3).
    pub(crate) fn set_speaker_label(&mut self, sentence_id: SentenceId, label: &str) {
        if let Some(stored) = self.current.as_mut().and_then(|note| {
            note.lines
                .iter_mut()
                .rev()
                .find(|l| l.sentence_id == sentence_id)
        }) {
            stored.line.speaker_label = Some(label.to_string());
        }
    }

    /// Attaches a completed closed-sentence translation to the active note for brief input (R-2).
    pub(crate) fn record_closed_translation(&mut self, sentence_id: SentenceId, translation: &str) {
        if let Some(ref mut note) = self.current {
            note.set_translation(sentence_id, translation);
        }
    }

    /// Checks whether an automatic keynote update should be dispatched (3.2).
    pub(crate) fn maybe_dispatch_keynotes(
        &mut self,
        translation_enabled: bool,
        ctx: NotesDispatchCtx<'_>,
    ) {
        if !self.settings.snapshot().enabled || !translation_enabled || !ctx.llm_available {
            return;
        }
        let Some(ref mut note) = self.current else {
            return;
        };
        if note.in_flight_keynotes.is_some() || note.loading_lines {
            return;
        }

        let unsent = note.unsent_count();
        if unsent < KEYNOTE_MIN_NEW_LINES {
            return;
        }

        let elapsed = ctx.now.saturating_elapsed_ms(note.last_keynote_ref_at);
        let interval_due = elapsed >= self.interval_ms;
        // After a failure, retry on the next interval rather than spinning immediately on >= 40 lines.
        let fast_due = note.consecutive_keynote_failures == 0 && unsent >= KEYNOTE_FAST_NEW_LINES;
        if !interval_due && !fast_due {
            return;
        }

        let Some((request, batch_end_seq, last_line_at)) = note.build_keynote_batch(ctx.target)
        else {
            return;
        };

        let job_id = (ctx.alloc_job_id)();
        let cancel = CancelToken::new();
        note.last_keynote_ref_at = ctx.now;
        note.in_flight_keynotes = Some(InFlightJob {
            job_id,
            cancel: cancel.clone(),
        });
        let note_id = note.id.clone();

        self.push_current_view_now(ctx.now, ctx.ui);

        ctx.actions.push(PipelineAction::StartKeynotes {
            job_id,
            note_id,
            batch_end_seq,
            last_line_at,
            request,
            cancel,
        });
    }

    /// Handles `UiCommand::RequestSummary` (F8, 3.3).
    #[cfg(test)]
    pub(crate) fn on_request_summary(&mut self, ctx: NotesDispatchCtx<'_>) {
        self.on_request_summary_with_resume(None, ctx);
    }

    /// Handles `UiCommand::RequestSummary` (F8, 3.3), optionally continuing `resume_candidate`
    /// (`resume-plan` 3.3).
    pub(crate) fn on_request_summary_with_resume(
        &mut self,
        resume_source: Option<(DataStore, Timestamp)>,
        ctx: NotesDispatchCtx<'_>,
    ) {
        // Ignore F8 while a summary or previous-note line load is already in flight.
        if self
            .current
            .as_ref()
            .is_some_and(|n| n.in_flight_summary.is_some() || n.loading_lines)
        {
            return;
        }

        if !ctx.llm_available {
            let failed = SummaryState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            };
            if let Some(ref mut note) = self.current {
                note.summary = failed;
                self.push_current_view_now(ctx.now, ctx.ui);
            } else {
                let view = NotesView {
                    summary: failed,
                    ..NotesView::default()
                };
                if notes_view_has_content(&view) {
                    self.resume_candidate = None;
                }
                ctx.ui.send(UiUpdate::Notes(view));
            }
            return;
        }

        if let Some(record) = self.resume_candidate.take() {
            self.start_resumed_note(record, resume_source, ctx);
            return;
        }

        let Some(ref mut note) = self.current else {
            ctx.ui.send(UiUpdate::Notes(NotesView {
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
            self.push_current_view_now(ctx.now, ctx.ui);
            return;
        }

        self.dispatch_current_summary(ctx);
    }

    fn start_resumed_note(
        &mut self,
        record: NoteRecord,
        resume_source: Option<(DataStore, Timestamp)>,
        ctx: NotesDispatchCtx<'_>,
    ) {
        let mut resumed = ActiveNote::from_resumed_record(record, ctx.now);
        if let Some(prev_current) = self.current.take() {
            if let Some(ref k) = prev_current.in_flight_keynotes {
                k.cancel.cancel();
            }
            resumed.absorb_lines_from(prev_current);
        }

        let note_id = resumed.id.clone();
        let from = resumed.started_at;
        self.note_sink.send(NoteEvent::Resumed {
            id: note_id.clone(),
        });

        if let Some((store, run_started_at)) = resume_source {
            resumed.loading_lines = true;
            self.current = Some(resumed);
            self.push_current_view_now(ctx.now, ctx.ui);
            ctx.actions.push(PipelineAction::LoadNoteLines {
                store,
                note_id,
                from,
                to: run_started_at,
            });
        } else {
            self.current = Some(resumed);
            self.finish_resumed_note_lines(note_id, Ok(Vec::new()), ctx);
        }
    }

    /// Handles `PipelineInput::NoteLinesLoaded` for a resumed previous note (`resume-plan` 3.3).
    pub(crate) fn on_note_lines_loaded(
        &mut self,
        note_id: NoteId,
        result: Result<Vec<LogEntry>, String>,
        ctx: NotesDispatchCtx<'_>,
    ) {
        let matches = self
            .current
            .as_ref()
            .is_some_and(|n| n.id == note_id && n.loading_lines);
        if !matches {
            return;
        }
        if let Some(ref mut note) = self.current {
            note.loading_lines = false;
        }
        self.finish_resumed_note_lines(note_id, result, ctx);
    }

    fn finish_resumed_note_lines(
        &mut self,
        note_id: NoteId,
        result: Result<Vec<LogEntry>, String>,
        ctx: NotesDispatchCtx<'_>,
    ) {
        match result {
            Ok(entries) => {
                if let Some(ref mut note) = self.current {
                    note.prepend_historical_lines(entries);
                }
            }
            Err(err) => {
                log::warn!("failed to load saved captions for note {note_id}: {err}");
            }
        }

        if !ctx.llm_available {
            if let Some(ref mut note) = self.current {
                note.summary = SummaryState::Failed {
                    message: MISSING_KEY_REPLY_MESSAGE.to_string(),
                };
            }
            self.push_current_view_now(ctx.now, ctx.ui);
            return;
        }

        if self.current.as_ref().is_none_or(|n| n.total_lines == 0) {
            if let Some(ref mut note) = self.current {
                note.summary = SummaryState::Failed {
                    message: NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE.to_string(),
                };
            }
            self.push_current_view_now(ctx.now, ctx.ui);
            return;
        }

        self.dispatch_current_summary(ctx);
    }

    fn dispatch_current_summary(&mut self, ctx: NotesDispatchCtx<'_>) {
        let Some(ref mut note) = self.current else {
            return;
        };

        let job_id = (ctx.alloc_job_id)();
        let cancel = CancelToken::new();
        let request = note.build_summary_request(ctx.target);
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

        self.push_current_view_now(ctx.now, ctx.ui);

        ctx.actions.push(PipelineAction::StartSummary {
            job_id,
            note_id,
            auto: false,
            title,
            request,
            cancel,
        });
    }

    /// Handles `UiCommand::AddMemo` (`annot-plan` A-1, A-3).
    pub(crate) fn on_add_memo(
        &mut self,
        at: Timestamp,
        text: &str,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        let sanitized = sanitize_memo_text(text);
        if sanitized.is_empty() {
            return;
        }
        self.add_user_note_item(at, sanitized, KeynoteKind::Memo, now, ui);
    }

    /// Handles `UiCommand::PinKeynote` (`annot-plan` A-2, A-3).
    pub(crate) fn on_pin_keynote(
        &mut self,
        at: Timestamp,
        text: &str,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        let sanitized = sanitize_pin_text(text);
        if sanitized.is_empty() {
            return;
        }
        self.add_user_note_item(at, sanitized, KeynoteKind::Pinned, now, ui);
    }

    fn add_user_note_item(
        &mut self,
        at: Timestamp,
        text: String,
        kind: KeynoteKind,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        // A-3: If a previous note is currently shown, put the item into a new note rather than
        // resuming the previous note.
        let prev_id = self.resume_candidate.take().map(|r| r.id);
        let utc_offset = self.utc_offset;
        let note = self.current.get_or_insert_with(|| {
            let created_at = if prev_id
                .as_ref()
                .is_some_and(|id| format_note_id_and_title(now, utc_offset).0 == *id)
            {
                now.add_ms(1_000)
            } else {
                now
            };
            ActiveNote::new(created_at, now, utc_offset)
        });

        let item = Keynote { at, text, kind };
        note.emit_started_if_needed(self.note_sink.as_ref());
        note.keynotes.push(item.clone());
        self.note_sink.send(NoteEvent::Keynotes {
            id: note.id.clone(),
            items: vec![item],
        });
        self.push_current_view_now(now, ui);
    }

    /// Handles `UiCommand::RemoveNoteItem` (`annot-plan` D-4, D-6).
    pub(crate) fn on_remove_note_item(
        &mut self,
        note_id: NoteId,
        at: Timestamp,
        text: String,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        if self.current.as_ref().is_some_and(|n| n.id == note_id) {
            let removed = self.current.as_mut().is_some_and(|note| {
                if let Some(pos) = note
                    .keynotes
                    .iter()
                    .position(|k| k.at == at && k.text == text)
                {
                    note.keynotes.remove(pos);
                    true
                } else {
                    false
                }
            });
            if !removed {
                return;
            }
            self.note_sink.send(NoteEvent::ItemRemoved {
                id: note_id,
                at,
                text,
            });
            self.push_current_view_now(now, ui);
            return;
        }

        if let Some(ref mut prev) = self.resume_candidate {
            if prev.id == note_id {
                let _ = remove_item_from_record(prev, at, &text);
            }
        }
        if let Some(ending) = self.ending.iter_mut().find(|n| n.id == note_id) {
            if let Some(pos) = ending
                .keynotes
                .iter()
                .position(|k| k.at == at && k.text == text)
            {
                ending.keynotes.remove(pos);
            }
        }
        self.note_sink.send(NoteEvent::ItemRemoved {
            id: note_id,
            at,
            text,
        });
    }

    /// Handles `UiCommand::EditNoteItem` (`annot-plan` D-3, D-4, D-6).
    pub(crate) fn on_edit_note_item(
        &mut self,
        input: EditNoteItemInput,
        now: Timestamp,
        ui: &dyn UiSink,
    ) {
        let EditNoteItemInput {
            note_id,
            at,
            old_text,
            new_text,
        } = input;
        let sanitized = sanitize_memo_text(&new_text);
        if sanitized.is_empty() || sanitized == old_text {
            return;
        }

        if self.current.as_ref().is_some_and(|n| n.id == note_id) {
            let edited = self.current.as_mut().is_some_and(|note| {
                if let Some(item) = note
                    .keynotes
                    .iter_mut()
                    .find(|k| k.at == at && k.text == old_text)
                {
                    if item.kind == KeynoteKind::Auto {
                        return false;
                    }
                    item.text = sanitized.clone();
                    true
                } else {
                    false
                }
            });
            if !edited {
                return;
            }
            self.note_sink.send(NoteEvent::ItemEdited {
                id: note_id,
                at,
                old_text,
                new_text: sanitized,
            });
            self.push_current_view_now(now, ui);
            return;
        }

        if let Some(ref mut prev) = self.resume_candidate {
            if prev.id == note_id
                && edit_item_in_record(prev, at, &old_text, &sanitized) == Some(false)
            {
                return;
            }
        }
        if let Some(ending) = self.ending.iter_mut().find(|n| n.id == note_id) {
            if let Some(item) = ending
                .keynotes
                .iter_mut()
                .find(|k| k.at == at && k.text == old_text)
            {
                if item.kind == KeynoteKind::Auto {
                    return;
                }
                item.text = sanitized.clone();
            }
        }
        self.note_sink.send(NoteEvent::ItemEdited {
            id: note_id,
            at,
            old_text,
            new_text: sanitized,
        });
    }

    /// Handles `UiCommand::ClearLive` (3.3, N-E5, `clearprev-plan` CP-2).
    pub(crate) fn on_clear_live(&mut self, ctx: NotesDispatchCtx<'_>) {
        self.resume_candidate = None;
        if let Some(note) = self.current.take() {
            let auto_enabled = self.settings.snapshot().auto_summary;
            let should_auto_summarize = auto_enabled
                && note.total_lines >= AUTO_SUMMARY_MIN_LINES
                && !note.has_summary
                && note.in_flight_summary.is_none()
                && ctx.llm_available;

            let brief_lines = note.build_brief_lines();
            let summary_job = if should_auto_summarize {
                let job_id = (ctx.alloc_job_id)();
                let cancel = CancelToken::new();
                let request = note.build_summary_request(ctx.target);
                ctx.actions.push(PipelineAction::StartSummary {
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
                target: ctx.target,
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
        self.last_lines_ui_sent_at = Some(ctx.now);
        ctx.ui.send(UiUpdate::Notes(NotesView::default()));
    }

    /// Handles a completed keynote request (N-E3, N-E7, 3.2).
    pub(crate) fn on_keynotes_result(
        &mut self,
        result: KeynotesResultInput,
        now: Timestamp,
        ui: &dyn UiSink,
    ) -> NoteCallEffect {
        let KeynotesResultInput {
            job_id,
            note_id,
            batch_end_seq,
            last_line_at,
            outcome,
        } = result;

        // 1. Check if this matches the currently active note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_keynotes
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });
        if matches_current {
            return self.apply_current_keynotes_result(
                batch_end_seq,
                last_line_at,
                outcome,
                now,
                ui,
            );
        }

        // 2. Otherwise check ended notes still awaiting a late keynote result (N-E3).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_keynotes
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            return self.apply_ending_keynotes_result(pos, last_line_at, outcome);
        }

        NoteCallEffect::None
    }

    fn apply_current_keynotes_result(
        &mut self,
        batch_end_seq: u64,
        last_line_at: Timestamp,
        outcome: Result<KeynoteOutput, LlmError>,
        now: Timestamp,
        ui: &dyn UiSink,
    ) -> NoteCallEffect {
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
                        kind: rtt_core::KeynoteKind::Auto,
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
        effect
    }

    fn apply_ending_keynotes_result(
        &mut self,
        pos: usize,
        last_line_at: Timestamp,
        outcome: Result<KeynoteOutput, LlmError>,
    ) -> NoteCallEffect {
        let effect = {
            let ending = &mut self.ending[pos];
            ending.in_flight_keynotes = None;
            match outcome {
                Ok(output) => {
                    let new_items: Vec<Keynote> = output
                        .items
                        .into_iter()
                        .map(|text| Keynote {
                            at: last_line_at,
                            text,
                            kind: rtt_core::KeynoteKind::Auto,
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
                Err(err) => ended_note_error_effect(err, "late keynotes update"),
            }
        };
        self.settle_ending(pos);
        effect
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
    pub(crate) fn on_summary_result(
        &mut self,
        result: SummaryResultInput,
        ctx: NotesDispatchCtx<'_>,
    ) -> NoteCallEffect {
        let SummaryResultInput {
            job_id,
            note_id,
            auto,
            title,
            outcome,
        } = result;

        // 1. Check current note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_summary
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });
        if matches_current {
            return self.apply_current_summary_result(outcome, ctx);
        }

        // 2. Check ending notes (e.g., ClearLive auto-summary or late F8 summary, N-E3 / N-E5).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_summary
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            return self.apply_ending_summary_result(pos, auto, &title, outcome, ctx);
        }

        NoteCallEffect::None
    }

    fn apply_current_summary_result(
        &mut self,
        outcome: Result<SummaryOutput, LlmError>,
        ctx: NotesDispatchCtx<'_>,
    ) -> NoteCallEffect {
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
                    at: ctx.now,
                    markdown: output.markdown.clone(),
                });
                note.last_done_summary = Some((ctx.now, output.markdown.clone()));
                note.summary = SummaryState::Done {
                    at: ctx.now,
                    markdown: output.markdown.clone(),
                };
                if review_enabled && ctx.llm_available {
                    let brief_req = note.build_brief_request(output.markdown, ctx.target);
                    note.review = ReviewState::Drafting;
                    schedule_or_supersede_brief(
                        &note.id,
                        &mut note.in_flight_brief,
                        &mut note.pending_brief,
                        brief_req,
                        ctx.alloc_job_id,
                        ctx.actions,
                    );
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

        self.push_current_view_now(ctx.now, ctx.ui);
        effect
    }

    fn apply_ending_summary_result(
        &mut self,
        pos: usize,
        auto: bool,
        title: &str,
        outcome: Result<SummaryOutput, LlmError>,
        ctx: NotesDispatchCtx<'_>,
    ) -> NoteCallEffect {
        let review_enabled = self.settings.snapshot().review;
        let effect = {
            let ending = &mut self.ending[pos];
            ending.in_flight_summary = None;
            match outcome {
                Ok(output) => {
                    ending.emit_started_if_needed(self.note_sink.as_ref());
                    self.note_sink.send(NoteEvent::Summary {
                        id: ending.id.clone(),
                        at: ctx.now,
                        markdown: output.markdown.clone(),
                    });
                    if auto {
                        ctx.ui
                            .send(UiUpdate::Notice(format_summary_saved_notice(title)));
                    }
                    if review_enabled && ctx.llm_available {
                        let brief_req = ending.build_brief_request(output.markdown);
                        schedule_or_supersede_brief(
                            &ending.id,
                            &mut ending.in_flight_brief,
                            &mut ending.pending_brief,
                            brief_req,
                            ctx.alloc_job_id,
                            ctx.actions,
                        );
                    }
                    NoteCallEffect::Usage(output.usage)
                }
                Err(err) => ended_note_error_effect(err, "summary"),
            }
        };
        self.settle_ending(pos);
        effect
    }

    /// Handles a completed meeting brief request (`review-plan` 4.4, R-E1).
    pub(crate) fn on_brief_result(
        &mut self,
        result: BriefResultInput,
        ctx: BriefDispatchCtx<'_>,
    ) -> NoteCallEffect {
        let BriefResultInput {
            job_id,
            note_id,
            outcome,
        } = result;

        // 1. Check current note.
        let matches_current = self.current.as_ref().is_some_and(|n| {
            n.id == note_id
                && n.in_flight_brief
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        });
        if matches_current {
            return self.apply_current_brief_result(outcome, ctx);
        }

        // 2. Check ending notes (e.g., ClearLive happened while brief was in flight, 4.4).
        if let Some(pos) = self.ending.iter().position(|n| {
            n.id == note_id
                && n.in_flight_brief
                    .as_ref()
                    .is_some_and(|j| j.job_id == job_id)
        }) {
            return self.apply_ending_brief_result(pos, outcome, ctx);
        }

        NoteCallEffect::None
    }

    fn apply_current_brief_result(
        &mut self,
        outcome: Result<BriefOutput, LlmError>,
        ctx: BriefDispatchCtx<'_>,
    ) -> NoteCallEffect {
        let Some(ref mut note) = self.current else {
            return NoteCallEffect::None;
        };
        let superseded = note.in_flight_brief.take().is_some_and(|j| j.superseded);

        if superseded {
            if dispatch_pending_brief(
                &note.id,
                &mut note.in_flight_brief,
                &mut note.pending_brief,
                ctx.alloc_job_id,
                ctx.actions,
            ) {
                note.review = ReviewState::Drafting;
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
                        at: ctx.now,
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
            self.push_current_view_now(ctx.now, ctx.ui);
        }
        effect
    }

    fn apply_ending_brief_result(
        &mut self,
        pos: usize,
        outcome: Result<BriefOutput, LlmError>,
        ctx: BriefDispatchCtx<'_>,
    ) -> NoteCallEffect {
        let effect = {
            let ending = &mut self.ending[pos];
            let superseded = ending.in_flight_brief.take().is_some_and(|j| j.superseded);

            if superseded {
                dispatch_pending_brief(
                    &ending.id,
                    &mut ending.in_flight_brief,
                    &mut ending.pending_brief,
                    ctx.alloc_job_id,
                    ctx.actions,
                );
                NoteCallEffect::None
            } else {
                match outcome {
                    Ok(brief) => {
                        if !brief.is_empty() {
                            ending.emit_started_if_needed(self.note_sink.as_ref());
                            self.note_sink.send(NoteEvent::Brief {
                                id: ending.id.clone(),
                                at: ctx.now,
                                brief,
                            });
                        }
                        NoteCallEffect::None
                    }
                    Err(err) => ended_note_error_effect(err, "brief"),
                }
            }
        };
        self.settle_ending(pos);
        effect
    }

    fn settle_ending(&mut self, pos: usize) {
        if !self.ending[pos].has_pending_jobs() {
            self.ending[pos].emit_ended_if_needed(self.note_sink.as_ref());
            self.ending.remove(pos);
        }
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
        if notes_view_has_content(&view) {
            self.resume_candidate = None;
        }
        ui.send(UiUpdate::Notes(view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::BriefOutput;
    use rtt_testkit::RecordingUiSink;
    use std::sync::Mutex;

    #[derive(Default)]
    struct RecordingNoteSink {
        events: Mutex<Vec<NoteEvent>>,
    }

    impl RecordingNoteSink {
        fn events(&self) -> Vec<NoteEvent> {
            self.events.lock().expect("lock").clone()
        }
    }

    impl NoteSink for RecordingNoteSink {
        fn send(&self, event: NoteEvent) {
            self.events.lock().expect("lock").push(event);
        }
    }

    fn kst() -> UtcOffset {
        UtcOffset::from_whole_seconds(9 * 3600).expect("kst")
    }

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(1_700_000_000_000 + ms)
    }

    fn make_manager(review: bool) -> (NotesManager, Arc<RecordingNoteSink>, RecordingUiSink) {
        let mut mgr = NotesManager::new(60, kst());
        let sink = Arc::new(RecordingNoteSink::default());
        mgr.set_note_sink(sink.clone());
        mgr.set_settings(SharedNotesSettings::new(NotesSettings {
            enabled: true,
            auto_summary: false,
            export: NotesExport::Off,
            review,
        }));
        (mgr, sink, RecordingUiSink::new())
    }

    fn latest_notes_view(ui: &RecordingUiSink) -> NotesView {
        ui.updates()
            .into_iter()
            .rev()
            .find_map(|u| match u {
                UiUpdate::Notes(v) => Some(v),
                _ => None,
            })
            .expect("notes view")
    }

    #[test]
    fn pin_on_summary_result_current_cancelled_restores_previous_or_idle_and_missing_key() {
        let (mut mgr, _sink, ui) = make_manager(false);
        mgr.record_closed_sentence(SentenceId(1), ts(0), ts(0), None, "Hello.", &ui);
        let note_id = mgr.current.as_ref().expect("current").id.clone();

        let mut next_id = 10u64;
        let mut alloc = || {
            next_id += 1;
            next_id
        };
        let mut actions = Vec::new();
        mgr.on_request_summary(NotesDispatchCtx {
            now: ts(100),
            llm_available: true,
            target: Lang::Ko,
            alloc_job_id: &mut alloc,
            ui: &ui,
            actions: &mut actions,
        });
        let job1 = mgr
            .current
            .as_ref()
            .expect("current")
            .in_flight_summary
            .as_ref()
            .expect("summary job")
            .job_id;

        // 1. Cancelled with no previous summary -> Idle.
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: job1,
                note_id: note_id.clone(),
                auto: false,
                title: "t".to_string(),
                outcome: Err(LlmError::Cancelled),
            },
            NotesDispatchCtx {
                now: ts(200),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::None));
        assert_eq!(latest_notes_view(&ui).summary, SummaryState::Idle);

        // 2. Complete one summary so `last_done_summary` is populated.
        mgr.on_request_summary(NotesDispatchCtx {
            now: ts(300),
            llm_available: true,
            target: Lang::Ko,
            alloc_job_id: &mut alloc,
            ui: &ui,
            actions: &mut actions,
        });
        let job2 = mgr
            .current
            .as_ref()
            .expect("current")
            .in_flight_summary
            .as_ref()
            .expect("summary job")
            .job_id;
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: job2,
                note_id: note_id.clone(),
                auto: false,
                title: "t".to_string(),
                outcome: Ok(SummaryOutput {
                    markdown: "first summary".to_string(),
                    usage: Usage::default(),
                }),
            },
            NotesDispatchCtx {
                now: ts(400),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::Usage(_)));

        // 3. Start another summary and cancel it -> restores previous Done summary.
        mgr.on_request_summary(NotesDispatchCtx {
            now: ts(500),
            llm_available: true,
            target: Lang::Ko,
            alloc_job_id: &mut alloc,
            ui: &ui,
            actions: &mut actions,
        });
        let job3 = mgr
            .current
            .as_ref()
            .expect("current")
            .in_flight_summary
            .as_ref()
            .expect("summary job")
            .job_id;
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: job3,
                note_id: note_id.clone(),
                auto: false,
                title: "t".to_string(),
                outcome: Err(LlmError::Cancelled),
            },
            NotesDispatchCtx {
                now: ts(600),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::None));
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Done {
                at: ts(400),
                markdown: "first summary".to_string(),
            }
        );

        // 4. MissingKey -> Failed with MISSING_KEY_REPLY_MESSAGE and MissingKey effect.
        mgr.on_request_summary(NotesDispatchCtx {
            now: ts(700),
            llm_available: true,
            target: Lang::Ko,
            alloc_job_id: &mut alloc,
            ui: &ui,
            actions: &mut actions,
        });
        let job4 = mgr
            .current
            .as_ref()
            .expect("current")
            .in_flight_summary
            .as_ref()
            .expect("summary job")
            .job_id;
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: job4,
                note_id,
                auto: false,
                title: "t".to_string(),
                outcome: Err(LlmError::MissingKey),
            },
            NotesDispatchCtx {
                now: ts(800),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::MissingKey));
        assert_eq!(
            latest_notes_view(&ui).summary,
            SummaryState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            }
        );
    }

    #[test]
    fn pin_on_summary_result_ending_supersedes_brief_and_handles_missing_key_and_cancel() {
        let (mut mgr, sink, ui) = make_manager(true);
        let mut next_id = 100u64;
        let mut alloc = || {
            next_id += 1;
            next_id
        };

        // Ending note #1: auto summary finishes while a brief is already in flight -> supersedes brief.
        let id1 = NoteId("20261129-100000".to_string());
        mgr.ending.push(EndingNote {
            id: id1.clone(),
            title: "Ended 1".to_string(),
            started_at: ts(0),
            started_emitted: false,
            ended_emitted: false,
            keynotes: Vec::new(),
            brief_lines: Vec::new(),
            target: Lang::Ko,
            in_flight_keynotes: None,
            in_flight_summary: Some(InFlightJob {
                job_id: 1,
                cancel: CancelToken::new(),
            }),
            in_flight_brief: Some(InFlightBrief {
                job_id: 2,
                superseded: false,
            }),
            pending_brief: None,
        });

        let mut actions = Vec::new();
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: 1,
                note_id: id1.clone(),
                auto: true,
                title: "Ended 1".to_string(),
                outcome: Ok(SummaryOutput {
                    markdown: "auto md".to_string(),
                    usage: Usage::default(),
                }),
            },
            NotesDispatchCtx {
                now: ts(100),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::Usage(_)));
        assert!(actions.is_empty());
        assert_eq!(mgr.ending.len(), 1);
        assert!(
            mgr.ending[0]
                .in_flight_brief
                .as_ref()
                .expect("brief")
                .superseded
        );
        assert!(mgr.ending[0].pending_brief.is_some());
        assert!(ui.updates().iter().any(|u| matches!(
            u,
            UiUpdate::Notice(msg) if msg == &format_summary_saved_notice("Ended 1")
        )));
        assert!(sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Summary { id, .. } if *id == id1)));
        assert!(!sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Ended { id } if *id == id1)));

        // Ending note #2: MissingKey on summary emits Ended (since started) and removes ending note.
        let id2 = NoteId("20261129-100001".to_string());
        mgr.ending.push(EndingNote {
            id: id2.clone(),
            title: "Ended 2".to_string(),
            started_at: ts(0),
            started_emitted: true,
            ended_emitted: false,
            keynotes: Vec::new(),
            brief_lines: Vec::new(),
            target: Lang::Ko,
            in_flight_keynotes: None,
            in_flight_summary: Some(InFlightJob {
                job_id: 3,
                cancel: CancelToken::new(),
            }),
            in_flight_brief: None,
            pending_brief: None,
        });
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: 3,
                note_id: id2.clone(),
                auto: false,
                title: "Ended 2".to_string(),
                outcome: Err(LlmError::MissingKey),
            },
            NotesDispatchCtx {
                now: ts(200),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::MissingKey));
        assert!(!mgr.ending.iter().any(|n| n.id == id2));
        assert!(sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Ended { id } if *id == id2)));

        // Ending note #3: Cancelled on summary emits Ended and returns None.
        let id3 = NoteId("20261129-100002".to_string());
        mgr.ending.push(EndingNote {
            id: id3.clone(),
            title: "Ended 3".to_string(),
            started_at: ts(0),
            started_emitted: true,
            ended_emitted: false,
            keynotes: Vec::new(),
            brief_lines: Vec::new(),
            target: Lang::Ko,
            in_flight_keynotes: None,
            in_flight_summary: Some(InFlightJob {
                job_id: 4,
                cancel: CancelToken::new(),
            }),
            in_flight_brief: None,
            pending_brief: None,
        });
        let eff = mgr.on_summary_result(
            SummaryResultInput {
                job_id: 4,
                note_id: id3.clone(),
                auto: false,
                title: "Ended 3".to_string(),
                outcome: Err(LlmError::Cancelled),
            },
            NotesDispatchCtx {
                now: ts(300),
                llm_available: true,
                target: Lang::Ko,
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::None));
        assert!(!mgr.ending.iter().any(|n| n.id == id3));
        assert!(sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Ended { id } if *id == id3)));
    }

    #[test]
    fn pin_on_brief_result_current_and_ending_superseded_cancel_and_missing_key() {
        let (mut mgr, sink, ui) = make_manager(true);
        mgr.record_closed_sentence(SentenceId(1), ts(0), ts(0), None, "Hello.", &ui);
        let note_id = mgr.current.as_ref().expect("current").id.clone();

        let mut next_id = 200u64;
        let mut alloc = || {
            next_id += 1;
            next_id
        };
        let mut actions = Vec::new();

        // Current note: Cancelled -> ReviewState::Idle.
        mgr.current.as_mut().expect("current").in_flight_brief = Some(InFlightBrief {
            job_id: 10,
            superseded: false,
        });
        let eff = mgr.on_brief_result(
            BriefResultInput {
                job_id: 10,
                note_id: note_id.clone(),
                outcome: Err(LlmError::Cancelled),
            },
            BriefDispatchCtx {
                now: ts(100),
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::None));
        assert_eq!(latest_notes_view(&ui).review, ReviewState::Idle);

        // Current note: MissingKey -> ReviewState::Failed(MISSING_KEY_REPLY_MESSAGE) + MissingKey effect.
        mgr.current.as_mut().expect("current").in_flight_brief = Some(InFlightBrief {
            job_id: 11,
            superseded: false,
        });
        let eff = mgr.on_brief_result(
            BriefResultInput {
                job_id: 11,
                note_id,
                outcome: Err(LlmError::MissingKey),
            },
            BriefDispatchCtx {
                now: ts(200),
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::MissingKey));
        assert_eq!(
            latest_notes_view(&ui).review,
            ReviewState::Failed {
                message: MISSING_KEY_REPLY_MESSAGE.to_string(),
            }
        );

        // Ending note: superseded brief dispatches pending_brief; then MissingKey finishes and emits Ended.
        let end_id = NoteId("20261129-110000".to_string());
        mgr.ending.push(EndingNote {
            id: end_id.clone(),
            title: "Ended Brief".to_string(),
            started_at: ts(0),
            started_emitted: true,
            ended_emitted: false,
            keynotes: Vec::new(),
            brief_lines: Vec::new(),
            target: Lang::Ko,
            in_flight_keynotes: None,
            in_flight_summary: None,
            in_flight_brief: Some(InFlightBrief {
                job_id: 20,
                superseded: true,
            }),
            pending_brief: Some(BriefRequest {
                title: "Ended Brief".to_string(),
                target: Lang::Ko,
                summary_markdown: "next".to_string(),
                keynotes: Vec::new(),
                lines: Vec::new(),
            }),
        });
        let eff = mgr.on_brief_result(
            BriefResultInput {
                job_id: 20,
                note_id: end_id.clone(),
                outcome: Ok(BriefOutput {
                    decisions: vec!["stale".to_string()],
                    ..BriefOutput::default()
                }),
            },
            BriefDispatchCtx {
                now: ts(300),
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::None));
        assert_eq!(actions.len(), 1);
        let next_job = match &actions[0] {
            PipelineAction::StartBrief {
                job_id,
                note_id,
                request,
            } => {
                assert_eq!(*note_id, end_id);
                assert_eq!(request.summary_markdown, "next");
                *job_id
            }
            other => panic!("expected StartBrief, got {other:?}"),
        };
        assert_eq!(mgr.ending.len(), 1);
        assert!(!sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Brief { .. })));

        let eff = mgr.on_brief_result(
            BriefResultInput {
                job_id: next_job,
                note_id: end_id.clone(),
                outcome: Err(LlmError::MissingKey),
            },
            BriefDispatchCtx {
                now: ts(400),
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::MissingKey));
        assert!(mgr.ending.is_empty());
        assert!(sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Ended { id } if *id == end_id)));

        // Ending note: Timeout -> Error + Ended.
        let end_id2 = NoteId("20261129-110001".to_string());
        mgr.ending.push(EndingNote {
            id: end_id2.clone(),
            title: "Ended Brief 2".to_string(),
            started_at: ts(0),
            started_emitted: true,
            ended_emitted: false,
            keynotes: Vec::new(),
            brief_lines: Vec::new(),
            target: Lang::Ko,
            in_flight_keynotes: None,
            in_flight_summary: None,
            in_flight_brief: Some(InFlightBrief {
                job_id: 30,
                superseded: false,
            }),
            pending_brief: None,
        });
        let eff = mgr.on_brief_result(
            BriefResultInput {
                job_id: 30,
                note_id: end_id2.clone(),
                outcome: Err(LlmError::Timeout),
            },
            BriefDispatchCtx {
                now: ts(500),
                alloc_job_id: &mut alloc,
                ui: &ui,
                actions: &mut actions,
            },
        );
        assert!(matches!(eff, NoteCallEffect::Error));
        assert!(mgr.ending.is_empty());
        assert!(sink
            .events()
            .iter()
            .any(|e| matches!(e, NoteEvent::Ended { id } if *id == end_id2)));
    }
}
