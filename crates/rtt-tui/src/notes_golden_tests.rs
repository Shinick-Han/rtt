//! Golden output tests and C-A2 lockstep invariants for the Notes pane
//! (`docs/tidy-plan.md` 1.3 C-A2, 1.4 M1).

use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_core::{Keynote, KeynoteKind, NoteId, NotesView, ReviewState, SummaryState, Timestamp};
use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

use crate::chrome::StyledSpanLine;
use crate::screens::live::memo_input::NOTE_DELETE_CONFIRM_TEXT;
use crate::screens::live::notes::{
    append_notes_summary_and_review, build_notes_keynotes_lines, build_summary_body_lines,
    KeynotesBuildCtx,
};
use crate::selection::{
    sync_notes_keynotes_selectable_lines, sync_notes_selectable_lines,
    sync_summary_selectable_lines, PaneSelectionCache, PaneViewport, SelectableLines,
};
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width};

const ALL_WIDTHS: &[usize] = &[1, 5, 10, 11, 12, 13, 15, 16, 20, 40, 80];

struct NotesScenario {
    name: &'static str,
    notes: NotesView,
    notes_enabled: bool,
    summary_key: &'static str,
    local_offset: UtcOffset,
    pending_delete: Option<usize>,
}

fn ts_utc(year: i32, month: Month, day: u8, h: u8, m: u8, s: u8) -> Timestamp {
    let dt = PrimitiveDateTime::new(
        Date::from_calendar_date(year, month, day).unwrap(),
        Time::from_hms(h, m, s).unwrap(),
    )
    .assume_utc();
    Timestamp::from_millis((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

fn note_id() -> Option<NoteId> {
    Some(NoteId("20260501-0915".to_string()))
}

fn kn(at: Timestamp, kind: KeynoteKind, text: &str) -> Keynote {
    Keynote {
        at,
        text: text.to_string(),
        kind,
    }
}

// hangul-ok-begin: golden test fixtures and expected dumps for Korean notes pane wrapping (tidy-plan M1)
fn scenarios() -> Vec<NotesScenario> {
    let utc = UtcOffset::UTC;
    let kst = UtcOffset::from_hms(9, 0, 0).unwrap();
    let t1 = ts_utc(2026, Month::May, 1, 9, 15, 0);
    let t2 = ts_utc(2026, Month::May, 1, 16, 45, 0);
    let t3 = ts_utc(2026, Month::May, 1, 23, 5, 0);

    let keynotes_all_kinds = vec![
        kn(t1, KeynoteKind::Auto, "Short auto note"),
        kn(
            t2,
            KeynoteKind::Pinned,
            "Long pinned key point that wraps across multiple lines",
        ),
        kn(t3, KeynoteKind::Memo, ""),
    ];

    vec![
        // 0: empty, no id, enabled, default summary key
        NotesScenario {
            name: "empty_no_id_enabled_default",
            notes: NotesView::default(),
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 1: empty, no id, disabled, default summary key
        NotesScenario {
            name: "empty_no_id_disabled_default",
            notes: NotesView::default(),
            notes_enabled: false,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 2: empty, no id, disabled, custom summary key
        NotesScenario {
            name: "empty_no_id_disabled_custom_key",
            notes: NotesView::default(),
            notes_enabled: false,
            summary_key: "Ctrl+M",
            local_offset: utc,
            pending_delete: None,
        },
        // 3: empty, with id, enabled, default summary key
        NotesScenario {
            name: "empty_with_id_enabled_default",
            notes: NotesView {
                id: note_id(),
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 4: empty, with id, disabled, custom summary key
        NotesScenario {
            name: "empty_with_id_disabled_custom_key",
            notes: NotesView {
                id: note_id(),
                ..NotesView::default()
            },
            notes_enabled: false,
            summary_key: "Ctrl+M",
            local_offset: utc,
            pending_delete: None,
        },
        // 5: no id, no keynotes, summary Idle, review Drafting (early empty copy + review)
        NotesScenario {
            name: "empty_no_id_review_drafting",
            notes: NotesView {
                review: ReviewState::Drafting,
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 6: with id, no keynotes, summary Idle, review Drafting (no empty copy, only review)
        NotesScenario {
            name: "empty_with_id_review_drafting",
            notes: NotesView {
                id: note_id(),
                review: ReviewState::Drafting,
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 7: all three keynote kinds (short, wrapping, empty), UTC
        NotesScenario {
            name: "keynotes_all_kinds_utc",
            notes: NotesView {
                id: note_id(),
                keynotes: keynotes_all_kinds.clone(),
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 8: Korean no-space keynote + empty auto + wrapping memo + leading newline edge, +09:00
        NotesScenario {
            name: "keynotes_korean_and_edges_kst",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![
                    kn(t1, KeynoteKind::Auto, ""),
                    kn(
                        t2,
                        KeynoteKind::Pinned,
                        "공백없이길게이어지는한국어키포인트줄바꿈테스트",
                    ),
                    kn(
                        t3,
                        KeynoteKind::Memo,
                        "Memo entry wrapping across lines at boundary width",
                    ),
                    kn(t1, KeynoteKind::Auto, "\nLeading newline"),
                ],
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: kst,
            pending_delete: None,
        },
        // 9: pending_delete on first keynote
        NotesScenario {
            name: "keynotes_pending_delete_first",
            notes: NotesView {
                id: note_id(),
                keynotes: keynotes_all_kinds.clone(),
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: Some(0),
        },
        // 10: pending_delete on wrapping keynote
        NotesScenario {
            name: "keynotes_pending_delete_wrapping",
            notes: NotesView {
                id: note_id(),
                keynotes: keynotes_all_kinds.clone(),
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: Some(1),
        },
        // 11: pending_delete on empty-text keynote
        NotesScenario {
            name: "keynotes_pending_delete_empty",
            notes: NotesView {
                id: note_id(),
                keynotes: keynotes_all_kinds,
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: Some(2),
        },
        // 12: Generating summary with empty text
        NotesScenario {
            name: "summary_generating_empty",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![
                    kn(t1, KeynoteKind::Auto, "Release check"),
                    kn(t2, KeynoteKind::Pinned, "QA sign-off"),
                ],
                summary: SummaryState::Generating {
                    text: String::new(),
                },
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 13: Generating summary with Markdown + Drafting review, +09:00
        NotesScenario {
            name: "summary_generating_markdown_review_drafting",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![kn(t2, KeynoteKind::Memo, "Track latency budget")],
                summary: SummaryState::Generating {
                    text: "## Draft\n- First streaming point that wraps\n- Second item".to_string(),
                },
                review: ReviewState::Drafting,
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: kst,
            pending_delete: None,
        },
        // 14: Done summary with empty body + Merged review, UTC
        NotesScenario {
            name: "summary_done_empty_review_merged",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![
                    kn(t1, KeynoteKind::Auto, "Ship v0.5"),
                    kn(t2, KeynoteKind::Pinned, "Freeze Thursday"),
                    kn(t3, KeynoteKind::Memo, "Check logs"),
                ],
                summary: SummaryState::Done {
                    at: t2,
                    markdown: String::new(),
                },
                review: ReviewState::Merged {
                    target: "RTT/Decisions".to_string(),
                },
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 15: Done summary with Markdown + Failed review + Korean keynote, +09:00
        NotesScenario {
            name: "summary_done_markdown_review_failed_kst",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![
                    kn(t1, KeynoteKind::Auto, "Keep buffer"),
                    kn(t2, KeynoteKind::Pinned, "공백없이길게이어지는한국어키포인트"),
                ],
                summary: SummaryState::Done {
                    at: t2,
                    markdown: "## Overview\nTwo-day QA buffer agreed.\n\n- Move deploy to Thursday\n- Keep spend low".to_string(),
                },
                review: ReviewState::Failed {
                    message: "Brief sync failed: Obsidian CLI returned exit code 1.".to_string(),
                },
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: kst,
            pending_delete: None,
        },
        // 16: Failed summary with long message + Failed review, UTC
        NotesScenario {
            name: "summary_failed_long_review_failed",
            notes: NotesView {
                id: note_id(),
                keynotes: vec![kn(t1, KeynoteKind::Auto, "Context item")],
                summary: SummaryState::Failed {
                    message: "Summary request timed out waiting for the upstream model response."
                        .to_string(),
                },
                review: ReviewState::Failed {
                    message: "Review skipped after summary failure.".to_string(),
                },
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 17: Done summary with empty heading (`#`) + Merged review (blank line before 0 markdown lines)
        NotesScenario {
            name: "summary_done_empty_heading_review_merged",
            notes: NotesView {
                id: note_id(),
                summary: SummaryState::Done {
                    at: t2,
                    markdown: "#".to_string(),
                },
                review: ReviewState::Merged {
                    target: "Notion".to_string(),
                },
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
        // 18: Failed summary with empty message + Drafting review (no keynotes)
        NotesScenario {
            name: "summary_failed_empty_review_drafting",
            notes: NotesView {
                id: note_id(),
                summary: SummaryState::Failed {
                    message: String::new(),
                },
                review: ReviewState::Drafting,
                ..NotesView::default()
            },
            notes_enabled: true,
            summary_key: "F8",
            local_offset: utc,
            pending_delete: None,
        },
    ]
}

/// `(scenario_index, width)` pairs pinned by golden dumps in Dark theme.
/// Covers every scenario and all 11 widths (1, 5, 10, 11, 12, 13, 15, 16, 20, 40, 80).
const GOLDEN_CASES: &[(usize, usize)] = &[
    // Empty copy cases (both branches, enabled/disabled, default/custom key, review edges)
    (0, 10),
    (0, 40),
    (1, 20),
    (2, 20),
    (3, 20),
    (4, 20),
    (5, 20),
    (6, 20),
    // All keynote kinds across all 11 widths (indent boundaries 11/12, 12/13, 15/16)
    (7, 1),
    (7, 5),
    (7, 10),
    (7, 11),
    (7, 12),
    (7, 13),
    (7, 15),
    (7, 16),
    (7, 20),
    (7, 40),
    (7, 80),
    // Korean no-space + empty auto + wrapping memo + leading newline edge, +09:00
    (8, 1),
    (8, 12),
    (8, 13),
    (8, 15),
    (8, 16),
    (8, 40),
    // pending_delete: first, wrapping, empty
    (9, 10),
    (9, 40),
    (10, 5),
    (10, 12),
    (10, 13),
    (10, 40),
    (11, 40),
    // Generating empty & Markdown + Drafting review
    (12, 20),
    (12, 40),
    (13, 16),
    (13, 40),
    // Done empty + Merged review (divider rule boundary 16 vs 20)
    (14, 16),
    (14, 20),
    (14, 40),
    // Done Markdown + Failed review + Korean keynote, +09:00
    (15, 10),
    (15, 16),
    (15, 20),
    (15, 40),
    (15, 80),
    // Failed long summary + Failed review
    (16, 15),
    (16, 40),
    // Edge cases: empty heading `#` and empty failed message + review
    (17, 20),
    (18, 20),
];

const EXPECTED_SINGLE_SCREEN: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[
        "ranges=",
        "-|Key points:m",
        "-|appear:m",
        "-|here a few:m",
        "-|minutes:m",
        "-|into a:m",
        "-|conversati:m",
        "-|on.:m",
    ],
    // case 1: empty_no_id_enabled_default (width=40)
    &[
        "ranges=",
        "-|Key points appear here a few minutes:m",
        "-|into a conversation.:m",
    ],
    // case 2: empty_no_id_disabled_default (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press F8 for a:m",
        "-|summary.:m",
    ],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press Ctrl+M for a:m",
        "-|summary.:m",
    ],
    // case 4: empty_with_id_enabled_default (width=20)
    &[
        "ranges=",
        "-|Key points appear:m",
        "-|here a few minutes:m",
        "-|into a conversation.:m",
    ],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press Ctrl+M for a:m",
        "-|summary.:m",
    ],
    // case 6: empty_no_id_review_drafting (width=20)
    &[
        "ranges=",
        "-|Key points appear:m",
        "-|here a few minutes:m",
        "-|into a conversation.:m",
        "-|",
        "-|Writing brief…:m",
    ],
    // case 7: empty_with_id_review_drafting (width=20)
    &[
        "ranges=",
        "-|Writing brief…:m",
    ],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[
        "ranges=0..13,13..59,59..60",
        "0|09:15  :m|S:b",
        "0|h:b",
        "0|o:b",
        "0|r:b",
        "0|t:b",
        "0|a:b",
        "0|u:b",
        "0|t:b",
        "0|o:b",
        "0|n:b",
        "0|o:b",
        "0|t:b",
        "0|e:b",
        "1|16:45 :m|★ :b|L:b",
        "1|o:b",
        "1|n:b",
        "1|g:b",
        "1|p:b",
        "1|i:b",
        "1|n:b",
        "1|n:b",
        "1|e:b",
        "1|d:b",
        "1|k:b",
        "1|e:b",
        "1|y:b",
        "1|p:b",
        "1|o:b",
        "1|i:b",
        "1|n:b",
        "1|t:b",
        "1|t:b",
        "1|h:b",
        "1|a:b",
        "1|t:b",
        "1|w:b",
        "1|r:b",
        "1|a:b",
        "1|p:b",
        "1|s:b",
        "1|a:b",
        "1|c:b",
        "1|r:b",
        "1|o:b",
        "1|s:b",
        "1|s:b",
        "1|m:b",
        "1|u:b",
        "1|l:b",
        "1|t:b",
        "1|i:b",
        "1|p:b",
        "1|l:b",
        "1|e:b",
        "1|l:b",
        "1|i:b",
        "1|n:b",
        "1|e:b",
        "1|s:b",
        "2|23:05 Memo :m",
    ],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinne:b",
        "1|d key:b",
        "1|point:b",
        "1|that:b",
        "1|wraps:b",
        "1|acros:b",
        "1|s:b",
        "1|multi:b",
        "1|ple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[
        "ranges=0..2,2..9,9..10",
        "0|09:15  :m|Short auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinned key:b",
        "1|point that:b",
        "1|wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[
        "ranges=0..2,2..8,8..9",
        "0|09:15  :m|Short auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|key point:b",
        "1|that wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[
        "ranges=0..3,3..9,9..10",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|key point:b",
        "1|that wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinne:b",
        "1|        :m|d key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|acros:b",
        "1|        :m|s:b",
        "1|        :m|multi:b",
        "1|        :m|ple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[
        "ranges=0..3,3..12,12..13",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinned:b",
        "1|        :m|key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|across:b",
        "1|        :m|multipl:b",
        "1|        :m|e lines:b",
        "2|23:05 Memo :m",
    ],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[
        "ranges=0..2,2..11,11..12",
        "0|09:15  :m|Short:b",
        "0|       :m|auto note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinned:b",
        "1|        :m|key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|across:b",
        "1|        :m|multiple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[
        "ranges=0..2,2..8,8..9",
        "0|09:15  :m|Short auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|        :m|key point:b",
        "1|        :m|that wraps:b",
        "1|        :m|across:b",
        "1|        :m|multiple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[
        "ranges=0..1,1..2,2..3",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[
        "ranges=0..1,1..24,24..67,67..82",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공:b",
        "1|백:b",
        "1|없:b",
        "1|이:b",
        "1|길:b",
        "1|게:b",
        "1|이:b",
        "1|어:b",
        "1|지:b",
        "1|는:b",
        "1|한:b",
        "1|국:b",
        "1|어:b",
        "1|키:b",
        "1|포:b",
        "1|인:b",
        "1|트:b",
        "1|줄:b",
        "1|바:b",
        "1|꿈:b",
        "1|테:b",
        "1|스:b",
        "1|트:b",
        "2|08:05 Memo :m|M:b",
        "2|e:b",
        "2|m:b",
        "2|o:b",
        "2|e:b",
        "2|n:b",
        "2|t:b",
        "2|r:b",
        "2|y:b",
        "2|w:b",
        "2|r:b",
        "2|a:b",
        "2|p:b",
        "2|p:b",
        "2|i:b",
        "2|n:b",
        "2|g:b",
        "2|a:b",
        "2|c:b",
        "2|r:b",
        "2|o:b",
        "2|s:b",
        "2|s:b",
        "2|l:b",
        "2|i:b",
        "2|n:b",
        "2|e:b",
        "2|s:b",
        "2|a:b",
        "2|t:b",
        "2|b:b",
        "2|o:b",
        "2|u:b",
        "2|n:b",
        "2|d:b",
        "2|a:b",
        "2|r:b",
        "2|y:b",
        "2|w:b",
        "2|i:b",
        "2|d:b",
        "2|t:b",
        "2|h:b",
        "3|18:15  :m|:b",
        "3|L:b",
        "3|e:b",
        "3|a:b",
        "3|d:b",
        "3|i:b",
        "3|n:b",
        "3|g:b",
        "3|n:b",
        "3|e:b",
        "3|w:b",
        "3|l:b",
        "3|i:b",
        "3|n:b",
        "3|e:b",
    ],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[
        "ranges=0..1,1..5,5..10,10..15",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이길게:b",
        "1|이어지는한국:b",
        "1|어키포인트줄:b",
        "1|바꿈테스트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping:b",
        "2|across lines:b",
        "2|at boundary:b",
        "2|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leadi:b",
        "3|       :m|ng:b",
        "3|       :m|newli:b",
        "3|       :m|ne:b",
    ],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[
        "ranges=0..1,1..13,13..18,18..23",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백:b",
        "1|        :m|없이:b",
        "1|        :m|길게:b",
        "1|        :m|이어:b",
        "1|        :m|지는:b",
        "1|        :m|한국:b",
        "1|        :m|어키:b",
        "1|        :m|포인:b",
        "1|        :m|트줄:b",
        "1|        :m|바꿈:b",
        "1|        :m|테스:b",
        "1|        :m|트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping:b",
        "2|across lines:b",
        "2|at boundary:b",
        "2|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leadin:b",
        "3|       :m|g:b",
        "3|       :m|newlin:b",
        "3|       :m|e:b",
    ],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[
        "ranges=0..1,1..9,9..13,13..16",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없:b",
        "1|        :m|이길게:b",
        "1|        :m|이어지:b",
        "1|        :m|는한국:b",
        "1|        :m|어키포:b",
        "1|        :m|인트줄:b",
        "1|        :m|바꿈테:b",
        "1|        :m|스트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping across:b",
        "2|lines at:b",
        "2|boundary width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading:b",
        "3|       :m|newline:b",
    ],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[
        "ranges=0..1,1..7,7..18,18..21",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이:b",
        "1|        :m|길게이어:b",
        "1|        :m|지는한국:b",
        "1|        :m|어키포인:b",
        "1|        :m|트줄바꿈:b",
        "1|        :m|테스트:b",
        "2|08:05 Memo :m|Memo:b",
        "2|           :m|entry:b",
        "2|           :m|wrapp:b",
        "2|           :m|ing:b",
        "2|           :m|acros:b",
        "2|           :m|s:b",
        "2|           :m|lines:b",
        "2|           :m|at:b",
        "2|           :m|bound:b",
        "2|           :m|ary:b",
        "2|           :m|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading:b",
        "3|       :m|newline:b",
    ],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[
        "ranges=0..1,1..3,3..5,5..7",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인:b",
        "1|        :m|트줄바꿈테스트:b",
        "2|08:05 Memo :m|Memo entry wrapping across:b",
        "2|           :m|lines at boundary width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading newline:b",
    ],
    // case 25: keynotes_pending_delete_first (width=10)
    &[
        "ranges=0..2,2..9,9..10",
        "0|Delete? En:d",
        "0|note:m",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinned key:b",
        "1|point that:b",
        "1|wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 26: keynotes_pending_delete_first (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|Delete? Enter / Esc:d",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|auto:b",
        "0|note:b",
        "1|Delet:d",
        "1|pinne:m",
        "1|d key:m",
        "1|point:m",
        "1|that:m",
        "1|wraps:m",
        "1|acros:m",
        "1|s:m",
        "1|multi:m",
        "1|ple:m",
        "1|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[
        "ranges=0..3,3..9,9..10",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|Delete? Ente:d",
        "1|key point:m",
        "1|that wraps:m",
        "1|across:m",
        "1|multiple:m",
        "1|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|Delete? Enter:d",
        "1|        :m|pinne:m",
        "1|        :m|d key:m",
        "1|        :m|point:m",
        "1|        :m|that:m",
        "1|        :m|wraps:m",
        "1|        :m|acros:m",
        "1|        :m|s:m",
        "1|        :m|multi:m",
        "1|        :m|ple:m",
        "1|        :m|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|Delete? Enter / Esc:d",
        "1|        :m|across multiple lines:m",
        "2|23:05 Memo :m",
    ],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|Delete? Enter / Esc:d",
    ],
    // case 32: summary_generating_empty (width=20)
    &[
        "ranges=0..1,1..2",
        "0|09:15  :m|Release check:b",
        "1|16:45 :m|★ :b|QA sign-off:b",
        "-|",
        "-|Writing summary…:m",
    ],
    // case 33: summary_generating_empty (width=40)
    &[
        "ranges=0..1,1..2",
        "0|09:15  :m|Release check:b",
        "1|16:45 :m|★ :b|QA sign-off:b",
        "-|",
        "-|Writing summary…:m",
    ],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "ranges=0..5",
        "0|01:45 Memo :m|Track:b",
        "0|           :m|laten:b",
        "0|           :m|cy:b",
        "0|           :m|budge:b",
        "0|           :m|t:b",
        "-|",
        "-|Writing summary…:m",
        "-|",
        "-|Draft:B",
        "-|- First:b",
        "-|  streaming:b",
        "-|  point that:b",
        "-|  wraps:b",
        "-|- Second item:b",
        "-|",
        "-|Writing brief…:m",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &[
        "ranges=0..1",
        "0|01:45 Memo :m|Track latency budget:b",
        "-|",
        "-|Writing summary…:m",
        "-|",
        "-|Draft:B",
        "-|- First streaming point that wraps:b",
        "-|- Second item:b",
        "-|",
        "-|Writing brief…:m",
    ],
    // case 36: summary_done_empty_review_merged (width=16)
    &[
        "ranges=0..1,1..3,3..5",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze:b",
        "1|        :m|Thursday:b",
        "2|23:05 Memo :m|Check:b",
        "2|           :m|logs:b",
        "-|",
        "-|Summary · 16:45:m",
        "-|",
        "-|Brief merged:m",
        "-|into:m",
        "-|RTT/Decisions:m",
    ],
    // case 37: summary_done_empty_review_merged (width=20)
    &[
        "ranges=0..1,1..3,3..5",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze:b",
        "1|        :m|Thursday:b",
        "2|23:05 Memo :m|Check:b",
        "2|           :m|logs:b",
        "-|",
        "-|Summary · 16:45:m| :m|────:r",
        "-|",
        "-|Brief merged into:m",
        "-|RTT/Decisions:m",
    ],
    // case 38: summary_done_empty_review_merged (width=40)
    &[
        "ranges=0..1,1..2,2..3",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze Thursday:b",
        "2|23:05 Memo :m|Check logs:b",
        "-|",
        "-|Summary · 16:45:m| :m|────────────────────────:r",
        "-|",
        "-|Brief merged into RTT/Decisions:m",
    ],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "ranges=0..2,2..6",
        "0|18:15  :m|Keep:b",
        "0|buffer:b",
        "1|01:45 :m|★ :b|공백없이길:b",
        "1|게이어지는:b",
        "1|한국어키포:b",
        "1|인트:b",
        "-|",
        "-|Summary · 01:45:m",
        "-|",
        "-|Overview:B",
        "-|Two-day QA:b",
        "-|buffer:b",
        "-|agreed.:b",
        "-|",
        "-|- Move:b",
        "-|  deploy:b",
        "-|  to:b",
        "-|  Thursday:b",
        "-|- Keep:b",
        "-|  spend:b",
        "-|  low:b",
        "-|",
        "-|Brief:d",
        "-|failed::d",
        "-|Brief sync:d",
        "-|failed::d",
        "-|Obsidian:d",
        "-|CLI:d",
        "-|returned:d",
        "-|exit code:d",
        "-|1.:d",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "ranges=0..2,2..7",
        "0|18:15  :m|Keep:b",
        "0|       :m|buffer:b",
        "1|01:45 :m|★ :b|공백없이:b",
        "1|        :m|길게이어:b",
        "1|        :m|지는한국:b",
        "1|        :m|어키포인:b",
        "1|        :m|트:b",
        "-|",
        "-|Summary · 01:45:m",
        "-|",
        "-|Overview:B",
        "-|Two-day QA:b",
        "-|buffer agreed.:b",
        "-|",
        "-|- Move deploy to:b",
        "-|  Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed::d",
        "-|Brief sync:d",
        "-|failed: Obsidian:d",
        "-|CLI returned:d",
        "-|exit code 1.:d",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "ranges=0..1,1..4",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게:b",
        "1|        :m|이어지는한국:b",
        "1|        :m|어키포인트:b",
        "-|",
        "-|Summary · 01:45:m| :m|────:r",
        "-|",
        "-|Overview:B",
        "-|Two-day QA buffer:b",
        "-|agreed.:b",
        "-|",
        "-|- Move deploy to:b",
        "-|  Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief:d",
        "-|sync failed::d",
        "-|Obsidian CLI:d",
        "-|returned exit code:d",
        "-|1.:d",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "ranges=0..1,1..3",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인:b",
        "1|        :m|트:b",
        "-|",
        "-|Summary · 01:45:m| :m|────────────────────────:r",
        "-|",
        "-|Overview:B",
        "-|Two-day QA buffer agreed.:b",
        "-|",
        "-|- Move deploy to Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief sync failed::d",
        "-|Obsidian CLI returned exit code 1.:d",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "ranges=0..1,1..2",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인트:b",
        "-|",
        "-|Summary · 01:45:m| :m|────────────────────────────────────────────────────────────────:r",
        "-|",
        "-|Overview:B",
        "-|Two-day QA buffer agreed.:b",
        "-|",
        "-|- Move deploy to Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief sync failed: Obsidian CLI returned exit code 1.:d",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &[
        "ranges=0..2",
        "0|09:15  :m|Context:b",
        "0|       :m|item:b",
        "-|",
        "-|Summary request:d",
        "-|timed out:d",
        "-|waiting for the:d",
        "-|upstream model:d",
        "-|response.:d",
        "-|",
        "-|Brief failed::d",
        "-|Review skipped:d",
        "-|after summary:d",
        "-|failure.:d",
    ],
    // case 45: summary_failed_long_review_failed (width=40)
    &[
        "ranges=0..1",
        "0|09:15  :m|Context item:b",
        "-|",
        "-|Summary request timed out waiting for:d",
        "-|the upstream model response.:d",
        "-|",
        "-|Brief failed: Review skipped after:d",
        "-|summary failure.:d",
    ],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &[
        "ranges=",
        "-|Summary · 16:45:m| :m|────:r",
        "-|",
        "-|",
        "-|Brief merged into:m",
        "-|Notion:m",
    ],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &[
        "ranges=",
        "-|Writing brief…:m",
    ],
];

const EXPECTED_SINGLE_SELECTABLE: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[
        "0|00|Key points",
        "0|11|appear",
        "0|11|here a few",
        "0|11|minutes",
        "0|11|into a",
        "0|11|conversati",
        "0|10|on.",
    ],
    // case 1: empty_no_id_enabled_default (width=40)
    &[
        "0|00|Key points appear here a few minutes",
        "0|11|into a conversation.",
    ],
    // case 2: empty_no_id_disabled_default (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press F8 for a",
        "0|11|summary.",
    ],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press Ctrl+M for a",
        "0|11|summary.",
    ],
    // case 4: empty_with_id_enabled_default (width=20)
    &[
        "0|00|Key points appear",
        "0|11|here a few minutes",
        "0|11|into a conversation.",
    ],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press Ctrl+M for a",
        "0|11|summary.",
    ],
    // case 6: empty_no_id_review_drafting (width=20)
    &[
        "0|00|Key points appear",
        "0|11|here a few minutes",
        "0|11|into a conversation.",
        "0|00|",
        "0|00|Writing brief…",
    ],
    // case 7: empty_with_id_review_drafting (width=20)
    &["0|00|Writing brief…"],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[
        "0|00|09:15  S",
        "0|10|h",
        "0|10|o",
        "0|10|r",
        "0|10|t",
        "0|11|a",
        "0|10|u",
        "0|10|t",
        "0|10|o",
        "0|11|n",
        "0|10|o",
        "0|10|t",
        "0|10|e",
        "0|00|16:45 ★ L",
        "0|10|o",
        "0|10|n",
        "0|10|g",
        "0|11|p",
        "0|10|i",
        "0|10|n",
        "0|10|n",
        "0|10|e",
        "0|10|d",
        "0|11|k",
        "0|10|e",
        "0|10|y",
        "0|11|p",
        "0|10|o",
        "0|10|i",
        "0|10|n",
        "0|10|t",
        "0|11|t",
        "0|10|h",
        "0|10|a",
        "0|10|t",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|s",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|m",
        "0|10|u",
        "0|10|l",
        "0|10|t",
        "0|10|i",
        "0|10|p",
        "0|10|l",
        "0|10|e",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
        "0|00|23:05 Memo ",
    ],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[
        "0|00|09:15  Short",
        "0|11|auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinne",
        "0|10|d key",
        "0|11|point",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinned key",
        "0|11|point that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinne",
        "8|10|d key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|acros",
        "8|10|s",
        "8|11|multi",
        "8|10|ple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinned",
        "8|11|key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|across",
        "8|11|multipl",
        "8|10|e lines",
        "0|00|23:05 Memo ",
    ],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[
        "0|00|09:15  Short",
        "7|11|auto note",
        "0|00|16:45 ★ Long",
        "8|11|pinned",
        "8|11|key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|across",
        "8|11|multiple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[
        "0|00|09:15  Short auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "8|11|key point",
        "8|11|that wraps",
        "8|11|across",
        "8|11|multiple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공",
        "0|10|백",
        "0|10|없",
        "0|10|이",
        "0|10|길",
        "0|10|게",
        "0|10|이",
        "0|10|어",
        "0|10|지",
        "0|10|는",
        "0|10|한",
        "0|10|국",
        "0|10|어",
        "0|10|키",
        "0|10|포",
        "0|10|인",
        "0|10|트",
        "0|10|줄",
        "0|10|바",
        "0|10|꿈",
        "0|10|테",
        "0|10|스",
        "0|10|트",
        "0|00|08:05 Memo M",
        "0|10|e",
        "0|10|m",
        "0|10|o",
        "0|11|e",
        "0|10|n",
        "0|10|t",
        "0|10|r",
        "0|10|y",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|p",
        "0|10|i",
        "0|10|n",
        "0|10|g",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
        "0|11|a",
        "0|10|t",
        "0|11|b",
        "0|10|o",
        "0|10|u",
        "0|10|n",
        "0|10|d",
        "0|10|a",
        "0|10|r",
        "0|10|y",
        "0|11|w",
        "0|10|i",
        "0|10|d",
        "0|10|t",
        "0|10|h",
        "0|00|18:15  ",
        "0|10|L",
        "0|10|e",
        "0|10|a",
        "0|10|d",
        "0|10|i",
        "0|10|n",
        "0|10|g",
        "0|11|n",
        "0|10|e",
        "0|10|w",
        "0|10|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
    ],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이길게",
        "0|10|이어지는한국",
        "0|10|어키포인트줄",
        "0|10|바꿈테스트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping",
        "0|11|across lines",
        "0|11|at boundary",
        "0|11|width",
        "0|00|18:15  ",
        "7|10|Leadi",
        "7|10|ng",
        "7|11|newli",
        "7|10|ne",
    ],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백",
        "8|10|없이",
        "8|10|길게",
        "8|10|이어",
        "8|10|지는",
        "8|10|한국",
        "8|10|어키",
        "8|10|포인",
        "8|10|트줄",
        "8|10|바꿈",
        "8|10|테스",
        "8|10|트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping",
        "0|11|across lines",
        "0|11|at boundary",
        "0|11|width",
        "0|00|18:15  ",
        "7|10|Leadin",
        "7|10|g",
        "7|11|newlin",
        "7|10|e",
    ],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없",
        "8|10|이길게",
        "8|10|이어지",
        "8|10|는한국",
        "8|10|어키포",
        "8|10|인트줄",
        "8|10|바꿈테",
        "8|10|스트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping across",
        "0|11|lines at",
        "0|11|boundary width",
        "0|00|18:15  ",
        "7|10|Leading",
        "7|11|newline",
    ],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이",
        "8|10|길게이어",
        "8|10|지는한국",
        "8|10|어키포인",
        "8|10|트줄바꿈",
        "8|10|테스트",
        "0|00|08:05 Memo Memo",
        "11|11|entry",
        "11|11|wrapp",
        "11|10|ing",
        "11|11|acros",
        "11|10|s",
        "11|11|lines",
        "11|11|at",
        "11|11|bound",
        "11|10|ary",
        "11|11|width",
        "0|00|18:15  ",
        "7|10|Leading",
        "7|11|newline",
    ],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인",
        "8|10|트줄바꿈테스트",
        "0|00|08:05 Memo Memo entry wrapping across",
        "11|11|lines at boundary width",
        "0|00|18:15  ",
        "7|10|Leading newline",
    ],
    // case 25: keynotes_pending_delete_first (width=10)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinned key",
        "0|11|point that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 26: keynotes_pending_delete_first (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[
        "0|00|09:15  Short",
        "0|11|auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinne",
        "0|10|d key",
        "0|11|point",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinne",
        "8|10|d key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|acros",
        "8|10|s",
        "8|11|multi",
        "8|10|ple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 32: summary_generating_empty (width=20)
    &[
        "0|00|09:15  Release check",
        "0|00|16:45 ★ QA sign-off",
        "0|00|",
        "0|00|Writing summary…",
    ],
    // case 33: summary_generating_empty (width=40)
    &[
        "0|00|09:15  Release check",
        "0|00|16:45 ★ QA sign-off",
        "0|00|",
        "0|00|Writing summary…",
    ],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "0|00|01:45 Memo Track",
        "11|11|laten",
        "11|10|cy",
        "11|11|budge",
        "11|10|t",
        "0|00|",
        "0|00|Writing summary…",
        "0|00|",
        "0|00|Draft",
        "0|00|- First",
        "2|11|streaming",
        "2|11|point that",
        "2|11|wraps",
        "0|00|- Second item",
        "0|00|",
        "0|00|Writing brief…",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &[
        "0|00|01:45 Memo Track latency budget",
        "0|00|",
        "0|00|Writing summary…",
        "0|00|",
        "0|00|Draft",
        "0|00|- First streaming point that wraps",
        "0|00|- Second item",
        "0|00|",
        "0|00|Writing brief…",
    ],
    // case 36: summary_done_empty_review_merged (width=16)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze",
        "8|11|Thursday",
        "0|00|23:05 Memo Check",
        "11|11|logs",
        "0|00|",
        "0|00|Summary · 16:45",
        "0|00|",
        "0|00|Brief merged",
        "0|11|into",
        "0|11|RTT/Decisions",
    ],
    // case 37: summary_done_empty_review_merged (width=20)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze",
        "8|11|Thursday",
        "0|00|23:05 Memo Check",
        "11|11|logs",
        "0|00|",
        "0|00|Summary · 16:45",
        "0|00|",
        "0|00|Brief merged into",
        "0|11|RTT/Decisions",
    ],
    // case 38: summary_done_empty_review_merged (width=40)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze Thursday",
        "0|00|23:05 Memo Check logs",
        "0|00|",
        "0|00|Summary · 16:45",
        "0|00|",
        "0|00|Brief merged into RTT/Decisions",
    ],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "0|00|18:15  Keep",
        "0|11|buffer",
        "0|00|01:45 ★ 공백없이길",
        "0|10|게이어지는",
        "0|10|한국어키포",
        "0|10|인트",
        "0|00|",
        "0|00|Summary · 01:45",
        "0|00|",
        "0|00|Overview",
        "0|00|Two-day QA",
        "0|11|buffer",
        "0|11|agreed.",
        "0|00|",
        "0|00|- Move",
        "2|11|deploy",
        "2|11|to",
        "2|11|Thursday",
        "0|00|- Keep",
        "2|11|spend",
        "2|11|low",
        "0|00|",
        "0|00|Brief",
        "0|11|failed:",
        "0|11|Brief sync",
        "0|11|failed:",
        "0|11|Obsidian",
        "0|11|CLI",
        "0|11|returned",
        "0|11|exit code",
        "0|11|1.",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "0|00|18:15  Keep",
        "7|11|buffer",
        "0|00|01:45 ★ 공백없이",
        "8|10|길게이어",
        "8|10|지는한국",
        "8|10|어키포인",
        "8|10|트",
        "0|00|",
        "0|00|Summary · 01:45",
        "0|00|",
        "0|00|Overview",
        "0|00|Two-day QA",
        "0|11|buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to",
        "2|11|Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed:",
        "0|11|Brief sync",
        "0|11|failed: Obsidian",
        "0|11|CLI returned",
        "0|11|exit code 1.",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게",
        "8|10|이어지는한국",
        "8|10|어키포인트",
        "0|00|",
        "0|00|Summary · 01:45",
        "0|00|",
        "0|00|Overview",
        "0|00|Two-day QA buffer",
        "0|11|agreed.",
        "0|00|",
        "0|00|- Move deploy to",
        "2|11|Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief",
        "0|11|sync failed:",
        "0|11|Obsidian CLI",
        "0|11|returned exit code",
        "0|11|1.",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인",
        "8|10|트",
        "0|00|",
        "0|00|Summary · 01:45",
        "0|00|",
        "0|00|Overview",
        "0|00|Two-day QA buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief sync failed:",
        "0|11|Obsidian CLI returned exit code 1.",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인트",
        "0|00|",
        "0|00|Summary · 01:45",
        "0|00|",
        "0|00|Overview",
        "0|00|Two-day QA buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief sync failed: Obsidian CLI returned exit code 1.",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &[
        "0|00|09:15  Context",
        "7|11|item",
        "0|00|",
        "0|00|Summary request",
        "0|11|timed out",
        "0|11|waiting for the",
        "0|11|upstream model",
        "0|11|response.",
        "0|00|",
        "0|00|Brief failed:",
        "0|11|Review skipped",
        "0|11|after summary",
        "0|11|failure.",
    ],
    // case 45: summary_failed_long_review_failed (width=40)
    &[
        "0|00|09:15  Context item",
        "0|00|",
        "0|00|Summary request timed out waiting for",
        "0|11|the upstream model response.",
        "0|00|",
        "0|00|Brief failed: Review skipped after",
        "0|11|summary failure.",
    ],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &[
        "0|00|Summary · 16:45",
        "0|00|",
        "0|00|",
        "0|00|Brief merged into",
        "0|11|Notion",
    ],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &["0|00|Writing brief…"],
];

const EXPECTED_KEYNOTES_SCREEN: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[
        "ranges=",
        "-|Key points:m",
        "-|appear:m",
        "-|here a few:m",
        "-|minutes:m",
        "-|into a:m",
        "-|conversati:m",
        "-|on.:m",
    ],
    // case 1: empty_no_id_enabled_default (width=40)
    &[
        "ranges=",
        "-|Key points appear here a few minutes:m",
        "-|into a conversation.:m",
    ],
    // case 2: empty_no_id_disabled_default (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press F8 for a:m",
        "-|summary.:m",
    ],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press Ctrl+M for a:m",
        "-|summary.:m",
    ],
    // case 4: empty_with_id_enabled_default (width=20)
    &[
        "ranges=",
        "-|Key points appear:m",
        "-|here a few minutes:m",
        "-|into a conversation.:m",
    ],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[
        "ranges=",
        "-|Live notes are off.:m",
        "-|Press Ctrl+M for a:m",
        "-|summary.:m",
    ],
    // case 6: empty_no_id_review_drafting (width=20)
    &[
        "ranges=",
        "-|Key points appear:m",
        "-|here a few minutes:m",
        "-|into a conversation.:m",
    ],
    // case 7: empty_with_id_review_drafting (width=20)
    &["ranges="],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[
        "ranges=0..13,13..59,59..60",
        "0|09:15  :m|S:b",
        "0|h:b",
        "0|o:b",
        "0|r:b",
        "0|t:b",
        "0|a:b",
        "0|u:b",
        "0|t:b",
        "0|o:b",
        "0|n:b",
        "0|o:b",
        "0|t:b",
        "0|e:b",
        "1|16:45 :m|★ :b|L:b",
        "1|o:b",
        "1|n:b",
        "1|g:b",
        "1|p:b",
        "1|i:b",
        "1|n:b",
        "1|n:b",
        "1|e:b",
        "1|d:b",
        "1|k:b",
        "1|e:b",
        "1|y:b",
        "1|p:b",
        "1|o:b",
        "1|i:b",
        "1|n:b",
        "1|t:b",
        "1|t:b",
        "1|h:b",
        "1|a:b",
        "1|t:b",
        "1|w:b",
        "1|r:b",
        "1|a:b",
        "1|p:b",
        "1|s:b",
        "1|a:b",
        "1|c:b",
        "1|r:b",
        "1|o:b",
        "1|s:b",
        "1|s:b",
        "1|m:b",
        "1|u:b",
        "1|l:b",
        "1|t:b",
        "1|i:b",
        "1|p:b",
        "1|l:b",
        "1|e:b",
        "1|l:b",
        "1|i:b",
        "1|n:b",
        "1|e:b",
        "1|s:b",
        "2|23:05 Memo :m",
    ],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinne:b",
        "1|d key:b",
        "1|point:b",
        "1|that:b",
        "1|wraps:b",
        "1|acros:b",
        "1|s:b",
        "1|multi:b",
        "1|ple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[
        "ranges=0..2,2..9,9..10",
        "0|09:15  :m|Short auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinned key:b",
        "1|point that:b",
        "1|wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[
        "ranges=0..2,2..8,8..9",
        "0|09:15  :m|Short auto:b",
        "0|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|key point:b",
        "1|that wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[
        "ranges=0..3,3..9,9..10",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|key point:b",
        "1|that wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinne:b",
        "1|        :m|d key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|acros:b",
        "1|        :m|s:b",
        "1|        :m|multi:b",
        "1|        :m|ple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[
        "ranges=0..3,3..12,12..13",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinned:b",
        "1|        :m|key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|across:b",
        "1|        :m|multipl:b",
        "1|        :m|e lines:b",
        "2|23:05 Memo :m",
    ],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[
        "ranges=0..2,2..11,11..12",
        "0|09:15  :m|Short:b",
        "0|       :m|auto note:b",
        "1|16:45 :m|★ :b|Long:b",
        "1|        :m|pinned:b",
        "1|        :m|key:b",
        "1|        :m|point:b",
        "1|        :m|that:b",
        "1|        :m|wraps:b",
        "1|        :m|across:b",
        "1|        :m|multiple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[
        "ranges=0..2,2..8,8..9",
        "0|09:15  :m|Short auto:b",
        "0|       :m|note:b",
        "1|16:45 :m|★ :b|Long pinned:b",
        "1|        :m|key point:b",
        "1|        :m|that wraps:b",
        "1|        :m|across:b",
        "1|        :m|multiple:b",
        "1|        :m|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[
        "ranges=0..1,1..2,2..3",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[
        "ranges=0..1,1..24,24..67,67..82",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공:b",
        "1|백:b",
        "1|없:b",
        "1|이:b",
        "1|길:b",
        "1|게:b",
        "1|이:b",
        "1|어:b",
        "1|지:b",
        "1|는:b",
        "1|한:b",
        "1|국:b",
        "1|어:b",
        "1|키:b",
        "1|포:b",
        "1|인:b",
        "1|트:b",
        "1|줄:b",
        "1|바:b",
        "1|꿈:b",
        "1|테:b",
        "1|스:b",
        "1|트:b",
        "2|08:05 Memo :m|M:b",
        "2|e:b",
        "2|m:b",
        "2|o:b",
        "2|e:b",
        "2|n:b",
        "2|t:b",
        "2|r:b",
        "2|y:b",
        "2|w:b",
        "2|r:b",
        "2|a:b",
        "2|p:b",
        "2|p:b",
        "2|i:b",
        "2|n:b",
        "2|g:b",
        "2|a:b",
        "2|c:b",
        "2|r:b",
        "2|o:b",
        "2|s:b",
        "2|s:b",
        "2|l:b",
        "2|i:b",
        "2|n:b",
        "2|e:b",
        "2|s:b",
        "2|a:b",
        "2|t:b",
        "2|b:b",
        "2|o:b",
        "2|u:b",
        "2|n:b",
        "2|d:b",
        "2|a:b",
        "2|r:b",
        "2|y:b",
        "2|w:b",
        "2|i:b",
        "2|d:b",
        "2|t:b",
        "2|h:b",
        "3|18:15  :m|:b",
        "3|L:b",
        "3|e:b",
        "3|a:b",
        "3|d:b",
        "3|i:b",
        "3|n:b",
        "3|g:b",
        "3|n:b",
        "3|e:b",
        "3|w:b",
        "3|l:b",
        "3|i:b",
        "3|n:b",
        "3|e:b",
    ],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[
        "ranges=0..1,1..5,5..10,10..15",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이길게:b",
        "1|이어지는한국:b",
        "1|어키포인트줄:b",
        "1|바꿈테스트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping:b",
        "2|across lines:b",
        "2|at boundary:b",
        "2|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leadi:b",
        "3|       :m|ng:b",
        "3|       :m|newli:b",
        "3|       :m|ne:b",
    ],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[
        "ranges=0..1,1..13,13..18,18..23",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백:b",
        "1|        :m|없이:b",
        "1|        :m|길게:b",
        "1|        :m|이어:b",
        "1|        :m|지는:b",
        "1|        :m|한국:b",
        "1|        :m|어키:b",
        "1|        :m|포인:b",
        "1|        :m|트줄:b",
        "1|        :m|바꿈:b",
        "1|        :m|테스:b",
        "1|        :m|트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping:b",
        "2|across lines:b",
        "2|at boundary:b",
        "2|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leadin:b",
        "3|       :m|g:b",
        "3|       :m|newlin:b",
        "3|       :m|e:b",
    ],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[
        "ranges=0..1,1..9,9..13,13..16",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없:b",
        "1|        :m|이길게:b",
        "1|        :m|이어지:b",
        "1|        :m|는한국:b",
        "1|        :m|어키포:b",
        "1|        :m|인트줄:b",
        "1|        :m|바꿈테:b",
        "1|        :m|스트:b",
        "2|08:05 Memo :m|Memo entry:b",
        "2|wrapping across:b",
        "2|lines at:b",
        "2|boundary width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading:b",
        "3|       :m|newline:b",
    ],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[
        "ranges=0..1,1..7,7..18,18..21",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이:b",
        "1|        :m|길게이어:b",
        "1|        :m|지는한국:b",
        "1|        :m|어키포인:b",
        "1|        :m|트줄바꿈:b",
        "1|        :m|테스트:b",
        "2|08:05 Memo :m|Memo:b",
        "2|           :m|entry:b",
        "2|           :m|wrapp:b",
        "2|           :m|ing:b",
        "2|           :m|acros:b",
        "2|           :m|s:b",
        "2|           :m|lines:b",
        "2|           :m|at:b",
        "2|           :m|bound:b",
        "2|           :m|ary:b",
        "2|           :m|width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading:b",
        "3|       :m|newline:b",
    ],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[
        "ranges=0..1,1..3,3..5,5..7",
        "0|18:15  :m",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인:b",
        "1|        :m|트줄바꿈테스트:b",
        "2|08:05 Memo :m|Memo entry wrapping across:b",
        "2|           :m|lines at boundary width:b",
        "3|18:15  :m|:b",
        "3|       :m|Leading newline:b",
    ],
    // case 25: keynotes_pending_delete_first (width=10)
    &[
        "ranges=0..2,2..9,9..10",
        "0|Delete? En:d",
        "0|note:m",
        "1|16:45 :m|★ :b|Long:b",
        "1|pinned key:b",
        "1|point that:b",
        "1|wraps:b",
        "1|across:b",
        "1|multiple:b",
        "1|lines:b",
        "2|23:05 Memo :m",
    ],
    // case 26: keynotes_pending_delete_first (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|Delete? Enter / Esc:d",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|23:05 Memo :m",
    ],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|auto:b",
        "0|note:b",
        "1|Delet:d",
        "1|pinne:m",
        "1|d key:m",
        "1|point:m",
        "1|that:m",
        "1|wraps:m",
        "1|acros:m",
        "1|s:m",
        "1|multi:m",
        "1|ple:m",
        "1|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[
        "ranges=0..3,3..9,9..10",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|Delete? Ente:d",
        "1|key point:m",
        "1|that wraps:m",
        "1|across:m",
        "1|multiple:m",
        "1|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[
        "ranges=0..3,3..14,14..15",
        "0|09:15  :m|Short:b",
        "0|       :m|auto:b",
        "0|       :m|note:b",
        "1|Delete? Enter:d",
        "1|        :m|pinne:m",
        "1|        :m|d key:m",
        "1|        :m|point:m",
        "1|        :m|that:m",
        "1|        :m|wraps:m",
        "1|        :m|acros:m",
        "1|        :m|s:m",
        "1|        :m|multi:m",
        "1|        :m|ple:m",
        "1|        :m|lines:m",
        "2|23:05 Memo :m",
    ],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|Delete? Enter / Esc:d",
        "1|        :m|across multiple lines:m",
        "2|23:05 Memo :m",
    ],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[
        "ranges=0..1,1..3,3..4",
        "0|09:15  :m|Short auto note:b",
        "1|16:45 :m|★ :b|Long pinned key point that wraps:b",
        "1|        :m|across multiple lines:b",
        "2|Delete? Enter / Esc:d",
    ],
    // case 32: summary_generating_empty (width=20)
    &[
        "ranges=0..1,1..2",
        "0|09:15  :m|Release check:b",
        "1|16:45 :m|★ :b|QA sign-off:b",
    ],
    // case 33: summary_generating_empty (width=40)
    &[
        "ranges=0..1,1..2",
        "0|09:15  :m|Release check:b",
        "1|16:45 :m|★ :b|QA sign-off:b",
    ],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "ranges=0..5",
        "0|01:45 Memo :m|Track:b",
        "0|           :m|laten:b",
        "0|           :m|cy:b",
        "0|           :m|budge:b",
        "0|           :m|t:b",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &["ranges=0..1", "0|01:45 Memo :m|Track latency budget:b"],
    // case 36: summary_done_empty_review_merged (width=16)
    &[
        "ranges=0..1,1..3,3..5",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze:b",
        "1|        :m|Thursday:b",
        "2|23:05 Memo :m|Check:b",
        "2|           :m|logs:b",
    ],
    // case 37: summary_done_empty_review_merged (width=20)
    &[
        "ranges=0..1,1..3,3..5",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze:b",
        "1|        :m|Thursday:b",
        "2|23:05 Memo :m|Check:b",
        "2|           :m|logs:b",
    ],
    // case 38: summary_done_empty_review_merged (width=40)
    &[
        "ranges=0..1,1..2,2..3",
        "0|09:15  :m|Ship v0.5:b",
        "1|16:45 :m|★ :b|Freeze Thursday:b",
        "2|23:05 Memo :m|Check logs:b",
    ],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "ranges=0..2,2..6",
        "0|18:15  :m|Keep:b",
        "0|buffer:b",
        "1|01:45 :m|★ :b|공백없이길:b",
        "1|게이어지는:b",
        "1|한국어키포:b",
        "1|인트:b",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "ranges=0..2,2..7",
        "0|18:15  :m|Keep:b",
        "0|       :m|buffer:b",
        "1|01:45 :m|★ :b|공백없이:b",
        "1|        :m|길게이어:b",
        "1|        :m|지는한국:b",
        "1|        :m|어키포인:b",
        "1|        :m|트:b",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "ranges=0..1,1..4",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게:b",
        "1|        :m|이어지는한국:b",
        "1|        :m|어키포인트:b",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "ranges=0..1,1..3",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인:b",
        "1|        :m|트:b",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "ranges=0..1,1..2",
        "0|18:15  :m|Keep buffer:b",
        "1|01:45 :m|★ :b|공백없이길게이어지는한국어키포인트:b",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &["ranges=0..2", "0|09:15  :m|Context:b", "0|       :m|item:b"],
    // case 45: summary_failed_long_review_failed (width=40)
    &["ranges=0..1", "0|09:15  :m|Context item:b"],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &["ranges="],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &["ranges="],
];

