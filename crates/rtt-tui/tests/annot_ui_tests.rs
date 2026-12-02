//! W4 annot UI integration tests (`docs/annot-plan.md` A-1, A-2, A-5, D-1..D-3, 7장 W4):
//! - Inline memo input line in the Say input slot (`Memo · HH:MM  _`), 500-char limit,
//!   Hangul/ASCII editing, horizontal scroll, letter-key blocking, paste, Enter/Esc
//! - `k` pin key point (whitespace normalization, 300-char cap, empty-selection notice)
//! - Notes pane rendering of Auto / Pinned (`★`) / Memo (muted `Memo`) items in unsplit & split layouts
//! - Notes item click selection (reversed/selected highlight), `↑`/`↓` item navigation,
//!   `Del` -> `Delete? Enter / Esc` confirmation (current & previous note), `e` edit pre-fill
//!   (memo & pinned only, auto ignored), `Esc` clear, and drag-selection preservation
//! - Rebindable `memo` and `pin` actions (15 total) and `rtt --keys` output.

use std::collections::BTreeMap;
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Position;
use ratatui::style::Modifier;
use ratatui::Terminal;
use rtt_core::{
    EntryState, Keynote, KeynoteKind, LogEntry, NoteId, NotesView, ReviewState, SentenceId,
    SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_tui::{
    display_width, format_keys_report, render_tui, BoldCurrentRenderer, HitTarget, LiveFocus,
    RebindableAction, RuntimeKeymap, SelectablePane, Theme, TuiAction, TuiState,
    MAX_MEMO_INPUT_CHARS, MAX_PIN_KEYNOTE_CHARS, NOTE_DELETE_CONFIRM_TEXT, PIN_EMPTY_NOTICE,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn mouse(kind: MouseEventKind, x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn click(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction) {
    let res = state.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, y), now);
    let _ = state.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), x, y), now);
    res
}

fn drag(state: &mut TuiState, from: (u16, u16), to: (u16, u16), now: Instant) -> (bool, TuiAction) {
    let _ = state.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), from.0, from.1),
        now,
    );
    let moved = state.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), to.0, to.1),
        now + Duration::from_millis(10),
    );
    let _ = state.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), to.0, to.1),
        now + Duration::from_millis(20),
    );
    moved
}

fn render_with_cursor(state: &mut TuiState, width: u16, height: u16) -> (Buffer, Position) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    let cursor = terminal.get_cursor_position().expect("cursor position");
    (terminal.backend().buffer().clone(), cursor)
}

fn render_buf(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    render_with_cursor(state, width, height).0
}

fn row_text(buf: &Buffer, y: u16) -> String {
    let mut row = String::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        row.push_str(sym);
        x = x.saturating_add(w);
    }
    row.trim_end().to_string()
}

