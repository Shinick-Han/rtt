#[cfg(test)]
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState,
    SentenceId, Speaker, StatsSnapshot, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, SessionCommand, SessionUpdate,
};
use rtt_uicommon::history::MAX_HISTORY_ENTRIES;
use throbber_widgets_tui::BRAILLE_SIX;
use time::UtcOffset;

use crate::chrome::{render_tui, SCROLLBAR_THUMB_SYMBOL};
use crate::current_renderer::{CurrentSentenceInput, CurrentSentenceRenderer};
use crate::state::tests::{
    assert_no_background_colors, assert_no_dim_and_no_bg, assert_plain_fg_and_no_bg,
    buffer_to_text, entry, find_substr_x, mk_entry, press, render_to_buffer, sample_replies,
    sample_reply_output,
};
use crate::state::{ActiveTab, DisplayMode, LangPanelRow, TuiAction, TuiState};
use crate::theme::Theme;
use crate::wrap::display_width;

#[test]
fn handles_all_3_5_keys_including_korean_and_release_filtering() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let now = Instant::now();

    // Release events are ignored on Windows
    let mut rel = press(KeyCode::Char('q'));
    rel.kind = KeyEventKind::Release;
    assert_eq!(st.handle_key(rel, now), (false, TuiAction::None));

    // Enter / Space / r / R / ㄱ -> RequestReply
    for code in [
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Char('r'),
        KeyCode::Char('R'),
        KeyCode::Char('ㄱ'),
    ] {
        assert_eq!(
            st.handle_key(press(code), now),
            (false, TuiAction::Command(UiCommand::RequestReply))
        );
    }

    // Ctrl/Alt + Enter or Space are ignored
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL), now),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::ALT), now),
        (false, TuiAction::None)
    );

    // Generating ignores duplicate requests and accepts Esc to cancel.
    st.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: String::new(),
    }));
    for code in [KeyCode::Enter, KeyCode::Char(' '), KeyCode::Char('r')] {
        assert_eq!(st.handle_key(press(code), now), (false, TuiAction::None));
    }

    assert_eq!(
        st.handle_key(press(KeyCode::Esc), now),
        (false, TuiAction::Command(UiCommand::CancelReply))
    );

    // Structured replies: 1-3 copy + 1s timer expiry + Esc dismiss
    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
    assert!(st.is_reply_open());

    assert_eq!(
        st.handle_key(press(KeyCode::Char('2')), now),
        (
            true,
            TuiAction::CopyToClipboard("Second reply.".to_string())
        )
    );
    assert_eq!(st.copied_index(), Some(1));
    assert!(!st.tick(now + Duration::from_millis(500)));
    assert_eq!(st.copied_index(), Some(1));
    assert!(st.tick(now + Duration::from_secs(1)));
    assert_eq!(st.copied_index(), None);

    // Esc closes replies
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), now),
        (true, TuiAction::None)
    );
    assert!(!st.is_reply_open());

    // 1-3 ignored when replies closed
    assert_eq!(
        st.handle_key(press(KeyCode::Char('1')), now),
        (false, TuiAction::None)
    );

    // q / Q / ㅂ -> Quit; Ctrl+C without a selection is copy-only (no quit on LiveIdle, keep-plan 3.5).
    for ch in ['q', 'Q', 'ㅂ'] {
        assert_eq!(
            st.handle_key(press(KeyCode::Char(ch)), now),
            (false, TuiAction::Command(UiCommand::Quit))
        );
    }
    assert_eq!(
        st.handle_key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            now
        ),
        (false, TuiAction::None)
    );
}

#[test]
fn follow_mode_pauses_on_scroll_up_stays_stationary_on_new_entries_and_resumes_on_end() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let now = Instant::now();

    // Simulate 50 virtual lines in a 10-row viewport -> max_scroll = 40.
    assert_eq!(st.sync_scroll_metrics(50, 10), 40);
    assert!(st.is_following());

    // Up arrow moves to 39 and disables follow.
    assert_eq!(
        st.handle_key(press(KeyCode::Up), now),
        (true, TuiAction::None)
    );
    assert!(!st.is_following());
    assert_eq!(st.scroll_top(), 39);

    // PageUp moves up by viewport_height - 1 = 9 -> 30.
    assert_eq!(
        st.handle_key(press(KeyCode::PageUp), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), 30);

    // New entries increase total_lines to 60; scroll_top MUST stay at 30!
    assert_eq!(st.sync_scroll_metrics(60, 10), 30);
    assert!(!st.is_following());

    // Down / PageDown advance downward; reaching bottom re-enables follow.
    assert_eq!(
        st.handle_key(press(KeyCode::Down), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), 31);

    assert_eq!(
        st.handle_key(press(KeyCode::PageDown), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.scroll_top(), 40);

    // End jumps to bottom (50) and re-enables follow.
    assert_eq!(
        st.handle_key(press(KeyCode::End), now),
        (true, TuiAction::None)
    );
    assert!(st.is_following());
    assert_eq!(st.scroll_top(), 50);
}

#[test]
fn enforces_history_2000_entry_cap_via_history_index() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let cap = MAX_HISTORY_ENTRIES as u64;
    let initial: Vec<LogEntry> = (1..=cap)
        .map(|id| {
            entry(
                id,
                &format!("Line {id}"),
                Some(&format!("줄 {id}")),
                EntryState::Done,
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(initial));
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES);

    // (MAX_HISTORY_ENTRIES + 1)th entry evicts oldest 500 -> 19,501 entries remaining.
    st.apply_update(UiUpdate::EntryUpsert(entry(
        cap + 1,
        &format!("Line {}", cap + 1),
        Some(&format!("줄 {}", cap + 1)),
        EntryState::Done,
    )));
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES - 500 + 1);
    assert_eq!(st.rows()[0].source, "Line 501");
    assert_eq!(
        st.rows()[MAX_HISTORY_ENTRIES - 500].source,
        format!("Line {}", cap + 1)
    );
}

#[test]
fn spinner_tick_only_dirties_during_generating_and_is_idle_otherwise() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let far_future = Instant::now() + Duration::from_secs(60);

    // (b) Idle: no spinner timer, tick never dirties.
    assert_eq!(st.next_timer_deadline(), None);
    assert!(!st.tick(far_future));

    // (a) Generating: tick dirties every 100ms and advances throbber state.
    st.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: String::new(),
    }));
    let base = Instant::now();
    assert!(st.next_timer_deadline().is_some());
    let idx0 = st.throbber_state().index();

    assert!(!st.tick(base + Duration::from_millis(50)));
    assert_eq!(st.throbber_state().index(), idx0);

    assert!(st.tick(base + Duration::from_millis(100)));
    let idx1 = st.throbber_state().index();
    assert_ne!(idx1, idx0);

    assert!(!st.tick(base + Duration::from_millis(150)));
    assert!(st.tick(base + Duration::from_millis(200)));
    assert_ne!(st.throbber_state().index(), idx1);

    // (b) Leaving Generating for Structured / Raw / Failed / Idle stops all periodic redraws.
    let non_generating_states = [
        ReplyState::Done(sample_reply_output()),
        ReplyState::Done(ReplyOutput {
            raw: "raw text".to_string(),
            parsed: None,
            usage: Usage::default(),
        }),
        ReplyState::Failed {
            message: "failed".to_string(),
        },
        ReplyState::Idle,
    ];
    for reply_state in non_generating_states {
        st.apply_update(UiUpdate::Reply(reply_state));
        assert_eq!(st.next_timer_deadline(), None);
        assert!(!st.tick(Instant::now() + Duration::from_secs(10)));
    }
}

#[test]
fn t1_ctrl_l_keeps_trailing_open_entries_and_sends_keep_from_open_id() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(entry(
        1,
        "First done.",
        Some("첫째."),
        EntryState::Done,
    )));
    st.apply_update(UiUpdate::EntryUpsert(entry(
        2,
        "Second done.",
        Some("둘째."),
        EntryState::Done,
    )));
    st.apply_update(UiUpdate::EntryUpsert(entry(
        3,
        "Third still speaking",
        None,
        EntryState::Open,
    )));

    let t0 = Instant::now();
    let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
    let (changed, action) = st.handle_key(ctrl_l, t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::ClearLive {
            keep_from: SentenceId(3)
        })
    );
    assert_eq!(st.live_floor(), SentenceId(3));
    assert_eq!(st.rows().len(), 1);
    assert_eq!(st.rows()[0].source, "Third still speaking");
}

#[test]
fn t2_ctrl_l_clears_all_completed_entries_and_still_sends_command_when_empty() {
    let t0 = Instant::now();
    let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);

    // Empty state still emits ClearLive { keep_from: 0 }.
    let mut empty = TuiState::new(UtcOffset::UTC);
    assert_eq!(
        empty.handle_key(ctrl_l, t0),
        (
            true,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(0)
            })
        )
    );
    assert!(empty.rows().is_empty());

    // Completed rows (including Translating, which is NOT Open) -> empty screen, keep_from = max_id + 1.
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(entry(
        4,
        "Done line.",
        Some("완료."),
        EntryState::Done,
    )));
    st.apply_update(UiUpdate::EntryUpsert(entry(
        5,
        "Closed translating line.",
        None,
        EntryState::Translating,
    )));
    let (changed, action) = st.handle_key(ctrl_l, t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::ClearLive {
            keep_from: SentenceId(6)
        })
    );
    assert!(st.rows().is_empty());
    assert_eq!(st.live_floor(), SentenceId(6));
}

#[test]
fn t3_after_clear_upserts_below_floor_are_dropped_and_at_or_above_floor_appear() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(entry(
        1,
        "Old translating.",
        None,
        EntryState::Translating,
    )));
    st.apply_update(UiUpdate::EntryUpsert(entry(
        2,
        "Old done.",
        Some("옛날."),
        EntryState::Done,
    )));

    let t0 = Instant::now();
    let (_, action) = st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::ClearLive {
            keep_from: SentenceId(3)
        })
    );
    assert!(st.rows().is_empty());

    // Late translation completion for id=1 (< floor 3) must NOT revive row 1.
    st.apply_update(UiUpdate::EntryUpsert(entry(
        1,
        "Old translating.",
        Some("늦게 도착한 번역."),
        EntryState::Done,
    )));
    assert!(st.rows().is_empty());

    // New sentence id=3 (>= floor 3) appears normally.
    st.apply_update(UiUpdate::EntryUpsert(entry(
        3,
        "Fresh line.",
        Some("새 줄."),
        EntryState::Done,
    )));
    assert_eq!(st.rows().len(), 1);
    assert_eq!(st.rows()[0].source, "Fresh line.");
    assert_eq!(st.rows()[0].translation, "새 줄.");
}

