//! End-to-end TestBackend tests for REVIEW M1 UI rules R-17..R-20, RV-1..RV-10,
//! and RT-7 (`docs/review-plan.md` sections 3.4, 4.6, 5.4, 8).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, ExportState, Keynote, Lang, NoteId, NotesExport, NotesView, ReviewDatabase,
    ReviewState, ReviewStatus, SummaryState, Timestamp, UiUpdate,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, RecordingStatus, SessionId,
    SessionUpdate, SettingsBackend, SettingsCommand,
};
use rtt_tui::test_support::{click, double_click, find_text, render_to_buffer, wheel};
use rtt_tui::{
    display_width, format_review_setting_value, format_review_state, render_tui, ActiveTab,
    BoldCurrentRenderer, FakeSettingsBackend, ReviewMenuItem, SettingsRow, SettingsSubView, Theme,
    TuiAction, TuiState, DOUBLE_CLICK_MS, REVIEW_CHECK_NOW_LABEL, REVIEW_DB_INVALID_REASON,
    REVIEW_DRAFTING_TEXT, REVIEW_EMPTY_TEXT, REVIEW_LOCAL_TEXT, REVIEW_REJECTED_TEXT,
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

fn inner_collapsed_text(screen: &str) -> String {
    screen
        .lines()
        .map(|l| l.trim_matches(|c: char| c == '│' || c == '─' || c.is_whitespace()))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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

fn make_base_state() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let fb = FakeSettingsBackend::with_stored_key();
    st.set_settings_status(fb.status());
    st.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    st
}

fn sample_notes_view(review: ReviewState) -> NotesView {
    let base_ms = 1_795_703_520_000i64; // 2026-11-27T14:32:00Z
    NotesView {
        id: Some(NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: 18,
        keynotes: vec![
            Keynote {
                at: Timestamp::from_millis(base_ms),
                text: "Launch target stays Thursday 15:00 UTC.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp::from_millis(base_ms + 180_000),
                text: "Alex will prepare the migration runbook.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
            },
        ],
        summary: SummaryState::Done {
            at: Timestamp::from_millis(base_ms + 600_000),
            markdown: "## Decisions\n- Ship release on Thursday.\n## Action items\n- Alex: Publish runbook."
                .to_string(),
        },
        updating: false,
        review,
    }
}

fn sample_review_databases() -> Vec<ReviewDatabase> {
    vec![
        ReviewDatabase {
            id: "db-archive".to_string(),
            title: "Meeting Archive".to_string(),
            valid: false,
        },
        ReviewDatabase {
            id: "db-reviews".to_string(),
            title: "Brief Reviews".to_string(),
            valid: true,
        },
        ReviewDatabase {
            id: "db-scratch".to_string(),
            title: "Scratch Notes".to_string(),
            valid: false,
        },
        ReviewDatabase {
            id: "db-team".to_string(),
            title: "Team Decisions".to_string(),
            valid: true,
        },
    ]
}

// ============================================================================
// RT-7.1: Notes pane review status line (R-17, RV-1..RV-7) & Live hint unchanged
// ============================================================================

#[test]
fn rt7_notes_pane_review_status_lines_rv1_through_rv7() {
    let cases: &[(ReviewState, &str, bool)] = &[
        (ReviewState::Drafting, REVIEW_DRAFTING_TEXT, false),
        (ReviewState::Empty, REVIEW_EMPTY_TEXT, false),
        (ReviewState::Local, REVIEW_LOCAL_TEXT, false),
        (
            ReviewState::Proposed {
                target: "Obsidian · RTT/Review".to_string(),
            },
            "Brief sent for review · Obsidian · RTT/Review",
            false,
        ),
        (
            ReviewState::Merged {
                target: "RTT/Decisions".to_string(),
            },
            "Brief merged into RTT/Decisions",
            false,
        ),
        (ReviewState::Rejected, REVIEW_REJECTED_TEXT, false),
        (
            ReviewState::Failed {
                message: "Obsidian CLI timed out".to_string(),
            },
            "Brief failed: Obsidian CLI timed out",
            true,
        ),
    ];

    assert_eq!(format_review_state(&ReviewState::Idle), None);

    let theme = Theme::Dark;
    for (review_state, expected_text, expect_danger) in cases {
        assert_eq!(
            format_review_state(review_state),
            Some(((*expected_text).to_string(), *expect_danger))
        );

        let mut st = make_base_state();
        st.apply_update(UiUpdate::Notes(sample_notes_view(review_state.clone())));
        st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Work".to_string(),
        }));

        // 120x30 side-by-side: review status line appears cleanly below summary.
        let buf_wide = render_tui_buffer(&mut st, 120, 30);
        let txt_wide = buffer_to_text(&buf_wide);
        assert!(
            inner_collapsed_text(&txt_wide).contains(expected_text),
            "120x30 missing `{expected_text}`:\n{txt_wide}"
        );

        // Verify styling: danger for Failed, muted for non-error states.
        let needle = expected_text.split_whitespace().next().expect("first word");
        let (rx, ry) = find_text(&buf_wide, needle)
            .unwrap_or_else(|| panic!("could not locate `{needle}` in:\n{txt_wide}"));
        let expected_fg = if *expect_danger {
            theme.danger().fg
        } else {
            theme.muted().fg
        };
        assert_eq!(
            Some(buf_wide[(rx, ry)].fg),
            expected_fg,
            "unexpected style for `{expected_text}`"
        );

        // 80x24 stacked: split summary sub-pane starts at top, scrolling summary to bottom shows
        // the review status line; Live bottom hint line stays unchanged (R-20, L-11, notesplit 3.4).
        let txt_80 = render_tui_text(&mut st, 80, 24);
        let bottom_hint = txt_80.lines().nth(22).unwrap_or("");
        assert!(
            bottom_hint.contains(
                "Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear"
            ),
            "80x24 Live hint changed: {bottom_hint}"
        );
        let _ = st.summary_scroll_end();
        let buf_80_end = render_tui_buffer(&mut st, 80, 24);
        let txt_80_end = buffer_to_text(&buf_80_end);
        // Extract the right-hand summary sub-pane text (columns 41..78 in 80x24 split) before
        // collapsing wrapped lines so left-pane keynote rows do not interleave with wrapped text.
        let summary_col_text: String = (0..buf_80_end.area.height)
            .map(|y| {
                let mut row = String::new();
                let mut x = 41u16;
                while x < 78 {
                    let sym = buf_80_end[(x, y)].symbol();
                    let w = display_width(sym).max(1) as u16;
                    row.push_str(sym);
                    x = x.saturating_add(w);
                }
                row
            })
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            summary_col_text.contains(expected_text),
            "80x24 summary sub-pane missing `{expected_text}` after summary_scroll_end:\n{txt_80_end}"
        );
    }

    // NotesReview update updates current note and survives subsequent Notes refreshes.
    let mut st = make_base_state();
    let id = NoteId("20261127-143000".to_string());
    st.apply_update(UiUpdate::Notes(sample_notes_view(ReviewState::Idle)));
    st.apply_update(UiUpdate::NotesReview {
        id: id.clone(),
        state: ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        },
    });
    assert_eq!(
        st.notes_view().review,
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string()
        }
    );
    // Pipeline refresh with unchanged Idle review preserves the NotesReview state.
    let mut refreshed = sample_notes_view(ReviewState::Idle);
    refreshed.lines = 19;
    st.apply_update(UiUpdate::Notes(refreshed));
    assert_eq!(
        st.notes_view().review,
        ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string()
        }
    );
}