fn buffer_text(buf: &Buffer) -> String {
    (0..buf.area.height)
        .map(|y| row_text(buf, y))
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_text(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buf.area.height {
        let row = row_text(buf, y);
        if let Some(byte_idx) = row.find(needle) {
            let x = display_width(&row[..byte_idx]) as u16;
            return Some((x, y));
        }
    }
    None
}

fn type_str(state: &mut TuiState, s: &str, now: Instant) {
    for ch in s.chars() {
        let (changed, action) = state.handle_key(press(KeyCode::Char(ch)), now);
        assert!(changed, "typing {ch:?} must update input");
        assert_eq!(
            action,
            TuiAction::None,
            "typing {ch:?} must not trigger action"
        );
    }
}

fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// 2026-11-29 14:36:00 UTC in milliseconds.
const TS_1436: i64 = 1_795_962_960_000;
/// 2026-11-29 14:38:00 UTC in milliseconds.
const TS_1438: i64 = TS_1436 + 120_000;
/// 2026-11-29 14:40:00 UTC in milliseconds.
const TS_1440: i64 = TS_1436 + 240_000;

fn sample_entries() -> Vec<LogEntry> {
    vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(TS_1436),
            source: "We should ship version 0.11 on Friday.".to_string(),
            translation: Some("금요일에 0.11 버전을 배포해야 합니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(TS_1438),
            source: "Let's double-check the export migration.".to_string(),
            translation: Some("내보내기 마이그레이션을 다시 확인합시다.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(3),
            at: Timestamp::from_millis(TS_1440),
            source: "QA will run the final checklist tomorrow.".to_string(),
            translation: Some("QA가 내일 최종 체크리스트를 실행합니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ]
}

fn sample_mixed_notes() -> NotesView {
    NotesView {
        id: Some(NoteId("20261129-143600".to_string())),
        title: "RTT 2026-11-29 14:36".to_string(),
        lines: 12,
        keynotes: vec![
            Keynote {
                at: Timestamp::from_millis(TS_1436),
                text: "Ship v0.11 on Friday".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp::from_millis(TS_1438),
                text: "Double-check export migration".to_string(),
                kind: KeynoteKind::Pinned,
            },
            Keynote {
                at: Timestamp::from_millis(TS_1440),
                text: "Ask QA about release checklist".to_string(),
                kind: KeynoteKind::Memo,
            },
        ],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }
}

fn make_live_state(theme: Theme) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
    st.set_say_pane_enabled(true);
    st.set_notes_pane(true);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries()));
    st
}

#[test]
fn w4_a1_memo_input_renders_in_say_slot_blocks_char_keys_handles_paste_and_submits() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    let _ = render_buf(&mut st, 120, 30);

    // Without selection, `m` opens memo anchored to the latest caption row (14:40).
    let (changed, act) = st.handle_key(press(KeyCode::Char('m')), t0);
    assert!(changed);
    assert_eq!(act, TuiAction::None);
    assert!(st.is_memo_input_open());
    assert!(!st.is_memo_input_editing());
    assert_eq!(st.memo_input_at(), Some(Timestamp::from_millis(TS_1440)));

    let (buf_open, cursor_open) = render_with_cursor(&mut st, 120, 30);
    let txt_open = buffer_text(&buf_open);
    assert!(
        txt_open.contains("Memo · 14:40  "),
        "expected memo prompt in Say input slot:\n{txt_open}"
    );
    assert!(
        !txt_open.contains("Type what you want to say"),
        "Say placeholder must be replaced by memo line:\n{txt_open}"
    );
    let (mx, my) = find_text(&buf_open, "Memo · 14:40").expect("memo prompt");
    assert_eq!(
        st.memo_cursor_position(),
        Some((mx + display_width("Memo · 14:40  ") as u16, my))
    );
    assert_eq!(
        cursor_open,
        Position::new(mx + display_width("Memo · 14:40  ") as u16, my)
    );

    // Letter keys (q, n, m, k, i, r, 1, 2, 3, Korean jamo ㅂ/ㅜ/ㅡ/ㅏ) type into memo instead of firing shortcuts.
    type_str(&mut st, "qnmkir123ㅂㅜㅡㅏ", t0);
    assert_eq!(st.memo_input(), Some("qnmkir123ㅂㅜㅡㅏ"));
    assert!(st.is_memo_input_open());
    assert!(st.notes_pane(), "n must not hide notes while typing memo");

    // Cursor editing + Ctrl+U clear line.
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.memo_cursor_byte(), Some(0));
    assert_eq!(
        st.handle_key(press(KeyCode::Delete), t0),
        (true, TuiAction::None)
    );
    assert!(st.memo_input().unwrap().starts_with("nmkir"));
    assert_eq!(st.handle_key(ctrl('u'), t0), (true, TuiAction::None));
    assert_eq!(st.memo_input(), Some(""));

    // Enter on empty memo does nothing (stays open).
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (false, TuiAction::None)
    );
    assert!(st.is_memo_input_open());

    // Ctrl+V requests clipboard paste; handle_paste sanitizes newlines & targets memo (not Say).
    assert_eq!(
        st.handle_key(ctrl('v'), t0),
        (false, TuiAction::PasteFromClipboard)
    );
    assert!(st.handle_paste("Check\r\nAPI\tlimits\nsoon"));
    assert_eq!(st.memo_input(), Some("Check APIlimits soon"));
    assert_eq!(st.say_input(), "");

    // Enforce 500-char cap on paste & typing.
    let _ = st.handle_key(ctrl('u'), t0);
    let long = "한".repeat(MAX_MEMO_INPUT_CHARS + 20);
    assert!(st.handle_paste(&long));
    assert_eq!(
        st.memo_input().unwrap().chars().count(),
        MAX_MEMO_INPUT_CHARS
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('x')), t0),
        (false, TuiAction::None)
    );

    // Esc cancels without emitting AddMemo and restores Say placeholder.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_memo_input_open());
    let buf_closed = render_buf(&mut st, 120, 30);
    assert!(buffer_text(&buf_closed).contains("Type what you want to say"));

    // Selection anchor: selecting row 1 (14:36) and pressing Korean jamo `ㅡ` anchors memo to 14:36.
    let (r1x, r1y) = find_text(&buf_closed, "0.11 버전을").expect("row 1");
    let _ = drag(&mut st, (r1x, r1y), (r1x + 10, r1y), t0);
    assert!(st.selection().is_some());
    let (opened, _) = st.handle_key(press(KeyCode::Char('ㅡ')), t0);
    assert!(opened);
    assert_eq!(st.memo_input_at(), Some(Timestamp::from_millis(TS_1436)));

    type_str(&mut st, "Verify Friday freeze", t0);
    let (submitted, cmd) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(submitted);
    assert!(!st.is_memo_input_open());
    assert_eq!(
        cmd,
        TuiAction::Command(UiCommand::AddMemo {
            at: Timestamp::from_millis(TS_1436),
            text: "Verify Friday freeze".to_string(),
        })
    );
}

