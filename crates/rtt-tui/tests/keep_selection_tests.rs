//! W3 keep M1 tests: pane-local drag selection, clamping & drag-scroll, persistence across new
//! captions/scrolling, Hangul 2-cell width, wrapped-line copy joining, Ctrl+C copy/no-quit, Esc,
//! paste (Event::Paste & Ctrl+V), and `selection_time_range` (`docs/keep-plan.md` 3.5 & 6).

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::Modifier;
use rtt_core::{
    ComposeState, EntryState, Keynote, Lang, LogEntry, NoteId, NotesView, ReplyOutput, ReplyPair,
    ReplySet, ReplyState, SentenceId, Speaker, SummaryState, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_tui::hit::{HitTarget, MouseInput, MouseTracker};
use rtt_tui::test_support::{
    buffer_to_text, find_text_all, left_click_event, render_to_buffer, wheel_event,
};
use rtt_tui::{
    ActiveTab, LiveFocus, SelectablePane, Theme, TuiAction, TuiState, MAX_SAY_INPUT_CHARS,
    SELECTION_COPY_FEEDBACK_DURATION,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn mouse_ev(kind: MouseEventKind, x: u16, y: u16, modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    }
}

fn drag_select(
    st: &mut TuiState,
    x0: u16,
    y0: u16,
    x1: u16,
    y1: u16,
    now: Instant,
) -> ((bool, TuiAction), (bool, TuiAction), (bool, TuiAction)) {
    let r_down = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            x0,
            y0,
            KeyModifiers::NONE,
        ),
        now,
    );
    let r_drag = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            x1,
            y1,
            KeyModifiers::NONE,
        ),
        now + Duration::from_millis(20),
    );
    let r_up = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            x1,
            y1,
            KeyModifiers::NONE,
        ),
        now + Duration::from_millis(40),
    );
    (r_down, r_drag, r_up)
}

fn mk_entry(id: u64, at_ms: i64, source: &str, translation: Option<&str>) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(at_ms),
        source: source.to_string(),
        translation: translation.map(str::to_string),
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

fn sample_reply_output() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "Ready?".to_string(),
            target_gloss: None,
            replies: vec![
                ReplyPair {
                    text: "Sounds good.".to_string(),
                    gloss: Some("좋아요.".to_string()),
                },
                ReplyPair {
                    text: "Let me check.".to_string(),
                    gloss: None,
                },
            ],
        }),
        usage: Usage::default(),
    }
}

// ============================================================================
// 1. Drag selection threshold (>= 1 cell), plain click preserved, Shift ignored,
//    excluded areas & splitter unaffected
// ============================================================================

