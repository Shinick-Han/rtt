//! End-to-end TestBackend tests for ONBOARD M1 UI rules U-1..U-7 / T-1..T-7
//! (`docs/onboard-plan.md` sections 4.8 & 5).

use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, Config, KeyOrigin, Lang, ModelInfo, ModelKind, ModelPurpose, Price, Provider,
    StatsSnapshot, UiCommand, UiUpdate,
};
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session_core::{
    CaptionLocaleState, KeyHint, LanguageStatus, MicCaptionsState, MicMode, SessionCommand,
    SettingsBackend, SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate,
};
use rtt_tui::{
    display_width, render_onboarding, render_tui, ActiveTab, BoldCurrentRenderer, DisplayMode,
    FakeFirstRunCaptions, FakeSettingsBackend, FirstRunCaptions, FirstRunOutcome, KeyInputAction,
    KeyInputFocus, KeyInputState, ModelPickerState, OnboardingAction, OnboardingState,
    OnboardingStep, RecordingBadge, SettingsRow, SettingsSubView, Theme, TuiAction, TuiState,
    KEY_REMOVE_CONFIRM_TEXT, MISSING_LIVE_CAPTIONS_NOTICE, NON_ASCII_KEY_HINT,
    TRASH_CONFIRM_DURATION,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn buffer_to_text(buf: &Buffer) -> String {
    let mut lines = Vec::new();
    for y in 0..buf.area.height {
        let mut row = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            row.push_str(sym);
            x = x.saturating_add(w);
        }
        lines.push(row.trim_end().to_string());
    }
    lines.join("\n")
}

fn render_onboarding_buffer(state: &mut OnboardingState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| render_onboarding(frame, state))
        .expect("draw onboarding");
    terminal.backend().buffer().clone()
}

fn render_tui_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    terminal.backend().buffer().clone()
}

fn assert_no_background_colors(buf: &Buffer) {
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            assert_eq!(buf[(x, y)].bg, Color::Reset, "unexpected bg at ({x},{y})");
        }
    }
}

fn find_substr_x(buf: &Buffer, y: u16, needle: &str) -> Option<u16> {
    let mut line = String::new();
    let mut cell_xs = Vec::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        for _ in sym.chars() {
            cell_xs.push(x);
        }
        line.push_str(sym);
        x = x.saturating_add(w);
    }
    let byte_pos = line.find(needle)?;
    let char_idx = line[..byte_pos].chars().count();
    cell_xs.get(char_idx).copied()
}

fn sample_catalog_models(
    chat_total: usize,
    speech_total: usize,
) -> (Vec<ModelInfo>, Vec<ModelInfo>) {
    let mut chat = vec![
        ModelInfo {
            id: "gpt-5.4-mini".to_string(),
            kind: ModelKind::Chat,
            price: Some(Price {
                input: 0.75,
                cached_input: 0.075,
                output: 4.50,
            }),
            suggested: true,
        },
        ModelInfo {
            id: "gpt-5.4-nano".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        },
        ModelInfo {
            id: "gpt-5-mini".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        },
        ModelInfo {
            id: "gpt-4.1-mini".to_string(),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        },
    ];
    for i in chat.len()..chat_total {
        chat.push(ModelInfo {
            id: format!("model-extra-{i:02}"),
            kind: ModelKind::Chat,
            price: None,
            suggested: false,
        });
    }
    let speech = (0..speech_total)
        .map(|i| ModelInfo {
            id: format!("whisper-{i}"),
            kind: ModelKind::Speech,
            price: None,
            suggested: false,
        })
        .collect();
    (chat, speech)
}

fn drain_onboarding_settings(
    onboarding: &mut OnboardingState,
    backend: &mut FakeSettingsBackend,
    now: Instant,
) {
    loop {
        let updates = backend.poll();
        if updates.is_empty() {
            break;
        }
        for u in updates {
            let (_, act) = onboarding.apply_settings_update(&u, now);
            if let OnboardingAction::Settings(cmd) = act {
                backend.send(cmd);
            }
        }
    }
}

fn drain_tui_settings(state: &mut TuiState, backend: &mut FakeSettingsBackend) {
    loop {
        let updates = backend.poll();
        if updates.is_empty() {
            break;
        }
        for u in updates {
            let (_, next) = state.apply_settings_update(u);
            if let Some(cmd) = next {
                backend.send(cmd);
            }
        }
    }
}

// ---- T-1: First-run step ordering, skipping, Esc behavior, Missing -> RecordOnly ----