// ============================================================================
// RT-7.2: Live status bar `{n} in review` (R-18, RV-8) and shrink order
// ============================================================================

#[test]
fn rt7_status_bar_pending_review_count_rv8_and_shrink_order() {
    let t0 = Instant::now();
    let mut st = make_base_state();
    st.apply_update(UiUpdate::ReviewStatus(ReviewStatus { pending: 2 }));

    // 1. Live tab 80x24: "2 in review" appears in muted style right before "Today $0.00".
    let buf_80 = render_to_buffer(&mut st, 80, 24);
    let txt_80 = buffer_to_text(&buf_80);
    let status_line_80 = txt_80.lines().nth(23).unwrap_or("");
    assert!(
        status_line_80.contains("2 in review · Today $0.00"),
        "expected `2 in review` before cost on Live status bar, got: {status_line_80}"
    );
    let (rx, ry) = find_text(&buf_80, "2 in review").expect("2 in review position");
    assert_eq!(Some(buf_80[(rx, ry)].fg), Theme::Dark.muted().fg);

    // 2. Clicking "2 in review" is non-interactive (M-7 leaves review count & cost passive).
    assert_eq!(click(&mut st, rx, ry, t0), (false, TuiAction::None));

    // 3. Non-Live tabs do not show "2 in review" on the outer status bar (R-18).
    st.set_active_tab(ActiveTab::Sessions);
    let txt_sessions = render_tui_text(&mut st, 80, 24);
    let status_sessions = txt_sessions.lines().nth(23).unwrap_or("");
    assert!(
        !status_sessions.contains("in review"),
        "Sessions tab status bar must not show pending review count: {status_sessions}"
    );
    st.set_active_tab(ActiveTab::Live);

    // 4. Zero pending hides the indicator completely.
    st.apply_update(UiUpdate::ReviewStatus(ReviewStatus { pending: 0 }));
    let txt_zero = render_tui_text(&mut st, 80, 24);
    let status_zero = txt_zero.lines().nth(23).unwrap_or("");
    assert!(!status_zero.contains("in review"), "{status_zero}");

    // 5. Narrow recording status bar omits "2 in review" cleanly when space is tight (R-18).
    st.apply_update(UiUpdate::ReviewStatus(ReviewStatus { pending: 2 }));
    st.set_mic_state(MicMode::Record, MicCaptionsState::Off);
    let _ = st.apply_session_updates(vec![SessionUpdate::Recording(RecordingStatus::Active {
        session: SessionId("20261127-143000".to_string()),
        name: "Weekly standup".to_string(),
        part: 1,
        elapsed_ms: 312_000,
        level: rtt_session_core::Level {
            peak: 0.5,
            rms: 0.5,
        },
        mic_level: Some(rtt_session_core::Level {
            peak: 0.4,
            rms: 0.4,
        }),
    })]);
    let txt_52 = render_tui_text(&mut st, 52, 16);
    let status_52 = txt_52.lines().nth(15).unwrap_or("");
    assert!(
        display_width(status_52) <= 52,
        "status bar exceeded 52 cols: {status_52}"
    );
    assert!(
        !status_52.contains("in review"),
        "expected `in review` omitted on tight 52-col recording bar: {status_52}"
    );
    assert!(status_52.contains("00:05:12"), "{status_52}");
    assert!(status_52.contains("Translate"), "{status_52}");
}

