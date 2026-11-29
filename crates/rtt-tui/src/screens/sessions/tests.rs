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
