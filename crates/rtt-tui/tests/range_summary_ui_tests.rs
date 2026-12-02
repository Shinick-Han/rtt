//! Synthetic TestBackend tests for TIMELINE M1 W3 range summary popup & `range_summary` key
//! (`docs/timeline-plan.md` section 4, S-1..S-5).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, RangeSummaryState, RangeSummaryView, SentenceId,
    Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SettingsBackend};
use rtt_tui::test_support::{buffer_to_text, click, find_text, render_to_buffer, wheel};
use rtt_tui::{
    compute_range_summary_popup_rect, display_width, format_range_summary_header,
    FakeSettingsBackend, HitTarget, RebindableAction, RuntimeKeymap, ScrollTarget, Theme,
    TuiAction, TuiState, RANGE_SUMMARY_EMPTY_NOTICE,
};
use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

fn ts_utc(year: i32, month: Month, day: u8, h: u8, m: u8, s: u8) -> Timestamp {
    let dt = PrimitiveDateTime::new(
        Date::from_calendar_date(year, month, day).expect("valid date"),
        Time::from_hms(h, m, s).expect("valid time"),
    )
    .assume_utc();
    Timestamp::from_millis((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

fn press_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press_shift_f8() -> KeyEvent {
    KeyEvent::new(KeyCode::F(8), KeyModifiers::SHIFT)
}

fn press_ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn mouse_down(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_drag(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_up(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn make_live_state_with_entries() -> TuiState {
    let mut state = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let fb = FakeSettingsBackend::with_stored_key();
    state.set_settings_status(fb.status());
    state.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    for i in 0..6u64 {
        state.apply_update(UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(i + 1),
            at: ts_utc(2026, Month::November, 29, 14, (i * 5) as u8, 0),
            source: format!("Source caption sentence {i} for timeline testing."),
            translation: Some(format!("Translated caption line {i} for summary.")),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        }));
    }
    state
}

fn select_translation_lines(state: &mut TuiState, t0: Instant) -> (Timestamp, Timestamp) {
    let buf = render_to_buffer(state, 80, 24);
    let (x1, y1) = find_text(&buf, "Translated caption line 4").expect("line 4 visible");
    let (x2, y2) = find_text(&buf, "Translated caption line 5").expect("line 5 visible");
    let _ = state.handle_mouse(mouse_down(x1, y1), t0);
    let _ = state.handle_mouse(mouse_drag(x2 + 10, y2), t0 + Duration::from_millis(20));
    let _ = state.handle_mouse(mouse_up(x2 + 10, y2), t0 + Duration::from_millis(40));
    state
        .selection_time_range()
        .expect("translation selection must produce time range")
}

fn find_scrollbar_rect(state: &TuiState, target: ScrollTarget) -> Rect {
    state
        .hit_map()
        .entries()
        .iter()
        .rev()
        .find_map(|&(rect, hit)| (hit == HitTarget::Scrollbar(target)).then_some(rect))
        .unwrap_or_else(|| panic!("expected HitTarget::Scrollbar({target:?}) in hit_map"))
}

#[test]
fn s1_priority_order_selection_then_timeline_then_reopen_then_empty_notice() {
    let t0 = Instant::now();
    let mut state = make_live_state_with_entries();

    // 4) Nothing selected, no timeline range, no prior summary -> notice, popup stays closed.
    let (changed, action) = state.handle_key(press_shift_f8(), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(!state.is_range_summary_open());
    assert_eq!(
        state.active_alert().map(|a| a.text),
        Some(RANGE_SUMMARY_EMPTY_NOTICE.to_string())
    );

    // 2) Timeline range only -> emits RequestRangeSummary for timeline_range and opens popup.
    let tl_from = ts_utc(2026, Month::November, 29, 14, 2, 0);
    let tl_to = ts_utc(2026, Month::November, 29, 14, 35, 0);
    state.set_timeline_range(Some((tl_from, tl_to)));
    let (changed, action) = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(10));
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::RequestRangeSummary {
            from: tl_from,
            to: tl_to,
        })
    );
    assert!(state.is_range_summary_open());
    assert_eq!(
        state.range_summary().map(|v| &v.state),
        Some(&RangeSummaryState::Loading)
    );

    // Close popup with Esc -> result remains stored (S-4).
    let (closed, act) = state.handle_key(press_key(KeyCode::Esc), t0 + Duration::from_millis(20));
    assert!(closed);
    assert_eq!(act, TuiAction::None);
    assert!(!state.is_range_summary_open());
    assert!(state.range_summary().is_some());

    // 1) Translation selection takes priority over timeline_range and prior summary.
    let (sel_from, sel_to) = select_translation_lines(&mut state, t0 + Duration::from_millis(30));
    assert_ne!((sel_from, sel_to), (tl_from, tl_to));
    let (changed, action) = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(100));
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::RequestRangeSummary {
            from: sel_from,
            to: sel_to,
        })
    );
    assert!(state.is_range_summary_open());

    // Simulate engine Done while closed (S-4: keeps updating in background).
    let _ = state.handle_key(press_key(KeyCode::Esc), t0 + Duration::from_millis(110));
    assert!(!state.is_range_summary_open());
    state.set_timeline_range(None);
    let _ = state.handle_key(press_key(KeyCode::Esc), t0 + Duration::from_millis(120)); // clear selection
    assert!(state.selection_time_range().is_none());

    state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
        from: sel_from,
        to: sel_to,
        title: "Range 14:05\u{2013}14:15".to_string(),
        state: RangeSummaryState::Done {
            text: "## Decisions\n- Keep streaming while closed.".to_string(),
            at: ts_utc(2026, Month::November, 29, 14, 16, 0),
        },
    }));
    assert!(!state.is_range_summary_open());

    // 3) Neither selection nor timeline range, prior summary exists -> reopens without new command.
    let (reopened, act) = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(130));
    assert!(reopened);
    assert_eq!(act, TuiAction::None);
    assert!(state.is_range_summary_open());
    let buf = render_to_buffer(&mut state, 80, 24);
    assert!(buffer_to_text(&buf).contains("Keep streaming while closed."));
}

