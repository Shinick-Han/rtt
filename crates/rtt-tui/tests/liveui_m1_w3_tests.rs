//! LIVEUI M1 W3 unit and TestBackend integration tests (UT-6 in `docs/liveui-plan.md`).
//!
//! Covers Settings overview rows, Settings language inline editing, model & export destination
//! pickers, M-3 list wheel scrolling, M-8 Settings sub-view modal guard, M-9 key-input mouse
//! capture toggling, and first-run onboarding step buttons & model list interaction.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_captions::first_run::{ConsentProgress, LiveCaptionsAvailability};
use rtt_core::{
    CaptionLocale, Destination, Lang, ModelInfo, ModelKind, ModelPurpose, NotesExport, Price,
    Provider,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionCommand, SettingsBackend, SettingsCommand,
    SettingsUpdate,
};
use rtt_tui::test_support::{
    click, click_onboarding, double_click, double_click_onboarding, find_text,
    render_onboarding_to_buffer, render_to_buffer, wheel, wheel_onboarding,
};
use rtt_tui::{
    ActiveTab, FakeSettingsBackend, FirstRunOutcome, OnboardingAction, OnboardingState,
    OnboardingStep, SettingsRow, SettingsSubView, Theme, TuiAction, TuiState, DOUBLE_CLICK_MS,
    SAME_AS_TRANSLATION_LABEL, WHEEL_STEP,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn make_settings_state() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![
            CaptionLocale::EnUs,
            CaptionLocale::KoKr,
            CaptionLocale::JaJp,
        ],
        target: Lang::Ko,
    });
    st.set_active_tab(ActiveTab::Settings);
    st
}

fn fake_models(count: usize) -> Vec<ModelInfo> {
    (1..=count)
        .map(|i| ModelInfo {
            id: format!("model-{i:02}"),
            kind: ModelKind::Chat,
            price: Some(Price {
                input: 0.50,
                output: 1.50,
                cached_input: 0.25,
            }),
            suggested: i == 1,
        })
        .collect()
}

fn models_update(models: Vec<ModelInfo>) -> SettingsUpdate {
    SettingsUpdate::Models {
        provider: Provider::OpenAi,
        last4: "f2a9".to_string(),
        pending: false,
        chat: models,
        speech: Vec::new(),
    }
}

// ============================================================================
// UT-6.1: Settings overview rows — click, already-selected Enter, double-click, wheel
// ============================================================================