#[test]
fn w3_drag_requires_one_cell_movement_and_preserves_plain_click_splitter_and_shift() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        1_000,
        "Hello selectable world",
        Some("안녕하세요 선택 테스트"),
    )));
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("note-1".to_string())),
        title: "Standup".to_string(),
        lines: 1,
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Confirm release schedule".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        summary: SummaryState::Idle,
        updating: false,
        review: Default::default(),
    }));
    let t0 = Instant::now();
    // Submit a Say entry and mark it Done.
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    assert!(st.handle_paste("잠깐만요"));
    let (_, submit_act) = st.handle_key(press(KeyCode::Enter), t0);
    let compose_id = match submit_act {
        TuiAction::Command(UiCommand::Compose { id, .. }) => id,
        other => panic!("expected Compose, got {other:?}"),
    };
    st.apply_update(UiUpdate::Compose {
        id: compose_id,
        state: ComposeState::Done {
            text: "One moment please".to_string(),
            target: Lang::En,
        },
    });
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    let buf = render_to_buffer(&mut st, 120, 30);
    let (en_x, en_y) = find_text_all(&buf, "Hello selectable")[0];
    let (note_x, note_y) = find_text_all(&buf, "Confirm release")[0];
    let (say_x, say_y) = find_text_all(&buf, "One moment please")[0];

    // 1. Plain click without movement on Notes focuses Notes and does NOT start a selection.
    let (ch, act) = st.handle_mouse(left_click_event(note_x, note_y), t0);
    assert!(ch);
    assert_eq!(act, TuiAction::None);
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(st.selection(), None);
    // Drag event at the exact same cell + Up does NOT create selection.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                note_x,
                note_y,
                KeyModifiers::NONE
            ),
            t0 + Duration::from_millis(10),
        ),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                note_x,
                note_y,
                KeyModifiers::NONE
            ),
            t0 + Duration::from_millis(20),
        ),
        (false, TuiAction::None)
    );
    assert_eq!(st.selection(), None);

    // 2. Plain click on SayEntry copies the translated text as before, without starting selection.
    let (say_ch, say_act) = st.handle_mouse(
        left_click_event(say_x, say_y),
        t0 + Duration::from_millis(50),
    );
    assert!(say_ch);
    assert_eq!(
        say_act,
        TuiAction::CopyToClipboard("One moment please".to_string())
    );
    assert_eq!(st.selection(), None);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            say_x,
            say_y,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(60),
    );

    // 3. Shift+drag is ignored (native terminal selection preserved).
    let t_shift = t0 + Duration::from_millis(100);
    for ev in [
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            en_x,
            en_y,
            KeyModifiers::SHIFT,
        ),
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            en_x + 4,
            en_y,
            KeyModifiers::SHIFT,
        ),
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            en_x + 4,
            en_y,
            KeyModifiers::SHIFT,
        ),
    ] {
        assert_eq!(st.handle_mouse(ev, t_shift), (false, TuiAction::None));
    }
    assert_eq!(st.selection(), None);

    // 4. Dragging >= 1 cell inside Translation selects text and highlights cells with REVERSED (Plain).
    let t_drag = t0 + Duration::from_millis(200);
    drag_select(&mut st, en_x, en_y, en_x + 4, en_y, t_drag);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Translation)
    );
    assert_eq!(st.selected_text().as_deref(), Some("Hello"));
    let buf_hl = render_to_buffer(&mut st, 120, 30);
    for col in 0..5u16 {
        assert!(
            buf_hl[(en_x + col, en_y)]
                .modifier
                .contains(Modifier::REVERSED),
            "selected cell {} must be REVERSED in Plain theme",
            en_x + col
        );
    }
    assert!(
        !buf_hl[(en_x + 5, en_y)]
            .modifier
            .contains(Modifier::REVERSED),
        "unselected cell must not be highlighted"
    );

    // 5. Dragging on the Notes header (excluded) or Say input line (excluded) does NOT start selection.
    let _ = st.clear_selection();
    let (hdr_x, hdr_y) = find_text_all(&buf_hl, "Standup")[0];
    drag_select(
        &mut st,
        hdr_x,
        hdr_y,
        hdr_x + 4,
        hdr_y,
        t_drag + Duration::from_millis(500),
    );
    assert_eq!(st.selection(), None, "Notes header must not be selectable");

    let (ph_x, ph_y) = find_text_all(&buf_hl, "Type what you want")[0];
    drag_select(
        &mut st,
        ph_x,
        ph_y,
        ph_x + 5,
        ph_y,
        t_drag + Duration::from_millis(1000),
    );
    assert_eq!(
        st.selection(),
        None,
        "Say input line must not be selectable"
    );

    // 6. Dragging on a splitter still drags the splitter without starting selection.
    let splitter_rect = st
        .hit_map()
        .entries()
        .iter()
        .find(|(_, t)| matches!(t, HitTarget::Splitter(_)))
        .map(|(r, _)| *r)
        .expect("splitter rect in 120x30 layout");
    let mut tracker = MouseTracker::new();
    let map = st.hit_map().clone();
    let ds = tracker.classify(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            splitter_rect.x,
            splitter_rect.y,
            KeyModifiers::NONE,
        ),
        &map,
        t_drag,
    );
    assert!(matches!(ds, Some(MouseInput::DragStart { .. })));
    let dm = tracker.classify(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            splitter_rect.x.saturating_add(2),
            splitter_rect.y,
            KeyModifiers::NONE,
        ),
        &map,
        t_drag + Duration::from_millis(10),
    );
    assert!(matches!(dm, Some(MouseInput::DragMove { .. })));
    assert!(!tracker.active_select());
}