// ============================================================================
// RT-7.3: Settings `Review` row values, Off<->On toggle, small menu (R-19, RV-9)
// ============================================================================

#[test]
fn rt7_settings_review_row_values_menu_and_toggle_keyboard() {
    let t0 = Instant::now();

    // Formatting rules for all four R-19 cases.
    assert_eq!(format_review_setting_value(false, &NotesExport::Off), "Off");
    assert_eq!(
        format_review_setting_value(true, &NotesExport::Off),
        "On · local only"
    );
    assert_eq!(
        format_review_setting_value(
            true,
            &NotesExport::Obsidian {
                vault: r"C:\Vault".to_string(),
                vault_name: "Work".to_string(),
                folder: "RTT".to_string(),
            }
        ),
        "On · RTT/Review"
    );
    assert_eq!(
        format_review_setting_value(
            true,
            &NotesExport::Notion {
                parent: "p-1".to_string(),
                parent_title: "Team Hub".to_string(),
                review_db: Some("db-1".to_string()),
                review_db_title: Some("Brief Reviews".to_string()),
            }
        ),
        "On · Brief Reviews"
    );
    assert_eq!(
        format_review_setting_value(
            true,
            &NotesExport::Notion {
                parent: "p-1".to_string(),
                parent_title: "Team Hub".to_string(),
                review_db: None,
                review_db_title: None,
            }
        ),
        "On · select database"
    );

    let mut fb = FakeSettingsBackend::with_stored_key();
    fb.send(SettingsCommand::SetExport(NotesExport::Obsidian {
        vault: r"C:\Vault".to_string(),
        vault_name: "Work".to_string(),
        folder: "RTT".to_string(),
    }));
    let _ = fb.poll();

    let mut st = make_base_state();
    st.set_settings_status(fb.status());
    st.open_settings();

    // With room for the full overview, the Review row is visible below Export to with "On · RTT/Review".
    let txt_80 = render_tui_text(&mut st, 80, 28);
    assert!(txt_80.contains("Export to"), "{txt_80}");
    assert!(txt_80.contains("Review"), "{txt_80}");
    assert!(txt_80.contains("On · RTT/Review"), "{txt_80}");

    // Navigate from Provider to the Review row.
    for _ in 0..SettingsRow::NotesReview.index() {
        let _ = st.handle_key(press(KeyCode::Down), t0);
    }
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesReview);

    // At 52x16, scrolling puts Review row cleanly in view without clipping.
    let txt_52 = render_tui_text(&mut st, 52, 16);
    assert!(txt_52.contains("Review"), "{txt_52}");
    assert!(txt_52.contains("On · RTT/Review"), "{txt_52}");

    // On state + Enter -> opens small ReviewMenu (Check now / Off).
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewMenu(menu) => {
            assert_eq!(
                menu.items(),
                &[ReviewMenuItem::CheckNow, ReviewMenuItem::TurnOff]
            );
            assert_eq!(menu.selected(), 0);
        }
        other => panic!("expected ReviewMenu, got {other:?}"),
    }
    let menu_txt = render_tui_text(&mut st, 80, 24);
    assert!(menu_txt.contains(REVIEW_CHECK_NOW_LABEL), "{menu_txt}");
    assert!(menu_txt.contains("Off"), "{menu_txt}");

    // Enter on Check now -> sends SettingsCommand::CheckReviews and returns to Overview.
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::Settings(SettingsCommand::CheckReviews));
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Re-open menu, press Esc -> closes without command.
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // Re-open menu, Down -> Off, Enter -> sends SetReview(false).
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Settings(SettingsCommand::SetReview(false))
    );
    fb.send(SettingsCommand::SetReview(false));
    drain_settings(&mut st, &mut fb);
    assert!(!st.settings_status().notes_review);

    // Off state + Enter (Obsidian) -> toggles directly back On with SetReview(true).
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Settings(SettingsCommand::SetReview(true))
    );
}

