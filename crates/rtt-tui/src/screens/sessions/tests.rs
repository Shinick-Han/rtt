#[cfg(test)]
use std::time::{Duration, Instant};

use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;
use rtt_core::{SentenceId, UiCommand};
use rtt_session_core::SessionCommand;
use time::UtcOffset;

use crate::state::tests::{buffer_to_text, press, render_to_buffer};
use crate::state::{ActiveTab, TuiAction, TuiState, TRASH_CONFIRM_DURATION};
use crate::theme::Theme;

#[test]
fn u6_global_and_sessions_keys_emit_commands_rename_and_two_step_trash() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::SessionBackend;

    let backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::new(UtcOffset::UTC);
    assert!(st.apply_session_updates(backend.snapshot()));
    assert_eq!(st.sessions().len(), 3);

    let t0 = Instant::now();

    // Global F2 / F3 / F4 emit SessionCommands regardless of active tab
    assert_eq!(
        st.handle_key(press(KeyCode::F(2)), t0),
        (false, TuiAction::Session(SessionCommand::ToggleRecording))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::F(3)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMode))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::F(4)), t0),
        (
            true,
            TuiAction::CommandAndSession(
                UiCommand::ClearLive {
                    keep_from: SentenceId(0)
                },
                SessionCommand::NewSession
            )
        )
    );

    // Switch to Sessions tab and test navigation: Down / End / Home / Up
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    assert_eq!(st.session_selected(), 0);
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 1);
    assert_eq!(
        st.handle_key(press(KeyCode::End), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 2);
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 0);

    // F5 -> ContinueSession on selected session
    let first_id = st.sessions()[0].id.clone();
    assert_eq!(
        st.handle_key(press(KeyCode::F(5)), t0),
        (
            false,
            TuiAction::Session(SessionCommand::ContinueSession(first_id.clone()))
        )
    );

    // F6 -> Inline rename: typing 'q' does NOT quit; Backspace edits; Enter emits Rename
    assert_eq!(
        st.handle_key(press(KeyCode::F(6)), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.rename_buffer(), Some("Weekly product meeting"));
    // Clear existing text with Backspace then type new name containing 'q'
    for _ in 0..22 {
        let _ = st.handle_key(press(KeyCode::Backspace), t0);
    }
    assert_eq!(st.rename_buffer(), Some(""));
    for ch in ['q', 'A', '회', '의'] {
        assert_eq!(
            st.handle_key(press(KeyCode::Char(ch)), t0),
            (true, TuiAction::None)
        );
    }
    assert_eq!(st.rename_buffer(), Some("qA회의"));
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::Rename {
                id: first_id.clone(),
                name: "qA회의".to_string(),
            })
        )
    );
    assert_eq!(st.rename_buffer(), None);

    // F6 + Esc cancels rename without emitting command
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.rename_buffer(), None);

    // Delete two-step confirmation: 1st Delete arms pending_trash, 3s tick expires it
    assert_eq!(
        st.handle_key(press(KeyCode::Delete), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.pending_trash_id(), Some(&first_id));
    assert!(st.next_timer_deadline().is_some());
    assert!(!st.tick(t0 + Duration::from_secs(2)));
    assert!(st.tick(t0 + TRASH_CONFIRM_DURATION));
    assert_eq!(st.pending_trash_id(), None);

    // Delete twice within 3s on same row -> emits Trash(id)
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Delete), t0 + Duration::from_millis(500)),
        (
            true,
            TuiAction::Session(SessionCommand::Trash(first_id.clone()))
        )
    );
    assert_eq!(st.pending_trash_id(), None);

    // Enter on selected session -> emits OpenSession(id)
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            false,
            TuiAction::Session(SessionCommand::OpenSession(first_id))
        )
    );
}

