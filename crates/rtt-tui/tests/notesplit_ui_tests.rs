//! W2 notesplit M1 tests (`docs/notesplit-plan.md` sections 3.4 & 6):
//! - Summary-Idle rendering unchanged (unsplit single list, no summary focus/splitter)
//! - Independent scrolling (keynotes follow bottom, summary starts at top, resets on new Done `at`
//!   and note switch, preserves position while streaming)
//! - Focus navigation (`->` Notes -> Summary, `<-` Summary -> Notes -> Translation, fallback to
//!   Notes when Summary disappears, bold focus styling)
//! - Per-subpane mouse wheel and click routing (`HitTarget::NotesPane` vs `HitTarget::SummaryPane`)
//! - Pane-local selection (no bleed across keynotes/summary boundary, summary divider/header
//!   excluded, keynotes selectable lines exclude summary, zero per-frame cache reallocation)
//! - Previous-note split rendering, scroll, focus, and selection
//! - Deterministic 120x30 and 80x24 screen captures with summary present

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::Modifier;
use rtt_core::{
    CaptionLocale, EntryState, ExportState, Keynote, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, StatsSnapshot, SummaryState, Timestamp, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::hit::HitTarget;
use rtt_tui::layout::Splitter;
use rtt_tui::test_support::{
    buffer_to_text, click, find_text, find_text_all, render_to_buffer, wheel,
};
use rtt_tui::{
    display_width, FakeSettingsBackend, LiveFocus, SelectablePane, Theme, TuiAction, TuiState,
    NOTES_WRITING_SUMMARY_TEXT,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn mouse_ev(kind: MouseEventKind, x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn drag_select(st: &mut TuiState, x0: u16, y0: u16, x1: u16, y1: u16, now: Instant) {
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), x0, y0),
        now,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), x1, y1),
        now + Duration::from_millis(20),
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), x1, y1),
        now + Duration::from_millis(40),
    );
}

fn make_state(theme: Theme) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.04,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st
}

fn sample_entries(count: usize) -> Vec<LogEntry> {
    let base_ms = 1_795_703_520_000i64;
    (1..=count)
        .map(|i| LogEntry {
            id: SentenceId(i as u64),
            at: Timestamp::from_millis(base_ms + (i as i64) * 15_000),
            source: format!("English transcript line {i:02} for split testing."),
            translation: Some(format!("Translated line {i:02} for split check.")),
            state: EntryState::Done,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        })
        .collect()
}

fn sample_keynotes(count: usize) -> Vec<Keynote> {
    let base_ms = 1_795_703_520_000i64; // 2026-11-27T14:32:00Z
    (1..=count)
        .map(|i| Keynote {
            at: Timestamp::from_millis(base_ms + (i as i64) * 60_000),
            text: format!("Keypoint {i:02}: checkpoint detail agreed."),
            kind: rtt_core::KeynoteKind::Auto,
        })
        .collect()
}

fn long_summary_markdown() -> String {
    let mut out = String::from(
        "## Overview\nTop summary paragraph explaining v0.11.0 goals.\n\n## Decisions\n",
    );
    for i in 1..=14 {
        out.push_str(&format!(
            "- Decision {i:02}: finalize deliverable item {i:02}.\n"
        ));
    }
    out.push_str("\n## Closing\nFinal wrap-up note at the very bottom.");
    out
}

fn sample_note(id: &str, keynotes: usize, summary: SummaryState, review: ReviewState) -> NotesView {
    NotesView {
        id: Some(NoteId(id.to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: keynotes * 3,
        keynotes: sample_keynotes(keynotes),
        updating: false,
        summary,
        review,
    }
}

// ============================================================================
// 1. Summary Idle stays unsplit (exact legacy path)
// ============================================================================

#[test]
fn w2_idle_summary_stays_unsplit_with_no_summary_focus_or_splitter() {
    let t0 = Instant::now();
    let mut st = make_state(Theme::Dark);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        6,
        SummaryState::Idle,
        ReviewState::Idle,
    )));

    for (w, h) in [(120u16, 30u16), (80u16, 24u16)] {
        let buf = render_to_buffer(&mut st, w, h);
        let text = buffer_to_text(&buf);
        let interior: String = text
            .lines()
            .skip(1)
            .take(usize::from(h.saturating_sub(3)))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !st.is_summary_pane_visible(),
            "{w}x{h} summary must be hidden"
        );
        assert!(
            !interior.contains("Summary ·") && !interior.contains("Summary ─"),
            "{w}x{h} unexpected summary header in interior:\n{text}"
        );
        assert!(
            !st.hit_map().entries().iter().any(|(_, t)| matches!(
                t,
                HitTarget::SummaryPane
                    | HitTarget::Splitter(Splitter::SummaryHeight | Splitter::SummaryWidth)
            )),
            "{w}x{h} must not register summary hit targets when idle"
        );
    }

    // Focus moves Translation -> Notes, and pressing Right again stays on Notes (never Summary).
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (false, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Notes);
}

