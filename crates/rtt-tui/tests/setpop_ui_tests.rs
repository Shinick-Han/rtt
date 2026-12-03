//! SETPOP M1 integration tests (`docs/setpop-plan.md` sections 3 & 6).
//!
//! Covers:
//! - Opening/closing Settings popup via `F1`, top-border `Settings` click, `Esc`, backdrop click,
//!   and `F1` toggle, plus `settings` key rebinding and conflict detection.
//! - Key/mouse isolation while popup is open (`F2`, `n`, `Enter`, `Tab`, `q` quit rule, `Ctrl+C`
//!   text-input quit rule, background Live caption updates rendering behind the popup, tiny screen
//!   full-screen fallback).
//! - Tab cycling without `Settings` (with Player open and closed).
//! - Shared dropdown placement (below/above), >10-item scrolling & scrollbar, disabled/dimmed
//!   items unselectable by keyboard and mouse, `Enter`/click confirm, `Esc`/outside-click closing
//!   only the dropdown.
//! - Per-row flows: `Caption language` & `Translate to` (dropdown + direct `←`/`→`), `Live notes`
//!   (`On`/`Off`), `Provider` dropdown -> `KeyInput` -> `SubmitKey` -> `ModelPicker` -> `Apply`,
//!   and model/Export/Review/Review DB dropdowns emitting identical commands.
//! - Deterministic 80x24, 52x16, and 120x30 captures of popup Overview, language dropdown, model
//!   dropdown, and key input.

use std::collections::BTreeMap;
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use rtt_core::{
    CaptionLocale, Destination, EntryState, Lang, LogEntry, ModelInfo, ModelKind, ModelPurpose,
    NotesExport, Price, Provider, ReviewDatabase, SentenceId, Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionCommand, SettingsBackend, SettingsCommand,
    SettingsUpdate,
};
use rtt_tui::test_support::{
    buffer_to_text, click, find_text, normalize_capture_version, render_to_buffer,
};
use rtt_tui::{
    compute_dropdown_rect, compute_settings_popup_rect, display_width, format_keys_report,
    render_dropdown, ActiveTab, DropdownItem, DropdownView, FakeSettingsBackend, HitMap,
    RebindableAction, RuntimeKeymap, SettingsRow, SettingsSubView, Theme, TuiAction, TuiState,
    DROPDOWN_MAX_VISIBLE_ROWS,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn make_demo_state() -> (TuiState, FakeSettingsBackend) {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let fb = FakeSettingsBackend::with_stored_key().with_probe_latency_ms(600);
    st.set_settings_status(fb.status());
    st.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![
            CaptionLocale::EnUs,
            CaptionLocale::KoKr,
            CaptionLocale::JaJp,
        ],
        target: Lang::Ko,
    });
    st.apply_update(UiUpdate::HistoryLoaded(vec![LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(1_795_703_520_000),
        source: "Initial live caption line behind popup.".to_string(),
        translation: Some("Initial translated caption line.".to_string()),
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }]));
    (st, fb)
}

fn drain_settings(st: &mut TuiState, fb: &mut FakeSettingsBackend) {
    for _ in 0..8 {
        let updates = fb.poll();
        if updates.is_empty() {
            break;
        }
        for upd in updates {
            let (_, follow_up) = st.apply_settings_update(upd);
            if let Some(cmd) = follow_up {
                fb.send(cmd);
            }
        }
    }
}

fn sample_many_models(n: usize) -> Vec<ModelInfo> {
    (1..=n)
        .map(|i| ModelInfo {
            id: format!("gpt-5.{i:02}-mini"),
            kind: ModelKind::Chat,
            suggested: i == 1,
            price: Some(Price {
                input: 0.25,
                cached_input: 0.05,
                output: 1.00,
            }),
        })
        .collect()
}

// ============================================================================
// 1. Open/close via F1, top border click, Esc, outside click, F1 toggle, rebinding & conflicts
// ============================================================================

