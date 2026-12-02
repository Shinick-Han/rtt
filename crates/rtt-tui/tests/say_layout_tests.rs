//! Unit tests for pure Live-tab pane layout (`say-plan` 3.5 & 6 W1-M1).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, ComposeId, ComposeState, EntryState, Keynote, Lang, LogEntry, NoteId, NotesView,
    SentenceId, Speaker, StatsSnapshot, SummaryState, Timestamp, UiUpdate,
};
use rtt_runtime::app::load_tui_config;
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionUpdate, SettingsBackend, WorkMode,
};
use rtt_tui::hit::{HitMap, HitTarget, MouseInput, MouseTracker, DOUBLE_CLICK_MS};
use rtt_tui::layout::{
    drag_splitter_pct, live_layout, LiveLayout, LiveLayoutFlags, PaneSizes, Splitter,
    DEFAULT_NOTES_HEIGHT_PCT, DEFAULT_NOTES_MAX_HEIGHT, DEFAULT_NOTES_MIN_HEIGHT,
    DEFAULT_NOTES_MIN_WIDTH, DEFAULT_NOTES_WIDTH_PCT, DEFAULT_SAY_HEIGHT_PCT, MIN_NOTES_HEIGHT,
    MIN_NOTES_WIDTH, MIN_SAY_HEIGHT, MIN_TRANSLATION_HEIGHT, MIN_TRANSLATION_WIDTH, PANE_PCT_MAX,
    PANE_PCT_MIN, WIDE_LAYOUT_MIN_WIDTH,
};
use rtt_tui::test_support::{buffer_to_text, find_text, render_to_buffer};
use rtt_tui::{persist_layout_config, FakeSettingsBackend, LiveFocus, TuiState};
use time::UtcOffset;

fn assert_exact_partition(interior: Rect, layout: &LiveLayout) {
    let mut rects = vec![layout.translation];
    if let Some(r) = layout.notes {
        rects.push(r);
    }
    if let Some(r) = layout.say {
        rects.push(r);
    }
    if let Some(r) = layout.timeline {
        rects.push(r);
    }
    for (r, _) in &layout.splitters {
        rects.push(*r);
    }

    let int_right = interior.x + interior.width;
    let int_bottom = interior.y + interior.height;
    let mut total_area: u32 = 0;

    for (i, r) in rects.iter().enumerate() {
        assert!(
            r.width > 0 && r.height > 0,
            "empty rect in partition: {r:?}"
        );
        assert!(
            r.x >= interior.x
                && r.y >= interior.y
                && r.x + r.width <= int_right
                && r.y + r.height <= int_bottom,
            "rect {r:?} overflows interior {interior:?}"
        );
        total_area += u32::from(r.width) * u32::from(r.height);
        for other in &rects[i + 1..] {
            let x_overlap = r.x < other.x + other.width && other.x < r.x + r.width;
            let y_overlap = r.y < other.y + other.height && other.y < r.y + r.height;
            assert!(
                !(x_overlap && y_overlap),
                "rects {r:?} and {other:?} overlap inside {interior:?}"
            );
        }
    }

    assert_eq!(
        total_area,
        u32::from(interior.width) * u32::from(interior.height),
        "partition does not cover interior {interior:?}: {layout:?}"
    );
}

#[test]
fn default_pane_sizes_match_contract() {
    let d = PaneSizes::default();
    assert_eq!(d.notes_width_pct, DEFAULT_NOTES_WIDTH_PCT);
    assert_eq!(d.notes_height_pct, DEFAULT_NOTES_HEIGHT_PCT);
    assert_eq!(d.say_height_pct, DEFAULT_SAY_HEIGHT_PCT);
    assert_eq!(d.notes_width_pct, 40);
    assert_eq!(d.notes_height_pct, 35);
    assert_eq!(d.say_height_pct, 25);
    assert!(!d.is_custom(Splitter::NotesWidth));
    assert!(!d.is_custom(Splitter::NotesHeight));
    assert!(!d.is_custom(Splitter::SayHeight));
    assert_eq!(d.to_optional(), (None, None, None, None, None));
}

