//! LIVEUI M0 unit and TestBackend integration tests (UT-1, UT-2, UT-3 in `docs/liveui-plan.md`).

use std::fs;
use std::io;
use std::panic;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, ModelInfo, ModelKind, ReplyOutput, ReplyPair,
    ReplySet, ReplyState, SentenceId, Speaker, Timestamp, UiUpdate, Usage,
};
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session::{load_tui_config, parse_tui_config_str, save_tui_config, TuiConfig};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionBackend, SessionCommand, SessionId, SettingsBackend,
    SettingsUpdate,
};
use rtt_tui::test_support::{
    click, click_onboarding, find_text, left_click_event, render_onboarding_to_buffer,
    render_to_buffer, wheel_event,
};
use rtt_tui::{
    dispatch_panic_hook, ActiveTab, DisplayMode, FakeSessionBackend, FakeSettingsBackend, HitMap,
    HitTarget, MouseInput, MouseTracker, OnboardingState, OnboardingStep, PanicHookAction,
    SettingsSubView, TerminalGuard, TerminalOps, Theme, TuiAction, TuiState, DOUBLE_CLICK_MS,
    WHEEL_STEP,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn mouse_ev(kind: MouseEventKind, x: u16, y: u16, modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_liveui_m0_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

// ============================================================================
// UT-1: HitMap & MouseTracker (M-2, M-4)
// ============================================================================

#[test]
fn ut1_hit_map_overlap_bounds_empty_and_clear() {
    let mut map = HitMap::new();
    assert!(map.is_empty());

    // Empty rects are ignored.
    map.push(Rect::new(0, 0, 0, 5), HitTarget::LivePane);
    map.push(Rect::new(0, 0, 5, 0), HitTarget::NotesPane);
    assert!(map.is_empty());

    // Overlapping rects: last pushed wins (M-4).
    map.push(Rect::new(2, 3, 10, 4), HitTarget::LivePane);
    map.push(Rect::new(5, 4, 4, 2), HitTarget::ReplyOption(1));

    // Inside outer only.
    assert_eq!(map.hit(2, 3), Some(HitTarget::LivePane));
    assert_eq!(map.hit(11, 6), Some(HitTarget::LivePane));
    // Just outside outer exclusive right/bottom edges.
    assert_eq!(map.hit(12, 6), None);
    assert_eq!(map.hit(11, 7), None);
    assert_eq!(map.hit(1, 3), None);
    // Inside overlap -> later push wins.
    assert_eq!(map.hit(5, 4), Some(HitTarget::ReplyOption(1)));
    assert_eq!(map.hit(8, 5), Some(HitTarget::ReplyOption(1)));
    assert_eq!(map.hit(9, 5), Some(HitTarget::LivePane));

    map.clear();
    assert!(map.is_empty());
    assert_eq!(map.hit(5, 4), None);
}

#[test]
fn ut1_mouse_tracker_double_click_timing_tolerance_and_ignored_events() {
    assert_eq!(DOUBLE_CLICK_MS, 400);
    assert_eq!(WHEEL_STEP, 3);

    let mut map = HitMap::new();
    map.push(Rect::new(10, 5, 20, 3), HitTarget::SessionRow(0));
    map.push(Rect::new(10, 8, 20, 1), HitTarget::SessionRow(1));

    let mut tracker = MouseTracker::new();
    let t0 = Instant::now();

    // First click -> Click.
    let c1 = tracker.classify(left_click_event(15, 6), &map, t0);
    assert_eq!(
        c1,
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(0),
            x: 15,
            y: 6,
        })
    );

    // Release and move between clicks must NOT break double-click detection.
    assert_eq!(
        tracker.classify(
            mouse_ev(
                MouseEventKind::Up(MouseButton::Left),
                15,
                6,
                KeyModifiers::NONE
            ),
            &map,
            t0 + Duration::from_millis(20),
        ),
        None
    );
    assert_eq!(
        tracker.classify(
            mouse_ev(MouseEventKind::Moved, 16, 7, KeyModifiers::NONE),
            &map,
            t0 + Duration::from_millis(40),
        ),
        Some(MouseInput::Hover { x: 16, y: 7 })
    );

    // Second click within 400ms and within +-1 cell -> DoubleClick!
    let c2 = tracker.classify(
        left_click_event(16, 7),
        &map,
        t0 + Duration::from_millis(DOUBLE_CLICK_MS),
    );
    assert_eq!(
        c2,
        Some(MouseInput::DoubleClick {
            target: HitTarget::SessionRow(0),
            x: 16,
            y: 7,
        })
    );

    // Third click immediately after DoubleClick starts a fresh Click (no double-double-click).
    let t1 = t0 + Duration::from_millis(450);
    assert_eq!(
        tracker.classify(left_click_event(16, 7), &map, t1),
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(0),
            x: 16,
            y: 7,
        })
    );

    // 401ms later -> plain Click, not DoubleClick.
    let t2 = t1 + Duration::from_millis(DOUBLE_CLICK_MS + 1);
    assert_eq!(
        tracker.classify(left_click_event(16, 7), &map, t2),
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(0),
            x: 16,
            y: 7,
        })
    );

    // +-2 cells away within 400ms -> plain Click, not DoubleClick.
    let t3 = t2 + Duration::from_millis(100);
    assert_eq!(
        tracker.classify(left_click_event(18, 7), &map, t3),
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(0),
            x: 18,
            y: 7,
        })
    );

    // Different target within +-1 cell and 400ms -> plain Click.
    let t4 = t3 + Duration::from_millis(100);
    assert_eq!(
        tracker.classify(left_click_event(18, 8), &map, t4),
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(1),
            x: 18,
            y: 8,
        })
    );

    // Empty space click resets last_click so returning to SessionRow(1) is a plain Click.
    let t5 = t4 + Duration::from_millis(50);
    assert_eq!(tracker.classify(left_click_event(0, 0), &map, t5), None);
    let t6 = t5 + Duration::from_millis(50);
    assert_eq!(
        tracker.classify(left_click_event(18, 8), &map, t6),
        Some(MouseInput::Click {
            target: HitTarget::SessionRow(1),
            x: 18,
            y: 8,
        })
    );

    // Wheel up/down.
    assert_eq!(
        tracker.classify(wheel_event(15, 6, false), &map, t6),
        Some(MouseInput::Wheel {
            target: HitTarget::SessionRow(0),
            down: false,
        })
    );
    assert_eq!(
        tracker.classify(wheel_event(15, 6, true), &map, t6),
        Some(MouseInput::Wheel {
            target: HitTarget::SessionRow(0),
            down: true,
        })
    );

    // Idle pointer motion emits Hover (H-3).
    assert_eq!(
        tracker.classify(
            mouse_ev(MouseEventKind::Moved, 15, 6, KeyModifiers::NONE),
            &map,
            t6,
        ),
        Some(MouseInput::Hover { x: 15, y: 6 })
    );

    // Ignored buttons/kinds: right, middle, drag, release, horizontal scroll.
    for ignored_kind in [
        MouseEventKind::Down(MouseButton::Right),
        MouseEventKind::Down(MouseButton::Middle),
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Right),
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::ScrollLeft,
        MouseEventKind::ScrollRight,
    ] {
        assert_eq!(
            tracker.classify(mouse_ev(ignored_kind, 15, 6, KeyModifiers::NONE), &map, t6),
            None,
            "must ignore {ignored_kind:?}"
        );
    }

    // Any Shift / Ctrl / Alt modifier is ignored on both clicks and wheel (M-2).
    for mods in [
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::SHIFT | KeyModifiers::CONTROL,
    ] {
        assert_eq!(
            tracker.classify(
                mouse_ev(MouseEventKind::Down(MouseButton::Left), 15, 6, mods),
                &map,
                t6,
            ),
            None,
            "must ignore click with {mods:?}"
        );
        assert_eq!(
            tracker.classify(mouse_ev(MouseEventKind::ScrollDown, 15, 6, mods), &map, t6),
            None,
            "must ignore wheel with {mods:?}"
        );
    }
}