#[test]
fn t4_ctrl_l_supports_korean_ime_and_ignores_other_tabs_overlays_and_alt() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::SessionBackend;

    let t0 = Instant::now();
    let ctrl_korean = KeyEvent::new(KeyCode::Char('ㅣ'), KeyModifiers::CONTROL);
    let ctrl_alt_l = KeyEvent::new(
        KeyCode::Char('l'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);

    // Ctrl+Alt+L is ignored on Live tab.
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(entry(
        1,
        "Keep me.",
        Some("유지."),
        EntryState::Done,
    )));
    assert_eq!(st.handle_key(ctrl_alt_l, t0), (false, TuiAction::None));
    assert_eq!(st.rows().len(), 1);

    // Ctrl+ㅣ (Korean IME) clears on Live tab.
    assert_eq!(
        st.handle_key(ctrl_korean, t0),
        (
            true,
            TuiAction::Command(UiCommand::ClearLive {
                keep_from: SentenceId(2)
            })
        )
    );
    assert!(st.rows().is_empty());

    // Add a fresh row (id=2), then test non-Live tabs, rename input, and explorer overlay.
    st.apply_update(UiUpdate::EntryUpsert(entry(
        2,
        "Stay intact.",
        Some("그대로."),
        EntryState::Done,
    )));
    let mut backend = FakeSessionBackend::new_demo();
    let _ = st.apply_session_updates(backend.snapshot());

    // Sessions tab -> ignored.
    st.set_active_tab(ActiveTab::Sessions);
    assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
    assert_eq!(st.rows().len(), 1);

    // Rename input active -> ignored.
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());
    assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
    assert_eq!(st.rows().len(), 1);
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // File explorer overlay open -> ignored.
    let _ = st.handle_key(press(KeyCode::F(7)), t0);
    assert!(st.is_explorer_open());
    assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
    assert_eq!(st.rows().len(), 1);
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // Player tab -> ignored.
    let open_id = st.sessions()[0].id.clone();
    let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(open_id)));
    assert_eq!(st.active_tab(), ActiveTab::Player);
    assert_eq!(st.handle_key(ctrl_l, t0), (false, TuiAction::None));
    assert_eq!(st.rows().len(), 1);
}

#[test]
fn t6_ctrl_l_closes_open_reply_panel_and_resets_scroll_to_follow() {
    let mut st = TuiState::new(UtcOffset::UTC);
    for id in 1..=10 {
        st.apply_update(UiUpdate::EntryUpsert(entry(
            id,
            &format!("Line {id}."),
            Some(&format!("줄 {id}.")),
            EntryState::Done,
        )));
    }
    // Scroll up away from bottom follow and open the reply panel with a copied index.
    let _ = st.sync_scroll_metrics(30, 10);
    let t0 = Instant::now();
    let _ = st.handle_key(press(KeyCode::Up), t0);
    assert!(!st.is_following());

    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
    assert!(st.is_reply_open());
    let _ = st.handle_key(press(KeyCode::Char('1')), t0);
    assert_eq!(st.copied_index(), Some(0));

    let (changed, action) =
        st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::ClearLive {
            keep_from: SentenceId(11)
        })
    );
    assert!(!st.is_reply_open());
    assert!(!st.is_reply_generating());
    assert_eq!(st.copied_index(), None);
    assert!(st.is_following());
    assert!(st.rows().is_empty());
}

#[test]
fn t8_runner_style_dispatch_still_forwards_sub_floor_upserts_to_fake_backend() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::SessionBackend;

    let mut backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::new(UtcOffset::UTC);
    let _ = st.apply_session_updates(backend.snapshot());
    // Start recording so FakeSessionBackend records incoming Done entries into the session.
    let _ = st.apply_session_updates(backend.handle(SessionCommand::ToggleRecording));

    let pre_clear_open = entry(1, "Spoken before clear.", None, EntryState::Translating);
    let up1 = UiUpdate::EntryUpsert(pre_clear_open);
    let _ = st.apply_session_updates(backend.on_ui_update(&up1));
    st.apply_update(up1);

    // Clear live view -> floor becomes 2, live screen becomes empty.
    let t0 = Instant::now();
    let _ = st.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL), t0);
    assert_eq!(st.live_floor(), SentenceId(2));
    assert!(st.rows().is_empty());

    // Late translation completion for id=1 (< live_floor): runner feeds backend FIRST, then state.
    let late_done = UiUpdate::EntryUpsert(entry(
        1,
        "Spoken before clear.",
        Some("비우기 전 발화."),
        EntryState::Done,
    ));
    let session_updates = backend.on_ui_update(&late_done);
    st.apply_update(late_done);
    let _ = st.apply_session_updates(session_updates);

    // Live screen remains empty (L-2 / 3.3), while the session backend received and stored line 1 (L-5).
    assert!(st.rows().is_empty());
    let recorded_summary = st
        .sessions()
        .first()
        .expect("active recording session in list");
    assert!(
        recorded_summary.lines >= 1,
        "sub-floor EntryUpsert must still reach SessionBackend (L-5)"
    );
}

#[test]
fn lang_t1_f10_opens_panel_closes_reply_and_esc_closes_without_command() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    }));
    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
    assert!(st.is_reply_open());
    assert!(!st.is_lang_panel_open());

    // F10 on Live tab opens language panel and closes reply dock (U-L1, T-1).
    let (changed, action) = st.handle_key(press(KeyCode::F(10)), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(st.is_lang_panel_open());
    assert!(!st.is_reply_open());
    let panel = st.lang_panel().expect("panel open");
    assert_eq!(panel.selected_row, LangPanelRow::Caption);
    assert_eq!(panel.selected_caption, Some(CaptionLocale::EnUs));
    assert_eq!(panel.selected_target, Lang::Ko);

    // Change values then press Esc -> closes without emitting any command.
    let _ = st.handle_key(press(KeyCode::Right), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());

    // Also opens in RecordOnly mode on Live tab (U-L1).
    st.set_display_mode(DisplayMode::RecordOnly);
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_lang_panel_open());
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // Does not open on Sessions or Player tabs.
    st.set_active_tab(ActiveTab::Sessions);
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (false, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());
    st.set_player_open(true);
    st.set_active_tab(ActiveTab::Player);
    assert_eq!(
        st.handle_key(press(KeyCode::F(10)), t0),
        (false, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());
}

#[test]
fn lang_t2_arrows_cycle_installed_and_all_targets_enter_emits_only_changed() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();
    let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: installed.clone(),
        target: Lang::Ko,
    }));

    // 1. Open and press Enter with no changes -> closes without sending commands.
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_lang_panel_open());

    // 2. Caption row cycles ONLY installed locales (wrap-around both directions).
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(
        st.lang_panel().expect("panel").selected_caption,
        Some(CaptionLocale::KoKr)
    );
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(
        st.lang_panel().expect("panel").selected_caption,
        Some(CaptionLocale::EnUs)
    );
    let _ = st.handle_key(press(KeyCode::Left), t0);
    assert_eq!(
        st.lang_panel().expect("panel").selected_caption,
        Some(CaptionLocale::KoKr)
    );
    // Enter sends ONLY SetCaptionLocale (target unchanged).
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr))
        )
    );
    assert!(!st.is_lang_panel_open());

    // 3. Target row cycles all 14 Lang::ALL values.
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(
        st.lang_panel().expect("panel").selected_row,
        LangPanelRow::Target
    );
    let mut seen = Vec::new();
    for _ in 0..Lang::ALL.len() {
        seen.push(st.lang_panel().expect("panel").selected_target);
        let _ = st.handle_key(press(KeyCode::Right), t0);
    }
    assert_eq!(seen.len(), 14);
    for lang in Lang::ALL {
        assert!(seen.contains(&lang), "missing target lang {lang:?}");
    }
    // Back to original Lang::Ko after 14 steps; move 1 step right -> Ja, Enter sends ONLY SetTarget.
    assert_eq!(st.lang_panel().expect("panel").selected_target, Lang::Ko);
    let _ = st.handle_key(press(KeyCode::Right), t0);
    assert_eq!(st.lang_panel().expect("panel").selected_target, Lang::Ja);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTarget(Lang::Ja))
        )
    );

    // 4. Changing both caption and target sends both commands on Enter.
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    let _ = st.handle_key(press(KeyCode::Right), t0); // EnUs -> KoKr
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let _ = st.handle_key(press(KeyCode::Left), t0); // Ko -> En
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Sessions(vec![
                SessionCommand::SetCaptionLocale(CaptionLocale::KoKr),
                SessionCommand::SetTarget(Lang::En),
            ])
        )
    );
}

#[test]
fn lang_t3_panel_ignores_other_keys_and_allows_ctrl_c_quit() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    }));
    let _ = st.handle_key(press(KeyCode::F(10)), t0);
    assert!(st.is_lang_panel_open());

    let ignored = [
        press(KeyCode::Char('q')),
        press(KeyCode::Char('Q')),
        press(KeyCode::Char('ㅂ')),
        press(KeyCode::Char('r')),
        press(KeyCode::Char(' ')),
        press(KeyCode::Char('1')),
        press(KeyCode::Char('a')),
        press(KeyCode::Char('가')),
        press(KeyCode::Tab),
        press(KeyCode::BackTab),
        press(KeyCode::F(2)),
        press(KeyCode::F(3)),
        press(KeyCode::F(4)),
        press(KeyCode::F(9)),
        press(KeyCode::F(10)),
        press(KeyCode::PageUp),
        press(KeyCode::PageDown),
        press(KeyCode::End),
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
    ];
    for key in ignored {
        assert_eq!(
            st.handle_key(key, t0),
            (false, TuiAction::None),
            "key {key:?} must be ignored while F10 panel is open"
        );
        assert!(st.is_lang_panel_open());
        assert_eq!(st.active_tab(), ActiveTab::Live);
    }

    // Ctrl+C is copy-only in LangPanel (no quit without selection, keep-plan 3.5);
    // closing the panel with Esc restores Live where `q` quits as before.
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(st.handle_key(ctrl_c, t0), (false, TuiAction::None));
    assert!(st.is_lang_panel_open());
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert!(!st.is_lang_panel_open());
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
}