#[test]
fn legacy_notes_dimensions_match_existing_calculation_when_no_user_values() {
    let defaults = PaneSizes::default();
    let legacy_flags = LiveLayoutFlags {
        show_notes: true,
        show_say: false,
        lang_panel_open: false,
        reply_open: false,
        has_summary: false,
    };

    // Wide screens: interior.width >= 100 -> notes_w = ((inner_w * 40) / 100).max(36).
    // With show_say=false and inner_h >= 7, the bottom 1 row is the timeline bar (body_h = inner_h - 1).
    for inner_w in [100u16, 101, 118, 120, 150, 200] {
        for inner_h in [7u16, 12, 21, 29, 50] {
            let interior = Rect::new(1, 1, inner_w, inner_h);
            let layout = live_layout(interior, &defaults, legacy_flags);
            assert_exact_partition(interior, &layout);

            let body_h = inner_h - 1;
            let expected_notes_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
            let expected_left_w = inner_w - expected_notes_w - 1;
            let notes = layout.notes.expect("wide notes shown");
            assert_eq!(notes.width, expected_notes_w, "inner_w={inner_w}");
            assert_eq!(
                layout.translation.width, expected_left_w,
                "inner_w={inner_w}"
            );
            assert_eq!(layout.say, None);
            assert_eq!(layout.timeline, Some(Rect::new(1, 1 + body_h, inner_w, 1)));
            assert_eq!(
                layout.splitter_rect(Splitter::NotesWidth),
                Some(Rect::new(1 + expected_left_w, 1, 1, body_h))
            );
        }
    }

    // Narrow screens: interior.width < 100 -> body_h = inner_h - 1 when inner_h >= 7 (timeline takes 1 row),
    // notes_h = ((body_h * 35) / 100).clamp(5, 12), shown iff body_h - (notes_h + 1) >= 6.
    for inner_w in [38u16, 50, 78, 99] {
        for inner_h in 6u16..=45 {
            let interior = Rect::new(1, 1, inner_w, inner_h);
            let layout = live_layout(interior, &defaults, legacy_flags);
            assert_exact_partition(interior, &layout);

            let has_timeline = inner_h >= 7;
            let body_h = if has_timeline { inner_h - 1 } else { inner_h };
            let expected_notes_h = ((usize::from(body_h) * 35) / 100).clamp(5, 12) as u16;
            let expected_live_h = body_h.saturating_sub(expected_notes_h + 1);
            if expected_live_h >= 6 {
                let notes = layout.notes.expect("narrow notes shown");
                assert_eq!(notes.height, expected_notes_h, "inner_h={inner_h}");
                assert_eq!(
                    layout.translation.height, expected_live_h,
                    "inner_h={inner_h}"
                );
                assert_eq!(
                    layout.splitter_rect(Splitter::NotesHeight),
                    Some(Rect::new(1, 1 + expected_live_h, inner_w, 1))
                );
            } else {
                assert_eq!(layout.notes, None, "inner_h={inner_h}");
                assert_eq!(layout.translation, Rect::new(1, 1, inner_w, body_h));
            }
        }
    }
}

