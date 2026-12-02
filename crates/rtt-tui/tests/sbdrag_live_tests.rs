//! W2 sbdrag M1 tests (`docs/sbdrag-plan.md` sections 2 & 5):
//! 1. Translation pane while following: press bottom of scrollbar column and drag up ->
//!    disengages follow, `scroll_top` matches SB-2 formula, re-rendered thumb sits at pointer y ± 1
//! 2. Dragging down to the bottom re-engages follow mode
//! 3. Reaching the top fires `UiCommand::LoadOlderHistory` exactly once (duplicate guard intact)
//! 4. Keynotes, Summary (without moving Keynotes), and Say list scrollbars drag identically
//! 5. Dragging continues tracking `y` even when pointer leaves the scrollbar column / pane
//! 6. Pressing/dragging a scrollbar preserves any existing selection and pane focus
//! 7. Wheel events during an active scrollbar drag are discarded (and non-drag wheel over scrollbar works)
//! 8. Splitter columns/rows still act as splitter drags and win over adjacent scrollbars

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, ComposeState, EntryState, Keynote, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::hit::{HitTarget, ScrollTarget, WHEEL_STEP};
use rtt_tui::layout::Splitter;
use rtt_tui::test_support::{find_text, render_to_buffer, wheel};
use rtt_tui::{
    FakeSettingsBackend, LiveFocus, SelectablePane, Theme, TuiAction, TuiState,
    SCROLLBAR_THUMB_SYMBOL,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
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

fn expected_sb_top(sb: Rect, max_scroll: usize, y: u16) -> usize {
    if sb.height <= 1 || max_scroll == 0 {
        return 0;
    }
    let max_p = usize::from(sb.height - 1);
    let p = usize::from(y.saturating_sub(sb.y)).min(max_p);
    let num = (p as u128) * (max_scroll as u128) + (max_p as u128) / 2;
    (num / (max_p as u128)) as usize
}

fn find_scrollbar_rect(st: &TuiState, target: ScrollTarget) -> Rect {
    st.hit_map()
        .entries()
        .iter()
        .rev()
        .find(|(_, t)| *t == HitTarget::Scrollbar(target))
        .map(|(r, _)| *r)
        .unwrap_or_else(|| panic!("expected HitTarget::Scrollbar({target:?})"))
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
    let mut out =
        String::from("## Overview\nTop summary line for scrollbar drag.\n\n## Decisions\n");
    for i in 1..=20 {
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

    let entries: Vec<LogEntry> = (1..=30)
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

    let keynotes: Vec<Keynote> = (1..=24)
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

    let t0 = Instant::now();
    for i in 1..=14 {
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
// 1. Translation while following: press bottom of scrollbar col, drag up, thumb at y +- 1
// ============================================================================

#[test]
fn sb1_translation_follow_press_bottom_drag_up_updates_scroll_top_and_thumb() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf0 = render_to_buffer(&mut st, 120, 30);

    assert!(st.is_following());
    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let max_scroll = st.scroll_top();
    assert!(max_scroll > 10, "need scrollable translation history");

    // SB-8: While following, scrollbar glyph is hidden even though hit target is registered.
    let visible_thumbs_following = (sb.y..sb.y + sb.height)
        .filter(|&y| buf0[(sb.x, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
        .count();
    assert_eq!(visible_thumbs_following, 0);

    // Press bottom of scrollbar column, then drag up to midpoint row.
    let bottom_y = sb.y + sb.height - 1;
    let mid_y = sb.y + sb.height / 2;
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, bottom_y),
            t0,
        ),
        (false, TuiAction::None)
    );
    assert!(st.is_following());

    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), sb.x, mid_y),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert!(!st.is_following());
    let want_top = expected_sb_top(sb, max_scroll, mid_y);
    assert_eq!(st.scroll_top(), want_top);

    // Re-render and confirm thumb sits within +-1 row of pointer mid_y.
    let buf1 = render_to_buffer(&mut st, 120, 30);
    let thumb_rows: Vec<u16> = (sb.y..sb.y + sb.height)
        .filter(|&y| buf1[(sb.x, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
        .collect();
    assert!(
        !thumb_rows.is_empty(),
        "scrollbar thumb should now be visible"
    );
    assert!(
        thumb_rows.iter().any(|&ry| ry.abs_diff(mid_y) <= 1),
        "expected thumb near row {mid_y}, got {thumb_rows:?}"
    );

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sb.x, mid_y),
        t0 + Duration::from_millis(40),
    );
}

// ============================================================================
// 2. Dragging down to the bottom re-engages follow mode
// ============================================================================

#[test]
fn sb2_translation_drag_to_bottom_resumes_follow() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let max_scroll = st.scroll_top();
    let mid_y = sb.y + sb.height / 3;
    let bottom_y = sb.y + sb.height - 1;

    // Jump up first so follow is false.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, mid_y),
            t0,
        ),
        (true, TuiAction::None)
    );
    assert!(!st.is_following());
    assert!(st.scroll_top() < max_scroll);

    // Drag to bottom -> resumes follow mode and reaches max_scroll.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), sb.x, bottom_y),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert!(st.is_following());
    assert_eq!(st.scroll_top(), max_scroll);

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sb.x, bottom_y),
        t0 + Duration::from_millis(40),
    );
}