#[test]
fn u7_sessions_screen_renders_path_empty_state_rows_recording_dot_and_selected_bg() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::{SessionBackend, SessionCommand};

    // 1. Empty state shows the exact U-7 message and middle-truncated path.
    let mut empty_st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    empty_st.set_sessions_dir_display(
        "C:\\Users\\very_long_username_for_test\\Documents\\RTT\\SessionsFolder",
    );
    empty_st.set_active_tab(ActiveTab::Sessions);
    let empty_buf = render_to_buffer(&mut empty_st, 50, 12);
    let empty_text = buffer_to_text(&empty_buf);
    assert!(
        empty_text.contains("No sessions · F2 Record · F7 Open file"),
        "missing empty message:\n{empty_text}"
    );
    assert!(
        empty_text.contains('…'),
        "expected middle-truncated path:\n{empty_text}"
    );

    // 2. Populated state from FakeSessionBackend across all 3 themes.
    for (theme, sel_bg) in [
        (Theme::Dark, Some(Color::Rgb(0x37, 0x37, 0x3d))),
        (Theme::Light, Some(Color::Rgb(0xe4, 0xe4, 0xe4))),
        (Theme::Plain, None),
    ] {
        let mut backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
        st.set_sessions_dir_display("C:\\Users\\demo\\Documents\\RTT");
        let _ = st.apply_session_updates(backend.snapshot());
        // Start recording so first row gets `●` indicator.
        let _ = st.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));
        st.set_active_tab(ActiveTab::Sessions);

        let buf = render_to_buffer(&mut st, 90, 16);
        let text = buffer_to_text(&buf);
        assert!(
            text.contains("C:\\Users\\demo\\Documents\\RTT"),
            "screen:\n{text}"
        );
        assert!(text.contains("● "), "expected recording dot:\n{text}");
        assert!(text.contains("Weekly product meeting"), "screen:\n{text}");
        assert!(text.contains("5 lines"), "screen:\n{text}");
        assert!(
            text.contains("podcast-clip.mp3 (external)"),
            "screen:\n{text}"
        );
        assert!(text.contains("Missing audio"), "screen:\n{text}");
        assert!(
            text.contains("Enter Open · F5 Resume · F6 Rename · Del Delete · F7 File"),
            "expected Sessions key hints:\n{text}"
        );

        // Only the selected row may carry a background color (U-5).
        let mut sel_bg_rows: Vec<u16> = Vec::new();
        for y in 0..buf.area.height {
            let mut row_has_bg = false;
            for x in 0..buf.area.width {
                let bg = buf[(x, y)].style().bg;
                if let Some(expected_bg) = sel_bg {
                    assert!(
                        bg.is_none() || bg == Some(Color::Reset) || bg == Some(expected_bg),
                        "unexpected bg {bg:?} in theme {theme:?} at ({x},{y})"
                    );
                    if bg == Some(expected_bg) {
                        row_has_bg = true;
                    }
                } else {
                    assert!(
                        bg.is_none() || bg == Some(Color::Reset),
                        "plain theme must not use bg color, got {bg:?}"
                    );
                }
            }
            if row_has_bg {
                sel_bg_rows.push(y);
            }
        }
        if sel_bg.is_some() {
            assert_eq!(
                sel_bg_rows.len(),
                1,
                "exactly one selected row must have bg"
            );
        }
    }
}

#[test]
fn s3b_sessions_and_player_never_panic_across_five_sizes_and_three_themes() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

    let sizes = [(120, 40), (80, 24), (60, 16), (40, 10), (39, 9)];
    for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
        let mut backend = FakeSessionBackend::new_demo();
        let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
        st.set_sessions_dir_display("C:\\Users\\demo\\Documents\\RTT");
        let _ = st.apply_session_updates(backend.snapshot());
        st.set_active_tab(ActiveTab::Sessions);

        for (w, h) in sizes {
            let _ = render_to_buffer(&mut st, w, h);
        }

        let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
            "20261125-143000".to_string(),
        ))));
        for (w, h) in sizes {
            let _ = render_to_buffer(&mut st, w, h);
        }
    }
}

fn row_text(buf: &ratatui::buffer::Buffer, y: u16) -> String {
    let mut row = String::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = crate::wrap::display_width(sym).max(1) as u16;
        row.push_str(sym);
        x = x.saturating_add(w);
    }
    row
}