#[test]
fn ut6_settings_overview_click_double_click_and_wheel() {
    let t0 = Instant::now();
    let mut st = make_settings_state();
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Provider);

    let buf = render_to_buffer(&mut st, 80, 24);

    // 1. Clicking section header or version line does nothing (M-4).
    let (hdr_x, hdr_y) = find_text(&buf, "Language").expect("Language header");
    assert_eq!(click(&mut st, hdr_x, hdr_y, t0), (false, TuiAction::None));
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Provider);

    let (ver_x, ver_y) = find_text(&buf, "rtt ").expect("version line");
    assert_eq!(click(&mut st, ver_x, ver_y, t0), (false, TuiAction::None));

    // 2. Single click on unselected row ("Live notes") selects it without toggling.
    let t1 = t0 + Duration::from_secs(1);
    let (notes_x, notes_y) = find_text(&buf, "Live notes").expect("Live notes row");
    assert_eq!(
        click(&mut st, notes_x, notes_y, t1),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesEnabled);

    // 3. Clicking the already-selected row again (slow click > 400ms) acts like Enter -> toggles.
    let t2 = t1 + Duration::from_millis(DOUBLE_CLICK_MS + 100);
    assert_eq!(
        click(&mut st, notes_x, notes_y, t2),
        (
            true,
            TuiAction::Settings(SettingsCommand::SetNotesEnabled(false))
        )
    );

    // 4. Arm pending_key_remove on Key row, then clicking another row clears it (M-1).
    let t3 = t2 + Duration::from_secs(1);
    let (key_x, key_y) = find_text(&buf, "Credential Manager").expect("Key row");
    assert_eq!(click(&mut st, key_x, key_y, t3), (true, TuiAction::None));
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Key);
    let _ = st.handle_key(press(KeyCode::Delete), t3);
    assert!(st.settings_tab().pending_key_remove.is_some());

    let (reply_x, reply_y) = find_text(&buf, "Reply model").expect("Reply model row");
    assert_eq!(
        click(&mut st, reply_x, reply_y, t3),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::ReplyModel);
    assert!(st.settings_tab().pending_key_remove.is_none());

    // 5. Wheel up/down moves selection by WHEEL_STEP (3) and clamps cleanly (M-3).
    assert_eq!(WHEEL_STEP, 3);
    assert_eq!(
        wheel(&mut st, reply_x, reply_y, false, t3),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Provider); // 3 - 3 = 0
    assert_eq!(
        wheel(&mut st, reply_x, reply_y, false, t3),
        (false, TuiAction::None)
    );

    assert_eq!(
        wheel(&mut st, reply_x, reply_y, true, t3),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::ReplyModel); // 0 + 3 = 3
    assert_eq!(
        wheel(&mut st, reply_x, reply_y, true, t3),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesEnabled); // 3 + 3 = 6
    assert_eq!(
        wheel(&mut st, reply_x, reply_y, true, t3),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesExport); // clamped to 8
    assert_eq!(
        wheel(&mut st, reply_x, reply_y, true, t3),
        (false, TuiAction::None)
    );

    // 6. Double-clicking an unselected row selects and activates Enter.
    let t4 = t3 + Duration::from_secs(1);
    let buf2 = render_to_buffer(&mut st, 80, 24);
    let (tr_x, tr_y) = find_text(&buf2, "Translation model").expect("Translation model row");
    assert_eq!(
        double_click(&mut st, tr_x, tr_y, t4),
        (true, TuiAction::Settings(SettingsCommand::Refresh))
    );
    assert_eq!(st.settings_tab().selected_row, SettingsRow::TranslateModel);
    assert_eq!(
        st.settings_tab().sub_view,
        SettingsSubView::LoadingModels {
            purpose: ModelPurpose::Translate
        }
    );

    // 7. Scrolled overview on tight 52x16 viewport registers hit rows at scrolled coordinates.
    let mut narrow = make_settings_state();
    let buf_narrow1 = render_to_buffer(&mut narrow, 52, 16);
    let (prov_x, prov_y) = find_text(&buf_narrow1, "Provider").expect("Provider in 52x16");
    let _ = wheel(&mut narrow, prov_x, prov_y, true, t4); // -> ReplyModel (3)
    let _ = wheel(&mut narrow, prov_x, prov_y, true, t4); // -> NotesEnabled (6)
    let _ = wheel(&mut narrow, prov_x, prov_y, true, t4); // -> NotesExport (8)
    let buf_narrow2 = render_to_buffer(&mut narrow, 52, 16);
    assert!(narrow.settings_tab().overview_scroll_top > 0);
    let (nm_x, nm_y) = find_text(&buf_narrow2, "Notes model").expect("scrolled Notes model");
    assert_eq!(
        click(&mut narrow, nm_x, nm_y, t4 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert_eq!(narrow.settings_tab().selected_row, SettingsRow::NotesModel);
}

// ============================================================================
// UT-6.2: Settings language inline editing — value click = Right, arrows, M-8 modal
// ============================================================================

#[test]
fn ut6_settings_lang_edit_value_click_arrows_and_m8_modal() {
    let t0 = Instant::now();
    let mut st = make_settings_state();

    // Open LangEdit on Caption language by double-clicking it.
    let buf0 = render_to_buffer(&mut st, 80, 24);
    let (cap_x, cap_y) = find_text(&buf0, "Caption language").expect("Caption language row");
    assert_eq!(
        double_click(&mut st, cap_x, cap_y, t0),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit {
            selected_caption: Some(CaptionLocale::EnUs),
            ..
        }
    ));

    // Clicking the value ("English (US)") acts like Right -> KoKr.
    let t1 = t0 + Duration::from_secs(1);
    let buf1 = render_to_buffer(&mut st, 80, 24);
    let (val_x, val_y) = find_text(&buf1, "English (US)").expect("Caption value");
    assert_eq!(click(&mut st, val_x, val_y, t1), (true, TuiAction::None));
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit {
            selected_caption: Some(CaptionLocale::KoKr),
            ..
        }
    ));

    // Clicking → cycles forward again (KoKr -> JaJp); clicking ← cycles back (JaJp -> KoKr).
    let buf2 = render_to_buffer(&mut st, 80, 24);
    let (right_x, right_y) = find_text(&buf2, "→").expect("Right arrow");
    let (left_x, left_y) = find_text(&buf2, "←").expect("Left arrow");
    assert_eq!(
        click(&mut st, right_x, right_y, t1 + Duration::from_millis(50)),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit {
            selected_caption: Some(CaptionLocale::JaJp),
            ..
        }
    ));
    assert_eq!(
        click(&mut st, left_x, left_y, t1 + Duration::from_millis(100)),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit {
            selected_caption: Some(CaptionLocale::KoKr),
            ..
        }
    ));

    // Wheel on LangEdit value does nothing (4.1 table: wheel is —).
    let buf3 = render_to_buffer(&mut st, 80, 24);
    let (ko_x, ko_y) = find_text(&buf3, "Korean").expect("Korean value");
    assert_eq!(
        wheel(&mut st, ko_x, ko_y, true, t1),
        (false, TuiAction::None)
    );

    // M-8: Clicking another Settings row or top-border tab is ignored while in LangEdit.
    let (prov_x, prov_y) = find_text(&buf3, "Provider").expect("Provider row");
    assert_eq!(click(&mut st, prov_x, prov_y, t1), (false, TuiAction::None));
    let (live_x, live_y) = find_text(&buf3, "Live").expect("Live tab");
    assert_eq!(click(&mut st, live_x, live_y, t1), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Settings);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit { .. }
    ));

    // Confirm caption edit with Enter -> emits SetCaptionLocale(KoKr) and returns to Overview.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t1),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Repeat value click for Translate to (TargetLang).
    let t2 = t1 + Duration::from_secs(1);
    let buf4 = render_to_buffer(&mut st, 80, 24);
    let (tgt_x, tgt_y) = find_text(&buf4, "Translate to").expect("Translate to row");
    assert_eq!(
        double_click(&mut st, tgt_x, tgt_y, t2),
        (true, TuiAction::None)
    );
    let buf5 = render_to_buffer(&mut st, 80, 24);
    let (tval_x, tval_y) = find_text(&buf5, "Korean").expect("Target value");
    assert_eq!(
        click(&mut st, tval_x, tval_y, t2 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::LangEdit {
            selected_target: Lang::Ja,
            ..
        }
    ));
}

