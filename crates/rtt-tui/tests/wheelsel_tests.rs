//! W2 wheelsel M1 tests (`docs/wheelsel-plan.md` sections 2, 3, and 5):
//! 1. Translation pane drag-select + wheel up twice (6 lines) + Ctrl+C spans off-screen lines
//! 2. Same wheel-while-selecting flow on Keynotes, Summary (does not scroll Keynotes), and Say
//! 3. Wheel while pointer is outside the selected pane scrolls only the selected pane
//! 4. WS-3: press -> wheel -> release without prior drag anchors at pre-scroll position
//! 5. WS-4: wheel at top/bottom boundary does not scroll, returns `changed = false`, recomputes head
//! 6. WS-5: wheel during splitter drag is ignored and changes nothing
//! 7. WS-6: wheel when not selecting behaves as before without creating a selection

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use rtt_core::{
    CaptionLocale, ComposeState, EntryState, Keynote, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::hit::{HitTarget, WHEEL_STEP};
use rtt_tui::layout::Splitter;
use rtt_tui::test_support::{find_text, render_to_buffer, wheel};
use rtt_tui::{FakeSettingsBackend, SelectablePane, Theme, TuiAction, TuiState};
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

fn scroll_ev(down: bool, x: u16, y: u16) -> MouseEvent {
    mouse_ev(
        if down {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        },
        x,
        y,
    )
}

fn mk_entry(id: u64, at_ms: i64, source: &str, translation: Option<&str>) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(at_ms),
        source: source.to_string(),
        translation: translation.map(str::to_string),
        state: EntryState::Done,
        speaker: None,
        lang: Some(Lang::En),
        speaker_label: None,
    }
}

fn long_summary_markdown() -> String {
    let mut out = String::from("## Overview\nTop summary line for wheel select.\n\n## Decisions\n");
    for i in 1..=18 {
        out.push_str(&format!("- Decision {i:02}: summary detail line {i:02}.\n"));
    }
    out.push_str("\n## Closing\nFinal summary line at bottom.");
    out
}

fn make_populated_state() -> TuiState {
    let base_ms = 1_795_703_520_000i64;
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });

    let entries: Vec<LogEntry> = (1..=25)
        .map(|i| {
            mk_entry(
                i,
                base_ms + i as i64 * 10_000,
                &format!("English sentence {i:02} content"),
                Some(&format!("Translated line {i:02} body")),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(entries));

    let keynotes: Vec<Keynote> = (1..=20)
        .map(|i| Keynote {
            at: Timestamp::from_millis(base_ms + i * 60_000),
            text: format!("Keypoint {i:02}: notes detail item."),
            kind: rtt_core::KeynoteKind::Auto,
        })
        .collect();
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-140000".to_string())),
        title: "RTT 2026-11-29 14:00".to_string(),
        lines: 60,
        keynotes,
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: long_summary_markdown(),
        },
        review: ReviewState::Idle,
    }));

    // Populate Say list so it overflows too.
    let t0 = Instant::now();
    for i in 1..=12 {
        let _ = st.handle_key(press(KeyCode::Char('i')), t0);
        assert!(st.handle_paste(&format!("Say source {i:02}")));
        let (_, act) = st.handle_key(press(KeyCode::Enter), t0);
        let id = match act {
            TuiAction::Command(UiCommand::Compose { id, .. }) => id,
            other => panic!("expected Compose, got {other:?}"),
        };
        st.apply_update(UiUpdate::Compose {
            id,
            state: ComposeState::Done {
                text: format!("Say translated {i:02} line"),
                target: Lang::En,
            },
        });
        let _ = st.handle_key(press(KeyCode::Esc), t0);
    }

    st
}

// ============================================================================
// 1. Translation drag-select + wheel up twice (6 lines) + Ctrl+C off-screen copy
// ============================================================================

