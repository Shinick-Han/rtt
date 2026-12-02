//! Ad-hoc time-range summary controller (`timeline-plan` section 2 R-1..R-7).
//!
//! Completely isolated from live note files, export destinations, brief reviews, and the
//! Notes pane summary state (R-4).

use rtt_core::{
    CancelToken, Lang, LlmError, LogEntry, NoteLine, RangeSummaryState, RangeSummaryView,
    SummaryOutput, SummaryRequest, Timestamp, UiSink, UiUpdate, NOTES_MAX_TRANSCRIPT_CHARS,
};
use rtt_store::{timestamp_to_offset_datetime, DataStore, RangeSummaryFile, UtcOffset};

use crate::engine::{PipelineAction, MISSING_KEY_REPLY_MESSAGE};
use crate::notes::{format_notes_error, NoteCallEffect};

/// User-facing failure message when history persistence is disabled (`timeline-plan` R-2).
pub const HISTORY_OFF_RANGE_SUMMARY_MESSAGE: &str = "History is off. Nothing to summarize.";

/// User-facing failure message when no saved captions exist in the requested range (`timeline-plan` R-2).
pub const EMPTY_RANGE_SUMMARY_MESSAGE: &str = "No saved captions in this range.";

const RANGE_SUMMARY_DELTA_MIN_INTERVAL_MS: u64 = 100;

const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Formats the ad-hoc range summary title in local `offset` relative to `now` (`timeline-plan` R-3).
///
/// - Same local date as `now`: `"Range 14:02\u{2013}14:35"`
/// - Same local date on another day: `"Range Nov 28 14:02\u{2013}14:35"`
/// - Spanning multiple local dates: `"Range Nov 28 23:40\u{2013}Nov 29 00:15"`
#[must_use]
pub fn format_range_summary_title(
    from: Timestamp,
    to: Timestamp,
    now: Timestamp,
    offset: UtcOffset,
) -> String {
    let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
    let start = timestamp_to_offset_datetime(lo, offset);
    let end = timestamp_to_offset_datetime(hi, offset);
    let today = timestamp_to_offset_datetime(now, offset).date();

    if start.date() == end.date() {
        if start.date() == today {
            format!(
                "Range {:02}:{:02}\u{2013}{:02}:{:02}",
                start.hour(),
                start.minute(),
                end.hour(),
                end.minute(),
            )
        } else {
            let mon = short_month(u8::from(start.month()));
            format!(
                "Range {mon} {} {:02}:{:02}\u{2013}{:02}:{:02}",
                start.day(),
                start.hour(),
                start.minute(),
                end.hour(),
                end.minute(),
            )
        }
    } else {
        let m1 = short_month(u8::from(start.month()));
        let m2 = short_month(u8::from(end.month()));
        format!(
            "Range {m1} {} {:02}:{:02}\u{2013}{m2} {} {:02}:{:02}",
            start.day(),
            start.hour(),
            start.minute(),
            end.day(),
            end.hour(),
            end.minute(),
        )
    }
}

fn short_month(month: u8) -> &'static str {
    SHORT_MONTHS
        .get(usize::from(month.saturating_sub(1)))
        .copied()
        .unwrap_or("???")
}

/// Converts loaded history `entries` into a [`SummaryRequest`] enforcing
/// [`NOTES_MAX_TRANSCRIPT_CHARS`] (newest lines kept first, `keynotes` empty) (`timeline-plan` R-3).
///
/// Returns `None` when `entries` contains no non-empty caption text.
#[must_use]
pub(crate) fn build_range_summary_request(
    title: String,
    entries: &[LogEntry],
    target: Lang,
) -> Option<SummaryRequest> {
    let mut all_lines: Vec<(NoteLine, usize)> = Vec::with_capacity(entries.len());
    for entry in entries {
        let trimmed = entry.source.trim();
        if trimmed.is_empty() {
            continue;
        }
        let text = trimmed.to_string();
        let char_len = text.chars().count();
        all_lines.push((
            NoteLine {
                at: entry.at,
                speaker: entry.speaker,
                text,
                speaker_label: None,
            },
            char_len,
        ));
    }

    if all_lines.is_empty() {
        return None;
    }

    let mut truncated = false;
    let mut selected: Vec<NoteLine> = Vec::with_capacity(all_lines.len());
    let mut kept_chars: usize = 0;

    for (line, char_len) in all_lines.into_iter().rev() {
        if kept_chars.saturating_add(char_len) > NOTES_MAX_TRANSCRIPT_CHARS {
            truncated = true;
            if selected.is_empty() {
                let mut clipped = line;
                clipped.text = clipped
                    .text
                    .chars()
                    .take(NOTES_MAX_TRANSCRIPT_CHARS)
                    .collect();
                selected.push(clipped);
            }
            break;
        }
        kept_chars = kept_chars.saturating_add(char_len);
        selected.push(line);
    }
    selected.reverse();

    Some(SummaryRequest {
        title,
        keynotes: Vec::new(),
        lines: selected,
        truncated,
        target,
    })
}