const EXPECTED_KEYNOTES_SELECTABLE: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[
        "0|00|Key points",
        "0|11|appear",
        "0|11|here a few",
        "0|11|minutes",
        "0|11|into a",
        "0|11|conversati",
        "0|10|on.",
    ],
    // case 1: empty_no_id_enabled_default (width=40)
    &[
        "0|00|Key points appear here a few minutes",
        "0|11|into a conversation.",
    ],
    // case 2: empty_no_id_disabled_default (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press F8 for a",
        "0|11|summary.",
    ],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press Ctrl+M for a",
        "0|11|summary.",
    ],
    // case 4: empty_with_id_enabled_default (width=20)
    &[
        "0|00|Key points appear",
        "0|11|here a few minutes",
        "0|11|into a conversation.",
    ],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[
        "0|00|Live notes are off.",
        "0|11|Press Ctrl+M for a",
        "0|11|summary.",
    ],
    // case 6: empty_no_id_review_drafting (width=20)
    &[
        "0|00|Key points appear",
        "0|11|here a few minutes",
        "0|11|into a conversation.",
    ],
    // case 7: empty_with_id_review_drafting (width=20)
    &[],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[
        "0|00|09:15  S",
        "0|10|h",
        "0|10|o",
        "0|10|r",
        "0|10|t",
        "0|11|a",
        "0|10|u",
        "0|10|t",
        "0|10|o",
        "0|11|n",
        "0|10|o",
        "0|10|t",
        "0|10|e",
        "0|00|16:45 ★ L",
        "0|10|o",
        "0|10|n",
        "0|10|g",
        "0|11|p",
        "0|10|i",
        "0|10|n",
        "0|10|n",
        "0|10|e",
        "0|10|d",
        "0|11|k",
        "0|10|e",
        "0|10|y",
        "0|11|p",
        "0|10|o",
        "0|10|i",
        "0|10|n",
        "0|10|t",
        "0|11|t",
        "0|10|h",
        "0|10|a",
        "0|10|t",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|s",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|m",
        "0|10|u",
        "0|10|l",
        "0|10|t",
        "0|10|i",
        "0|10|p",
        "0|10|l",
        "0|10|e",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
        "0|00|23:05 Memo ",
    ],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[
        "0|00|09:15  Short",
        "0|11|auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinne",
        "0|10|d key",
        "0|11|point",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinned key",
        "0|11|point that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinne",
        "8|10|d key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|acros",
        "8|10|s",
        "8|11|multi",
        "8|10|ple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinned",
        "8|11|key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|across",
        "8|11|multipl",
        "8|10|e lines",
        "0|00|23:05 Memo ",
    ],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[
        "0|00|09:15  Short",
        "7|11|auto note",
        "0|00|16:45 ★ Long",
        "8|11|pinned",
        "8|11|key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|across",
        "8|11|multiple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[
        "0|00|09:15  Short auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "8|11|key point",
        "8|11|that wraps",
        "8|11|across",
        "8|11|multiple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공",
        "0|10|백",
        "0|10|없",
        "0|10|이",
        "0|10|길",
        "0|10|게",
        "0|10|이",
        "0|10|어",
        "0|10|지",
        "0|10|는",
        "0|10|한",
        "0|10|국",
        "0|10|어",
        "0|10|키",
        "0|10|포",
        "0|10|인",
        "0|10|트",
        "0|10|줄",
        "0|10|바",
        "0|10|꿈",
        "0|10|테",
        "0|10|스",
        "0|10|트",
        "0|00|08:05 Memo M",
        "0|10|e",
        "0|10|m",
        "0|10|o",
        "0|11|e",
        "0|10|n",
        "0|10|t",
        "0|10|r",
        "0|10|y",
        "0|11|w",
        "0|10|r",
        "0|10|a",
        "0|10|p",
        "0|10|p",
        "0|10|i",
        "0|10|n",
        "0|10|g",
        "0|11|a",
        "0|10|c",
        "0|10|r",
        "0|10|o",
        "0|10|s",
        "0|10|s",
        "0|11|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
        "0|10|s",
        "0|11|a",
        "0|10|t",
        "0|11|b",
        "0|10|o",
        "0|10|u",
        "0|10|n",
        "0|10|d",
        "0|10|a",
        "0|10|r",
        "0|10|y",
        "0|11|w",
        "0|10|i",
        "0|10|d",
        "0|10|t",
        "0|10|h",
        "0|00|18:15  ",
        "0|10|L",
        "0|10|e",
        "0|10|a",
        "0|10|d",
        "0|10|i",
        "0|10|n",
        "0|10|g",
        "0|11|n",
        "0|10|e",
        "0|10|w",
        "0|10|l",
        "0|10|i",
        "0|10|n",
        "0|10|e",
    ],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이길게",
        "0|10|이어지는한국",
        "0|10|어키포인트줄",
        "0|10|바꿈테스트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping",
        "0|11|across lines",
        "0|11|at boundary",
        "0|11|width",
        "0|00|18:15  ",
        "7|10|Leadi",
        "7|10|ng",
        "7|11|newli",
        "7|10|ne",
    ],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백",
        "8|10|없이",
        "8|10|길게",
        "8|10|이어",
        "8|10|지는",
        "8|10|한국",
        "8|10|어키",
        "8|10|포인",
        "8|10|트줄",
        "8|10|바꿈",
        "8|10|테스",
        "8|10|트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping",
        "0|11|across lines",
        "0|11|at boundary",
        "0|11|width",
        "0|00|18:15  ",
        "7|10|Leadin",
        "7|10|g",
        "7|11|newlin",
        "7|10|e",
    ],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없",
        "8|10|이길게",
        "8|10|이어지",
        "8|10|는한국",
        "8|10|어키포",
        "8|10|인트줄",
        "8|10|바꿈테",
        "8|10|스트",
        "0|00|08:05 Memo Memo entry",
        "0|11|wrapping across",
        "0|11|lines at",
        "0|11|boundary width",
        "0|00|18:15  ",
        "7|10|Leading",
        "7|11|newline",
    ],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이",
        "8|10|길게이어",
        "8|10|지는한국",
        "8|10|어키포인",
        "8|10|트줄바꿈",
        "8|10|테스트",
        "0|00|08:05 Memo Memo",
        "11|11|entry",
        "11|11|wrapp",
        "11|10|ing",
        "11|11|acros",
        "11|10|s",
        "11|11|lines",
        "11|11|at",
        "11|11|bound",
        "11|10|ary",
        "11|11|width",
        "0|00|18:15  ",
        "7|10|Leading",
        "7|11|newline",
    ],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[
        "0|00|18:15  ",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인",
        "8|10|트줄바꿈테스트",
        "0|00|08:05 Memo Memo entry wrapping across",
        "11|11|lines at boundary width",
        "0|00|18:15  ",
        "7|10|Leading newline",
    ],
    // case 25: keynotes_pending_delete_first (width=10)
    &[
        "0|00|09:15  Short auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinned key",
        "0|11|point that",
        "0|11|wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 26: keynotes_pending_delete_first (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[
        "0|00|09:15  Short",
        "0|11|auto",
        "0|11|note",
        "0|00|16:45 ★ Long",
        "0|11|pinne",
        "0|10|d key",
        "0|11|point",
        "0|11|that",
        "0|11|wraps",
        "0|11|acros",
        "0|10|s",
        "0|11|multi",
        "0|10|ple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long pinned",
        "0|11|key point",
        "0|11|that wraps",
        "0|11|across",
        "0|11|multiple",
        "0|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[
        "0|00|09:15  Short",
        "7|11|auto",
        "7|11|note",
        "0|00|16:45 ★ Long",
        "8|11|pinne",
        "8|10|d key",
        "8|11|point",
        "8|11|that",
        "8|11|wraps",
        "8|11|acros",
        "8|10|s",
        "8|11|multi",
        "8|10|ple",
        "8|11|lines",
        "0|00|23:05 Memo ",
    ],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[
        "0|00|09:15  Short auto note",
        "0|00|16:45 ★ Long pinned key point that wraps",
        "8|11|across multiple lines",
        "0|00|23:05 Memo ",
    ],
    // case 32: summary_generating_empty (width=20)
    &["0|00|09:15  Release check", "0|00|16:45 ★ QA sign-off"],
    // case 33: summary_generating_empty (width=40)
    &["0|00|09:15  Release check", "0|00|16:45 ★ QA sign-off"],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "0|00|01:45 Memo Track",
        "11|11|laten",
        "11|10|cy",
        "11|11|budge",
        "11|10|t",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &["0|00|01:45 Memo Track latency budget"],
    // case 36: summary_done_empty_review_merged (width=16)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze",
        "8|11|Thursday",
        "0|00|23:05 Memo Check",
        "11|11|logs",
    ],
    // case 37: summary_done_empty_review_merged (width=20)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze",
        "8|11|Thursday",
        "0|00|23:05 Memo Check",
        "11|11|logs",
    ],
    // case 38: summary_done_empty_review_merged (width=40)
    &[
        "0|00|09:15  Ship v0.5",
        "0|00|16:45 ★ Freeze Thursday",
        "0|00|23:05 Memo Check logs",
    ],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "0|00|18:15  Keep",
        "0|11|buffer",
        "0|00|01:45 ★ 공백없이길",
        "0|10|게이어지는",
        "0|10|한국어키포",
        "0|10|인트",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "0|00|18:15  Keep",
        "7|11|buffer",
        "0|00|01:45 ★ 공백없이",
        "8|10|길게이어",
        "8|10|지는한국",
        "8|10|어키포인",
        "8|10|트",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게",
        "8|10|이어지는한국",
        "8|10|어키포인트",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인",
        "8|10|트",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "0|00|18:15  Keep buffer",
        "0|00|01:45 ★ 공백없이길게이어지는한국어키포인트",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &["0|00|09:15  Context", "7|11|item"],
    // case 45: summary_failed_long_review_failed (width=40)
    &["0|00|09:15  Context item"],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &[],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &[],
];