// ============================================================================
// UT-2: Every registered hint-bar Key/KeyWith button == pressing that key
// ============================================================================

fn make_demo_tui_state(explorer_dir: Option<&PathBuf>) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let sess = FakeSessionBackend::new_demo();
    let _ = st.apply_session_updates(sess.snapshot());
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    if let Some(dir) = explorer_dir {
        st.set_last_open_dir(Some(dir.clone()));
    }
    st
}

fn assert_all_tui_hint_buttons_match_keys<F>(label: &str, make_state: F, t0: Instant)
where
    F: Fn() -> TuiState,
{
    for (w, h) in [(80u16, 24u16), (120u16, 30u16)] {
        let mut probe = make_state();
        let _ = render_to_buffer(&mut probe, w, h);
        let key_entries: Vec<(Rect, HitTarget)> = probe
            .hit_map()
            .entries()
            .iter()
            .copied()
            .filter(|(_, t)| matches!(t, HitTarget::Key(_) | HitTarget::KeyWith(_, _)))
            .collect();
        assert!(
            !key_entries.is_empty(),
            "{label} ({w}x{h}) should register at least one Key/KeyWith hint button"
        );

        for (rect, target) in key_entries {
            let (code, mods) = match target {
                HitTarget::Key(c) => (c, KeyModifiers::NONE),
                HitTarget::KeyWith(c, m) => (c, m),
                _ => unreachable!(),
            };
            let mut s_mouse = make_state();
            let mut s_key = make_state();
            let _ = render_to_buffer(&mut s_mouse, w, h);
            let _ = render_to_buffer(&mut s_key, w, h);

            // Click the leftmost and center cell of the registered button rect.
            let click_x = rect.x + rect.width / 2;
            let click_y = rect.y;
            assert_eq!(
                s_mouse.hit_map().hit(click_x, click_y),
                Some(target),
                "{label} ({w}x{h}) hit mismatch at ({click_x},{click_y})"
            );

            let res_mouse = click(&mut s_mouse, click_x, click_y, t0);
            let res_key = s_key.handle_key(KeyEvent::new(code, mods), t0);
            assert_eq!(
                res_mouse, res_key,
                "{label} ({w}x{h}) target {target:?} mouse result != key result"
            );
            assert_eq!(
                s_mouse.active_tab(),
                s_key.active_tab(),
                "{label} ({w}x{h}) target {target:?} active_tab mismatch"
            );
        }
    }
}