// ============================================================================
// RT-7.4: Notion review DB picker — invalid dimmed, RV-10, Off->On chaining
// ============================================================================

#[test]
fn rt7_notion_review_db_picker_invalid_dimmed_and_enable_flow() {
    let t0 = Instant::now();
    let mut fb = FakeSettingsBackend::with_stored_key().with_review_databases(
        sample_review_databases(),
        vec!["Workspace sync delayed".to_string()],
    );
    fb.send(SettingsCommand::SetExport(NotesExport::Notion {
        parent: "p-hub".to_string(),
        parent_title: "Team Hub".to_string(),
        review_db: None,
        review_db_title: None,
    }));
    fb.send(SettingsCommand::SetReview(false));
    let _ = fb.poll();

    let mut st = make_base_state();
    st.set_settings_status(fb.status());
    st.open_settings();
    st.settings_tab_mut().selected_row = SettingsRow::NotesReview;

    // 1. Turning Off -> On for Notion without review_db opens DB listing first.
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Settings(SettingsCommand::ListReviewDatabases)
    );
    assert_eq!(
        st.settings_tab().sub_view,
        SettingsSubView::LoadingReviewDatabases {
            enable_after_select: true
        }
    );

    // Loading state renders spinner text cleanly and Esc cancels.
    let loading_txt = render_tui_text(&mut st, 80, 24);
    assert!(loading_txt.contains("Loading databases…"), "{loading_txt}");
    let (_, cancel_act) = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(cancel_act, TuiAction::Settings(SettingsCommand::Cancel));
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);

    // 2. Re-open and receive DB list -> preselects first valid DB (index 1, skipping index 0).
    let _ = st.handle_key(press(KeyCode::Enter), t0);
    fb.send(SettingsCommand::ListReviewDatabases);
    drain_settings(&mut st, &mut fb);
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewDbPicker(picker) => {
            assert_eq!(picker.selected(), Some(1));
            assert!(picker.has_invalid_items());
        }
        other => panic!("expected ReviewDbPicker, got {other:?}"),
    }

    // Verify rendering: invalid DB dimmed (muted), valid selected bold primary, RV-10 visible.
    let buf_80 = render_tui_buffer(&mut st, 80, 24);
    let txt_80 = buffer_to_text(&buf_80);
    assert!(txt_80.contains("Meeting Archive"), "{txt_80}");
    assert!(txt_80.contains("Brief Reviews"), "{txt_80}");
    assert!(txt_80.contains(REVIEW_DB_INVALID_REASON), "{txt_80}");
    assert!(txt_80.contains("Workspace sync delayed"), "{txt_80}");

    let (inv_x, inv_y) = find_text(&buf_80, "Meeting Archive").expect("invalid db");
    let (val_x, val_y) = find_text(&buf_80, "Brief Reviews").expect("valid db");
    assert_eq!(Some(buf_80[(inv_x, inv_y)].fg), Theme::Dark.muted().fg);
    assert_eq!(
        Some(buf_80[(val_x, val_y)].fg),
        Theme::Dark.primary_bold().fg
    );

    // 3. Keyboard navigation skips invalid index 0 and invalid index 2.
    assert_eq!(
        st.handle_key(press(KeyCode::Up), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewDbPicker(picker) => assert_eq!(picker.selected(), Some(3)),
        other => panic!("expected ReviewDbPicker, got {other:?}"),
    }
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewDbPicker(picker) => assert_eq!(picker.selected(), Some(1)),
        other => panic!("expected ReviewDbPicker, got {other:?}"),
    }

    // 4. Confirming valid DB sends SetReviewDatabase, then chains SetReview(true) after Status.
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Settings(SettingsCommand::SetReviewDatabase {
            id: "db-reviews".to_string(),
            title: "Brief Reviews".to_string(),
        })
    );
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
    fb.send(SettingsCommand::SetReviewDatabase {
        id: "db-reviews".to_string(),
        title: "Brief Reviews".to_string(),
    });
    drain_settings(&mut st, &mut fb);
    assert!(st.settings_status().notes_review);
    assert!(
        fb.commands().contains(&SettingsCommand::SetReview(true)),
        "expected chained SetReview(true), commands: {:?}",
        fb.commands()
    );
    let txt_after = render_tui_text(&mut st, 80, 24);
    assert!(txt_after.contains("On · Brief Reviews"), "{txt_after}");

    // 5. All-invalid database list: nothing selectable, Enter does nothing, RV-10 still shown
    //    even on a 52x16 viewport with >10 databases (scrolling list).
    let many_invalid: Vec<ReviewDatabase> = (1..=12)
        .map(|i| ReviewDatabase {
            id: format!("inv-{i:02}"),
            title: format!("Legacy DB {i:02}"),
            valid: false,
        })
        .collect();
    let mut fb_bad =
        FakeSettingsBackend::with_stored_key().with_review_databases(many_invalid, vec![]);
    fb_bad.send(SettingsCommand::SetExport(NotesExport::Notion {
        parent: "p-hub".to_string(),
        parent_title: "Team Hub".to_string(),
        review_db: None,
        review_db_title: None,
    }));
    fb_bad.send(SettingsCommand::SetReview(false));
    let _ = fb_bad.poll();

    let mut st_bad = make_base_state();
    st_bad.set_settings_status(fb_bad.status());
    st_bad.open_settings();
    st_bad.settings_tab_mut().selected_row = SettingsRow::NotesReview;
    let _ = st_bad.handle_key(press(KeyCode::Enter), t0);
    fb_bad.send(SettingsCommand::ListReviewDatabases);
    drain_settings(&mut st_bad, &mut fb_bad);

    assert_eq!(
        st_bad.handle_key(press(KeyCode::Enter), t0),
        (false, TuiAction::None)
    );
    let txt_bad_52 = render_tui_text(&mut st_bad, 52, 16);
    assert!(
        inner_collapsed_text(&txt_bad_52).contains(REVIEW_DB_INVALID_REASON),
        "RV-10 must stay visible on 52x16 even with 12 databases:\n{txt_bad_52}"
    );
}