#[test]
fn t1_first_run_skips_unneeded_steps_and_handles_missing_consent_and_key_order() {
    let t0 = Instant::now();

    // 1. Ready + has_key => no first-run screen at all.
    let skip_all = OnboardingState::new(LiveCaptionsAvailability::Ready, true, Theme::Plain, t0);
    assert!(!skip_all.needs_ui());
    assert_eq!(
        skip_all.outcome(),
        Some(&FirstRunOutcome::Proceed {
            record_only: false,
            startup_notices: Vec::new(),
        })
    );

    // 2. Ready + no key => goes directly to ApiKey (Live Captions step never shown); Esc skips key.
    let mut key_only =
        OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    assert!(key_only.needs_ui());
    assert!(matches!(key_only.step(), OnboardingStep::ApiKey(_)));
    let (changed, action) = key_only.handle_key(press(KeyCode::Esc), t0);
    assert!(changed);
    assert_eq!(action, OnboardingAction::None);
    assert_eq!(
        key_only.outcome(),
        Some(&FirstRunOutcome::Proceed {
            record_only: false,
            startup_notices: Vec::new(),
        })
    );

    // 3. Missing + has_key => shows Missing screen -> Enter proceeds in RecordOnly with L-5 notice.
    let mut missing_fc = FakeFirstRunCaptions::new(LiveCaptionsAvailability::Missing);
    let mut missing = OnboardingState::new(missing_fc.availability(), true, Theme::Dark, t0);
    assert!(matches!(
        missing.step(),
        OnboardingStep::LiveCaptionsMissing
    ));
    let buf_missing = render_onboarding_buffer(&mut missing, 80, 12);
    assert_no_background_colors(&buf_missing);
    let txt_missing = buffer_to_text(&buf_missing);
    let collapsed_missing: String = txt_missing.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(txt_missing.contains("Live Captions unavailable"));
    assert!(collapsed_missing.contains(
        "Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later)."
    ));
    assert!(txt_missing.contains("Only recording and playback work."));
    assert!(txt_missing.contains("Enter Continue"));

    let _ = missing.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        missing.outcome(),
        Some(&FirstRunOutcome::Proceed {
            record_only: true,
            startup_notices: vec![MISSING_LIVE_CAPTIONS_NOTICE.to_string()],
        })
    );

    // 4. NeedsConsent + no key => Consent (WaitingForUser -> Preparing -> Ready) -> ApiKey -> ModelSelect -> Apply.
    let mut fake_captions = FakeFirstRunCaptions::new(LiveCaptionsAvailability::NeedsConsent)
        .with_consent_steps(vec![
            ConsentProgress::WaitingForUser,
            ConsentProgress::Preparing,
            ConsentProgress::Ready,
        ]);
    let finish_counter = fake_captions.finish_counter();
    let mut settings_backend = FakeSettingsBackend::without_key().with_probe_latency_ms(800);

    let mut flow = OnboardingState::new(
        fake_captions.availability(),
        settings_backend.status().key.is_some(),
        Theme::Plain,
        t0,
    );
    assert!(flow.wants_initial_consent_start());
    let mut session = Some(fake_captions.start_consent().expect("start consent"));

    // WaitingForUser at 0:42
    let t_wait = t0 + Duration::from_secs(42);
    let p1 = session.as_mut().unwrap().poll();
    let (_, act1) = flow.on_consent_progress(p1, t_wait);
    assert_eq!(act1, OnboardingAction::None);
    let buf_wait = render_onboarding_buffer(&mut flow, 80, 12);
    assert_no_background_colors(&buf_wait);
    let txt_wait = buffer_to_text(&buf_wait);
    assert!(txt_wait.contains("Live Captions setup"));
    assert!(txt_wait.contains("Waiting for consent · 0:42"));
    assert!(txt_wait.contains("Esc Skip (record only this run)"));

    // Preparing
    let p2 = session.as_mut().unwrap().poll();
    let (_, act2) = flow.on_consent_progress(p2, t_wait + Duration::from_secs(5));
    assert_eq!(act2, OnboardingAction::None);
    let txt_prep = buffer_to_text(&render_onboarding_buffer(&mut flow, 80, 12));
    assert!(txt_prep.contains("Downloading speech files · 0:47"));

    // Ready => finishes consent helper and advances automatically to ApiKey!
    let p3 = session.as_mut().unwrap().poll();
    let (_, act3) = flow.on_consent_progress(p3, t_wait + Duration::from_secs(10));
    assert_eq!(act3, OnboardingAction::FinishConsent);
    if let Some(s) = session.take() {
        s.finish();
    }
    assert_eq!(finish_counter.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(matches!(flow.step(), OnboardingStep::ApiKey(_)));

    // Paste key, confirm, choose model -> probes Translate then Reply then Apply -> Done!
    assert!(flow.handle_paste("sk-proj-testvalue1234f2a9"));
    let (_, submit_act) = flow.handle_key(press(KeyCode::Enter), t_wait);
    match submit_act {
        OnboardingAction::Settings(cmd) => settings_backend.send(cmd),
        other => panic!("expected SubmitKey action, got {other:?}"),
    }
    drain_onboarding_settings(&mut flow, &mut settings_backend, t_wait);
    assert!(matches!(flow.step(), OnboardingStep::ModelSelect(_)));

    let (_, choose_act) = flow.handle_key(press(KeyCode::Enter), t_wait);
    match choose_act {
        OnboardingAction::Settings(cmd) => settings_backend.send(cmd),
        other => panic!("expected Choose action, got {other:?}"),
    }
    drain_onboarding_settings(&mut flow, &mut settings_backend, t_wait);

    assert_eq!(
        flow.outcome(),
        Some(&FirstRunOutcome::Proceed {
            record_only: false,
            startup_notices: Vec::new(),
        })
    );
    // Verify exact first-run backend command sequence: SubmitKey -> Choose(Translate) -> Choose(Reply) -> Apply.
    let cmds = settings_backend.commands();
    assert_eq!(cmds.len(), 4);
    assert!(matches!(cmds[0], SettingsCommand::SubmitKey { .. }));
    assert_eq!(
        cmds[1],
        SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "gpt-5.4-mini".to_string()
        }
    );
    assert_eq!(
        cmds[2],
        SettingsCommand::Choose {
            purpose: ModelPurpose::Reply,
            model: "gpt-5.4-mini".to_string()
        }
    );
    assert_eq!(cmds[3], SettingsCommand::Apply);

    // 5. NeedsConsent Esc skips captions -> RecordOnly, finishes consent helper.
    let mut consent_esc = OnboardingState::new(
        LiveCaptionsAvailability::NeedsConsent,
        true,
        Theme::Plain,
        t0,
    );
    let (_, esc_act) = consent_esc.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(esc_act, OnboardingAction::FinishConsent);
    assert_eq!(
        consent_esc.outcome(),
        Some(&FirstRunOutcome::Proceed {
            record_only: true,
            startup_notices: Vec::new(),
        })
    );
}