enum RangeSummaryPhase {
    Loading,
    Summarizing {
        cancel: CancelToken,
        last_delta_sent_at: Option<Timestamp>,
        pending_delta: Option<String>,
    },
}

struct ActiveRangeSummary {
    job_id: u64,
    from: Timestamp,
    to: Timestamp,
    title: String,
    phase: RangeSummaryPhase,
}

impl ActiveRangeSummary {
    fn view(&self, state: RangeSummaryState) -> RangeSummaryView {
        RangeSummaryView {
            from: self.from,
            to: self.to,
            title: self.title.clone(),
            state,
        }
    }

    fn cancel_if_summarizing(&self) {
        if let RangeSummaryPhase::Summarizing { ref cancel, .. } = self.phase {
            cancel.cancel();
        }
    }
}

/// Inputs bundled for [`RangeSummaryController::on_request`].
pub(crate) struct RangeSummaryRequestCtx<'a> {
    pub(crate) from: Timestamp,
    pub(crate) to: Timestamp,
    pub(crate) now: Timestamp,
    pub(crate) utc_offset: UtcOffset,
    pub(crate) job_id: u64,
    pub(crate) store: Option<&'a DataStore>,
    pub(crate) history_enabled: bool,
    pub(crate) llm_available: bool,
    pub(crate) ui: &'a dyn UiSink,
    pub(crate) actions: &'a mut Vec<PipelineAction>,
}

/// Single-flight state machine for ad-hoc range summaries (`timeline-plan` R-1..R-7).
#[derive(Default)]
pub(crate) struct RangeSummaryController {
    active: Option<ActiveRangeSummary>,
    last_done: Option<RangeSummaryFile>,
}

impl RangeSummaryController {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Cancels any previous in-flight range summary and starts loading captions for `[from, to]`.
    pub(crate) fn on_request(&mut self, ctx: RangeSummaryRequestCtx<'_>) {
        if let Some(prev) = self.active.take() {
            prev.cancel_if_summarizing();
        }

        let (from, to) = if ctx.from <= ctx.to {
            (ctx.from, ctx.to)
        } else {
            (ctx.to, ctx.from)
        };
        let title = format_range_summary_title(from, to, ctx.now, ctx.utc_offset);

        if !ctx.history_enabled {
            emit_failed(
                ctx.ui,
                from,
                to,
                title,
                HISTORY_OFF_RANGE_SUMMARY_MESSAGE.to_string(),
            );
            return;
        }
        let Some(store) = ctx.store else {
            emit_failed(
                ctx.ui,
                from,
                to,
                title,
                HISTORY_OFF_RANGE_SUMMARY_MESSAGE.to_string(),
            );
            return;
        };
        if !ctx.llm_available {
            emit_failed(
                ctx.ui,
                from,
                to,
                title,
                MISSING_KEY_REPLY_MESSAGE.to_string(),
            );
            return;
        }

        let job = ActiveRangeSummary {
            job_id: ctx.job_id,
            from,
            to,
            title,
            phase: RangeSummaryPhase::Loading,
        };
        ctx.ui
            .send(UiUpdate::RangeSummary(job.view(RangeSummaryState::Loading)));
        self.active = Some(job);

        ctx.actions.push(PipelineAction::LoadRangeLines {
            job_id: ctx.job_id,
            store: store.clone(),
            from,
            to,
        });
    }

    /// Handles loaded range captions off the I/O lane; ignores stale `job_id`s (R-5).
    pub(crate) fn on_lines_loaded(
        &mut self,
        job_id: u64,
        result: Result<Vec<LogEntry>, String>,
        target: Lang,
        llm_available: bool,
        ui: &dyn UiSink,
        actions: &mut Vec<PipelineAction>,
    ) {
        let matches = self
            .active
            .as_ref()
            .is_some_and(|a| a.job_id == job_id && matches!(a.phase, RangeSummaryPhase::Loading));
        if !matches {
            return;
        }

        let entries = match result {
            Ok(entries) => entries,
            Err(err) => {
                if let Some(job) = self.active.take() {
                    ui.send(UiUpdate::RangeSummary(
                        job.view(RangeSummaryState::Failed(err)),
                    ));
                }
                return;
            }
        };

        if !llm_available {
            if let Some(job) = self.active.take() {
                ui.send(UiUpdate::RangeSummary(job.view(RangeSummaryState::Failed(
                    MISSING_KEY_REPLY_MESSAGE.to_string(),
                ))));
            }
            return;
        }

        let title = self
            .active
            .as_ref()
            .map(|a| a.title.clone())
            .unwrap_or_default();
        let Some(request) = build_range_summary_request(title, &entries, target) else {
            if let Some(job) = self.active.take() {
                ui.send(UiUpdate::RangeSummary(job.view(RangeSummaryState::Failed(
                    EMPTY_RANGE_SUMMARY_MESSAGE.to_string(),
                ))));
            }
            return;
        };

        let cancel = CancelToken::new();
        if let Some(ref mut job) = self.active {
            job.phase = RangeSummaryPhase::Summarizing {
                cancel: cancel.clone(),
                last_delta_sent_at: None,
                pending_delta: None,
            };
            ui.send(UiUpdate::RangeSummary(
                job.view(RangeSummaryState::Writing(String::new())),
            ));
        }

        actions.push(PipelineAction::StartRangeSummary {
            job_id,
            request,
            cancel,
        });
    }