fn render_hints_only(
    width: u16,
    hint_state: &crate::chrome::hints::BorderHintState,
) -> (ratatui::buffer::Buffer, crate::hit::HitMap) {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use throbber_widgets_tui::ThrobberState;

    let area = Rect::new(0, 0, width, 1);
    let mut buf = Buffer::empty(area);
    let mut hit_map = crate::hit::HitMap::default();
    let mut throbber = ThrobberState::default();
    let mut ctx = crate::chrome::ctx::RenderCtx {
        theme: Theme::Dark,
        hit_map: &mut hit_map,
        throbber: &mut throbber,
        now: Instant::now(),
    };
    crate::chrome::hints::render_bottom_border_hints(area, hint_state, &mut ctx, &mut buf);
    (buf, hit_map)
}

#[test]
fn sessions_rename_explorer_hints_pin_all_candidates_and_click_targets() {
    use crate::chrome::hints::BorderHintState;
    use crate::fake_backend::FakeSessionBackend;
    use crate::hit::HitTarget;
    use crate::keymap::KeyContext;
    use crate::state::DisplayMode;
    use rtt_session_core::SessionBackend;

    let backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates(backend.snapshot());
    st.set_active_tab(ActiveTab::Sessions);

    // 1. Sessions: wide (w=80), medium (w=52), and narrow (w=30).
    let buf_wide = render_to_buffer(&mut st, 80, 12);
    assert_eq!(
        row_text(&buf_wide, 10),
        "╰────────────────── Enter Open · F5 Resume · F6 Rename · Del Delete · F7 File ─╯"
    );
    let hits_wide: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 10)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_wide,
        vec![
            HitTarget::Key(KeyCode::Enter),
            HitTarget::Key(KeyCode::F(5)),
            HitTarget::Key(KeyCode::F(6)),
            HitTarget::Key(KeyCode::Delete),
            HitTarget::Key(KeyCode::F(7)),
        ]
    );

    let buf_med = render_to_buffer(&mut st, 52, 12);
    assert_eq!(
        row_text(&buf_med, 10),
        "╰─────────────── Enter Open · F5 Resume · F7 File ─╯"
    );

    let (buf_narrow, hm_narrow) = render_hints_only(
        30,
        &BorderHintState {
            context: KeyContext::Sessions,
            active_tab: ActiveTab::Sessions,
            display_mode: DisplayMode::Translate,
            lang_panel_open: false,
            reply_open: false,
            reply_generating: false,
            rename_active: false,
            explorer_open: false,
            settings_subview_open: false,
        },
    );
    assert_eq!(row_text(&buf_narrow, 0), "╰────────── Enter · F7 File ─╯");
    let hits_narrow: Vec<HitTarget> = hm_narrow.entries().iter().map(|(_, t)| *t).collect();
    assert_eq!(
        hits_narrow,
        vec![
            HitTarget::Key(KeyCode::Enter),
            HitTarget::Key(KeyCode::F(7))
        ]
    );

    // 2. SessionsRename: wide (w=60) and narrow (w=24).
    let t0 = Instant::now();
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());

    let buf_ren = render_to_buffer(&mut st, 60, 12);
    assert_eq!(
        row_text(&buf_ren, 10),
        "╰───────────────────────────── Enter Confirm · Esc Cancel ─╯"
    );
    let hits_ren: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 10)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_ren,
        vec![HitTarget::Key(KeyCode::Enter), HitTarget::Key(KeyCode::Esc)]
    );

    let (buf_ren_narrow, hm_ren_narrow) = render_hints_only(
        24,
        &BorderHintState {
            context: KeyContext::SessionsRename,
            active_tab: ActiveTab::Sessions,
            display_mode: DisplayMode::Translate,
            lang_panel_open: false,
            reply_open: false,
            reply_generating: false,
            rename_active: true,
            explorer_open: false,
            settings_subview_open: false,
        },
    );
    assert_eq!(row_text(&buf_ren_narrow, 0), "╰──────── Enter · Esc ─╯");
    let hits_ren_narrow: Vec<HitTarget> = hm_ren_narrow.entries().iter().map(|(_, t)| *t).collect();
    assert_eq!(
        hits_ren_narrow,
        vec![HitTarget::Key(KeyCode::Enter), HitTarget::Key(KeyCode::Esc)]
    );

    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // 3. Explorer: wide (w=60), medium (w=40), and narrow (w=24).
    let _ = st.handle_key(press(KeyCode::F(7)), t0);
    assert!(st.is_explorer_open());

    let buf_exp_wide = render_to_buffer(&mut st, 60, 12);
    assert_eq!(
        row_text(&buf_exp_wide, 10),
        "╰────────────── Enter Open · ← Up · F8 Drives · Esc Close ─╯"
    );
    let hits_exp_wide: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 10)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_exp_wide,
        vec![
            HitTarget::Key(KeyCode::Enter),
            HitTarget::Key(KeyCode::Left),
            HitTarget::Key(KeyCode::F(8)),
            HitTarget::Key(KeyCode::Esc),
        ]
    );

    let buf_exp_med = render_to_buffer(&mut st, 40, 12);
    assert_eq!(
        row_text(&buf_exp_med, 10),
        "╰─────── Enter Open · F8 Drives · Esc ─╯"
    );
    let hits_exp_med: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 10)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_exp_med,
        vec![
            HitTarget::Key(KeyCode::Enter),
            HitTarget::Key(KeyCode::F(8)),
            HitTarget::Key(KeyCode::Esc),
        ]
    );

    let (buf_exp_narrow, hm_exp_narrow) = render_hints_only(
        24,
        &BorderHintState {
            context: KeyContext::Explorer,
            active_tab: ActiveTab::Sessions,
            display_mode: DisplayMode::Translate,
            lang_panel_open: false,
            reply_open: false,
            reply_generating: false,
            rename_active: false,
            explorer_open: true,
            settings_subview_open: false,
        },
    );
    assert_eq!(row_text(&buf_exp_narrow, 0), "╰──────── Enter · Esc ─╯");
    let hits_exp_narrow: Vec<HitTarget> = hm_exp_narrow.entries().iter().map(|(_, t)| *t).collect();
    assert_eq!(
        hits_exp_narrow,
        vec![HitTarget::Key(KeyCode::Enter), HitTarget::Key(KeyCode::Esc)]
    );
}