#[test]
fn renders_all_four_entry_states_and_current_bold_emphasis() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        "Open sentence without translation",
        None,
        EntryState::Open,
    )));
    let buf_open = render_to_buffer(&mut st, 80, 10);
    let text_open = buffer_to_text(&buf_open);
    assert!(text_open.contains("Open sentence without translation"));
    assert!(!text_open.contains("Translation failed"));

    // Framed 80x10: top@0, content rows 1..=7, bottom border@8, status@9; text at x=2 -> ko@6, en@7.
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        "Open sentence translating",
        Some("번역 중인 문장"),
        EntryState::Translating,
    )));
    let buf_part = render_to_buffer(&mut st, 80, 10);
    assert!(buffer_to_text(&buf_part).contains("번역 중인 문장"));
    assert!(buf_part[(2, 6)].modifier.contains(Modifier::BOLD));
    assert!(!buf_part[(2, 6)].modifier.contains(Modifier::DIM));
    assert!(buf_part[(2, 7)].modifier.contains(Modifier::DIM));

    // Framed 80x32: Live pane has >= 11 rows (above stacked Notes + Say panes) so all 4 entries fit.
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry(1, "Past done.", Some("지난 완료."), EntryState::Done),
        mk_entry(
            2,
            "Past partial.",
            Some("지난 중간 번역."),
            EntryState::Translating,
        ),
        mk_entry(3, "Failed source.", None, EntryState::Failed),
        mk_entry(
            4,
            "Current finished.",
            Some("현재 완료 문장."),
            EntryState::Done,
        ),
    ]));
    let buf_done = render_to_buffer(&mut st, 80, 32);
    assert_plain_fg_and_no_bg(&buf_done);
    let row_of = |buf: &Buffer, needle: &str| -> u16 {
        (0..buf.area.height)
            .find(|&y| find_substr_x(buf, y, needle).is_some())
            .unwrap_or_else(|| panic!("missing row for {needle:?}:\n{}", buffer_to_text(buf)))
    };
    let y_past_done = row_of(&buf_done, "지난 완료.");
    let y_past_part = row_of(&buf_done, "지난 중간 번역.");
    let y_failed = row_of(&buf_done, "Failed source.");
    let y_cur_ko = row_of(&buf_done, "현재 완료 문장.");
    let y_cur_en = row_of(&buf_done, "Current finished.");
    assert!(!buf_done[(2, y_past_done)].modifier.contains(Modifier::BOLD));
    assert!(!buf_done[(2, y_past_done)].modifier.contains(Modifier::DIM));
    assert!(buf_done[(2, y_past_part)].modifier.contains(Modifier::DIM));
    assert!(buf_done[(2, y_failed)].modifier.contains(Modifier::DIM));
    assert!(buf_done[(2, y_cur_ko)].modifier.contains(Modifier::BOLD));
    assert!(buf_done[(2, y_cur_en)].modifier.contains(Modifier::DIM));

    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        5,
        "Current failed source.",
        None,
        EntryState::Failed,
    )));
    let buf_cur_fail = render_to_buffer(&mut st, 80, 32);
    let y_cur_fail = row_of(&buf_cur_fail, "Current failed source.");
    assert!(buf_cur_fail[(2, y_cur_fail)]
        .modifier
        .contains(Modifier::DIM));
    assert!(!buf_cur_fail[(2, y_cur_fail)]
        .modifier
        .contains(Modifier::BOLD));
}

#[test]
fn renders_all_five_reply_states_and_copied_indicator() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));

    st.apply_update(UiUpdate::Reply(ReplyState::Idle));
    let b_idle = render_to_buffer(&mut st, 80, 20);
    assert!(buffer_to_text(&b_idle).contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"));

    st.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: "partial".to_string(),
    }));
    let b_gen = render_to_buffer(&mut st, 80, 20);
    assert_plain_fg_and_no_bg(&b_gen);
    let t_gen = buffer_to_text(&b_gen);
    assert!(t_gen.contains("Suggesting…"));
    assert!(BRAILLE_SIX.symbols.iter().any(|sym| t_gen.contains(sym)));

    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
    let b_struct = render_to_buffer(&mut st, 80, 20);
    assert_plain_fg_and_no_bg(&b_struct);
    let t_struct = buffer_to_text(&b_struct);
    assert!(t_struct.contains("────"));
    assert!(t_struct.contains("1 Doing great, thanks!"));
    assert!(t_struct.contains("잘 지내, 고마워!"));
    assert!(t_struct.contains("1-3 Copy · Enter Retry · Esc Close"));

    let now = Instant::now();
    let _ = st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), now);
    let b_copied = render_to_buffer(&mut st, 80, 20);
    assert!(buffer_to_text(&b_copied).contains("Doing great, thanks! Copied"));

    st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
        raw: "Not enough context yet.".to_string(),
        parsed: None,
        usage: Usage::default(),
    })));
    let b_raw = render_to_buffer(&mut st, 80, 20);
    assert!(buffer_to_text(&b_raw).contains("Not enough context yet."));

    // Framed 80x20 -> alert at bottom of Live pane in danger red.
    st.apply_update(UiUpdate::Reply(ReplyState::Failed {
        message: "No recent captions.".to_string(),
    }));
    let b_fail = render_to_buffer(&mut st, 80, 20);
    assert!(buffer_to_text(&b_fail).contains("Error: No recent captions."));
    let fail_y = (0..b_fail.area.height)
        .find(|&y| find_substr_x(&b_fail, y, "Error: No recent captions.").is_some())
        .expect("error alert row");
    assert_eq!(b_fail[(2, fail_y)].fg, Color::Red);
}

#[test]
fn custom_current_sentence_renderer_plugs_in_without_layout_changes() {
    struct TallMockRenderer;
    impl CurrentSentenceRenderer for TallMockRenderer {
        fn measure_height(&self, _input: CurrentSentenceInput<'_>) -> usize {
            4
        }
        fn render(
            &self,
            input: CurrentSentenceInput<'_>,
            area: Rect,
            skip_rows: usize,
            buf: &mut Buffer,
        ) {
            let rows = [
                format!("BIG-TOP: {}", input.korean),
                format!("BIG-BOT: {}", input.korean),
                String::new(),
                input.english.to_string(),
            ];
            for (i, line) in rows
                .iter()
                .skip(skip_rows)
                .take(usize::from(area.height))
                .enumerate()
            {
                buf.set_stringn(
                    area.x,
                    area.y + i as u16,
                    line,
                    usize::from(area.width),
                    input.theme.primary(),
                );
            }
        }
    }

    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        "Plugged in.",
        Some("교체 가능"),
        EntryState::Done,
    )));

    let backend = TestBackend::new(40, 10);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let custom = TallMockRenderer;
    terminal
        .draw(|frame| render_tui(frame, &mut st, &custom))
        .expect("draw");
    let text = buffer_to_text(terminal.backend().buffer());
    assert!(text.contains("BIG-TOP: 교체 가능"));
    assert!(text.contains("BIG-BOT: 교체 가능"));
    assert!(text.contains("Plugged in."));
}

#[test]
fn renders_spinner_left_of_generating_label_at_widths_40_and_80() {
    for sym in BRAILLE_SIX.symbols {
        assert_eq!(display_width(sym), 1);
    }

    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: String::new(),
    }));

    // Framed mode (40x10 and 80x10): spinner + "Suggesting… · q Quit · Esc Cancel" in bottom border y=8.
    for width in [40u16, 80u16] {
        let buf = render_to_buffer(&mut st, width, 10);
        assert_plain_fg_and_no_bg(&buf);

        let border_y = 8u16;
        let text = buffer_to_text(&buf);
        let sym0 = BRAILLE_SIX.symbols[0];
        let expected = format!("{sym0} Suggesting… · q Quit · Esc Cancel");
        assert!(
            text.contains(&expected),
            "expected {expected:?} at width={width}, got:\n{text}"
        );

        let spinner_x = find_substr_x(&buf, border_y, sym0).expect("spinner in bottom border");
        assert!(buf[(spinner_x, border_y)].modifier.contains(Modifier::DIM));
        assert_eq!(buf[(spinner_x, border_y)].fg, Color::Reset);
        assert_eq!(buf[(spinner_x + 1, border_y)].symbol(), " ");
        assert_eq!(buf[(spinner_x + 2, border_y)].symbol(), "S");
    }

    let later = Instant::now() + std::time::Duration::from_millis(120);
    assert!(st.tick(later));
    let buf_next = render_to_buffer(&mut st, 80, 10);
    let expected_next = format!(
        "{} Suggesting… · q Quit · Esc Cancel",
        BRAILLE_SIX.symbols[1]
    );
    assert!(buffer_to_text(&buf_next).contains(&expected_next));
}