// ============================================================================
// 3. Reaching the top triggers LoadOlderHistory once (duplicate guard intact)
// ============================================================================

#[test]
fn sb3_translation_drag_to_top_requests_older_history_once() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let mid_y = sb.y + sb.height / 2;

    // Press midpoint first, then drag to top row -> LoadOlderHistory emitted once.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, mid_y),
            t0,
        ),
        (true, TuiAction::None)
    );
    let (changed, act) = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), sb.x, sb.y),
        t0 + Duration::from_millis(20),
    );
    assert!(changed);
    assert_eq!(st.scroll_top(), 0);
    assert!(
        matches!(act, TuiAction::Command(UiCommand::LoadOlderHistory { .. })),
        "expected LoadOlderHistory, got {act:?}"
    );

    // Continuing to drag at/above top does NOT emit a duplicate request.
    let (changed2, act2) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            sb.x,
            sb.y.saturating_sub(1),
        ),
        t0 + Duration::from_millis(40),
    );
    assert!(!changed2);
    assert_eq!(act2, TuiAction::None);

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sb.x, sb.y),
        t0 + Duration::from_millis(60),
    );
}

// ============================================================================
// 4. Keynotes, Summary (without moving Keynotes), and Say list scrollbars
// ============================================================================

#[test]
fn sb4_keynotes_summary_and_say_scrollbars_drag_independently() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    // A. Keynotes: press top -> scrolls to 0, disengages follow; drag bottom -> resumes follow.
    let kn_sb = find_scrollbar_rect(&st, ScrollTarget::Keynotes);
    let kn_max = st.notes_scroll_top();
    let sum_top0 = st.summary_scroll_top();
    assert!(kn_max > 5);
    assert!(st.is_notes_following());

    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), kn_sb.x, kn_sb.y),
            t0,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), 0);
    assert!(!st.is_notes_following());
    assert_eq!(st.summary_scroll_top(), sum_top0);

    let kn_mid = kn_sb.y + kn_sb.height / 2;
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), kn_sb.x, kn_mid),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.notes_scroll_top(),
        expected_sb_top(kn_sb, kn_max, kn_mid)
    );

    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                kn_sb.x,
                kn_sb.y + kn_sb.height - 1,
            ),
            t0 + Duration::from_millis(40),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), kn_max);
    assert!(st.is_notes_following());
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            kn_sb.x,
            kn_sb.y + kn_sb.height - 1,
        ),
        t0 + Duration::from_millis(60),
    );

    // B. Summary: press middle & drag bottom -> ONLY summary scrolls, Keynotes untouched!
    let sum_sb = find_scrollbar_rect(&st, ScrollTarget::Summary);
    let kn_top_before = st.notes_scroll_top();
    assert_eq!(st.summary_scroll_top(), 0);
    let t1 = t0 + Duration::from_secs(1);

    let sum_mid = sum_sb.y + sum_sb.height / 2;
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sum_sb.x, sum_mid),
            t1,
        ),
        (true, TuiAction::None)
    );
    let sum_after_mid = st.summary_scroll_top();
    assert!(sum_after_mid > 0);
    assert_eq!(st.notes_scroll_top(), kn_top_before);
    assert!(st.is_notes_following());

    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                sum_sb.x,
                sum_sb.y + sum_sb.height - 1,
            ),
            t1 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    let sum_max = st.summary_scroll_top();
    assert!(sum_max > sum_after_mid);
    assert_eq!(sum_after_mid, expected_sb_top(sum_sb, sum_max, sum_mid));
    assert_eq!(st.notes_scroll_top(), kn_top_before);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            sum_sb.x,
            sum_sb.y + sum_sb.height - 1,
        ),
        t1 + Duration::from_millis(40),
    );

    // C. Say list: press top -> scrolls to 0, drag bottom -> returns to bottom.
    let say_sb = find_scrollbar_rect(&st, ScrollTarget::SayList);
    let say_max = st.say_scroll_top();
    assert!(say_max > 3);
    let tr_top_before = st.scroll_top();
    let t2 = t0 + Duration::from_secs(2);

    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), say_sb.x, say_sb.y),
            t2,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_scroll_top(), 0);
    assert_eq!(st.scroll_top(), tr_top_before);

    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                say_sb.x,
                say_sb.y + say_sb.height - 1,
            ),
            t2 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_scroll_top(), say_max);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            say_sb.x,
            say_sb.y + say_sb.height - 1,
        ),
        t2 + Duration::from_millis(40),
    );
}