#[test]
fn ut2_tui_hint_bar_buttons_match_keyboard_at_80x24_and_120x30() {
    let t0 = Instant::now();
    let dir = temp_dir("ut2_exp");
    fs::write(dir.join("clip.wav"), b"wav").expect("write wav");

    // 1. Live (Translate)
    assert_all_tui_hint_buttons_match_keys("Live Translate", || make_demo_tui_state(None), t0);

    // 2. Live (RecordOnly)
    assert_all_tui_hint_buttons_match_keys(
        "Live RecordOnly",
        || {
            let mut st = make_demo_tui_state(None);
            st.set_display_mode(DisplayMode::RecordOnly);
            st
        },
        t0,
    );

    // 3. Live (reply open)
    assert_all_tui_hint_buttons_match_keys(
        "Live ReplyOpen",
        || {
            let mut st = make_demo_tui_state(None);
            st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
                raw: String::new(),
                parsed: Some(ReplySet {
                    target_text: "Shall we confirm Thursday?".to_string(),
                    target_gloss: None,
                    replies: vec![
                        ReplyPair {
                            text: "Sounds good.".to_string(),
                            gloss: Some("Good.".to_string()),
                        },
                        ReplyPair {
                            text: "Let me check.".to_string(),
                            gloss: Some("Check.".to_string()),
                        },
                    ],
                }),
                usage: Usage::default(),
            })));
            st
        },
        t0,
    );

    // 4. Live (reply generating)
    assert_all_tui_hint_buttons_match_keys(
        "Live ReplyGenerating",
        || {
            let mut st = make_demo_tui_state(None);
            st.apply_update(UiUpdate::Reply(ReplyState::Generating {
                text: String::new(),
            }));
            st
        },
        t0,
    );

    // 5. Sessions (overview)
    assert_all_tui_hint_buttons_match_keys(
        "Sessions Overview",
        || {
            let mut st = make_demo_tui_state(Some(&dir));
            st.set_active_tab(ActiveTab::Sessions);
            st
        },
        t0,
    );

    // 6. Sessions (inline rename)
    assert_all_tui_hint_buttons_match_keys(
        "Sessions Rename",
        || {
            let mut st = make_demo_tui_state(Some(&dir));
            st.set_active_tab(ActiveTab::Sessions);
            let _ = st.handle_key(press(KeyCode::F(6)), t0);
            assert!(st.rename_buffer().is_some());
            st
        },
        t0,
    );

    // 7. Sessions (file explorer)
    assert_all_tui_hint_buttons_match_keys(
        "Sessions Explorer",
        || {
            let mut st = make_demo_tui_state(Some(&dir));
            st.set_active_tab(ActiveTab::Sessions);
            let _ = st.handle_key(press(KeyCode::F(7)), t0);
            assert!(st.is_explorer_open());
            st
        },
        t0,
    );

    // 8. Playback
    assert_all_tui_hint_buttons_match_keys(
        "Playback",
        || {
            let mut st = make_demo_tui_state(None);
            let mut sess = FakeSessionBackend::new_demo();
            let updates = sess.handle(SessionCommand::OpenSession(SessionId(
                "20261125-143000".to_string(),
            )));
            let _ = st.apply_session_updates(updates);
            assert_eq!(st.active_tab(), ActiveTab::Player);
            st
        },
        t0,
    );

    // 9. Settings (popup overview)
    assert_all_tui_hint_buttons_match_keys(
        "Settings Overview",
        || {
            let mut st = make_demo_tui_state(None);
            st.open_settings();
            st
        },
        t0,
    );

    let _ = fs::remove_dir_all(&dir);
}