// ============================================================================
// UT-6.3: Settings ModelPicker (inline & full-pane Notes) — click, double-click, wheel, hints, M-8
// ============================================================================

#[test]
fn ut6_settings_model_picker_click_double_click_wheel_hints_and_m8() {
    let t0 = Instant::now();
    let mut st = make_settings_state();

    // Open inline Translate model picker.
    let buf0 = render_to_buffer(&mut st, 80, 24);
    let (tr_x, tr_y) = find_text(&buf0, "Translation model").expect("Translation model row");
    let _ = double_click(&mut st, tr_x, tr_y, t0);
    let _ = st.apply_settings_update(models_update(fake_models(8)));
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ModelPicker(_)
    ));

    let buf1 = render_to_buffer(&mut st, 80, 24);

    // M-8: Clicking background Provider row or top-border Live tab is blocked.
    let (prov_x, prov_y) = find_text(&buf1, "Provider").expect("Provider above picker");
    assert_eq!(click(&mut st, prov_x, prov_y, t0), (false, TuiAction::None));
    let (live_x, live_y) = find_text(&buf1, "Live").expect("Live tab");
    assert_eq!(click(&mut st, live_x, live_y, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Settings);

    // Single click selects model-03 (index 2) without starting a probe.
    let t1 = t0 + Duration::from_secs(1);
    let (m3_x, m3_y) = find_text(&buf1, "model-03").expect("model-03 row");
    assert_eq!(click(&mut st, m3_x, m3_y, t1), (true, TuiAction::None));
    if let SettingsSubView::ModelPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 2);
        assert!(!picker.is_busy());
    } else {
        panic!("expected ModelPicker");
    }

    // Slow second click on already-selected model-03 is a no-op (pickers require double-click).
    let t2 = t1 + Duration::from_millis(DOUBLE_CLICK_MS + 100);
    assert_eq!(click(&mut st, m3_x, m3_y, t2), (false, TuiAction::None));

    // Wheel down moves by WHEEL_STEP (3): 2 -> 5.
    assert_eq!(
        wheel(&mut st, m3_x, m3_y, true, t2),
        (true, TuiAction::None)
    );
    if let SettingsSubView::ModelPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 5);
    } else {
        panic!("expected ModelPicker");
    }

    // Wheel up moves back by 3: 5 -> 2.
    assert_eq!(
        wheel(&mut st, m3_x, m3_y, false, t2),
        (true, TuiAction::None)
    );
    if let SettingsSubView::ModelPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 2);
    } else {
        panic!("expected ModelPicker");
    }

    // Double-click on unselected model-04 selects it and sends Choose command.
    let t3 = t2 + Duration::from_secs(1);
    let buf2 = render_to_buffer(&mut st, 80, 24);
    let (m4_x, m4_y) = find_text(&buf2, "model-04").expect("model-04 row");
    assert_eq!(
        double_click(&mut st, m4_x, m4_y, t3),
        (
            true,
            TuiAction::Settings(SettingsCommand::Choose {
                purpose: ModelPurpose::Translate,
                model: "model-04".to_string(),
            })
        )
    );

    // While probing (busy), clicking or wheeling model rows is ignored.
    let t4 = t3 + Duration::from_secs(1);
    let buf3 = render_to_buffer(&mut st, 80, 24);
    let (m2_x, m2_y) = find_text(&buf3, "model-02").expect("model-02 while busy");
    assert_eq!(click(&mut st, m2_x, m2_y, t4), (false, TuiAction::None));
    assert_eq!(
        wheel(&mut st, m2_x, m2_y, true, t4),
        (false, TuiAction::None)
    );

    // Inline hint button "Esc Close" cancels and closes picker back to Overview.
    let (esc_x, esc_y) = find_text(&buf3, "Esc Close").expect("Esc Close hint");
    assert_eq!(
        click(&mut st, esc_x, esc_y, t4),
        (true, TuiAction::Settings(SettingsCommand::Cancel))
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Full-pane Notes model picker includes "Same as translation" at index 0.
    let t5 = t4 + Duration::from_secs(1);
    let buf4 = render_to_buffer(&mut st, 80, 24);
    let (nm_x, nm_y) = find_text(&buf4, "Notes model").expect("Notes model row");
    let _ = double_click(&mut st, nm_x, nm_y, t5);
    let _ = st.apply_settings_update(models_update(fake_models(4)));
    let buf5 = render_to_buffer(&mut st, 80, 24);

    let (m2n_x, m2n_y) = find_text(&buf5, "model-02").expect("notes model-02");
    assert_eq!(
        click(&mut st, m2n_x, m2n_y, t5 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    if let SettingsSubView::ModelPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 2); // 0 = Same as translation, 1 = model-01, 2 = model-02
    } else {
        panic!("expected Notes ModelPicker");
    }

    let (same_x, same_y) =
        find_text(&buf5, SAME_AS_TRANSLATION_LABEL).expect("Same as translation row");
    assert_eq!(
        double_click(&mut st, same_x, same_y, t5 + Duration::from_secs(2)),
        (
            true,
            TuiAction::Settings(SettingsCommand::Choose {
                purpose: ModelPurpose::Notes,
                model: String::new(),
            })
        )
    );
}

