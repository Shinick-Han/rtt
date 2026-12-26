//! W2 langfix TUI integration tests (`docs/langfix-plan.md` LF-T7..LF-T10):
//! - LF-T7: F10 panel honest status suffixes, non-Set Enter reapply, suffix removal on move, and sync
//! - LF-T8: F1 Settings Overview honest status suffixes and non-Set dropdown confirm reapply
//! - LF-T9: Status bar NeedsRestart (`(restart)`, muted) and Failed (`(failed)`, danger)
//! - LF-T10: F1 Settings `Translate my speech` row, `←`/`→`, dropdown, state update, and backend round-trip

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use rtt_core::{CaptionLocale, Lang};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionBackend, SessionCommand, SessionUpdate,
};
use rtt_tui::test_support::{buffer_to_text, render_to_buffer};
use rtt_tui::{
    display_width, DisplayMode, FakeSessionBackend, NoopSessionBackend, SettingsDropdownState,
    SettingsRow, SettingsSubView, Theme, TuiAction, TuiState,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn find_substr_xy(buf: &ratatui::buffer::Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buf.area.height {
        let mut line = String::new();
        let mut xs = Vec::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            for _ in sym.bytes() {
                xs.push(x);
            }
            line.push_str(sym);
            x = x.saturating_add(w);
        }
        if let Some(byte_idx) = line.find(needle) {
            return Some((xs[byte_idx], y));
        }
    }
    None
}

fn state_with_caption(caption: CaptionLocaleState, installed: Vec<CaptionLocale>) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_language_status(LanguageStatus {
        caption,
        installed,
        target: Lang::En,
    });
    st
}