#[test]
fn renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column() {
    let entries: Vec<LogEntry> = (1..=15)
        .map(|i| {
            mk_entry(
                i,
                &format!("Sentence number {i:02} with enough words to test wrapping cleanly."),
                Some(&format!(
                    "{i:02}번 문장입니다. 좌우 여백과 줄바꿈 폭을 확인합니다."
                )),
                EntryState::Done,
            )
        })
        .collect();

    for width in [40u16, 80u16, 120u16] {
        let height = 12u16;
        // Framed: top@0, content rows 1..=9 (Say hidden when content_h < 10), bottom@10, status@11;
        // at w >= 102 (inner_w >= 100, L-2) side-by-side places Live scrollbar left of divider.
        let inner_w = width - 2;
        let sb_col = if inner_w >= 100 {
            let notes_box_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
            1 + inner_w - notes_box_w - 2
        } else {
            width - 2
        };
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::HistoryLoaded(entries.clone()));

        // (a) Following mode: inner left pad (x=1) and scrollbar col (x=W-2) are blank.
        let buf_follow = render_to_buffer(&mut st, width, height);
        assert_plain_fg_and_no_bg(&buf_follow);
        for y in 1..=(height - 3) {
            assert_eq!(buf_follow[(1, y)].symbol(), " ");
            assert_eq!(buf_follow[(sb_col, y)].symbol(), " ");
        }

        // (b) Scroll to top -> thumb visible at top of content (y=1).
        let now = Instant::now();
        for _ in 0..10 {
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), now);
        }
        assert!(!st.is_following());
        let buf_top = render_to_buffer(&mut st, width, height);
        assert_plain_fg_and_no_bg(&buf_top);

        let top_thumb_rows: Vec<u16> = (1..=(height - 3))
            .filter(|&y| buf_top[(sb_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
            .collect();
        assert!(!top_thumb_rows.is_empty());
        assert_eq!(top_thumb_rows[0], 1);

        let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
        let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
        let buf_mid = render_to_buffer(&mut st, width, height);
        let mid_thumb_rows: Vec<u16> = (1..=(height - 3))
            .filter(|&y| buf_mid[(sb_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
            .collect();
        assert!(!mid_thumb_rows.is_empty());
        assert!(mid_thumb_rows[0] > top_thumb_rows[0]);

        // (c) End returns to follow mode -> scrollbar disappears.
        let _ = st.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), now);
        assert!(st.is_following());
        let buf_end = render_to_buffer(&mut st, width, height);
        for y in 1..=(height - 3) {
            assert_eq!(buf_end[(sb_col, y)].symbol(), " ");
        }
    }

    // (d) Framed 80x10 passes inner content width (80 - 4 = 76) and theme to CurrentSentenceRenderer.
    struct WidthAndThemeCapture {
        seen_width: std::cell::Cell<u16>,
        seen_theme: std::cell::Cell<Theme>,
    }
    impl CurrentSentenceRenderer for WidthAndThemeCapture {
        fn measure_height(&self, input: CurrentSentenceInput<'_>) -> usize {
            self.seen_width.set(input.width);
            self.seen_theme.set(input.theme);
            1
        }
        fn render(
            &self,
            input: CurrentSentenceInput<'_>,
            area: Rect,
            _skip_rows: usize,
            _buf: &mut Buffer,
        ) {
            assert_eq!(input.width, area.width);
            assert_eq!(area.x, 2);
        }
    }
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        "Width check.",
        Some("폭 확인"),
        EntryState::Done,
    )));
    let cap = WidthAndThemeCapture {
        seen_width: std::cell::Cell::new(0),
        seen_theme: std::cell::Cell::new(Theme::Plain),
    };
    let backend = TestBackend::new(80, 10);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| render_tui(frame, &mut st, &cap))
        .expect("draw");
    assert_eq!(cap.seen_width.get(), 76);
    assert_eq!(cap.seen_theme.get(), Theme::Dark);
}

#[test]
fn r4_1_transcribe_done_without_translation_promotes_current_and_past_source_roles() {
    for (theme, primary_fg, body_fg, muted_fg) in [
        (
            Theme::Dark,
            Color::Rgb(0xff, 0xff, 0xff),
            Color::Rgb(0xc8, 0xc8, 0xc8),
            Color::Rgb(0x8c, 0x8c, 0x8c),
        ),
        (
            Theme::Light,
            Color::Rgb(0x00, 0x00, 0x00),
            Color::Rgb(0x3c, 0x3c, 0x3c),
            Color::Rgb(0x70, 0x70, 0x70),
        ),
    ] {
        let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
        st.set_display_mode(DisplayMode::Transcribe);
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(1, "Past translated.", Some("지난 번역."), EntryState::Done),
            mk_entry(2, "Past failed.", None, EntryState::Failed),
            mk_entry(3, "Past transcribe done.", None, EntryState::Done),
            mk_entry(4, "Current transcribe done.", None, EntryState::Done),
        ]));

        let buf = render_to_buffer(&mut st, 80, 18);
        let find_row = |needle: &str| -> (u16, u16) {
            (0..buf.area.height)
                .find_map(|y| find_substr_x(&buf, y, needle).map(|x| (x, y)))
                .unwrap_or_else(|| panic!("missing {needle:?}:\n{}", buffer_to_text(&buf)))
        };

        // Past translated item: Korean = body, English = muted (unchanged).
        let (x, y) = find_row("지난 번역.");
        assert_eq!(buf[(x, y)].fg, body_fg);
        let (x, y) = find_row("Past translated.");
        assert_eq!(buf[(x, y)].fg, muted_fg);

        // Past failed item: stays muted.
        let (x, y) = find_row("Past failed.");
        assert_eq!(buf[(x, y)].fg, muted_fg);

        // Past Done without translation: source promoted to body (not bold).
        let (x, y) = find_row("Past transcribe done.");
        assert_eq!(buf[(x, y)].fg, body_fg);
        assert!(!buf[(x, y)].modifier.contains(Modifier::BOLD));

        // Current Done without translation: source promoted to primary + BOLD.
        let (x, y) = find_row("Current transcribe done.");
        assert_eq!(buf[(x, y)].fg, primary_fg);
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
    }
}

#[test]
fn r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);

    // RecordOnly framed: bottom border shows "F2 Record · F9 Mic · Tab Next tab" and NO "Enter Reply".
    st.set_display_mode(DisplayMode::RecordOnly);
    let buf_rec = render_to_buffer(&mut st, 80, 12);
    let bottom_rec = buffer_to_text(&buf_rec)
        .lines()
        .nth(10)
        .unwrap_or("")
        .to_string();
    assert!(
        bottom_rec.contains("F2 Record · F9 Mic · Tab Next tab"),
        "got: {bottom_rec}"
    );
    assert!(!bottom_rec.contains("Enter Reply"), "got: {bottom_rec}");

    // RecordOnly narrow frameless: omits "Enter Reply".
    let buf_rec_narrow = render_to_buffer(&mut st, 38, 9);
    let footer_rec = buffer_to_text(&buf_rec_narrow)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(!footer_rec.contains("Enter Reply"), "got: {footer_rec}");

    // Transcribe & Translate framed: keep "Enter Reply · F2 Record · F9 Mic · Tab Next tab".
    for mode in [DisplayMode::Transcribe, DisplayMode::Translate] {
        st.set_display_mode(mode);
        let buf = render_to_buffer(&mut st, 80, 12);
        let bottom = buffer_to_text(&buf)
            .lines()
            .nth(10)
            .unwrap_or("")
            .to_string();
        assert!(
            bottom.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"),
            "mode {mode:?} got: {bottom}"
        );
    }
}

#[test]
fn mu4_mu8_dialogue_layout_widths_40_80_120_right_edge_highlight_and_mic_off_equivalence() {
    let mk_sp =
        |id: u64, src: &str, ko: Option<&str>, state: EntryState, speaker: Option<Speaker>| {
            LogEntry {
                id: SentenceId(id),
                at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
                source: src.to_string(),
                translation: ko.map(str::to_string),
                state,
                speaker,
                lang: None,
                speaker_label: None,
            }
        };

    // 1. Mic off / all speaker=None must render identically to classic non-dialogue path.
    let mut st_classic = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st_classic.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_sp(1, "Past line.", Some("지난 문장."), EntryState::Done, None),
        mk_sp(
            2,
            "Current line.",
            Some("현재 문장."),
            EntryState::Done,
            None,
        ),
    ]));
    let buf_classic = render_to_buffer(&mut st_classic, 80, 14);
    assert_no_dim_and_no_bg(&buf_classic);
    // Content starts at x=2 (left edge) with no right-aligned shift.
    let (x_cur, _) = (0..buf_classic.area.height)
        .find_map(|y| find_substr_x(&buf_classic, y, "현재 문장.").map(|x| (x, y)))
        .expect("classic current");
    assert_eq!(x_cur, 2);

    // 2. Dialogue layout with Them, Me (with & without translation), Unknown, and Me as newest.
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_sp(
            1,
            "Hey, welcome back.",
            Some("안녕, 다시 온 걸 환영해."),
            EntryState::Done,
            Some(Speaker::Them),
        ),
        mk_sp(
            2,
            "I finished the game, 한글 mixed.",
            Some("게임 다 깼어."),
            EntryState::Done,
            Some(Speaker::Me),
        ),
        mk_sp(
            3,
            "Too easy? I died ten times.",
            Some("너무 쉽다고? 열 번 죽었는데."),
            EntryState::Done,
            Some(Speaker::Unknown),
        ),
        mk_sp(
            4,
            "Maybe you just need a better build.",
            None,
            EntryState::Done,
            Some(Speaker::Me),
        ),
    ]));

    for w in [40u16, 80, 120] {
        let buf = render_to_buffer(&mut st, w, 24);
        assert_no_dim_and_no_bg(&buf);
        assert_no_background_colors(&buf);

        // Content interior is x = 2 .. right_edge_x (left of side-by-side divider at w=120, L-2).
        let inner_w = w - 2;
        let right_edge_x = if inner_w >= 100 {
            let notes_box_w = ((usize::from(inner_w) * 40) / 100).max(36) as u16;
            1 + inner_w - notes_box_w - 2
        } else {
            w - 2
        };

        // Find highlighted last non-Me entry (id=3, Unknown) and trailing newest Me entry (id=4).
        let (x_unk, y_unk) = (1..22u16)
            .find_map(|y| find_substr_x(&buf, y, "너무 쉽다고?").map(|x| (x, y)))
            .unwrap_or_else(|| panic!("missing Unknown entry at w={w}:\n{}", buffer_to_text(&buf)));
        let (x_me4, y_me4) = (1..22u16)
            .find_map(|y| find_substr_x(&buf, y, "Maybe you").map(|x| (x, y)))
            .unwrap_or_else(|| {
                panic!(
                    "missing newest Me entry at w={w}:\n{}",
                    buffer_to_text(&buf)
                )
            });

        // Chronological order: Unknown(3) MUST appear above Me(4).
        assert!(y_unk < y_me4, "expected chronological order at w={w}");

        // Highlight: Unknown(3) Korean is primary + BOLD; left-aligned at x=2.
        assert_eq!(x_unk, 2);
        assert_eq!(buf[(x_unk, y_unk)].fg, Color::Rgb(0xff, 0xff, 0xff));
        assert!(buf[(x_unk, y_unk)].modifier.contains(Modifier::BOLD));

        // Newest Me(4): body (NOT primary, NOT bold), and touches exact right edge!
        assert_eq!(buf[(x_me4, y_me4)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));
        assert!(!buf[(x_me4, y_me4)].modifier.contains(Modifier::BOLD));
        // Check the last non-space cell on y_me4 reaches right_edge_x - 1 (exact right flush).
        let mut last_used_end = 0u16;
        let mut cx = 2u16;
        while cx < right_edge_x {
            let sym = buf[(cx, y_me4)].symbol();
            let cw = display_width(sym).max(1) as u16;
            if sym != " " {
                last_used_end = cx + cw;
            }
            cx += cw;
        }
        assert_eq!(
            last_used_end,
            right_edge_x,
            "Me line must touch exact right content edge at w={w}:\n{}",
            buffer_to_text(&buf)
        );

        // Me(2) with translate_me Korean: English on top (body) and Korean below (muted),
        // both flush right to `right_edge_x`.
        if let Some((x_me2_ko, y_me2_ko)) =
            (1..22u16).find_map(|y| find_substr_x(&buf, y, "게임 다 깼어.").map(|x| (x, y)))
        {
            assert_eq!(buf[(x_me2_ko, y_me2_ko)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));
            assert!(!buf[(x_me2_ko, y_me2_ko)].modifier.contains(Modifier::BOLD));
            let ko_w = display_width("게임 다 깼어.") as u16;
            assert_eq!(x_me2_ko + ko_w, right_edge_x);
        }
    }

    // 3. Narrow frameless layout (38x12): keeps right alignment at 100% width with zero bg.
    let buf_narrow = render_to_buffer(&mut st, 38, 12);
    assert_no_background_colors(&buf_narrow);
    let (_, y_me_n) = (0..10u16)
        .find_map(|y| find_substr_x(&buf_narrow, y, "Maybe you").map(|x| (x, y)))
        .expect("Me in narrow layout");
    let mut last_end_n = 0u16;
    let mut cx = 1u16;
    while cx < 37 {
        let sym = buf_narrow[(cx, y_me_n)].symbol();
        let cw = display_width(sym).max(1) as u16;
        if sym != " " {
            last_end_n = cx + cw;
        }
        cx += cw;
    }
    assert_eq!(last_end_n, 37, "narrow Me line must touch right edge");
}