#[test]
fn w4_a2_pin_keynote_uses_selection_start_time_normalizes_text_or_warns_when_empty() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    let _ = render_buf(&mut st, 120, 30);

    // 1. Pressing `k` without a selection shows `Select lines to pin first.` notice.
    let (changed, act) = st.handle_key(press(KeyCode::Char('k')), t0);
    assert!(changed);
    assert_eq!(act, TuiAction::None);
    assert_eq!(
        st.active_alert().map(|a| a.text),
        Some(PIN_EMPTY_NOTICE.to_string())
    );
    let buf_warn = render_buf(&mut st, 120, 30);
    assert!(
        buffer_text(&buf_warn).contains(PIN_EMPTY_NOTICE),
        "notice must render:\n{}",
        buffer_text(&buf_warn)
    );

    // 2. Selecting across rows 1 (14:36) and 2 (14:38) and pressing `k` (or jamo `ㅏ`)
    //    collapses whitespace, clears notice & selection, and emits PinKeynote at 14:36.
    let (s1x, s1y) = find_text(&buf_warn, "We should ship").expect("row 1 source");
    let (s2x, s2y) = find_text(&buf_warn, "export migration").expect("row 2 source");
    let _ = drag(&mut st, (s1x, s1y), (s2x + 15, s2y), t0);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Translation)
    );

    let (pinned, pin_act) = st.handle_key(press(KeyCode::Char('ㅏ')), t0);
    assert!(pinned);
    assert!(st.selection().is_none());
    assert_ne!(
        st.active_alert().map(|a| a.text),
        Some(PIN_EMPTY_NOTICE.to_string())
    );
    match pin_act {
        TuiAction::Command(UiCommand::PinKeynote { at, text }) => {
            assert_eq!(at, Timestamp::from_millis(TS_1436));
            assert!(
                !text.contains('\n'),
                "whitespace must be normalized: {text:?}"
            );
            assert!(text.contains("We should ship"), "got: {text:?}");
            assert!(text.chars().count() <= MAX_PIN_KEYNOTE_CHARS);
        }
        other => panic!("expected PinKeynote, got {other:?}"),
    }

    // 3. Long translation selection is truncated to 300 chars.
    let long_src = "word ".repeat(100);
    st.apply_update(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(4),
        at: Timestamp::from_millis(TS_1440 + 60_000),
        source: long_src,
        translation: None,
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }));
    let buf_long = render_buf(&mut st, 120, 30);
    let (lx, ly) = find_text(&buf_long, "word word").expect("long entry");
    let _ = drag(&mut st, (lx, ly), (lx + 60, ly + 8), t0);
    let (_, long_pin) = st.handle_key(press(KeyCode::Char('k')), t0);
    match long_pin {
        TuiAction::Command(UiCommand::PinKeynote { text, .. }) => {
            assert!(text.chars().count() <= MAX_PIN_KEYNOTE_CHARS);
            assert!(text.chars().count() > 200);
        }
        other => panic!("expected capped PinKeynote, got {other:?}"),
    }
}