fn assert_all_onboarding_hint_buttons_match_keys<F>(label: &str, make_state: F, t0: Instant)
where
    F: Fn() -> OnboardingState,
{
    for (w, h) in [(80u16, 24u16), (120u16, 30u16)] {
        let mut probe = make_state();
        let _ = render_onboarding_to_buffer(&mut probe, w, h);
        let key_entries: Vec<(Rect, HitTarget)> = probe
            .hit_map()
            .entries()
            .iter()
            .copied()
            .filter(|(_, t)| matches!(t, HitTarget::Key(_) | HitTarget::KeyWith(_, _)))
            .collect();
        assert!(
            !key_entries.is_empty(),
            "{label} ({w}x{h}) should register at least one onboarding hint button"
        );

        for (rect, target) in key_entries {
            let (code, mods) = match target {
                HitTarget::Key(c) => (c, KeyModifiers::NONE),
                HitTarget::KeyWith(c, m) => (c, m),
                _ => unreachable!(),
            };
            let mut s_mouse = make_state();
            let mut s_key = make_state();
            let _ = render_onboarding_to_buffer(&mut s_mouse, w, h);
            let _ = render_onboarding_to_buffer(&mut s_key, w, h);

            let click_x = rect.x + rect.width / 2;
            let click_y = rect.y;
            let res_mouse = click_onboarding(&mut s_mouse, click_x, click_y, t0);
            let res_key = s_key.handle_key(KeyEvent::new(code, mods), t0);
            assert_eq!(
                res_mouse, res_key,
                "{label} ({w}x{h}) onboarding target {target:?} mouse != key"
            );
            assert_eq!(
                s_mouse.step(),
                s_key.step(),
                "{label} ({w}x{h}) onboarding target {target:?} step mismatch"
            );
        }
    }
}