// ============================================================================
// 2. Independent scrolling, follow, streaming, new Done `at`, note switch, Failed
// ============================================================================

#[test]
fn w2_independent_scroll_follow_streaming_done_reset_and_note_switch() {
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    let mut st = make_state(Theme::Dark);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        18,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));

    // Initial wide 120x30 render: keynotes follows bottom (Keypoint 18), summary starts at top (Overview).
    let buf1 = render_to_buffer(&mut st, 120, 30);
    let txt1 = buffer_to_text(&buf1);
    assert!(st.is_summary_pane_visible());
    assert!(st.is_notes_following());
    assert_eq!(st.summary_scroll_top(), 0);
    assert!(txt1.contains("Keypoint 18"), "{txt1}");
    assert!(!txt1.contains("Keypoint 01"), "{txt1}");
    assert!(txt1.contains("Summary · 14:47"), "{txt1}");
    assert!(txt1.contains("Overview"), "{txt1}");
    assert!(!txt1.contains("Final wrap-up note"), "{txt1}");

    // Focus Summary -> Down / PgDn / End scrolls ONLY summary; keynotes keeps following bottom.
    let _ = st.handle_key(press(KeyCode::Right), t0); // Notes
    let _ = st.handle_key(press(KeyCode::Right), t0); // Summary
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    let notes_top_before = st.notes_scroll_top();

    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), 1);
    assert_eq!(st.notes_scroll_top(), notes_top_before);
    assert!(st.is_notes_following());

    assert_eq!(
        st.handle_key(press(KeyCode::PageDown), t0),
        (true, TuiAction::None)
    );
    assert!(st.summary_scroll_top() > 1);
    assert_eq!(
        st.handle_key(press(KeyCode::End), t0),
        (true, TuiAction::None)
    );
    let summary_bottom = st.summary_scroll_top();
    assert!(summary_bottom > 5);
    let txt_sum_end = buffer_to_text(&render_to_buffer(&mut st, 120, 30));
    assert!(txt_sum_end.contains("Final wrap-up note"), "{txt_sum_end}");
    assert!(txt_sum_end.contains("Keypoint 18"), "{txt_sum_end}");

    // New keynote arrives with SAME Done `at` -> keynotes follows new bottom (Keypoint 19)
    // while summary stays at `summary_bottom`!
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));
    let txt_new_kn = buffer_to_text(&render_to_buffer(&mut st, 120, 30));
    assert!(st.is_notes_following());
    assert!(txt_new_kn.contains("Keypoint 19"), "{txt_new_kn}");
    assert_eq!(st.summary_scroll_top(), summary_bottom);

    // Move focus back to Notes -> Home scrolls ONLY keynotes to top; summary stays at bottom!
    let _ = st.handle_key(press(KeyCode::Left), t0);
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), 0);
    assert!(!st.is_notes_following());
    assert_eq!(st.summary_scroll_top(), summary_bottom);

    // Streaming summary starts at top (0), stays at 0 as chunks arrive unless user scrolls.
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Generating {
            text: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));
    assert_eq!(st.summary_scroll_top(), 0);
    let txt_gen = buffer_to_text(&render_to_buffer(&mut st, 120, 30));
    assert!(txt_gen.contains(NOTES_WRITING_SUMMARY_TEXT), "{txt_gen}");
    assert!(txt_gen.contains("Overview"), "{txt_gen}");

    // User scrolls down during streaming -> next streaming chunk preserves user's offset!
    assert!(st.summary_scroll_down(3));
    assert_eq!(st.summary_scroll_top(), 3);
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Generating {
            text: format!("{}\n- Extra streamed bullet.", long_summary_markdown()),
        },
        ReviewState::Idle,
    )));
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(st.summary_scroll_top(), 3);

    // New summary finishes with new `Done.at` -> summary resets to top (0)!
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 1_200_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));
    assert_eq!(st.summary_scroll_top(), 0);

    // Failed summary shows "Summary" header and danger error text below.
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Failed {
            message: "Summary request timed out.".to_string(),
        },
        ReviewState::Idle,
    )));
    let buf_fail = render_to_buffer(&mut st, 120, 30);
    let txt_fail = buffer_to_text(&buf_fail);
    assert!(txt_fail.contains("Summary ─"), "{txt_fail}");
    let (fx, fy) = find_text(&buf_fail, "Summary request timed out.").expect("failed summary text");
    assert_eq!(Some(buf_fail[(fx, fy)].fg), Theme::Dark.danger().fg);

    // Switching to a new NoteId resets BOTH keynotes and summary scroll states.
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        19,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 1_500_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));
    let _ = render_to_buffer(&mut st, 120, 30);
    st.notes_scroll_home();
    st.summary_scroll_end();
    assert!(!st.is_notes_following());
    assert!(st.summary_scroll_top() > 0);

    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-160000",
        19,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 1_800_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));
    assert!(st.is_notes_following());
    assert_eq!(st.summary_scroll_top(), 0);
}