#[test]
fn w4_a5_notes_pane_renders_auto_pinned_star_and_muted_memo_and_preserves_drag_selection() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    st.apply_update(UiUpdate::Notes(sample_mixed_notes()));

    let buf = render_buf(&mut st, 120, 30);
    let txt = buffer_text(&buf);
    assert!(txt.contains("14:36  Ship v0.11 on Friday"), "{txt}");
    assert!(
        txt.contains("14:38 ★ Double-check export migration"),
        "{txt}"
    );
    assert!(txt.contains("14:40 Memo Ask QA about release"), "{txt}");

    // Verify `Memo` label uses muted color while memo body uses body color.
    let (memo_x, memo_y) = find_text(&buf, "Memo Ask QA").expect("memo row");
    assert_eq!(Some(buf[(memo_x, memo_y)].fg), Theme::Dark.muted().fg);
    let (body_x, body_y) = find_text(&buf, "Ask QA").expect("memo body");
    assert_eq!(Some(buf[(body_x, body_y)].fg), Theme::Dark.body().fg);

    // Dragging across the Pinned/Memo lines in Notes still selects text via keep 3.5!
    let (px, py) = find_text(&buf, "Double-check").expect("pinned text");
    let _ = drag(&mut st, (px, py), (px + 11, py), t0);
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Notes));
    assert_eq!(st.selected_note_item(), None, "drag must clear item pick");
    let (_, copy_act) = st.handle_key(ctrl('c'), t0);
    assert_eq!(
        copy_act,
        TuiAction::CopyToClipboard("Double-check".to_string())
    );
}