#[test]
fn layout_table_wide_narrow_notes_custom_and_minimum_boundaries() {
    let default_prefs = PaneSizes::default();
    let custom_prefs = PaneSizes::from_optional(Some(25), Some(60), Some(30), None, None);

    // 1. Wide 120x32 terminal -> interior 118x29 with Timeline (y=29) + Say (y=22..29) + Notes (default).
    let int_120x32 = Rect::new(1, 1, 118, 29);
    let l = live_layout(int_120x32, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_120x32, &l);
    assert_eq!(l.timeline, Some(Rect::new(1, 29, 118, 1)));
    assert_eq!(l.say, Some(Rect::new(1, 22, 118, 7)));
    assert_eq!(l.notes, Some(Rect::new(72, 1, 47, 20)));
    assert_eq!(l.translation, Rect::new(1, 1, 70, 20));
    assert_eq!(
        l.splitter_rect(Splitter::NotesWidth),
        Some(Rect::new(71, 1, 1, 20))
    );
    assert_eq!(
        l.splitter_rect(Splitter::SayHeight),
        Some(Rect::new(1, 21, 118, 1))
    );

    // 2. Wide 120x32 with Notes hidden -> Translation full width above Say + Timeline.
    let l_no_notes = live_layout(
        int_120x32,
        &default_prefs,
        LiveLayoutFlags {
            show_notes: false,
            ..LiveLayoutFlags::default()
        },
    );
    assert_exact_partition(int_120x32, &l_no_notes);
    assert_eq!(l_no_notes.notes, None);
    assert_eq!(l_no_notes.translation, Rect::new(1, 1, 118, 20));
    assert_eq!(l_no_notes.say, Some(Rect::new(1, 22, 118, 7)));
    assert_eq!(l_no_notes.timeline, Some(Rect::new(1, 29, 118, 1)));
    assert_eq!(l_no_notes.splitters.len(), 1);
    assert_eq!(l_no_notes.splitters[0].1, Splitter::SayHeight);

    // 3. Wide 100x29 with custom notes_width = 25% (< legacy min 36, >= hard min 24).
    let int_100 = Rect::new(1, 1, WIDE_LAYOUT_MIN_WIDTH, 29);
    let l_custom_wide = live_layout(int_100, &custom_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_100, &l_custom_wide);
    assert_eq!(l_custom_wide.notes.expect("notes").width, 25);
    assert_eq!(l_custom_wide.translation.width, 74);

    // 4. Narrow 80x24 terminal -> interior 78x21 with Timeline (y=21) + Say (y=16..21) + Notes (default).
    let int_80x24 = Rect::new(1, 1, 78, 21);
    let l_80 = live_layout(int_80x24, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_80x24, &l_80);
    assert_eq!(l_80.timeline, Some(Rect::new(1, 21, 78, 1)));
    assert_eq!(l_80.say, Some(Rect::new(1, 16, 78, 5)));
    assert_eq!(
        l_80.notes,
        Some(Rect::new(1, 10, 78, DEFAULT_NOTES_MIN_HEIGHT))
    );
    assert_eq!(l_80.translation, Rect::new(1, 1, 78, 8));
    assert_eq!(
        l_80.splitter_rect(Splitter::NotesHeight),
        Some(Rect::new(1, 9, 78, 1))
    );
    assert_eq!(
        l_80.splitter_rect(Splitter::SayHeight),
        Some(Rect::new(1, 15, 78, 1))
    );

    // 5. Narrow 52x16 terminal -> interior 50x13: Notes hidden first, Say (min 3) + Timeline kept.
    let int_52x16 = Rect::new(1, 1, 50, 13);
    let l_52 = live_layout(int_52x16, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_52x16, &l_52);
    assert_eq!(l_52.notes, None);
    assert_eq!(l_52.timeline, Some(Rect::new(1, 13, 50, 1)));
    assert_eq!(l_52.say, Some(Rect::new(1, 10, 50, 3)));
    assert_eq!(l_52.translation, Rect::new(1, 1, 50, 8));

    // 6. Height = 10 -> exact minimum for Translation (6) + splitter (1) + Say (3); Notes & Timeline hidden.
    let int_h10 = Rect::new(1, 1, 50, 10);
    let l_h10 = live_layout(int_h10, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_h10, &l_h10);
    assert_eq!(l_h10.notes, None);
    assert_eq!(l_h10.timeline, None);
    assert_eq!(l_h10.translation.height, MIN_TRANSLATION_HEIGHT);
    assert_eq!(l_h10.say.expect("say fits at h=10").height, MIN_SAY_HEIGHT);

    // 7. Height = 9 -> Translation cannot get 6 rows with Say, so Say is also hidden.
    let int_h9 = Rect::new(1, 1, 50, 9);
    let l_h9 = live_layout(int_h9, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_h9, &l_h9);
    assert_eq!(l_h9.notes, None);
    assert_eq!(l_h9.timeline, None);
    assert_eq!(l_h9.say, None);
    assert_eq!(l_h9.translation, int_h9);
    assert!(l_h9.splitters.is_empty());

    // 8. Custom notes_height lifts the 5..=12 legacy cap (can shrink to 4 or grow past 12).
    let tall_narrow = Rect::new(1, 1, 78, 50);
    let l_tall_default = live_layout(tall_narrow, &default_prefs, LiveLayoutFlags::default());
    assert_eq!(
        l_tall_default.notes.expect("notes").height,
        DEFAULT_NOTES_MAX_HEIGHT
    );

    let l_tall_custom = live_layout(tall_narrow, &custom_prefs, LiveLayoutFlags::default());
    assert_exact_partition(tall_narrow, &l_tall_custom);
    assert!(
        l_tall_custom.notes.expect("notes").height > DEFAULT_NOTES_MAX_HEIGHT,
        "custom notes_height must exceed legacy 12-row cap"
    );

    let small_notes_custom = PaneSizes::from_optional(None, Some(10), Some(25), None, None);
    let int_h16 = Rect::new(1, 1, 78, 16); // timeline=1, say=3+1=4, upper=11 -> custom min 4 fits, default min 5 would not
    let l_min4 = live_layout(int_h16, &small_notes_custom, LiveLayoutFlags::default());
    assert_exact_partition(int_h16, &l_min4);
    assert_eq!(
        l_min4.notes.expect("custom min 4 fits").height,
        MIN_NOTES_HEIGHT
    );
    assert_eq!(l_min4.translation.height, MIN_TRANSLATION_HEIGHT);
    let l_default_h16 = live_layout(int_h16, &default_prefs, LiveLayoutFlags::default());
    assert_eq!(
        l_default_h16.notes, None,
        "default legacy min 5 requires upper >= 12"
    );
}

