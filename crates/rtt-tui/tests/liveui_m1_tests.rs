//! LIVEUI M1 TestBackend tests (UT-4) and capture generator (`docs/liveui-plan.md` sections 3, 4, 8).

use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;
use rtt_core::{
    CaptionLocale, EntryState, ExportState, Keynote, Lang, LogEntry, NoteId, NotesView,
    ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId, Speaker, StatsSnapshot, SummaryState,
    Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_session::load_tui_config;
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, SessionCommand, SettingsBackend,
    SettingsCommand,
};
use rtt_tui::test_support::{
    buffer_to_text, click, find_text, find_text_in_row, render_to_buffer, wheel,
};
use rtt_tui::{
    persist_notes_pane_config, ActiveTab, DisplayMode, FakeSettingsBackend, HitTarget,
    LangPanelRow, LiveFocus, Theme, TuiAction, TuiState, NOTES_EMPTY_DISABLED_TEXT,
    NOTES_EMPTY_ENABLED_TEXT, NOTES_WRITING_SUMMARY_TEXT,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_liveui_m1_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_live_state(notes_enabled: bool) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let mut fb = FakeSettingsBackend::with_stored_key();
    if !notes_enabled {
        fb.send(SettingsCommand::SetNotesEnabled(false));
        let _ = fb.poll();
    }
    st.set_settings_status(fb.status());
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![
            CaptionLocale::EnUs,
            CaptionLocale::JaJp,
            CaptionLocale::KoKr,
        ],
        target: Lang::Ko,
    });
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.04,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st
}

fn sample_entries(count: usize) -> Vec<LogEntry> {
    let base_ms = 1_795_703_520_000i64;
    (1..=count)
        .map(|i| LogEntry {
            id: SentenceId(i as u64),
            at: Timestamp::from_millis(base_ms + (i as i64) * 15_000),
            source: format!("Synthetic English sentence {i:02} for layout testing."),
            translation: Some(format!("Translated line {i:02} for layout check.")),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            lang: Some(Lang::En),
            speaker_label: None,
        })
        .collect()
}

fn sample_keynotes(count: usize) -> Vec<Keynote> {
    let base_ms = 1_795_703_520_000i64;
    (1..=count)
        .map(|i| Keynote {
            at: Timestamp::from_millis(base_ms + (i as i64) * 60_000),
            text: format!("Keynote {i:02}: synthetic checkpoint item confirmed."),
            kind: rtt_core::KeynoteKind::Auto,
        })
        .collect()
}

fn sample_notes_view(count: usize, summary: SummaryState) -> NotesView {
    NotesView {
        id: Some(NoteId("20261127-143000".to_string())),
        title: "RTT 2026-11-27 14:30".to_string(),
        lines: count * 4,
        keynotes: sample_keynotes(count),
        updating: false,
        summary,
        ..NotesView::default()
    }
}

fn sample_replies() -> ReplyState {
    ReplyState::Done(ReplyOutput {
        raw: String::new(),
        parsed: Some(ReplySet {
            target_text: "Can we finalize the Thursday release window?".to_string(),
            target_gloss: None,
            replies: vec![
                ReplyPair {
                    text: "Yes, Thursday afternoon works well for our team.".to_string(),
                    gloss: Some("Thursday afternoon works for us.".to_string()),
                },
                ReplyPair {
                    text: "Let us verify the staging checklist first.".to_string(),
                    gloss: Some("Verify staging checklist first.".to_string()),
                },
                ReplyPair {
                    text: "Could we push it to Friday morning instead?".to_string(),
                    gloss: Some("Suggest Friday morning instead.".to_string()),
                },
            ],
        }),
        usage: Usage::default(),
    })
}

// ============================================================================
// UT-4: L-2, L-3, L-4, L-10 layouts (120x30, 80x24, 52x16, 6-row rule, <40x10)
// ============================================================================

