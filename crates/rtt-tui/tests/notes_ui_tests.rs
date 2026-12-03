//! End-to-end TestBackend tests for NOTES M1 UI rules N-U1..N-U7, N-C1, N-C2, N-C7..N-C10,
//! and NT-9 (`docs/notes-plan.md` sections 4.7, 5.5, 8).

use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, Destination, ExportState, Keynote, Lang, ModelPurpose, NoteId, NotesExport,
    NotesView, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use rtt_runtime::app::LiveCaptionsAvailability;
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, SessionBackend, SessionCommand, SessionId, SettingsBackend,
    SettingsCommand,
};
use rtt_tui::{
    display_width, render_tui, ActiveTab, BoldCurrentRenderer, FakeSessionBackend,
    FakeSettingsBackend, OnboardingAction, OnboardingState, SettingsRow, SettingsSubView, Theme,
    TuiAction, TuiState, NOTES_EMPTY_DISABLED_TEXT, NOTES_EMPTY_ENABLED_TEXT,
    NOTES_EXPORT_LOCAL_TEXT, NOTES_EXPORT_PENDING_TEXT, NOTES_UPDATING_TEXT,
    NOTES_WRITING_SUMMARY_TEXT, SAME_AS_TRANSLATION_LABEL,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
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

fn render_tui_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    terminal.backend().buffer().clone()
}