#[test]
fn ut2_onboarding_hint_bar_buttons_match_keyboard_at_80x24_and_120x30() {
    let t0 = Instant::now();

    assert_all_onboarding_hint_buttons_match_keys(
        "Onboarding Missing",
        || OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Dark, t0),
        t0,
    );
    assert_all_onboarding_hint_buttons_match_keys(
        "Onboarding Consent Waiting",
        || {
            OnboardingState::new(
                LiveCaptionsAvailability::NeedsConsent,
                false,
                Theme::Dark,
                t0,
            )
        },
        t0,
    );
    assert_all_onboarding_hint_buttons_match_keys(
        "Onboarding Consent Closed",
        || {
            let mut st = OnboardingState::new(
                LiveCaptionsAvailability::NeedsConsent,
                false,
                Theme::Dark,
                t0,
            );
            let _ = st.on_consent_progress(ConsentProgress::Closed, t0);
            st
        },
        t0,
    );
    assert_all_onboarding_hint_buttons_match_keys(
        "Onboarding ApiKey",
        || OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Dark, t0),
        t0,
    );
    assert_all_onboarding_hint_buttons_match_keys(
        "Onboarding ModelSelect",
        || {
            let mut st =
                OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Dark, t0);
            let _ = st.apply_settings_update(
                &SettingsUpdate::Models {
                    provider: rtt_core::Provider::OpenAi,
                    last4: "f2a9".to_string(),
                    pending: true,
                    chat: vec![
                        ModelInfo {
                            id: "model-alpha".to_string(),
                            kind: ModelKind::Chat,
                            price: None,
                            suggested: true,
                        },
                        ModelInfo {
                            id: "model-beta".to_string(),
                            kind: ModelKind::Chat,
                            price: None,
                            suggested: false,
                        },
                    ],
                    speech: Vec::new(),
                },
                t0,
            );
            assert!(matches!(st.step(), OnboardingStep::ModelSelect(_)));
            st
        },
        t0,
    );
}

// ============================================================================
// UT-3: Tab click, M-8 modal guard, mouse: false, M-9, M-12, old tui.json
// ============================================================================