#[test]
fn w4_d1_d2_d3_notes_item_click_pick_navigate_delete_confirm_and_edit_flow() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Plain);
    st.apply_update(UiUpdate::Notes(sample_mixed_notes()));

    let buf = render_buf(&mut st, 120, 30);
    let (i0_x, i0_y) = find_text(&buf, "Ship v0.11").expect("auto item");
    let (i1_x, i1_y) = find_text(&buf, "Double-check").expect("pinned item");
    let (i2_x, i2_y) = find_text(&buf, "Ask QA").expect("memo item");
    assert_eq!(st.hit_map().hit(i0_x, i0_y), Some(HitTarget::NoteItem(0)));
    assert_eq!(st.hit_map().hit(i1_x, i1_y), Some(HitTarget::NoteItem(1)));
    assert_eq!(st.hit_map().hit(i2_x, i2_y), Some(HitTarget::NoteItem(2)));

    // 1. Clicking item 1 picks it, focuses Notes, and highlights the row with REVERSED in Plain.
    assert_eq!(click(&mut st, i1_x, i1_y, t0), (true, TuiAction::None));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(st.selected_note_item(), Some(1));
    let buf_picked = render_buf(&mut st, 120, 30);
    assert!(buf_picked[(i1_x, i1_y)]
        .modifier
        .contains(Modifier::REVERSED));
    assert!(!buf_picked[(i0_x, i0_y)]
        .modifier
        .contains(Modifier::REVERSED));

    // 2. ↑ / ↓ moves between picked items (clamped at ends).
    assert_eq!(
        st.handle_key(press(KeyCode::Up), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.selected_note_item(), Some(0));
    assert_eq!(
        st.handle_key(press(KeyCode::Up), t0),
        (false, TuiAction::None)
    );
    assert_eq!(st.selected_note_item(), Some(0));

    // 3. `e` on Auto item (idx 0) does nothing (D-3).
    assert_eq!(
        st.handle_key(press(KeyCode::Char('e')), t0),
        (false, TuiAction::None)
    );
    assert!(!st.is_memo_input_open());

    // 4. `Del` on Auto item enters inline delete confirmation (`Delete? Enter / Esc`); `Esc` cancels.
    assert_eq!(
        st.handle_key(press(KeyCode::Delete), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.pending_note_delete(), Some(0));
    let buf_del = render_buf(&mut st, 120, 30);
    assert!(
        row_text(&buf_del, i0_y).contains(NOTE_DELETE_CONFIRM_TEXT),
        "row must show delete confirmation: {}",
        row_text(&buf_del, i0_y)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.pending_note_delete(), None);
    assert_eq!(
        st.selected_note_item(),
        Some(0),
        "first Esc cancels delete only"
    );

    // 5. `Del` then `Enter` confirms delete and emits RemoveNoteItem.
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    let (confirmed, del_act) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(confirmed);
    assert_eq!(st.pending_note_delete(), None);
    assert_eq!(
        del_act,
        TuiAction::Command(UiCommand::RemoveNoteItem {
            note: NoteId("20261129-143600".to_string()),
            at: Timestamp::from_millis(TS_1436),
            text: "Ship v0.11 on Friday".to_string(),
        })
    );

    // 6. Move down to Memo item (idx 2) and press `e` (Korean jamo `ㄷ`): opens pre-filled edit input.
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(st.selected_note_item(), Some(2));
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㄷ')), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_memo_input_open());
    assert!(st.is_memo_input_editing());
    assert_eq!(st.memo_input(), Some("Ask QA about release checklist"));
    assert_eq!(st.memo_input_at(), Some(Timestamp::from_millis(TS_1440)));

    // Edit text and submit -> emits EditNoteItem.
    type_str(&mut st, " today", t0);
    let (edited, edit_act) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(edited);
    assert!(!st.is_memo_input_open());
    assert_eq!(
        edit_act,
        TuiAction::Command(UiCommand::EditNoteItem {
            note: NoteId("20261129-143600".to_string()),
            at: Timestamp::from_millis(TS_1440),
            old_text: "Ask QA about release checklist".to_string(),
            new_text: "Ask QA about release checklist today".to_string(),
        })
    );

    // 7. `e` also works on Pinned item (idx 1); submitting unchanged text emits no command.
    let _ = st.handle_key(press(KeyCode::Up), t0);
    assert_eq!(st.selected_note_item(), Some(1));
    assert_eq!(
        st.handle_key(press(KeyCode::Char('e')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.memo_input(), Some("Double-check export migration"));
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_memo_input_open());

    // 8. `Esc` clears picked item; afterwards ↑/↓ returns to normal Notes scroll.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.selected_note_item(), None);
}

#[test]
fn w4_split_notes_item_navigation_scrolls_into_view_and_narrow_memo_scrolls_horizontally() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    let keynotes: Vec<Keynote> = (0..12)
        .map(|i| Keynote {
            at: Timestamp::from_millis(TS_1436 + (i as i64) * 60_000),
            text: format!("Note item {i:02}"),
            kind: match i % 3 {
                0 => KeynoteKind::Auto,
                1 => KeynoteKind::Pinned,
                _ => KeynoteKind::Memo,
            },
        })
        .collect();
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-143600".to_string())),
        title: "RTT 2026-11-29 14:36".to_string(),
        lines: 40,
        keynotes,
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(TS_1440),
            markdown: "## Overview\n- Split summary active".to_string(),
        },
        review: ReviewState::Idle,
    }));

    // Split notes pane at 120x24: keynotes subpane has limited height, starts following bottom.
    let buf = render_buf(&mut st, 120, 24);
    let (kx, ky) = find_text(&buf, "Note item 11").expect("last keynote visible");
    assert_eq!(st.hit_map().hit(kx, ky), Some(HitTarget::NoteItem(11)));
    assert_eq!(click(&mut st, kx, ky, t0), (true, TuiAction::None));
    assert_eq!(st.selected_note_item(), Some(11));

    // Pressing Up 11 times moves selection to item 0 and scrolls viewport to top.
    for expected in (0..11).rev() {
        assert_eq!(
            st.handle_key(press(KeyCode::Up), t0),
            (true, TuiAction::None)
        );
        assert_eq!(st.selected_note_item(), Some(expected));
    }
    assert_eq!(st.notes_scroll_top(), 0);
    let buf_top = render_buf(&mut st, 120, 24);
    assert!(buffer_text(&buf_top).contains("Note item 00"));

    // Esc clears pick; pressing Down now scrolls the Notes pane normally instead of picking.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.selected_note_item(), None);
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), 1);
    assert_eq!(st.selected_note_item(), None);

    // Narrow 44x16 memo input with long Hangul text scrolls horizontally and keeps cursor in bounds.
    let _ = st.handle_key(press(KeyCode::Char('m')), t0);
    assert!(st.is_memo_input_open());
    assert!(st.handle_paste("가나다라마바사아자차카타파하가나다라마바사"));
    let (buf_narrow, cursor_narrow) = render_with_cursor(&mut st, 44, 16);
    assert!(
        buffer_text(&buf_narrow).contains("Memo · 14:40  "),
        "{}",
        buffer_text(&buf_narrow)
    );
    assert!(
        cursor_narrow.x < 42,
        "cursor must stay inside frame: {cursor_narrow:?}"
    );
}