const EXPECTED_SUMMARY_SCREEN: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[],
    // case 1: empty_no_id_enabled_default (width=40)
    &[],
    // case 2: empty_no_id_disabled_default (width=20)
    &[],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[],
    // case 4: empty_with_id_enabled_default (width=20)
    &[],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[],
    // case 6: empty_no_id_review_drafting (width=20)
    &["-|Writing brief…:m"],
    // case 7: empty_with_id_review_drafting (width=20)
    &["-|Writing brief…:m"],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[],
    // case 25: keynotes_pending_delete_first (width=10)
    &[],
    // case 26: keynotes_pending_delete_first (width=40)
    &[],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[],
    // case 32: summary_generating_empty (width=20)
    &[],
    // case 33: summary_generating_empty (width=40)
    &[],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "-|Draft:B",
        "-|- First:b",
        "-|  streaming:b",
        "-|  point that:b",
        "-|  wraps:b",
        "-|- Second item:b",
        "-|",
        "-|Writing brief…:m",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &[
        "-|Draft:B",
        "-|- First streaming point that wraps:b",
        "-|- Second item:b",
        "-|",
        "-|Writing brief…:m",
    ],
    // case 36: summary_done_empty_review_merged (width=16)
    &["-|Brief merged:m", "-|into:m", "-|RTT/Decisions:m"],
    // case 37: summary_done_empty_review_merged (width=20)
    &["-|Brief merged into:m", "-|RTT/Decisions:m"],
    // case 38: summary_done_empty_review_merged (width=40)
    &["-|Brief merged into RTT/Decisions:m"],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "-|Overview:B",
        "-|Two-day QA:b",
        "-|buffer:b",
        "-|agreed.:b",
        "-|",
        "-|- Move:b",
        "-|  deploy:b",
        "-|  to:b",
        "-|  Thursday:b",
        "-|- Keep:b",
        "-|  spend:b",
        "-|  low:b",
        "-|",
        "-|Brief:d",
        "-|failed::d",
        "-|Brief sync:d",
        "-|failed::d",
        "-|Obsidian:d",
        "-|CLI:d",
        "-|returned:d",
        "-|exit code:d",
        "-|1.:d",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "-|Overview:B",
        "-|Two-day QA:b",
        "-|buffer agreed.:b",
        "-|",
        "-|- Move deploy to:b",
        "-|  Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed::d",
        "-|Brief sync:d",
        "-|failed: Obsidian:d",
        "-|CLI returned:d",
        "-|exit code 1.:d",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "-|Overview:B",
        "-|Two-day QA buffer:b",
        "-|agreed.:b",
        "-|",
        "-|- Move deploy to:b",
        "-|  Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief:d",
        "-|sync failed::d",
        "-|Obsidian CLI:d",
        "-|returned exit code:d",
        "-|1.:d",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "-|Overview:B",
        "-|Two-day QA buffer agreed.:b",
        "-|",
        "-|- Move deploy to Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief sync failed::d",
        "-|Obsidian CLI returned exit code 1.:d",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "-|Overview:B",
        "-|Two-day QA buffer agreed.:b",
        "-|",
        "-|- Move deploy to Thursday:b",
        "-|- Keep spend low:b",
        "-|",
        "-|Brief failed: Brief sync failed: Obsidian CLI returned exit code 1.:d",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &[
        "-|Summary request:d",
        "-|timed out:d",
        "-|waiting for the:d",
        "-|upstream model:d",
        "-|response.:d",
        "-|",
        "-|Brief failed::d",
        "-|Review skipped:d",
        "-|after summary:d",
        "-|failure.:d",
    ],
    // case 45: summary_failed_long_review_failed (width=40)
    &[
        "-|Summary request timed out waiting for:d",
        "-|the upstream model response.:d",
        "-|",
        "-|Brief failed: Review skipped after:d",
        "-|summary failure.:d",
    ],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &["-|Brief merged into:m", "-|Notion:m"],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &["-|Writing brief…:m"],
];

