//! W2 annot M1 tests (`docs/annot-plan.md` section 4 H-1..H-5, `docs/tasks/W2-annot.md`):
//! 1. H-2: Marker symbols (`•` for Pinned/Memo, `·` for Auto-only; `•` wins on shared cell;
//!    never overwrites time labels or hint text)
//! 2. H-3: Hover opens popover over marker cell (up to 5 items within +-1 cell), closes
//!    immediately on leaving, and returns `changed = false` on non-marker movement
//! 3. H-4: Clicking a marker jumps translation pane (T-5) and pins popover open; hovering away
//!    keeps it pinned; re-clicking the marker or pressing Esc closes it
//! 4. H-5: Clicking an item inside the popover jumps translation pane directly to that timestamp
//! 5. H-1: `take_annotations_request()` emits `LoadAnnotations` once per range and re-emits only
//!    when `HistoryOlder` widens the start timestamp earlier

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rtt_core::{
    Annotation, CaptionLocale, EntryState, Keynote, KeynoteKind, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::hit::HitTarget;
use rtt_tui::test_support::{buffer_to_text, find_text, render_to_buffer};
use rtt_tui::{
    FakeSettingsBackend, Theme, TuiAction, TuiState, TIMELINE_MARKER_AUTO_SYMBOL,
    TIMELINE_MARKER_PINNED_SYMBOL,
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

fn make_state_with_markers() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });

    // 30 entries over 60 minutes (09:00..=09:58, every 2 minutes).
    let entries: Vec<LogEntry> = (0..30)
        .map(|i| {
            let min = (i * 2) as u8;
            mk_entry(
                (i + 1) as u64,
                dt_ts(29, 9, min),
                &format!("Caption {i:02} at 09:{min:02}"),
                Some(&format!("Translated {i:02} at 09:{min:02}")),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(entries));

    // Current note: Auto at 09:10, Pinned at 09:26, Memo at 09:42.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-090000".to_string())),
        title: "RTT 2026-11-29 09:00".to_string(),
        lines: 30,
        keynotes: vec![
            Keynote {
                at: dt_ts(29, 9, 10),
                text: "Auto budget recap".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: dt_ts(29, 9, 26),
                text: "Pinned launch date".to_string(),
                kind: KeynoteKind::Pinned,
            },
            Keynote {
                at: dt_ts(29, 9, 42),
                text: "Follow up with QA".to_string(),
                kind: KeynoteKind::Memo,
            },
        ],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));

    st
}

fn marker_rects(st: &TuiState) -> Vec<Rect> {
    st.hit_map()
        .entries()
        .iter()
        .filter(|(_, t)| *t == HitTarget::TimelineMarker)
        .map(|(r, _)| *r)
        .collect()
}

// ============================================================================
// 1. H-2: Marker symbols (`•` vs `·`), priority on shared cell, labels never clobbered
// ============================================================================

#[test]
fn h2_marker_symbols_distinguish_pinned_memo_and_auto_and_preserve_labels() {
    let mut st = make_state_with_markers();
    // Add an Auto keynote at the exact same timestamp as Pinned (09:26) -> `•` must win!
    st.apply_update(UiUpdate::Annotations(vec![Annotation {
        at: dt_ts(29, 9, 26),
        kind: KeynoteKind::Auto,
        text: "Auto at same minute".to_string(),
        note: NoteId("20261129-090000".to_string()),
    }]));

    let buf = render_to_buffer(&mut st, 120, 30);
    let markers = marker_rects(&st);
    assert_eq!(markers.len(), 3, "expected 3 distinct marker columns");

    let symbols: Vec<&str> = markers.iter().map(|r| buf[(r.x, r.y)].symbol()).collect();
    assert_eq!(
        symbols,
        vec![
            TIMELINE_MARKER_AUTO_SYMBOL,
            TIMELINE_MARKER_PINNED_SYMBOL,
            TIMELINE_MARKER_PINNED_SYMBOL,
        ],
        "expected Auto=·, Pinned+Auto=•, Memo=•"
    );

    // Start label and `now` label must remain intact on the timeline bar row.
    let bar_y = markers[0].y;
    let bar_line: String = (1..119u16).map(|x| buf[(x, bar_y)].symbol()).collect();
    assert!(bar_line.contains("09:00"), "{bar_line:?}");
    assert!(bar_line.contains("now"), "{bar_line:?}");
}

// ============================================================================
// 2. H-3: Hover opens popover over marker (<= 5 items), closes on leave, non-marker = changed false
// ============================================================================

