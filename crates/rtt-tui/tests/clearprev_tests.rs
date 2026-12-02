//! W2 clearprev UI tests (`docs/clearprev-plan.md` CP-1, CP-4, section 3):
//! 1. Ctrl+L while a previous note is displayed clears the notes pane, resets notes/summary
//!    scroll, focus, and selection, and ignores any subsequent `UiUpdate::PreviousNote`.
//! 3. Ctrl+L when no previous note is present keeps normal clear behavior intact.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use rtt_core::{
    CaptionLocale, EntryState, Keynote, KeynoteKind, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::test_support::{buffer_to_text, find_text, render_to_buffer};
use rtt_tui::{FakeSettingsBackend, LiveFocus, SelectablePane, Theme, TuiAction, TuiState};
use time::UtcOffset;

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

fn make_base_state() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    st
}

fn sample_previous_note() -> NotesView {
    let base_ms = 1_795_703_520_000i64;
    let keynotes: Vec<Keynote> = (1..=16)
        .map(|i| Keynote {
            at: Timestamp::from_millis(base_ms + i * 60_000),
            text: format!("Prev keypoint {i:02}: detail line"),
            kind: KeynoteKind::Auto,
        })
        .collect();
    let mut md = String::from("## Overview\nPrevious summary intro.\n\n");
    for i in 1..=14 {
        md.push_str(&format!("- Decision {i:02}: previous decision.\n"));
    }
    NotesView {
        id: Some(NoteId("20261128-140000".to_string())),
        title: "RTT 2026-11-28 14:00".to_string(),
        lines: 42,
        keynotes,
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: md,
        },
        review: ReviewState::Idle,
    }
}

#[test]
fn cp1_ctrl_l_clears_previous_note_resets_scroll_focus_selection_and_ignores_future_previous_note()
{
    let mut st = make_base_state();
    let t0 = Instant::now();
    let prev = sample_previous_note();
    st.apply_update(UiUpdate::PreviousNote(prev.clone()));

    let buf0 = render_to_buffer(&mut st, 120, 30);
    let txt0 = buffer_to_text(&buf0);
    assert!(st.is_showing_previous_note());
    assert!(txt0.contains("Previous note"), "{txt0}");
    assert!(txt0.contains("Prev keypoint"), "{txt0}");
    assert!(txt0.contains("Previous summary intro."), "{txt0}");

    // Scroll both keynotes and summary away from defaults, focus Summary, and select inside Summary.
    assert!(st.notes_scroll_up(3));
    assert!(!st.is_notes_following());
    assert!(st.summary_scroll_down(3));
    assert_eq!(st.summary_scroll_top(), 3);
    let _ = st.set_live_focus(LiveFocus::Summary);
    assert_eq!(st.live_focus(), LiveFocus::Summary);

    let buf_scrolled = render_to_buffer(&mut st, 120, 30);
    let (sx, sy) = find_text(&buf_scrolled, "Decision 03").expect("summary text");
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sx, sy),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), sx + 10, sy),
        t0 + Duration::from_millis(20),
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sx + 10, sy),
        t0 + Duration::from_millis(40),
    );
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );

    // Press Ctrl+L -> previous note disappears, notes pane empties, scroll/selection/focus clean up.
    let (changed, action) = st.handle_key(ctrl('l'), t0 + Duration::from_millis(80));
    assert!(changed);
    assert!(matches!(
        action,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));
    assert!(!st.is_showing_previous_note());
    assert_eq!(st.previous_note(), None);
    assert!(st.is_notes_following());
    assert_eq!(st.notes_scroll_top(), 0);
    assert_eq!(st.summary_scroll_top(), 0);
    assert_eq!(st.selection(), None);
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    let buf_after = render_to_buffer(&mut st, 120, 30);
    let txt_after = buffer_to_text(&buf_after);
    assert!(!txt_after.contains("Previous note"), "{txt_after}");
    assert!(!txt_after.contains("Prev keypoint"), "{txt_after}");
    assert!(
        !txt_after.contains("Previous summary intro."),
        "{txt_after}"
    );
    assert!(
        txt_after.contains("Key points appear here") && txt_after.contains("conversation."),
        "{txt_after}"
    );

    // Late/repeated UiUpdate::PreviousNote in the same run must be ignored!
    st.apply_update(UiUpdate::PreviousNote(prev));
    assert!(!st.is_showing_previous_note());
    assert_eq!(st.previous_note(), None);
    let buf_late = render_to_buffer(&mut st, 120, 30);
    let txt_late = buffer_to_text(&buf_late);
    assert!(!txt_late.contains("Previous note"), "{txt_late}");
    assert!(
        txt_late.contains("Key points appear here") && txt_late.contains("conversation."),
        "{txt_late}"
    );
}

#[test]
fn cp4_ctrl_l_without_previous_note_preserves_normal_clear_behavior() {
    let mut st = make_base_state();
    let t0 = Instant::now();
    let base_ms = 1_795_703_520_000i64;
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(base_ms),
            source: "Done sentence".to_string(),
            translation: Some("완료된 문장".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(base_ms + 5_000),
            source: "Open sentence".to_string(),
            translation: Some("진행 중 문장".to_string()),
            state: EntryState::Open,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        },
    ]));
    assert!(!st.is_showing_previous_note());

    let (changed, action) = st.handle_key(ctrl('l'), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::ClearLive {
            keep_from: SentenceId(2),
        })
    );
    assert_eq!(st.rows().len(), 1);
    assert_eq!(st.live_floor(), SentenceId(2));

    // Even when Ctrl+L was called before any PreviousNote arrived, a late PreviousNote stays ignored.
    st.apply_update(UiUpdate::PreviousNote(sample_previous_note()));
    assert!(!st.is_showing_previous_note());
    assert_eq!(st.previous_note(), None);
}