#[test]
fn t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow() {
    let row_at = |buf: &Buffer, row: usize| -> String {
        buffer_to_text(buf)
            .lines()
            .nth(row)
            .unwrap_or_default()
            .to_string()
    };

    // 1. All three modes include "F10 Lang · Ctrl+L Clear" at width 80 while keeping existing hints intact.
    for (mode, expected_existing) in [
        (
            DisplayMode::Translate,
            "Enter Reply · F2 Record · F9 Mic · Tab Next tab",
        ),
        (
            DisplayMode::Transcribe,
            "Enter Reply · F2 Record · F9 Mic · Tab Next tab",
        ),
        (DisplayMode::RecordOnly, "F2 Record · F9 Mic · Tab Next tab"),
    ] {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.set_display_mode(mode);
        let buf = render_to_buffer(&mut st, 80, 14);
        let bottom_border = row_at(&buf, 12);
        let expected_full = format!("{expected_existing} · F10 Lang · Ctrl+L Clear");
        assert!(
            bottom_border.contains(&expected_full),
            "mode {mode:?} at w=80 must show '{expected_full}', got: {bottom_border}"
        );
    }

    // 2. Narrow framed width drops "Ctrl+L Clear" FIRST while keeping F10 Lang and existing hints intact.
    let mut st_tr = TuiState::new(UtcOffset::UTC);
    st_tr.set_display_mode(DisplayMode::Translate);
    let buf_narrow_tr = render_to_buffer(&mut st_tr, 64, 14);
    let border_narrow_tr = row_at(&buf_narrow_tr, 12);
    assert!(
        !border_narrow_tr.contains("Ctrl+L"),
        "Translate at w=64 must drop Ctrl+L first: {border_narrow_tr}"
    );
    assert!(
        border_narrow_tr.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang"),
        "Translate at w=64 must keep F10 Lang when Ctrl+L drops: {border_narrow_tr}"
    );

    let mut st_rec = TuiState::new(UtcOffset::UTC);
    st_rec.set_display_mode(DisplayMode::RecordOnly);
    let buf_narrow_rec = render_to_buffer(&mut st_rec, 52, 14);
    let border_narrow_rec = row_at(&buf_narrow_rec, 12);
    assert!(
        !border_narrow_rec.contains("Ctrl+L"),
        "RecordOnly at w=52 must drop Ctrl+L first: {border_narrow_rec}"
    );
    assert!(
        border_narrow_rec.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang"),
        "RecordOnly at w=52 must keep F10 Lang when Ctrl+L drops: {border_narrow_rec}"
    );

    // 3. Clearing produces the normal empty state with no new toast/notice text.
    let mut st_cleared = TuiState::new(UtcOffset::UTC);
    st_cleared.apply_update(UiUpdate::EntryUpsert(mk_entry(
        1,
        "Hello.",
        Some("안녕."),
        EntryState::Done,
    )));
    let _ = st_cleared.clear_live();
    assert_eq!(st_cleared.active_alert(), None);
    let cleared_screen = buffer_to_text(&render_to_buffer(&mut st_cleared, 80, 14));
    assert!(!cleared_screen.contains("Hello."));
    assert!(!cleared_screen.contains("Cleared"));
}

#[test]
fn lang_t5_live_hints_include_f10_lang_and_drop_ctrl_l_then_f10_when_narrow() {
    let bottom_row = |st: &mut TuiState, w: u16| -> String {
        let buf = render_to_buffer(st, w, 12);
        buffer_to_text(&buf)
            .lines()
            .nth(10)
            .unwrap_or("")
            .to_string()
    };

    // Translate / Transcribe: w=80 has both, w=64 drops Ctrl+L keeping F10, w=52 drops F10 keeping Tab Next tab.
    for mode in [DisplayMode::Translate, DisplayMode::Transcribe] {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.set_display_mode(mode);

        let w80 = bottom_row(&mut st, 80);
        assert!(
            w80.contains("Tab Next tab · F10 Lang · Ctrl+L Clear"),
            "mode {mode:?} w=80: {w80}"
        );

        let w64 = bottom_row(&mut st, 64);
        assert!(!w64.contains("Ctrl+L"), "mode {mode:?} w=64: {w64}");
        assert!(
            w64.contains("Tab Next tab · F10 Lang"),
            "mode {mode:?} w=64: {w64}"
        );

        let w52 = bottom_row(&mut st, 52);
        assert!(!w52.contains("Ctrl+L"), "mode {mode:?} w=52: {w52}");
        assert!(!w52.contains("F10"), "mode {mode:?} w=52: {w52}");
        assert!(
            w52.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"),
            "mode {mode:?} w=52: {w52}"
        );
    }

    // RecordOnly: w=80 has both, w=52 drops Ctrl+L keeping F10, w=40 drops F10 keeping Tab Next tab.
    let mut st_ro = TuiState::new(UtcOffset::UTC);
    st_ro.set_display_mode(DisplayMode::RecordOnly);
    let ro80 = bottom_row(&mut st_ro, 80);
    assert!(ro80.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear"));
    let ro52 = bottom_row(&mut st_ro, 52);
    assert!(!ro52.contains("Ctrl+L"));
    assert!(ro52.contains("F2 Record · F9 Mic · Tab Next tab · F10 Lang"));
    let ro40 = bottom_row(&mut st_ro, 40);
    assert!(!ro40.contains("Ctrl+L"));
    assert!(!ro40.contains("F10"));
    assert!(ro40.contains("F2 Record · F9 Mic · Tab Next tab"));
}

#[test]
fn lang_t6_reply_renders_with_and_without_gloss_and_copies_text() {
    use crate::state::TuiAction;

    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let t0 = Instant::now();

    // 1. Glossed replies: both text and gloss lines render; key 2 copies text.
    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
    let buf_glossed = render_to_buffer(&mut st, 80, 18);
    let text_glossed = buffer_to_text(&buf_glossed);
    assert!(text_glossed.contains("1 Doing great, thanks!"));
    assert!(text_glossed.contains("잘 지내, 고마워!"));
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE), t0),
        (
            true,
            TuiAction::CopyToClipboard("Pretty busy this week.".to_string())
        )
    );

    // 2. Unglossed replies (gloss: None, same-language): only reply sentences render, no blank gloss line; copy still copies text.
    let unglossed = ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "오늘 일정 어때?".to_string(),
            target_gloss: None,
            replies: vec![
                ReplyPair {
                    text: "오후에 잠깐 시간 돼.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "오늘은 좀 바빠서 내일이 나아.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "점심 이후에 이야기하자.".to_string(),
                    gloss: None,
                },
            ],
        }),
        usage: Usage::default(),
    };
    st.apply_update(UiUpdate::Reply(ReplyState::Done(unglossed)));
    let buf_plain = render_to_buffer(&mut st, 80, 18);
    let text_plain = buffer_to_text(&buf_plain);
    assert!(text_plain.contains("1 오후에 잠깐 시간 돼."));
    assert!(text_plain.contains("2 오늘은 좀 바빠서 내일이 나아."));
    assert!(text_plain.contains("3 점심 이후에 이야기하자."));
    // Verify lines 1, 2, 3 sit on consecutive rows (no extra blank gloss rows between them).
    let y1 = (0..buf_plain.area.height)
        .find(|&y| find_substr_x(&buf_plain, y, "1 오후에").is_some())
        .expect("reply 1");
    let y2 = (0..buf_plain.area.height)
        .find(|&y| find_substr_x(&buf_plain, y, "2 오늘은").is_some())
        .expect("reply 2");
    let y3 = (0..buf_plain.area.height)
        .find(|&y| find_substr_x(&buf_plain, y, "3 점심").is_some())
        .expect("reply 3");
    assert_eq!(
        y2,
        y1 + 1,
        "gloss=None must not insert extra row:\n{text_plain}"
    );
    assert_eq!(
        y3,
        y2 + 1,
        "gloss=None must not insert extra row:\n{text_plain}"
    );

    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), t0),
        (
            true,
            TuiAction::CopyToClipboard("오후에 잠깐 시간 돼.".to_string())
        )
    );
}