fn render_tui_text(state: &mut TuiState, width: u16, height: u16) -> String {
    buffer_to_text(&render_tui_buffer(state, width, height))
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

fn drain_settings(state: &mut TuiState, backend: &mut FakeSettingsBackend) {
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

fn temp_explorer_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_tui_notes_test_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp explorer dir");
    fs::write(dir.join("sample.wav"), b"wav").expect("write wav");
    dir
}

fn sample_keynotes() -> Vec<Keynote> {
    // 2026-11-27T14:32:00Z, 14:35:00Z, 14:39:00Z
    let base_ms = 1_795_703_520_000i64;
    vec![
        Keynote {
            at: Timestamp::from_millis(base_ms),
            text: "Release window moved from Tuesday to Thursday afternoon after QA sign-off."
                .to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        },
        Keynote {
            at: Timestamp::from_millis(base_ms + 180_000),
            text: "Budget cap for staging cluster stays at $450 per month.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        },
        Keynote {
            at: Timestamp::from_millis(base_ms + 420_000),
            text: "Alex will publish the migration checklist before 17:00 UTC.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        },
    ]
}

fn sample_summary_markdown() -> String {
    "\
## Overview
The team reviewed the v0.5 release checklist and agreed on a two-day buffer for final QA.

## Decisions
- Move the release deployment to Thursday at 15:00 UTC.
- Keep staging infrastructure spend under $450 per month.

## Action items
- Alex: Publish the migration checklist before 17:00 UTC.
- Sam: Verify backup restore latency on the staging database."
        .to_string()
}

fn make_base_state(notes_enabled: bool) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let mut fb = FakeSettingsBackend::with_stored_key();
    if !notes_enabled {
        fb.send(SettingsCommand::SetNotesEnabled(false));
        let _ = fb.poll();
    }
    st.set_settings_status(fb.status());
    st.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    st
}

fn inner_collapsed_text(screen: &str) -> String {
    screen
        .lines()
        .map(|l| l.trim().trim_matches('│').trim())
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn nt9_tab_order_and_f8_behavior_including_ignored_contexts() {
    let t0 = Instant::now();
    let mut st = make_base_state(true);
    let mut sess_backend = FakeSessionBackend::new_demo();
    let _ = st.apply_session_updates(sess_backend.snapshot());

    // L-1 / setpop 3.1: Exact tab order with and without Playback (Settings is a popup trigger).
    assert_eq!(st.visible_tabs(), &[ActiveTab::Live, ActiveTab::Sessions]);
    let top_no_player = render_tui_text(&mut st, 52, 16)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(top_no_player.contains("Live · Sessions "));
    assert!(top_no_player.contains(" Settings ─╮"));

    st.set_player_open(true);
    assert_eq!(
        st.visible_tabs(),
        &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
    );
    let top_with_player = render_tui_text(&mut st, 52, 16)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(top_with_player.contains("Live · Sessions · Playback "));
    assert!(top_with_player.contains(" Settings ─╮"));

    // N-U4 / L-11: Live bottom hint line at 80x24 is unchanged.
    st.set_active_tab(ActiveTab::Live);
    let live_bottom = render_tui_text(&mut st, 80, 24)
        .lines()
        .nth(22)
        .unwrap_or("")
        .to_string();
    assert!(
        live_bottom
            .contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear"),
        "Live bottom hint must stay unchanged, got: {live_bottom}"
    );
    assert!(!live_bottom.contains("F8"));

    // L-8 / 5.6: F8 sends RequestSummary and moves to Live from Live, Sessions, Playback.
    for tab in [ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player] {
        st.set_active_tab(tab);
        let (changed, action) = st.handle_key(press(KeyCode::F(8)), t0);
        assert_eq!(action, TuiAction::Command(UiCommand::RequestSummary));
        assert_eq!(st.active_tab(), ActiveTab::Live);
        assert_eq!(changed, tab != ActiveTab::Live);
    }

    // N-U4 / setpop 3.1: Ignored when Settings popup is open (overview + sub-view).
    st.open_settings();
    assert_eq!(
        st.handle_key(press(KeyCode::F(8)), t0),
        (false, TuiAction::None)
    );
    assert!(st.is_settings_open());
    st.settings_tab_mut().selected_row = SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Enter), t0); // open KeyInput
    assert_eq!(
        st.handle_key(press(KeyCode::F(8)), t0),
        (false, TuiAction::None)
    );
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    st.close_settings();

    // N-U4: Ignored during inline rename input (F6 on Sessions).
    st.set_player_open(false);
    st.set_active_tab(ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());
    assert_eq!(
        st.handle_key(press(KeyCode::F(8)), t0),
        (false, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // N-U4: Ignored as RequestSummary inside file explorer (F7); stays on Sessions.
    let dir = temp_explorer_dir();
    st.set_last_open_dir(Some(dir.clone()));
    let _ = st.handle_key(press(KeyCode::F(7)), t0);
    assert!(st.is_explorer_open());
    let (_, exp_act) = st.handle_key(press(KeyCode::F(8)), t0);
    assert_ne!(exp_act, TuiAction::Command(UiCommand::RequestSummary));
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    let _ = fs::remove_dir_all(&dir);

    // N-U4: Ignored during first-run onboarding.
    for avail in [
        LiveCaptionsAvailability::Missing,
        LiveCaptionsAvailability::NeedsConsent,
        LiveCaptionsAvailability::Ready,
    ] {
        let mut ob = OnboardingState::new(avail, false, Theme::Plain, t0);
        assert_eq!(
            ob.handle_key(press(KeyCode::F(8)), t0),
            (false, OnboardingAction::None)
        );
    }

    // Open session check does not panic.
    let _ = sess_backend.handle(SessionCommand::OpenSession(SessionId(
        "20261125-143000".to_string(),
    )));
}

#[test]
fn nt9_notes_tab_scroll_follow_and_markdown_rendering() {
    let mut st = make_base_state(true);
    st.set_active_tab(ActiveTab::Live);

    // Populate many keynotes so the Live notes pane at 80x24 overflows and scrolls.
    let base_ms = 1_795_703_520_000i64;
    let mut keynotes = Vec::new();
    for i in 1..=20 {
        keynotes.push(Keynote {
            at: Timestamp::from_millis(base_ms + i * 60_000),
            text: format!("Key point number {i:02} covering milestone verification details."),
            kind: rtt_core::KeynoteKind::Auto,
        });
    }
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 42,
        keynotes: keynotes.clone(),
        updating: false,
        summary: SummaryState::Idle,
        ..NotesView::default()
    }));

    // Initial render follows the bottom (item 20 visible, item 01 scrolled off).
    let txt_follow = render_tui_text(&mut st, 80, 24);
    assert!(st.is_notes_following());
    assert!(txt_follow.contains("Key point number 20"));
    assert!(!txt_follow.contains("Key point number 01"));

    // Scroll up to top -> disengages follow and shows item 01.
    let changed = st.notes_scroll_home();
    assert!(changed);
    assert!(!st.is_notes_following());
    assert_eq!(st.notes_scroll_top(), 0);
    let txt_top = render_tui_text(&mut st, 80, 24);
    assert!(txt_top.contains("Key point number 01"));

    // New keynote arrives while scrolled up -> keeps scroll_top = 0!
    keynotes.push(Keynote {
        at: Timestamp::from_millis(base_ms + 21 * 60_000),
        text: "Key point number 21 added while reading earlier notes.".to_string(),
        kind: rtt_core::KeynoteKind::Auto,
    });
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 48,
        keynotes: keynotes.clone(),
        updating: false,
        summary: SummaryState::Idle,
        ..NotesView::default()
    }));
    let txt_held = render_tui_text(&mut st, 80, 24);
    assert!(!st.is_notes_following());
    assert_eq!(st.notes_scroll_top(), 0);
    assert!(txt_held.contains("Key point number 01"));
    assert!(!txt_held.contains("Key point number 21"));

    // End re-engages follow at bottom.
    let _ = st.notes_scroll_end();
    assert!(st.is_notes_following());
    let txt_end = render_tui_text(&mut st, 80, 24);
    assert!(txt_end.contains("Key point number 21"));

    // Summary markdown: heading rendered bold with `#` stripped, bullets kept, failure in danger color.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 48,
        keynotes: sample_keynotes(),
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 900_000),
            markdown: sample_summary_markdown(),
        },
        ..NotesView::default()
    }));
    // Render once at 80x50 (12-row notes pane above Say) to sync scroll metrics, then scroll up
    // 4 rows so Summary header, bold Overview heading, and Decisions bullet appear together.
    let _ = render_tui_buffer(&mut st, 80, 50);
    st.notes_scroll_up(4);
    let buf_done = render_tui_buffer(&mut st, 80, 50);
    let txt_done = buffer_to_text(&buf_done);
    assert!(txt_done.contains("Summary · 14:47"), "{txt_done}");
    assert!(txt_done.contains("Overview"), "{txt_done}");
    assert!(!txt_done.contains("## Overview"), "{txt_done}");
    assert!(
        txt_done.contains("- Move the release deployment"),
        "{txt_done}"
    );
    let overview_y = (0..buf_done.area.height)
        .find(|&y| find_substr_x(&buf_done, y, "Overview").is_some())
        .expect("Overview heading row");
    let overview_x = find_substr_x(&buf_done, overview_y, "Overview").unwrap();
    assert!(buf_done[(overview_x, overview_y)]
        .modifier
        .contains(Modifier::BOLD));

    // Summary failed renders error message in danger color even with no active note (N-C3 case).
    st.apply_update(UiUpdate::Notes(NotesView {
        id: None,
        title: String::new(),
        lines: 0,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Failed {
            message: "No captions to summarize yet.".to_string(),
        },
        ..NotesView::default()
    }));
    let buf_fail = render_tui_buffer(&mut st, 80, 24);
    let fail_y = (0..buf_fail.area.height)
        .find(|&y| find_substr_x(&buf_fail, y, "No captions to summarize yet.").is_some())
        .expect("failed message row");
    let fail_x = find_substr_x(&buf_fail, fail_y, "No captions to summarize yet.").unwrap();
    assert_eq!(
        buf_fail[(fail_x, fail_y)].fg,
        Theme::Dark.danger().fg.unwrap()
    );
}