// ---- T-2: Key input paste, char typing, masking, non-ASCII filter, detect, provider picker, Custom URL ----

#[test]
fn t2_key_input_paste_typing_masking_non_ascii_provider_picker_and_custom_url() {
    let mut input = KeyInputState::new();

    // Typing short key (< 8 chars) masks every character without leaking plaintext.
    for ch in "sk-123".chars() {
        let (changed, act) = input.handle_key(press(KeyCode::Char(ch)));
        assert!(changed);
        assert_eq!(act, KeyInputAction::None);
    }
    assert_eq!(input.masked_key_display(), "●●●●●●");
    assert_eq!(input.detected_provider(), Some(Provider::OpenAi));

    // Debug output must never leak the raw key.
    let dbg = format!("{input:?}");
    assert!(!dbg.contains("sk-123"));
    assert!(dbg.contains("[REDACTED]"));

    // Non-ASCII character is dropped and shows the muted Korean hint.
    let (changed, _) = input.handle_key(press(KeyCode::Char('한')));
    assert!(changed);
    assert!(input.non_ascii_hint());
    assert_eq!(input.key_len(), 6);

    // Backspace removes 1 char; Ctrl+U clears the entire key.
    let _ = input.handle_key(press(KeyCode::Backspace));
    assert_eq!(input.key_len(), 5);
    let _ = input.handle_key(ctrl('u'));
    assert_eq!(input.key_len(), 0);
    assert!(!input.non_ascii_hint());

    // Bracketed paste with trailing newline + mixed non-ASCII drops non-ASCII & control chars.
    assert!(input.handle_paste("한sk-proj-supersecret-f2a9\r\n"));
    assert!(input.non_ascii_hint());
    assert_eq!(input.masked_key_display(), "●●●●●●●●●●●●…f2a9");
    assert_eq!(input.detected_provider(), Some(Provider::OpenAi));

    // Even when auto-detected, Left/Right allows manual provider override.
    let _ = input.handle_key(press(KeyCode::Right));
    assert!(input.is_provider_picker_open());
    assert_eq!(input.effective_provider(), Some(Provider::Gemini));

    // Clear and test undetected key -> Enter opens provider picker WITHOUT submitting!
    let _ = input.handle_key(ctrl('u'));
    assert!(input.handle_paste("my-opaque-token-7788"));
    assert_eq!(input.detected_provider(), None);
    assert!(!input.is_provider_picker_open());
    assert!(!input.non_ascii_hint());

    let (_, act_enter1) = input.handle_key(press(KeyCode::Enter));
    assert_eq!(
        act_enter1,
        KeyInputAction::None,
        "unknown prefix must open provider picker without contacting any server"
    );
    assert!(input.is_provider_picker_open());
    assert_eq!(input.focus(), KeyInputFocus::Provider);
    assert_eq!(input.effective_provider(), Some(Provider::OpenAi));

    // Press Left once to wrap to Custom ("직접 입력") -> Custom URL row appears.
    let _ = input.handle_key(press(KeyCode::Left));
    assert_eq!(input.effective_provider(), Some(Provider::Custom));

    // Press Enter on Custom with empty URL -> focuses BaseUrl row without submitting.
    let (_, act_enter2) = input.handle_key(press(KeyCode::Enter));
    assert_eq!(act_enter2, KeyInputAction::None);
    assert_eq!(input.focus(), KeyInputFocus::BaseUrl);

    // Enter with still-empty URL shows local error.
    let (_, act_empty_url) = input.handle_key(press(KeyCode::Enter));
    assert_eq!(act_empty_url, KeyInputAction::None);
    assert!(input.error().is_some());

    // Type Custom URL and press Enter -> emits SubmitKey with Provider::Custom and base_url.
    assert!(input.handle_paste("https://llm.local.test/v1"));
    let (_, act_submit) = input.handle_key(press(KeyCode::Enter));
    match act_submit {
        KeyInputAction::Submit(SettingsCommand::SubmitKey {
            key,
            provider,
            base_url,
        }) => {
            assert_eq!(key.last4(), "7788");
            assert_eq!(provider, Some(Provider::Custom));
            assert_eq!(base_url.as_deref(), Some("https://llm.local.test/v1"));
        }
        other => panic!("expected Custom SubmitKey, got {other:?}"),
    }

    // Verify TestBackend render of the API key screen shows masked key, hint, and zero raw secret.
    let mut ob = OnboardingState::new(
        LiveCaptionsAvailability::Ready,
        false,
        Theme::Dark,
        Instant::now(),
    );
    assert!(ob.handle_paste("sk-proj-nevervisible-f2a9"));
    let buf = render_onboarding_buffer(&mut ob, 84, 14);
    assert_no_background_colors(&buf);
    let screen = buffer_to_text(&buf);
    assert!(screen.contains("API key"));
    assert!(screen.contains("●●●●●●●●●●●●…f2a9"));
    assert!(screen.contains("OpenAI key detected"));
    assert!(screen.contains("Enter OK   Esc Start without key (transcription only)"));
    assert!(!screen.contains("nevervisible"));
    assert!(!screen.contains("sk-proj"));

    // Non-ASCII hint renders cleanly in muted style.
    let _ = ob.handle_key(press(KeyCode::Char('가')), Instant::now());
    let screen_hint = buffer_to_text(&render_onboarding_buffer(&mut ob, 84, 14));
    assert!(screen_hint.contains(NON_ASCII_KEY_HINT));
}

// ---- T-3: Model list filtering, scrolling, price, suggested, speech count, probing/ok/fail ----

