//! Pure formatting helpers mapping `rtt-core` state into R4-B English UI copy.

use rtt_core::{EntryState, LogEntry, ReplyState, SourceStatus, Speaker, StatsSnapshot, Timestamp};
use time::{OffsetDateTime, UtcOffset};

/// Translation placeholder for `Failed` entries.
pub const FAILED_TRANSLATION_TEXT: &str = "Translation failed";

/// Single-line fallback alert when global hotkey registration fails.
pub const HOTKEY_FAILED_TEXT: &str = "Hotkey registration failed";

/// Single-line fallback alert when partial translation is paused due to hourly cap.
pub const PARTIAL_OFF_TEXT: &str = "Partial translation off";

/// Cost label displayed when an unpriced model has been used (`onboard-plan` U-5).
pub const UNKNOWN_PRICE_TEXT: &str = "Cost unknown";

/// Visual state category for a history row's translation line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStateKind {
    /// Completed translation (`t1` when current, `t2` when past).
    Done = 0,
    /// Open or translating (`t3` live translation line, or omitted when empty).
    Pending = 1,
    /// Translation failed (`"Translation failed"` in `12.5px / t3`).
    Failed = 2,
}

/// Formatted fields for one caption history row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedRow {
    /// Local wall-clock time as `HH:MM:SS` (retained on struct for compatibility; not shown in R4-B).
    pub timestamp: String,
    /// Original caption text.
    pub source: String,
    /// Displayed translation (`""` if not yet translated, `"Translation failed"` if failed).
    pub translation: String,
    /// Visual state category for styling.
    pub state_kind: RowStateKind,
    /// Optional speaker attribution copied from `LogEntry.speaker` (`None` when off).
    pub speaker: Option<Speaker>,
    /// Diarization speaker label copied from `LogEntry.speaker_label` (`None` when off).
    pub speaker_label: Option<String>,
}

/// Formatted view model for the reply dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormattedReply {
    /// Listening state: reply list hidden.
    Idle,
    /// Generating state: reply list hidden while streaming.
    Generating,
    /// Structured parsed reply set: `(reply_text, optional_gloss)` pairs.
    Structured {
        /// Reply pairs `(text, gloss)` where `gloss` is `None` when omitted (U-L4).
        replies: Vec<(String, Option<String>)>,
    },
    /// Unparsed raw model text (`ReplyState::Done(None)`): up to 3 wrapped lines in `t2`.
    Raw {
        /// Trimmed raw text.
        text: String,
    },
    /// Reply generation failed: single-line error color text above bottom bar.
    Failed {
        /// Error message prefixed with `"Error: "`.
        message: String,
    },
}

/// Formats a [`Timestamp`] as local `HH:MM:SS` using the supplied UTC offset.
#[must_use]
pub fn format_timestamp_with_offset(ts: Timestamp, offset: UtcOffset) -> String {
    let nanos = i128::from(ts.as_millis()).saturating_mul(1_000_000);
    match OffsetDateTime::from_unix_timestamp_nanos(nanos) {
        Ok(dt) => {
            let local = dt.to_offset(offset);
            format!(
                "{:02}:{:02}:{:02}",
                local.hour(),
                local.minute(),
                local.second()
            )
        }
        Err(_) => "00:00:00".to_string(),
    }
}

/// Resolves the machine's current local UTC offset, falling back to UTC on failure.
#[must_use]
pub fn current_local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// Formats a [`LogEntry`] into displayable R4-B row strings and styling category.
#[must_use]
pub fn format_entry(entry: &LogEntry, offset: UtcOffset) -> FormattedRow {
    let (translation, state_kind) = match entry.state {
        EntryState::Open | EntryState::Translating => match entry.translation.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                (text.trim().to_string(), RowStateKind::Pending)
            }
            _ => (String::new(), RowStateKind::Pending),
        },
        EntryState::Done => (
            entry.translation.clone().unwrap_or_default(),
            RowStateKind::Done,
        ),
        EntryState::Failed => (FAILED_TRANSLATION_TEXT.to_string(), RowStateKind::Failed),
    };

    FormattedRow {
        timestamp: format_timestamp_with_offset(entry.at, offset),
        source: entry.source.clone(),
        translation,
        state_kind,
        speaker: entry.speaker,
        speaker_label: entry.speaker_label.clone(),
    }
}