#[test]
fn nt9_settings_notes_section_pickers_and_52x16_scrolling() {
    let t0 = Instant::now();
    let mut fb = FakeSettingsBackend::with_stored_key()
        .with_probe_latency_ms(600)
        .with_destinations(
            vec![
                Destination {
                    export: NotesExport::Obsidian {
                        vault: "v-work".to_string(),
                        vault_name: "WorkVault".to_string(),
                        folder: "RTT".to_string(),
                    },
                    label: "Obsidian · WorkVault".to_string(),
                },
                Destination {
                    export: NotesExport::Notion {
                        parent: "p-hub".to_string(),
                        parent_title: "Team Hub".to_string(),
                        review_db: None,
                        review_db_title: None,
                    },
                    label: "Notion · Team Hub".to_string(),
                },
            ],
            vec!["Notion CLI not found".to_string()],
        );
    let mut st = make_base_state(true);
    st.set_settings_status(fb.status());
    st.open_settings();

    // 1. At 52x16, navigate down to Notes rows -> all 3 rows become visible via scroll!
    for _ in 0..SettingsRow::NotesExport.index() {
        let _ = st.handle_key(press(KeyCode::Down), t0);
    }
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesExport);
    let txt_52_bottom = render_tui_text(&mut st, 52, 16);
    assert!(txt_52_bottom.contains("Notes"), "{txt_52_bottom}");
    assert!(txt_52_bottom.contains("Live notes"), "{txt_52_bottom}");
    assert!(txt_52_bottom.contains("Notes model"), "{txt_52_bottom}");
    assert!(txt_52_bottom.contains("Export to"), "{txt_52_bottom}");
    assert!(
        txt_52_bottom.contains(SAME_AS_TRANSLATION_LABEL),
        "{txt_52_bottom}"
    );

    // Scroll back up to Provider -> API header and Provider visible again.
    for _ in 0..SettingsRow::NotesExport.index() {
        let _ = st.handle_key(press(KeyCode::Up), t0);
    }
    assert_eq!(st.settings_tab().selected_row, SettingsRow::Provider);
    let txt_52_top = render_tui_text(&mut st, 52, 16);
    assert!(txt_52_top.contains("API"), "{txt_52_top}");
    assert!(txt_52_top.contains("Provider"), "{txt_52_top}");

    // 2. Live notes dropdown: Enter opens On/Off -> Down to Off -> Enter -> SetNotesEnabled(false).
    st.settings_tab_mut().selected_row = SettingsRow::NotesEnabled;
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let (_, act_toggle) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act_toggle,
        TuiAction::Settings(SettingsCommand::SetNotesEnabled(false))
    );
    fb.send(SettingsCommand::SetNotesEnabled(false));
    drain_settings(&mut st, &mut fb);
    assert!(!st.settings_status().notes_enabled);
    let txt_off = render_tui_text(&mut st, 80, 24);
    assert!(txt_off.contains("Live notes          Off"), "{txt_off}");

    // 3. Notes model picker: "Same as translation" at top + prices preserved.
    st.settings_tab_mut().selected_row = SettingsRow::NotesModel;
    let (_, act_models) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(act_models, TuiAction::Settings(SettingsCommand::Refresh));
    fb.send(SettingsCommand::Refresh);
    drain_settings(&mut st, &mut fb);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ModelPicker(_)
    ));
    let txt_picker = render_tui_text(&mut st, 80, 24);
    assert!(
        txt_picker.contains(SAME_AS_TRANSLATION_LABEL),
        "{txt_picker}"
    );
    assert!(txt_picker.contains("$0.75 / $4.50"), "{txt_picker}");

    // Select concrete model (index 1: gpt-5.4-mini) -> Choose(Notes) -> Apply -> Test 0.6s.
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let (_, act_choose) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act_choose,
        TuiAction::Settings(SettingsCommand::Choose {
            purpose: ModelPurpose::Notes,
            model: "gpt-5.4-mini".to_string(),
        })
    );
    fb.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: "gpt-5.4-mini".to_string(),
    });
    drain_settings(&mut st, &mut fb);
    assert_eq!(st.settings_status().notes_model, "gpt-5.4-mini");
    let txt_after_notes_model = render_tui_text(&mut st, 80, 24);
    assert!(
        txt_after_notes_model.contains("gpt-5.4-mini   Test 0.6s"),
        "{txt_after_notes_model}"
    );

    // Reopen Notes model picker and pick top item "Same as translation" -> Choose(Notes, "").
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    fb.send(SettingsCommand::Refresh);
    drain_settings(&mut st, &mut fb);
    let _ = st.handle_key(press(KeyCode::Home), t0);
    let (_, act_same) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act_same,
        TuiAction::Settings(SettingsCommand::Choose {
            purpose: ModelPurpose::Notes,
            model: String::new(),
        })
    );
    fb.send(SettingsCommand::Choose {
        purpose: ModelPurpose::Notes,
        model: String::new(),
    });
    drain_settings(&mut st, &mut fb);
    assert_eq!(st.settings_status().notes_model, "");

    // 4. Export to picker: ListDestinations -> Off + items + muted non-selectable problems.
    st.settings_tab_mut().selected_row = SettingsRow::NotesExport;
    let (_, act_list) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act_list,
        TuiAction::Settings(SettingsCommand::ListDestinations)
    );
    fb.send(SettingsCommand::ListDestinations);
    drain_settings(&mut st, &mut fb);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::DestinationPicker(_)
    ));

    let buf_dest = render_tui_buffer(&mut st, 80, 24);
    let txt_dest = buffer_to_text(&buf_dest);
    assert!(txt_dest.contains("Off"), "{txt_dest}");
    assert!(txt_dest.contains("Obsidian · WorkVault"), "{txt_dest}");
    assert!(txt_dest.contains("Notion · Team Hub"), "{txt_dest}");
    assert!(txt_dest.contains("Notion CLI not found"), "{txt_dest}");
    // Verify problem line is rendered in muted color and cannot be selected even after pressing End.
    let prob_y = (0..buf_dest.area.height)
        .find(|&y| find_substr_x(&buf_dest, y, "Notion CLI not found").is_some())
        .expect("problem line");
    let prob_x = find_substr_x(&buf_dest, prob_y, "Notion CLI not found").unwrap();
    assert_eq!(
        buf_dest[(prob_x, prob_y)].fg,
        Theme::Dark.muted().fg.unwrap()
    );

    let _ = st.handle_key(press(KeyCode::End), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0); // cannot move past last selectable item into problem
    if let SettingsSubView::DestinationPicker(ref picker) = st.settings_tab().sub_view {
        assert_eq!(picker.selected(), 2); // Notion · Team Hub
    } else {
        panic!("expected DestinationPicker");
    }

    // Move up to Obsidian · WorkVault and confirm with Enter -> SetExport(Obsidian).
    let _ = st.handle_key(press(KeyCode::Up), t0);
    let (_, act_export) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        act_export,
        TuiAction::Settings(SettingsCommand::SetExport(NotesExport::Obsidian {
            vault: "v-work".to_string(),
            vault_name: "WorkVault".to_string(),
            folder: "RTT".to_string(),
        }))
    );
    fb.send(SettingsCommand::SetExport(NotesExport::Obsidian {
        vault: "v-work".to_string(),
        vault_name: "WorkVault".to_string(),
        folder: "RTT".to_string(),
    }));
    drain_settings(&mut st, &mut fb);
    let txt_exported = render_tui_text(&mut st, 80, 24);
    assert!(
        txt_exported.contains("Obsidian · WorkVault"),
        "{txt_exported}"
    );
}