#[test]
fn ws1_translation_drag_select_wheel_up_twice_extends_across_offscreen_lines() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    let ptr_before = st
        .pane_selectable_lines(SelectablePane::Translation)
        .as_slice()
        .as_ptr();
    let initial_top = st.scroll_top();
    assert!(initial_top >= 2 * WHEEL_STEP, "need scrollable history");

    let (x0, y0) = find_text(&buf, "English sentence 25").expect("bottom translation line");
    let end_x = x0 + 26;
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), end_x, y0),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), end_x - 5, y0),
        t0 + Duration::from_millis(20),
    );
    let anchor_before = st.selection().expect("selection started").anchor;

    // Wheel up twice while holding left button: scrolls up 2 * WHEEL_STEP = 6 lines.
    assert_eq!(
        st.handle_mouse(
            scroll_ev(false, end_x - 5, y0),
            t0 + Duration::from_millis(40),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), initial_top - WHEEL_STEP);
    assert_eq!(
        st.handle_mouse(
            scroll_ev(false, end_x - 5, y0),
            t0 + Duration::from_millis(60),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), initial_top - 2 * WHEEL_STEP);

    // Anchor stayed at the original content line; head moved up by 6 lines under the pointer.
    let sel = st.selection().expect("selection still active");
    assert_eq!(sel.pane, SelectablePane::Translation);
    assert_eq!(sel.anchor, anchor_before);
    assert_eq!(sel.head.0, anchor_before.0 - 2 * WHEEL_STEP);

    // Continue wheeling up further so the anchor scrolls completely off-screen, then release & copy.
    for step in 0..8 {
        let _ = st.handle_mouse(
            scroll_ev(false, x0, y0.saturating_sub(5)),
            t0 + Duration::from_millis(80 + step * 20),
        );
    }
    let _ = render_to_buffer(&mut st, 120, 30);
    // C-3: cache backing allocation is reused across wheel-select renders.
    assert_eq!(
        ptr_before,
        st.pane_selectable_lines(SelectablePane::Translation)
            .as_slice()
            .as_ptr(),
        "wheel-select scrolling must not reallocate SelectableLines"
    );

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            x0,
            y0.saturating_sub(5),
        ),
        t0 + Duration::from_millis(400),
    );
    let (copied_ch, copied_act) = st.handle_key(ctrl('c'), t0 + Duration::from_millis(450));
    assert!(copied_ch);
    let copied = match copied_act {
        TuiAction::CopyToClipboard(text) => text,
        other => panic!("expected CopyToClipboard, got {other:?}"),
    };
    assert!(
        copied.contains("English sentence 25") && copied.contains("English sentence 16"),
        "copied text should span off-screen lines:\n{copied}"
    );
}

// ============================================================================
// 2. Keynotes, Summary (without scrolling Keynotes), and Say panes
// ============================================================================

#[test]
fn ws2_keynotes_summary_and_say_wheel_select_independently() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    // A. Keynotes: drag-select + wheel up twice scrolls ONLY keynotes (6 lines), never mixes summary.
    let kn_top0 = st.notes_scroll_top();
    let sum_top0 = st.summary_scroll_top();
    let (kx, ky) = find_text(&buf, "Keypoint 20").expect("bottom keynote");
    let kn_end_x = kx + 20;
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), kn_end_x, ky),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), kx, ky),
        t0 + Duration::from_millis(20),
    );
    let kn_anchor = st.selection().expect("notes selection").anchor;
    assert_eq!(
        st.handle_mouse(scroll_ev(false, kx, ky), t0 + Duration::from_millis(40)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(false, kx, ky), t0 + Duration::from_millis(60)),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), kn_top0 - 2 * WHEEL_STEP);
    assert_eq!(st.summary_scroll_top(), sum_top0);
    let kn_sel = st.selection().expect("notes sel");
    assert_eq!(kn_sel.pane, SelectablePane::Notes);
    assert_eq!(kn_sel.anchor, kn_anchor);
    assert_eq!(kn_sel.head.0, kn_anchor.0 - 2 * WHEEL_STEP);
    let kn_text = st.selected_text().expect("keynotes selected");
    assert!(
        kn_text.contains("Keypoint 20") && kn_text.contains("Keypoint 14"),
        "{kn_text}"
    );
    assert!(
        !kn_text.contains("Overview") && !kn_text.contains("Decision"),
        "{kn_text}"
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), kx, ky),
        t0 + Duration::from_millis(80),
    );

    // B. Summary: drag-select + wheel down twice scrolls ONLY summary (6 lines), Keynotes unchanged!
    st.notes_scroll_end();
    let buf2 = render_to_buffer(&mut st, 120, 30);
    let kn_top_before = st.notes_scroll_top();
    let (sx, sy) = find_text(&buf2, "Overview").expect("summary top");
    let t1 = t0 + Duration::from_secs(1);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sx, sy),
        t1,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), sx + 14, sy),
        t1 + Duration::from_millis(20),
    );
    let sum_anchor = st.selection().expect("summary selection").anchor;
    assert_eq!(
        st.handle_mouse(scroll_ev(true, sx + 14, sy), t1 + Duration::from_millis(40)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(true, sx + 14, sy), t1 + Duration::from_millis(60)),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), 2 * WHEEL_STEP);
    assert_eq!(st.notes_scroll_top(), kn_top_before);
    assert!(st.is_notes_following());
    let sum_sel = st.selection().expect("summary sel");
    assert_eq!(sum_sel.pane, SelectablePane::Summary);
    assert_eq!(sum_sel.anchor, sum_anchor);
    assert_eq!(sum_sel.head.0, sum_anchor.0 + 2 * WHEEL_STEP);
    let sum_text = st.selected_text().expect("summary text");
    assert!(
        sum_text.contains("Overview") && sum_text.contains("Decision 03"),
        "{sum_text}"
    );
    assert!(!sum_text.contains("Keypoint"), "{sum_text}");
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sx + 14, sy),
        t1 + Duration::from_millis(80),
    );

    // C. Say list: drag-select + wheel up twice scrolls ONLY Say list (6 lines).
    let buf3 = render_to_buffer(&mut st, 120, 30);
    let say_top0 = st.say_scroll_top();
    assert!(say_top0 >= 2 * WHEEL_STEP, "need scrollable Say list");
    let tr_top_before = st.scroll_top();
    let (yx, yy) = find_text(&buf3, "Say translated 12").expect("bottom Say entry");
    let t2 = t0 + Duration::from_secs(2);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), yx, yy),
        t2,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), yx + 6, yy),
        t2 + Duration::from_millis(20),
    );
    let say_anchor = st.selection().expect("say selection").anchor;
    assert_eq!(
        st.handle_mouse(scroll_ev(false, yx + 6, yy), t2 + Duration::from_millis(40)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(false, yx + 6, yy), t2 + Duration::from_millis(60)),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_scroll_top(), say_top0 - 2 * WHEEL_STEP);
    assert_eq!(st.scroll_top(), tr_top_before);
    let say_sel = st.selection().expect("say sel");
    assert_eq!(say_sel.pane, SelectablePane::Say);
    assert_eq!(say_sel.anchor, say_anchor);
    assert_eq!(say_sel.head.0, say_anchor.0 - 2 * WHEEL_STEP);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), yx + 6, yy),
        t2 + Duration::from_millis(80),
    );
}