/// Formats today's cost in the status bar format (e.g. `"Today $0.05"`), or `"Cost unknown"` when
/// an unpriced model has been used (`onboard-plan` U-5).
#[must_use]
pub fn format_cost_line(stats: &StatsSnapshot) -> String {
    if stats.unpriced_model_seen {
        UNKNOWN_PRICE_TEXT.to_string()
    } else {
        format!("Today ${:.2}", stats.today_usd)
    }
}

/// Formats lowest-priority muted status notices (`hotkey_failed` or paused partial translation).
///
/// Returns an empty string during normal operation so nothing appears above the bottom bar.
#[must_use]
pub fn format_status_line(stats: &StatsSnapshot, hotkey_failed: bool) -> String {
    let mut parts = Vec::new();
    if hotkey_failed {
        parts.push(HOTKEY_FAILED_TEXT);
    }
    if !stats.partial_translation_on {
        parts.push(PARTIAL_OFF_TEXT);
    }
    parts.join(" · ")
}

/// Formats a [`SourceStatus`] into `(banner_text, is_error)`.
///
/// Returns an empty string when the source is [`SourceStatus::Ready`].
#[must_use]
pub fn format_source_banner(status: &SourceStatus) -> (String, bool) {
    match status {
        SourceStatus::Ready => (String::new(), false),
        SourceStatus::Starting => ("Connecting to Live Captions…".to_string(), false),
        SourceStatus::Lost { .. } => (
            "Live Captions disconnected. Reconnecting…".to_string(),
            false,
        ),
        SourceStatus::Unavailable { reason } => {
            (format!("Live Captions unavailable: {reason}"), true)
        }
    }
}