#[test]
fn lang_t8_f10_panel_styling_and_single_installed_pack_hint() {
    use rtt_core::Lang;
    use rtt_session_core::SessionUpdate;

    let t0 = Instant::now();
    let primary_fg = Color::Rgb(0xff, 0xff, 0xff);
    let body_fg = Color::Rgb(0xc8, 0xc8, 0xc8);
    let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);

    // 1. Multiple installed locales: single-pack hint is NOT shown; styling matches U-L1.
    let mut st_multi = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st_multi.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    }));
    let _ = st_multi.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE), t0);

    let buf_multi = render_to_buffer(&mut st_multi, 80, 16);
    assert_no_dim_and_no_bg(&buf_multi);
    let text_multi = buffer_to_text(&buf_multi);
    assert!(
        text_multi.contains("Caption language   English (US)"),
        "got:\n{text_multi}"
    );
    assert!(
        text_multi.contains("Translate to       Korean"),
        "got:\n{text_multi}"
    );
    assert!(
        text_multi.contains("↑↓ Move · ←→ Change · Enter Apply · Esc Close"),
        "got:\n{text_multi}"
    );
    assert!(
        !text_multi.contains("speech language pack in Windows Settings"),
        "multi-pack must not show single-pack hint:\n{text_multi}"
    );

    // Selected row value = primary + BOLD; other row value = body; labels = muted; keys = body; desc = muted.
    let (x_lbl1, y_row1) = (0..buf_multi.area.height)
        .find_map(|y| find_substr_x(&buf_multi, y, "Caption language").map(|x| (x, y)))
        .expect("caption label");
    let x_val1 = find_substr_x(&buf_multi, y_row1, "English (US)").expect("caption value");
    assert_eq!(buf_multi[(x_lbl1, y_row1)].fg, muted_fg);
    assert_eq!(buf_multi[(x_val1, y_row1)].fg, primary_fg);
    assert!(buf_multi[(x_val1, y_row1)]
        .modifier
        .contains(Modifier::BOLD));

    let (x_lbl2, y_row2) = (0..buf_multi.area.height)
        .find_map(|y| find_substr_x(&buf_multi, y, "Translate to").map(|x| (x, y)))
        .expect("target label");
    let x_val2 = find_substr_x(&buf_multi, y_row2, "Korean").expect("target value");
    assert_eq!(buf_multi[(x_lbl2, y_row2)].fg, muted_fg);
    assert_eq!(buf_multi[(x_val2, y_row2)].fg, body_fg);
    assert!(!buf_multi[(x_val2, y_row2)]
        .modifier
        .contains(Modifier::BOLD));

    // Key hints inside panel: key names brighter (body) than descriptions (muted),
    // and not duplicated on the bottom frame border.
    let (x_key, y_hint_row) = (0..buf_multi.area.height)
        .find_map(|y| find_substr_x(&buf_multi, y, "↑↓ Move").map(|x| (x, y)))
        .expect("panel key hints row");
    let x_desc = find_substr_x(&buf_multi, y_hint_row, "Move").expect("panel key desc");
    assert_eq!(buf_multi[(x_key, y_hint_row)].fg, body_fg);
    assert_eq!(buf_multi[(x_desc, y_hint_row)].fg, muted_fg);
    let bottom_border = buffer_to_text(&buf_multi)
        .lines()
        .nth(usize::from(buf_multi.area.height - 2))
        .unwrap_or("")
        .to_string();
    assert!(
        !bottom_border.contains("Move"),
        "panel hints must not duplicate on bottom border: {bottom_border}"
    );

    // 2. Single installed locale (T-8): shows muted Windows speech-pack hint line.
    let mut st_one = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st_one.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs],
        target: Lang::Ko,
    }));
    let _ = st_one.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE), t0);

    let buf_one = render_to_buffer(&mut st_one, 80, 16);
    assert_no_dim_and_no_bg(&buf_one);
    let text_one = buffer_to_text(&buf_one);
    assert!(
        text_one.contains("Other languages appear after you install their speech language pack"),
        "T-8 single-pack hint missing:\n{text_one}"
    );
    assert!(
        text_one.contains("Windows Settings"),
        "T-8 single-pack hint Windows Settings missing:\n{text_one}"
    );
    let (x_hint, y_hint) = (0..buf_one.area.height)
        .find_map(|y| find_substr_x(&buf_one, y, "Other languages appear").map(|x| (x, y)))
        .expect("single-pack hint row");
    assert_eq!(buf_one[(x_hint, y_hint)].fg, muted_fg);

    // Also renders cleanly at 40 cols without background or panic.
    let buf_40 = render_to_buffer(&mut st_one, 40, 14);
    assert_no_dim_and_no_bg(&buf_40);
    let text_40 = buffer_to_text(&buf_40);
    assert!(
        text_40.contains("Caption language   English (US)"),
        "40 cols:\n{text_40}"
    );
    assert!(
        text_40.contains("Translate to       Korean"),
        "40 cols:\n{text_40}"
    );
}

#[test]
fn m1_golden_live_reply_generating_framed_and_frameless() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: String::new(),
    }));

    // Framed 80x12: bottom border shows spinner + "Suggesting… · q Quit · Esc Cancel"
    let buf_80 = render_to_buffer(&mut st, 80, 12);
    let text_80 = buffer_to_text(&buf_80);
    let border_80 = text_80.lines().nth(10).unwrap_or("");
    let sym0 = BRAILLE_SIX.symbols[0];
    assert_eq!(
        border_80,
        format!(
            "╰──────────────────────────────────────── {sym0} Suggesting… · q Quit · Esc Cancel ─╯"
        )
    );
    assert!(
        st.hit_map()
            .hit(find_substr_x(&buf_80, 10, "q Quit").expect("q Quit x"), 10)
            == Some(crate::hit::HitTarget::Key(KeyCode::Char('q'))),
        "q Quit must be clickable on LiveReplyGenerating bottom border"
    );

    // Framed 40x12: still fits spinner + "Suggesting… · q Quit · Esc Cancel" (35 columns)
    let buf_40 = render_to_buffer(&mut st, 40, 12);
    let border_40 = buffer_to_text(&buf_40)
        .lines()
        .nth(10)
        .unwrap_or("")
        .to_string();
    assert_eq!(
        border_40,
        format!("╰ {sym0} Suggesting… · q Quit · Esc Cancel ─╯")
    );

    // Frameless 38x8: footer shows cost on left and spinner + "Suggesting… · q Quit" on right
    let buf_38 = render_to_buffer(&mut st, 38, 8);
    let footer_38 = buffer_to_text(&buf_38)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(
        footer_38,
        format!(" Today $0.00   {sym0} Suggesting… · q Quit")
    );

    // Frameless 30x8: narrows to spinner + "Suggesting…"
    let buf_30 = render_to_buffer(&mut st, 30, 8);
    let footer_30 = buffer_to_text(&buf_30)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(footer_30, format!(" Today $0.00    {sym0} Suggesting…"));
}

#[test]
fn m1_golden_live_record_only_reply_open_lang_panel_and_frameless_footers() {
    let t0 = Instant::now();

    // 1. LiveRecordOnly framed wide (110x12) + narrow (80x12) + frameless (38x8)
    let mut st_rec = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st_rec.set_display_mode(DisplayMode::RecordOnly);

    let buf_rec_110 = render_to_buffer(&mut st_rec, 110, 12);
    let border_rec_110 = buffer_to_text(&buf_rec_110)
        .lines()
        .nth(10)
        .unwrap_or("")
        .to_string();
    assert_eq!(
        border_rec_110,
        "╰──────────── F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes · F6 Coach ─╯"
    );

    let buf_rec_80 = render_to_buffer(&mut st_rec, 80, 12);
    let border_rec_80 = buffer_to_text(&buf_rec_80)
        .lines()
        .nth(10)
        .unwrap_or("")
        .to_string();
    assert_eq!(
        border_rec_80,
        "╰───── F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F6 Coach ─╯"
    );

    let buf_rec_38 = render_to_buffer(&mut st_rec, 38, 8);
    let footer_rec_38 = buffer_to_text(&buf_rec_38)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(footer_rec_38, " Today $0.00       F2 Record · q Quit");

    // 2. LiveReplyOpen framed (80x14) + frameless (38x8)
    let mut st_rep = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st_rep.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));

    let buf_rep_80 = render_to_buffer(&mut st_rep, 80, 14);
    let border_rep_80 = buffer_to_text(&buf_rep_80)
        .lines()
        .nth(12)
        .unwrap_or("")
        .to_string();
    assert_eq!(
        border_rep_80,
        "╰────────────────────────────── 1-3 Copy · Enter Retry · Esc Close · F6 Coach ─╯"
    );
    assert_eq!(
        st_rep.hit_map().hit(
            find_substr_x(&buf_rep_80, 12, "1-3 Copy").expect("1-3 Copy x"),
            12
        ),
        None
    );
    assert_eq!(
        st_rep.hit_map().hit(
            find_substr_x(&buf_rep_80, 12, "Enter Retry").expect("Enter Retry x"),
            12
        ),
        Some(crate::hit::HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st_rep.hit_map().hit(
            find_substr_x(&buf_rep_80, 12, "Esc Close").expect("Esc Close x"),
            12
        ),
        Some(crate::hit::HitTarget::Key(KeyCode::Esc))
    );

    let buf_rep_38 = render_to_buffer(&mut st_rep, 38, 8);
    let footer_rep_38 = buffer_to_text(&buf_rep_38)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(footer_rep_38, " Today $0.00   1-3 Copy · Enter · Esc");

    // 3. LangPanel framed (80x14) + frameless (38x8)
    let mut st_lang = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let _ = st_lang.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::JaJp],
        target: Lang::Ko,
    }));
    let _ = st_lang.handle_key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE), t0);

    let buf_lang_80 = render_to_buffer(&mut st_lang, 80, 14);
    let text_lang_80 = buffer_to_text(&buf_lang_80);
    let border_lang_80 = text_lang_80.lines().nth(12).unwrap_or("");
    assert_eq!(
        border_lang_80,
        "╰──────────────────────────────────────────────────────────────────────────────╯"
    );
    assert!(
        text_lang_80.contains("↑↓ Move · ←→ Change · Enter Apply · Esc Close"),
        "LangPanel inner hint line:\n{text_lang_80}"
    );
    let hint_y = (0..buf_lang_80.area.height)
        .find(|&y| find_substr_x(&buf_lang_80, y, "↑↓ Move").is_some())
        .expect("LangPanel hint row");
    assert_eq!(
        st_lang.hit_map().hit(
            find_substr_x(&buf_lang_80, hint_y, "Enter Apply").expect("Enter Apply x"),
            hint_y
        ),
        Some(crate::hit::HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st_lang.hit_map().hit(
            find_substr_x(&buf_lang_80, hint_y, "Esc Close").expect("Esc Close x"),
            hint_y
        ),
        Some(crate::hit::HitTarget::Key(KeyCode::Esc))
    );

    let buf_lang_38 = render_to_buffer(&mut st_lang, 38, 8);
    let footer_lang_38 = buffer_to_text(&buf_lang_38)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(footer_lang_38, " Today $0.00  Enter Apply · Esc Close");

    // 4. LiveIdle frameless (38x8)
    let mut st_idle = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let buf_idle_38 = render_to_buffer(&mut st_idle, 38, 8);
    let footer_idle_38 = buffer_to_text(&buf_idle_38)
        .lines()
        .nth(7)
        .unwrap_or("")
        .to_string();
    assert_eq!(footer_idle_38, " Today $0.00     Enter Reply · q Quit");
}