// ============================================================================
// 3. Focus transitions (`->`/`<-`), bold styling, fallback when summary disappears
// ============================================================================

#[test]
fn w2_focus_navigation_bold_headers_and_fallback_when_summary_disappears() {
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    let mut st = make_state(Theme::Dark);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(3)));
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        4,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: "## Overview\nFocus indicator check.".to_string(),
        },
        ReviewState::Idle,
    )));

    // Wide 120x30: Translation -> Notes (title bold) -> Summary (summary header bold) -> Notes -> Translation.
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    let buf_notes = render_to_buffer(&mut st, 120, 30);
    let (tx, ty) = find_text(&buf_notes, "RTT 2026-11-27 14:30").expect("notes title");
    let (sx, sy) = find_text(&buf_notes, "Summary · 14:47").expect("summary header");
    assert!(buf_notes[(tx, ty)].modifier.contains(Modifier::BOLD));
    assert!(!buf_notes[(sx, sy)].modifier.contains(Modifier::BOLD));

    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    // Repeated Right stays on Summary.
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (false, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    let buf_sum = render_to_buffer(&mut st, 120, 30);
    assert!(!buf_sum[(tx, ty)].modifier.contains(Modifier::BOLD));
    assert!(buf_sum[(sx, sy)].modifier.contains(Modifier::BOLD));

    // Narrow 80x24: Summary header bold while focused; Left moves to Notes (` Notes ` bold).
    let buf80_sum = render_to_buffer(&mut st, 80, 24);
    let (n80_x, n80_y) = find_text(&buf80_sum, " Notes ").expect("80x24 Notes label");
    let (s80_x, s80_y) = find_text(&buf80_sum, "Summary · 14:47").expect("80x24 summary header");
    assert!(!buf80_sum[(n80_x + 1, n80_y)]
        .modifier
        .contains(Modifier::BOLD));
    assert!(buf80_sum[(s80_x, s80_y)].modifier.contains(Modifier::BOLD));

    assert_eq!(
        st.handle_key(press(KeyCode::Left), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    let buf80_notes = render_to_buffer(&mut st, 80, 24);
    assert!(buf80_notes[(n80_x + 1, n80_y)]
        .modifier
        .contains(Modifier::BOLD));
    assert!(!buf80_notes[(s80_x, s80_y)]
        .modifier
        .contains(Modifier::BOLD));

    assert_eq!(
        st.handle_key(press(KeyCode::Left), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Focus Summary, then shrink width to 50x24 (notes width 48 < 49 -> unsplit) -> falls back to Notes!
    let _ = render_to_buffer(&mut st, 80, 24);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(st.live_focus(), LiveFocus::Summary);

    let _ = render_to_buffer(&mut st, 50, 24);
    assert!(!st.is_summary_pane_visible());
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    // Re-expand to 120x30, focus Summary, then Summary becomes Idle -> falls back to Notes!
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        4,
        SummaryState::Idle,
        ReviewState::Idle,
    )));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    // Re-adding a summary does NOT unexpectedly steal focus back from Notes to Summary.
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        4,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 1_100_000),
            markdown: "## Overview\nSecond summary.".to_string(),
        },
        ReviewState::Idle,
    )));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    // Hiding the entire Notes pane with `n` while Summary is focused falls back to Translation.
    let _ = render_to_buffer(&mut st, 120, 30);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    let _ = st.handle_key(press(KeyCode::Char('n')), t0);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
}