#[test]
fn narrow_lang_panel_and_reply_hide_notes_while_wide_keeps_notes() {
    let prefs = PaneSizes::default();
    let narrow = Rect::new(1, 1, 78, 25);
    let wide = Rect::new(1, 1, 118, 25);

    for (lang_panel_open, reply_open) in [(true, false), (false, true), (true, true)] {
        let flags = LiveLayoutFlags {
            show_notes: true,
            show_say: true,
            lang_panel_open,
            reply_open,
            has_summary: false,
        };
        let ln = live_layout(narrow, &prefs, flags);
        assert_exact_partition(narrow, &ln);
        assert_eq!(
            ln.notes, None,
            "narrow must hide notes when overlay is open"
        );
        assert!(ln.say.is_some());

        let lw = live_layout(wide, &prefs, flags);
        assert_exact_partition(wide, &lw);
        assert!(lw.notes.is_some(), "wide keeps side-by-side notes");
        assert!(lw.say.is_some());
    }
}

#[test]
fn extreme_percentages_respect_minimum_sizes_and_never_overflow() {
    for notes_w in [PANE_PCT_MIN, 50, PANE_PCT_MAX] {
        for notes_h in [PANE_PCT_MIN, 50, PANE_PCT_MAX] {
            for say_h in [PANE_PCT_MIN, 50, PANE_PCT_MAX] {
                let prefs =
                    PaneSizes::from_optional(Some(notes_w), Some(notes_h), Some(say_h), None, None);
                for (w, h) in [(38, 7), (50, 10), (78, 21), (99, 30), (100, 10), (118, 29)] {
                    let interior = Rect::new(2, 3, w, h);
                    let layout = live_layout(interior, &prefs, LiveLayoutFlags::default());
                    assert_exact_partition(interior, &layout);

                    if layout.notes.is_some() || layout.say.is_some() {
                        assert!(layout.translation.height >= MIN_TRANSLATION_HEIGHT);
                    }
                    if let Some(n) = layout.notes {
                        if w >= WIDE_LAYOUT_MIN_WIDTH {
                            assert!(n.width >= MIN_NOTES_WIDTH);
                            assert!(layout.translation.width >= MIN_TRANSLATION_WIDTH);
                        } else {
                            assert!(n.height >= MIN_NOTES_HEIGHT);
                        }
                    }
                    if let Some(s) = layout.say {
                        assert!(s.height >= MIN_SAY_HEIGHT);
                    }
                }
            }
        }
    }

    // Degenerate zero-sized interior.
    let zero = Rect::new(0, 0, 0, 0);
    let lz = live_layout(zero, &PaneSizes::default(), LiveLayoutFlags::default());
    assert_eq!(lz.translation, zero);
    assert!(lz.notes.is_none() && lz.say.is_none() && lz.splitters.is_empty());
}

#[test]
fn drag_splitter_pct_and_reset_round_trip() {
    let mut prefs = PaneSizes::default();
    let flags = LiveLayoutFlags::default();

    // Wide NotesWidth drag.
    let wide = Rect::new(1, 1, 118, 29);
    let pct_w = drag_splitter_pct(Splitter::NotesWidth, wide, &prefs, flags, 60, 10)
        .expect("notes width pct");
    prefs.set_pct(Splitter::NotesWidth, pct_w);
    assert!(prefs.is_custom(Splitter::NotesWidth));
    assert!((PANE_PCT_MIN..=PANE_PCT_MAX).contains(&pct_w));
    let after_w = live_layout(wide, &prefs, flags);
    assert_exact_partition(wide, &after_w);
    assert!(after_w.notes.expect("notes").width > DEFAULT_NOTES_MIN_WIDTH);

    // Narrow NotesHeight & SayHeight drag.
    let narrow = Rect::new(1, 1, 78, 24);
    let pct_say = drag_splitter_pct(Splitter::SayHeight, narrow, &prefs, flags, 20, 16)
        .expect("say height pct");
    prefs.set_pct(Splitter::SayHeight, pct_say);
    let pct_nh = drag_splitter_pct(Splitter::NotesHeight, narrow, &prefs, flags, 20, 9)
        .expect("notes height pct");
    prefs.set_pct(Splitter::NotesHeight, pct_nh);
    let after_n = live_layout(narrow, &prefs, flags);
    assert_exact_partition(narrow, &after_n);

    // Resetting one splitter leaves the others customized.
    prefs.reset_splitter(Splitter::NotesHeight);
    assert!(!prefs.is_custom(Splitter::NotesHeight));
    assert_eq!(prefs.notes_height_pct, DEFAULT_NOTES_HEIGHT_PCT);
    assert!(prefs.is_custom(Splitter::NotesWidth));
    assert!(prefs.is_custom(Splitter::SayHeight));
    assert_eq!(
        prefs.to_optional(),
        (Some(pct_w), None, Some(pct_say), None, None)
    );
}

fn mouse_ev(kind: MouseEventKind, x: u16, y: u16, modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    }
}