/// Formats a [`ReplyState`] into the R4-B reply dock view model.
#[must_use]
pub fn format_reply_state(state: &ReplyState) -> FormattedReply {
    match state {
        ReplyState::Idle => FormattedReply::Idle,
        ReplyState::Generating { .. } => FormattedReply::Generating,
        ReplyState::Done(output) => match &output.parsed {
            Some(parsed) => FormattedReply::Structured {
                replies: parsed
                    .replies
                    .iter()
                    .map(|pair| {
                        let gloss = pair
                            .gloss
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        (pair.text.clone(), gloss)
                    })
                    .collect(),
            },
            None => FormattedReply::Raw {
                text: output.raw.trim().to_string(),
            },
        },
        ReplyState::Failed { message } => FormattedReply::Failed {
            message: format!("Error: {message}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{ReplyOutput, ReplyPair, ReplySet, SentenceId, Usage};

    #[test]
    fn formats_timestamp_in_given_offset() {
        // 2026-11-24T12:00:05Z -> 21:00:05 in UTC+9
        let ts = Timestamp::from_millis(1_795_521_605_000);
        let kst = UtcOffset::from_hms(9, 0, 0).expect("valid offset");
        assert_eq!(format_timestamp_with_offset(ts, kst), "21:00:05");
    }

    #[test]
    fn formats_entry_states_for_r4_b() {
        let utc = UtcOffset::UTC;
        let base = LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(0),
            source: "Hello world.".to_string(),
            translation: None,
            state: EntryState::Open,
            speaker: None,
            lang: None,
            speaker_label: None,
        };

        // Untranslated open entry omits Korean text so only English renders.
        let open = format_entry(&base, utc);
        assert_eq!(open.translation, "");
        assert_eq!(open.state_kind, RowStateKind::Pending);
        assert_eq!(open.speaker_label, None);
        let labelled = LogEntry {
            speaker_label: Some("Alice".to_string()),
            ..base.clone()
        };
        assert_eq!(
            format_entry(&labelled, utc).speaker_label.as_deref(),
            Some("Alice")
        );

        // Live partial translation renders without trailing ellipsis suffix.
        let mut partial = base.clone();
        partial.state = EntryState::Translating;
        partial.translation = Some("안녕".to_string());
        let partial_row = format_entry(&partial, utc);
        assert_eq!(partial_row.translation, "안녕");
        assert_eq!(partial_row.state_kind, RowStateKind::Pending);

        let mut done = base.clone();
        done.state = EntryState::Done;
        done.translation = Some("안녕 세상.".to_string());
        let done_row = format_entry(&done, utc);
        assert_eq!(done_row.translation, "안녕 세상.");
        assert_eq!(done_row.state_kind, RowStateKind::Done);

        let mut failed = base;
        failed.state = EntryState::Failed;
        let failed_row = format_entry(&failed, utc);
        assert_eq!(failed_row.translation, "Translation failed");
        assert_eq!(failed_row.state_kind, RowStateKind::Failed);
    }

    #[test]
    fn formats_cost_and_fallback_status_for_r4_b() {
        let mut stats = StatsSnapshot {
            session_usd: 0.0124,
            today_usd: 0.0486,
            hourly_usd: 0.341,
            unpriced_model_seen: false,
            translate_calls: 1234,
            input_tokens: 42_150,
            output_tokens: 11_820,
            errors: 0,
            partial_translation_on: true,
        };
        assert_eq!(format_cost_line(&stats), "Today $0.05");
        assert_eq!(format_status_line(&stats, false), "");

        stats.unpriced_model_seen = true;
        stats.errors = 2;
        stats.partial_translation_on = false;
        assert_eq!(format_cost_line(&stats), UNKNOWN_PRICE_TEXT);
        assert_eq!(
            format_status_line(&stats, true),
            "Hotkey registration failed · Partial translation off"
        );
    }

    #[test]
    fn formats_source_banners_verbatim() {
        assert_eq!(
            format_source_banner(&SourceStatus::Ready),
            (String::new(), false)
        );
        assert_eq!(
            format_source_banner(&SourceStatus::Starting),
            ("Connecting to Live Captions…".to_string(), false)
        );
        assert_eq!(
            format_source_banner(&SourceStatus::Lost {
                reason: "closed".to_string()
            }),
            (
                "Live Captions disconnected. Reconnecting…".to_string(),
                false
            )
        );
        assert_eq!(
            format_source_banner(&SourceStatus::Unavailable {
                reason: "not installed".to_string()
            }),
            ("Live Captions unavailable: not installed".to_string(), true)
        );
    }

    #[test]
    fn formats_all_reply_states_for_r4_b() {
        assert_eq!(format_reply_state(&ReplyState::Idle), FormattedReply::Idle);

        assert_eq!(
            format_reply_state(&ReplyState::Generating {
                text: String::new()
            }),
            FormattedReply::Generating
        );
        assert_eq!(
            format_reply_state(&ReplyState::Generating {
                text: "streaming partial".to_string()
            }),
            FormattedReply::Generating
        );

        let parsed = ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_text: "Did you hear that?".to_string(),
                target_gloss: Some("방금 그거 들었어?".to_string()),
                replies: vec![ReplyPair {
                    text: "Yeah, loud and clear.".to_string(),
                    gloss: Some("응, 잘 들렸어.".to_string()),
                }],
            }),
            usage: Usage::default(),
        };
        assert_eq!(
            format_reply_state(&ReplyState::Done(parsed)),
            FormattedReply::Structured {
                replies: vec![(
                    "Yeah, loud and clear.".to_string(),
                    Some("응, 잘 들렸어.".to_string())
                )],
            }
        );

        let parsed_no_gloss = ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_text: "잘 들려?".to_string(),
                target_gloss: None,
                replies: vec![
                    ReplyPair {
                        text: "응, 잘 들려.".to_string(),
                        gloss: None,
                    },
                    ReplyPair {
                        text: "조금 작게 들려.".to_string(),
                        gloss: Some("   ".to_string()),
                    },
                ],
            }),
            usage: Usage::default(),
        };
        assert_eq!(
            format_reply_state(&ReplyState::Done(parsed_no_gloss)),
            FormattedReply::Structured {
                replies: vec![
                    ("응, 잘 들려.".to_string(), None),
                    ("조금 작게 들려.".to_string(), None),
                ],
            }
        );

        let raw_only = ReplyOutput {
            raw: "  알아들을 수 있는 문장이 없어요.  ".to_string(),
            parsed: None,
            usage: Usage::default(),
        };
        assert_eq!(
            format_reply_state(&ReplyState::Done(raw_only)),
            FormattedReply::Raw {
                text: "알아들을 수 있는 문장이 없어요.".to_string(),
            }
        );

        assert_eq!(
            format_reply_state(&ReplyState::Failed {
                message: "No recent captions.".to_string()
            }),
            FormattedReply::Failed {
                message: "Error: No recent captions.".to_string(),
            }
        );
    }
}