#[test]
fn lf_t7_f10_panel_status_display_non_set_enter_reapply_and_sync() {
    let t0 = Instant::now();
    let installed = vec![
        CaptionLocale::EnUs,
        CaptionLocale::KoKr,
        CaptionLocale::JaJp,
    ];
    let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);
    let danger_fg = Color::Rgb(0xf1, 0x4c, 0x4c);

    // 1. Unknown with installed packs -> "(not set)" (muted) and Enter emits SetCaptionLocale.
    let mut st_unk = state_with_caption(CaptionLocaleState::Unknown, installed.clone());
    assert_eq!(
        st_unk.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    let buf_unk = render_to_buffer(&mut st_unk, 80, 24);
    let txt_unk = buffer_to_text(&buf_unk);
    assert!(
        txt_unk.contains("English (US) (not set)"),
        "expected (not set):\n{txt_unk}"
    );
    let (ux, uy) = find_substr_xy(&buf_unk, "(not set)").expect("(not set) span");
    assert_eq!(buf_unk[(ux, uy)].fg, muted_fg);
    assert_eq!(
        st_unk.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::EnUs))
        )
    );

    // 1b. Unknown with no installed packs -> "-" with no suffix and Enter is no-op.
    let mut st_empty = state_with_caption(CaptionLocaleState::Unknown, Vec::new());
    let _ = st_empty.handle_key(press(KeyCode::F(10)), t0);
    let txt_empty = buffer_to_text(&render_to_buffer(&mut st_empty, 80, 24));
    assert!(
        txt_empty.contains("Caption language   -"),
        "expected '-' when empty:\n{txt_empty}"
    );
    assert!(!txt_empty.contains("(not set)"), "{txt_empty}");
    assert_eq!(
        st_empty.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );

    // 2. NeedsRestart -> "(restart Live Captions)" (muted), disappears on Right, Enter reapplies.
    let mut st_nr = state_with_caption(
        CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed.clone(),
    );
    let _ = st_nr.handle_key(press(KeyCode::F(10)), t0);
    let buf_nr = render_to_buffer(&mut st_nr, 80, 24);
    let txt_nr = buffer_to_text(&buf_nr);
    assert!(
        txt_nr.contains("Korean (restart Live Captions)"),
        "expected restart suffix:\n{txt_nr}"
    );
    let (nx, ny) = find_substr_xy(&buf_nr, "(restart Live Captions)").expect("restart span");
    assert_eq!(buf_nr[(nx, ny)].fg, muted_fg);
    // Moving to another language drops the suffix.
    let _ = st_nr.handle_key(press(KeyCode::Right), t0);
    let txt_nr_moved = buffer_to_text(&render_to_buffer(&mut st_nr, 80, 24));
    assert!(txt_nr_moved.contains("Japanese"), "{txt_nr_moved}");
    assert!(
        !txt_nr_moved.contains("(restart Live Captions)"),
        "moving away must drop suffix:\n{txt_nr_moved}"
    );
    // Moving back to Korean and pressing Enter reapplies Korean.
    let _ = st_nr.handle_key(press(KeyCode::Left), t0);
    assert_eq!(
        st_nr.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );

    // 3. Failed -> "(failed)" (danger), disappears on Right, Enter reapplies.
    let mut st_fl = state_with_caption(
        CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "timeout".to_string(),
        },
        installed.clone(),
    );
    let _ = st_fl.handle_key(press(KeyCode::F(10)), t0);
    let buf_fl = render_to_buffer(&mut st_fl, 80, 24);
    let txt_fl = buffer_to_text(&buf_fl);
    assert!(
        txt_fl.contains("Korean (failed)"),
        "expected failed suffix:\n{txt_fl}"
    );
    let (fx, fy) = find_substr_xy(&buf_fl, "(failed)").expect("failed span");
    assert_eq!(buf_fl[(fx, fy)].fg, danger_fg);
    let _ = st_fl.handle_key(press(KeyCode::Right), t0);
    let txt_fl_moved = buffer_to_text(&render_to_buffer(&mut st_fl, 80, 24));
    let cap_line = txt_fl_moved
        .lines()
        .find(|l| l.contains("Caption language"))
        .expect("Caption language row");
    assert!(cap_line.contains("Japanese"), "{cap_line}");
    assert!(
        !cap_line.contains("(failed)"),
        "moving away must drop suffix:\n{cap_line}"
    );
    let _ = st_fl.handle_key(press(KeyCode::Left), t0);
    assert_eq!(
        st_fl.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );

    // 4. Applying -> "Korean…" and Enter on same locale is no-op; moving drops ellipsis.
    let mut st_app = state_with_caption(
        CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        },
        installed.clone(),
    );
    let _ = st_app.handle_key(press(KeyCode::F(10)), t0);
    let txt_app = buffer_to_text(&render_to_buffer(&mut st_app, 80, 24));
    assert!(txt_app.contains("Korean…"), "{txt_app}");
    let _ = st_app.handle_key(press(KeyCode::Right), t0);
    let txt_app_moved = buffer_to_text(&render_to_buffer(&mut st_app, 80, 24));
    assert!(!txt_app_moved.contains("Japanese…"), "{txt_app_moved}");
    let _ = st_app.handle_key(press(KeyCode::Left), t0);
    assert_eq!(
        st_app.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );

    // 5. sync_lang_panel_with_languages still advances untouched selection from non-Set state.
    let mut st_sync = state_with_caption(
        CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "timeout".to_string(),
        },
        installed.clone(),
    );
    let _ = st_sync.handle_key(press(KeyCode::F(10)), t0);
    assert!(
        st_sync.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::JaJp),
            installed,
            target: Lang::En,
        }))
    );
    let panel = st_sync.lang_panel().expect("panel still open");
    assert_eq!(panel.selected_caption, Some(CaptionLocale::JaJp));
    assert_eq!(panel.original_caption, Some(CaptionLocale::JaJp));
}