#[test]
fn t3_model_picker_filter_scroll_price_suggested_speech_count_and_probe_states() {
    let (chat, speech) = sample_catalog_models(42, 9);
    let mut ob = OnboardingState::new(
        LiveCaptionsAvailability::Ready,
        false,
        Theme::Dark,
        Instant::now(),
    );
    let t0 = Instant::now();

    // Load 42 chat + 9 speech models into onboarding ModelSelect.
    let _ = ob.apply_settings_update(
        &SettingsUpdate::Models {
            provider: Provider::OpenAi,
            last4: "f2a9".to_string(),
            pending: true,
            chat,
            speech,
        },
        t0,
    );

    // 1. Render full list -> suggested "Default", price "$0.75 / $4.50", speech count line, scrollable.
    let buf_full = render_onboarding_buffer(&mut ob, 80, 12);
    assert_no_background_colors(&buf_full);
    let txt_full = buffer_to_text(&buf_full);
    assert!(txt_full.contains("Translation model"));
    assert!(txt_full.contains("Type to filter"));
    assert!(txt_full.contains("gpt-5.4-mini"));
    assert!(txt_full.contains("Default"));
    assert!(txt_full.contains("$0.75 / $4.50"));
    assert!(txt_full.contains("42 chat models · 9 speech-to-text models (for future use)"));
    assert!(txt_full.contains("↑↓ Select   Enter Test and select   Esc Close"));

    // 2. Scroll to bottom with End -> later models become visible.
    let _ = ob.handle_key(press(KeyCode::End), t0);
    let txt_end = buffer_to_text(&render_onboarding_buffer(&mut ob, 80, 12));
    assert!(txt_end.contains("model-extra-41"));

    // 3. Case-insensitive filtering ("MINI") narrows to the 3 mini models.
    for ch in "MINI".chars() {
        let _ = ob.handle_key(press(KeyCode::Char(ch)), t0);
    }
    if let OnboardingStep::ModelSelect(ref picker) = ob.step() {
        let ids: Vec<&str> = picker
            .filtered_models()
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(ids, vec!["gpt-5.4-mini", "gpt-5-mini", "gpt-4.1-mini"]);
    } else {
        panic!("expected ModelSelect step");
    }
    let txt_filtered = buffer_to_text(&render_onboarding_buffer(&mut ob, 80, 12));
    assert!(txt_filtered.contains("Translation model  MINI_"));
    assert!(txt_filtered.contains("gpt-5.4-mini"));
    assert!(txt_filtered.contains("gpt-4.1-mini"));
    assert!(!txt_filtered.contains("gpt-5.4-nano"));

    // 4. Enter starts probe -> renders spinner + "Testing…".
    let (_, act) = ob.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act,
        OnboardingAction::Settings(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "gpt-5.4-mini".to_string(),
        })
    );
    let txt_probing = buffer_to_text(&render_onboarding_buffer(&mut ob, 80, 12));
    assert!(txt_probing.contains("Testing…"));

    // 5. Probe failure -> renders red danger reason and returns to selectable list!
    let _ = ob.apply_settings_update(
        &SettingsUpdate::Failed {
            task: SettingsTask::Probing(ModelPurpose::Translate),
            reason: "This key cannot use this model.".to_string(),
        },
        t0,
    );
    let buf_fail = render_onboarding_buffer(&mut ob, 80, 12);
    let txt_fail = buffer_to_text(&buf_fail);
    assert!(txt_fail.contains("This key cannot use this model."));
    // Verify the error row is rendered in red danger style.
    let err_row = (0..buf_fail.area.height)
        .find(|&y| find_substr_x(&buf_fail, y, "This key cannot use").is_some())
        .expect("error row");
    let err_x = find_substr_x(&buf_fail, err_row, "This key cannot use").unwrap();
    assert_eq!(
        buf_fail[(err_x, err_row)].fg,
        Theme::Dark.danger().fg.unwrap()
    );

    // 6. Probe success on a single-purpose picker renders "Test 0.8s".
    let (chat2, speech2) = sample_catalog_models(4, 2);
    let mut single_picker =
        ModelPickerState::new(ModelPurpose::Translate, false, chat2, speech2.len(), None);
    let _ = single_picker.handle_key(press(KeyCode::Enter));
    let _ = single_picker.apply_settings_update(&SettingsUpdate::Probed {
        purpose: ModelPurpose::Translate,
        model: "gpt-5.4-mini".to_string(),
        latency_ms: 800,
    });
    assert_eq!(single_picker.last_probed(), Some(("gpt-5.4-mini", 800)));
}

// ---- T-4: Settings tab order, row navigation, Enter, Del twice, EnvVar key, language commands ----