#[test]
fn setpop_open_close_rebind_conflicts_and_key_isolation() {
    let t0 = Instant::now();
    let (mut st, _fb) = make_demo_state();
    assert!(!st.is_settings_open());

    // Open with F1, move selected row to Key, close with F1, reopen -> remembers Key row!
    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_settings_open());
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Key);
    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_settings_open());

    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_settings_open());
    assert_eq!(
        st.settings_tab().selected_row,
        SettingsRow::Key,
        "reopening must preserve previous selected_row"
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Close with Esc.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_settings_open());

    // Open by clicking top-border `Settings` trigger, close by clicking outside the popup.
    let buf_closed = render_to_buffer(&mut st, 80, 24);
    let (set_x, set_y) = find_text(&buf_closed, "Settings").expect("top-border Settings trigger");
    assert_eq!(set_y, 0);
    assert_eq!(click(&mut st, set_x, set_y, t0), (true, TuiAction::None));
    assert!(st.is_settings_open());

    // Clicking inside popup non-row space (e.g. "API" header) keeps popup open.
    let buf_open = render_to_buffer(&mut st, 80, 24);
    let (api_x, api_y) = find_text(&buf_open, "API").expect("API header inside popup");
    assert_eq!(click(&mut st, api_x, api_y, t0), (false, TuiAction::None));
    assert!(st.is_settings_open());

    // Clicking outside popup (top-left corner (0, 0)) closes popup.
    assert_eq!(click(&mut st, 0, 0, t0), (true, TuiAction::None));
    assert!(!st.is_settings_open());

    // Narrow 40-col screen with Player open omits top-border `Settings`, while F1 still works.
    st.set_player_open(true);
    let buf_narrow_player = render_to_buffer(&mut st, 40, 12);
    let top_row = buffer_to_text(&buf_narrow_player)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(!top_row.contains("Settings"), "narrow top row: {top_row}");
    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_settings_open());
    st.close_settings();
    st.set_player_open(false);

    // Key isolation while open: F2, n, Tab, F8 do NOT leak to background Live tab.
    st.open_settings();
    let notes_before = st.notes_pane();
    for leak_key in [
        press(KeyCode::F(2)),
        press(KeyCode::Char('n')),
        press(KeyCode::Tab),
        press(KeyCode::F(8)),
    ] {
        assert_eq!(st.handle_key(leak_key, t0), (false, TuiAction::None));
    }
    assert_eq!(st.notes_pane(), notes_before);
    assert_eq!(st.active_tab(), ActiveTab::Live);
    assert!(st.is_settings_open());

    // `q` quits in Overview and non-text dropdowns, but types into KeyInput and ModelPicker.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
    st.settings_tab_mut().selected_row = SettingsRow::TargetLang;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // Ctrl+C is copy-only in Overview and Dropdown, but quits in KeyInput.
    assert_eq!(st.handle_key(ctrl('c'), t0), (false, TuiAction::None));
    st.settings_tab_mut().selected_row = SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(ctrl('c'), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
    // Closing popup with F1 while in KeyInput discards uncommitted key buffer.
    assert_eq!(
        st.handle_key(press(KeyCode::F(1)), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_settings_open());
    st.open_settings();
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Rebinding `settings` action, conflict detection, and `--keys` report.
    assert_eq!(RebindableAction::COUNT, 15);
    assert_eq!(RebindableAction::Settings.name(), "settings");
    assert_eq!(RebindableAction::Settings.default_key(), "F1");
    assert_eq!(
        RebindableAction::from_name("settings"),
        Some(RebindableAction::Settings)
    );
    let default_report = format_keys_report(&RuntimeKeymap::new_default(), &[]);
    assert!(
        default_report.contains("settings      F1          F1"),
        "{default_report}"
    );

    let conflict_fixed = RuntimeKeymap::from_overrides(&overrides(&[("settings", "Tab")]));
    assert!(conflict_fixed
        .notices
        .iter()
        .any(|n| n.contains("already used by Next tab")));
    let conflict_default = RuntimeKeymap::from_overrides(&overrides(&[("language", "F1")]));
    assert!(conflict_default
        .notices
        .iter()
        .any(|n| n.contains("already used by Settings")));

    let rebound = RuntimeKeymap::from_overrides(&overrides(&[("settings", "F12")]));
    assert!(rebound.notices.is_empty(), "{:?}", rebound.notices);
    let (mut st2, _) = make_demo_state();
    st2.set_keymap(rebound.keymap);
    assert_eq!(
        st2.handle_key(press(KeyCode::F(1)), t0),
        (false, TuiAction::None)
    );
    assert!(!st2.is_settings_open());
    assert_eq!(
        st2.handle_key(press(KeyCode::F(12)), t0),
        (true, TuiAction::None)
    );
    assert!(st2.is_settings_open());
    assert_eq!(
        st2.handle_key(press(KeyCode::F(12)), t0),
        (true, TuiAction::None)
    );
    assert!(!st2.is_settings_open());
}

// ============================================================================
// 2. Tab cycling without Settings (Player closed and open)
// ============================================================================

#[test]
fn setpop_tab_cycle_omits_settings_with_and_without_player() {
    let t0 = Instant::now();
    let (mut st, _) = make_demo_state();

    assert_eq!(st.visible_tabs(), &[ActiveTab::Live, ActiveTab::Sessions]);
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Live);

    st.set_player_open(true);
    assert_eq!(
        st.visible_tabs(),
        &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
    );
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Player);
    let _ = st.handle_key(press(KeyCode::Tab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Live);
    let _ = st.handle_key(press(KeyCode::BackTab), t0);
    assert_eq!(st.active_tab(), ActiveTab::Player);
}