// ============================================================================
// 2. Pane clamping (no bleed across panes) & drag-above/below 1-line scrolling
// ============================================================================

#[test]
fn w3_drag_clamps_to_pane_edges_and_scrolls_one_line_when_dragging_outside_vertically() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let entries: Vec<LogEntry> = (1..=25)
        .map(|i| {
            mk_entry(
                i,
                i as i64 * 1_000,
                &format!("English line number {i:02}"),
                Some(&format!("Korean translation {i:02}")),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(entries));
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("note-clamp".to_string())),
        title: "Notes".to_string(),
        lines: 25,
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Right pane text must not be selected".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        summary: SummaryState::Idle,
        updating: false,
        review: Default::default(),
    }));

    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 24);
    let (en_x, en_y) = find_text_all(&buf, "English line number 25")[0];
    let (note_x, note_y) = find_text_all(&buf, "Right pane text")[0];
    assert!(note_x > en_x + 30, "expected side-by-side Notes pane");

    // Drag horizontally from Translation all the way across into Notes pane.
    drag_select(&mut st, en_x, en_y, note_x + 10, en_y, t0);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Translation)
    );
    let selected = st.selected_text().expect("selected text");
    assert_eq!(selected, "English line number 25");
    assert!(!selected.contains("Right pane"));

    // Highlight in Dark theme uses Theme::Dark.selected().bg and stays strictly out of Notes pane.
    let buf_hl = render_to_buffer(&mut st, 120, 24);
    assert_eq!(Some(buf_hl[(en_x, en_y)].bg), Theme::Dark.selected().bg);
    assert_eq!(buf_hl[(note_x, note_y)].bg, ratatui::style::Color::Reset);

    // Drag upward past top border (y = 0): scrolls Translation UP by 1 line per Drag event.
    let _ = st.clear_selection();
    let initial_scroll_top = st.scroll_top();
    assert!(initial_scroll_top > 5, "history must be scrollable");

    let t1 = t0 + Duration::from_millis(500);
    let _ = st.handle_mouse(left_click_event(en_x, en_y), t1);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            en_x,
            0,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(10),
    );
    assert_eq!(st.scroll_top(), initial_scroll_top - 1);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            en_x,
            0,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(20),
    );
    assert_eq!(st.scroll_top(), initial_scroll_top - 2);
    let head_after_up = st.selection().expect("active selection").head.0;
    assert_eq!(head_after_up, initial_scroll_top - 2);

    // Drag downward past bottom edge (y = 23): scrolls Translation DOWN by 1 line.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            en_x,
            23,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(30),
    );
    assert_eq!(st.scroll_top(), initial_scroll_top - 1);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            en_x,
            23,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(40),
    );
}

// ============================================================================
// 3. Selection stays anchored across incoming captions and scrolling;
//    SelectableLines cache avoids per-frame reallocation
// ============================================================================