#[test]
fn splitter_drag_press_move_outside_release_and_wheel_suppression() {
    let mut map = HitMap::new();
    map.push(Rect::new(1, 1, 70, 21), HitTarget::LivePane);
    map.push(
        Rect::new(71, 1, 1, 21),
        HitTarget::Splitter(Splitter::NotesWidth),
    );
    map.push(Rect::new(72, 1, 47, 21), HitTarget::NotesPane);
    map.push(
        Rect::new(1, 22, 118, 1),
        HitTarget::Splitter(Splitter::SayHeight),
    );

    let mut tracker = MouseTracker::new();
    let t0 = Instant::now();

    // Drag/Up before pressing a splitter are ignored.
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                71,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0,
        ),
        None
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                71,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0,
        ),
        None
    );

    // Press on splitter starts drag.
    let start = tracker.classify(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            71,
            10,
            KeyModifiers::NONE,
        ),
        &map,
        t0,
    );
    assert_eq!(
        start,
        Some(MouseInput::DragStart {
            splitter: Splitter::NotesWidth,
            x: 71,
            y: 10,
        })
    );
    assert_eq!(
        start.and_then(MouseInput::target),
        Some(HitTarget::Splitter(Splitter::NotesWidth))
    );
    assert_eq!(tracker.active_drag(), Some(Splitter::NotesWidth));

    // Move inside NotesPane (outside splitter rect) and completely outside HitMap still yields DragMove.
    let m1 = tracker.classify(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            85,
            10,
            KeyModifiers::NONE,
        ),
        &map,
        t0 + Duration::from_millis(15),
    );
    assert_eq!(m1, Some(MouseInput::DragMove { x: 85, y: 10 }));
    assert_eq!(m1.and_then(MouseInput::target), None);

    let m2 = tracker.classify(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            0,
            0,
            KeyModifiers::NONE,
        ),
        &map,
        t0 + Duration::from_millis(30),
    );
    assert_eq!(m2, Some(MouseInput::DragMove { x: 0, y: 0 }));

    // Wheel during drag is ignored.
    assert_eq!(
        tracker.classify(
            mouse_ev(MouseEventKind::ScrollDown, 10, 5, KeyModifiers::NONE),
            &map,
            t0 + Duration::from_millis(35),
        ),
        None
    );

    // Release outside splitter ends drag.
    let end = tracker.classify(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            0,
            0,
            KeyModifiers::NONE,
        ),
        &map,
        t0 + Duration::from_millis(50),
    );
    assert_eq!(end, Some(MouseInput::DragEnd));
    assert_eq!(end.and_then(MouseInput::target), None);
    assert_eq!(tracker.active_drag(), None);

    // Subsequent drag/up after release are ignored again.
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                60,
                10,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(60),
        ),
        None
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                60,
                10,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(65),
        ),
        None
    );
}

#[test]
fn splitter_double_click_triggers_and_drag_does_not_misfire_double_click() {
    let mut map = HitMap::new();
    map.push(
        Rect::new(1, 22, 118, 1),
        HitTarget::Splitter(Splitter::SayHeight),
    );

    let mut tracker = MouseTracker::new();
    let t0 = Instant::now();

    // First click (down + up, no drag move).
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                40,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t0,
        ),
        Some(MouseInput::DragStart {
            splitter: Splitter::SayHeight,
            x: 40,
            y: 22,
        })
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                40,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(40),
        ),
        Some(MouseInput::DragEnd)
    );

    // Second click within DOUBLE_CLICK_MS and +-1 cell -> DoubleClick (and no active drag).
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                41,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(DOUBLE_CLICK_MS),
        ),
        Some(MouseInput::DoubleClick {
            target: HitTarget::Splitter(Splitter::SayHeight),
            x: 41,
            y: 22,
        })
    );
    assert_eq!(tracker.active_drag(), None);
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                41,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(DOUBLE_CLICK_MS + 20),
        ),
        None
    );

    // Dragging away and back to start must clear last_click so an immediate next press is DragStart.
    let t1 = t0 + Duration::from_millis(900);
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                40,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t1,
        ),
        Some(MouseInput::DragStart {
            splitter: Splitter::SayHeight,
            x: 40,
            y: 22,
        })
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                40,
                20,
                KeyModifiers::NONE
            ),
            &map,
            t1 + Duration::from_millis(20),
        ),
        Some(MouseInput::DragMove { x: 40, y: 20 })
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                40,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t1 + Duration::from_millis(40),
        ),
        Some(MouseInput::DragEnd)
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                40,
                22,
                KeyModifiers::NONE
            ),
            &map,
            t1 + Duration::from_millis(100),
        ),
        Some(MouseInput::DragStart {
            splitter: Splitter::SayHeight,
            x: 40,
            y: 22,
        })
    );
}