// ============================================================================
// UT-6.4: Settings DestinationPicker — click, double-click, wheel, problem line, M-8
// ============================================================================

#[test]
fn ut6_settings_destination_picker_click_double_click_wheel_problems_and_m8() {
    let t0 = Instant::now();
    let mut st = make_settings_state();

    let buf0 = render_to_buffer(&mut st, 80, 24);
    let (exp_x, exp_y) = find_text(&buf0, "Export to").expect("Export to row");
    assert_eq!(
        double_click(&mut st, exp_x, exp_y, t0),
        (true, TuiAction::Settings(SettingsCommand::ListDestinations))
    );
    assert_eq!(
        st.settings_tab().sub_view,
        SettingsSubView::LoadingDestinations
    );

    let destinations = vec![
        Destination {
            export: NotesExport::Obsidian {
                vault: "alpha".to_string(),
                vault_name: "Alpha".to_string(),
                folder: "RTT".to_string(),
            },
            label: "Obsidian · Alpha".to_string(),
        },
        Destination {
            export: NotesExport::Obsidian {
                vault: "beta".to_string(),
                vault_name: "Beta".to_string(),
                folder: "RTT".to_string(),
            },
            label: "Obsidian · Beta".to_string(),
        },
        Destination {
            export: NotesExport::Obsidian {
                vault: "gamma".to_string(),
                vault_name: "Gamma".to_string(),
                folder: "RTT".to_string(),
            },
            label: "Obsidian · Gamma".to_string(),
        },
        Destination {
            export: NotesExport::Obsidian {
                vault: "delta".to_string(),
                vault_name: "Delta".to_string(),
                folder: "RTT".to_string(),
            },
            label: "Obsidian · Delta".to_string(),
        },
    ];
    let _ = st.apply_settings_update(SettingsUpdate::Destinations {
        items: destinations,
        problems: vec!["SampleVault: folder is read-only".to_string()],
    });
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::DestinationPicker(_)
    ));

    let buf1 = render_to_buffer(&mut st, 80, 24);

    // M-8: Clicking top-border Live tab is blocked.
    let (live_x, live_y) = find_text(&buf1, "Live").expect("Live tab");
    assert_eq!(click(&mut st, live_x, live_y, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Settings);

    // Clicking muted problem line does nothing (never selectable).
    let (prob_x, prob_y) = find_text(&buf1, "SampleVault").expect("problem line");
    assert_eq!(click(&mut st, prob_x, prob_y, t0), (false, TuiAction::None));

    // Single click selects "Obsidian · Beta" (index 2: 0=Off, 1=Alpha, 2=Beta).
    let t1 = t0 + Duration::from_secs(1);
    let (beta_x, beta_y) = find_text(&buf1, "Obsidian · Beta").expect("Beta row");
    assert_eq!(click(&mut st, beta_x, beta_y, t1), (true, TuiAction::None));
    if let SettingsSubView::DestinationPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 2);
    } else {
        panic!("expected DestinationPicker");
    }

    // Wheel down by 3 clamps to index 4 (Delta); wheel up by 3 moves to index 1 (Alpha).
    assert_eq!(
        wheel(&mut st, beta_x, beta_y, true, t1),
        (true, TuiAction::None)
    );
    if let SettingsSubView::DestinationPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 4);
    } else {
        panic!("expected DestinationPicker");
    }
    assert_eq!(
        wheel(&mut st, beta_x, beta_y, false, t1),
        (true, TuiAction::None)
    );
    if let SettingsSubView::DestinationPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 1);
    } else {
        panic!("expected DestinationPicker");
    }

    // Double-clicking "Obsidian · Gamma" confirms and returns to Overview.
    let t2 = t1 + Duration::from_secs(1);
    let (gamma_x, gamma_y) = find_text(&buf1, "Obsidian · Gamma").expect("Gamma row");
    assert_eq!(
        double_click(&mut st, gamma_x, gamma_y, t2),
        (
            true,
            TuiAction::Settings(SettingsCommand::SetExport(NotesExport::Obsidian {
                vault: "gamma".to_string(),
                vault_name: "Gamma".to_string(),
                folder: "RTT".to_string(),
            }))
        )
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
}