#[test]
fn w3_selection_survives_new_captions_and_scrolling_without_per_frame_realloc() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    for i in 1..=10 {
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            i,
            i as i64 * 1_000,
            &format!("Sentence {i:02} source"),
            Some(&format!("문장 {i:02} 번역")),
        )));
    }
    let buf1 = render_to_buffer(&mut st, 80, 16);
    // Cache stability check: re-rendering identical frame keeps the same SelectableLines backing ptr.
    let ptr1 = st
        .pane_selectable_lines(SelectablePane::Translation)
        .as_slice()
        .as_ptr();
    let _ = render_to_buffer(&mut st, 80, 16);
    let ptr2 = st
        .pane_selectable_lines(SelectablePane::Translation)
        .as_slice()
        .as_ptr();
    assert_eq!(
        ptr1, ptr2,
        "unchanged frame must not reallocate SelectableLines"
    );

    let (x0, y0) = find_text_all(&buf1, "Sentence 09 source")[0];
    let t0 = Instant::now();
    drag_select(&mut st, x0, y0, x0 + 10, y0, t0);
    assert_eq!(st.selected_text().as_deref(), Some("Sentence 09"));

    // New captions arrive while following: selection stays locked to "Sentence 09"!
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        11,
        11_000,
        "Sentence 11 source",
        Some("문장 11 번역"),
    )));
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        12,
        12_000,
        "Sentence 12 source",
        Some("문장 12 번역"),
    )));
    let buf_after_new = render_to_buffer(&mut st, 80, 16);
    assert_eq!(st.selected_text().as_deref(), Some("Sentence 09"));
    let (nx, ny) = find_text_all(&buf_after_new, "Sentence 09")[0];
    assert!(
        ny < y0,
        "Sentence 09 should have scrolled upward when new captions arrived"
    );
    assert!(
        buf_after_new[(nx, ny)]
            .modifier
            .contains(Modifier::REVERSED),
        "highlight must follow Sentence 09 to its new screen row"
    );

    // Scrolling up via mouse wheel preserves exact selected text and moves highlight accordingly.
    let _ = st.handle_mouse(wheel_event(nx, ny, false), t0 + Duration::from_millis(100));
    let buf_scrolled = render_to_buffer(&mut st, 80, 16);
    assert_eq!(st.selected_text().as_deref(), Some("Sentence 09"));
    let (sx, sy) = find_text_all(&buf_scrolled, "Sentence 09")[0];
    assert!(sy > ny);
    assert!(buf_scrolled[(sx, sy)].modifier.contains(Modifier::REVERSED));
}

// ============================================================================
// 4. Hangul 2-cell width, wrapped-line copy joining (English space & Korean),
//    Ctrl+C copy + 1.5s status bar "Copied", Esc & click/tab clear
// ============================================================================