mod coach {
    use super::*;
    use crate::hit::HitTarget;
    use crate::keymap::KeyContext;
    use crate::test_support::{click, find_text, wheel};
    use rtt_core::{
        CliAgentKind, CliAgentKind::*, CliSessionCandidate, CliSessionPage, CliToolMode,
        CliToolMode::*, CoachTab, ReplyBackend,
    };
    use rtt_session_core::{SettingsCommand, SettingsTask, SettingsUpdate};

    fn candidate(agent: CliAgentKind) -> CliSessionCandidate {
        CliSessionCandidate {
            agent,
            session_id: format!("{}-1", agent.as_str()),
            session_path: (agent == Pi).then(|| r"C:\demo\pi.jsonl".into()),
            cwd: Some(r"C:\demo".into()),
            safe_label: "RTT".into(),
            title: "private prompt".into(),
            updated_ms: 0,
            stackbite_seat: (agent == Codex).then(|| "RTT".into()),
        }
    }

    fn backend(agent: CliAgentKind, tool_mode: CliToolMode) -> ReplyBackend {
        let s = candidate(agent);
        ReplyBackend::CliSession {
            agent,
            session_id: s.session_id,
            session_path: s.session_path,
            cwd: s.cwd,
            label: "RTT".into(),
            tool_mode,
        }
    }

    fn key(st: &mut TuiState, code: KeyCode) -> TuiAction {
        st.handle_key(press(code), Instant::now()).1
    }

    fn request(tab: CoachTab, offset: usize, refresh: bool) -> TuiAction {
        TuiAction::Settings(SettingsCommand::ListCliSessions {
            tab,
            offset,
            limit: 25,
            refresh,
        })
    }

    fn page(tab: CoachTab, items: Vec<CliSessionCandidate>) -> CliSessionPage {
        CliSessionPage {
            tab,
            offset: 0,
            next_offset: items.len(),
            total: items.len(),
            has_more: false,
            items,
            problems: vec![],
            seat_tags: None,
        }
    }

    fn discover(st: &mut TuiState) {
        assert_eq!(
            st.apply_settings_update(SettingsUpdate::CliSessions(CliSessionPage {
                problems: vec!["One unavailable seat".into()],
                ..page(
                    CoachTab::Seats,
                    [Codex, Claude, Pi, OpenCode].map(candidate).to_vec()
                )
            })),
            (true, None)
        );
    }

