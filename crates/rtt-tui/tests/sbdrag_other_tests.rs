//! Synthetic-mouse TestBackend tests for SBDRAG M1 W3 screens:
//! Sessions, Player, Settings popup overview, and Settings dropdown/list pickers
//! (`docs/sbdrag-plan.md` sections 2 & 5, SB-1..SB-8).

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, Destination, Lang, ModelInfo, ModelKind, ModelPurpose, NotesExport, Price,
    Provider, ReviewDatabase, Speaker, Timestamp,
};
use rtt_session_core::{
    AudioPos, CaptionLocaleState, LanguageStatus, PlayerStatus, SessionCommand, SessionId,
    SessionSummary, SessionUpdate, SettingsBackend, SettingsUpdate, TranscriptLine,
};
use rtt_tui::test_support::{
    buffer_to_text, click, find_text, normalize_capture_version, render_to_buffer, wheel,
};
use rtt_tui::{
    display_width, ActiveTab, FakeSettingsBackend, HitTarget, ScrollTarget, SettingsRow,
    SettingsSubView, Theme, TuiAction, TuiState,
};
use time::UtcOffset;

fn press_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn mouse_down(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_drag(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_up(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn expected_scroll_top(sb: Rect, total: usize, viewport_h: usize, y: u16) -> usize {
    let max_scroll = total.saturating_sub(viewport_h);
    if sb.height <= 1 || max_scroll == 0 {
        return 0;
    }
    let max_p = usize::from(sb.height - 1);
    let p = usize::from(y.saturating_sub(sb.y)).min(max_p);
    let num = (p as u128) * (max_scroll as u128) + (max_p as u128) / 2;
    (num / (max_p as u128)) as usize
}

fn find_scrollbar_rect(state: &TuiState, target: ScrollTarget) -> Rect {
    state
        .hit_map()
        .entries()
        .iter()
        .rev()
        .find_map(|&(rect, hit)| (hit == HitTarget::Scrollbar(target)).then_some(rect))
        .unwrap_or_else(|| panic!("expected HitTarget::Scrollbar({target:?}) in hit_map"))
}

fn make_base_state() -> TuiState {
    let mut state = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let fb = FakeSettingsBackend::with_stored_key();
    state.set_settings_status(fb.status());
    state.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
    state.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    state
}

fn make_sessions(count: usize) -> Vec<SessionSummary> {
    let base_ms = 1_795_900_000_000i64;
    (0..count)
        .map(|i| SessionSummary {
            id: SessionId(format!("20261129-{i:04}")),
            name: format!("Session {i:02}"),
            created_at: Timestamp::from_millis(base_ms - (i as i64) * 60_000),
            total_duration_ms: 90_000,
            parts: 1,
            lines: 12,
            has_translation: true,
            external: false,
            missing_media: false,
        })
        .collect()
}

fn make_transcript(count: usize) -> Vec<TranscriptLine> {
    let base_ms = 1_795_900_000_000i64;
    (0..count)
        .map(|i| TranscriptLine {
            sentence: (i + 1) as u64,
            pos: AudioPos {
                part: 1,
                offset_ms: (i as u64) * 5_000,
            },
            end_ms: Some(((i + 1) as u64) * 5_000 - 500),
            at: Timestamp::from_millis(base_ms + (i as i64) * 5_000),
            speaker: Some(Speaker::Them),
            lang: None,
            source: format!("Transcript source line {i:02} with enough words to render cleanly."),
            translation: Some(format!(
                "Translated line {i:02} for playback scrolling test."
            )),
            speaker_label: None,
        })
        .collect()
}

fn make_models(count: usize) -> Vec<ModelInfo> {
    (1..=count)
        .map(|i| ModelInfo {
            id: format!("gpt-5.{i:02}-mini"),
            kind: ModelKind::Chat,
            suggested: i == 1,
            price: Some(Price {
                input: 0.25,
                cached_input: 0.025,
                output: 1.00,
            }),
        })
        .collect()
}

#[test]
fn sbdrag_sessions_press_drag_outside_release_wheel_and_row_clicks() {
    let t0 = Instant::now();
    let mut state = make_base_state();
    state.select_tab(ActiveTab::Sessions);
    state.set_sessions_dir_display(r"C:\Users\demo\Sessions");
    state.apply_session_update(SessionUpdate::List(make_sessions(35)));

    let _ = render_to_buffer(&mut state, 80, 24);
    let sb = find_scrollbar_rect(&state, ScrollTarget::Sessions);
    let viewport_h = usize::from(sb.height);
    assert!(viewport_h > 0 && viewport_h < 35);
    assert_eq!(state.session_scroll_top(), 0);

    // Press midpoint on scrollbar -> jumps directly per SB-2 formula.
    let mid_y = sb.y + sb.height / 2;
    let (changed, action) = state.handle_mouse(mouse_down(sb.x, mid_y), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    let expected_mid = expected_scroll_top(sb, 35, viewport_h, mid_y);
    assert_eq!(state.session_scroll_top(), expected_mid);

    // Wheel while dragging is ignored (C0-2).
    let (w_changed, _) = wheel(
        &mut state,
        sb.x,
        mid_y,
        false,
        t0 + Duration::from_millis(10),
    );
    assert!(!w_changed);
    assert_eq!(state.session_scroll_top(), expected_mid);

    // Drag outside scrollbar column to bottom (and below) -> reaches max_scroll.
    let (changed, _) = state.handle_mouse(
        mouse_drag(sb.x.saturating_sub(25), sb.bottom() + 4),
        t0 + Duration::from_millis(20),
    );
    assert!(changed);
    assert_eq!(state.session_scroll_top(), 35 - viewport_h);

    // Drag back to top outside column -> reaches 0.
    let (changed, _) = state.handle_mouse(mouse_drag(0, 0), t0 + Duration::from_millis(30));
    assert!(changed);
    assert_eq!(state.session_scroll_top(), 0);

    // Drag to 3/4 down and release -> stays there after release and subsequent render.
    let q3_y = sb.y + (sb.height * 3) / 4;
    let _ = state.handle_mouse(mouse_drag(5, q3_y), t0 + Duration::from_millis(40));
    let expected_q3 = expected_scroll_top(sb, 35, viewport_h, q3_y);
    let (_, _) = state.handle_mouse(mouse_up(5, q3_y), t0 + Duration::from_millis(50));
    let buf = render_to_buffer(&mut state, 80, 24);
    assert_eq!(state.session_scroll_top(), expected_q3);
    // Further drag after release does nothing.
    let (post_drag, _) = state.handle_mouse(mouse_drag(sb.x, sb.y), t0 + Duration::from_millis(60));
    assert!(!post_drag);
    assert_eq!(state.session_scroll_top(), expected_q3);

    // SB-6: Wheel over scrollbar scrolls like normal list wheel.
    let sel_before = state.session_selected();
    let (w_ok, _) = wheel(
        &mut state,
        sb.x,
        sb.y,
        false,
        t0 + Duration::from_millis(70),
    );
    assert!(w_ok);
    assert!(state.session_selected() < sel_before);

    // Existing row click still selects clicked session.
    let first_visible = format!("Session {:02}", expected_q3);
    let (rx, ry) = find_text(&buf, &first_visible).expect("visible dragged session row");
    let (_, _) = click(&mut state, rx, ry, t0 + Duration::from_millis(80));
    assert_eq!(state.session_selected(), expected_q3);
}

#[test]
fn sbdrag_player_press_drag_outside_release_wheel_and_click() {
    let t0 = Instant::now();
    let mut state = make_base_state();
    state.apply_session_update(SessionUpdate::Player(PlayerStatus::Open {
        session: SessionId("20261129-play".to_string()),
        title: "Architecture review".to_string(),
        duration_ms: Some(180_000),
        position_ms: 5_000,
        playing: true,
        finished: false,
        current_line: Some(0),
        live_transcribing: false,
    }));
    state.apply_session_update(SessionUpdate::Transcript(make_transcript(30)));

    let _ = render_to_buffer(&mut state, 80, 24);
    assert!(state.is_player_following());
    let sb = find_scrollbar_rect(&state, ScrollTarget::Player);
    let viewport_h = usize::from(sb.height);
    assert!(viewport_h > 0);
    assert_eq!(state.player_scroll_top(), 0);

    // Press bottom of scrollbar -> disengages follow and moves to max_scroll.
    let bottom_y = sb.bottom().saturating_sub(1);
    let (changed, action) = state.handle_mouse(mouse_down(sb.x, bottom_y), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(!state.is_player_following());
    let max_scroll = state.player_scroll_top();
    assert!(max_scroll > 0);

    // Drag outside pane to midpoint -> matches exact SB-2 formula.
    let total_lines = max_scroll + viewport_h;
    let mid_y = sb.y + sb.height / 2;
    let (changed, _) = state.handle_mouse(mouse_drag(2, mid_y), t0 + Duration::from_millis(20));
    assert!(changed);
    let expected_mid = expected_scroll_top(sb, total_lines, viewport_h, mid_y);
    assert_eq!(state.player_scroll_top(), expected_mid);

    // Release -> stays pinned at dragged scroll_top across re-renders.
    let (_, _) = state.handle_mouse(mouse_up(2, mid_y), t0 + Duration::from_millis(30));
    let _ = render_to_buffer(&mut state, 80, 24);
    assert_eq!(state.player_scroll_top(), expected_mid);

    // SB-6: Wheel over scrollbar moves transcript selection like normal wheel.
    let (w_changed, _) = wheel(
        &mut state,
        sb.x,
        mid_y,
        true,
        t0 + Duration::from_millis(40),
    );
    assert!(w_changed);

    // End key still re-engages follow.
    let (end_changed, _) =
        state.handle_key(press_key(KeyCode::End), t0 + Duration::from_millis(50));
    assert!(end_changed);
    assert!(state.is_player_following());

    // Existing line click still selects a visible line and disengages follow.
    let buf2 = render_to_buffer(&mut state, 80, 24);
    let (lx1, ly1) = find_text(&buf2, "Translated line 01").expect("line 01 visible after End");
    let (clicked, act) = click(&mut state, lx1, ly1, t0 + Duration::from_millis(60));
    assert!(clicked);
    assert_eq!(act, TuiAction::None);
    assert!(!state.is_player_following());
    assert_eq!(state.player_selected(), 1);

    // Existing double-click still emits SeekToLine.
    let (lx0, ly0) = find_text(&buf2, "Translated line 00").expect("line 00 visible after End");
    let _ = click(&mut state, lx0, ly0, t0 + Duration::from_millis(70));
    let (_, act2) = click(&mut state, lx0, ly0, t0 + Duration::from_millis(120));
    assert_eq!(act2, TuiAction::Session(SessionCommand::SeekToLine(0)));
}

#[test]
fn sbdrag_settings_popup_overview_drag_keeps_popup_open_and_preserves_clicks() {
    let t0 = Instant::now();
    let mut state = make_base_state();
    state.open_settings();

    // At 52x16 the Settings popup overview overflows and renders a scrollbar.
    let _ = render_to_buffer(&mut state, 52, 16);
    let sb = find_scrollbar_rect(&state, ScrollTarget::SettingsPopup);
    let viewport_h = usize::from(sb.height);
    assert!(viewport_h > 0);
    assert_eq!(state.settings_tab().overview_scroll_top, 0);

    // Press bottom of overview scrollbar -> scrolls to bottom, popup stays open!
    let bottom_y = sb.bottom().saturating_sub(1);
    let (changed, action) = state.handle_mouse(mouse_down(sb.x, bottom_y), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(state.is_settings_open());
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::Overview
    ));
    let bottom_scroll = state.settings_tab().overview_scroll_top;
    assert!(bottom_scroll > 0);

    // Drag far outside the popup -> still scrolls and never closes popup.
    let (changed, _) = state.handle_mouse(mouse_drag(0, sb.y), t0 + Duration::from_millis(20));
    assert!(changed);
    assert_eq!(state.settings_tab().overview_scroll_top, 0);
    assert!(state.is_settings_open());

    // Drag back to bottom and release outside popup -> stays open and reveals Review row.
    let _ = state.handle_mouse(mouse_drag(0, bottom_y), t0 + Duration::from_millis(30));
    let _ = state.handle_mouse(mouse_up(0, bottom_y), t0 + Duration::from_millis(40));
    assert!(state.is_settings_open());
    let buf = render_to_buffer(&mut state, 52, 16);
    assert_eq!(state.settings_tab().overview_scroll_top, bottom_scroll);
    assert!(find_text(&buf, "Review").is_some());

    // SB-6: Wheel over overview scrollbar still steps selected row.
    let row_before = state.settings_tab().selected_row;
    let (w_ok, _) = wheel(&mut state, sb.x, sb.y, true, t0 + Duration::from_millis(50));
    assert!(w_ok);
    assert_ne!(state.settings_tab().selected_row, row_before);

    // Clicking outside the popup (backdrop) still closes popup.
    let (closed, _) = click(&mut state, 0, 1, t0 + Duration::from_millis(60));
    assert!(closed);
    assert!(!state.is_settings_open());
}

#[test]
fn sbdrag_settings_dropdown_and_model_list_never_close_and_follow_pointer() {
    let t0 = Instant::now();
    let mut state = make_base_state();
    state.open_settings();

    // 1) Language dropdown (Translate to has 16 items -> overflows 10 visible rows).
    state.settings_tab_mut().selected_row = SettingsRow::TargetLang;
    let _ = state.handle_key(press_key(KeyCode::Enter), t0);
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));

    let _ = render_to_buffer(&mut state, 80, 24);
    let sb = find_scrollbar_rect(&state, ScrollTarget::SettingsList);
    let viewport_h = usize::from(sb.height);
    assert!(viewport_h > 0 && viewport_h < Lang::ALL.len());

    // Press bottom of dropdown scrollbar -> jumps to max_scroll, dropdown & popup stay open!
    let bottom_y = sb.bottom().saturating_sub(1);
    let (changed, action) = state.handle_mouse(mouse_down(sb.x, bottom_y), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(state.is_settings_open());
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    let max_scroll = Lang::ALL.len() - viewport_h;
    if let SettingsSubView::Dropdown(ref dd) = state.settings_tab().sub_view {
        assert_eq!(dd.scroll_top(), max_scroll);
        let sel = dd.selected().expect("enabled row selected");
        assert!(sel >= max_scroll && sel < Lang::ALL.len());
    }

    // Drag outside BOTH dropdown and popup to midpoint, then release outside -> stays open!
    let mid_y = sb.y + sb.height / 2;
    let (changed, _) = state.handle_mouse(mouse_drag(0, mid_y), t0 + Duration::from_millis(20));
    assert!(changed);
    let expected_mid = expected_scroll_top(sb, Lang::ALL.len(), viewport_h, mid_y);
    let _ = state.handle_mouse(mouse_up(0, mid_y), t0 + Duration::from_millis(30));
    assert!(state.is_settings_open());
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::Dropdown(_)
    ));
    let buf = render_to_buffer(&mut state, 80, 24);
    if let SettingsSubView::Dropdown(ref dd) = state.settings_tab().sub_view {
        assert_eq!(dd.scroll_top(), expected_mid);
    }

    if std::env::var_os("RTT_PRINT_SBDRAG_CAPTURE").is_some() {
        let cap = normalize_capture_version(&buffer_to_text(&buf));
        println!("### Settings Translate-to Dropdown After Scrollbar Drag (80x24)\n\n```text\n{cap}\n```");
    }
    for line in normalize_capture_version(&buffer_to_text(&buf)).lines() {
        assert!(display_width(line) <= 80);
    }

    // SB-6: Wheel over dropdown scrollbar still moves selection.
    let sel_before = match &state.settings_tab().sub_view {
        SettingsSubView::Dropdown(dd) => dd.selected(),
        _ => None,
    };
    let (w_ok, _) = wheel(
        &mut state,
        sb.x,
        mid_y,
        true,
        t0 + Duration::from_millis(40),
    );
    assert!(w_ok);
    if let SettingsSubView::Dropdown(ref dd) = state.settings_tab().sub_view {
        assert_ne!(dd.selected(), sel_before);
    }

    // Clicking outside dropdown still closes ONLY the dropdown (popup stays open).
    let (closed_dd, _) = click(&mut state, 0, 1, t0 + Duration::from_millis(50));
    assert!(closed_dd);
    assert!(state.is_settings_open());
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::Overview
    ));

    // 2) Model dropdown (16 chat models).
    state.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
    let _ = state.handle_key(press_key(KeyCode::Enter), t0 + Duration::from_millis(60));
    let _ = state.apply_settings_update(SettingsUpdate::Models {
        pending: false,
        provider: Provider::OpenAi,
        last4: "f2a9".to_string(),
        chat: make_models(16),
        speech: Vec::new(),
    });
    let _ = render_to_buffer(&mut state, 80, 24);
    let model_sb = find_scrollbar_rect(&state, ScrollTarget::SettingsList);
    let model_vh = usize::from(model_sb.height);
    let model_bottom = model_sb.bottom().saturating_sub(1);
    let (m_changed, _) = state.handle_mouse(
        mouse_down(model_sb.x, model_bottom),
        t0 + Duration::from_millis(70),
    );
    assert!(m_changed);
    assert!(matches!(
        state.settings_tab().sub_view,
        SettingsSubView::ModelPicker(_)
    ));
    if let SettingsSubView::ModelPicker(ref picker) = state.settings_tab().sub_view {
        assert_eq!(picker.scroll_top(), 16 - model_vh);
        assert!(picker.selected() >= 16 - model_vh);
    }
    let _ = state.handle_mouse(mouse_drag(0, model_sb.y), t0 + Duration::from_millis(80));
    let _ = state.handle_mouse(mouse_up(0, model_sb.y), t0 + Duration::from_millis(90));
    let _ = render_to_buffer(&mut state, 80, 24);
    if let SettingsSubView::ModelPicker(ref picker) = state.settings_tab().sub_view {
        assert_eq!(picker.scroll_top(), 0);
        assert!(picker.selected() < model_vh);
    }
}