#[test]
fn w3_hangul_width_wrapped_joining_ctrl_c_status_bar_copied_and_esc() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    // Width 40 -> interior content width is 36 cells.
    // Long English wraps at spaces; long unbroken Korean wraps mid-token without spaces.
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        10_000,
        "The quick brown fox jumps over the lazy dog in the park",
        Some("가나다라마바사아자차카타파하가나다라마바사아자차카타파하"),
    )));
    let buf = render_to_buffer(&mut st, 40, 14);
    let (ko_x, ko_y) = find_text_all(&buf, "가나다")[0];
    let (en_x, en_y) = find_text_all(&buf, "The quick")[0];
    let (en2_x, en2_y) = find_text_all(&buf, "park")[0];
    assert!(
        en2_y > en_y,
        "English line must wrap across >= 2 visual lines"
    );

    let t0 = Instant::now();

    // 1. Hangul 2-cell width: dragging from second half of '가' (col +1) to first half of '나' (col +2)
    //    selects full "가나" and highlights both wide glyphs ('가' at +0, '나' at +2), not '다' (+4).
    drag_select(&mut st, ko_x + 1, ko_y, ko_x + 2, ko_y, t0);
    assert_eq!(st.selected_text().as_deref(), Some("가나"));
    let buf_ko = render_to_buffer(&mut st, 40, 14);
    assert!(buf_ko[(ko_x, ko_y)].modifier.contains(Modifier::REVERSED));
    assert!(buf_ko[(ko_x + 2, ko_y)]
        .modifier
        .contains(Modifier::REVERSED));
    assert!(!buf_ko[(ko_x + 4, ko_y)]
        .modifier
        .contains(Modifier::REVERSED));

    // 2. Wrapped unbroken Korean across lines joins WITHOUT space or newline.
    let (ko2_x, ko2_y) = find_text_all(&buf_ko, "파하")[1];
    drag_select(
        &mut st,
        ko_x,
        ko_y,
        ko2_x + 3,
        ko2_y,
        t0 + Duration::from_millis(50),
    );
    assert_eq!(
        st.selected_text().as_deref(),
        Some("가나다라마바사아자차카타파하가나다라마바사아자차카타파하")
    );

    // 3. Wrapped English across lines joins WITH a single space and NO newline.
    drag_select(
        &mut st,
        en_x,
        en_y,
        en2_x + 3,
        en2_y,
        t0 + Duration::from_millis(100),
    );
    assert_eq!(
        st.selected_text().as_deref(),
        Some("The quick brown fox jumps over the lazy dog in the park")
    );

    // 4. Ctrl+C copies selection, clears selection, shows "Copied" on status bar for 1.5s.
    let t_copy = t0 + Duration::from_millis(200);
    let (changed, action) = st.handle_key(ctrl('c'), t_copy);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::CopyToClipboard(
            "The quick brown fox jumps over the lazy dog in the park".to_string()
        )
    );
    assert_eq!(st.selection(), None);
    assert!(st.is_selection_copied());
    assert_eq!(
        st.next_timer_deadline(),
        Some(t_copy + SELECTION_COPY_FEEDBACK_DURATION)
    );
    let buf_copied = render_to_buffer(&mut st, 80, 14);
    let text_copied = buffer_to_text(&buf_copied);
    let status_row = text_copied.lines().last().unwrap_or("");
    assert!(
        status_row.contains("Copied"),
        "expected 'Copied' in status bar, got: {status_row:?}"
    );

    // Not expired at 1499ms; expires at 1500ms.
    assert!(!st.tick(t_copy + Duration::from_millis(1499)));
    assert!(st.is_selection_copied());
    assert!(st.tick(t_copy + Duration::from_millis(1500)));
    assert!(!st.is_selection_copied());

    // 5. Ctrl+C with NO selection on main tab does nothing (does not quit).
    assert_eq!(st.handle_key(ctrl('c'), t_copy), (false, TuiAction::None));

    // 6. Esc clears selection ONLY without closing reply dock.
    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
    let buf_rep = render_to_buffer(&mut st, 60, 18);
    let (rx, ry) = find_text_all(&buf_rep, "The quick")[0];
    drag_select(&mut st, rx, ry, rx + 8, ry, t_copy + Duration::from_secs(2));
    assert!(st.selection().is_some());
    assert!(st.is_reply_open());

    let (esc1_ch, esc1_act) = st.handle_key(press(KeyCode::Esc), t_copy + Duration::from_secs(3));
    assert!(esc1_ch);
    assert_eq!(esc1_act, TuiAction::None);
    assert!(st.selection().is_none(), "first Esc clears selection");
    assert!(st.is_reply_open(), "first Esc must NOT close reply dock");

    // Second Esc (no selection) closes reply dock normally.
    let (esc2_ch, esc2_act) = st.handle_key(press(KeyCode::Esc), t_copy + Duration::from_secs(3));
    assert!(esc2_ch);
    assert_eq!(esc2_act, TuiAction::None);
    assert!(!st.is_reply_open());

    // 7. Switching tabs clears selection.
    let buf_tab = render_to_buffer(&mut st, 60, 18);
    let (tx, ty) = find_text_all(&buf_tab, "The quick")[0];
    drag_select(&mut st, tx, ty, tx + 4, ty, t_copy + Duration::from_secs(4));
    assert!(st.selection().is_some());
    assert!(st.select_tab(ActiveTab::Sessions));
    assert!(st.selection().is_none());
}

// ============================================================================
// 5. Notes (including wrapped keynotes) & Say list selection + copy
// ============================================================================

#[test]
fn w3_notes_and_say_list_selection_copy_cleanly() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("n-copy".to_string())),
        title: "Design Sync".to_string(),
        lines: 4,
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(3_600_000),
            text: "Ship pane selection before saving release notes".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        summary: SummaryState::Done {
            at: Timestamp::from_millis(3_660_000),
            markdown: "- Follow up with QA team on copy rules".to_string(),
        },
        updating: false,
        review: Default::default(),
    }));

    let t0 = Instant::now();
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    assert!(st.handle_paste("지금 출발할게요"));
    let (_, act) = st.handle_key(press(KeyCode::Enter), t0);
    let cid = match act {
        TuiAction::Command(UiCommand::Compose { id, .. }) => id,
        other => panic!("expected Compose, got {other:?}"),
    };
    st.apply_update(UiUpdate::Compose {
        id: cid,
        state: ComposeState::Done {
            text: "Heading out right now".to_string(),
            target: Lang::En,
        },
    });
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    let buf = render_to_buffer(&mut st, 120, 30);

    // Drag across wrapped Notes keynote lines: joins cleanly without hanging-indent padding spaces.
    let (k1_x, k1_y) = find_text_all(&buf, "Ship pane")[0];
    let (k2_x, k2_y) = find_text_all(&buf, "notes")[0];
    drag_select(&mut st, k1_x, k1_y, k2_x + 4, k2_y, t0);
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Notes));
    assert_eq!(
        st.selected_text().as_deref(),
        Some("Ship pane selection before saving release notes")
    );
    // Selection in Notes returns None for selection_time_range().
    assert_eq!(st.selection_time_range(), None);

    // Drag across Say list translated entry: selects substring (and does not include "Copied").
    let (s_x, s_y) = find_text_all(&buf, "Heading out right now")[0];
    drag_select(
        &mut st,
        s_x,
        s_y,
        s_x + 10,
        s_y,
        t0 + Duration::from_millis(500),
    );
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Say));
    assert_eq!(st.selected_text().as_deref(), Some("Heading out"));
    assert_eq!(st.selection_time_range(), None);
}