    #[test]
    fn live_tabs_wrap_click_filter_and_save_the_first_match() {
        let mut st = TuiState::new(UtcOffset::UTC);
        key(&mut st, KeyCode::F(6));
        discover(&mut st);
        let buf = render_to_buffer(&mut st, 52, 16);
        let (mut x, y) = find_text(&buf, "Seats  Claude  Codex  Pi  OpenCode  Agy").unwrap();
        for tab in CoachTab::ALL {
            let end = x + tab.label().len() as u16;
            for col in x..end {
                assert_eq!(st.hit_map.hit(col, y), Some(HitTarget::CoachPickerTab(tab)));
            }
            assert_ne!(st.hit_map.hit(end, y), Some(HitTarget::CoachPickerTab(tab)));
            x = end + 2;
        }
        assert_eq!(
            click(&mut st, x - 3, y, Instant::now()).1,
            request(CoachTab::Agy, 0, false)
        );
        assert!(st.apply_page(page(CoachTab::Agy, vec![candidate(Agy)])));
        key(&mut st, KeyCode::Down);
        assert_eq!(
            st.handle_key(press(KeyCode::Char('t')), Instant::now()),
            (false, TuiAction::None)
        );
        let text = buffer_to_text(&render_to_buffer(&mut st, 52, 16));
        assert!(
            text.contains("Read-only (Antigravity)") && text.contains("1/1"),
            "{text}"
        );
        assert_eq!(
            key(&mut st, KeyCode::Tab),
            request(CoachTab::Seats, 0, true)
        );
        assert!(buffer_to_text(&render_to_buffer(&mut st, 80, 24)).contains("private prompt"));
        assert_eq!(
            key(&mut st, KeyCode::BackTab),
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        for ch in "/rtq/".chars() {
            assert_eq!(key(&mut st, KeyCode::Char(ch)), TuiAction::None);
        }
        assert!(buffer_to_text(&render_to_buffer(&mut st, 80, 24)).contains("/rtq/_"));
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), Instant::now()),
            (false, TuiAction::None)
        );
        key(&mut st, KeyCode::Esc);
        assert_eq!(st.live.coach_panel.as_ref().unwrap().rows.len(), 2);
        key(&mut st, KeyCode::Esc);
        assert_eq!(key(&mut st, KeyCode::F(6)), TuiAction::None);
        for ch in "/AGY".chars() {
            key(&mut st, KeyCode::Char(ch));
        }
        assert_eq!(
            key(&mut st, KeyCode::Enter),
            TuiAction::Settings(SettingsCommand::SetReplyBackend(backend(Agy, ReadOnly)))
        );
    }

    #[test]
    fn cancelled_refresh_drops_only_the_abandoned_snapshot() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.settings_status.reply_backend = backend(Claude, NoTools);
        assert_eq!(
            key(&mut st, KeyCode::F(6)),
            request(CoachTab::Claude, 0, false)
        );
        st.apply_page(page(CoachTab::Claude, vec![candidate(Claude)]));
        assert_eq!(
            key(&mut st, KeyCode::Right),
            request(CoachTab::Codex, 0, false)
        );
        assert!(!st.apply_page(page(CoachTab::Claude, vec![])));
        assert!(st.live.coach_panel.as_ref().unwrap().loading);
        st.apply_page(page(CoachTab::Codex, vec![candidate(Codex)]));
        let back = KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(st.handle_key(back, Instant::now()).1, TuiAction::None);
        assert_eq!(
            key(&mut st, KeyCode::Char('r')),
            request(CoachTab::Claude, 0, true)
        );
        assert_eq!(
            key(&mut st, KeyCode::Right),
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        assert_eq!(
            key(&mut st, KeyCode::Left),
            request(CoachTab::Claude, 0, false)
        );
        st.apply_page(page(CoachTab::Claude, vec![candidate(Claude)]));
        key(&mut st, KeyCode::Char('r'));
        assert_eq!(
            key(&mut st, KeyCode::Right),
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        key(&mut st, KeyCode::Char('r'));
        assert_eq!(
            key(&mut st, KeyCode::Right),
            request(CoachTab::Pi, 0, false)
        );
        assert_eq!(
            key(&mut st, KeyCode::Left),
            request(CoachTab::Codex, 0, false)
        );
        st.apply_page(page(CoachTab::Codex, vec![candidate(Codex)]));
        key(&mut st, KeyCode::Char('r'));
        assert_eq!(
            key(&mut st, KeyCode::Esc),
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        assert_eq!(
            key(&mut st, KeyCode::F(6)),
            request(CoachTab::Codex, 0, false)
        );
    }

    #[test]
    fn seats_relabel_badges_across_old_and_new_tabs_without_changing_safe_labels() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.settings_status.reply_backend = backend(Claude, NoTools);
        key(&mut st, KeyCode::F(6));
        st.apply_page(page(CoachTab::Claude, vec![candidate(Claude)]));
        key(&mut st, KeyCode::Left);
        let mut seats = page(CoachTab::Seats, vec![]);
        seats.seat_tags = Some(vec![
            (Claude, "claude-1".into(), "Lead".into()),
            (Agy, "agy-1".into(), "Reviewer".into()),
        ]);
        assert!(st.apply_page(seats));
        key(&mut st, KeyCode::Left);
        st.apply_page(page(CoachTab::Agy, vec![candidate(Agy)]));
        let label = |st: &TuiState| st.live.coach_panel.as_ref().unwrap().rows[1].label.clone();
        assert!(label(&st).contains("[SB] agy · RTT"));
        key(&mut st, KeyCode::Right);
        key(&mut st, KeyCode::Right);
        assert!(label(&st).contains("[SB] claude · RTT"));
        key(&mut st, KeyCode::Left);
        st.apply_page(CliSessionPage {
            seat_tags: Some(vec![]),
            ..page(CoachTab::Seats, vec![])
        });
        for tab in [CoachTab::Claude, CoachTab::Agy] {
            assert_eq!(st.switch_coach_tab(tab, Instant::now()).1, TuiAction::None);
            assert!(!label(&st).contains("[SB]"));
        }
    }

    #[test]
    fn end_uses_backend_cursor_deduplicates_and_keeps_position_through_refresh_failure() {
        let mut st = TuiState::new(UtcOffset::UTC);
        key(&mut st, KeyCode::F(6));
        key(&mut st, KeyCode::Right);
        let items = (1..=25)
            .map(|i| CliSessionCandidate {
                session_id: i.to_string(),
                ..candidate(Claude)
            })
            .collect();
        st.apply_page(CliSessionPage {
            next_offset: 28,
            total: 31,
            has_more: true,
            ..page(CoachTab::Claude, items)
        });
        render_to_buffer(&mut st, 80, 24);
        assert_eq!(
            key(&mut st, KeyCode::End),
            request(CoachTab::Claude, 28, false)
        );
        assert!(!st.apply_page(page(CoachTab::Claude, vec![])));
        let position = |st: &TuiState| {
            let p = st.live.coach_panel.as_ref().unwrap();
            (p.selected, p.scroll_top)
        };
        let before = position(&st);
        assert_eq!(key(&mut st, KeyCode::PageDown), TuiAction::None);
        assert!(st.apply_page(CliSessionPage {
            offset: 28,
            next_offset: 31,
            total: 31,
            ..page(
                CoachTab::Claude,
                vec![
                    CliSessionCandidate {
                        session_id: "25".into(),
                        ..candidate(Claude)
                    },
                    candidate(Claude),
                    candidate(Claude)
                ]
            )
        }));
        assert_eq!(position(&st), before);
        key(&mut st, KeyCode::Char('r'));
        st.apply_page(CliSessionPage {
            problems: vec!["offline".into()],
            ..page(CoachTab::Claude, vec![])
        });
        assert_eq!(position(&st), before);
        let text = buffer_to_text(&render_to_buffer(&mut st, 80, 24));
        assert!(text.contains("offline") && text.contains("26/31"), "{text}");
        key(&mut st, KeyCode::End);
        assert_eq!(
            key(&mut st, KeyCode::Enter),
            TuiAction::Settings(SettingsCommand::SetReplyBackend(backend(Claude, NoTools)))
        );
    }

    #[test]
    fn shortcuts_start_discovery_and_ctrl_c_still_copies_only() {
        for code in [KeyCode::F(6), KeyCode::Char('c'), KeyCode::Char('ㅊ')] {
            for ctx in [
                KeyContext::LiveIdle,
                KeyContext::LiveRecordOnly,
                KeyContext::LiveReplyOpen,
            ] {
                let mut st = TuiState::new(UtcOffset::UTC);
                if ctx == KeyContext::LiveRecordOnly {
                    st.set_display_mode(DisplayMode::RecordOnly);
                }
                if ctx == KeyContext::LiveReplyOpen {
                    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
                }
                let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
                assert_eq!(
                    st.handle_key(ctrl_c, Instant::now()),
                    (false, TuiAction::None)
                );
                assert_eq!(st.active_key_context(), ctx);
                let hints = buffer_to_text(&render_to_buffer(&mut st, 136, 24));
                assert!(hints.contains("F6 Coach"), "{hints}");
                assert_eq!(key(&mut st, code), request(CoachTab::Seats, 0, true));
                assert_eq!(st.active_key_context(), KeyContext::LiveCoachPanel);
                let txt = buffer_to_text(&render_to_buffer(&mut st, 80, 24));
                assert!(
                    txt.contains("✓ API · ") && txt.contains("Loading…"),
                    "{txt}"
                );
                assert!(st.tick(Instant::now() + Duration::from_secs(1)));
                assert_eq!(
                    key(&mut st, KeyCode::Esc),
                    TuiAction::Settings(SettingsCommand::Cancel)
                );
                assert_eq!(st.active_key_context(), ctx);
                assert!(
                    !st.apply_settings_update(SettingsUpdate::CliSessions(page(
                        CoachTab::Seats,
                        vec![candidate(Pi)]
                    )))
                    .0
                );
            }
        }
    }

    #[test]
    fn crossing_codex_never_changes_other_agents_tool_policy() {
        for (steps, agent) in [(1, Claude), (2, Pi), (3, OpenCode)] {
            let mut st = TuiState::new(UtcOffset::UTC);
            key(&mut st, KeyCode::F(6));
            discover(&mut st);
            key(&mut st, KeyCode::Down);
            assert_eq!(
                st.handle_key(press(KeyCode::Char('t')), Instant::now()),
                (false, TuiAction::None)
            );
            let text = buffer_to_text(&render_to_buffer(&mut st, 100, 20));
            assert!(
                text.contains("Tools: Read-only (Codex)")
                    && text.contains("[SB] codex · RTT")
                    && text.contains("private prompt")
                    && text.contains("One unavailable seat"),
                "{text}"
            );
            for _ in 0..steps {
                key(&mut st, KeyCode::Down);
            }
            for (toggle, expected) in [('t', "Read-only"), ('ㅅ', "No tools")] {
                key(&mut st, KeyCode::Char(toggle));
                let text = buffer_to_text(&render_to_buffer(&mut st, 100, 20));
                assert!(text.contains(&format!("Tools: {expected}")), "{text}");
            }
            for refresh in ['r', 'ㄱ'] {
                assert_eq!(
                    key(&mut st, KeyCode::Char(refresh)),
                    request(CoachTab::Seats, 0, true)
                );
                discover(&mut st);
            }
            assert_eq!(
                key(&mut st, KeyCode::Enter),
                TuiAction::Settings(SettingsCommand::SetReplyBackend(backend(agent, NoTools)))
            );
            assert!(st.live.coach_panel.is_none());
        }
    }

    #[test]
    fn preference_starts_from_non_codex_coach_only() {
        for (current, mode) in [(Codex, NoTools), (Pi, ReadOnly)] {
            let mut st = TuiState::new(UtcOffset::UTC);
            st.settings_status.reply_backend = backend(current, ReadOnly);
            assert_eq!(
                key(&mut st, KeyCode::Char('c')),
                request(CoachTab::from_agent(current), 0, false)
            );
            assert_eq!(
                st.switch_coach_tab(CoachTab::Seats, Instant::now()).1,
                request(CoachTab::Seats, 0, true)
            );
            discover(&mut st);
            for _ in 0..2 {
                key(&mut st, KeyCode::Down);
            }
            assert_eq!(
                key(&mut st, KeyCode::Enter),
                TuiAction::Settings(SettingsCommand::SetReplyBackend(backend(Claude, mode)))
            );
        }
    }

    #[test]
    fn live_mouse_and_wheel_choose_only_coach_rows() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let now = Instant::now();
        let buf = render_to_buffer(&mut st, 140, 24);
        let (x, y) = find_text(&buf, "F6 Coach").unwrap();
        assert_eq!(
            click(&mut st, x, y, now).1,
            request(CoachTab::Seats, 0, true)
        );
        discover(&mut st);
        let buf = render_to_buffer(&mut st, 90, 24);
        let (x, y) = find_text(&buf, "[SB]").unwrap();
        assert_eq!(st.hit_map().hit(x, y), Some(HitTarget::CoachPickerRow(1)));
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        assert!(wheel(&mut st, x, y, true, now).0);
        assert_eq!(st.live.coach_panel.as_ref().unwrap().selected, 1);
        assert_eq!(
            click(&mut st, x, y, now).1,
            TuiAction::Settings(SettingsCommand::SetReplyBackend(backend(Codex, ReadOnly)))
        );
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "No API key".into(),
        }));
        st.apply_settings_update(SettingsUpdate::Failed {
            task: SettingsTask::SavingReplyBackend,
            reason: "Coach save failed".into(),
        });
        let txt = buffer_to_text(&render_to_buffer(&mut st, 90, 24));
        assert!(txt.contains("Coach save failed"), "{txt}");
        assert_eq!(st.settings_status.reply_backend, ReplyBackend::Api);
        key(&mut st, KeyCode::F(6));
        assert!(st.active_alert().unwrap().text.contains("No API key"));
    }

    #[test]
    fn esc_dismisses_coach_before_selection_and_cancels_reply_after_note_delete() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.live.selection.selection = Some(crate::selection::Selection {
            pane: crate::selection::SelectablePane::Translation,
            anchor: (0, 0),
            head: (0, 3),
        });
        key(&mut st, KeyCode::F(6));
        discover(&mut st);
        assert_eq!(key(&mut st, KeyCode::Esc), TuiAction::None);
        assert!(st.selection().is_some());
        assert!(st.live.coach_panel.is_none());
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        assert_eq!(key(&mut st, KeyCode::Esc), TuiAction::None);
        assert!(st.selection().is_none());
        st.live.pending_note_delete = Some(0);
        assert_eq!(key(&mut st, KeyCode::Esc), TuiAction::None);
        assert!(st.live.pending_note_delete.is_none());
        assert_eq!(
            key(&mut st, KeyCode::Esc),
            TuiAction::Command(UiCommand::CancelReply)
        );
    }

    #[test]
    fn dock_shows_cli_mode_and_thinking_without_stale_replies() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
        let plain = buffer_to_text(&render_to_buffer(&mut st, 90, 24));
        assert!(plain.contains(&"─".repeat(70)) && !plain.contains("API ·"));
        st.settings_status.reply_backend = backend(Claude, NoTools);
        let cli = buffer_to_text(&render_to_buffer(&mut st, 90, 24));
        assert!(cli.contains("─ Claude · RTT (No tools) ─"), "{cli}");
        st.settings_status.reply_backend = backend(Codex, ReadOnly);
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        let generating = buffer_to_text(&render_to_buffer(&mut st, 90, 24));
        assert!(
            generating.contains("─ Codex · RTT (Read-only) · Thinking… ─")
                && generating.contains("Esc Cancel"),
            "{generating}"
        );
        assert!(!st
            .hit_map()
            .entries()
            .iter()
            .any(|(_, t)| matches!(t, HitTarget::ReplyOption(_))));
    }

    #[test]
    fn live_scrolls_all_sessions_and_clips_to_tiny_viewports() {
        let mut st = TuiState::new(UtcOffset::UTC);
        key(&mut st, KeyCode::F(6));
        let items = (1..=100)
            .map(|i| CliSessionCandidate {
                session_id: i.to_string(),
                title: "한글😀".repeat(100),
                safe_label: format!("project-{i}"),
                ..candidate(Claude)
            })
            .collect();
        st.apply_settings_update(SettingsUpdate::CliSessions(CliSessionPage {
            problems: vec!["notice".into()],
            ..page(CoachTab::Seats, items)
        }));
        key(&mut st, KeyCode::End);
        for (w, h) in [
            (1, 1),
            (2, 4),
            (7, 6),
            (25, 9),
            (38, 12),
            (52, 16),
            (100, 32),
        ] {
            let buf = render_to_buffer(&mut st, w, h);
            let hits: Vec<_> = st
                .hit_map()
                .entries()
                .iter()
                .filter(|(_, t)| matches!(t, HitTarget::CoachPickerRow(_)))
                .collect();
            assert!(hits.len() <= 8);
            for (r, _) in &hits {
                assert_eq!(r.intersection(buf.area), *r);
            }
            if w >= 52 {
                assert_eq!(hits.last().unwrap().1, HitTarget::CoachPickerRow(100));
                assert!(buffer_to_text(&buf).contains("project-100"));
            }
        }
    }

    #[test]
    fn raw_cli_reply_stays_visible_above_no_key_startup_notice() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Notice(
            "API key not set. Translation is off; CLI Reply Coach is ready.".to_string(),
        ));
        st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
            raw: "Check the retry path in engine.rs before merging.".to_string(),
            parsed: None,
            usage: rtt_core::Usage::default(),
        })));
        let alert = st.active_alert().expect("raw reply alert");
        assert!(alert.is_raw);
        assert!(!alert.is_error);
        assert!(alert.text.contains("retry path in engine.rs"));
        let rendered = buffer_to_text(&render_to_buffer(&mut st, 90, 24));
        assert!(rendered.contains("retry path in engine.rs"));

        // Actual errors still override the raw reply.
        st.apply_settings_update(SettingsUpdate::Failed {
            task: SettingsTask::SavingReplyBackend,
            reason: "disk full".to_string(),
        });
        let err = st.active_alert().expect("coach error alert");
        assert!(err.is_error);
        assert!(err.text.contains("disk full"));
    }
}