#[test]
fn s2_selection_shows_clickable_summarize_hint_and_f8_remains_unchanged() {
    let t0 = Instant::now();
    let mut state = make_live_state_with_entries();

    // Without selection, Shift+F8 Summarize is absent from bottom border.
    let buf_idle = render_to_buffer(&mut state, 80, 24);
    assert!(!buffer_to_text(&buf_idle).contains("Shift+F8 Summarize"));

    // Select lines in translation pane -> bottom border shows clickable Shift+F8 Summarize.
    let (sel_from, sel_to) = select_translation_lines(&mut state, t0);
    let buf_sel = render_to_buffer(&mut state, 80, 24);
    let text_sel = buffer_to_text(&buf_sel);
    assert!(
        text_sel.contains("Shift+F8 Summarize"),
        "expected Shift+F8 Summarize hint:\n{text_sel}"
    );

    // Clicking Shift+F8 Summarize triggers RequestRangeSummary with the selected range.
    let (hx, hy) = find_text(&buf_sel, "Shift+F8 Summarize").expect("clickable hint");
    let (changed, action) = click(&mut state, hx + 2, hy, t0 + Duration::from_millis(80));
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::RequestRangeSummary {
            from: sel_from,
            to: sel_to,
        })
    );
    assert!(state.is_range_summary_open());

    // Close popup, verify F8 (note summary) still works as before.
    let _ = state.handle_key(press_key(KeyCode::Esc), t0 + Duration::from_millis(90));
    let (_, f8_action) =
        state.handle_key(press_key(KeyCode::F(8)), t0 + Duration::from_millis(100));
    assert_eq!(f8_action, TuiAction::Command(UiCommand::RequestSummary));
}