// ============================================================================
// 5. Dragging continues tracking y even when pointer leaves the scrollbar / pane
// ============================================================================

#[test]
fn sb5_drag_outside_scrollbar_and_pane_still_follows_y() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let max_scroll = st.scroll_top();
    let bottom_y = sb.y + sb.height - 1;
    let target_y = sb.y + 3;

    // Press at bottom of Translation scrollbar, then drag far right (over Notes pane!) at target_y.
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, bottom_y),
        t0,
    );
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), 115, target_y),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), expected_sb_top(sb, max_scroll, target_y));

    // Drag past bottom of screen (clamps to bottom and resumes follow).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), 0, 29),
            t0 + Duration::from_millis(40),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), max_scroll);
    assert!(st.is_following());

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), 0, 29),
        t0 + Duration::from_millis(60),
    );
}

// ============================================================================
// 6. Scrollbar press/drag preserves existing selection and pane focus
// ============================================================================

#[test]
fn sb6_scrollbar_drag_preserves_existing_selection_and_focus() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);

    // Focus Notes and create an active selection in Translation.
    let (tx, ty) = find_text(&buf, "English sentence 30").expect("translation text");
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), tx, ty),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), tx + 10, ty),
        t0 + Duration::from_millis(20),
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), tx + 10, ty),
        t0 + Duration::from_millis(40),
    );
    let sel_before = st.selection().expect("selection exists");
    assert_eq!(sel_before.pane, SelectablePane::Translation);

    // Switch focus to Notes via arrow key (keeps selection).
    let _ = st.handle_key(press(KeyCode::Right), t0 + Duration::from_millis(60));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(st.selection(), Some(sel_before));

    // Press & drag Summary scrollbar: selection and focus MUST both remain unchanged!
    let sum_sb = find_scrollbar_rect(&st, ScrollTarget::Summary);
    let t1 = t0 + Duration::from_secs(1);
    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                sum_sb.x,
                sum_sb.y + sum_sb.height / 2,
            ),
            t1,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                sum_sb.x,
                sum_sb.y + sum_sb.height - 1,
            ),
            t1 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            sum_sb.x,
            sum_sb.y + sum_sb.height - 1,
        ),
        t1 + Duration::from_millis(40),
    );
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
}