const EXPECTED_SUMMARY_SELECTABLE: &[&[&str]] = &[
    // case 0: empty_no_id_enabled_default (width=10)
    &[],
    // case 1: empty_no_id_enabled_default (width=40)
    &[],
    // case 2: empty_no_id_disabled_default (width=20)
    &[],
    // case 3: empty_no_id_disabled_custom_key (width=20)
    &[],
    // case 4: empty_with_id_enabled_default (width=20)
    &[],
    // case 5: empty_with_id_disabled_custom_key (width=20)
    &[],
    // case 6: empty_no_id_review_drafting (width=20)
    &["0|00|Writing brief…"],
    // case 7: empty_with_id_review_drafting (width=20)
    &["0|00|Writing brief…"],
    // case 8: keynotes_all_kinds_utc (width=1)
    &[],
    // case 9: keynotes_all_kinds_utc (width=5)
    &[],
    // case 10: keynotes_all_kinds_utc (width=10)
    &[],
    // case 11: keynotes_all_kinds_utc (width=11)
    &[],
    // case 12: keynotes_all_kinds_utc (width=12)
    &[],
    // case 13: keynotes_all_kinds_utc (width=13)
    &[],
    // case 14: keynotes_all_kinds_utc (width=15)
    &[],
    // case 15: keynotes_all_kinds_utc (width=16)
    &[],
    // case 16: keynotes_all_kinds_utc (width=20)
    &[],
    // case 17: keynotes_all_kinds_utc (width=40)
    &[],
    // case 18: keynotes_all_kinds_utc (width=80)
    &[],
    // case 19: keynotes_korean_and_edges_kst (width=1)
    &[],
    // case 20: keynotes_korean_and_edges_kst (width=12)
    &[],
    // case 21: keynotes_korean_and_edges_kst (width=13)
    &[],
    // case 22: keynotes_korean_and_edges_kst (width=15)
    &[],
    // case 23: keynotes_korean_and_edges_kst (width=16)
    &[],
    // case 24: keynotes_korean_and_edges_kst (width=40)
    &[],
    // case 25: keynotes_pending_delete_first (width=10)
    &[],
    // case 26: keynotes_pending_delete_first (width=40)
    &[],
    // case 27: keynotes_pending_delete_wrapping (width=5)
    &[],
    // case 28: keynotes_pending_delete_wrapping (width=12)
    &[],
    // case 29: keynotes_pending_delete_wrapping (width=13)
    &[],
    // case 30: keynotes_pending_delete_wrapping (width=40)
    &[],
    // case 31: keynotes_pending_delete_empty (width=40)
    &[],
    // case 32: summary_generating_empty (width=20)
    &[],
    // case 33: summary_generating_empty (width=40)
    &[],
    // case 34: summary_generating_markdown_review_drafting (width=16)
    &[
        "0|00|Draft",
        "0|00|- First",
        "2|11|streaming",
        "2|11|point that",
        "2|11|wraps",
        "0|00|- Second item",
        "0|00|",
        "0|00|Writing brief…",
    ],
    // case 35: summary_generating_markdown_review_drafting (width=40)
    &[
        "0|00|Draft",
        "0|00|- First streaming point that wraps",
        "0|00|- Second item",
        "0|00|",
        "0|00|Writing brief…",
    ],
    // case 36: summary_done_empty_review_merged (width=16)
    &["0|00|Brief merged", "0|11|into", "0|11|RTT/Decisions"],
    // case 37: summary_done_empty_review_merged (width=20)
    &["0|00|Brief merged into", "0|11|RTT/Decisions"],
    // case 38: summary_done_empty_review_merged (width=40)
    &["0|00|Brief merged into RTT/Decisions"],
    // case 39: summary_done_markdown_review_failed_kst (width=10)
    &[
        "0|00|Overview",
        "0|00|Two-day QA",
        "0|11|buffer",
        "0|11|agreed.",
        "0|00|",
        "0|00|- Move",
        "2|11|deploy",
        "2|11|to",
        "2|11|Thursday",
        "0|00|- Keep",
        "2|11|spend",
        "2|11|low",
        "0|00|",
        "0|00|Brief",
        "0|11|failed:",
        "0|11|Brief sync",
        "0|11|failed:",
        "0|11|Obsidian",
        "0|11|CLI",
        "0|11|returned",
        "0|11|exit code",
        "0|11|1.",
    ],
    // case 40: summary_done_markdown_review_failed_kst (width=16)
    &[
        "0|00|Overview",
        "0|00|Two-day QA",
        "0|11|buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to",
        "2|11|Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed:",
        "0|11|Brief sync",
        "0|11|failed: Obsidian",
        "0|11|CLI returned",
        "0|11|exit code 1.",
    ],
    // case 41: summary_done_markdown_review_failed_kst (width=20)
    &[
        "0|00|Overview",
        "0|00|Two-day QA buffer",
        "0|11|agreed.",
        "0|00|",
        "0|00|- Move deploy to",
        "2|11|Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief",
        "0|11|sync failed:",
        "0|11|Obsidian CLI",
        "0|11|returned exit code",
        "0|11|1.",
    ],
    // case 42: summary_done_markdown_review_failed_kst (width=40)
    &[
        "0|00|Overview",
        "0|00|Two-day QA buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief sync failed:",
        "0|11|Obsidian CLI returned exit code 1.",
    ],
    // case 43: summary_done_markdown_review_failed_kst (width=80)
    &[
        "0|00|Overview",
        "0|00|Two-day QA buffer agreed.",
        "0|00|",
        "0|00|- Move deploy to Thursday",
        "0|00|- Keep spend low",
        "0|00|",
        "0|00|Brief failed: Brief sync failed: Obsidian CLI returned exit code 1.",
    ],
    // case 44: summary_failed_long_review_failed (width=15)
    &[
        "0|00|Summary request",
        "0|11|timed out",
        "0|11|waiting for the",
        "0|11|upstream model",
        "0|11|response.",
        "0|00|",
        "0|00|Brief failed:",
        "0|11|Review skipped",
        "0|11|after summary",
        "0|11|failure.",
    ],
    // case 45: summary_failed_long_review_failed (width=40)
    &[
        "0|00|Summary request timed out waiting for",
        "0|11|the upstream model response.",
        "0|00|",
        "0|00|Brief failed: Review skipped after",
        "0|11|summary failure.",
    ],
    // case 46: summary_done_empty_heading_review_merged (width=20)
    &["0|00|Brief merged into", "0|11|Notion"],
    // case 47: summary_failed_empty_review_drafting (width=20)
    &["0|00|Writing brief…"],
];