// ============================================================================
// 6. Paste (Event::Paste, Ctrl+V, newlines -> spaces, 500-char limit, Settings unchanged)
// ============================================================================

#[test]
fn w3_paste_on_live_tab_focuses_say_replaces_newlines_caps_500_and_keeps_settings_paste() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Event::Paste on Live tab focuses Say and replaces \r\n / \n / \r with single spaces.
    assert!(st.handle_paste("Hello\r\nworld\nfrom\rRTT"));
    assert_eq!(st.live_focus(), LiveFocus::Say);
    assert_eq!(st.say_input(), "Hello world from RTT");

    // 500-char limit enforced on fresh and incremental paste.
    let _ = st.handle_key(ctrl('u'), t0);
    assert_eq!(st.say_input(), "");
    let long_paste = "가".repeat(600);
    assert!(st.handle_paste(&long_paste));
    assert_eq!(st.say_input().chars().count(), MAX_SAY_INPUT_CHARS);
    // Additional paste when already at 500 chars does not exceed 500.
    let _ = st.handle_paste("extra");
    assert_eq!(st.say_input().chars().count(), MAX_SAY_INPUT_CHARS);

    // Ctrl+V on Live tab returns PasteFromClipboard (both when Translation or Say is focused).
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert_eq!(
        st.handle_key(ctrl('v'), t0),
        (false, TuiAction::PasteFromClipboard)
    );
    // Korean IME Ctrl+ㅍ also triggers PasteFromClipboard.
    assert_eq!(
        st.handle_key(ctrl('ㅍ'), t0),
        (false, TuiAction::PasteFromClipboard)
    );
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    assert_eq!(st.live_focus(), LiveFocus::Say);
    assert_eq!(
        st.handle_key(ctrl('v'), t0),
        (false, TuiAction::PasteFromClipboard)
    );

    // Settings popup paste remains unchanged (still pastes into Settings KeyInput).
    assert!(st.open_settings());
    st.settings_tab_mut().selected_row = rtt_tui::SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(st.handle_paste("sk-test-settings-key"));
    assert!(st.is_settings_open());
}

// ============================================================================
// 7. `selection_time_range()` across single/multiple/reverse/dialogue entries
// ============================================================================