#[test]
fn lf_t8_settings_overview_status_display_and_non_set_dropdown_reapply() {
    let t0 = Instant::now();
    let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
    let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);
    let danger_fg = Color::Rgb(0xf1, 0x4c, 0x4c);

    // 1. NeedsRestart overview display + dropdown Enter emits SetCaptionLocale.
    let mut st_nr = state_with_caption(
        CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed.clone(),
    );
    st_nr.open_settings();
    st_nr.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    let buf_nr = render_to_buffer(&mut st_nr, 80, 24);
    let txt_nr = buffer_to_text(&buf_nr);
    assert!(
        txt_nr.contains("Korean (restart Live Captions)"),
        "expected restart in Settings:\n{txt_nr}"
    );
    let (nx, ny) = find_substr_xy(&buf_nr, "(restart Live Captions)").expect("restart span");
    assert_eq!(buf_nr[(nx, ny)].fg, muted_fg);
    assert_eq!(
        st_nr.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st_nr.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    assert_eq!(
        st_nr.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );

    // 2. Failed overview display + dropdown Enter emits SetCaptionLocale.
    let mut st_fl = state_with_caption(
        CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "timeout".to_string(),
        },
        installed.clone(),
    );
    st_fl.open_settings();
    st_fl.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    let buf_fl = render_to_buffer(&mut st_fl, 80, 24);
    let txt_fl = buffer_to_text(&buf_fl);
    assert!(
        txt_fl.contains("Korean (failed)"),
        "expected failed in Settings:\n{txt_fl}"
    );
    let (fx, fy) = find_substr_xy(&buf_fl, "(failed)").expect("failed span");
    assert_eq!(buf_fl[(fx, fy)].fg, danger_fg);
    let _ = st_fl.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st_fl.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );

    // 3. Unknown overview shows "-" + dropdown Enter emits SetCaptionLocale(EnUs).
    let mut st_unk = state_with_caption(CaptionLocaleState::Unknown, installed.clone());
    st_unk.open_settings();
    st_unk.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    let txt_unk = buffer_to_text(&render_to_buffer(&mut st_unk, 80, 24));
    assert!(txt_unk.contains("Caption language    -"), "{txt_unk}");
    let _ = st_unk.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st_unk.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::EnUs))
        )
    );

    // 4. Set / Applying still close without resending when confirming unchanged locale.
    for caption in [
        CaptionLocaleState::Set(CaptionLocale::KoKr),
        CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        },
    ] {
        let mut st_ok = state_with_caption(caption, installed.clone());
        st_ok.open_settings();
        st_ok.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
        let _ = st_ok.handle_key(press(KeyCode::Enter), t0);
        assert_eq!(
            st_ok.handle_key(press(KeyCode::Enter), t0),
            (true, TuiAction::None)
        );
    }

    // 5. Direct dropdown constructor keeps cursor on `to` while clearing `original` for non-Set.
    let nr_status = LanguageStatus {
        caption: CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed,
        target: Lang::En,
    };
    let dd = SettingsDropdownState::caption_locale(&nr_status, Some(CaptionLocale::KoKr));
    assert_eq!(dd.selected(), Some(1));
}

#[test]
fn lf_t9_status_bar_needs_restart_and_failed_labels_and_styles() {
    let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
    let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);
    let danger_fg = Color::Rgb(0xf1, 0x4c, 0x4c);

    let mut st = state_with_caption(
        CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed.clone(),
    );
    st.set_display_mode(DisplayMode::Translate);
    let buf_nr = render_to_buffer(&mut st, 80, 12);
    let last_nr = buffer_to_text(&buf_nr)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        last_nr.contains("Translate Korean (restart)→English"),
        "got: {last_nr}"
    );
    let (nx, ny) = find_substr_xy(&buf_nr, "Korean (restart)").expect("status restart");
    assert_eq!(ny, 11);
    assert_eq!(buf_nr[(nx, ny)].fg, muted_fg);

    st.set_display_mode(DisplayMode::Transcribe);
    let buf_nr_tr = render_to_buffer(&mut st, 80, 12);
    let last_nr_tr = buffer_to_text(&buf_nr_tr)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        last_nr_tr.contains("Transcribe Korean (restart)"),
        "got: {last_nr_tr}"
    );

    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "timeout".to_string(),
        },
        installed,
        target: Lang::En,
    });
    st.set_display_mode(DisplayMode::Translate);
    let buf_fl = render_to_buffer(&mut st, 80, 12);
    let last_fl = buffer_to_text(&buf_fl)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        last_fl.contains("Translate Korean (failed)→English"),
        "got: {last_fl}"
    );
    let (fx, fy) = find_substr_xy(&buf_fl, "Korean (failed)").expect("status failed");
    assert_eq!(fy, 11);
    assert_eq!(buf_fl[(fx, fy)].fg, danger_fg);

    st.set_display_mode(DisplayMode::Transcribe);
    let buf_fl_tr = render_to_buffer(&mut st, 80, 12);
    let last_fl_tr = buffer_to_text(&buf_fl_tr)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        last_fl_tr.contains("Transcribe Korean (failed)"),
        "got: {last_fl_tr}"
    );
}