// hangul-ok-end

fn viewport_for_width(width: usize) -> PaneViewport {
    PaneViewport {
        area: Rect::new(0, 0, width as u16, 1),
        y_base: 0,
        scroll_top: 0,
        visible_lines: 1,
    }
}

fn style_code(style: Style, theme: Theme) -> char {
    if style == theme.muted() {
        'm'
    } else if style == theme.body() {
        'b'
    } else if style == theme.primary_bold() {
        'B'
    } else if style == theme.danger() {
        'd'
    } else if style == theme.rule() {
        'r'
    } else {
        panic!("unexpected screen span style {style:?} for theme {theme:?}");
    }
}

fn dump_screen_line(spans: &StyledSpanLine, item: Option<usize>, theme: Theme) -> String {
    let mut out = match item {
        Some(idx) => idx.to_string(),
        None => "-".to_string(),
    };
    out.push('|');
    for (idx, (text, style)) in spans.iter().enumerate() {
        if idx > 0 {
            out.push('|');
        }
        let code = style_code(*style, theme);
        out.push_str(text);
        out.push(':');
        out.push(code);
    }
    out
}

fn dump_ranges(ranges: &[(usize, usize)]) -> String {
    let parts: Vec<String> = ranges.iter().map(|(s, e)| format!("{s}..{e}")).collect();
    format!("ranges={}", parts.join(","))
}

