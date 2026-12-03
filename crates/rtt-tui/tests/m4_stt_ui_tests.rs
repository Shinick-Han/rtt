//! Headless tests for the saved caption engine and streaming language controls.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{CaptionLocale, Lang, SttBackend};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SessionCommand};
use rtt_tui::{
    test_support::{buffer_to_text, double_click, find_text, render_to_buffer},
    SettingsRow, TuiAction, TuiState,
};
use std::{fs, time::Instant};
use time::UtcOffset;

fn key(state: &mut TuiState, code: KeyCode) -> TuiAction {
    state
        .handle_key(KeyEvent::new(code, KeyModifiers::NONE), Instant::now())
        .1
}

#[test]
fn caption_engine_mouse_and_keys_cycle_and_persist_for_next_launch() {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.open_settings();
    let buf = render_to_buffer(&mut state, 100, 30);
    let (x, y) = find_text(&buf, "Caption engine").unwrap();
    double_click(&mut state, x, y, Instant::now());
    assert_eq!(
        state.settings_tab_mut().take_caption_engine_save(),
        Some((SttBackend::LiveCaptions, SttBackend::OpenAi))
    );
    let label = buffer_to_text(&render_to_buffer(&mut state, 100, 30));
    assert!(label.contains("OpenAI Realtime (next launch)"));
    key(&mut state, KeyCode::Right);
    let (_, engine) = state.settings_tab_mut().take_caption_engine_save().unwrap();
    assert_eq!(engine, SttBackend::Soniox);
    let dir = std::env::temp_dir().join(format!("rtt_m4_engine_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config.json"), r#"{"stt_model":"custom"}"#).unwrap();
    rtt_runtime::assembly::save_stt_backend(&dir, engine).unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["stt_backend"], "soniox");
    assert_eq!(saved["stt_model"], "custom");
    fs::remove_file(dir.join("config.json")).unwrap();
    fs::remove_dir(dir).unwrap();
    assert!(state
        .settings_tab_mut()
        .take_caption_engine_save()
        .is_none());
    key(&mut state, KeyCode::Left);
    assert!(!buffer_to_text(&render_to_buffer(&mut state, 100, 30)).contains("(next launch)"));
    assert_eq!(
        state.settings_tab_mut().take_caption_engine_save(),
        Some((SttBackend::Soniox, SttBackend::LiveCaptions))
    );
    key(&mut state, KeyCode::Enter);
    assert_eq!(
        state.settings_tab_mut().take_caption_engine_save(),
        Some((SttBackend::LiveCaptions, SttBackend::OpenAi))
    );
}

#[test]
fn streaming_override_shows_auto_and_only_changes_translation_target() {
    let mut state = TuiState::new(UtcOffset::UTC);
    state
        .settings_tab_mut()
        .set_caption_engines(SttBackend::LiveCaptions, SttBackend::Soniox);
    state.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Unknown,
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    state.open_settings();
    let settings = buffer_to_text(&render_to_buffer(&mut state, 100, 30));
    assert!(settings.contains("Caption language    Auto"));
    assert!(settings.contains("Live Captions (next launch)"));
    state.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    assert_eq!(key(&mut state, KeyCode::Enter), TuiAction::None);
    assert_eq!(key(&mut state, KeyCode::Right), TuiAction::None);
    key(&mut state, KeyCode::Esc);
    key(&mut state, KeyCode::F(10));
    let live = buffer_to_text(&render_to_buffer(&mut state, 100, 30));
    assert!(live.contains("Caption language   Auto"), "{live}");
    assert!(live.contains("Auto→Korean"), "{live}");
    key(&mut state, KeyCode::Right);
    key(&mut state, KeyCode::Down);
    key(&mut state, KeyCode::Right);
    assert!(
        matches!(key(&mut state, KeyCode::Enter), TuiAction::Session(SessionCommand::SetTarget(target)) if target != Lang::Ko)
    );
}