#[test]
fn t4_settings_tab_navigation_enter_delete_twice_envvar_and_language_commands() {
    let t0 = Instant::now();
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_exe_path_display(r"C:\Users\user\Tools\rtt\rtt.exe");
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });

    let mut backend = FakeSettingsBackend::with_stored_key().with_probe_latency_ms(800);
    st.set_settings_status(backend.status());

    // 1. Tab order: Live · Sessions (without Player), Live · Sessions · Playback (with Player).
    assert_eq!(st.visible_tabs(), &[ActiveTab::Live, ActiveTab::Sessions]);
    st.set_player_open(true);
    assert_eq!(
        st.visible_tabs(),
        &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
    );
    st.set_player_open(false);

    // Open Settings popup via F1.
    let _ = st.handle_key(press(KeyCode::F(1)), t0);
    assert!(st.is_settings_open());

    // Render overview popup and verify U-4 copy, version/path, bold selected row, and zero backgrounds.
    let buf_overview = render_tui_buffer(&mut st, 80, 24);
    assert_no_background_colors(&buf_overview);
    let provider_row = (0..buf_overview.area.height)
        .find(|&y| find_substr_x(&buf_overview, y, "OpenAI").is_some())
        .expect("provider row");
    let provider_x = find_substr_x(&buf_overview, provider_row, "OpenAI").unwrap();
    assert!(buf_overview[(provider_x, provider_row)]
        .modifier
        .contains(Modifier::BOLD));
    let txt_overview = buffer_to_text(&buf_overview);
    assert!(txt_overview.contains("Live · Sessions "));
    assert!(txt_overview.contains(" Settings ─╮"));
    assert!(txt_overview.contains("API"));
    assert!(txt_overview.contains("Provider"));
    assert!(txt_overview.contains("OpenAI"));
    assert!(txt_overview.contains("…f2a9"));
    assert!(txt_overview.contains("Credential Manager"));
    assert!(txt_overview.contains("Translation model"));
    assert!(txt_overview.contains("gpt-5.4-mini"));
    assert!(txt_overview.contains("Reply model"));
    assert!(txt_overview.contains("Reply coach"));
    assert!(txt_overview.contains("Language"));
    assert!(txt_overview.contains("Caption language"));
    assert!(txt_overview.contains("English (US)"));
    assert!(txt_overview.contains("Translate to"));
    assert!(txt_overview.contains("Korean"));
    assert!(txt_overview.contains(&format!(
        r"rtt {} · C:\Users\user\Tools\rtt\rtt.exe",
        rtt_runtime::APP_VERSION
    )));
    assert!(txt_overview.contains("↑↓ Move · Enter Change · Del Delete key · Esc Close"));

    // 2. Move down to Key row, test two-step Delete confirmation.
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Key);

    // First Delete arms confirmation without sending RemoveKey.
    let (_, del1) = st.handle_key(press(KeyCode::Delete), t0);
    assert_eq!(del1, TuiAction::None);
    let txt_confirm = buffer_to_text(&render_tui_buffer(&mut st, 80, 18));
    assert!(txt_confirm.contains(KEY_REMOVE_CONFIRM_TEXT));

    // After expiry (3s), confirmation clears automatically.
    assert!(st.tick(t0 + TRASH_CONFIRM_DURATION));
    assert!(st.settings_tab().pending_key_remove.is_none());

    // Pressing Delete twice within 3s emits SettingsCommand::RemoveKey!
    backend.set_env_fallback_key(Some(KeyHint {
        provider: Provider::OpenAi,
        last4: "99aa".to_string(),
        origin: KeyOrigin::EnvVar,
    }));
    let t1 = t0 + Duration::from_secs(4);
    let (_, d1) = st.handle_key(press(KeyCode::Delete), t1);
    assert_eq!(d1, TuiAction::None);
    let (_, d2) = st.handle_key(press(KeyCode::Delete), t1 + Duration::from_millis(500));
    assert_eq!(d2, TuiAction::Settings(SettingsCommand::RemoveKey));
    backend.send(SettingsCommand::RemoveKey);
    drain_tui_settings(&mut st, &mut backend);

    // EnvVar fallback key displays "Environment variable OPENAI_API_KEY".
    let txt_env = buffer_to_text(&render_tui_buffer(&mut st, 80, 18));
    assert!(txt_env.contains("…99aa"));
    assert!(txt_env.contains("Environment variable OPENAI_API_KEY"));

    // 3. Move down to TranslateModel -> Enter refreshes & opens inline U-3 model picker -> single probe + Apply.
    let _ = st.handle_key(press(KeyCode::Down), t1);
    assert_eq!(st.settings_tab().selected_row, SettingsRow::TranslateModel);
    let (_, act_refresh) = st.handle_key(press(KeyCode::Enter), t1);
    assert_eq!(act_refresh, TuiAction::Settings(SettingsCommand::Refresh));
    backend.send(SettingsCommand::Refresh);
    drain_tui_settings(&mut st, &mut backend);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ModelPicker(_)
    ));

    // Pick second model ("gpt-5.4-nano") -> probes ONLY Translate, then Apply, then displays "Test 0.8s".
    let _ = st.handle_key(press(KeyCode::Down), t1);
    let (_, act_choose) = st.handle_key(press(KeyCode::Enter), t1);
    assert_eq!(
        act_choose,
        TuiAction::Settings(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            model: "gpt-5.4-nano".to_string(),
        })
    );
    backend.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Translate,
        model: "gpt-5.4-nano".to_string(),
    });
    drain_tui_settings(&mut st, &mut backend);
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
    assert_eq!(st.settings_status().translate_model, "gpt-5.4-nano");
    let txt_after_model = buffer_to_text(&render_tui_buffer(&mut st, 80, 18));
    assert!(txt_after_model.contains("gpt-5.4-nano   Test 0.8s"));

    // 4. Move to CaptionLocale & TargetLang -> emit exact same SessionCommands as F10 panel.
    let _ = st.handle_key(press(KeyCode::Down), t1); // ReplyModel
    let _ = st.handle_key(press(KeyCode::Down), t1); // ReplyCoach
    assert_eq!(st.settings_tab().selected_row, SettingsRow::ReplyCoach);
    let _ = st.handle_key(press(KeyCode::Down), t1); // CaptionLocale
    assert_eq!(st.settings_tab().selected_row, SettingsRow::CaptionLocale);
    let (_, cap_enter) = st.handle_key(press(KeyCode::Enter), t1);
    assert_eq!(cap_enter, TuiAction::None);
    let _ = st.handle_key(press(KeyCode::Down), t1); // EnUs -> KoKr in dropdown
    let (_, cap_apply) = st.handle_key(press(KeyCode::Enter), t1);
    assert_eq!(
        cap_apply,
        TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
    );

    let _ = st.handle_key(press(KeyCode::Down), t1); // TargetLang
    assert_eq!(st.settings_tab().selected_row, SettingsRow::TargetLang);
    let (_, tgt_right) = st.handle_key(press(KeyCode::Right), t1); // Ko -> Ja (Lang::ALL order)
    assert_eq!(
        tgt_right,
        TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
    );
    let (_, tgt_left) = st.handle_key(press(KeyCode::Left), t1); // Ko -> En
    assert_eq!(
        tgt_left,
        TuiAction::Session(SessionCommand::SetTarget(Lang::En))
    );

    // 5. Enter on Provider opens Provider dropdown; confirming a provider opens U-2 KeyInput; Esc closes.
    for _ in 0..6 {
        let _ = st.handle_key(press(KeyCode::Up), t1);
    }
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Provider);
    let _ = st.handle_key(press(KeyCode::Enter), t1);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    let _ = st.handle_key(press(KeyCode::Enter), t1);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::KeyInput(_)
    ));
    let _ = st.handle_key(press(KeyCode::Esc), t1);
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
}