#[test]
fn sessions_rename_explorer_keymap_invariants_hold() {
    use crate::hit::HitTarget;
    use crate::keymap::{self, HintItem, KeyContext};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    for ctx in [
        KeyContext::Sessions,
        KeyContext::SessionsRename,
        KeyContext::Explorer,
    ] {
        let table = keymap::bindings(ctx);
        assert!(!table.is_empty(), "{ctx:?} binding table must not be empty");

        // I-2: no duplicate KeyMatch within a context.
        let mut seen = Vec::new();
        for b in table {
            for &km in b.keys {
                assert!(
                    !seen.contains(&km),
                    "duplicate KeyMatch {km:?} in {ctx:?} ({:?})",
                    b.id
                );
                seen.push(km);
            }
        }

        // I-1 & I-3: every hint item resolves to a binding in ctx and clickable targets round-trip.
        let candidates = keymap::hint_candidates(ctx, 80);
        assert!(
            !candidates.is_empty(),
            "{ctx:?} hint candidates must not be empty"
        );
        for candidate in candidates {
            for &item in *candidate {
                let id = match item {
                    HintItem::Full(id) | HintItem::KeyOnly(id) => id,
                    HintItem::Sep | HintItem::Text(_) => continue,
                };
                let b = keymap::find_binding(ctx, id)
                    .unwrap_or_else(|| panic!("missing binding {id:?} in {ctx:?}"));
                if let Some(target) = b.click_target() {
                    let ev = match target {
                        HitTarget::Key(code) => KeyEvent::new(code, KeyModifiers::NONE),
                        HitTarget::KeyWith(code, mods) => KeyEvent::new(code, mods),
                        other => panic!("unexpected hint click target {other:?}"),
                    };
                    let resolved = keymap::lookup(ctx, &ev)
                        .unwrap_or_else(|| panic!("click {ev:?} did not resolve in {ctx:?}"));
                    assert_eq!(resolved.id, b.id, "click mismatch in {ctx:?}");
                }
            }
        }
    }
}