fn dump_screen_with_items(
    lines: &[(StyledSpanLine, Option<usize>)],
    ranges: &[(usize, usize)],
    theme: Theme,
) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len() + 1);
    out.push(dump_ranges(ranges));
    for (spans, item) in lines {
        out.push(dump_screen_line(spans, *item, theme));
    }
    out
}

fn dump_summary_screen(lines: &[StyledSpanLine], theme: Theme) -> Vec<String> {
    lines
        .iter()
        .map(|spans| dump_screen_line(spans, None, theme))
        .collect()
}

fn dump_selectable(lines: &SelectableLines) -> Vec<String> {
    lines
        .as_slice()
        .iter()
        .map(|line| {
            assert!(
                line.copyable,
                "expected notes selectable line to be copyable: {line:?}"
            );
            assert_eq!(
                line.timestamp, None,
                "expected notes selectable line timestamp to be None: {line:?}"
            );
            assert_eq!(
                line.row_index, None,
                "expected notes selectable line row_index to be None: {line:?}"
            );
            format!(
                "{}|{}{}|{}",
                line.x_offset,
                u8::from(line.continued),
                u8::from(line.join_with_space),
                line.text
            )
        })
        .collect()
}

struct NotesPairOutput {
    screen: Vec<(StyledSpanLine, Option<usize>)>,
    ranges: Vec<(usize, usize)>,
    sel: SelectableLines,
}