#[test]
fn ut4_layouts_side_by_side_stacked_six_row_rule_and_frameless() {
    let mut st = make_live_state(true);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(3)));
    st.apply_update(UiUpdate::Notes(sample_notes_view(3, SummaryState::Idle)));

    // 1. 120x30 (inner_w = 118 >= 100): side-by-side with vertical `│` divider, notes box = 47 (40%).
    let buf120 = render_to_buffer(&mut st, 120, 30);
    let txt120 = buffer_to_text(&buf120);
    // Vertical divider exists at sep_x = 1 + (118 - 47 - 1) = 71 on interior rows.
    assert_eq!(buf120[(71, 2)].symbol(), "│", "{txt120}");
    let (live_x, live_y) = find_text(&buf120, "Translated line 03").expect("translation left");
    let (note_x, note_y) = find_text(&buf120, "Keynote 03").expect("keynote right");
    assert!(live_x < 71, "translation must be left of divider: {live_x}");
    assert!(note_x > 71, "notes must be right of divider: {note_x}");
    assert!(
        st.hit_map().hit(live_x, live_y) == Some(HitTarget::LivePane)
            && st.hit_map().hit(note_x, note_y) == Some(HitTarget::NoteItem(2))
    );

    // 2. 80x24 (inner_w = 78 < 100): stacked with horizontal ` Notes ` and ` Say ` dividers.
    let buf80 = render_to_buffer(&mut st, 80, 24);
    let txt80 = buffer_to_text(&buf80);
    let (notes_lbl_x, notes_lbl_y) = find_text(&buf80, " Notes ").expect("stacked Notes label");
    let (_, live80_y) = find_text(&buf80, "Translated line 03").expect("live above");
    let (_, kn80_y) = find_text(&buf80, "Keynote 03").expect("notes below");
    assert!(live80_y < notes_lbl_y && notes_lbl_y < kn80_y, "{txt80}");
    // content_h = 21 -> timeline = 1, Say = 5 + 1, upper_h = 14 -> notes_h = 5, sep at y = 1 + (14 - 6) = 9.
    assert_eq!(notes_lbl_y, 9, "{txt80}");
    assert!(!buf80[(notes_lbl_x + 1, notes_lbl_y)]
        .modifier
        .contains(Modifier::BOLD));

    // 3. Narrow 52-col stacked layout: at 52x16 (content_h = 13) Notes hides first while Say & timeline stay;
    //    at 52x21 (content_h = 18, timeline = 1, Say = 4 + 1, upper_h = 12) notes_h = 5, live_h = 6 >= 6.
    let buf52_tight = render_to_buffer(&mut st, 52, 16);
    let txt52_tight = buffer_to_text(&buf52_tight);
    assert!(!txt52_tight.contains(" Notes "), "{txt52_tight}");
    assert!(txt52_tight.contains(" Say "), "{txt52_tight}");

    let buf52 = render_to_buffer(&mut st, 52, 21);
    let txt52 = buffer_to_text(&buf52);
    let (_, sep52_y) = find_text(&buf52, " Notes ").expect("52x21 stacked Notes label");
    assert_eq!(sep52_y, 7, "{txt52}"); // y = 1 + 6 = 7
    assert!(txt52.contains("Keynote 03"), "{txt52}");

    // 4. 6-row rule (L-3): 80x14 -> content_h = 11 -> live_h = 5 < 6 -> notes hidden!
    let buf14 = render_to_buffer(&mut st, 80, 14);
    let txt14 = buffer_to_text(&buf14);
    assert!(
        !txt14.contains(" Notes "),
        "6-row rule hides notes:\n{txt14}"
    );
    assert!(!txt14.contains("Keynote 03"), "{txt14}");
    assert!(!st.is_notes_pane_visible());

    // 5. Frameless (< 40x10, L-10): no notes pane.
    let buf_small = render_to_buffer(&mut st, 36, 8);
    let txt_small = buffer_to_text(&buf_small);
    assert!(!txt_small.contains("Keynote 03"), "{txt_small}");
    assert!(!st.is_notes_pane_visible());

    // 6. L-4: reply dock hides notes in stacked (80x24) but keeps notes in side-by-side (120x30).
    st.apply_update(UiUpdate::Reply(sample_replies()));
    let buf80_rep = render_to_buffer(&mut st, 80, 24);
    let txt80_rep = buffer_to_text(&buf80_rep);
    assert!(!txt80_rep.contains(" Notes "), "{txt80_rep}");
    assert!(
        txt80_rep.contains("Thursday afternoon works well"),
        "{txt80_rep}"
    );

    let buf120_rep = render_to_buffer(&mut st, 120, 30);
    let txt120_rep = buffer_to_text(&buf120_rep);
    assert!(
        txt120_rep.contains("Thursday afternoon works well"),
        "{txt120_rep}"
    );
    assert!(txt120_rep.contains("Keynote 03"), "{txt120_rep}");
}

