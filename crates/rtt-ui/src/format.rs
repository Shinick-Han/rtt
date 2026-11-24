//! Pure formatting helpers mapping `rtt-core` state into Korean UI copy (section 7.3).

use rtt_core::{EntryState, LogEntry, ReplyState, SourceStatus, StatsSnapshot, Timestamp};
use time::{OffsetDateTime, UtcOffset};

/// Idle guidance copy shown in the reply panel.
pub const IDLE_REPLY_TEXT: &str = "버튼이나 단축키를 누르면 마지막 문장에 대한 답변을 추천합니다.";

/// Placeholder shown while generating a reply before the first streamed delta arrives.
pub const GENERATING_PLACEHOLDER_TEXT: &str = "생성 중…";

/// Translation placeholder for `Open` and `Translating` entries without partial text.
pub const PENDING_TRANSLATION_TEXT: &str = "…";

/// Translation placeholder for `Failed` entries.
pub const FAILED_TRANSLATION_TEXT: &str = "(번역 실패)";

/// Status-line fragment appended when global hotkey registration fails.
pub const HOTKEY_FAILED_TEXT: &str = "단축키 등록 실패";

/// Visual state category for a history row's translation line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStateKind {
    /// Completed translation (`#a5d8ff`).
    Done = 0,
    /// Open or translating (`#7c8794` dimmed).
    Pending = 1,
    /// Translation failed (`#ff8787`).
    Failed = 2,
}

/// Formatted fields for one caption history row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedRow {
    /// Local wall-clock time as `HH:MM:SS`.
    pub timestamp: String,
    /// Original English caption text.
    pub source: String,
    /// Displayed translation or status placeholder.
    pub translation: String,
    /// Visual state category for styling.
    pub state_kind: RowStateKind,
}