// ============================================================================
// 7. Wheel during scrollbar drag is discarded; wheel without drag scrolls pane
// ============================================================================

#[test]
fn sb7_wheel_during_scrollbar_drag_is_discarded_and_idle_wheel_scrolls_pane() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let mid_y = sb.y + sb.height / 2;

    // Press scrollbar midpoint -> active scrollbar drag.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, mid_y),
            t0,
        ),
        (true, TuiAction::None)
    );
    let top_during_drag = st.scroll_top();

    // Wheel up/down during drag is discarded (returns false, scroll_top unchanged).
    assert_eq!(
        st.handle_mouse(
            scroll_ev(false, sb.x, mid_y),
            t0 + Duration::from_millis(20)
        ),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(scroll_ev(true, sb.x, mid_y), t0 + Duration::from_millis(30)),
        (false, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), top_during_drag);

    // Release drag.
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sb.x, mid_y),
        t0 + Duration::from_millis(50),
    );

    // SB-6: Wheel over scrollbar column when NOT dragging scrolls the pane by WHEEL_STEP.
    assert_eq!(
        wheel(&mut st, sb.x, mid_y, false, t0 + Duration::from_millis(80)),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), top_during_drag - WHEEL_STEP);
}

// ============================================================================
// 8. Splitter column still acts as splitter drag (wins over adjacent scrollbar)
// ============================================================================

#[test]
fn sb8_splitter_column_still_drags_splitter_and_not_scrollbar() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let tr_sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    let notes_splitter = st
        .hit_map()
        .entries()
        .iter()
        .rev()
        .find(|(_, t)| *t == HitTarget::Splitter(Splitter::NotesWidth))
        .map(|(r, _)| *r)
        .expect("NotesWidth splitter");

    // Splitter sits immediately right of Translation scrollbar and resolves as Splitter.
    assert_eq!(notes_splitter.x, tr_sb.x + 1);
    assert_eq!(
        st.hit_map().hit(notes_splitter.x, notes_splitter.y),
        Some(HitTarget::Splitter(Splitter::NotesWidth))
    );
    assert_eq!(
        st.hit_map().hit(tr_sb.x, tr_sb.y),
        Some(HitTarget::Scrollbar(ScrollTarget::Translation))
    );

    let sizes_before = st.pane_sizes();
    let scroll_before = st.scroll_top();
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            notes_splitter.x,
            notes_splitter.y + 2,
        ),
        t0,
    );
    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                notes_splitter.x - 10,
                notes_splitter.y + 2,
            ),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_ne!(st.pane_sizes(), sizes_before);
    assert_eq!(st.scroll_top(), scroll_before);
    assert!(st.is_following());

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            notes_splitter.x - 10,
            notes_splitter.y + 2,
        ),
        t0 + Duration::from_millis(40),
    );
}

// ============================================================================
// 9. Frameless narrow/short Live layout also registers and drags translation scrollbar
// ============================================================================

#[test]
fn sb9_frameless_live_registers_and_drags_translation_scrollbar() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 36, 9);

    assert!(st.is_following());
    let sb = find_scrollbar_rect(&st, ScrollTarget::Translation);
    assert_eq!(sb.x, 35);
    let max_scroll = st.scroll_top();
    assert!(max_scroll > 5);

    let mid_y = sb.y + sb.height / 2;
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), sb.x, mid_y),
            t0,
        ),
        (true, TuiAction::None)
    );
    assert!(!st.is_following());
    assert_eq!(st.scroll_top(), expected_sb_top(sb, max_scroll, mid_y));

    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), sb.x, mid_y),
        t0 + Duration::from_millis(20),
    );
}