// ============================================================================
// UT-4: L-6 `n` toggle + persistence & Live notes Off auto-hide
// ============================================================================

#[test]
fn ut4_n_toggle_persistence_and_live_notes_off_auto_hide() {
    let t0 = Instant::now();
    let mut st = make_live_state(true);
    st.apply_update(UiUpdate::Notes(sample_notes_view(2, SummaryState::Idle)));

    // Visible initially.
    let buf_on = render_to_buffer(&mut st, 80, 24);
    assert!(find_text(&buf_on, " Notes ").is_some());

    // Press `n` -> hides notes pane and schedules saving notes_pane = false.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('n')), t0),
        (true, TuiAction::None)
    );
    assert!(!st.notes_pane());
    let pending_false = st.take_pending_notes_pane_save();
    assert_eq!(pending_false, Some(false));
    let buf_off = render_to_buffer(&mut st, 80, 24);
    assert!(find_text(&buf_off, " Notes ").is_none());

    // Persist to a temp tui.json and verify reload.
    let dir = temp_dir("notes_pane_save");
    persist_notes_pane_config(&dir, pending_false.unwrap());
    let reloaded = load_tui_config(&dir);
    assert!(reloaded.notices.is_empty());
    assert!(!reloaded.config.notes_pane);

    // Korean IME `ㅜ` toggles it back on and saves true.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅜ')), t0),
        (true, TuiAction::None)
    );
    assert!(st.notes_pane());
    let pending_true = st.take_pending_notes_pane_save();
    assert_eq!(pending_true, Some(true));
    persist_notes_pane_config(&dir, pending_true.unwrap());
    assert!(load_tui_config(&dir).config.notes_pane);
    let _ = fs::remove_dir_all(&dir);

    // Live notes Off with no content -> takes no space even when notes_pane == true (L-6).
    let mut st_off = make_live_state(false);
    assert!(st_off.notes_pane());
    assert!(!st_off.should_show_notes_pane());
    let buf_auto_hidden = render_to_buffer(&mut st_off, 80, 24);
    assert!(find_text(&buf_auto_hidden, " Notes ").is_none());
    assert!(!buffer_to_text(&buf_auto_hidden).contains(NOTES_EMPTY_DISABLED_TEXT));

    // Pressing `n` reveals N-C2 notice; pressing `n` again hides it.
    let _ = st_off.handle_key(press(KeyCode::Char('n')), t0);
    let buf_nc2 = render_to_buffer(&mut st_off, 80, 24);
    assert!(buffer_to_text(&buf_nc2).contains(NOTES_EMPTY_DISABLED_TEXT));
    let _ = st_off.handle_key(press(KeyCode::Char('n')), t0);
    let buf_rehidden = render_to_buffer(&mut st_off, 80, 24);
    assert!(find_text(&buf_rehidden, " Notes ").is_none());
}

// ============================================================================
// UT-4: L-7 focus (`←`/`→`, bold indicator, scroll routing) & M-3 wheel scroll
// ============================================================================