// ---- T-5: "요금 미상" and "키 없음" in status bar + narrow shrink priority ----

#[test]
fn t5_unknown_price_and_no_key_status_bar_preserve_narrow_shrink_priority() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs],
        target: Lang::Ko,
    });
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);

    // 1. Unpriced model with active key -> "요금 미상" in cost slot.
    let cfg = Config::default();
    st.set_settings_status(SettingsStatus {
        provider: Provider::OpenAi,
        base_url: cfg.effective_api_base(),
        key: Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "f2a9".to_string(),
            origin: KeyOrigin::Stored,
        }),
        translate_model: "custom-model".to_string(),
        reply_backend: rtt_core::ReplyBackend::Api,
        reply_model: "custom-model".to_string(),
        notes_enabled: cfg.notes_enabled,
        notes_model: cfg.notes_model.clone(),
        notes_export: cfg.notes_export.clone(),
        notes_review: cfg.notes_review,
        soniox_key: None,
        soniox_native_translate: cfg.soniox_native_translate,
    });
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.0,
        unpriced_model_seen: true,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));

    let buf_unpriced = render_tui_buffer(&mut st, 80, 12);
    let status_unpriced = buffer_to_text(&buf_unpriced)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        status_unpriced.contains("Translate English→Korean · Mic transcribe · Cost unknown"),
        "got: {status_unpriced}"
    );
    let x_unknown = find_substr_x(&buf_unpriced, 11, "Cost unknown").expect("unknown price x");
    assert_eq!(
        buf_unpriced[(x_unknown, 11)].fg,
        Theme::Dark.muted().fg.unwrap()
    );

    // 2. No API key -> "No key" in muted style.
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.0,
        unpriced_model_seen: false,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st.set_settings_status(SettingsStatus {
        provider: Provider::OpenAi,
        base_url: cfg.effective_api_base(),
        key: None,
        translate_model: cfg.translate_model.clone(),
        reply_backend: rtt_core::ReplyBackend::Api,
        reply_model: cfg.reply_model.clone(),
        notes_enabled: cfg.notes_enabled,
        notes_model: cfg.notes_model.clone(),
        notes_export: cfg.notes_export.clone(),
        notes_review: cfg.notes_review,
        soniox_key: None,
        soniox_native_translate: cfg.soniox_native_translate,
    });

    let buf_nokey = render_tui_buffer(&mut st, 80, 12);
    let status_nokey = buffer_to_text(&buf_nokey)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        status_nokey.contains("Translate English→Korean · Mic transcribe · No key"),
        "got: {status_nokey}"
    );
    let x_nokey = find_substr_x(&buf_nokey, 11, "No key").expect("no-key x");
    assert_eq!(buf_nokey[(x_nokey, 11)].fg, Theme::Dark.muted().fg.unwrap());

    // 3. Narrow width shrink order: language drops FIRST, keeping mic & "No key" until tighter,
    //    then recording name -> mic level -> sys level -> "No key" -> mic label, keeping ● HH:MM:SS & mode.
    let buf_narrow_idle = render_tui_buffer(&mut st, 40, 12);
    let s_narrow_idle = buffer_to_text(&buf_narrow_idle)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(
        s_narrow_idle.contains("Translate · Mic transcribe · No key"),
        "lang should drop first while keeping mic + no-key: {s_narrow_idle}"
    );

    st.set_recording_badge(Some(RecordingBadge {
        name: "LongMeetingName".to_string(),
        elapsed_ms: 12_000,
        level_bars: [0.4, 0.6, 0.3],
        mic_level_bars: Some([0.2, 0.5, 0.1]),
    }));
    let buf_very_narrow = render_tui_buffer(&mut st, 40, 12);
    let s_very_narrow = buffer_to_text(&buf_very_narrow)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(s_very_narrow.contains("● 00:00:12"), "got: {s_very_narrow}");
    assert!(s_very_narrow.contains("Translate"), "got: {s_very_narrow}");

    // 4. Frameless narrow footer (< 40 width) also displays "No key" / "Cost unknown".
    st.set_display_mode(DisplayMode::Translate);
    let buf_frameless = render_tui_buffer(&mut st, 36, 8);
    assert!(buffer_to_text(&buf_frameless).contains("No key"));
}

// ---- T-7: Ctrl+C always quits on onboarding & Settings; unrelated shortcuts ignored ----