// ============================================================================
// 4. Per-pane mouse wheel and click routing (wide & narrow)
// ============================================================================

#[test]
fn w2_mouse_wheel_and_click_target_keynotes_and_summary_independently() {
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    let mut st = make_state(Theme::Dark);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(18)));
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        18,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));

    for (w, h) in [(120u16, 30u16), (80u16, 24u16)] {
        st.set_live_focus(LiveFocus::Translation);
        st.notes_scroll_end();
        st.summary_scroll_home();
        let buf = render_to_buffer(&mut st, w, h);

        let (kn_x, kn_y) = find_text(&buf, "Keypoint 18").expect("keynotes body");
        let (sum_x, sum_y) = find_text(&buf, "Overview").expect("summary body");
        assert_eq!(st.hit_map().hit(kn_x, kn_y), Some(HitTarget::NoteItem(17)));
        assert_eq!(st.hit_map().hit(sum_x, sum_y), Some(HitTarget::SummaryPane));

        // Wheel down over Summary scrolls ONLY Summary, keeps focus on Translation & keynotes following.
        assert_eq!(
            wheel(&mut st, sum_x, sum_y, true, t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.live_focus(), LiveFocus::Translation);
        assert_eq!(st.summary_scroll_top(), 3);
        assert!(st.is_notes_following());

        // Wheel up over Keynotes scrolls ONLY Keynotes, keeps focus on Translation & summary unchanged.
        assert_eq!(
            wheel(&mut st, kn_x, kn_y, false, t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.live_focus(), LiveFocus::Translation);
        assert!(!st.is_notes_following());
        assert_eq!(st.summary_scroll_top(), 3);

        // Clicking Summary focuses Summary; clicking Keynotes focuses Notes.
        let t1 = t0 + Duration::from_millis(600);
        assert_eq!(click(&mut st, sum_x, sum_y, t1), (true, TuiAction::None));
        assert_eq!(st.live_focus(), LiveFocus::Summary);
        assert_eq!(
            click(&mut st, kn_x, kn_y, t1 + Duration::from_millis(500)),
            (true, TuiAction::None)
        );
        assert_eq!(st.live_focus(), LiveFocus::Notes);
    }
}

// ============================================================================
// 5. Pane-local selection, divider excluded, no bleed, zero per-frame realloc
// ============================================================================

#[test]
fn w2_selection_stays_within_subpane_excludes_summary_divider_and_reuses_cache() {
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    let mut st = make_state(Theme::Plain);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261127-143000",
        14,
        SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        ReviewState::Idle,
    )));

    let buf = render_to_buffer(&mut st, 120, 30);

    // Cache stability: unchanged frame reuses backing allocations for both Notes and Summary.
    let kn_ptr1 = st
        .pane_selectable_lines(SelectablePane::Notes)
        .as_slice()
        .as_ptr();
    let sum_ptr1 = st
        .pane_selectable_lines(SelectablePane::Summary)
        .as_slice()
        .as_ptr();
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(
        kn_ptr1,
        st.pane_selectable_lines(SelectablePane::Notes)
            .as_slice()
            .as_ptr(),
        "unchanged frame must not reallocate Notes SelectableLines"
    );
    assert_eq!(
        sum_ptr1,
        st.pane_selectable_lines(SelectablePane::Summary)
            .as_slice()
            .as_ptr(),
        "unchanged frame must not reallocate Summary SelectableLines"
    );

    // Keynotes SelectableLines contain ONLY keynotes (no summary text).
    assert!(
        !st.pane_selectable_lines(SelectablePane::Notes)
            .as_slice()
            .iter()
            .any(|l| l.text.contains("Overview") || l.text.contains("Summary ·")),
        "split Notes selectable lines must not include summary lines"
    );

    // Dragging on the Summary divider/header row (`Summary · 14:47 ───`) must NOT select text.
    let (hdr_x, hdr_y) = find_text(&buf, "Summary · 14:47").expect("summary divider row");
    assert_eq!(
        st.hit_map().hit(hdr_x, hdr_y),
        Some(HitTarget::Splitter(Splitter::SummaryHeight))
    );
    drag_select(&mut st, hdr_x, hdr_y, hdr_x + 8, hdr_y, t0);
    assert_eq!(
        st.selection(),
        None,
        "summary divider row must not be selectable"
    );

    // Dragging inside Summary body across into Keynotes clamps strictly to Summary!
    let (ov_x, ov_y) = find_text(&buf, "Overview").expect("summary Overview");
    let (kn_x, kn_y) = find_text(&buf, "Keypoint 14").expect("keynotes row");
    drag_select(
        &mut st,
        ov_x,
        ov_y,
        kn_x,
        kn_y,
        t0 + Duration::from_millis(500),
    );
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );
    let sum_selected = st.selected_text().expect("summary selected text");
    assert!(sum_selected.contains("Overview"), "{sum_selected:?}");
    assert!(
        !sum_selected.contains("Keypoint") && !sum_selected.contains("Summary ·"),
        "summary selection bled outside summary body: {sum_selected:?}"
    );
    assert_eq!(st.selection_time_range(), None);

    // Ctrl+C copies Summary selection cleanly and clears it.
    let (copied_ch, copied_act) = st.handle_key(ctrl('c'), t0 + Duration::from_secs(1));
    assert!(copied_ch);
    assert_eq!(copied_act, TuiAction::CopyToClipboard(sum_selected));
    assert_eq!(st.selection(), None);

    // Dragging inside Keynotes downward into Summary clamps strictly to Keynotes!
    drag_select(
        &mut st,
        kn_x,
        kn_y,
        kn_x + 20,
        ov_y + 2,
        t0 + Duration::from_secs(2),
    );
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Notes));
    let kn_selected = st.selected_text().expect("keynotes selected text");
    assert!(kn_selected.contains("Keypoint 14"), "{kn_selected:?}");
    assert!(
        !kn_selected.contains("Overview") && !kn_selected.contains("Summary ·"),
        "keynotes selection bled into summary: {kn_selected:?}"
    );

    // Dragging below Summary pane scrolls ONLY Summary by 1 line (not Keynotes).
    let _ = st.clear_selection();
    st.notes_scroll_end();
    st.summary_scroll_home();
    let _ = render_to_buffer(&mut st, 120, 30);
    let t_drag = t0 + Duration::from_secs(3);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), ov_x, ov_y),
        t_drag,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), ov_x, 29),
        t_drag + Duration::from_millis(20),
    );
    assert_eq!(st.summary_scroll_top(), 1);
    assert!(st.is_notes_following());
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), ov_x, 29),
        t_drag + Duration::from_millis(40),
    );

    // Narrow 80x24: summary header row is ALSO excluded from selection (even though splitter is vertical `│`).
    let _ = st.clear_selection();
    st.summary_scroll_home();
    let buf80 = render_to_buffer(&mut st, 80, 24);
    let (h80_x, h80_y) = find_text(&buf80, "Summary · 14:47").expect("80x24 summary header");
    drag_select(
        &mut st,
        h80_x,
        h80_y,
        h80_x + 6,
        h80_y,
        t0 + Duration::from_secs(4),
    );
    assert_eq!(
        st.selection(),
        None,
        "narrow summary header row must not be selectable"
    );
    let (ov80_x, ov80_y) = find_text(&buf80, "Overview").expect("80x24 summary Overview");
    drag_select(
        &mut st,
        ov80_x,
        ov80_y,
        ov80_x + 7,
        ov80_y,
        t0 + Duration::from_secs(5),
    );
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );
    assert_eq!(st.selected_text().as_deref(), Some("Overview"));
}