#[test]
fn splitter_modifiers_ignored_and_reset_clears_drag() {
    let mut map = HitMap::new();
    map.push(
        Rect::new(71, 1, 1, 21),
        HitTarget::Splitter(Splitter::NotesWidth),
    );
    map.push(Rect::new(1, 1, 70, 21), HitTarget::LivePane);

    let mut tracker = MouseTracker::new();
    let t0 = Instant::now();

    for mods in [
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::SHIFT | KeyModifiers::ALT,
    ] {
        assert_eq!(
            tracker.classify(
                mouse_ev(MouseEventKind::Down(MouseButton::Left), 71, 5, mods),
                &map,
                t0,
            ),
            None
        );
        assert_eq!(tracker.active_drag(), None);
    }

    // Start a real drag, then verify modifier-held Drag/Up are ignored and reset clears drag.
    assert!(matches!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                71,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0,
        ),
        Some(MouseInput::DragStart {
            splitter: Splitter::NotesWidth,
            ..
        })
    ));
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                60,
                5,
                KeyModifiers::SHIFT
            ),
            &map,
            t0 + Duration::from_millis(10),
        ),
        None
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                60,
                5,
                KeyModifiers::SHIFT
            ),
            &map,
            t0 + Duration::from_millis(20),
        ),
        None
    );
    assert_eq!(tracker.active_drag(), Some(Splitter::NotesWidth));

    tracker.reset();
    assert_eq!(tracker.active_drag(), None);
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                50,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(30),
        ),
        None
    );

    // Missed Up recovery: starting a drag and then clicking LivePane clears drag cleanly.
    assert!(matches!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                71,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(40),
        ),
        Some(MouseInput::DragStart { .. })
    ));
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                10,
                5,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(50),
        ),
        Some(MouseInput::Click {
            target: HitTarget::LivePane,
            x: 10,
            y: 5,
        })
    );
    assert_eq!(tracker.active_drag(), None);
}

// ============================================================================
// M2 integration tests: drag -> live redraw -> 1 save on release,
// double-click reset, resize clamping without saving, mouse:false, captures
// ============================================================================

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("rtt_say_m2_{tag}_{}_{}", std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_m2_live_state() -> TuiState {
    let mut st = TuiState::new(UtcOffset::UTC);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    let _ = st.apply_session_updates(vec![
        SessionUpdate::Mode(WorkMode::Translate),
        SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs],
            target: Lang::Ko,
        }),
    ]);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.04,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(1_795_703_520_000),
            source: "Can we move the release check to tomorrow morning?".to_string(),
            translation: Some("내일 오전으로 릴리스 점검을 옮겨도 될까?".to_string()),
            lang: Some(Lang::En),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(1_795_703_530_000),
            source: "Sure, I will share the updated checklist tonight.".to_string(),
            translation: Some("좋아, 오늘 밤에 수정된 체크리스트 공유할게.".to_string()),
            lang: Some(Lang::En),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            speaker_label: None,
        },
    ]));
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-140000".to_string())),
        title: "RTT 2026-11-29 14:00".to_string(),
        lines: 12,
        keynotes: vec![
            Keynote {
                at: Timestamp::from_millis(1_795_703_520_000),
                text: "Release check moved to tomorrow morning.".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp::from_millis(1_795_703_530_000),
                text: "Updated checklist shared tonight.".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
        ],
        updating: false,
        summary: SummaryState::Idle,
        ..NotesView::default()
    }));
    st
}