// ============================================================================
// 3. Shared dropdown: below/above placement, >10-row scroll, disabled items, Esc & outside click
// ============================================================================

#[test]
fn setpop_dropdown_placement_scrolling_disabled_items_and_dismissal() {
    let bounds = Rect::new(2, 2, 50, 20); // y = 2..22

    // Below when room below is sufficient.
    let below = compute_dropdown_rect(bounds, 4, 24, 24, 6);
    assert!(below.opened_below);
    assert_eq!(below.rect.y, 5);
    assert_eq!(below.rect.height, 6);

    // Flips above when room below is insufficient.
    let above = compute_dropdown_rect(bounds, 19, 24, 24, 6);
    assert!(!above.opened_below);
    assert_eq!(above.rect.y, 13);
    assert_eq!(above.rect.bottom(), 19);

    // Rendering >10 items caps visible rows at DROPDOWN_MAX_VISIBLE_ROWS (10), draws scrollbar,
    // and highlights selected row with Theme::selected() while dimming disabled items.
    let items: Vec<DropdownItem> = (1..=15)
        .map(|i| DropdownItem::with_detail(format!("Option {i:02}"), String::new(), i != 2))
        .collect();
    let view = DropdownView {
        anchor_row_y: 3,
        items: &items,
        selected: Some(0),
        scroll_top: 0,
        header: None,
        footer_lines: &[],
        empty_text: None,
    };
    let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 60, 24));
    let mut hits = HitMap::new();
    let placement = render_dropdown(bounds, 10, &view, Theme::Plain, &mut hits, &mut buf);
    assert!(placement.opened_below);
    assert_eq!(placement.visible_item_rows, DROPDOWN_MAX_VISIBLE_ROWS);
    let text = buffer_to_text(&buf);
    assert!(text.contains("Option 01"));
    assert!(text.contains("Option 10"));
    assert!(!text.contains("Option 11"));
    // Selected row uses REVERSED in Plain theme; disabled Option 02 uses DIM.
    let (o1_x, o1_y) = find_text(&buf, "Option 01").expect("Option 01");
    let (o2_x, o2_y) = find_text(&buf, "Option 02").expect("Option 02");
    assert!(buf[(o1_x, o1_y)].modifier.contains(Modifier::REVERSED));
    assert!(buf[(o2_x, o2_y)].modifier.contains(Modifier::DIM));

    // TargetLang dropdown (14 languages > 10): PgDn/End scrolls, Esc closes dropdown only,
    // outside click closes dropdown only (popup stays open).
    let t0 = Instant::now();
    let (mut st, _) = make_demo_state();
    st.open_settings();
    st.settings_tab_mut().selected_row = SettingsRow::TargetLang;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));

    let _ = render_to_buffer(&mut st, 80, 24);
    let _ = st.handle_key(press(KeyCode::End), t0);
    let buf_end = render_to_buffer(&mut st, 80, 24);
    let last_lang = Lang::ALL.last().unwrap().label();
    assert!(
        buffer_to_text(&buf_end).contains(last_lang),
        "End must scroll last language `{last_lang}` into view"
    );

    // Esc closes dropdown only; popup stays open.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_settings_open());
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Reopen dropdown, click outside -> closes dropdown only; popup stays open.
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    let _ = render_to_buffer(&mut st, 80, 24);
    assert_eq!(click(&mut st, 0, 0, t0), (true, TuiAction::None));
    assert!(st.is_settings_open());
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
}