// ============================================================================
// 6. Previous note splits identically and resets scrolls on switch to current
// ============================================================================

#[test]
fn w2_previous_note_splits_scrolls_focuses_selects_and_resets_on_current_note() {
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    let mut st = make_state(Theme::Plain);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(3)));
    st.apply_update(UiUpdate::PreviousNote(NotesView {
        id: Some(NoteId("20261128-143605".to_string())),
        title: "RTT 2026-11-28 14:36".to_string(),
        lines: 20,
        keynotes: sample_keynotes(14),
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        review: ReviewState::Idle,
    }));
    assert!(st.is_showing_previous_note());

    // Wide 120x30 and narrow 80x24 both split previous note into keynotes + summary.
    let buf120 = render_to_buffer(&mut st, 120, 30);
    let txt120 = buffer_to_text(&buf120);
    assert!(
        txt120.contains("Previous note · Nov 28 14:36 · F8 continue"),
        "{txt120}"
    );
    assert!(txt120.contains("Keypoint 14"), "{txt120}");
    assert!(txt120.contains("Summary · 14:47"), "{txt120}");
    assert!(txt120.contains("Overview"), "{txt120}");
    assert!(st.is_summary_pane_visible());

    let buf80 = render_to_buffer(&mut st, 80, 24);
    let txt80 = buffer_to_text(&buf80);
    assert!(txt80.contains("Previous note · Nov 28 14:36"), "{txt80}");
    assert!(txt80.contains("Summary · 14:47"), "{txt80}");
    assert!(txt80.contains("Overview"), "{txt80}");

    // Focus, scroll, and select inside previous note summary.
    let _ = render_to_buffer(&mut st, 120, 30);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(st.live_focus(), LiveFocus::Summary);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(st.summary_scroll_top(), 1);
    st.notes_scroll_home();
    assert!(!st.is_notes_following());

    let buf_prev_sel = render_to_buffer(&mut st, 120, 30);
    let (dx, dy) = find_text_all(&buf_prev_sel, "Decisions")[0];
    drag_select(&mut st, dx, dy, dx + 8, dy, t0);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );
    assert_eq!(st.selected_text().as_deref(), Some("Decisions"));

    // Current note receives content -> switches from previous note, resets both scrolls, clears selection.
    st.apply_update(UiUpdate::Notes(sample_note(
        "20261129-100000",
        2,
        SummaryState::Idle,
        ReviewState::Idle,
    )));
    assert!(!st.is_showing_previous_note());
    assert!(st.is_notes_following());
    assert_eq!(st.summary_scroll_top(), 0);
    assert_eq!(st.selection(), None);
    assert_eq!(st.live_focus(), LiveFocus::Notes);
}