#[test]
fn m2_drag_updates_screen_immediately_and_writes_once_on_release() {
    let dir = temp_dir("drag_once");
    fs::write(dir.join("tui.json"), "{\n  \"unknown_keep\": true\n}\n").expect("seed tui.json");

    let mut st = make_m2_live_state();
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Initial render at 120x32 (wide: NotesWidth divider at x = 71, SayHeight divider at y = 21 with 1-row timeline at y = 29).
    let buf0 = render_to_buffer(&mut st, 120, 32);
    assert_eq!(buf0[(71, 5)].symbol(), "│");
    assert_eq!(
        st.hit_map().hit(71, 5),
        Some(HitTarget::Splitter(Splitter::NotesWidth))
    );
    assert_eq!(
        st.hit_map().hit(20, 21),
        Some(HitTarget::Splitter(Splitter::SayHeight))
    );

    let t0 = Instant::now();
    let mut write_count = 0usize;

    // 1. Press on NotesWidth splitter -> focus unchanged, 0 writes.
    let (changed_down, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            71,
            5,
            KeyModifiers::NONE,
        ),
        t0,
    );
    assert!(!changed_down);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert_eq!(st.take_pending_layout_save(), None);

    // 2. Drag left across several positions -> screen updates each step, still 0 writes!
    let mut prev_sep_x = 71u16;
    for (step, col) in [(1u64, 65u16), (2, 60), (3, 55)] {
        let (changed, _) = st.handle_mouse(
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                col,
                5,
                KeyModifiers::NONE,
            ),
            t0 + Duration::from_millis(step * 15),
        );
        assert!(changed, "drag move to col={col} should dirty screen");
        assert_eq!(
            st.take_pending_layout_save(),
            None,
            "must NOT write tui.json while dragging"
        );
        let buf_step = render_to_buffer(&mut st, 120, 32);
        let sep_x = (1..119u16)
            .find(|&x| buf_step[(x, 5)].symbol() == "│")
            .expect("rendered vertical divider");
        assert!(
            sep_x < prev_sep_x && sep_x.abs_diff(col) <= 1,
            "divider must track dragged col={col} within +-1 cell (got sep_x={sep_x}, prev={prev_sep_x}):\n{}",
            buffer_to_text(&buf_step)
        );
        prev_sep_x = sep_x;
    }

    // 3. Release -> exactly 1 pending layout save, persisted once, preserving unknown_keep.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            55,
            5,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(80),
    );
    if let Some(sizes) = st.take_pending_layout_save() {
        persist_layout_config(&dir, sizes);
        write_count += 1;
    }
    assert_eq!(write_count, 1);
    assert_eq!(st.take_pending_layout_save(), None);
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    let loaded = load_tui_config(&dir);
    assert!(loaded.notices.is_empty());
    assert!(loaded.config.layout.notes_width.is_some());
    assert_eq!(loaded.config.layout.notes_height, None);
    assert_eq!(loaded.config.layout.say_height, None);
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("tui.json")).expect("read"))
            .expect("json");
    assert_eq!(raw["unknown_keep"], true);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn m2_double_click_splitter_resets_only_that_value_and_writes_once() {
    let dir = temp_dir("double_click_reset");
    let mut st = make_m2_live_state();
    let custom = PaneSizes::from_optional(Some(55), None, Some(35), None, None);
    st.set_pane_sizes(custom);
    persist_layout_config(&dir, custom);

    let buf0 = render_to_buffer(&mut st, 120, 32);
    let notes_sep_x = (1..119u16)
        .find(|&x| st.hit_map().hit(x, 5) == Some(HitTarget::Splitter(Splitter::NotesWidth)))
        .expect("custom NotesWidth splitter");
    assert_ne!(notes_sep_x, 71, "custom 55% should differ from default 40%");
    assert_eq!(buf0[(notes_sep_x, 5)].symbol(), "│");

    // Double-click NotesWidth splitter (down, up, down within DOUBLE_CLICK_MS).
    let t0 = Instant::now();
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            notes_sep_x,
            5,
            KeyModifiers::NONE,
        ),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            notes_sep_x,
            5,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(30),
    );
    assert_eq!(st.take_pending_layout_save(), None);

    let (changed, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            notes_sep_x,
            5,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(120),
    );
    assert!(changed);
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    let pending = st
        .take_pending_layout_save()
        .expect("reset schedules 1 save");
    assert!(!pending.is_custom(Splitter::NotesWidth));
    assert_eq!(pending.notes_width_pct, DEFAULT_NOTES_WIDTH_PCT);
    assert!(pending.is_custom(Splitter::SayHeight));
    assert_eq!(pending.say_height_pct, 35);
    assert_eq!(st.take_pending_layout_save(), None);

    persist_layout_config(&dir, pending);
    let loaded = load_tui_config(&dir);
    assert_eq!(loaded.config.layout.notes_width, None);
    assert_eq!(loaded.config.layout.say_height, Some(35));

    // Re-rendered divider returns to exact default column 71.
    let buf1 = render_to_buffer(&mut st, 120, 32);
    assert_eq!(buf1[(71, 5)].symbol(), "│");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn m2_window_resize_reapplies_percentages_and_clamps_without_saving() {
    let mut st = make_m2_live_state();
    let saved = PaneSizes::from_optional(Some(85), Some(80), Some(60), None, None);
    st.set_pane_sizes(saved);

    // Wide 120x32 -> notes_width 85% clamps to keep Translation >= 30 cols; say_height 60% applies.
    let buf_wide = render_to_buffer(&mut st, 120, 32);
    let sep_x = (1..119u16)
        .find(|&x| st.hit_map().hit(x, 2) == Some(HitTarget::Splitter(Splitter::NotesWidth)))
        .expect("wide divider");
    assert!(
        sep_x > MIN_TRANSLATION_WIDTH,
        "Translation must keep >= 30 cols on resize: sep_x={sep_x}"
    );
    assert_eq!(buf_wide[(sep_x, 2)].symbol(), "│");

    // Shrink to 80x24 -> Say 60% (12 rows) leaves upper_h=8 (< 11), so Notes hides first.
    let buf_80 = render_to_buffer(&mut st, 80, 24);
    let txt_80 = buffer_to_text(&buf_80);
    assert!(!txt_80.contains(" Notes "), "{txt_80}");
    assert!(txt_80.contains(" Say "), "{txt_80}");

    // Shrink to 80x12 (content_h = 9 < 10) -> Say also hides so Translation gets >= 6 rows.
    let buf_12 = render_to_buffer(&mut st, 80, 12);
    let txt_12 = buffer_to_text(&buf_12);
    assert!(!txt_12.contains(" Notes "), "{txt_12}");
    assert!(!txt_12.contains(" Say "), "{txt_12}");

    // Grow back to 120x32 -> stored percentages are unchanged and never wrote to tui.json!
    assert_eq!(st.pane_sizes(), saved);
    assert_eq!(st.take_pending_layout_save(), None);

    // mouse: false still uses stored sizes but refuses drag input.
    st.set_mouse_enabled(false);
    let buf_no_mouse = render_to_buffer(&mut st, 120, 32);
    assert_eq!(buf_no_mouse[(sep_x, 2)].symbol(), "│");
    assert!(st.hit_map().is_empty());
    let t0 = Instant::now();
    assert_eq!(
        st.handle_mouse(
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                sep_x,
                2,
                KeyModifiers::NONE
            ),
            t0,
        ),
        (false, rtt_tui::TuiAction::None)
    );
    assert_eq!(st.take_pending_layout_save(), None);
}

