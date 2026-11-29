//! Unit tests for pure Live-tab pane layout (`say-plan` 3.5 & 6 W1-M1).

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rtt_tui::hit::{HitMap, HitTarget, MouseInput, MouseTracker, DOUBLE_CLICK_MS};
use rtt_tui::layout::{
    drag_splitter_pct, live_layout, LiveLayout, LiveLayoutFlags, PaneSizes, Splitter,
    DEFAULT_NOTES_HEIGHT_PCT, DEFAULT_NOTES_MAX_HEIGHT, DEFAULT_NOTES_MIN_HEIGHT,
    DEFAULT_NOTES_MIN_WIDTH, DEFAULT_NOTES_WIDTH_PCT, DEFAULT_SAY_HEIGHT_PCT, MIN_NOTES_HEIGHT,
    MIN_NOTES_WIDTH, MIN_SAY_HEIGHT, MIN_TRANSLATION_HEIGHT, MIN_TRANSLATION_WIDTH, PANE_PCT_MAX,
    PANE_PCT_MIN, WIDE_LAYOUT_MIN_WIDTH,
};

fn assert_exact_partition(interior: Rect, layout: &LiveLayout) {
    let mut rects = vec![layout.translation];
    if let Some(r) = layout.notes {
        rects.push(r);
    }
    if let Some(r) = layout.say {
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
    assert_eq!(d.to_optional(), (None, None, None));
}

#[test]
fn legacy_notes_dimensions_match_existing_calculation_when_no_user_values() {
    let defaults = PaneSizes::default();
    let legacy_flags = LiveLayoutFlags {
        show_notes: true,
        show_say: false,
        lang_panel_open: false,
        reply_open: false,
    };

    // Wide screens: interior.width >= 100 -> notes_w = ((inner_w * 40) / 100).max(36).
    for inner_w in [100u16, 101, 118, 120, 150, 200] {
        for inner_h in [7u16, 12, 21, 29, 50] {
            let interior = Rect::new(1, 1, inner_w, inner_h);
            let layout = live_layout(interior, &defaults, legacy_flags);
            assert_exact_partition(interior, &layout);

            let expected_notes_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
            let expected_left_w = inner_w - expected_notes_w - 1;
            let notes = layout.notes.expect("wide notes shown");
            assert_eq!(notes.width, expected_notes_w, "inner_w={inner_w}");
            assert_eq!(
                layout.translation.width, expected_left_w,
                "inner_w={inner_w}"
            );
            assert_eq!(layout.say, None);
            assert_eq!(
                layout.splitter_rect(Splitter::NotesWidth),
                Some(Rect::new(1 + expected_left_w, 1, 1, inner_h))
            );
        }
    }

    // Narrow screens: interior.width < 100 -> notes_h = ((content_h * 35) / 100).clamp(5, 12),
    // shown iff content_h - (notes_h + 1) >= 6.
    for inner_w in [38u16, 50, 78, 99] {
        for inner_h in 6u16..=45 {
            let interior = Rect::new(1, 1, inner_w, inner_h);
            let layout = live_layout(interior, &defaults, legacy_flags);
            assert_exact_partition(interior, &layout);

            let expected_notes_h = ((usize::from(inner_h) * 35) / 100).clamp(5, 12) as u16;
            let expected_live_h = inner_h.saturating_sub(expected_notes_h + 1);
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
                assert_eq!(layout.translation, interior);
            }
        }
    }
}