// ============================================================================
// 7. 120x30 and 80x24 captures with summary present (for reports/W2-notesplit-M1.md)
// ============================================================================

#[test]
fn w2_notesplit_captures_120x30_and_80x24_with_summary() {
    let base_ms = 1_795_703_520_000i64;
    let print = std::env::var_os("RTT_PRINT_NOTESPLIT_CAPTURES").is_some();

    let make_split_state = || {
        let mut st = make_state(Theme::Dark);
        st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
        st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Work".to_string(),
        }));
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261127-143000".to_string())),
            title: "RTT 2026-11-27 14:30".to_string(),
            lines: 48,
            keynotes: sample_keynotes(10),
            updating: false,
            summary: SummaryState::Done {
                at: Timestamp::from_millis(base_ms + 900_000),
                markdown: long_summary_markdown(),
            },
            review: ReviewState::Proposed {
                target: "Obsidian · RTT/Review".to_string(),
            },
        }));
        st
    };

    for (w, h) in [(120u16, 30u16), (80u16, 24u16)] {
        let mut st = make_split_state();
        let buf = render_to_buffer(&mut st, w, h);
        let text = buffer_to_text(&buf);
        for line in text.lines() {
            assert!(
                display_width(line) <= usize::from(w),
                "{w}x{h} line exceeded width {w}: {line:?}"
            );
        }
        assert!(
            text.contains("Keypoint 10"),
            "{w}x{h} missing latest keynote:\n{text}"
        );
        assert!(
            text.contains("Summary · 14:47"),
            "{w}x{h} missing summary header:\n{text}"
        );
        assert!(
            text.contains("Overview"),
            "{w}x{h} missing summary top:\n{text}"
        );
        if print {
            println!("=== NOTESPLIT_{w}x{h} ===");
            println!("{text}");
        }
    }
}
