//! W4 langsync integration tests (`docs/tasks/W4-langsync.md` LS-1..LS-3):
//! - LS-1: `open_settings()` closes an open F10 language panel without applying it
//! - LS-2: `apply_languages_update` updates `original_*` and untouched `selected_*` on an open
//!   F10 panel while preserving user-picked values
//! - LS-3: all three regression scenarios.

use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use rtt_core::{CaptionLocale, Lang};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SessionCommand, SessionUpdate};
use rtt_tui::{display_width, render_tui, BoldCurrentRenderer, Theme, TuiAction, TuiState};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn render_buf(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    terminal.backend().buffer().clone()
}

fn buffer_text(buf: &Buffer) -> String {
    (0..buf.area.height)
        .map(|y| {
            let mut row = String::new();
            let mut x = 0u16;
            while x < buf.area.width {
                let sym = buf[(x, y)].symbol();
                let w = display_width(sym).max(1) as u16;
                row.push_str(sym);
                x = x.saturating_add(w);
            }
            row.trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn make_state() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![
            CaptionLocale::EnUs,
            CaptionLocale::KoKr,
            CaptionLocale::JaJp,
        ],
        target: Lang::Ko,
    }));
    st
}

#[test]
fn ls1_open_settings_closes_f10_panel_so_settings_target_change_is_not_reverted() {
    let t0 = Instant::now();
    let mut st = make_state();

    // 1. Open F10 language panel (holds Korean target).
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_lang_panel_open());

    // 2. Open Settings popup -> closes F10 panel without applying it.
    assert!(st.open_settings());
    assert!(st.is_settings_open());
    assert!(!st.is_lang_panel_open());

    // 3. Target changes from Settings (SessionUpdate::Languages arrives with Japanese).
    assert!(
        st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::KoKr,
                CaptionLocale::JaJp,
            ],
            target: Lang::Ja,
        }))
    );

    // 4. Close Settings popup (F1) -> F10 panel remains closed.
    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_settings_open());
    assert!(!st.is_lang_panel_open());

    // 5. Reopening F10 and pressing Enter emits no SetTarget(old Korean) command.
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.lang_panel().unwrap().selected_target, Lang::Ja);
    assert_eq!(st.lang_panel().unwrap().original_target, Lang::Ja);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());
}

#[test]
fn ls2_languages_update_while_f10_open_updates_untouched_values_and_enter_is_noop() {
    let t0 = Instant::now();
    let mut st = make_state();

    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_lang_panel_open());

    // Languages update arrives while panel is open and user has not changed anything.
    assert!(
        st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::KoKr,
                CaptionLocale::JaJp,
            ],
            target: Lang::Ja,
        }))
    );

    let panel = st.lang_panel().expect("panel still open");
    assert_eq!(panel.original_caption, Some(CaptionLocale::KoKr));
    assert_eq!(panel.selected_caption, Some(CaptionLocale::KoKr));
    assert_eq!(panel.original_target, Lang::Ja);
    assert_eq!(panel.selected_target, Lang::Ja);

    // Rendered F10 panel displays the new values.
    let buf = render_buf(&mut st, 80, 24);
    let txt = buffer_text(&buf);
    assert!(txt.contains("Korean"), "expected updated caption:\n{txt}");
    assert!(txt.contains("Japanese"), "expected updated target:\n{txt}");

    // Pressing Enter sends no command because selected == original.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());
}

#[test]
fn ls2_user_picked_values_in_f10_panel_survive_languages_update_and_apply_on_enter() {
    let t0 = Instant::now();
    let mut st = make_state();

    // Open F10 panel, move to Target row, pick Japanese (user-picked), leave Caption untouched.
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(st.lang_panel().unwrap().selected_target, Lang::Ja);

    // Languages update changes caption to KoKr and target to En.
    assert!(
        st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::KoKr,
                CaptionLocale::JaJp,
            ],
            target: Lang::En,
        }))
    );

    // Untouched caption follows new value (KoKr); user-picked target stays Ja with original En.
    let panel = st.lang_panel().expect("panel open");
    assert_eq!(panel.original_caption, Some(CaptionLocale::KoKr));
    assert_eq!(panel.selected_caption, Some(CaptionLocale::KoKr));
    assert_eq!(panel.original_target, Lang::En);
    assert_eq!(panel.selected_target, Lang::Ja);

    // Enter emits only SetTarget(Ja), not a stale SetCaptionLocale.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
        )
    );

    // Also verify user-picked caption survives target/caption update while untouched target follows.
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    // Caption row is selected by default; cycle from KoKr -> JaJp.
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(
        st.lang_panel().unwrap().selected_caption,
        Some(CaptionLocale::JaJp)
    );
    assert!(
        st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::KoKr,
                CaptionLocale::JaJp,
            ],
            target: Lang::Ko,
        }))
    );
    let panel2 = st.lang_panel().expect("panel2 open");
    assert_eq!(panel2.original_caption, Some(CaptionLocale::EnUs));
    assert_eq!(panel2.selected_caption, Some(CaptionLocale::JaJp));
    assert_eq!(panel2.original_target, Lang::Ko);
    assert_eq!(panel2.selected_target, Lang::Ko);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::JaJp))
        )
    );
}