#[test]
fn h3_hover_opens_popover_caps_at_five_items_closes_on_leave_and_noops_elsewhere() {
    let mut st = make_state_with_markers();
    // Add 6 more annotations at 09:26 so total near that column is 7 (> 5 cap).
    let extra: Vec<Annotation> = (1..=6)
        .map(|i| Annotation {
            at: dt_ts(29, 9, 26),
            kind: KeynoteKind::Memo,
            text: format!("Extra memo {i:02}"),
            note: NoteId("20261129-090000".to_string()),
        })
        .collect();
    st.apply_update(UiUpdate::Annotations(extra));

    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);
    let markers = marker_rects(&st);
    let pinned_marker = markers[1]; // 09:26

    // Hovering over empty translation area or non-marker timeline cell changes NOTHING (no redraw).
    assert_eq!(
        st.handle_mouse(mouse_ev(MouseEventKind::Moved, 10, 5), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, pinned_marker.x + 5, pinned_marker.y),
            t0 + Duration::from_millis(10),
        ),
        (false, TuiAction::None)
    );
    assert!(!st.is_timeline_popover_open());

    // Hovering onto the marker cell opens the popover (changed = true).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, pinned_marker.x, pinned_marker.y),
            t0 + Duration::from_millis(20),
        ),
        (true, TuiAction::None)
    );
    assert!(st.is_timeline_popover_open());
    assert!(!st.is_timeline_popover_pinned());

    // Repeated hover on the same marker cell returns changed = false (no redundant redraw).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, pinned_marker.x, pinned_marker.y),
            t0 + Duration::from_millis(30),
        ),
        (false, TuiAction::None)
    );

    let buf_pop = render_to_buffer(&mut st, 120, 30);
    let txt_pop = buffer_to_text(&buf_pop);
    assert!(txt_pop.contains("09:26 ★ Pinned launch date"), "{txt_pop}");
    assert!(txt_pop.contains("09:26 Memo Extra memo 01"), "{txt_pop}");
    assert!(txt_pop.contains("09:26 Memo Extra memo 04"), "{txt_pop}");
    // 5-item cap: 1 Pinned + 4 Memos = 5 items; 5th/6th extra memos must be capped out.
    assert!(!txt_pop.contains("Extra memo 05"), "{txt_pop}");
    assert!(!txt_pop.contains("Extra memo 06"), "{txt_pop}");

    // Moving cursor away from marker and popover closes immediately (changed = true).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, 5, 5),
            t0 + Duration::from_millis(50),
        ),
        (true, TuiAction::None)
    );
    assert!(!st.is_timeline_popover_open());
}

// ============================================================================
// 3. H-4: Click marker jumps & pins popover; hover away keeps pinned; re-click or Esc closes
// ============================================================================

#[test]
fn h4_click_marker_jumps_and_pins_popover_then_reclick_and_esc_close() {
    let mut st = make_state_with_markers();
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);
    assert!(st.is_following());

    let markers = marker_rects(&st);
    let auto_marker = markers[0]; // 09:10

    // Click marker (Down + Up) -> jumps up (follow disengaged) and pins popover open.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0,
    );
    let (changed, act) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0 + Duration::from_millis(20),
    );
    assert!(changed);
    assert_eq!(act, TuiAction::None);
    assert!(!st.is_following());
    assert!(st.is_timeline_popover_pinned());

    let buf_pin = render_to_buffer(&mut st, 120, 30);
    assert!(buffer_to_text(&buf_pin).contains("09:10 Auto budget recap"));

    // Hovering away does NOT close a click-pinned popover (changed = false).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, 5, 5),
            t0 + Duration::from_millis(40),
        ),
        (false, TuiAction::None)
    );
    assert!(st.is_timeline_popover_pinned());

    // Re-clicking the same marker closes the pinned popover.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0 + Duration::from_millis(60),
    );
    let (closed, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0 + Duration::from_millis(80),
    );
    assert!(closed);
    assert!(!st.is_timeline_popover_open());

    // Pin again, then press Esc -> closes cleanly.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0 + Duration::from_millis(100),
    );
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            auto_marker.x,
            auto_marker.y,
        ),
        t0 + Duration::from_millis(120),
    );
    assert!(st.is_timeline_popover_pinned());
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0 + Duration::from_millis(140)),
        (true, TuiAction::None)
    );
    assert!(!st.is_timeline_popover_open());
}

// ============================================================================
// 4. H-5: Clicking an item inside the popover jumps translation pane to that item's timestamp
// ============================================================================