#[test]
fn sbdrag_destination_review_db_and_full_popup_model_pickers() {
    let t0 = Instant::now();
    let mut state = make_base_state();
    state.open_settings();

    // 1) Destination picker dropdown with 14 destinations.
    state.settings_tab_mut().selected_row = SettingsRow::NotesExport;
    let _ = state.handle_key(press_key(KeyCode::Enter), t0);
    let dests: Vec<Destination> = (0..14)
        .map(|i| Destination {
            label: format!("Obsidian · Vault {i:02}"),
            export: NotesExport::Obsidian {
                vault: format!("C:\\Vaults\\Vault{i:02}"),
                vault_name: format!("Vault {i:02}"),
                folder: "RTT".to_string(),
            },
        })
        .collect();
    let _ = state.apply_settings_update(SettingsUpdate::Destinations {
        items: dests,
        problems: Vec::new(),
    });
    let _ = render_to_buffer(&mut state, 80, 24);
    let sb = find_scrollbar_rect(&state, ScrollTarget::SettingsList);
    let vh = usize::from(sb.height);
    let bottom_y = sb.bottom().saturating_sub(1);
    let (changed, _) = state.handle_mouse(mouse_down(sb.x, bottom_y), t0);
    assert!(changed);
    let _ = state.handle_mouse(mouse_up(0, bottom_y), t0 + Duration::from_millis(20));
    let _ = render_to_buffer(&mut state, 80, 24);
    if let SettingsSubView::DestinationPicker(ref picker) = state.settings_tab().sub_view {
        // DestinationPicker prepends "Off", so 14 vaults => 15 total items.
        assert_eq!(picker.scroll_top(), picker.items().len() - vh);
    } else {
        panic!("destination picker should remain open");
    }
    let _ = state.handle_key(press_key(KeyCode::Esc), t0 + Duration::from_millis(30));

    // 2) Notion Review DB picker with mixed valid & invalid databases (never selects invalid).
    let dbs: Vec<ReviewDatabase> = (0..14)
        .map(|i| ReviewDatabase {
            id: format!("db-{i:02}"),
            title: format!("Database {i:02}"),
            valid: i == 0 || i == 13,
        })
        .collect();
    state.settings_tab_mut().sub_view = SettingsSubView::ReviewDbPicker(
        rtt_tui::ReviewDbPickerState::new(dbs, Vec::new(), Some("db-00"), false),
    );
    let _ = render_to_buffer(&mut state, 80, 24);
    let db_sb = find_scrollbar_rect(&state, ScrollTarget::SettingsList);
    let db_vh = usize::from(db_sb.height);
    let db_bottom = db_sb.bottom().saturating_sub(1);
    let (changed, _) = state.handle_mouse(
        mouse_down(db_sb.x, db_bottom),
        t0 + Duration::from_millis(40),
    );
    assert!(changed);
    let _ = state.handle_mouse(mouse_up(0, db_bottom), t0 + Duration::from_millis(50));
    let _ = render_to_buffer(&mut state, 80, 24);
    if let SettingsSubView::ReviewDbPicker(ref picker) = state.settings_tab().sub_view {
        assert_eq!(picker.scroll_top(), 14 - db_vh);
        assert_eq!(picker.selected(), Some(13));
    } else {
        panic!("review db picker should remain open");
    }

    // 3) Full-popup post-key ModelPicker (probe_both_then_apply = true) at 80x24.
    state.settings_tab_mut().sub_view = SettingsSubView::ModelPicker(
        rtt_tui::ModelPickerState::new(ModelPurpose::Translate, true, make_models(24), 0, None),
    );
    let _ = render_to_buffer(&mut state, 80, 24);
    let full_sb = find_scrollbar_rect(&state, ScrollTarget::SettingsList);
    let full_vh = usize::from(full_sb.height);
    assert!(full_vh < 24);
    let full_bottom = full_sb.bottom().saturating_sub(1);
    let (changed, _) = state.handle_mouse(
        mouse_down(full_sb.x, full_bottom),
        t0 + Duration::from_millis(60),
    );
    assert!(changed);
    let _ = state.handle_mouse(mouse_up(0, full_bottom), t0 + Duration::from_millis(70));
    let _ = render_to_buffer(&mut state, 80, 24);
    if let SettingsSubView::ModelPicker(ref picker) = state.settings_tab().sub_view {
        assert_eq!(picker.scroll_top(), 24 - full_vh);
    } else {
        panic!("full-popup model picker should remain open");
    }
}