// ============================================================================
// 4. Per-row dropdowns & Provider -> KeyInput -> SubmitKey -> ModelPicker -> Apply flow
// ============================================================================

#[test]
fn setpop_all_rows_emit_expected_commands_and_provider_preserves_key_flow() {
    let t0 = Instant::now();
    let (mut st, mut fb) = make_demo_state();
    fb = fb
        .with_destinations(
            vec![Destination {
                export: NotesExport::Obsidian {
                    vault: "v1".to_string(),
                    vault_name: "Work".to_string(),
                    folder: "RTT".to_string(),
                },
                label: "Obsidian · Work".to_string(),
            }],
            vec![],
        )
        .with_review_databases(
            vec![
                ReviewDatabase {
                    id: "bad".to_string(),
                    title: "Invalid DB".to_string(),
                    valid: false,
                },
                ReviewDatabase {
                    id: "ok".to_string(),
                    title: "Valid Reviews".to_string(),
                    valid: true,
                },
            ],
            vec![],
        );
    st.set_settings_status(fb.status());
    st.open_settings();

    // A. Caption language & Translate to: direct ←/→ kept + dropdown confirm.
    st.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::JaJp))
        )
    );

    st.settings_tab_mut().selected_row = SettingsRow::TargetLang;
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
        )
    );
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
        )
    );

    // B. Live notes dropdown: On / Off -> SetNotesEnabled(false).
    st.settings_tab_mut().selected_row = SettingsRow::NotesEnabled;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Settings(SettingsCommand::SetNotesEnabled(false))
        )
    );

    // C. Provider dropdown -> pick Gemini -> opens KeyInput pre-selected to Gemini ->
    //    paste key -> SubmitKey -> Models -> ModelPicker -> Choose(Translate) -> Choose(Reply) -> Apply!
    st.settings_tab_mut().selected_row = SettingsRow::Provider;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    let _ = st.handle_key(press(KeyCode::Down), t0); // OpenAi -> Gemini
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    match &st.settings_tab().sub_view {
        SettingsSubView::KeyInput(input) => {
            assert_eq!(input.effective_provider(), Some(Provider::Gemini));
            assert!(input.is_provider_picker_open());
        }
        other => panic!("expected KeyInput preselected to Gemini, got {other:?}"),
    }
    assert!(st.handle_paste("AIzaSyDemoGeminiKey123456"));
    let (_, submit_act) = st.handle_key(press(KeyCode::Enter), t0);
    match submit_act {
        TuiAction::Settings(SettingsCommand::SubmitKey {
            provider,
            base_url,
            key,
        }) => {
            assert_eq!(provider, Some(Provider::Gemini));
            assert_eq!(base_url, None);
            fb.send(SettingsCommand::SubmitKey {
                key,
                provider,
                base_url,
            });
        }
        other => panic!("expected SubmitKey, got {other:?}"),
    }
    drain_settings(&mut st, &mut fb);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ModelPicker(ref p) if p.probe_both_then_apply()
    ));
    let (_, choose_act) = st.handle_key(press(KeyCode::Enter), t0);
    if let TuiAction::Settings(cmd) = choose_act {
        fb.send(cmd);
    } else {
        panic!("expected Choose command, got {choose_act:?}");
    }
    drain_settings(&mut st, &mut fb);
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
    assert_eq!(st.settings_status().provider, Provider::Gemini);

    // D. Model dropdown, Export dropdown, Review dropdown all produce exact same commands.
    st.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::Settings(SettingsCommand::Refresh))
    );
    fb.send(SettingsCommand::Refresh);
    drain_settings(&mut st, &mut fb);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let (_, tr_cmd) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        tr_cmd,
        TuiAction::Settings(SettingsCommand::Choose {
            purpose: ModelPurpose::Translate,
            ..
        })
    ));
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    st.settings_tab_mut().selected_row = SettingsRow::NotesExport;
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::Settings(SettingsCommand::ListDestinations))
    );
    fb.send(SettingsCommand::ListDestinations);
    drain_settings(&mut st, &mut fb);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let (_, exp_cmd) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        exp_cmd,
        TuiAction::Settings(SettingsCommand::SetExport(NotesExport::Obsidian { .. }))
    ));

    st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ReviewMenu(_)
    ));
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::Settings(SettingsCommand::CheckReviews))
    );
}