#[test]
fn w4_d2_previous_note_item_can_be_deleted_and_edited_with_previous_note_id() {
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    let mut prev = sample_mixed_notes();
    prev.id = Some(NoteId("20261128-090000".to_string()));
    st.apply_update(UiUpdate::PreviousNote(prev));
    assert!(st.is_showing_previous_note());

    let buf = render_buf(&mut st, 120, 30);
    let (px, py) = find_text(&buf, "Double-check").expect("prev pinned item");
    assert_eq!(click(&mut st, px, py, t0), (true, TuiAction::None));
    assert_eq!(st.selected_note_item(), Some(1));

    // Delete item 1 from previous note -> emits RemoveNoteItem with previous NoteId and updates local view.
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    let (_, act) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act,
        TuiAction::Command(UiCommand::RemoveNoteItem {
            note: NoteId("20261128-090000".to_string()),
            at: Timestamp::from_millis(TS_1438),
            text: "Double-check export migration".to_string(),
        })
    );
    assert_eq!(st.previous_note().unwrap().keynotes.len(), 2);

    // Edit remaining memo item (now at idx 1) in previous note.
    assert_eq!(st.selected_note_item(), Some(1));
    assert_eq!(
        st.handle_key(press(KeyCode::Char('e')), t0),
        (true, TuiAction::None)
    );
    let _ = st.handle_key(ctrl('u'), t0);
    type_str(&mut st, "Updated prev memo", t0);
    let (_, edit_act) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        edit_act,
        TuiAction::Command(UiCommand::EditNoteItem {
            note: NoteId("20261128-090000".to_string()),
            at: Timestamp::from_millis(TS_1440),
            old_text: "Ask QA about release checklist".to_string(),
            new_text: "Updated prev memo".to_string(),
        })
    );
    assert_eq!(
        st.previous_note().unwrap().keynotes[1].text,
        "Updated prev memo"
    );
}