#[test]
fn t7_ctrl_c_quits_and_other_shortcuts_are_ignored_in_onboarding_and_settings() {
    let t0 = Instant::now();
    let ignored_keys = [
        press(KeyCode::F(2)),
        press(KeyCode::F(3)),
        press(KeyCode::F(4)),
        press(KeyCode::F(9)),
        press(KeyCode::F(10)),
        press(KeyCode::Tab),
    ];

    // 1. LiveCaptionsMissing: F2..F10/Tab ignored, Ctrl+C quits.
    let mut ob_missing =
        OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);
    for k in ignored_keys {
        assert_eq!(
            ob_missing.handle_key(k, t0),
            (false, OnboardingAction::None)
        );
    }
    let (_, q1) = ob_missing.handle_key(ctrl('c'), t0);
    assert_eq!(q1, OnboardingAction::Quit);
    assert_eq!(ob_missing.outcome(), Some(&FirstRunOutcome::Quit));

    // 2. LiveCaptionsConsent: F2..F10/Tab ignored, Ctrl+C quits.
    let mut ob_consent = OnboardingState::new(
        LiveCaptionsAvailability::NeedsConsent,
        false,
        Theme::Plain,
        t0,
    );
    for k in ignored_keys {
        assert_eq!(
            ob_consent.handle_key(k, t0),
            (false, OnboardingAction::None)
        );
    }
    let (_, q2) = ob_consent.handle_key(ctrl('c'), t0);
    assert_eq!(q2, OnboardingAction::Quit);
    assert_eq!(ob_consent.outcome(), Some(&FirstRunOutcome::Quit));

    // 3. ApiKey step: F2..F10/Tab ignored, Ctrl+C quits.
    let mut ob_key = OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    for k in ignored_keys {
        assert_eq!(ob_key.handle_key(k, t0), (false, OnboardingAction::None));
    }
    let (_, q3) = ob_key.handle_key(ctrl('c'), t0);
    assert_eq!(q3, OnboardingAction::Quit);
    assert_eq!(ob_key.outcome(), Some(&FirstRunOutcome::Quit));

    // 4. ModelSelect step: F2..F10/Tab ignored, Ctrl+C quits.
    let mut ob_model =
        OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    let (chat, speech) = sample_catalog_models(4, 1);
    let _ = ob_model.apply_settings_update(
        &SettingsUpdate::Models {
            provider: Provider::OpenAi,
            last4: "f2a9".to_string(),
            pending: true,
            chat: chat.clone(),
            speech: speech.clone(),
        },
        t0,
    );
    for k in ignored_keys {
        assert_eq!(ob_model.handle_key(k, t0), (false, OnboardingAction::None));
    }
    let (_, q4) = ob_model.handle_key(ctrl('c'), t0);
    assert_eq!(q4, OnboardingAction::Quit);
    assert_eq!(ob_model.outcome(), Some(&FirstRunOutcome::Quit));

    // 5. Settings popup overview: F2/F3/F4/F9/F10/Tab ignored; `q` quits (`setpop-plan` 3.1);
    //    Ctrl+C is copy-only (does not quit, keep-plan 3.5).
    let mut st = TuiState::new(UtcOffset::UTC);
    st.open_settings();
    for k in [
        press(KeyCode::F(2)),
        press(KeyCode::F(3)),
        press(KeyCode::F(4)),
        press(KeyCode::F(9)),
        press(KeyCode::F(10)),
        press(KeyCode::Tab),
    ] {
        assert_eq!(st.handle_key(k, t0), (false, TuiAction::None));
    }
    assert_eq!(st.handle_key(ctrl('c'), t0), (false, TuiAction::None));
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
    // Closing popup with Esc returns to Live where `q` -> Quit as before.
    let mut st_live = TuiState::new(UtcOffset::UTC);
    st_live.open_settings();
    let _ = st_live.handle_key(press(KeyCode::Esc), t0);
    assert!(!st_live.is_settings_open());
    assert_eq!(st_live.active_tab(), ActiveTab::Live);
    assert_eq!(
        st_live.handle_key(press(KeyCode::Char('q')), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );

    // 6. Settings popup KeyInput sub-view: Tab/F2/q do not switch tabs or quit, Ctrl+C quits.
    st.settings_tab_mut().selected_row = SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::KeyInput(_)
    ));
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert!(st.is_settings_open());
    assert_eq!(
        st.handle_key(press(KeyCode::F(2)), t0),
        (false, TuiAction::None)
    );
    // Typing 'q' goes into the key buffer instead of quitting!
    let (changed_q, act_q) = st.handle_key(press(KeyCode::Char('q')), t0);
    assert!(changed_q);
    assert_eq!(act_q, TuiAction::None);
    assert_eq!(
        st.handle_key(ctrl('c'), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
}

#[test]
fn onboard_captures_all_report_renders_without_panicking() {
    let t0 = Instant::now();

    // 1. Live Captions Missing
    let mut s_missing =
        OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);
    let r_missing = buffer_to_text(&render_onboarding_buffer(&mut s_missing, 80, 12));
    assert!(r_missing.contains("Live Captions unavailable"));

    // 2. Live Captions Consent
    let mut s_consent = OnboardingState::new(
        LiveCaptionsAvailability::NeedsConsent,
        false,
        Theme::Plain,
        t0,
    );
    let _ = s_consent.on_consent_progress(
        ConsentProgress::WaitingForUser,
        t0 + Duration::from_secs(42),
    );
    let r_consent = buffer_to_text(&render_onboarding_buffer(&mut s_consent, 80, 12));
    assert!(r_consent.contains("Live Captions setup"));

    // 3. API Key
    let mut s_key = OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    assert!(s_key.handle_paste("sk-proj-samplekey1234f2a9"));
    let r_key = buffer_to_text(&render_onboarding_buffer(&mut s_key, 80, 12));
    assert!(r_key.contains("OpenAI key detected"));

    // 4. Model list (U-3)
    let (chat, speech) = sample_catalog_models(42, 9);
    let mut s_model =
        OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    let _ = s_model.apply_settings_update(
        &SettingsUpdate::Models {
            provider: Provider::OpenAi,
            last4: "f2a9".to_string(),
            pending: true,
            chat,
            speech,
        },
        t0,
    );
    for ch in "mini".chars() {
        let _ = s_model.handle_key(press(KeyCode::Char(ch)), t0);
    }
    let r_model = buffer_to_text(&render_onboarding_buffer(&mut s_model, 80, 14));
    assert!(r_model.contains("gpt-5.4-mini"));

    // 5. Settings popup (U-4 / setpop)
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.open_settings();
    st.set_exe_path_display(r"C:\Users\user\Tools\rtt\rtt.exe");
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    let mut fb = FakeSettingsBackend::with_stored_key().with_probe_latency_ms(800);
    st.set_settings_status(fb.status());
    let _ = st.apply_settings_update(SettingsUpdate::Probed {
        purpose: ModelPurpose::Translate,
        model: "gpt-5.4-mini".to_string(),
        latency_ms: 800,
    });
    let r_settings = buffer_to_text(&render_tui_buffer(&mut st, 80, 16));
    assert!(r_settings.contains(&format!("rtt {}", rtt_runtime::APP_VERSION)));
    assert!(r_settings.contains("Test 0.8s"));

    // Print only when explicitly requested via `--nocapture` for report verification.
    if std::env::var_os("RTT_PRINT_RENDERS").is_some() {
        println!("=== SCREEN 1: MISSING ===\n{r_missing}\n");
        println!("=== SCREEN 2: CONSENT ===\n{r_consent}\n");
        println!("=== SCREEN 3: API KEY ===\n{r_key}\n");
        println!("=== SCREEN 4: MODEL LIST ===\n{r_model}\n");
        println!("=== SCREEN 5: SETTINGS TAB ===\n{r_settings}\n");
    }
    let _ = fb.poll();
}