#[test]
fn w3_selection_time_range_returns_inclusive_entry_timestamps_for_translation_only() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry(1, 10_000, "First line", Some("첫 번째")),
        mk_entry(2, 20_000, "Second line", Some("두 번째")),
        LogEntry {
            id: SentenceId(3),
            at: Timestamp::from_millis(30_000),
            source: "My own line".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
        mk_entry(4, 40_000, "Fourth line", Some("네 번째")),
    ]));

    let buf = render_to_buffer(&mut st, 80, 20);
    assert_eq!(st.selection_time_range(), None);

    let (x1, y1) = find_text_all(&buf, "First line")[0];
    let (x2, y2) = find_text_all(&buf, "Second line")[0];
    let (x3, y3) = find_text_all(&buf, "My own line")[0];
    let (x4, y4) = find_text_all(&buf, "Fourth line")[0];
    let t0 = Instant::now();

    // Single entry selection -> (t2, t2).
    drag_select(&mut st, x2, y2, x2 + 5, y2, t0);
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(20_000),
            Timestamp::from_millis(20_000)
        ))
    );

    // Multi-entry selection spanning dialogue Me row (right-aligned) -> (t1, t3).
    drag_select(&mut st, x1, y1, x3 + 5, y3, t0 + Duration::from_millis(500));
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(10_000),
            Timestamp::from_millis(30_000)
        ))
    );
    // Right-aligned Me row copies cleanly without leading padding spaces.
    assert!(
        st.selected_text().expect("selected").ends_with("My own"),
        "got: {:?}",
        st.selected_text()
    );

    // Reverse drag (bottom to top) still returns ordered (from <= to).
    drag_select(&mut st, x4 + 4, y4, x2, y2, t0 + Duration::from_secs(1));
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(20_000),
            Timestamp::from_millis(40_000)
        ))
    );
}

// ============================================================================
// 8. Older history (K-2), date/Earlier dividers, top banners, and PreviousNote
// ============================================================================

#[test]
fn w3_older_history_dividers_and_banners_omit_chrome_on_copy_and_return_older_timestamps() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);

    // Nov 28 10:00 UTC, Nov 29 09:00 UTC (older), Nov 29 14:00 UTC (live).
    let ts_nov28 = 1_795_860_000_000i64; // 2026-11-28 10:00:00 UTC
    let ts_nov29_old = 1_795_942_800_000i64; // 2026-11-29 09:00:00 UTC
    let ts_nov29_live = 1_795_960_800_000i64; // 2026-11-29 14:00:00 UTC

    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        ts_nov29_live,
        "Live session sentence",
        Some("현재 세션 문장"),
    )));
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![
            mk_entry(
                100_000_001,
                ts_nov28,
                "Yesterday older line",
                Some("어제 옛 기록"),
            ),
            mk_entry(
                100_000_002,
                ts_nov29_old,
                "Earlier today older line",
                Some("오늘 이전 기록"),
            ),
        ],
        reached_start: true,
    });

    let buf = render_to_buffer(&mut st, 80, 26);
    let screen = buffer_to_text(&buf);
    assert!(screen.contains("Start of saved history"), "{screen}");
    assert!(screen.contains("── Nov 28 ──"), "{screen}");
    assert!(screen.contains("── Nov 29 ──"), "{screen}");
    assert!(screen.contains("── Earlier ──"), "{screen}");

    let (ban_x, ban_y) = find_text_all(&buf, "Start of saved history")[0];
    let (old1_x, old1_y) = find_text_all(&buf, "Yesterday older line")[0];
    let (div_x, div_y) = find_text_all(&buf, "── Earlier ──")[0];
    let (live_x, live_y) = find_text_all(&buf, "Live session sentence")[0];
    let t0 = Instant::now();

    // 1. Dragging from top banner into the first older entry omits the banner on copy
    //    and returns the older entry's timestamp.
    drag_select(&mut st, ban_x, ban_y, old1_x + 19, old1_y, t0);
    assert_eq!(
        st.selected_text().as_deref(),
        Some("어제 옛 기록\nYesterday older line")
    );
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(ts_nov28),
            Timestamp::from_millis(ts_nov28),
        ))
    );

    // 2. Dragging across older entries, date divider, Earlier divider, and live entry
    //    omits all divider text and spans (older_at, live_at).
    drag_select(
        &mut st,
        old1_x,
        old1_y,
        live_x + 20,
        live_y,
        t0 + Duration::from_millis(500),
    );
    let copied = st.selected_text().expect("selected text");
    assert!(
        !copied.contains("── Nov 29 ──"),
        "must omit date divider: {copied:?}"
    );
    assert!(
        !copied.contains("── Earlier ──"),
        "must omit Earlier divider: {copied:?}"
    );
    assert!(copied.contains("Yesterday older line"), "{copied:?}");
    assert!(copied.contains("Earlier today older line"), "{copied:?}");
    assert!(copied.contains("Live session sentence"), "{copied:?}");
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(ts_nov28),
            Timestamp::from_millis(ts_nov29_live),
        ))
    );

    // 3. Dragging only over a divider copies nothing and yields None for selection_time_range.
    drag_select(
        &mut st,
        div_x,
        div_y,
        div_x + 10,
        div_y,
        t0 + Duration::from_secs(1),
    );
    assert_eq!(st.selected_text().as_deref(), Some(""));
    assert_eq!(st.selection_time_range(), None);
    assert_eq!(
        st.handle_key(ctrl('c'), t0 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );

    // 4. Active selection on a live row stays anchored when more older history is prepended.
    drag_select(
        &mut st,
        live_x,
        live_y,
        live_x + 11,
        live_y,
        t0 + Duration::from_secs(2),
    );
    assert_eq!(st.selected_text().as_deref(), Some("Live session"));
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry(
            100_000_000,
            ts_nov28 - 86_400_000,
            "Even earlier entry",
            Some("더 옛 기록"),
        )],
        reached_start: true,
    });
    let _ = render_to_buffer(&mut st, 80, 26);
    assert_eq!(st.selected_text().as_deref(), Some("Live session"));
    assert_eq!(
        st.selection_time_range(),
        Some((
            Timestamp::from_millis(ts_nov29_live),
            Timestamp::from_millis(ts_nov29_live),
        ))
    );
}