#[test]
fn w4_rebindable_memo_and_pin_keys_15_actions_and_cli_keys_output() {
    assert_eq!(RebindableAction::COUNT, 15);
    assert_eq!(RebindableAction::ALL.len(), 15);
    assert_eq!(RebindableAction::Memo.name(), "memo");
    assert_eq!(RebindableAction::Memo.default_key(), "m");
    assert_eq!(RebindableAction::Pin.name(), "pin");
    assert_eq!(RebindableAction::Pin.default_key(), "k");
    assert_eq!(
        RebindableAction::from_name("memo"),
        Some(RebindableAction::Memo)
    );
    assert_eq!(
        RebindableAction::from_name("pin"),
        Some(RebindableAction::Pin)
    );

    let report = format_keys_report(&RuntimeKeymap::new_default(), &[]);
    assert!(report.contains("memo          m           m"), "{report}");
    assert!(report.contains("pin           k           k"), "{report}");

    // Rebind memo -> 't' (jamo 'ㅅ') and pin -> 'j' (jamo 'ㅓ'): old 'm'/'k' disabled.
    // ('p' is the default Speakers key since M3.)
    let res = RuntimeKeymap::from_overrides(&overrides(&[("memo", "t"), ("pin", "j")]));
    assert!(res.notices.is_empty(), "{:?}", res.notices);
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    st.set_keymap(res.keymap);

    assert_eq!(
        st.handle_key(press(KeyCode::Char('m')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('k')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅅ')), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_memo_input_open());
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅓ')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.active_alert().map(|a| a.text),
        Some(PIN_EMPTY_NOTICE.to_string())
    );

    // Headless `rtt --keys` lists all 15 actions including memo and pin.
    let dir = std::env::temp_dir().join(format!("rtt-w4-annot-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = Command::new(env!("CARGO_BIN_EXE_rtt"))
        .arg("--keys")
        .env("RTT_DATA_DIR", &dir)
        .output()
        .expect("run rtt --keys");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("memo          m           m"), "{stdout}");
    assert!(stdout.contains("pin           k           k"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn w4_capture_screens_when_requested() {
    if std::env::var_os("RTT_PRINT_W4_ANNOT_CAPTURES").is_none() {
        return;
    }
    let t0 = Instant::now();
    let mut st = make_live_state(Theme::Dark);
    st.apply_update(UiUpdate::Notes(sample_mixed_notes()));

    // Capture 1: Notes pane showing Auto, Pinned (★), and Memo + inline Memo input open.
    let _ = st.handle_key(press(KeyCode::Char('m')), t0);
    type_str(&mut st, "Follow up with QA before 5pm", t0);
    let buf1 = render_buf(&mut st, 120, 22);
    println!(
        "=== CAPTURE 1: MEMO INPUT + MIXED NOTES (120x22) ===\n{}",
        buffer_text(&buf1)
    );

    // Capture 2: Cancel memo, pick pinned item, press Del -> inline delete confirmation.
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    let buf_base = render_buf(&mut st, 120, 22);
    let (px, py) = find_text(&buf_base, "Double-check").expect("pinned item");
    let _ = click(&mut st, px, py, t0);
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    let buf2 = render_buf(&mut st, 120, 22);
    println!(
        "=== CAPTURE 2: NOTE ITEM DELETE CONFIRM (120x22) ===\n{}",
        buffer_text(&buf2)
    );
}