#[test]
fn lf_t10_translate_me_settings_row_controls_and_backend_roundtrip() {
    let t0 = Instant::now();
    assert_eq!(SettingsRow::ALL.len(), 17);
    assert_eq!(SettingsRow::TargetLang.step(1), SettingsRow::TranslateMe);
    assert_eq!(SettingsRow::TranslateMe.step(1), SettingsRow::SpeakerVoices);
    assert_eq!(
        SettingsRow::SpeakerVoices.step(1),
        SettingsRow::CaptionEngine
    );
    assert_eq!(SettingsRow::CaptionEngine.step(1), SettingsRow::MicMode);
    assert_eq!(SettingsRow::MicMode.step(1), SettingsRow::SonioxKey);
    assert_eq!(SettingsRow::SonioxKey.step(1), SettingsRow::SonioxTranslate);
    assert_eq!(
        SettingsRow::SonioxTranslate.step(1),
        SettingsRow::NotesEnabled
    );

    // 1. Default state is Off; FakeSessionBackend and NoopSessionBackend snapshots include it.
    let mut fake = FakeSessionBackend::new_demo();
    assert!(fake.snapshot().contains(&SessionUpdate::TranslateMe(false)));
    let noop = NoopSessionBackend;
    assert!(noop.snapshot().contains(&SessionUpdate::TranslateMe(false)));

    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates(fake.snapshot());
    assert!(!st.translate_me());

    // 2. Settings Overview shows "Translate my speech Off" under Language.
    st.open_settings();
    st.settings_tab_mut().selected_row = SettingsRow::TranslateMe;
    let txt_off = buffer_to_text(&render_to_buffer(&mut st, 80, 24));
    assert!(
        txt_off.contains("Translate my speech Off"),
        "expected Off row:\n{txt_off}"
    );

    // 3. Left/Right immediately toggle via SessionCommand::SetTranslateMe.
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTranslateMe(true))
        )
    );
    let updates = fake.handle(SessionCommand::SetTranslateMe(true));
    assert_eq!(updates, vec![SessionUpdate::TranslateMe(true)]);
    assert!(fake.snapshot().contains(&SessionUpdate::TranslateMe(true)));
    assert!(st.apply_session_updates(updates));
    assert!(st.translate_me());
    assert!(!st.apply_session_update(SessionUpdate::TranslateMe(true)));

    let txt_on = buffer_to_text(&render_to_buffer(&mut st, 80, 24));
    assert!(
        txt_on.contains("Translate my speech On"),
        "expected On row:\n{txt_on}"
    );

    // Left toggles back to Off.
    assert_eq!(
        st.handle_key(press(KeyCode::Left), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTranslateMe(false))
        )
    );

    // 4. Enter opens On/Off dropdown; confirming unchanged is no-op, picking Off emits command.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    // Currently On (index 0); pressing Enter immediately closes without command.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Reopen dropdown, move Down to Off, press Enter -> SetTranslateMe(false).
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTranslateMe(false))
        )
    );
    let updates_off = fake.handle(SessionCommand::SetTranslateMe(false));
    assert_eq!(updates_off, vec![SessionUpdate::TranslateMe(false)]);
    assert!(st.apply_session_updates(updates_off));
    assert!(!st.translate_me());
}