#[test]
fn s3_s4_s5_popup_scroll_drag_copy_save_retry_toggle_close_and_modal_isolation() {
    let t0 = Instant::now();
    let mut state = make_live_state_with_entries();
    let from = ts_utc(2026, Month::November, 29, 14, 2, 0);
    let to = ts_utc(2026, Month::November, 29, 14, 35, 0);

    // Cross-day header format check.
    assert_eq!(
        format_range_summary_header(from, to, UtcOffset::UTC),
        "Summary · Nov 29 14:02\u{2013}14:35"
    );
    assert_eq!(
        format_range_summary_header(
            ts_utc(2026, Month::November, 28, 23, 40, 0),
            ts_utc(2026, Month::November, 29, 0, 15, 0),
            UtcOffset::UTC,
        ),
        "Summary · Nov 28 23:40\u{2013}Nov 29 00:15"
    );

    // Trigger via timeline range -> opens in Loading state.
    state.set_timeline_range(Some((from, to)));
    let _ = state.handle_key(press_shift_f8(), t0);
    assert!(state.is_range_summary_open());
    // Loading: Ctrl+S and c do nothing.
    assert_eq!(
        state.handle_key(press_ctrl('s'), t0 + Duration::from_millis(10)),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(
            press_key(KeyCode::Char('c')),
            t0 + Duration::from_millis(20)
        ),
        (false, TuiAction::None)
    );
    // Spinner ticks while loading.
    let _ = state.tick(t0 + Duration::from_millis(30));
    assert!(state.tick(t0 + Duration::from_millis(200)));

    // Writing state: c copies streamed text, Ctrl+S still ignored until Done.
    let streamed = "## Summary\n- Streaming point one\n- Streaming point two";
    state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
        from,
        to,
        title: "Range 14:02\u{2013}14:35".to_string(),
        state: RangeSummaryState::Writing(streamed.to_string()),
    }));
    assert_eq!(
        state.handle_key(press_ctrl('s'), t0 + Duration::from_millis(210)),
        (false, TuiAction::None)
    );
    let (copied, copy_act) = state.handle_key(
        press_key(KeyCode::Char('c')),
        t0 + Duration::from_millis(220),
    );
    assert!(copied);
    assert_eq!(copy_act, TuiAction::CopyToClipboard(streamed.to_string()));

    // Done state with long Markdown body -> test keyboard scroll, wheel, scrollbar drag, Ctrl+S.
    let mut long_md = String::from("## Decisions\n");
    for i in 1..=45 {
        long_md.push_str(&format!(
            "- Bullet item {i:02} covering the selected range.\n"
        ));
    }
    state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
        from,
        to,
        title: "Range 14:02\u{2013}14:35".to_string(),
        state: RangeSummaryState::Done {
            text: long_md.clone(),
            at: ts_utc(2026, Month::November, 29, 14, 36, 0),
        },
    }));
    let buf = render_to_buffer(&mut state, 80, 24);
    let txt = buffer_to_text(&buf);
    assert!(txt.contains("Summary · Nov 29 14:02\u{2013}14:35"));
    assert!(txt.contains("Ctrl+S Save · c Copy · Esc Close"));

    // Keyboard scroll: Down, PgDn, End, Home.
    assert!(
        state
            .handle_key(press_key(KeyCode::Down), t0 + Duration::from_millis(230))
            .0
    );
    assert_eq!(state.range_summary_scroll_top(), 1);
    assert!(
        state
            .handle_key(
                press_key(KeyCode::PageDown),
                t0 + Duration::from_millis(240)
            )
            .0
    );
    assert!(state.range_summary_scroll_top() > 1);
    assert!(
        state
            .handle_key(press_key(KeyCode::End), t0 + Duration::from_millis(250))
            .0
    );
    let max_scroll = state.range_summary_scroll_top();
    assert!(max_scroll > 5);
    assert!(
        state
            .handle_key(press_key(KeyCode::Home), t0 + Duration::from_millis(260))
            .0
    );
    assert_eq!(state.range_summary_scroll_top(), 0);

    // Wheel inside popup body scrolls without closing popup.
    let popup = compute_range_summary_popup_rect(Rect::new(0, 0, 80, 24));
    let (w_ok, _) = wheel(
        &mut state,
        popup.x + 5,
        popup.y + 3,
        true,
        t0 + Duration::from_millis(270),
    );
    assert!(w_ok);
    assert_eq!(state.range_summary_scroll_top(), 3);
    assert!(state.is_range_summary_open());

    // Scrollbar drag (including outside popup) jumps & follows pointer without closing popup!
    let _ = render_to_buffer(&mut state, 80, 24);
    let sb = find_scrollbar_rect(&state, ScrollTarget::RangeSummary);
    let sb_bottom = sb.bottom().saturating_sub(1);
    let (drag_start, _) =
        state.handle_mouse(mouse_down(sb.x, sb_bottom), t0 + Duration::from_millis(280));
    assert!(drag_start);
    assert_eq!(state.range_summary_scroll_top(), max_scroll);
    let (drag_top, _) = state.handle_mouse(mouse_drag(0, sb.y), t0 + Duration::from_millis(290));
    assert!(drag_top);
    assert_eq!(state.range_summary_scroll_top(), 0);
    let _ = state.handle_mouse(mouse_up(0, sb.y), t0 + Duration::from_millis(300));
    assert!(state.is_range_summary_open());

    // Clicking non-hint interior of popup does NOT close popup.
    let (inner_click, _) = click(
        &mut state,
        popup.x + 5,
        popup.y + 3,
        t0 + Duration::from_millis(310),
    );
    assert!(!inner_click);
    assert!(state.is_range_summary_open());

    // Ctrl+S emits SaveRangeSummary when Done.
    let (_, save_act) = state.handle_key(press_ctrl('s'), t0 + Duration::from_millis(320));
    assert_eq!(save_act, TuiAction::Command(UiCommand::SaveRangeSummary));

    // Modal isolation: background Tab / n / i / Enter do nothing; Ctrl+C does NOT quit; q quits.
    for code in [
        KeyCode::Tab,
        KeyCode::Char('n'),
        KeyCode::Char('i'),
        KeyCode::Enter,
    ] {
        assert_eq!(
            state.handle_key(press_key(code), t0 + Duration::from_millis(330)),
            (false, TuiAction::None),
            "background key {code:?} must not leak through modal"
        );
    }
    assert_eq!(
        state.handle_key(press_ctrl('c'), t0 + Duration::from_millis(340)),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(
            press_key(KeyCode::Char('q')),
            t0 + Duration::from_millis(350)
        ),
        (false, TuiAction::Command(UiCommand::Quit))
    );

    // S-5: Shift+F8 while open (Done) closes popup without emitting a new request.
    let (closed, act) = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(360));
    assert!(closed);
    assert_eq!(act, TuiAction::None);
    assert!(!state.is_range_summary_open());

    // Reopen, click outside popup -> closes popup (S-4).
    state.set_timeline_range(None);
    let _ = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(370));
    assert!(state.is_range_summary_open());
    let _ = render_to_buffer(&mut state, 80, 24);
    let (outside_closed, _) = click(&mut state, 0, 1, t0 + Duration::from_millis(380));
    assert!(outside_closed);
    assert!(!state.is_range_summary_open());

    // Failed state -> shows error + Shift+F8 Retry; pressing Shift+F8 retries same range.
    state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
        from,
        to,
        title: "Range 14:02\u{2013}14:35".to_string(),
        state: RangeSummaryState::Failed("Rate limit exceeded. Try again.".to_string()),
    }));
    let _ = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(390));
    assert!(state.is_range_summary_open());
    let buf_fail = render_to_buffer(&mut state, 80, 24);
    let fail_txt = buffer_to_text(&buf_fail);
    assert!(fail_txt.contains("Rate limit exceeded. Try again."));
    assert!(fail_txt.contains("Shift+F8 Retry · Esc Close"));

    let (retried, retry_act) = state.handle_key(press_shift_f8(), t0 + Duration::from_millis(400));
    assert!(retried);
    assert_eq!(
        retry_act,
        TuiAction::Command(UiCommand::RequestRangeSummary { from, to })
    );
    assert!(state.is_range_summary_open());
    assert_eq!(
        state.range_summary().map(|v| &v.state),
        Some(&RangeSummaryState::Loading)
    );

    // Tiny terminal (39x9) renders full-screen without panic.
    let tiny = render_to_buffer(&mut state, 39, 9);
    assert_eq!(tiny.area, Rect::new(0, 0, 39, 9));
}