// ============================================================================
// 3. Wheel while pointer is outside the selected pane scrolls only selected pane
// ============================================================================

#[test]
fn ws3_wheel_with_pointer_over_another_pane_scrolls_only_selected_pane() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    let (sx, sy) = find_text(&buf, "Overview").expect("summary body");
    let (tx, ty) = find_text(&buf, "English sentence 25").expect("translation body");
    let tr_top_before = st.scroll_top();
    let kn_top_before = st.notes_scroll_top();

    // Start selection in Summary, then move pointer over Translation and roll wheel down.
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sx, sy),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), tx, ty),
        t0 + Duration::from_millis(20),
    );
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );

    assert_eq!(
        st.handle_mouse(scroll_ev(true, tx, ty), t0 + Duration::from_millis(40)),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), WHEEL_STEP);
    assert_eq!(st.scroll_top(), tr_top_before);
    assert_eq!(st.notes_scroll_top(), kn_top_before);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Summary)
    );

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), tx, ty),
        t0 + Duration::from_millis(60),
    );
}

// ============================================================================
// 4. WS-3: press -> wheel -> release without prior drag
// ============================================================================

#[test]
fn ws4_press_wheel_release_without_drag_starts_selection_from_prescroll_anchor() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    // Summary starts at top (0): press on "Overview", wheel DOWN without dragging, release!
    let (sx, sy) = find_text(&buf, "Overview").expect("summary top");
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sx, sy),
        t0,
    );
    assert_eq!(
        st.selection(),
        None,
        "plain press does not start selection yet"
    );

    assert_eq!(
        st.handle_mouse(scroll_ev(true, sx, sy), t0 + Duration::from_millis(20)),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), WHEEL_STEP);
    let sel = st
        .selection()
        .expect("wheel while button held starts selection");
    assert_eq!(sel.pane, SelectablePane::Summary);
    assert_eq!(
        sel.anchor,
        (0, 0),
        "anchor must reflect pre-scroll position"
    );
    assert_eq!(
        sel.head,
        (WHEEL_STEP, 0),
        "head must reflect post-scroll position"
    );

    // Second wheel down while still held extends past "Decisions" into the decision bullets.
    assert_eq!(
        st.handle_mouse(scroll_ev(true, sx, sy), t0 + Duration::from_millis(30)),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), 2 * WHEEL_STEP);

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sx, sy),
        t0 + Duration::from_millis(40),
    );
    let text = st.selected_text().expect("selected text");
    assert!(text.starts_with("Overview"), "got: {text:?}");
    assert!(text.contains("Decisions"), "got: {text:?}");

    // Also test Translation (starts at bottom): press -> wheel UP -> release!
    let t1 = t0 + Duration::from_secs(1);
    let buf2 = render_to_buffer(&mut st, 120, 30);
    let (tx, ty) = find_text(&buf2, "English sentence 25").expect("bottom translation");
    let tr_top0 = st.scroll_top();
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), tx, ty),
        t1,
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(false, tx, ty), t1 + Duration::from_millis(20)),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), tr_top0 - WHEEL_STEP);
    let sel_tr = st.selection().expect("translation WS-3 selection");
    assert_eq!(sel_tr.pane, SelectablePane::Translation);
    assert_eq!(sel_tr.head.0, sel_tr.anchor.0 - WHEEL_STEP);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), tx, ty),
        t1 + Duration::from_millis(40),
    );
    let tr_text = st.selected_text().expect("tr selected");
    assert!(tr_text.contains("English sentence 24"), "got: {tr_text:?}");
}