#[test]
fn ut4_focus_bold_indicator_key_scroll_and_pointer_wheel_without_focus_change() {
    let t0 = Instant::now();
    let mut st = make_live_state(true);
    st.apply_update(UiUpdate::HistoryLoaded(sample_entries(20)));
    st.apply_update(UiUpdate::Notes(sample_notes_view(20, SummaryState::Idle)));

    // Render stacked 80x24: initially Translation focused, ` Notes ` NOT bold.
    let buf80 = render_to_buffer(&mut st, 80, 24);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    let (nx, ny) = find_text(&buf80, " Notes ").expect("Notes label");
    assert!(!buf80[(nx + 1, ny)].modifier.contains(Modifier::BOLD));

    // Home is ignored when Translation is focused (L-7).
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (false, TuiAction::None)
    );

    // Press `→` -> focuses Notes, bolds ` Notes ` in stacked layout.
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    let buf80_f = render_to_buffer(&mut st, 80, 24);
    assert!(buf80_f[(nx + 1, ny)].modifier.contains(Modifier::BOLD));

    // Side-by-side 120x30: title is BOLD when Notes focused, NOT bold when Translation focused.
    let buf120_f = render_to_buffer(&mut st, 120, 30);
    let (tx, ty) = find_text(&buf120_f, "RTT 2026-11-27 14:30").expect("notes header title");
    assert!(buf120_f[(tx, ty)].modifier.contains(Modifier::BOLD));
    assert_eq!(
        st.handle_key(press(KeyCode::Left), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    let buf120_u = render_to_buffer(&mut st, 120, 30);
    assert!(!buf120_u[(tx, ty)].modifier.contains(Modifier::BOLD));

    // M-3: Wheel over NotesPane while Translation is focused scrolls ONLY Notes by 3 lines
    // and leaves focus on Translation!
    let (note_x, note_y) = find_text(&buf120_u, "Keynote 20").expect("notes content");
    let (live_x, live_y) = find_text(&buf120_u, "Translated line 20").expect("live content");
    assert!(st.is_following());
    assert!(st.is_notes_following());

    let (w_notes, _) = wheel(&mut st, note_x, note_y, false, t0);
    assert!(w_notes);
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert!(
        !st.is_notes_following(),
        "notes pane should have scrolled up"
    );
    assert!(st.is_following(), "translation pane must not have scrolled");

    // Clicking NotesPane focuses Notes; then Home scrolls notes to top.
    assert_eq!(click(&mut st, note_x, note_y, t0), (true, TuiAction::None));
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.notes_scroll_top(), 0);

    // M-3: Wheel over LivePane while Notes is focused scrolls ONLY Translation and keeps focus on Notes!
    let (w_live, _) = wheel(&mut st, live_x, live_y, false, t0);
    assert!(w_live);
    assert_eq!(st.live_focus(), LiveFocus::Notes);
    assert!(
        !st.is_following(),
        "translation pane should have scrolled up"
    );
    assert_eq!(st.notes_scroll_top(), 0, "notes pane must stay at top");

    // Clicking LivePane returns focus to Translation.
    assert_eq!(click(&mut st, live_x, live_y, t0), (true, TuiAction::None));
    assert_eq!(st.live_focus(), LiveFocus::Translation);
}

// ============================================================================
// UT-4: L-8 F8 in Live & Sessions (temp show without saving, follow re-engaged)
// ============================================================================

#[test]
fn ut4_f8_in_live_and_sessions_temporarily_reveals_and_follows_without_saving() {
    let t0 = Instant::now();
    let mut st = make_live_state(true);
    st.apply_update(UiUpdate::Notes(sample_notes_view(20, SummaryState::Idle)));
    let _ = render_to_buffer(&mut st, 80, 24);
    st.notes_scroll_home();
    assert!(!st.is_notes_following());

    // Hide notes via `n`, consume its save flag.
    let _ = st.handle_key(press(KeyCode::Char('n')), t0);
    assert_eq!(st.take_pending_notes_pane_save(), Some(false));
    assert!(!st.should_show_notes_pane());
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Press F8 in Live -> requests summary, reveals notes temporarily, re-engages follow,
    // keeps focus on Translation, and does NOT schedule saving notes_pane=true!
    let (changed, action) = st.handle_key(press(KeyCode::F(8)), t0);
    assert!(changed);
    assert_eq!(action, TuiAction::Command(UiCommand::RequestSummary));
    assert!(st.should_show_notes_pane());
    assert!(
        !st.notes_pane(),
        "persisted notes_pane pref must stay false"
    );
    assert_eq!(st.take_pending_notes_pane_save(), None);
    assert!(st.is_notes_following());
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Press F8 from Sessions -> switches to Live and requests summary.
    st.select_tab(ActiveTab::Sessions);
    let (changed2, action2) = st.handle_key(press(KeyCode::F(8)), t0);
    assert!(changed2);
    assert_eq!(action2, TuiAction::Command(UiCommand::RequestSummary));
    assert_eq!(st.active_tab(), ActiveTab::Live);
}