#[test]
fn nt9_and_nu7_notes_and_settings_captures_at_80x24_and_52x16() {
    let base_ms = 1_795_703_520_000i64;
    let sizes: [(u16, u16); 2] = [(80, 24), (52, 16)];
    let mut report = String::from(
        "# W3 Notes UI Screen Captures (N-U7)\n\n\
         Generated via `ratatui::TestBackend` with synthetic data (zero windows, zero sound, zero network calls).\n\n",
    );

    fn push_capture(report: &mut String, title: &str, w: u16, h: u16, screen: &str) {
        let normalized = rtt_tui::test_support::normalize_capture_version(screen);
        report.push_str(&format!(
            "### {title} ({w}x{h})\n\n```text\n{normalized}\n```\n\n"
        ));
    }

    // 1. Notes in Live — empty, live notes enabled (N-C1)
    report.push_str("## 1. Notes — Empty (Live notes On)\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        st.set_active_tab(ActiveTab::Live);
        let screen = render_tui_text(&mut st, w, h);
        let collapsed = inner_collapsed_text(&screen);
        if h >= 20 {
            assert!(collapsed.contains(NOTES_EMPTY_ENABLED_TEXT), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Notes — Empty (Live notes On)", w, h, &screen);
    }

    // 2. Notes in Live — empty, live notes disabled (N-C2, L-6: hidden until toggled with `n`)
    report.push_str("## 2. Notes — Empty (Live notes Off)\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(false);
        st.set_active_tab(ActiveTab::Live);
        let hidden_screen = render_tui_text(&mut st, w, h);
        assert!(
            !inner_collapsed_text(&hidden_screen).contains(NOTES_EMPTY_DISABLED_TEXT),
            "Live notes Off with empty notes must take no space before pressing n:\n{hidden_screen}"
        );
        let _ = st.handle_key(press(KeyCode::Char('n')), Instant::now());
        let screen = render_tui_text(&mut st, w, h);
        let collapsed = inner_collapsed_text(&screen);
        if h >= 20 {
            assert!(collapsed.contains(NOTES_EMPTY_DISABLED_TEXT), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Notes — Empty (Live notes Off)", w, h, &screen);
    }

    // 3. Notes in Live — multiple keynotes + Updating… (N-C7, N-C8)
    report.push_str("## 3. Notes — Keynotes\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        st.set_active_tab(ActiveTab::Live);
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261127-143000".to_string())),
            title: "RTT 2026-11-27 14:30".to_string(),
            lines: 24,
            keynotes: sample_keynotes(),
            updating: true,
            summary: SummaryState::Idle,
            ..NotesView::default()
        }));
        st.apply_update(UiUpdate::NotesExport(ExportState::Local));
        let screen = render_tui_text(&mut st, w, h);
        if h >= 20 {
            assert!(
                screen.contains("RTT 2026-11-27 14:30 · 24 lines"),
                "{screen}"
            );
            assert!(screen.contains(NOTES_EXPORT_LOCAL_TEXT), "{screen}");
            assert!(screen.contains(NOTES_UPDATING_TEXT), "{screen}");
            assert!(screen.contains("14:39  "), "{screen}");
            if w >= 80 {
                assert!(screen.contains("14:35  "), "{screen}");
            }
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Notes — Keynotes", w, h, &screen);
    }

    // 4. Notes in Live — summarizing (streaming, N-C8)
    report.push_str("## 4. Notes — Writing summary\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        st.set_active_tab(ActiveTab::Live);
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261127-143000".to_string())),
            title: "RTT 2026-11-27 14:30".to_string(),
            lines: 36,
            keynotes: sample_keynotes(),
            updating: false,
            summary: SummaryState::Generating {
                text: "## Overview\nThe team reviewed the v0.5 release checklist and agreed on a two-day QA buffer.".to_string(),
            },
            ..NotesView::default()
        }));
        let screen = render_tui_text(&mut st, w, h);
        if h >= 20 && w >= 80 {
            assert!(screen.contains("Overview"), "{screen}");
            let taller = render_tui_text(&mut st, w, 32);
            assert!(taller.contains(NOTES_WRITING_SUMMARY_TEXT), "{taller}");
        }
        assert!(!screen.contains("## Overview"), "{screen}");
        push_capture(&mut report, "Notes — Writing summary", w, h, &screen);
    }

    // 5. Notes in Live — summary done + Saved to Obsidian · Vault (N-C7)
    report.push_str("## 5. Notes — Summary Done (Saved to Obsidian · Vault)\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        st.set_active_tab(ActiveTab::Live);
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261127-143000".to_string())),
            title: "RTT 2026-11-27 14:30".to_string(),
            lines: 48,
            keynotes: sample_keynotes(),
            updating: false,
            summary: SummaryState::Done {
                at: Timestamp::from_millis(base_ms + 900_000),
                markdown: sample_summary_markdown(),
            },
            ..NotesView::default()
        }));
        st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Vault".to_string(),
        }));
        let screen = render_tui_text(&mut st, w, h);
        if h >= 20 {
            assert!(screen.contains("Saved to Obsidian · Vault"), "{screen}");
            if w >= 80 {
                // Split summary sub-pane starts at the top (`Overview`); scrolling down reveals `Action items`.
                assert!(screen.contains("Summary · 14:47"), "{screen}");
                assert!(screen.contains("Overview"), "{screen}");
                let _ = st.summary_scroll_end();
                let _ = st.summary_scroll_up(2);
                let scrolled = render_tui_text(&mut st, w, h);
                assert!(scrolled.contains("Action items"), "{scrolled}");
            }
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(
            &mut report,
            "Notes — Summary Done (Saved to Obsidian · Vault)",
            w,
            h,
            &screen,
        );
    }

    // 6. Notes in Live — Export pending (N-C7)
    report.push_str("## 6. Notes — Export pending\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        st.set_active_tab(ActiveTab::Live);
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261127-143000".to_string())),
            title: "RTT 2026-11-27 14:30".to_string(),
            lines: 48,
            keynotes: sample_keynotes(),
            updating: false,
            summary: SummaryState::Done {
                at: Timestamp::from_millis(base_ms + 900_000),
                markdown: sample_summary_markdown(),
            },
            ..NotesView::default()
        }));
        st.apply_update(UiUpdate::NotesExport(ExportState::Pending {
            target: "Obsidian · Vault".to_string(),
            message: "vault locked".to_string(),
        }));
        let screen = render_tui_text(&mut st, w, h);
        if h >= 20 {
            assert!(screen.contains(NOTES_EXPORT_PENDING_TEXT), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Notes — Export pending", w, h, &screen);
    }

    // 7. Settings tab showing Notes section (scrolled to NotesExport at 52x16 so Notes is in view)
    report.push_str("## 7. Settings — Notes Section\n\n");
    for &(w, h) in &sizes {
        let mut st = make_base_state(true);
        let mut fb = FakeSettingsBackend::with_stored_key();
        fb.send(SettingsCommand::SetExport(NotesExport::Obsidian {
            vault: "v1".to_string(),
            vault_name: "Vault".to_string(),
            folder: "RTT".to_string(),
        }));
        let _ = fb.poll();
        st.set_settings_status(fb.status());
        st.open_settings();
        st.settings_tab_mut().selected_row = SettingsRow::NotesExport;
        let screen = render_tui_text(&mut st, w, h);
        assert!(screen.contains("Notes"), "{screen}");
        assert!(screen.contains("Live notes"), "{screen}");
        assert!(screen.contains("Notes model"), "{screen}");
        assert!(screen.contains(SAME_AS_TRANSLATION_LABEL), "{screen}");
        assert!(screen.contains("Export to"), "{screen}");
        assert!(screen.contains("Obsidian · Vault"), "{screen}");
        push_capture(&mut report, "Settings — Notes Section", w, h, &screen);
    }

    if std::env::var_os("RTT_WRITE_NOTES_CAPTURES").is_some() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let out_path = manifest_dir
            .join("..")
            .join("..")
            .join("reports")
            .join("W3-notes-captures.md");
        fs::write(&out_path, &report).expect("write reports/W3-notes-captures.md");
    }
}