// ============================================================================
// UT-6.5: M-9 key-input mouse capture toggle (Settings & Onboarding)
// ============================================================================

#[test]
fn ut6_m9_key_input_mouse_capture_toggle_settings_and_onboarding() {
    let t0 = Instant::now();

    // 1. Settings: Overview (true) -> click Provider -> KeyInput (false) -> ModelPicker (true) -> Overview (true).
    let mut st = make_settings_state();
    assert!(st.wants_mouse_capture());
    let buf0 = render_to_buffer(&mut st, 80, 24);
    let (prov_x, prov_y) = find_text(&buf0, "Provider").expect("Provider row");
    // Provider is already selected, so one click opens KeyInput.
    assert_eq!(click(&mut st, prov_x, prov_y, t0), (true, TuiAction::None));
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::KeyInput(_)
    ));
    assert!(!st.wants_mouse_capture());

    // M-8 while in KeyInput: top-border tabs remain blocked.
    let buf1 = render_to_buffer(&mut st, 80, 24);
    let (live_x, live_y) = find_text(&buf1, "Live").expect("Live tab");
    assert_eq!(click(&mut st, live_x, live_y, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Settings);

    // Receiving Models transitions KeyInput -> ModelPicker and re-enables mouse capture.
    let _ = st.apply_settings_update(models_update(fake_models(2)));
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ModelPicker(_)
    ));
    assert!(st.wants_mouse_capture());

    // Returning to Overview keeps mouse capture on; disabling mouse config forces it off.
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
    assert!(st.wants_mouse_capture());
    st.set_mouse_enabled(false);
    assert!(!st.wants_mouse_capture());
    let _ = render_to_buffer(&mut st, 80, 24);
    assert!(st.hit_map().is_empty());

    // 2. Onboarding: LiveCaptionsMissing (true) -> ApiKey (false) -> ModelSelect (true) -> ApiKey (false).
    let mut ob = OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Dark, t0);
    assert!(ob.wants_mouse_capture());
    let ob_buf0 = render_onboarding_to_buffer(&mut ob, 80, 24);
    let (cont_x, cont_y) = find_text(&ob_buf0, "Enter Continue").expect("Enter Continue");
    assert_eq!(
        click_onboarding(&mut ob, cont_x, cont_y, t0),
        (true, OnboardingAction::None)
    );
    assert!(matches!(ob.step(), OnboardingStep::ApiKey(_)));
    assert!(!ob.wants_mouse_capture());

    let _ = ob.apply_settings_update(&models_update(fake_models(2)), t0);
    assert!(matches!(ob.step(), OnboardingStep::ModelSelect(_)));
    assert!(ob.wants_mouse_capture());

    let ob_buf1 = render_onboarding_to_buffer(&mut ob, 80, 24);
    let (close_x, close_y) = find_text(&ob_buf1, "Esc Close").expect("Esc Close");
    assert_eq!(
        click_onboarding(&mut ob, close_x, close_y, t0),
        (true, OnboardingAction::Settings(SettingsCommand::Cancel))
    );
    assert!(matches!(ob.step(), OnboardingStep::ApiKey(_)));
    assert!(!ob.wants_mouse_capture());
}