// ============================================================================
// UT-4: Reply option click, F10 lang panel click/wheel, Status bar click (M-7), L-11 hints
// ============================================================================

#[test]
fn ut4_reply_click_lang_panel_mouse_status_bar_m7_and_l11_hints() {
    let t0 = Instant::now();

    // 1. Reply option click copies exact reply text (table 4.1).
    let mut st = make_live_state(true);
    st.apply_update(UiUpdate::Reply(sample_replies()));
    let buf_rep = render_to_buffer(&mut st, 120, 30);
    let (r2_x, r2_y) = find_text(&buf_rep, "verify the staging checklist").expect("reply 2");
    let (changed, action) = click(&mut st, r2_x, r2_y, t0);
    assert!(changed);
    assert_eq!(
        action,
        TuiAction::CopyToClipboard("Let us verify the staging checklist first.".to_string())
    );
    assert_eq!(st.copied_index(), Some(1));

    // Close reply dock.
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // 2. Status bar clicks on Live tab (M-7): mode=F3, mic=F9, lang=F10, cost=None.
    st.set_mic_state(MicMode::Record, MicCaptionsState::Off);
    let buf_sb = render_to_buffer(&mut st, 120, 30);
    let status_y = 29u16;

    let mode_x = find_text_in_row(&buf_sb, status_y, "Translate").expect("mode in status bar");
    assert_eq!(
        click(&mut st, mode_x, status_y, t0),
        (false, TuiAction::Session(SessionCommand::CycleMode))
    );

    let mic_x = find_text_in_row(&buf_sb, status_y, "Mic record").expect("mic in status bar");
    assert_eq!(
        click(&mut st, mic_x, status_y, t0),
        (false, TuiAction::Session(SessionCommand::CycleMic))
    );

    let cost_x = find_text_in_row(&buf_sb, status_y, "Today $0.04").expect("cost in status bar");
    assert_eq!(
        click(&mut st, cost_x, status_y, t0),
        (false, TuiAction::None),
        "cost must not be clickable (M-7)"
    );

    let lang_x = find_text_in_row(&buf_sb, status_y, "English→Korean").expect("lang in status bar");
    assert_eq!(
        click(&mut st, lang_x, status_y, t0),
        (true, TuiAction::None)
    );
    assert!(st.is_lang_panel_open());

    // 3. F10 language panel mouse: row label click, value click (->), wheel, Enter Apply.
    let buf_lp = render_to_buffer(&mut st, 120, 30);
    assert_eq!(st.lang_panel().unwrap().selected_row, LangPanelRow::Caption);
    let (tgt_lbl_x, tgt_lbl_y) = find_text(&buf_lp, "Translate to").expect("Translate to label");
    assert_eq!(
        click(&mut st, tgt_lbl_x, tgt_lbl_y, t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.lang_panel().unwrap().selected_row, LangPanelRow::Target);
    let orig_target = st.lang_panel().unwrap().selected_target;

    // Click the value text "Korean" -> cycles Target language with Right!
    let val_x = find_text_in_row(&buf_lp, tgt_lbl_y, "Korean").expect("Korean value");
    assert_eq!(
        click(&mut st, val_x, tgt_lbl_y, t0),
        (true, TuiAction::None)
    );
    let next_target = st.lang_panel().unwrap().selected_target;
    assert_ne!(next_target, orig_target);

    // Wheel up over lang panel row moves back to Caption row.
    assert_eq!(
        wheel(&mut st, tgt_lbl_x, tgt_lbl_y, false, t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.lang_panel().unwrap().selected_row, LangPanelRow::Caption);

    // Click "Enter Apply" inside panel -> emits SetTarget and closes panel!
    let (apply_x, apply_y) = find_text(&buf_lp, "Enter Apply").expect("Enter Apply button");
    assert_eq!(
        click(&mut st, apply_x, apply_y, t0),
        (
            true,
            TuiAction::Session(SessionCommand::SetTarget(next_target))
        )
    );
    assert!(!st.is_lang_panel_open());

    // Status bar clicks are NOT registered on non-Live tabs (M-7).
    st.select_tab(ActiveTab::Sessions);
    let buf_sess = render_to_buffer(&mut st, 120, 30);
    let s_mode_x = find_text_in_row(&buf_sess, status_y, "Translate").expect("mode on Sessions");
    assert_eq!(
        click(&mut st, s_mode_x, status_y, t0),
        (false, TuiAction::None)
    );

    // 4. L-11 bottom hint bar: unchanged at 80x24, adds `F8 Summary · n Notes` at 120x30.
    st.select_tab(ActiveTab::Live);
    let buf80 = render_to_buffer(&mut st, 80, 24);
    let hint80 = buffer_to_text(&buf80)
        .lines()
        .nth(22)
        .unwrap_or("")
        .to_string();
    assert!(
        hint80
            .contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear"),
        "{hint80}"
    );
    assert!(!hint80.contains("F8 Summary"), "{hint80}");
    assert!(!hint80.contains("n Notes"), "{hint80}");

    let buf120 = render_to_buffer(&mut st, 120, 30);
    let hint120 = buffer_to_text(&buf120)
        .lines()
        .nth(28)
        .unwrap_or("")
        .to_string();
    assert!(hint120.contains("F8 Summary · n Notes"), "{hint120}");

    // Clicking `n Notes` on the 120x30 hint bar toggles notes pane identically to `n`!
    let (n_btn_x, n_btn_y) = find_text(&buf120, "n Notes").expect("n Notes button");
    assert_eq!(
        click(&mut st, n_btn_x, n_btn_y, t0),
        (true, TuiAction::None)
    );
    assert!(!st.notes_pane());

    // Clicking `F8 Summary` on the 120x30 hint bar requests summary and reveals notes!
    let (f8_btn_x, f8_btn_y) = find_text(&buf120, "F8 Summary").expect("F8 Summary button");
    assert_eq!(
        click(&mut st, f8_btn_x, f8_btn_y, t0),
        (true, TuiAction::Command(UiCommand::RequestSummary))
    );
    assert!(st.should_show_notes_pane());
}

// ============================================================================
// Screen captures for reports/W1-liveui-captures.md (120x30, 80x24, 52x16 x 4)
// ============================================================================

#[test]
fn ut4_live_screen_captures_at_120x30_80x24_and_52x16() {
    let sizes: [(u16, u16); 3] = [(120, 30), (80, 24), (52, 16)];
    let mut report = String::from(
        "# W1 LiveUI Screen Captures (M1)\n\n\
         Generated via `ratatui::TestBackend` with synthetic text only (zero windows, zero sound, zero network calls).\n\n",
    );

    fn push_capture(report: &mut String, title: &str, w: u16, h: u16, screen: &str) {
        report.push_str(&format!(
            "### {title} ({w}x{h})\n\n```text\n{screen}\n```\n\n"
        ));
    }

    // 1. Live — no notes yet (empty notes pane with N-C1)
    report.push_str("## 1. Live — Empty Notes\n\n");
    for &(w, h) in &sizes {
        let mut st = make_live_state(true);
        st.apply_update(UiUpdate::HistoryLoaded(sample_entries(3)));
        let buf = render_to_buffer(&mut st, w, h);
        let screen = buffer_to_text(&buf);
        assert!(screen.contains("Translated line 03"), "{screen}");
        let collapsed: String = screen
            .lines()
            .map(|l| l.trim().trim_matches('│').trim())
            .collect::<Vec<_>>()
            .join(" ");
        if h >= 20 {
            assert!(collapsed.contains("Key points appear here"), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        if w >= 120 {
            assert!(screen.contains("F8 Summary · n Notes"), "{screen}");
        } else {
            assert!(!screen.contains("F8 Summary"), "{screen}");
        }
        push_capture(&mut report, "Live — Empty Notes", w, h, &screen);
    }

    // 2. Live — multiple keynotes
    report.push_str("## 2. Live — Multiple Keynotes\n\n");
    for &(w, h) in &sizes {
        let mut st = make_live_state(true);
        st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
        st.apply_update(UiUpdate::Notes(sample_notes_view(4, SummaryState::Idle)));
        st.apply_update(UiUpdate::NotesExport(ExportState::Local));
        let buf = render_to_buffer(&mut st, w, h);
        let screen = buffer_to_text(&buf);
        if h >= 20 {
            assert!(screen.contains("Keynote 04"), "{screen}");
            assert!(screen.contains("RTT 2026-11-27 14:30"), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Live — Multiple Keynotes", w, h, &screen);
    }

    // 3. Live — summarizing (streaming)
    report.push_str("## 3. Live — Summarizing\n\n");
    for &(w, h) in &sizes {
        let mut st = make_live_state(true);
        st.apply_update(UiUpdate::HistoryLoaded(sample_entries(4)));
        st.apply_update(UiUpdate::Notes(sample_notes_view(
            2,
            SummaryState::Generating {
                text: "## Overview\nThe team reviewed synthetic milestone items and agreed on Thursday afternoon.".to_string(),
            },
        )));
        let buf = render_to_buffer(&mut st, w, h);
        let screen = buffer_to_text(&buf);
        if h >= 20 {
            if w >= 120 {
                assert!(screen.contains(NOTES_WRITING_SUMMARY_TEXT), "{screen}");
            }
            assert!(screen.contains("Overview"), "{screen}");
        } else {
            assert!(!screen.contains(" Notes "), "{screen}");
            assert!(screen.contains(" Say "), "{screen}");
        }
        push_capture(&mut report, "Live — Summarizing", w, h, &screen);
    }

    // 4. Live — reply suggestions open
    report.push_str("## 4. Live — Reply Suggestions Open\n\n");
    for &(w, h) in &sizes {
        let mut st = make_live_state(true);
        st.set_display_mode(DisplayMode::Translate);
        st.apply_update(UiUpdate::HistoryLoaded(sample_entries(3)));
        st.apply_update(UiUpdate::Notes(sample_notes_view(3, SummaryState::Idle)));
        st.apply_update(UiUpdate::Reply(sample_replies()));
        let buf = render_to_buffer(&mut st, w, h);
        let screen = buffer_to_text(&buf);
        assert!(screen.contains("1 Yes, Thursday afternoon"), "{screen}");
        if w >= 120 {
            // Side-by-side keeps notes visible alongside reply dock (L-4).
            assert!(screen.contains("Keynote 03"), "{screen}");
        } else {
            // Stacked temporarily hides notes while reply dock is open (L-4).
            assert!(!screen.contains(" Notes "), "{screen}");
        }
        push_capture(&mut report, "Live — Reply Suggestions Open", w, h, &screen);
    }

    // Also verify empty enabled text constant is reachable cleanly.
    assert!(!NOTES_EMPTY_ENABLED_TEXT.is_empty());

    if std::env::var_os("RTT_WRITE_LIVEUI_CAPTURES").is_some() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let out_path = manifest_dir
            .join("..")
            .join("..")
            .join("reports")
            .join("W1-liveui-captures.md");
        fs::write(&out_path, &report).expect("write reports/W1-liveui-captures.md");
    }
}