    /// Handles a streaming delta for the active range summary (throttled to 100 ms; stale ignored).
    pub(crate) fn on_delta(&mut self, job_id: u64, text: String, now: Timestamp, ui: &dyn UiSink) {
        let Some(ref mut job) = self.active else {
            return;
        };
        if job.job_id != job_id {
            return;
        }
        let RangeSummaryPhase::Summarizing {
            ref mut last_delta_sent_at,
            ref mut pending_delta,
            ..
        } = job.phase
        else {
            return;
        };

        let can_send = match *last_delta_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= RANGE_SUMMARY_DELTA_MIN_INTERVAL_MS,
        };

        if can_send {
            *last_delta_sent_at = Some(now);
            *pending_delta = None;
            let view = RangeSummaryView {
                from: job.from,
                to: job.to,
                title: job.title.clone(),
                state: RangeSummaryState::Writing(text),
            };
            ui.send(UiUpdate::RangeSummary(view));
        } else {
            *pending_delta = Some(text);
        }
    }

    /// Flushes a throttled streaming delta if 100 ms have elapsed since the previous emit.
    pub(crate) fn on_tick_flush(&mut self, now: Timestamp, ui: &dyn UiSink) {
        let Some(ref mut job) = self.active else {
            return;
        };
        let RangeSummaryPhase::Summarizing {
            ref mut last_delta_sent_at,
            ref mut pending_delta,
            ..
        } = job.phase
        else {
            return;
        };
        if pending_delta.is_none() {
            return;
        }
        let can_send = match *last_delta_sent_at {
            None => true,
            Some(prev) => now.saturating_elapsed_ms(prev) >= RANGE_SUMMARY_DELTA_MIN_INTERVAL_MS,
        };
        if can_send {
            if let Some(text) = pending_delta.take() {
                *last_delta_sent_at = Some(now);
                let view = RangeSummaryView {
                    from: job.from,
                    to: job.to,
                    title: job.title.clone(),
                    state: RangeSummaryState::Writing(text),
                };
                ui.send(UiUpdate::RangeSummary(view));
            }
        }
    }

    /// Handles completion of a range summary call; discards stale `job_id`s (R-5).
    pub(crate) fn on_result(
        &mut self,
        job_id: u64,
        outcome: Result<SummaryOutput, LlmError>,
        fallback_model: &str,
        now: Timestamp,
        ui: &dyn UiSink,
    ) -> NoteCallEffect {
        let matches = self.active.as_ref().is_some_and(|a| a.job_id == job_id);
        if !matches {
            return NoteCallEffect::None;
        }
        let Some(job) = self.active.take() else {
            return NoteCallEffect::None;
        };

        match outcome {
            Ok(output) => {
                let model = if !output.usage.model.trim().is_empty() {
                    output.usage.model.clone()
                } else {
                    fallback_model.to_string()
                };
                self.last_done = Some(RangeSummaryFile {
                    from: job.from,
                    to: job.to,
                    title: job.title.clone(),
                    created_at: now,
                    model,
                    markdown: output.markdown.clone(),
                });
                ui.send(UiUpdate::RangeSummary(job.view(RangeSummaryState::Done {
                    text: output.markdown,
                    at: now,
                })));
                NoteCallEffect::Usage(output.usage)
            }
            Err(LlmError::Cancelled) => NoteCallEffect::None,
            Err(LlmError::MissingKey) => {
                ui.send(UiUpdate::RangeSummary(job.view(RangeSummaryState::Failed(
                    MISSING_KEY_REPLY_MESSAGE.to_string(),
                ))));
                NoteCallEffect::MissingKey
            }
            Err(err) => {
                log::warn!("range summary failed: {err}");
                ui.send(UiUpdate::RangeSummary(
                    job.view(RangeSummaryState::Failed(format_notes_error(&err))),
                ));
                NoteCallEffect::Error
            }
        }
    }

    /// Returns the last completed range summary available for `UiCommand::SaveRangeSummary` (R-7).
    #[must_use]
    pub(crate) fn last_done(&self) -> Option<&RangeSummaryFile> {
        self.last_done.as_ref()
    }

    /// Cancels any active range summary LLM call during shutdown.
    pub(crate) fn shutdown(&mut self) {
        if let Some(ref job) = self.active {
            job.cancel_if_summarizing();
        }
    }
}

fn emit_failed(ui: &dyn UiSink, from: Timestamp, to: Timestamp, title: String, message: String) {
    ui.send(UiUpdate::RangeSummary(RangeSummaryView {
        from,
        to,
        title,
        state: RangeSummaryState::Failed(message),
    }));
}