// ============================================================================
// UT-6.6: Onboarding step buttons & ModelSelect click / double-click / wheel
// ============================================================================

#[test]
fn ut6_onboarding_steps_buttons_and_model_list_mouse() {
    let t0 = Instant::now();

    // 1. LiveCaptionsMissing with existing key -> click Enter Continue -> Done(Proceed).
    let mut ob_miss =
        OnboardingState::new(LiveCaptionsAvailability::Missing, true, Theme::Dark, t0);
    let buf_miss = render_onboarding_to_buffer(&mut ob_miss, 80, 24);
    let (cont_x, cont_y) = find_text(&buf_miss, "Continue").expect("Continue button");
    assert_eq!(
        click_onboarding(&mut ob_miss, cont_x, cont_y, t0),
        (true, OnboardingAction::None)
    );
    assert!(matches!(
        ob_miss.outcome(),
        Some(FirstRunOutcome::Proceed {
            record_only: true,
            ..
        })
    ));

    // 2. LiveCaptionsConsent Closed -> click Enter Reopen emits StartConsent; Esc Skip advances.
    let mut ob_con = OnboardingState::new(
        LiveCaptionsAvailability::NeedsConsent,
        false,
        Theme::Dark,
        t0,
    );
    let _ = ob_con.on_consent_progress(ConsentProgress::Closed, t0);
    let buf_con = render_onboarding_to_buffer(&mut ob_con, 80, 24);
    let (reopen_x, reopen_y) = find_text(&buf_con, "Reopen").expect("Reopen button");
    assert_eq!(
        click_onboarding(&mut ob_con, reopen_x, reopen_y, t0),
        (true, OnboardingAction::StartConsent)
    );
    let buf_con2 = render_onboarding_to_buffer(&mut ob_con, 80, 24);
    let (skip_x, skip_y) = find_text(&buf_con2, "Skip").expect("Skip button");
    assert_eq!(
        click_onboarding(&mut ob_con, skip_x, skip_y, t0),
        (true, OnboardingAction::FinishConsent)
    );
    assert!(matches!(ob_con.step(), OnboardingStep::ApiKey(_)));

    // 3. Onboarding ModelSelect: click selects, wheel moves by 3, double-click probes.
    let mut ob = OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Dark, t0);
    let _ = ob.apply_settings_update(&models_update(fake_models(7)), t0);
    assert!(matches!(ob.step(), OnboardingStep::ModelSelect(_)));

    let buf1 = render_onboarding_to_buffer(&mut ob, 80, 24);
    let (m4_x, m4_y) = find_text(&buf1, "model-04").expect("model-04 in onboarding");
    assert_eq!(
        click_onboarding(&mut ob, m4_x, m4_y, t0),
        (true, OnboardingAction::None)
    );
    if let OnboardingStep::ModelSelect(ref picker) = ob.step() {
        assert_eq!(picker.selected(), 3);
        assert!(!picker.is_busy());
    } else {
        panic!("expected ModelSelect");
    }

    // Slow click on already-selected model-04 does not trigger probe.
    let t1 = t0 + Duration::from_millis(DOUBLE_CLICK_MS + 100);
    assert_eq!(
        click_onboarding(&mut ob, m4_x, m4_y, t1),
        (false, OnboardingAction::None)
    );

    // Wheel down by 3: 3 -> 6; wheel up by 3: 6 -> 3.
    assert_eq!(
        wheel_onboarding(&mut ob, m4_x, m4_y, true, t1),
        (true, OnboardingAction::None)
    );
    if let OnboardingStep::ModelSelect(ref picker) = ob.step() {
        assert_eq!(picker.selected(), 6);
    } else {
        panic!("expected ModelSelect");
    }
    assert_eq!(
        wheel_onboarding(&mut ob, m4_x, m4_y, false, t1),
        (true, OnboardingAction::None)
    );
    if let OnboardingStep::ModelSelect(ref picker) = ob.step() {
        assert_eq!(picker.selected(), 3);
    } else {
        panic!("expected ModelSelect");
    }

    // Double-click model-05 selects and sends Choose for Translate.
    let t2 = t1 + Duration::from_secs(1);
    let buf2 = render_onboarding_to_buffer(&mut ob, 80, 24);
    let (m5_x, m5_y) = find_text(&buf2, "model-05").expect("model-05 in onboarding");
    assert_eq!(
        double_click_onboarding(&mut ob, m5_x, m5_y, t2),
        (
            true,
            OnboardingAction::Settings(SettingsCommand::Choose {
                purpose: ModelPurpose::Translate,
                model: "model-05".to_string(),
            })
        )
    );

    // While probing (busy), clicking or wheeling model rows does nothing.
    let t3 = t2 + Duration::from_secs(1);
    let buf3 = render_onboarding_to_buffer(&mut ob, 80, 24);
    let (m2_x, m2_y) = find_text(&buf3, "model-02").expect("model-02 while busy");
    assert_eq!(
        click_onboarding(&mut ob, m2_x, m2_y, t3),
        (false, OnboardingAction::None)
    );
    assert_eq!(
        wheel_onboarding(&mut ob, m2_x, m2_y, true, t3),
        (false, OnboardingAction::None)
    );
}