#[test]
fn h5_clicking_popover_item_jumps_translation_pane_to_item_timestamp() {
    let mut st = make_state_with_markers();
    // Place an earlier annotation at 09:04 right next to 09:06 so both appear in popover.
    st.apply_update(UiUpdate::Annotations(vec![Annotation {
        at: dt_ts(29, 9, 4),
        kind: KeynoteKind::Pinned,
        text: "Early kickoff goal".to_string(),
        note: NoteId("20261129-090000".to_string()),
    }]));
    let t0 = Instant::now();
    let _ = render_to_buffer(&mut st, 120, 30);
    assert!(st.is_following());
    let bottom_scroll = st.scroll_top();

    let markers = marker_rects(&st);
    let early_marker = markers[0]; // 09:04

    // Open via hover, render popover, then click directly on the "Early kickoff goal" row!
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, early_marker.x, early_marker.y),
            t0,
        ),
        (true, TuiAction::None)
    );
    let buf_pop = render_to_buffer(&mut st, 120, 30);
    let (ix, iy) = find_text(&buf_pop, "09:04 ★ Early kickoff goal").expect("popover item row");

    // Hovering up into the popover row keeps it open (changed = false).
    assert_eq!(
        st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, ix, iy),
            t0 + Duration::from_millis(10),
        ),
        (false, TuiAction::None)
    );
    assert!(st.is_timeline_popover_open());

    // Click the popover item -> jumps translation pane to 09:04 and closes popover.
    let (jumped, act) = st.handle_mouse(
        mouse_ev(MouseEventKind::Down(MouseButton::Left), ix, iy),
        t0 + Duration::from_millis(20),
    );
    assert!(jumped);
    assert_eq!(act, TuiAction::None);
    assert!(!st.is_following());
    assert!(st.scroll_top() < bottom_scroll);
    assert!(!st.is_timeline_popover_open());

    let buf_jumped = render_to_buffer(&mut st, 120, 30);
    assert!(
        buffer_to_text(&buf_jumped).contains("Caption 02 at 09:04"),
        "expected translation pane to jump to 09:04:\n{}",
        buffer_to_text(&buf_jumped)
    );
}

// ============================================================================
// 5. H-1: LoadAnnotations requested once per range and re-requested only when widened earlier
// ============================================================================

#[test]
fn h1_load_annotations_requests_once_per_range_and_re_requests_when_widened() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    assert_eq!(st.take_annotations_request(), None);

    // Initial history [09:00, 09:20] -> emits LoadAnnotations once.
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry(1, dt_ts(29, 9, 0), "A", Some("가")),
        mk_entry(2, dt_ts(29, 9, 20), "B", Some("나")),
    ]));
    assert_eq!(
        st.take_annotations_request(),
        Some(UiCommand::LoadAnnotations {
            from: dt_ts(29, 9, 0),
            to: dt_ts(29, 9, 20),
        })
    );

    // Repeated poll for the same range returns None.
    assert_eq!(st.take_annotations_request(), None);

    // Live upsert at a later timestamp does NOT re-request persisted annotations.
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        3,
        dt_ts(29, 9, 22),
        "C",
        Some("다"),
    )));
    assert_eq!(st.take_annotations_request(), None);

    // Prepending older history from 08:15 widens `from` earlier -> emits LoadAnnotations once!
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry(10, dt_ts(29, 8, 15), "Earlier", Some("이전"))],
        reached_start: true,
    });
    assert_eq!(
        st.take_annotations_request(),
        Some(UiCommand::LoadAnnotations {
            from: dt_ts(29, 8, 15),
            to: dt_ts(29, 9, 22),
        })
    );
    assert_eq!(st.take_annotations_request(), None);
}

#[test]
fn h2_h3_captures_render_markers_and_popover_at_120x30_and_80x24() {
    let capture_for = |w: u16, h: u16| -> String {
        let mut st = make_state_with_markers();
        st.apply_update(UiUpdate::Annotations(vec![Annotation {
            at: Timestamp::from_millis(dt_ts(29, 9, 26).as_millis() + 30_000),
            kind: KeynoteKind::Memo,
            text: "Check staging deploy".to_string(),
            note: NoteId("20261129-090000".to_string()),
        }]));

        let _ = render_to_buffer(&mut st, w, h);
        let markers = marker_rects(&st);
        assert!(
            markers.len() >= 3,
            "expected at least 3 markers at {w}x{h}, got {}",
            markers.len()
        );
        // Hover over the middle marker (09:26 Pinned + 09:27 Memo).
        let mid = markers[1];
        let (changed, action) = st.handle_mouse(
            mouse_ev(MouseEventKind::Moved, mid.x, mid.y),
            Instant::now(),
        );
        assert_eq!((changed, action), (true, TuiAction::None));
        let buf = render_to_buffer(&mut st, w, h);
        let text = buffer_to_text(&buf);
        assert!(
            text.contains(TIMELINE_MARKER_PINNED_SYMBOL),
            "{w}x{h} missing pinned marker:\n{text}"
        );
        assert!(
            text.contains(TIMELINE_MARKER_AUTO_SYMBOL),
            "{w}x{h} missing auto marker:\n{text}"
        );
        assert!(
            text.contains("09:26 ★ Pinned launch date"),
            "{w}x{h} missing pinned popover item:\n{text}"
        );
        assert!(
            text.contains("09:26 Memo Check staging deploy"),
            "{w}x{h} missing memo popover item:\n{text}"
        );
        text
    };

    let _cap_120 = capture_for(120, 30);
    let _cap_80 = capture_for(80, 24);
}
