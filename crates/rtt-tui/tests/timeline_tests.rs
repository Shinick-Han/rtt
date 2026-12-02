//! W2 timeline M1 tests (`docs/timeline-plan.md` section 3, T-1..T-7):
//! 1. T-1: Placement at bottom of framed Live interior, height hiding order (Notes -> Timeline -> Say),
//!    absent in frameless narrow mode, empty history draws plain `─` line and ignores clicks
//! 2. T-2 & T-3 & T-4: Start label (`HH:MM` same day / `Nov 28` earlier day), `now` end label,
//!    over-10min gap compressed to single `┊`, visible viewport drawn with `━`, `HistoryOlder`
//!    expands start, `Ctrl+L` recomputes from remaining entries
//! 3. T-5: Click jumps translation pane to closest row (disengaging follow), clicking `now` resumes
//!    follow, clicking left edge at top triggers `LoadOlderHistory` once, preserves selection & focus
//! 4. T-6: Drag selects range with live highlight, release finalizes `timeline_range()` and shows
//!    `Shift+F8 Summarize HH:MM–HH:MM · Esc` (or compact `Shift+F8 Summarize` when narrow),
//!    `Esc` and re-clicking the bar clear the selected range
//! 5. T-7: Wheel over timeline bar scrolls translation pane identically to LivePane wheel

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use rtt_core::{
    CaptionLocale, EntryState, Keynote, Lang, LogEntry, NoteId, NotesView, ReviewState, SentenceId,
    SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::hit::{HitTarget, WHEEL_STEP};
use rtt_tui::layout::{live_layout, LiveLayoutFlags, PaneSizes};
use rtt_tui::test_support::{buffer_to_text, find_text, render_to_buffer, wheel};
use rtt_tui::{FakeSettingsBackend, LiveFocus, SelectablePane, Theme, TuiAction, TuiState};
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

fn dt_ts(day: u8, hour: u8, min: u8) -> Timestamp {
    let d = time::Date::from_calendar_date(2026, time::Month::November, day).unwrap();
    let t = time::Time::from_hms(hour, min, 0).unwrap();
    Timestamp::from_millis(d.with_time(t).assume_utc().unix_timestamp() * 1_000)
}

fn mk_entry(id: u64, at: Timestamp, source: &str, translation: Option<&str>) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at,
        source: source.to_string(),
        translation: translation.map(str::to_string),
        state: EntryState::Done,
        speaker: None,
        lang: Some(Lang::En),
        speaker_label: None,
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

fn make_populated_state() -> TuiState {
    let mut st = make_base_state();
    // 30 entries over 60 minutes (09:00..=09:58, every 2 minutes -> continuous, no gap > 10m).
    let entries: Vec<LogEntry> = (0..30)
        .map(|i| {
            let min = (i * 2) as u8;
            mk_entry(
                (i + 1) as u64,
                dt_ts(29, 9, min),
                &format!("English line {:02} at 09:{min:02}", i + 1),
                Some(&format!("Translated line {:02}", i + 1)),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(entries));

    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-090000".to_string())),
        title: "RTT 2026-11-29 09:00".to_string(),
        lines: 30,
        keynotes: vec![Keynote {
            at: dt_ts(29, 9, 15),
            text: "Key point one".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));

    st
}

fn find_timeline_rect(st: &TuiState) -> Rect {
    st.hit_map()
        .entries()
        .iter()
        .find(|(_, t)| *t == HitTarget::Timeline)
        .map(|(r, _)| *r)
        .expect("expected HitTarget::Timeline")
}

// ============================================================================
// 1. T-1: Layout hiding priority, frameless absence, empty plain bar
// ============================================================================

#[test]
fn t1_layout_hiding_priority_notes_then_timeline_then_say_and_frameless_absent() {
    let prefs = PaneSizes::default();
    let flags = LiveLayoutFlags::default();

    // Narrow 80x24 -> interior 78x21: Translation + Notes + Say + Timeline all fit.
    let l21 = live_layout(Rect::new(1, 1, 78, 21), &prefs, flags);
    assert!(l21.notes.is_some());
    assert!(l21.say.is_some());
    assert_eq!(l21.timeline, Some(Rect::new(1, 21, 78, 1)));

    // Narrow height 13 (52x16 interior): Notes hides FIRST; Timeline and Say stay.
    let l13 = live_layout(Rect::new(1, 1, 50, 13), &prefs, flags);
    assert!(l13.notes.is_none());
    assert!(l13.say.is_some());
    assert_eq!(l13.timeline, Some(Rect::new(1, 13, 50, 1)));

    // Height 11: minimum where Translation(6) + Say splitter(1) + Say(3) + Timeline(1) fit.
    let l11 = live_layout(Rect::new(1, 1, 50, 11), &prefs, flags);
    assert!(l11.notes.is_none());
    assert!(l11.say.is_some());
    assert_eq!(l11.timeline, Some(Rect::new(1, 11, 50, 1)));

    // Height 10: Timeline hides SECOND; Say stays.
    let l10 = live_layout(Rect::new(1, 1, 50, 10), &prefs, flags);
    assert!(l10.notes.is_none());
    assert!(l10.timeline.is_none());
    assert!(l10.say.is_some());

    // Height 9: Say hides LAST; only Translation remains.
    let l9 = live_layout(Rect::new(1, 1, 50, 9), &prefs, flags);
    assert!(l9.notes.is_none());
    assert!(l9.timeline.is_none());
    assert!(l9.say.is_none());

    // Frameless narrow screen (36x9) never renders or registers Timeline.
    let mut st = make_populated_state();
    let _ = render_to_buffer(&mut st, 36, 9);
    assert!(
        !st.hit_map()
            .entries()
            .iter()
            .any(|(_, t)| *t == HitTarget::Timeline),
        "frameless Live must not draw or register timeline"
    );

    // Empty history draws plain `─` line and ignores clicks cleanly.
    let mut empty = make_base_state();
    let t0 = Instant::now();
    let buf_empty = render_to_buffer(&mut empty, 120, 30);
    let bar = find_timeline_rect(&empty);
    let row_str: String = (bar.x + 1..bar.x + bar.width - 1)
        .map(|x| buf_empty[(x, bar.y)].symbol())
        .collect();
    assert!(row_str.chars().all(|c| c == '─'), "got: {row_str:?}");
    assert_eq!(
        empty.handle_mouse(
            mouse_ev(MouseEventKind::Down(MouseButton::Left), bar.x + 10, bar.y),
            t0,
        ),
        (false, TuiAction::None)
    );
    assert_eq!(
        empty.handle_mouse(
            mouse_ev(MouseEventKind::Up(MouseButton::Left), bar.x + 10, bar.y),
            t0 + Duration::from_millis(20),
        ),
        (false, TuiAction::None)
    );
    assert_eq!(empty.timeline_range(), None);
}

// ============================================================================
// 2. T-2, T-3, T-4: Labels, >10m gap compression `┊`, visible `━`, OlderHistory & Ctrl+L
// ============================================================================

#[test]
fn t2_t3_t4_labels_gap_compression_visible_segment_older_history_and_clear_live() {
    let mut st = make_base_state();
    // Morning entries on Nov 29 09:00..09:10, 2-hour gap, then 11:10..11:30.
    let mut entries = Vec::new();
    for i in 0..6 {
        entries.push(mk_entry(
            (i + 1) as u64,
            dt_ts(29, 9, (i * 2) as u8),
            &format!("Morning {i}"),
            Some(&format!("Morning tr {i}")),
        ));
    }
    for i in 0..10 {
        entries.push(mk_entry(
            (10 + i) as u64,
            dt_ts(29, 11, (10 + i * 2) as u8),
            &format!("Late {i}"),
            Some(&format!("Late tr {i}")),
        ));
    }
    st.apply_update(UiUpdate::HistoryLoaded(entries));

    let buf = render_to_buffer(&mut st, 120, 30);
    let bar = find_timeline_rect(&st);
    let bar_text: String = (bar.x..bar.x + bar.width)
        .map(|x| buf[(x, bar.y)].symbol())
        .collect();

    assert!(
        bar_text.contains("09:00"),
        "same-day start label: {bar_text:?}"
    );
    assert!(bar_text.contains("now"), "right end label: {bar_text:?}");
    assert_eq!(
        bar_text.matches('┊').count(),
        1,
        "expected exactly one compressed gap cell: {bar_text:?}"
    );
    assert!(
        bar_text.contains('━'),
        "visible viewport should be drawn with ━: {bar_text:?}"
    );
    assert!(
        bar_text.contains('─'),
        "offscreen history should be drawn with ─: {bar_text:?}"
    );

    // Prepending older history from Nov 28 switches start label to `Nov 28` and adds another `┊`.
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry(
            100,
            dt_ts(28, 16, 40),
            "Yesterday caption",
            Some("Yesterday tr"),
        )],
        reached_start: true,
    });
    let buf2 = render_to_buffer(&mut st, 120, 30);
    let bar_text2: String = (bar.x..bar.x + bar.width)
        .map(|x| buf2[(x, bar.y)].symbol())
        .collect();
    assert!(
        bar_text2.contains("Nov 28"),
        "previous-day start label expected: {bar_text2:?}"
    );
    assert_eq!(
        bar_text2.matches('┊').count(),
        2,
        "expected 2 gap cells after prepending Nov 28: {bar_text2:?}"
    );

    // Ctrl+L clears history and timeline reverts to plain `─` line.
    let t0 = Instant::now();
    let _ = st.handle_key(ctrl('l'), t0);
    let buf3 = render_to_buffer(&mut st, 120, 30);
    let bar_text3: String = (bar.x + 1..bar.x + bar.width - 1)
        .map(|x| buf3[(x, bar.y)].symbol())
        .collect();
    assert!(
        bar_text3.chars().all(|c| c == '─'),
        "after Ctrl+L with no remaining rows, bar should be plain ─: {bar_text3:?}"
    );
}