#[test]
fn layout_table_wide_narrow_notes_custom_and_minimum_boundaries() {
    let default_prefs = PaneSizes::default();
    let custom_prefs = PaneSizes::from_optional(Some(25), Some(60), Some(30));

    // 1. Wide 120x32 terminal -> interior 118x29 with Say + Notes (default).
    let int_120x32 = Rect::new(1, 1, 118, 29);
    let l = live_layout(int_120x32, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_120x32, &l);
    assert_eq!(l.say, Some(Rect::new(1, 23, 118, 7)));
    assert_eq!(l.notes, Some(Rect::new(72, 1, 47, 21)));
    assert_eq!(l.translation, Rect::new(1, 1, 70, 21));
    assert_eq!(
        l.splitter_rect(Splitter::NotesWidth),
        Some(Rect::new(71, 1, 1, 21))
    );
    assert_eq!(
        l.splitter_rect(Splitter::SayHeight),
        Some(Rect::new(1, 22, 118, 1))
    );

    // 2. Wide 120x32 with Notes hidden -> Translation full width above Say.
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
    assert_eq!(l_no_notes.translation, Rect::new(1, 1, 118, 21));
    assert_eq!(l_no_notes.say, Some(Rect::new(1, 23, 118, 7)));
    assert_eq!(l_no_notes.splitters.len(), 1);
    assert_eq!(l_no_notes.splitters[0].1, Splitter::SayHeight);

    // 3. Wide 100x29 with custom notes_width = 25% (< legacy min 36, >= hard min 24).
    let int_100 = Rect::new(1, 1, WIDE_LAYOUT_MIN_WIDTH, 29);
    let l_custom_wide = live_layout(int_100, &custom_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_100, &l_custom_wide);
    assert_eq!(l_custom_wide.notes.expect("notes").width, 25);
    assert_eq!(l_custom_wide.translation.width, 74);

    // 4. Narrow 80x24 terminal -> interior 78x21 with Say + Notes (default).
    let int_80x24 = Rect::new(1, 1, 78, 21);
    let l_80 = live_layout(int_80x24, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_80x24, &l_80);
    assert_eq!(l_80.say, Some(Rect::new(1, 17, 78, 5)));
    assert_eq!(
        l_80.notes,
        Some(Rect::new(1, 11, 78, DEFAULT_NOTES_MIN_HEIGHT))
    );
    assert_eq!(l_80.translation, Rect::new(1, 1, 78, 9));
    assert_eq!(
        l_80.splitter_rect(Splitter::NotesHeight),
        Some(Rect::new(1, 10, 78, 1))
    );
    assert_eq!(
        l_80.splitter_rect(Splitter::SayHeight),
        Some(Rect::new(1, 16, 78, 1))
    );

    // 5. Narrow 52x16 terminal -> interior 50x13: Notes hidden first, Say kept at min 3 rows.
    let int_52x16 = Rect::new(1, 1, 50, 13);
    let l_52 = live_layout(int_52x16, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_52x16, &l_52);
    assert_eq!(l_52.notes, None);
    assert_eq!(l_52.say, Some(Rect::new(1, 11, 50, 3)));
    assert_eq!(l_52.translation, Rect::new(1, 1, 50, 9));

    // 6. Height = 10 -> exact minimum for Translation (6) + splitter (1) + Say (3); Notes hidden.
    let int_h10 = Rect::new(1, 1, 50, 10);
    let l_h10 = live_layout(int_h10, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_h10, &l_h10);
    assert_eq!(l_h10.notes, None);
    assert_eq!(l_h10.translation.height, MIN_TRANSLATION_HEIGHT);
    assert_eq!(l_h10.say.expect("say fits at h=10").height, MIN_SAY_HEIGHT);

    // 7. Height = 9 -> Translation cannot get 6 rows with Say, so Say is also hidden.
    let int_h9 = Rect::new(1, 1, 50, 9);
    let l_h9 = live_layout(int_h9, &default_prefs, LiveLayoutFlags::default());
    assert_exact_partition(int_h9, &l_h9);
    assert_eq!(l_h9.notes, None);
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

    let small_notes_custom = PaneSizes::from_optional(None, Some(10), Some(25));
    let int_h15 = Rect::new(1, 1, 78, 15); // say=3+1=4, upper=11 -> custom min 4 fits, default min 5 would not
    let l_min4 = live_layout(int_h15, &small_notes_custom, LiveLayoutFlags::default());
    assert_exact_partition(int_h15, &l_min4);
    assert_eq!(
        l_min4.notes.expect("custom min 4 fits").height,
        MIN_NOTES_HEIGHT
    );
    assert_eq!(l_min4.translation.height, MIN_TRANSLATION_HEIGHT);
    let l_default_h15 = live_layout(int_h15, &default_prefs, LiveLayoutFlags::default());
    assert_eq!(
        l_default_h15.notes, None,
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
                let prefs = PaneSizes::from_optional(Some(notes_w), Some(notes_h), Some(say_h));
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
    assert_eq!(prefs.to_optional(), (Some(pct_w), None, Some(pct_say)));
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