#[test]
fn w3_previous_note_selection_and_live_save_preserves_selection() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        50_000,
        "Current meeting line",
        Some("현재 회의 줄"),
    )));
    st.apply_update(UiUpdate::PreviousNote(NotesView {
        id: Some(NoteId("20261129-1436-abcd".to_string())),
        title: "Yesterday sync".to_string(),
        lines: 12,
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(40_000),
            text: "Review previous note selection behavior".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        summary: SummaryState::Done {
            at: Timestamp::from_millis(45_000),
            markdown: "- Previous summary bullet".to_string(),
        },
        updating: false,
        review: Default::default(),
    }));
    assert!(st.is_showing_previous_note());

    let buf = render_to_buffer(&mut st, 120, 30);
    let screen = buffer_to_text(&buf);
    assert!(screen.contains("Previous note · Nov 29 14:36"), "{screen}");

    // 1. Selecting and copying text inside PreviousNote works cleanly.
    let (p1_x, p1_y) = find_text_all(&buf, "Review previous")[0];
    let (p2_x, p2_y) = find_text_all(&buf, "behavior")[0];
    let t0 = Instant::now();
    drag_select(&mut st, p1_x, p1_y, p2_x + 7, p2_y, t0);
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Notes));
    assert_eq!(
        st.selected_text().as_deref(),
        Some("Review previous note selection behavior")
    );
    assert_eq!(st.selection_time_range(), None);
    let (ch, act) = st.handle_key(ctrl('c'), t0 + Duration::from_millis(100));
    assert!(ch);
    assert_eq!(
        act,
        TuiAction::CopyToClipboard("Review previous note selection behavior".to_string())
    );

    // 2. Opening Ctrl+S (LiveSave) preserves an active Translation selection for M2,
    //    blocks paste into Say, and Esc closes LiveSave instead of clearing selection first.
    let (tr_x, tr_y) = find_text_all(&buf, "Current meeting line")[0];
    drag_select(
        &mut st,
        tr_x,
        tr_y,
        tr_x + 14,
        tr_y,
        t0 + Duration::from_millis(500),
    );
    assert_eq!(st.selected_text().as_deref(), Some("Current meeting"));

    let (open_ch, _) = st.handle_key(ctrl('s'), t0 + Duration::from_millis(600));
    assert!(open_ch);
    assert!(st.is_save_panel_open());
    assert_eq!(st.selected_text().as_deref(), Some("Current meeting"));
    assert!(!st.handle_paste("ignored while save panel is open"));
    assert_eq!(st.say_input(), "");

    let (esc_ch, _) = st.handle_key(press(KeyCode::Esc), t0 + Duration::from_millis(700));
    assert!(esc_ch);
    assert!(!st.is_save_panel_open());
    assert_eq!(st.selected_text().as_deref(), Some("Current meeting"));
}