// ============================================================================
// 3. T-5: Click jumps to closest row, `now` resumes follow, top requests older history,
//    preserves existing selection and focus
// ============================================================================

#[test]
fn t5_click_jumps_now_resumes_follow_top_loads_older_and_preserves_selection_and_focus() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let buf = render_to_buffer(&mut st, 120, 30);
    assert!(st.is_following());
    let max_scroll = st.scroll_top();
    assert!(max_scroll > 20, "need scrollable history");

    // Create an active selection in Translation, then focus Notes.
    let (tx, ty) = find_text(&buf, "English line 30").expect("bottom translation line");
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
    let sel_before = st.selection().expect("selection active");
    assert_eq!(sel_before.pane, SelectablePane::Translation);
    let _ = st.handle_key(press(KeyCode::Right), t0 + Duration::from_millis(60));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    // Click near middle of the timeline bar -> jumps up, disengages follow, keeps selection & focus.
    let bar = find_timeline_rect(&st);
    let mid_x = bar.x + bar.width / 2;
    let t1 = t0 + Duration::from_secs(1);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), mid_x, bar.y),
        t1,
    );
    let (changed, act) = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), mid_x, bar.y),
        t1 + Duration::from_millis(20),
    );
    assert!(changed);
    assert_eq!(act, TuiAction::None);
    assert!(!st.is_following());
    assert!(st.scroll_top() < max_scroll && st.scroll_top() > 0);
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    // Click at the very start of the track -> jumps to top (0) and emits LoadOlderHistory once.
    let start_track_x = bar.x + 8; // inside left side of track (after `09:00 `)
    let t2 = t1 + Duration::from_secs(1);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            start_track_x,
            bar.y,
        ),
        t2,
    );
    let (top_changed, top_act) = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), start_track_x, bar.y),
        t2 + Duration::from_millis(20),
    );
    assert!(top_changed);
    assert_eq!(st.scroll_top(), 0);
    assert!(
        matches!(
            top_act,
            TuiAction::Command(UiCommand::LoadOlderHistory { .. })
        ),
        "expected LoadOlderHistory at top, got {top_act:?}"
    );
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);

    // Clicking `now` at right end resumes follow mode and jumps to bottom.
    let now_x = bar.x + bar.width - 2;
    let t3 = t2 + Duration::from_secs(1);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), now_x, bar.y),
        t3,
    );
    let (now_changed, now_act) = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), now_x, bar.y),
        t3 + Duration::from_millis(20),
    );
    assert!(now_changed);
    assert_eq!(now_act, TuiAction::None);
    assert!(st.is_following());
    assert_eq!(st.scroll_top(), max_scroll);
    assert_eq!(st.selection(), Some(sel_before));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
}