#[test]
fn rebinding_range_summary_updates_live_and_popup_hints_and_rejects_conflicts() {
    let t0 = Instant::now();
    assert_eq!(RebindableAction::COUNT, 15);
    assert_eq!(RebindableAction::RangeSummary.name(), "range_summary");
    assert_eq!(RebindableAction::RangeSummary.default_key(), "Shift+F8");

    // Valid rebind to F11.
    let mut ov = BTreeMap::new();
    ov.insert("range_summary".to_string(), "F11".to_string());
    let loaded = RuntimeKeymap::from_overrides(&ov);
    assert!(loaded.notices.is_empty());
    assert_eq!(
        loaded
            .keymap
            .active_key_label(RebindableAction::RangeSummary),
        "F11"
    );

    let mut state = make_live_state_with_entries();
    state.set_keymap(loaded.keymap);
    let (sel_from, sel_to) = select_translation_lines(&mut state, t0);
    let buf_sel = render_to_buffer(&mut state, 80, 24);
    assert!(buffer_to_text(&buf_sel).contains("F11 Summarize"));

    // Old Shift+F8 is unbound; new F11 triggers range summary.
    assert_eq!(
        state.handle_key(press_shift_f8(), t0 + Duration::from_millis(60)),
        (false, TuiAction::None)
    );
    let (changed, act) =
        state.handle_key(press_key(KeyCode::F(11)), t0 + Duration::from_millis(70));
    assert!(changed);
    assert_eq!(
        act,
        TuiAction::Command(UiCommand::RequestRangeSummary {
            from: sel_from,
            to: sel_to,
        })
    );

    // Failed state popup hint reflects rebound F11 Retry.
    state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
        from: sel_from,
        to: sel_to,
        title: "Range 14:05\u{2013}14:15".to_string(),
        state: RangeSummaryState::Failed("Network timeout.".to_string()),
    }));
    let buf_fail = render_to_buffer(&mut state, 80, 24);
    assert!(buffer_to_text(&buf_fail).contains("F11 Retry · Esc Close"));

    // Conflict with fixed Esc or another action is rejected.
    let mut conflict = BTreeMap::new();
    conflict.insert("range_summary".to_string(), "F8".to_string());
    let res = RuntimeKeymap::from_overrides(&conflict);
    assert!(!res.notices.is_empty());
    assert_eq!(
        res.keymap.active_key_label(RebindableAction::RangeSummary),
        "Shift+F8"
    );
}

