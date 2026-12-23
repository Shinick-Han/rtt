//! Headless tests for the saved caption engine and streaming language controls.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{CaptionLocale, KeyOrigin, Lang, StatsSnapshot, SttBackend, UiUpdate};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, SessionCommand, SettingsBackend,
    SettingsCommand, SonioxKeyHint,
};
use rtt_tui::{
    fake_backend::FakeSettingsBackend,
    test_support::{buffer_to_text, double_click, find_text, render_to_buffer},
    SettingsRow, SettingsSubView, TuiAction, TuiState, KEY_REMOVE_CONFIRM_TEXT,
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

fn screen(state: &mut TuiState) -> String {
    buffer_to_text(&render_to_buffer(state, 100, 30))
}

/// Settings opened on `row`, showing what `backend` reports.
fn settings_on(row: SettingsRow, backend: &FakeSettingsBackend) -> TuiState {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_settings_status(backend.status());
    state.open_settings();
    state.settings_tab_mut().selected_row = row;
    state
}

fn deliver(state: &mut TuiState, backend: &mut FakeSettingsBackend, action: TuiAction) {
    let TuiAction::Settings(command) = action else {
        panic!("expected a settings command, got {action:?}");
    };
    backend.send(command);
    for update in backend.poll() {
        state.apply_settings_update(update);
    }
}

#[test]
fn mic_mode_row_shows_the_live_mode_and_steps_both_ways() {
    let mut state = settings_on(SettingsRow::MicMode, &FakeSettingsBackend::without_key());
    for (mode, label, next, previous) in [
        (MicMode::Off, "Off", MicMode::Record, MicMode::Room),
        (MicMode::Record, "Record", MicMode::Transcribe, MicMode::Off),
        (
            MicMode::Transcribe,
            "Me (1 speaker)",
            MicMode::Room,
            MicMode::Record,
        ),
        (
            MicMode::Room,
            "Room (multi)",
            MicMode::Off,
            MicMode::Transcribe,
        ),
    ] {
        state.set_mic_state(mode, MicCaptionsState::Off);
        let text = screen(&mut state);
        assert!(
            text.contains(&format!("Mic mode            {label}")),
            "{text}"
        );
        for (code, expected) in [
            (KeyCode::Enter, next),
            (KeyCode::Right, next),
            (KeyCode::Left, previous),
        ] {
            assert_eq!(
                key(&mut state, code),
                TuiAction::Session(SessionCommand::SetMic(expected))
            );
        }
    }
}

#[test]
fn soniox_translate_row_toggles_between_native_and_llm() {
    let mut backend = FakeSettingsBackend::without_key();
    let mut state = settings_on(SettingsRow::SonioxTranslate, &backend);
    for (code, before) in [
        (KeyCode::Enter, "Native"),
        (KeyCode::Left, "LLM"),
        (KeyCode::Right, "Native"),
    ] {
        let text = screen(&mut state);
        assert!(
            text.contains(&format!("Soniox translate    {before}")),
            "{text}"
        );
        let action = key(&mut state, code);
        deliver(&mut state, &mut backend, action);
    }
    assert!(screen(&mut state).contains("Soniox translate    LLM"));
}

#[test]
fn soniox_key_is_pasted_masked_saved_and_removed_in_two_steps() {
    let mut backend = FakeSettingsBackend::without_key();
    let mut state = settings_on(SettingsRow::SonioxKey, &backend);
    assert!(screen(&mut state).contains("Soniox key          Not set"));
    // Nothing to delete yet.
    assert_eq!(key(&mut state, KeyCode::Delete), TuiAction::None);
    assert!(state.settings_tab().pending_key_remove.is_none());

    // Esc drops what was typed; q is text here.
    let buf = render_to_buffer(&mut state, 100, 30);
    let (x, y) = find_text(&buf, "Soniox key").unwrap();
    double_click(&mut state, x, y, Instant::now());
    assert!(!state.wants_mouse_capture());
    assert_eq!(key(&mut state, KeyCode::Char('q')), TuiAction::None);
    assert!(screen(&mut state).contains("Key  ●"));
    assert_eq!(key(&mut state, KeyCode::Esc), TuiAction::None);
    assert_eq!(state.settings_tab().sub_view, SettingsSubView::Overview);

    // An empty key is not submitted.
    key(&mut state, KeyCode::Enter);
    assert_eq!(key(&mut state, KeyCode::Enter), TuiAction::None);
    assert!(screen(&mut state).contains("Paste an API key."));

    // Ctrl+U clears; paste keeps ASCII only.
    assert!(state.handle_paste("wrong"));
    let clear = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert!(state.handle_key(clear, Instant::now()).0);
    assert!(state.handle_paste("sk-soniox\u{e9}-secret-9876x\n"));
    key(&mut state, KeyCode::Backspace);
    assert_eq!(key(&mut state, KeyCode::Left), TuiAction::None);
    let text = screen(&mut state);
    assert!(text.contains("●…9876"), "{text}");
    assert!(!text.contains("secret"), "{text}");
    assert!(!text.contains("Provider"), "{text}");
    assert!(!text.contains("detected"), "{text}");
    let debug = format!("{:?}", state.settings_tab().sub_view);
    assert_eq!(debug, "SonioxKeyInput(SonioxKeyInputState([REDACTED]))");

    let action = key(&mut state, KeyCode::Enter);
    let key_text = "sk-soniox-secret-9876";
    assert!(
        matches!(&action, TuiAction::Settings(SettingsCommand::SetSonioxKey(k)) if k.expose() == key_text)
    );
    assert_eq!(state.settings_tab().sub_view, SettingsSubView::Overview);
    deliver(&mut state, &mut backend, action);
    assert!(screen(&mut state).contains("Soniox key          Saved (…9876)"));

    assert_eq!(key(&mut state, KeyCode::Delete), TuiAction::None);
    assert!(screen(&mut state).contains(KEY_REMOVE_CONFIRM_TEXT));
    let action = key(&mut state, KeyCode::Delete);
    assert_eq!(
        action,
        TuiAction::Settings(SettingsCommand::RemoveSonioxKey)
    );
    deliver(&mut state, &mut backend, action);
    assert!(screen(&mut state).contains("Soniox key          Not set"));

    // A key from the environment is shown but cannot be deleted.
    let mut status = backend.status();
    status.soniox_key = Some(SonioxKeyHint {
        last4: "4321".to_string(),
        origin: KeyOrigin::EnvVar,
    });
    state.set_settings_status(status);
    assert!(screen(&mut state).contains("Soniox key          Env (…4321)"));
    assert_eq!(key(&mut state, KeyCode::Delete), TuiAction::None);
    assert!(state.settings_tab().pending_key_remove.is_none());
}

#[test]
fn cost_replaces_no_key_when_soniox_translates_or_money_was_spent() {
    let mut state = TuiState::new(UtcOffset::UTC);
    let mut status = FakeSettingsBackend::without_key().status();
    state
        .settings_tab_mut()
        .set_caption_engines(SttBackend::Soniox, SttBackend::Soniox);
    state.set_settings_status(status.clone());
    assert_eq!(state.status_bar_cost_text(), "No key");

    status.soniox_key = Some(SonioxKeyHint {
        last4: "9876".to_string(),
        origin: KeyOrigin::Stored,
    });
    state.set_settings_status(status.clone());
    assert_eq!(state.status_bar_cost_text(), "Today $0.00");

    status.soniox_native_translate = false;
    state.set_settings_status(status);
    assert_eq!(state.status_bar_cost_text(), "No key");
    state.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        ..StatsSnapshot::default()
    }));
    assert_eq!(state.status_bar_cost_text(), "Today $0.05");
}