// ============================================================================
// 4. T-6: Drag selects range live, release shows hint (full & compact), Esc & click clear
// ============================================================================

#[test]
fn t6_drag_selects_range_shows_full_and_compact_hints_and_clears_on_esc_or_reclick() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);
    let bar = find_timeline_rect(&st);
    let x1 = bar.x + 20;
    let x2 = bar.x + 60;

    // Press and drag across timeline -> live selection highlight appears while dragging.
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), x1, bar.y),
        t0,
    );
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Drag(MouseButton::Left), x2, bar.y),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert_eq!(st.timeline_range(), None, "not finalized until mouse Up");
    let buf_mid = render_to_buffer(&mut st, 120, 30);
    let highlighted_cells = (x1..=x2)
        .filter(|&x| {
            buf_mid[(x, bar.y)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        })
        .count();
    assert!(
        highlighted_cells >= 20,
        "expected live selection highlight during drag, got {highlighted_cells} cells"
    );

    // Release finalizes timeline_range() and shows full hint before `now` at 120x30.
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Up(MouseButton::Left), x2, bar.y),
            t0 + Duration::from_millis(40),
        ),
        (true, TuiAction::None)
    );
    let (from, to) = st.timeline_range().expect("timeline range finalized");
    assert!(from < to);
    assert!(from >= dt_ts(29, 9, 0) && to <= dt_ts(29, 9, 58));

    let buf_done = render_to_buffer(&mut st, 120, 30);
    let text_120 = buffer_to_text(&buf_done);
    let bar_line_120 = text_120.lines().nth(usize::from(bar.y)).unwrap();
    assert!(
        bar_line_120.contains("Shift+F8 Summarize ") && bar_line_120.contains(" · Esc"),
        "expected full hint at 120x30, got: {bar_line_120:?}"
    );
    assert!(bar_line_120.contains("now"), "got: {bar_line_120:?}");

    // At narrow 52x16, hint compacts to `Shift+F8 Summarize` without range/Esc.
    let buf_narrow = render_to_buffer(&mut st, 52, 16);
    let bar_narrow = find_timeline_rect(&st);
    let bar_line_52: String = (bar_narrow.x..bar_narrow.x + bar_narrow.width)
        .map(|x| buf_narrow[(x, bar_narrow.y)].symbol())
        .collect();
    assert!(
        bar_line_52.contains("Shift+F8 Summarize") && !bar_line_52.contains(" · Esc"),
        "expected compact hint at 52x16, got: {bar_line_52:?}"
    );

    // Esc clears timeline_range.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0 + Duration::from_millis(80)),
        (true, TuiAction::None)
    );
    assert_eq!(st.timeline_range(), None);

    // Drag again, then click the bar -> clears range and jumps.
    let _ = render_to_buffer(&mut st, 120, 30);
    let bar2 = find_timeline_rect(&st);
    let t1 = t0 + Duration::from_secs(1);
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), x1, bar2.y),
        t1,
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Drag(MouseButton::Left), x2, bar2.y),
        t1 + Duration::from_millis(20),
    );
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), x2, bar2.y),
        t1 + Duration::from_millis(40),
    );
    assert!(st.timeline_range().is_some());

    let _ = render_to_buffer(&mut st, 120, 30);
    let click_x = bar2.x + 15;
    let _ = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), click_x, bar2.y),
        t1 + Duration::from_millis(80),
    );
    let (reclick_changed, _) = st.handle_mouse(
        mouse_ev(MouseEventKind::Up(MouseButton::Left), click_x, bar2.y),
        t1 + Duration::from_millis(100),
    );
    assert!(reclick_changed);
    assert_eq!(st.timeline_range(), None);
}

// ============================================================================
// 5. T-7: Wheel over timeline bar scrolls translation pane identically to LivePane
// ============================================================================

#[test]
fn t7_wheel_over_timeline_scrolls_translation_pane() {
    let mut st = make_populated_state();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);

    let bar = find_timeline_rect(&st);
    let top0 = st.scroll_top();
    assert!(top0 >= WHEEL_STEP);
    assert!(st.is_following());

    assert_eq!(
        wheel(&mut st, bar.x + 20, bar.y, false, t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_following());
    assert_eq!(st.scroll_top(), top0 - WHEEL_STEP);

    assert_eq!(
        wheel(
            &mut st,
            bar.x + 20,
            bar.y,
            true,
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert!(st.is_following());
    assert_eq!(st.scroll_top(), top0);
}