#[test]
fn ut3_tab_clicks_cleanup_and_modal_blocking() {
    let t0 = Instant::now();
    let mut st = make_demo_tui_state(None);
    st.set_player_open(true);

    // Click tabs via coordinates found with find_text (never hardcoded).
    let buf = render_to_buffer(&mut st, 80, 24);
    let (sx, sy) = find_text(&buf, "Sessions").expect("Sessions tab");
    assert_eq!(click(&mut st, sx, sy, t0), (true, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Sessions);

    // Arm pending_trash via Delete once, then click top-border Settings -> opens popup & clears pending_trash.
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    assert!(st.pending_trash_id().is_some());
    let buf2 = render_to_buffer(&mut st, 80, 24);
    let (set_x, set_y) = find_text(&buf2, "Settings").expect("Settings button");
    assert_eq!(click(&mut st, set_x, set_y, t0), (true, TuiAction::None));
    assert!(st.is_settings_open());
    assert!(st.pending_trash_id().is_none());
    // Close Settings popup with Esc to resume tab switching.
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert!(!st.is_settings_open());

    // Click Playback tab -> switches to Player.
    let buf3 = render_to_buffer(&mut st, 80, 24);
    let (px, py) = find_text(&buf3, "Playback").expect("Playback tab");
    assert_eq!(click(&mut st, px, py, t0), (true, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Player);

    // Click Live tab -> switches to Live.
    let buf4 = render_to_buffer(&mut st, 80, 24);
    let (lx, ly) = find_text(&buf4, "Live").expect("Live tab");
    assert_eq!(click(&mut st, lx, ly, t0), (true, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Live);

    // Clicking the already-active tab returns (false, None).
    assert_eq!(click(&mut st, lx, ly, t0), (false, TuiAction::None));

    // M-8: F10 language panel blocks Settings button click.
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    assert!(st.is_lang_panel_open());
    let buf_lang = render_to_buffer(&mut st, 80, 24);
    let (set_x2, set_y2) = find_text(&buf_lang, "Settings").expect("Settings button");
    assert_eq!(click(&mut st, set_x2, set_y2, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Live);
    assert!(!st.is_settings_open());
    assert!(st.is_lang_panel_open());
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // M-8: Inline rename modal blocks tab clicks.
    st.select_tab(ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());
    let buf_ren = render_to_buffer(&mut st, 80, 24);
    let (lx2, ly2) = find_text(&buf_ren, "Live").expect("Live tab");
    assert_eq!(click(&mut st, lx2, ly2, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    assert!(st.rename_buffer().is_some());
    // Clicking the rename hint bar's Esc Cancel still works!
    let (esc_x, esc_y) = find_text(&buf_ren, "Esc Cancel").expect("Esc Cancel button");
    assert_eq!(click(&mut st, esc_x, esc_y, t0), (true, TuiAction::None));
    assert!(st.rename_buffer().is_none());

    // M-8: Settings popup KeyInput intercepts clicks outside (closes popup without switching tabs).
    st.open_settings();
    st.settings_tab_mut().selected_row = rtt_tui::SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::KeyInput(_)
    ));
    let buf_sub = render_to_buffer(&mut st, 80, 24);
    let (lx3, ly3) = find_text(&buf_sub, "Live").expect("Live tab behind popup");
    assert_eq!(click(&mut st, lx3, ly3, t0), (true, TuiAction::None));
    assert!(!st.is_settings_open());
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
}

#[test]
fn ut3_mouse_disabled_and_m9_key_input_capture_flags() {
    let t0 = Instant::now();

    // TuiState with mouse disabled (M-10).
    let mut st = make_demo_tui_state(None);
    st.set_mouse_enabled(false);
    assert!(!st.wants_mouse_capture());
    let buf = render_to_buffer(&mut st, 80, 24);
    assert!(
        st.hit_map().is_empty(),
        "hit_map must stay empty when mouse=false"
    );
    let (sx, sy) = find_text(&buf, "Settings").expect("Settings button text");
    assert_eq!(click(&mut st, sx, sy, t0), (false, TuiAction::None));
    assert!(!st.is_settings_open());
    assert_eq!(st.active_tab(), ActiveTab::Live);

    // M-9 on TuiState: wants_mouse_capture is false only in Settings KeyInput sub-view.
    st.set_mouse_enabled(true);
    assert!(st.wants_mouse_capture());
    st.open_settings();
    assert!(st.wants_mouse_capture());
    st.settings_tab_mut().selected_row = rtt_tui::SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0); // open KeyInput
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::KeyInput(_)
    ));
    assert!(!st.wants_mouse_capture());
    let _ = st.handle_key(press(KeyCode::Esc), t0); // back to Overview
    assert!(st.wants_mouse_capture());

    // M-9 & M-10 on OnboardingState.
    let mut ob_missing =
        OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Dark, t0);
    assert!(ob_missing.wants_mouse_capture());
    ob_missing.set_mouse_enabled(false);
    assert!(!ob_missing.wants_mouse_capture());
    let ob_buf = render_onboarding_to_buffer(&mut ob_missing, 80, 24);
    assert!(ob_missing.hit_map().is_empty());
    let (ex, ey) = find_text(&ob_buf, "Enter").expect("Enter hint");
    assert_eq!(
        click_onboarding(&mut ob_missing, ex, ey, t0),
        (false, rtt_tui::OnboardingAction::None)
    );

    let ob_consent = OnboardingState::new(
        LiveCaptionsAvailability::NeedsConsent,
        false,
        Theme::Dark,
        t0,
    );
    assert!(ob_consent.wants_mouse_capture());

    let mut ob_key = OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Dark, t0);
    assert!(matches!(ob_key.step(), OnboardingStep::ApiKey(_)));
    assert!(!ob_key.wants_mouse_capture());

    // Advance ApiKey -> ModelSelect -> wants_mouse_capture becomes true again.
    let _ = ob_key.apply_settings_update(
        &SettingsUpdate::Models {
            provider: rtt_core::Provider::OpenAi,
            last4: "f2a9".to_string(),
            pending: true,
            chat: vec![ModelInfo {
                id: "model-alpha".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: true,
            }],
            speech: Vec::new(),
        },
        t0,
    );
    assert!(matches!(ob_key.step(), OnboardingStep::ModelSelect(_)));
    assert!(ob_key.wants_mouse_capture());

    // Done step -> false.
    let ob_done = OnboardingState::new(LiveCaptionsAvailability::Ready, true, Theme::Dark, t0);
    assert!(!ob_done.wants_mouse_capture());
}