/// Formatted view model for the reply suggestion area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormattedReply {
    /// Plain text view (`Idle`, `Generating`, raw `Done`, or `Failed`).
    Plain {
        /// Text to display.
        text: String,
        /// Whether to render using the error color.
        is_error: bool,
        /// Whether to render using the muted guidance color.
        is_muted: bool,
    },
    /// Structured reply set with yellow target line and three paired suggestions.
    Structured {
        /// Target sentence prefixed with `▶ `.
        target_en: String,
        /// Korean translation of the target sentence.
        target_ko: String,
        /// Reply pairs `(english, korean)`.
        replies: Vec<(String, String)>,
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

/// Formats a [`LogEntry`] into displayable row strings and styling category.
#[must_use]
pub fn format_entry(entry: &LogEntry, offset: UtcOffset) -> FormattedRow {
    let (translation, state_kind) = match entry.state {
        EntryState::Open | EntryState::Translating => match entry.translation.as_deref() {
            Some(text) if !text.trim().is_empty() => (
                format!("{} {}", text.trim(), PENDING_TRANSLATION_TEXT),
                RowStateKind::Pending,
            ),
            _ => (PENDING_TRANSLATION_TEXT.to_string(), RowStateKind::Pending),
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
    }
}

/// Formats the reply button label, e.g. `답변 추천 (Ctrl+Alt+R)`.
#[must_use]
pub fn format_reply_button(hotkey: &str) -> String {
    let display = format_hotkey_display(hotkey);
    if display.is_empty() {
        "답변 추천".to_string()
    } else {
        format!("답변 추천 ({display})")
    }
}

/// Formats a hotkey chord string into title-cased display form (e.g. `ctrl+alt+r` -> `Ctrl+Alt+R`).
#[must_use]
pub fn format_hotkey_display(hotkey: &str) -> String {
    hotkey
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = String::new();
                    for ch in first.to_uppercase() {
                        out.push(ch);
                    }
                    out.push_str(&chars.as_str().to_lowercase());
                    out
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Formats a non-negative integer with ASCII comma thousands separators.
#[must_use]
pub fn format_commas(value: u64) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats the green cost summary line (section 7.3).
#[must_use]
pub fn format_cost_line(stats: &StatsSnapshot) -> String {
    let mut line = format!(
        "세션 ${:.3} · 오늘 ${:.3} · 시간당 ~${:.2}",
        stats.session_usd, stats.today_usd, stats.hourly_usd
    );
    if stats.unpriced_model_seen {
        line.push_str(" · 단가 없는 모델 제외");
    }
    line
}

/// Formats the muted status summary line (section 7.3).
#[must_use]
pub fn format_status_line(stats: &StatsSnapshot, hotkey_failed: bool) -> String {
    let mut parts = vec![
        format!("번역 {}회", format_commas(stats.translate_calls)),
        format!(
            "토큰 {}/{}",
            format_commas(stats.input_tokens),
            format_commas(stats.output_tokens)
        ),
    ];
    if stats.errors > 0 {
        parts.push(format!("오류 {}", stats.errors));
    }
    if !stats.partial_translation_on {
        parts.push("중간 번역 꺼짐".to_string());
    }
    if hotkey_failed {
        parts.push(HOTKEY_FAILED_TEXT.to_string());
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
        SourceStatus::Starting => ("라이브 캡션 연결 중…".to_string(), false),
        SourceStatus::Lost { .. } => ("라이브 캡션이 끊겼습니다. 다시 연결 중…".to_string(), false),
        SourceStatus::Unavailable { reason } => {
            (format!("라이브 캡션을 사용할 수 없습니다: {reason}"), true)
        }
    }
}

/// Formats a [`ReplyState`] into the reply panel view model.
#[must_use]
pub fn format_reply_state(state: &ReplyState) -> FormattedReply {
    match state {
        ReplyState::Idle => FormattedReply::Plain {
            text: IDLE_REPLY_TEXT.to_string(),
            is_error: false,
            is_muted: true,
        },
        ReplyState::Generating { text } => FormattedReply::Plain {
            text: if text.is_empty() {
                GENERATING_PLACEHOLDER_TEXT.to_string()
            } else {
                text.clone()
            },
            is_error: false,
            is_muted: false,
        },
        ReplyState::Done(output) => match &output.parsed {
            Some(parsed) => {
                let cleaned_target = parsed.target_en.trim_start_matches('▶').trim();
                FormattedReply::Structured {
                    target_en: format!("▶ {cleaned_target}"),
                    target_ko: parsed.target_ko.clone(),
                    replies: parsed
                        .replies
                        .iter()
                        .map(|pair| (pair.en.clone(), pair.ko.clone()))
                        .collect(),
                }
            }
            None => FormattedReply::Plain {
                text: output.raw.clone(),
                is_error: false,
                is_muted: false,
            },
        },
        ReplyState::Failed { message } => FormattedReply::Plain {
            text: format!("오류: {message}"),
            is_error: true,
            is_muted: false,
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
    fn formats_entry_states() {
        let utc = UtcOffset::UTC;
        let base = LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(0),
            source: "Hello world.".to_string(),
            translation: None,
            state: EntryState::Open,
        };

        let open = format_entry(&base, utc);
        assert_eq!(open.translation, "…");
        assert_eq!(open.state_kind, RowStateKind::Pending);

        let mut partial = base.clone();
        partial.state = EntryState::Translating;
        partial.translation = Some("안녕".to_string());
        let partial_row = format_entry(&partial, utc);
        assert_eq!(partial_row.translation, "안녕 …");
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
        assert_eq!(failed_row.translation, "(번역 실패)");
        assert_eq!(failed_row.state_kind, RowStateKind::Failed);
    }

    #[test]
    fn formats_cost_and_status_lines_verbatim() {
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
        assert_eq!(
            format_cost_line(&stats),
            "세션 $0.012 · 오늘 $0.049 · 시간당 ~$0.34"
        );
        assert_eq!(
            format_status_line(&stats, false),
            "번역 1,234회 · 토큰 42,150/11,820"
        );

        stats.unpriced_model_seen = true;
        stats.errors = 2;
        stats.partial_translation_on = false;
        assert_eq!(
            format_cost_line(&stats),
            "세션 $0.012 · 오늘 $0.049 · 시간당 ~$0.34 · 단가 없는 모델 제외"
        );
        assert_eq!(
            format_status_line(&stats, true),
            "번역 1,234회 · 토큰 42,150/11,820 · 오류 2 · 중간 번역 꺼짐 · 단축키 등록 실패"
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
            ("라이브 캡션 연결 중…".to_string(), false)
        );
        assert_eq!(
            format_source_banner(&SourceStatus::Lost {
                reason: "closed".to_string()
            }),
            ("라이브 캡션이 끊겼습니다. 다시 연결 중…".to_string(), false)
        );
        assert_eq!(
            format_source_banner(&SourceStatus::Unavailable {
                reason: "설치되지 않음".to_string()
            }),
            (
                "라이브 캡션을 사용할 수 없습니다: 설치되지 않음".to_string(),
                true
            )
        );
    }

    #[test]
    fn formats_all_reply_states() {
        assert_eq!(
            format_reply_state(&ReplyState::Idle),
            FormattedReply::Plain {
                text: IDLE_REPLY_TEXT.to_string(),
                is_error: false,
                is_muted: true,
            }
        );

        assert_eq!(
            format_reply_state(&ReplyState::Generating {
                text: String::new()
            }),
            FormattedReply::Plain {
                text: "생성 중…".to_string(),
                is_error: false,
                is_muted: false,
            }
        );

        assert_eq!(
            format_reply_state(&ReplyState::Generating {
                text: "▶ Hello".to_string()
            }),
            FormattedReply::Plain {
                text: "▶ Hello".to_string(),
                is_error: false,
                is_muted: false,
            }
        );

        let parsed = ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_en: "Did you hear that?".to_string(),
                target_ko: "방금 그거 들었어?".to_string(),
                replies: vec![ReplyPair {
                    en: "Yeah, loud and clear.".to_string(),
                    ko: "응, 잘 들렸어.".to_string(),
                }],
            }),
            usage: Usage::default(),
        };
        assert_eq!(
            format_reply_state(&ReplyState::Done(parsed)),
            FormattedReply::Structured {
                target_en: "▶ Did you hear that?".to_string(),
                target_ko: "방금 그거 들었어?".to_string(),
                replies: vec![(
                    "Yeah, loud and clear.".to_string(),
                    "응, 잘 들렸어.".to_string()
                )],
            }
        );

        let raw_only = ReplyOutput {
            raw: "알아들을 수 있는 문장이 없어요.".to_string(),
            parsed: None,
            usage: Usage::default(),
        };
        assert_eq!(
            format_reply_state(&ReplyState::Done(raw_only)),
            FormattedReply::Plain {
                text: "알아들을 수 있는 문장이 없어요.".to_string(),
                is_error: false,
                is_muted: false,
            }
        );

        assert_eq!(
            format_reply_state(&ReplyState::Failed {
                message: "최근 자막이 없습니다.".to_string()
            }),
            FormattedReply::Plain {
                text: "오류: 최근 자막이 없습니다.".to_string(),
                is_error: true,
                is_muted: false,
            }
        );
    }

    #[test]
    fn formats_button_and_hotkey() {
        assert_eq!(format_reply_button("ctrl+alt+r"), "답변 추천 (Ctrl+Alt+R)");
        assert_eq!(
            format_reply_button("ctrl+shift+f11"),
            "답변 추천 (Ctrl+Shift+F11)"
        );
        assert_eq!(format_commas(0), "0");
        assert_eq!(format_commas(999), "999");
        assert_eq!(format_commas(1_000), "1,000");
        assert_eq!(format_commas(12_345_678), "12,345,678");
    }
}