#[test]
fn m2_live_captures_at_80x24_120x32_and_52x16_and_default_notes_equivalence() {
    let mut st = make_m2_live_state();
    // Add one completed Say entry so captures show realistic Say content too.
    let t0 = Instant::now();
    let _ = st.handle_key(
        ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Char('i'),
            KeyModifiers::NONE,
        ),
        t0,
    );
    for ch in "잠깐 확인해 볼게".chars() {
        let _ = st.handle_key(
            ratatui::crossterm::event::KeyEvent::new(
                ratatui::crossterm::event::KeyCode::Char(ch),
                KeyModifiers::NONE,
            ),
            t0,
        );
    }
    let _ = st.handle_key(
        ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Enter,
            KeyModifiers::NONE,
        ),
        t0,
    );
    st.apply_update(UiUpdate::Compose {
        id: ComposeId(1),
        state: ComposeState::Done {
            text: "Let me check real quick.".to_string(),
            target: Lang::En,
        },
    });
    let _ = st.handle_key(
        ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Esc,
            KeyModifiers::NONE,
        ),
        t0,
    );

    // 1. 120x32 (wide): Notes width == legacy ((118 * 40) / 100).max(36) == 47, sep_x == 71.
    let buf120 = render_to_buffer(&mut st, 120, 32);
    let txt120 = buffer_to_text(&buf120);
    assert_eq!(buf120[(71, 2)].symbol(), "│", "{txt120}");
    assert!(txt120.contains("Notes"), "{txt120}");
    assert!(txt120.contains("Say · Korean → English"), "{txt120}");
    assert!(txt120.contains("Let me check real quick."), "{txt120}");

    // 2. 80x24 (narrow): timeline=1, Say takes 5 + 1 = 6 rows (upper_h = 14); Notes height == ((14*35)/100).clamp(5,12) == 5.
    let buf80 = render_to_buffer(&mut st, 80, 24);
    let txt80 = buffer_to_text(&buf80);
    let (_, notes_y) = find_text(&buf80, " Notes ").expect("80x24 Notes divider");
    let (_, say_y) = find_text(&buf80, " Say · Korean → English ").expect("80x24 Say divider");
    assert_eq!(notes_y, 9, "{txt80}");
    assert_eq!(say_y, 15, "{txt80}");
    assert_eq!(say_y - notes_y - 1, 5, "Notes inner height must be 5");
    assert!(txt80.contains("Let me check real quick."), "{txt80}");

    // 3. 52x16 (compact narrow): Notes hidden first, Say kept at min 3 rows above timeline (divider y = 9).
    let buf52 = render_to_buffer(&mut st, 52, 16);
    let txt52 = buffer_to_text(&buf52);
    assert!(!txt52.contains(" Notes "), "{txt52}");
    let (_, say52_y) = find_text(&buf52, " Say · Korean → English ").expect("52x16 Say divider");
    assert_eq!(say52_y, 9, "{txt52}");
    assert!(txt52.contains("Let me check real quick."), "{txt52}");

    if std::env::var_os("RTT_PRINT_M2_CAPTURES").is_some() {
        println!("=== 120x32 ===\n{txt120}\n=== 80x24 ===\n{txt80}\n=== 52x16 ===\n{txt52}");
    }
}