#[derive(Clone, Default)]
struct FakeTerminalOps {
    enters: Arc<AtomicUsize>,
    leaves: Arc<AtomicUsize>,
    mouse_enables: Arc<AtomicUsize>,
    mouse_disables: Arc<AtomicUsize>,
}

impl TerminalOps for FakeTerminalOps {
    fn enter(&mut self) -> io::Result<()> {
        self.enters.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn leave(&mut self) -> io::Result<()> {
        self.leaves.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn set_mouse_capture(&mut self, enabled: bool) -> io::Result<()> {
        if enabled {
            self.mouse_enables.fetch_add(1, Ordering::AcqRel);
        } else {
            self.mouse_disables.fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }
}

#[test]
fn ut3_m12_terminal_guard_disables_mouse_capture_on_exit_and_panic() {
    // 1. Enter does not enable mouse capture; toggling is deduplicated; drop always disables.
    let ops = FakeTerminalOps::default();
    {
        let mut guard = TerminalGuard::enter(ops.clone()).expect("enter");
        assert_eq!(ops.enters.load(Ordering::Acquire), 1);
        assert_eq!(ops.mouse_enables.load(Ordering::Acquire), 0);
        assert_eq!(ops.mouse_disables.load(Ordering::Acquire), 0);

        guard.set_mouse_capture(true).expect("enable");
        guard.set_mouse_capture(true).expect("idempotent enable");
        assert_eq!(ops.mouse_enables.load(Ordering::Acquire), 1);

        guard.set_mouse_capture(false).expect("disable");
        guard.set_mouse_capture(false).expect("idempotent disable");
        assert_eq!(ops.mouse_disables.load(Ordering::Acquire), 1);
    }
    // Drop sends DisableMouseCapture + leave.
    assert_eq!(ops.mouse_disables.load(Ordering::Acquire), 2);
    assert_eq!(ops.leaves.load(Ordering::Acquire), 1);

    // 2. Even if mouse capture was never enabled, drop still sends DisableMouseCapture (M-12).
    let ops_never = FakeTerminalOps::default();
    {
        let _guard = TerminalGuard::enter(ops_never.clone()).expect("enter");
    }
    assert_eq!(ops_never.mouse_enables.load(Ordering::Acquire), 0);
    assert_eq!(ops_never.mouse_disables.load(Ordering::Acquire), 1);
    assert_eq!(ops_never.leaves.load(Ordering::Acquire), 1);

    // 3. Panic unwind via Drop disables mouse capture and leaves.
    let ops_panic = FakeTerminalOps::default();
    let res = panic::catch_unwind(panic::AssertUnwindSafe(|| {
        let mut guard = TerminalGuard::enter(ops_panic.clone()).expect("enter");
        guard.set_mouse_capture(true).expect("enable");
        panic!("simulated ui panic");
    }));
    assert!(res.is_err());
    assert_eq!(ops_panic.mouse_disables.load(Ordering::Acquire), 1);
    assert_eq!(ops_panic.leaves.load(Ordering::Acquire), 1);

    // 4. Panic hook dispatch restores once and disables mouse capture via restore callback.
    let ops_hook = FakeTerminalOps::default();
    let mut guard = TerminalGuard::enter(ops_hook.clone()).expect("enter");
    guard.set_mouse_capture(true).expect("enable");
    let restored = guard.restored_flag();
    let tid = thread::current().id();
    let action = dispatch_panic_hook(
        tid,
        tid,
        &restored,
        || {
            ops_hook.mouse_disables.fetch_add(1, Ordering::AcqRel);
            ops_hook.leaves.fetch_add(1, Ordering::AcqRel);
        },
        || {},
        || {},
    );
    assert_eq!(action, PanicHookAction::RestoreAndForward);
    drop(guard);
    assert_eq!(ops_hook.mouse_disables.load(Ordering::Acquire), 1);
    assert_eq!(ops_hook.leaves.load(Ordering::Acquire), 1);
}

#[test]
fn ut3_legacy_tui_json_defaults_mouse_and_notes_pane_to_true() {
    // Legacy tui.json lacking `mouse` and `notes_pane` keys.
    let legacy = parse_tui_config_str(
        r#"{
            "record_source": "system-output",
            "record_channels": 1,
            "caption_latency_ms": 1500,
            "default_mode": "translate"
        }"#,
    );
    assert!(legacy.notices.is_empty());
    assert!(legacy.config.mouse);
    assert!(legacy.config.notes_pane);

    // Serde direct deserialize without the two fields also defaults both to true.
    let serde_cfg: TuiConfig = serde_json::from_str("{}").expect("serde default");
    assert!(serde_cfg.mouse);
    assert!(serde_cfg.notes_pane);

    // Explicit false values parse cleanly with 0 notices.
    let disabled = parse_tui_config_str(r#"{"mouse": false, "notes_pane": false}"#);
    assert!(disabled.notices.is_empty());
    assert!(!disabled.config.mouse);
    assert!(!disabled.config.notes_pane);

    // Invalid types fall back to true with per-field notices.
    let bad = parse_tui_config_str(r#"{"mouse": "no", "notes_pane": 0}"#);
    assert_eq!(bad.notices.len(), 2);
    assert!(bad.config.mouse);
    assert!(bad.config.notes_pane);

    // Save + reload roundtrip preserves false values.
    let dir = temp_dir("tui_json");
    save_tui_config(&dir, &disabled.config).expect("save tui.json");
    let loaded = load_tui_config(&dir);
    assert!(loaded.notices.is_empty());
    assert!(!loaded.config.mouse);
    assert!(!loaded.config.notes_pane);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ut3_f8_switches_to_live_and_temporary_notes_pane_renders_in_live() {
    let t0 = Instant::now();
    let mut st = make_demo_tui_state(None);
    st.apply_update(UiUpdate::Notes(rtt_core::NotesView {
        id: Some(rtt_core::NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 12,
        keynotes: vec![rtt_core::Keynote {
            at: Timestamp::from_millis(1_795_703_520_000),
            text: "Synthetic milestone checkpoint agreed.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: rtt_core::SummaryState::Idle,
        ..rtt_core::NotesView::default()
    }));
    st.apply_update(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(1_795_703_520_000),
        source: "Hello team, let us review the schedule.".to_string(),
        translation: Some("Team schedule review.".to_string()),
        state: EntryState::Done,
        speaker: Some(Speaker::Them),
        lang: None,
        speaker_label: None,
    }));

    st.set_active_tab(ActiveTab::Sessions);
    let (changed, action) = st.handle_key(press(KeyCode::F(8)), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(rtt_core::UiCommand::RequestSummary)
    );
    assert_eq!(st.active_tab(), ActiveTab::Live);

    let buf = render_to_buffer(&mut st, 80, 24);
    assert!(find_text(&buf, "Notes").is_some());
    assert!(find_text(&buf, "Synthetic milestone checkpoint agreed.").is_some());
    assert!(find_text(&buf, "Team schedule review.").is_some());
}