fn run_single_pair(sc: &NotesScenario, width: usize, theme: Theme) -> NotesPairOutput {
    let mut ranges = Vec::new();
    let mut screen = build_notes_keynotes_lines(
        &KeynotesBuildCtx {
            notes: &sc.notes,
            notes_enabled: sc.notes_enabled,
            summary_key: sc.summary_key,
            local_offset: sc.local_offset,
            width,
            theme,
            pending_delete: sc.pending_delete,
        },
        &mut ranges,
    );
    append_notes_summary_and_review(&mut screen, &sc.notes, sc.local_offset, width, theme);

    let mut cache = PaneSelectionCache::default();
    sync_notes_selectable_lines(
        &mut cache,
        &sc.notes,
        sc.notes_enabled,
        sc.summary_key,
        sc.local_offset,
        viewport_for_width(width),
    );
    NotesPairOutput {
        screen,
        ranges,
        sel: cache.lines,
    }
}

fn run_keynotes_pair(sc: &NotesScenario, width: usize, theme: Theme) -> NotesPairOutput {
    let mut ranges = Vec::new();
    let screen = build_notes_keynotes_lines(
        &KeynotesBuildCtx {
            notes: &sc.notes,
            notes_enabled: sc.notes_enabled,
            summary_key: sc.summary_key,
            local_offset: sc.local_offset,
            width,
            theme,
            pending_delete: sc.pending_delete,
        },
        &mut ranges,
    );

    let mut cache = PaneSelectionCache::default();
    sync_notes_keynotes_selectable_lines(
        &mut cache,
        &sc.notes,
        sc.notes_enabled,
        sc.summary_key,
        sc.local_offset,
        viewport_for_width(width),
    );
    NotesPairOutput {
        screen,
        ranges,
        sel: cache.lines,
    }
}