// ============================================================================
// 5. WS-4: wheel at pane top/bottom returns changed=false and recomputes head
// ============================================================================

#[test]
fn ws5_wheel_at_pane_edges_does_not_scroll_and_only_dirties_when_head_moves() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    // Summary is already at top (scroll_top = 0). Start selection, then wheel UP at same pointer.
    let (sx, sy) = find_text(&buf, "Overview").expect("summary top");
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sx, sy),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), sx + 4, sy),
        t0 + Duration::from_millis(20),
    );
    assert_eq!(st.summary_scroll_top(), 0);
    let sel_before = st.selection().expect("summary sel");

    // Wheeling UP at top with unchanged pointer -> cannot scroll, head unchanged -> changed=false.
    assert_eq!(
        st.handle_mouse(scroll_ev(false, sx + 4, sy), t0 + Duration::from_millis(40)),
        (false, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), 0);
    assert_eq!(st.selection(), Some(sel_before));

    // Wheeling UP at top with a DIFFERENT pointer col -> cannot scroll, head recomputed -> changed=true.
    assert_eq!(
        st.handle_mouse(scroll_ev(false, sx + 7, sy), t0 + Duration::from_millis(60)),
        (true, TuiAction::None)
    );
    assert_eq!(st.summary_scroll_top(), 0);
    assert_eq!(st.selection().expect("sel").head.1, sel_before.head.1 + 3);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sx + 7, sy),
        t0 + Duration::from_millis(80),
    );

    // Translation is already at bottom (follow = true). Start selection, then wheel DOWN at same pointer.
    let t1 = t0 + Duration::from_secs(1);
    let (tx, ty) = find_text(&buf, "English sentence 25").expect("bottom translation");
    let tr_top_bottom = st.scroll_top();
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), tx, ty),
        t1,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), tx + 5, ty),
        t1 + Duration::from_millis(20),
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(true, tx + 5, ty), t1 + Duration::from_millis(40)),
        (false, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), tr_top_bottom);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), tx + 5, ty),
        t1 + Duration::from_millis(60),
    );
}

// ============================================================================
// 6. WS-5: wheel during splitter drag is ignored and changes nothing
// ============================================================================

#[test]
fn ws6_wheel_during_splitter_drag_is_ignored() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let splitter_rect = st
        .hit_map()
        .entries()
        .iter()
        .find(|(_, t)| *t == HitTarget::Splitter(Splitter::SummaryHeight))
        .map(|(r, _)| *r)
        .expect("SummaryHeight splitter");

    let sizes_before = st.pane_sizes();
    let notes_top_before = st.notes_scroll_top();
    let sum_top_before = st.summary_scroll_top();

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            splitter_rect.x,
            splitter_rect.y,
        ),
        t0,
    );
    assert_eq!(
        st.handle_mouse(
            scroll_ev(true, splitter_rect.x, splitter_rect.y),
            t0 + Duration::from_millis(20),
        ),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(
            scroll_ev(false, splitter_rect.x, splitter_rect.y),
            t0 + Duration::from_millis(40),
        ),
        (false, TuiAction::None)
    );
    assert_eq!(st.pane_sizes(), sizes_before);
    assert_eq!(st.notes_scroll_top(), notes_top_before);
    assert_eq!(st.summary_scroll_top(), sum_top_before);
    assert_eq!(st.selection(), None);

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            splitter_rect.x,
            splitter_rect.y,
        ),
        t0 + Duration::from_millis(60),
    );
}

// ============================================================================
// 7. WS-6: wheel when not selecting scrolls normally without creating selection
// ============================================================================

#[test]
fn ws7_wheel_without_selection_scrolls_pane_under_pointer_without_selecting() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    let (tx, ty) = find_text(&buf, "English sentence 25").expect("translation");
    let (sx, sy) = find_text(&buf, "Overview").expect("summary");
    let tr_top0 = st.scroll_top();

    assert_eq!(wheel(&mut st, tx, ty, false, t0), (true, TuiAction::None));
    assert_eq!(st.scroll_top(), tr_top0 - WHEEL_STEP);
    assert_eq!(st.selection(), None);

    assert_eq!(wheel(&mut st, sx, sy, true, t0), (true, TuiAction::None));
    assert_eq!(st.summary_scroll_top(), WHEEL_STEP);
    assert_eq!(st.selection(), None);
}