#[test]
fn pt4_and_p10_model_list_attaches_config_price_and_renders_formatted_price() {
    use std::collections::BTreeMap;
    use std::fs;
    use std::sync::Arc;
    use std::thread;

    use rtt_core::SecretText;
    use rtt_llm::catalog::{CatalogError, ModelCatalog, Probe};
    use rtt_llm::{ApiKey, KeySource, KeyStore, MemoryKeyStore};
    use rtt_runtime::assembly::prepare_assembly;
    use rtt_session::settings::CatalogOps;
    use rtt_session::SettingsController;

    struct FakeEmptyPriceCatalog;

    impl CatalogOps for FakeEmptyPriceCatalog {
        fn list_models(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
        ) -> Result<ModelCatalog, CatalogError> {
            Ok(ModelCatalog {
                chat: vec![ModelInfo {
                    id: "gpt-4o-mini".to_string(),
                    kind: ModelKind::Chat,
                    price: None,
                    suggested: true,
                }],
                speech: Vec::new(),
                other_count: 0,
            })
        }

        fn probe_model(
            &self,
            _provider: Provider,
            _base: &str,
            _key: &ApiKey,
            _model: &str,
            _purpose: ModelPurpose,
            _target: Lang,
        ) -> Result<Probe, CatalogError> {
            Ok(Probe {
                latency_ms: 100,
                extra: BTreeMap::new(),
            })
        }
    }

    let dir = std::env::temp_dir().join(format!("rtt-pt4-tui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    fs::write(
        dir.join("config.json"),
        r#"{
            "provider": "openai",
            "prices": {
                "gpt-4o-mini": {"input": 0.15, "cached_input": 0.075, "output": 0.60}
            }
        }"#,
    )
    .expect("write config.json");

    let store = Arc::new(MemoryKeyStore::new());
    let prepared = prepare_assembly(&dir, store.as_ref(), KeySource::Missing);
    let mut ctrl = SettingsController::with_catalog_ops(
        dir.clone(),
        prepared.assembly.config,
        store as Arc<dyn KeyStore>,
        KeySource::Missing,
        prepared.llm_switch,
        prepared.initial_key,
        Arc::new(FakeEmptyPriceCatalog),
    );

    ctrl.send(SettingsCommand::SubmitKey {
        key: SecretText::new("sk-pt4-test-key-1234").unwrap(),
        provider: Some(Provider::OpenAi),
        base_url: None,
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    let models_update = loop {
        let updates = ctrl.poll();
        if let Some(found) = updates
            .into_iter()
            .find(|u| matches!(u, SettingsUpdate::Models { .. }))
        {
            break found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for Models");
        thread::sleep(Duration::from_millis(10));
    };

    if let SettingsUpdate::Models { ref chat, .. } = models_update {
        assert_eq!(
            chat[0].price,
            Some(Price {
                input: 0.15,
                cached_input: 0.075,
                output: 0.60,
            })
        );
    }

    let t0 = Instant::now();
    let mut onboarding =
        OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
    let _ = onboarding.apply_settings_update(&models_update, t0);

    let buf = render_onboarding_buffer(&mut onboarding, 80, 12);
    let text = buffer_to_text(&buf);
    assert!(
        text.contains("gpt-4o-mini"),
        "expected model id in rendered picker:\n{text}"
    );
    assert!(
        text.contains("$0.15 / $0.60"),
        "expected formatted config.json price '$0.15 / $0.60' in rendered picker:\n{text}"
    );

    let _ = fs::remove_dir_all(&dir);
}