fn run_summary_pair(
    sc: &NotesScenario,
    width: usize,
    theme: Theme,
) -> (Vec<StyledSpanLine>, SelectableLines) {
    let screen = build_summary_body_lines(&sc.notes, width, theme);
    let mut cache = PaneSelectionCache::default();
    sync_summary_selectable_lines(&mut cache, &sc.notes, viewport_for_width(width));
    (screen, cache.lines)
}

fn assert_invariants_for_pair(
    pair_name: &str,
    sc: &NotesScenario,
    width: usize,
    theme: Theme,
    out: &NotesPairOutput,
    allow_summary_divider: bool,
) {
    assert_eq!(
        out.screen.len(),
        out.sel.len(),
        "I-1 line count mismatch on {pair_name} scenario={} width={width} theme={theme:?}",
        sc.name
    );

    let del_first_line = sc
        .pending_delete
        .and_then(|del_idx| out.ranges.get(del_idx).map(|(start, _)| *start));

    for (line_idx, ((spans, item), sline)) in
        out.screen.iter().zip(out.sel.as_slice().iter()).enumerate()
    {
        assert!(sline.copyable);
        assert_eq!(sline.timestamp, None);
        assert_eq!(sline.row_index, None);

        let screen_text: String = spans.iter().map(|(t, _)| t.as_str()).collect();
        let expected_text = format!("{}{}", " ".repeat(sline.x_offset), sline.text);

        if del_first_line == Some(line_idx) && *item == sc.pending_delete {
            assert_eq!(
                screen_text,
                truncate_to_width(NOTE_DELETE_CONFIRM_TEXT, width),
                "I-2 pending_delete confirm mismatch on {pair_name} scenario={} width={width} theme={theme:?} line={line_idx}",
                sc.name
            );
            continue;
        }

        if allow_summary_divider
            && item.is_none()
            && matches!(sc.notes.summary, SummaryState::Done { .. })
            && sline.text.starts_with("Summary · ")
            && sline.x_offset == 0
        {
            let label_w = display_width(&sline.text);
            let expected_divider = if label_w.saturating_add(2) < width {
                let rule_w = width.saturating_sub(label_w.saturating_add(1));
                format!("{} {}", sline.text, "─".repeat(rule_w))
            } else {
                sline.text.clone()
            };
            assert_eq!(
                screen_text, expected_divider,
                "I-2 summary divider mismatch on {pair_name} scenario={} width={width} theme={theme:?} line={line_idx}",
                sc.name
            );
            continue;
        }

        assert_eq!(
            screen_text, expected_text,
            "I-2 text mismatch on {pair_name} scenario={} width={width} theme={theme:?} line={line_idx}",
            sc.name
        );
    }
}

#[test]
fn invariant_i1_i2_all_cases_all_themes() {
    let all = scenarios();
    for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
        for sc in &all {
            for &width in ALL_WIDTHS {
                let single = run_single_pair(sc, width, theme);
                assert_invariants_for_pair("single", sc, width, theme, &single, true);

                let keynotes = run_keynotes_pair(sc, width, theme);
                assert_eq!(keynotes.ranges, single.ranges);
                assert_invariants_for_pair("keynotes", sc, width, theme, &keynotes, false);

                let (m_screen, m_sel) = run_summary_pair(sc, width, theme);
                let summary = NotesPairOutput {
                    screen: m_screen.into_iter().map(|s| (s, None)).collect(),
                    ranges: Vec::new(),
                    sel: m_sel,
                };
                assert_invariants_for_pair("summary", sc, width, theme, &summary, false);
            }
        }
    }
}

#[test]
fn golden_single_notes_matches_expected() {
    let all = scenarios();
    let theme = Theme::Dark;
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_SINGLE_SCREEN.len());
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_SINGLE_SELECTABLE.len());
    for (idx, (&(sc_idx, width), (&exp_screen, &exp_sel))) in GOLDEN_CASES
        .iter()
        .zip(
            EXPECTED_SINGLE_SCREEN
                .iter()
                .zip(EXPECTED_SINGLE_SELECTABLE.iter()),
        )
        .enumerate()
    {
        let sc = &all[sc_idx];
        let out = run_single_pair(sc, width, theme);
        let actual_screen = dump_screen_with_items(&out.screen, &out.ranges, theme);
        assert_eq!(
            actual_screen, exp_screen,
            "single screen mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
        let actual_sel = dump_selectable(&out.sel);
        assert_eq!(
            actual_sel, exp_sel,
            "single selectable mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
    }
}

#[test]
fn golden_split_keynotes_matches_expected() {
    let all = scenarios();
    let theme = Theme::Dark;
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_KEYNOTES_SCREEN.len());
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_KEYNOTES_SELECTABLE.len());
    for (idx, (&(sc_idx, width), (&exp_screen, &exp_sel))) in GOLDEN_CASES
        .iter()
        .zip(
            EXPECTED_KEYNOTES_SCREEN
                .iter()
                .zip(EXPECTED_KEYNOTES_SELECTABLE.iter()),
        )
        .enumerate()
    {
        let sc = &all[sc_idx];
        let out = run_keynotes_pair(sc, width, theme);
        let actual_screen = dump_screen_with_items(&out.screen, &out.ranges, theme);
        assert_eq!(
            actual_screen, exp_screen,
            "keynotes screen mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
        let actual_sel = dump_selectable(&out.sel);
        assert_eq!(
            actual_sel, exp_sel,
            "keynotes selectable mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
    }
}

#[test]
fn golden_split_summary_matches_expected() {
    let all = scenarios();
    let theme = Theme::Dark;
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_SUMMARY_SCREEN.len());
    assert_eq!(GOLDEN_CASES.len(), EXPECTED_SUMMARY_SELECTABLE.len());
    for (idx, (&(sc_idx, width), (&exp_screen, &exp_sel))) in GOLDEN_CASES
        .iter()
        .zip(
            EXPECTED_SUMMARY_SCREEN
                .iter()
                .zip(EXPECTED_SUMMARY_SELECTABLE.iter()),
        )
        .enumerate()
    {
        let sc = &all[sc_idx];
        let (screen, sel) = run_summary_pair(sc, width, theme);
        let actual_screen = dump_summary_screen(&screen, theme);
        assert_eq!(
            actual_screen, exp_screen,
            "summary screen mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
        let actual_sel = dump_selectable(&sel);
        assert_eq!(
            actual_sel, exp_sel,
            "summary selectable mismatch on golden case #{idx} ({}, width={width})",
            sc.name
        );
    }
}