// ============================================================================
// RT-7.5: Mouse targets for Review row, ReviewMenu, and ReviewDbPicker (R-20)
// ============================================================================

#[test]
fn rt7_mouse_targets_review_row_menu_and_db_picker() {
    let t0 = Instant::now();
    let mut fb = FakeSettingsBackend::with_stored_key()
        .with_review_databases(sample_review_databases(), Vec::new());
    fb.send(SettingsCommand::SetExport(NotesExport::Notion {
        parent: "p-hub".to_string(),
        parent_title: "Team Hub".to_string(),
        review_db: Some("db-reviews".to_string()),
        review_db_title: Some("Brief Reviews".to_string()),
    }));
    let _ = fb.poll();

    let mut st = make_base_state();
    st.set_settings_status(fb.status());
    st.open_settings();

    // 1. Single-click Review row selects it; slow second click opens ReviewMenu.
    let buf0 = render_to_buffer(&mut st, 80, 28);
    let (rev_x, rev_y) = find_text(&buf0, "On · Brief Reviews").expect("Review row");
    assert_eq!(click(&mut st, rev_x, rev_y, t0), (true, TuiAction::None));
    assert_eq!(st.settings_tab().selected_row, SettingsRow::NotesReview);

    let t1 = t0 + Duration::from_millis(DOUBLE_CLICK_MS + 100);
    assert_eq!(click(&mut st, rev_x, rev_y, t1), (true, TuiAction::None));
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ReviewMenu(_)
    ));

    // 2. Inside ReviewMenu dropdown: clicking item confirms; clicking outside closes dropdown only.
    let buf_menu = render_to_buffer(&mut st, 80, 24);
    let (chg_x, chg_y) = find_text(&buf_menu, "Change database").expect("Change database item");
    let t2 = t1 + Duration::from_secs(1);
    assert_eq!(
        click(&mut st, chg_x, chg_y, t2),
        (
            true,
            TuiAction::Settings(SettingsCommand::ListReviewDatabases)
        )
    );
    fb.send(SettingsCommand::ListReviewDatabases);
    drain_settings(&mut st, &mut fb);
    assert!(matches!(
        st.settings_tab().sub_view,
        SettingsSubView::ReviewDbPicker(_)
    ));

    // 3. Inside ReviewDbPicker dropdown:
    //    - Clicking or double-clicking a dimmed invalid row does NOTHING.
    //    - Wheel moves selection between valid rows.
    //    - Single-click on a valid row confirms SetReviewDatabase (`setpop-plan` 3.3).
    //    - Clicking outside dropdown closes only the dropdown (popup stays open).
    let buf_db = render_to_buffer(&mut st, 80, 24);
    let (inv_x, inv_y) = find_text(&buf_db, "Meeting Archive").expect("invalid DB row");
    let (team_x, team_y) = find_text(&buf_db, "Team Decisions").expect("valid DB row");

    let t4 = t2 + Duration::from_secs(1);
    assert_eq!(click(&mut st, inv_x, inv_y, t4), (false, TuiAction::None));
    assert_eq!(
        double_click(&mut st, inv_x, inv_y, t4 + Duration::from_secs(1)),
        (false, TuiAction::None)
    );
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewDbPicker(picker) => assert_eq!(picker.selected(), Some(1)),
        other => panic!("expected ReviewDbPicker, got {other:?}"),
    }

    // Wheel down over invalid row still scrolls valid selection (1 -> 3).
    let t5 = t4 + Duration::from_secs(2);
    assert_eq!(
        wheel(&mut st, inv_x, inv_y, true, t5),
        (true, TuiAction::None)
    );
    match &st.settings_tab().sub_view {
        SettingsSubView::ReviewDbPicker(picker) => assert_eq!(picker.selected(), Some(3)),
        other => panic!("expected ReviewDbPicker, got {other:?}"),
    }
    // Wheel up back to 1.
    assert_eq!(
        wheel(&mut st, inv_x, inv_y, false, t5),
        (true, TuiAction::None)
    );

    // Single-click valid row 3 fires SetReviewDatabase and closes dropdown (popup stays open).
    let t6 = t5 + Duration::from_secs(1);
    assert_eq!(
        click(&mut st, team_x, team_y, t6),
        (
            true,
            TuiAction::Settings(SettingsCommand::SetReviewDatabase {
                id: "db-team".to_string(),
                title: "Team Decisions".to_string(),
            })
        )
    );
    assert!(st.is_settings_open());
    assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
}