#[test]
fn m0_review_ui_delivery_updates_state_and_preserves_across_pipeline_refresh() {
    let mut st = make_base_state(true);
    let id1 = NoteId("20261127-143000".to_string());
    let id2 = NoteId("20261127-150000".to_string());

    // 1. Pipeline sets Drafting for active note.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(id1.clone()),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 10,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(1_000),
            markdown: "## Overview\nDone.".to_string(),
        },
        review: rtt_core::ReviewState::Drafting,
    }));
    assert_eq!(st.notes_view().review, rtt_core::ReviewState::Drafting);

    // 2. NotesService pushes NotesReview(Proposed) and ReviewStatus(pending = 2).
    st.apply_update(UiUpdate::NotesReview {
        id: id1.clone(),
        state: rtt_core::ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        },
    });
    st.apply_update(UiUpdate::ReviewStatus(rtt_core::ReviewStatus {
        pending: 2,
    }));
    assert_eq!(
        st.notes_view().review,
        rtt_core::ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );
    assert_eq!(st.review_status().pending, 2);

    // 3. Subsequent pipeline refresh with unchanged pipeline review preserves Proposed.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(id1.clone()),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 12,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Done {
            at: Timestamp::from_millis(1_000),
            markdown: "## Overview\nDone.".to_string(),
        },
        review: rtt_core::ReviewState::Drafting,
    }));
    assert_eq!(
        st.notes_view().review,
        rtt_core::ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );

    // 4. Stale NotesReview for another note does not overwrite current note.
    st.apply_update(UiUpdate::NotesReview {
        id: id2.clone(),
        state: rtt_core::ReviewState::Rejected,
    });
    assert_eq!(
        st.notes_view().review,
        rtt_core::ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        }
    );

    // 5. Switching to a new note resets review state.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(id2),
        title: "RTT 2026-11-27 15:00".to_string(),
        lines: 1,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Idle,
        review: rtt_core::ReviewState::Idle,
    }));
    assert_eq!(st.notes_view().review, rtt_core::ReviewState::Idle);
    assert_eq!(st.review_status().pending, 2);
}