#[test]
fn timeline_m1_captures_writing_done_and_failed_at_80x24() {
    let t0 = Instant::now();
    let from = ts_utc(2026, Month::November, 29, 14, 2, 0);
    let to = ts_utc(2026, Month::November, 29, 14, 35, 0);

    let scenarios: &[(&str, RangeSummaryState)] = &[
        (
            "Writing",
            RangeSummaryState::Writing(
                "## Key topics\n- Agreed to split timeline delivery into two phases.\n- Ad-hoc range summary runs separately from live notes."
                    .to_string(),
            ),
        ),
        (
            "Done",
            RangeSummaryState::Done {
                text: "## Decisions\n- Ship timeline bar and range summary popup in phase 1.\n- Keep live notes and exports isolated from ad-hoc range summaries.\n\n## Action items\n- Alex: Wire range history loading and Markdown export.\n- Sam: Add timeline bar compression and drag selection."
                    .to_string(),
                at: ts_utc(2026, Month::November, 29, 14, 36, 0),
            },
        ),
        (
            "Failed",
            RangeSummaryState::Failed(
                "No saved captions in this range.".to_string(),
            ),
        ),
    ];

    for (label, summary_state) in scenarios {
        let mut state = make_live_state_with_entries();
        state.set_timeline_range(Some((from, to)));
        let _ = state.handle_key(press_shift_f8(), t0);
        state.apply_update(UiUpdate::RangeSummary(RangeSummaryView {
            from,
            to,
            title: "Range 14:02\u{2013}14:35".to_string(),
            state: summary_state.clone(),
        }));
        let buf = render_to_buffer(&mut state, 80, 24);
        let text = buffer_to_text(&buf);
        assert_eq!(text.lines().count(), 24);
        for line in text.lines() {
            assert!(
                display_width(line) <= 80,
                "{label} line exceeded 80: `{line}`"
            );
        }
        assert!(text.contains("Summary · Nov 29 14:02\u{2013}14:35"));
        if std::env::var_os("RTT_PRINT_TIMELINE_CAPTURES").is_some() {
            println!("### Range Summary Popup — {label} (80x24)\n\n```text\n{text}\n```\n");
        }
    }
}