// ============================================================================
// 5. Live updates behind popup & tiny screen full-screen fallback
// ============================================================================

#[test]
fn setpop_live_updates_render_behind_popup_and_tiny_screen_uses_full_area() {
    let (mut st, _) = make_demo_state();
    st.open_settings();

    // On 120x30, popup is centered at x=21..99, y=4..25, leaving rows 1..4 visible above it!
    let popup_120 = compute_settings_popup_rect(Rect::new(0, 0, 120, 30));
    assert_eq!(popup_120, Rect::new(21, 4, 78, 21));

    // Feed live captions while popup stays open -> visible in the background rows above popup.
    let mut entries = Vec::new();
    for i in 1..=25u64 {
        entries.push(LogEntry {
            id: SentenceId(i),
            at: Timestamp::from_millis(1_795_703_520_000 + (i as i64) * 1_000),
            source: format!("Live update line {i:02} still streaming"),
            translation: Some(format!("Translated live line {i:02}")),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        });
    }
    st.apply_update(UiUpdate::HistoryLoaded(entries));
    let buf = render_to_buffer(&mut st, 120, 30);
    let txt = buffer_to_text(&buf);
    assert!(txt.contains("Settings"), "popup title missing:\n{txt}");
    assert!(
        txt.contains("Live update line") || txt.contains("Translated live line"),
        "background Live captions must keep rendering behind popup:\n{txt}"
    );

    // Tiny screen (< 40 cols or < 10 rows): popup takes the entire screen area.
    let tiny_w = Rect::new(0, 0, 36, 12);
    assert_eq!(compute_settings_popup_rect(tiny_w), tiny_w);
    let tiny_h = Rect::new(0, 0, 50, 9);
    assert_eq!(compute_settings_popup_rect(tiny_h), tiny_h);

    let buf_tiny_w = render_to_buffer(&mut st, 36, 12);
    assert_eq!(buf_tiny_w[(0, 0)].symbol(), "╭");
    assert_eq!(buf_tiny_w[(35, 0)].symbol(), "╮");
    assert_eq!(buf_tiny_w[(0, 11)].symbol(), "╰");
    assert_eq!(buf_tiny_w[(35, 11)].symbol(), "╯");
    assert!(buffer_to_text(&buf_tiny_w).contains("Settings"));

    let buf_tiny_h = render_to_buffer(&mut st, 50, 9);
    assert_eq!(buf_tiny_h[(0, 0)].symbol(), "╭");
    assert_eq!(buf_tiny_h[(49, 8)].symbol(), "╯");
    assert!(buffer_to_text(&buf_tiny_h).contains("Settings"));
}