// ============================================================================
// RT-7.6: Deterministic 80x24 and 52x16 captures (`tests/fixtures/review-captures.md`)
// ============================================================================

fn build_review_captures_markdown() -> String {
    let t0 = Instant::now();
    let mut out = String::new();
    out.push_str("# W3 Review UI Screen Captures (RT-7)\n\n");
    out.push_str(
        "Generated via `ratatui::TestBackend` with synthetic data (zero windows, zero sound, zero network calls).\n\n",
    );

    let mut append_pair = |section_title: &str, state: &mut TuiState| {
        out.push_str(&format!("## {section_title}\n\n"));
        for (w, h) in [(80u16, 24u16), (52u16, 16u16)] {
            let rendered =
                rtt_tui::test_support::normalize_capture_version(&render_tui_text(state, w, h));
            for line in rendered.lines() {
                assert!(
                    display_width(line) <= usize::from(w),
                    "capture `{section_title}` ({w}x{h}) exceeded width {w}: `{line}`"
                );
            }
            out.push_str(&format!("### {section_title} ({w}x{h})\n\n```text\n"));
            out.push_str(&rendered);
            out.push_str("\n```\n\n");
        }
    };

    // 1. Live tab — brief proposed + 2 in review on status bar
    {
        let mut st = make_base_state();
        st.apply_update(UiUpdate::Notes(sample_notes_view(ReviewState::Proposed {
            target: "Obsidian · RTT/Review".to_string(),
        })));
        st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Work".to_string(),
        }));
        st.apply_update(UiUpdate::ReviewStatus(ReviewStatus { pending: 2 }));
        append_pair("1. Live — Brief Proposed & 2 in Review", &mut st);
    }

    // 2. Live tab — brief merged
    {
        let mut st = make_base_state();
        st.apply_update(UiUpdate::Notes(sample_notes_view(ReviewState::Merged {
            target: "RTT/Decisions".to_string(),
        })));
        st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
            target: "Obsidian · Work".to_string(),
        }));
        append_pair("2. Live — Brief Merged", &mut st);
    }

    // 3. Settings — Notes section with Review row (Obsidian On · RTT/Review)
    {
        let mut fb = FakeSettingsBackend::with_stored_key();
        fb.send(SettingsCommand::SetExport(NotesExport::Obsidian {
            vault: r"C:\Vault".to_string(),
            vault_name: "Work".to_string(),
            folder: "RTT".to_string(),
        }));
        let _ = fb.poll();
        let mut st = make_base_state();
        st.set_settings_status(fb.status());
        st.open_settings();
        st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
        append_pair("3. Settings — Review Row (On · RTT/Review)", &mut st);
    }

    // 4. Settings — Review action menu (Check now / Off)
    {
        let mut fb = FakeSettingsBackend::with_stored_key();
        fb.send(SettingsCommand::SetExport(NotesExport::Obsidian {
            vault: r"C:\Vault".to_string(),
            vault_name: "Work".to_string(),
            folder: "RTT".to_string(),
        }));
        let _ = fb.poll();
        let mut st = make_base_state();
        st.set_settings_status(fb.status());
        st.open_settings();
        st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        append_pair("4. Settings — Review Menu", &mut st);
    }

    // 5. Settings — Notion review database picker (valid + dimmed invalid + RV-10)
    {
        let mut fb = FakeSettingsBackend::with_stored_key()
            .with_review_databases(sample_review_databases(), Vec::new());
        fb.send(SettingsCommand::SetExport(NotesExport::Notion {
            parent: "p-hub".to_string(),
            parent_title: "Team Hub".to_string(),
            review_db: None,
            review_db_title: None,
        }));
        fb.send(SettingsCommand::SetReview(false));
        let _ = fb.poll();
        let mut st = make_base_state();
        st.set_settings_status(fb.status());
        st.open_settings();
        st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        fb.send(SettingsCommand::ListReviewDatabases);
        drain_settings(&mut st, &mut fb);
        append_pair("5. Settings — Notion Review Database Picker", &mut st);
    }

    out.pop(); // Drop the final inter-section separator.
    out
}

#[test]
fn rt7_captures_80x24_and_52x16_match_report() {
    let generated = build_review_captures_markdown();
    let report_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("review-captures.md");

    if std::env::var_os("RTT_UPDATE_CAPTURES").is_some() {
        fs::write(&report_path, &generated).expect("write review-captures.md");
    }

    let on_disk = fs::read_to_string(&report_path).unwrap_or_else(|e| {
        panic!(
            "missing {} ({e}); run with RTT_UPDATE_CAPTURES=1 to generate",
            report_path.display()
        )
    });
    assert_eq!(
        on_disk.replace("\r\n", "\n"),
        generated.replace("\r\n", "\n"),
        "tests/fixtures/review-captures.md is out of date"
    );
}