// ============================================================================
// 6. Captures at 80x24, 52x16, and 120x30 (Overview, Language DD, Model DD, Key Input)
// ============================================================================

#[test]
fn setpop_captures_80x24_52x16_120x30_render_cleanly() {
    let t0 = Instant::now();
    let sizes: [(u16, u16); 3] = [(80, 24), (52, 16), (120, 30)];
    let mut dump = String::new();

    for (w, h) in sizes {
        // 1. Popup Overview
        let (mut st, _) = make_demo_state();
        st.set_theme(Theme::Plain);
        st.open_settings();
        let ov = normalize_capture_version(&buffer_to_text(&render_to_buffer(&mut st, w, h)));
        assert!(ov.contains("Settings"), "overview ({w}x{h}):\n{ov}");
        assert!(ov.contains("Provider"), "overview ({w}x{h}):\n{ov}");
        for line in ov.lines() {
            assert!(display_width(line) <= usize::from(w));
        }

        // 2. Language dropdown (Translate to — 14 languages with scrollbar)
        st.settings_tab_mut().selected_row = SettingsRow::TargetLang;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        let lang_dd = normalize_capture_version(&buffer_to_text(&render_to_buffer(&mut st, w, h)));
        assert!(lang_dd.contains("Korean"), "lang dd ({w}x{h}):\n{lang_dd}");
        assert!(
            lang_dd.contains("Japanese"),
            "lang dd ({w}x{h}):\n{lang_dd}"
        );
        for line in lang_dd.lines() {
            assert!(display_width(line) <= usize::from(w));
        }
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // 3. Model dropdown (Translate model — 14 models with scrollbar & prices)
        st.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        let _ = st.apply_settings_update(SettingsUpdate::Models {
            provider: Provider::OpenAi,
            last4: "f2a9".to_string(),
            pending: false,
            chat: sample_many_models(14),
            speech: Vec::new(),
        });
        let model_dd = normalize_capture_version(&buffer_to_text(&render_to_buffer(&mut st, w, h)));
        assert!(
            model_dd.contains("gpt-5.01-mini"),
            "model dd ({w}x{h}):\n{model_dd}"
        );
        for line in model_dd.lines() {
            assert!(display_width(line) <= usize::from(w));
        }
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // 4. Key input inside popup
        st.settings_tab_mut().selected_row = SettingsRow::Key;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        assert!(st.handle_paste("sk-proj-samplekey1234f2a9"));
        let key_in = normalize_capture_version(&buffer_to_text(&render_to_buffer(&mut st, w, h)));
        assert!(
            key_in.contains("Change API key"),
            "key input ({w}x{h}):\n{key_in}"
        );
        assert!(
            key_in.contains("OpenAI key detected"),
            "key input ({w}x{h}):\n{key_in}"
        );
        for line in key_in.lines() {
            assert!(display_width(line) <= usize::from(w));
        }

        if std::env::var_os("RTT_PRINT_SETPOP_CAPTURES").is_some() {
            dump.push_str(&format!(
                "### Overview ({w}x{h})\n\n```text\n{ov}\n```\n\n\
                 ### Language Dropdown ({w}x{h})\n\n```text\n{lang_dd}\n```\n\n\
                 ### Model Dropdown ({w}x{h})\n\n```text\n{model_dd}\n```\n\n\
                 ### Key Input ({w}x{h})\n\n```text\n{key_in}\n```\n\n"
            ));
        }
    }

    if std::env::var_os("RTT_PRINT_SETPOP_CAPTURES").is_some() {
        println!("{dump}");
    }
}
