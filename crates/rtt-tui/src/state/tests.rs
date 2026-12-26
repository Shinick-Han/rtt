#[cfg(test)]
use super::*;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState,
    SentenceId, SourceStatus, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, Level, MicCaptionsState, MicMode, RecordingStatus,
    SessionCommand, SessionId, SessionUpdate,
};
use time::UtcOffset;

use crate::chrome::{render_tui, SCROLLBAR_THUMB_SYMBOL};
use crate::current_renderer::BoldCurrentRenderer;
use crate::theme::Theme;
use crate::wrap::display_width;

pub(crate) fn entry(id: u64, src: &str, ko: Option<&str>, state: EntryState) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
        source: src.to_string(),
        translation: ko.map(str::to_string),
        state,
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

pub(crate) fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(crate) fn sample_reply_output() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "Target?".to_string(),
            target_gloss: Some("대상?".to_string()),
            replies: vec![
                ReplyPair {
                    text: "First reply.".to_string(),
                    gloss: Some("첫 번째 답변.".to_string()),
                },
                ReplyPair {
                    text: "Second reply.".to_string(),
                    gloss: Some("두 번째 답변.".to_string()),
                },
                ReplyPair {
                    text: "Third reply.".to_string(),
                    gloss: Some("세 번째 답변.".to_string()),
                },
            ],
        }),
        usage: Usage::default(),
    }
}

pub(crate) fn render_to_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw");
    terminal.backend().buffer().clone()
}

pub(crate) fn buffer_to_text(buf: &Buffer) -> String {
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

pub(crate) fn mk_entry(id: u64, src: &str, ko: Option<&str>, state: EntryState) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
        source: src.to_string(),
        translation: ko.map(str::to_string),
        state,
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

pub(crate) fn sample_replies() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "How are you?".to_string(),
            target_gloss: Some("어떻게 지내?".to_string()),
            replies: vec![
                ReplyPair {
                    text: "Doing great, thanks!".to_string(),
                    gloss: Some("잘 지내, 고마워!".to_string()),
                },
                ReplyPair {
                    text: "Pretty busy this week.".to_string(),
                    gloss: Some("이번 주는 좀 바빠.".to_string()),
                },
                ReplyPair {
                    text: "Not bad at all.".to_string(),
                    gloss: Some("전혀 나쁘지 않아.".to_string()),
                },
            ],
        }),
        usage: Usage::default(),
    }
}

pub(crate) fn assert_no_background_colors(buf: &Buffer) {
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            assert_eq!(buf[(x, y)].bg, Color::Reset, "unexpected bg at ({x},{y})");
        }
    }
}

pub(crate) fn assert_plain_fg_and_no_bg(buf: &Buffer) {
    assert_no_background_colors(buf);
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            assert!(
                matches!(cell.fg, Color::Reset | Color::Red),
                "unexpected plain fg {:?} at ({x},{y})",
                cell.fg
            );
        }
    }
}

pub(crate) fn assert_no_dim_and_no_bg(buf: &Buffer) {
    assert_no_background_colors(buf);
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            assert!(
                !cell.modifier.contains(Modifier::DIM),
                "unexpected DIM modifier at ({x},{y}) symbol={:?}",
                cell.symbol()
            );
        }
    }
}

pub(crate) fn find_substr_x(buf: &Buffer, y: u16, needle: &str) -> Option<u16> {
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

pub(crate) fn assert_row_is_completely_blank(buf: &Buffer, y: u16) {
    for x in 0..buf.area.width {
        assert_eq!(
            buf[(x, y)].symbol(),
            " ",
            "expected blank row y={y}, found {:?} at x={x}",
            buf[(x, y)].symbol()
        );
    }
}

#[test]
fn applies_all_six_ui_update_variants_and_alert_priority() {
    let mut st = TuiState::new(UtcOffset::UTC);

    // 1. HistoryLoaded
    st.apply_update(UiUpdate::HistoryLoaded(vec![entry(
        1,
        "One.",
        Some("하나."),
        EntryState::Done,
    )]));
    assert_eq!(st.rows().len(), 1);
    assert_eq!(st.rows()[0].translation, "하나.");

    // 2. EntryUpsert (append + replace in place)
    st.apply_update(UiUpdate::EntryUpsert(entry(
        2,
        "Two",
        None,
        EntryState::Open,
    )));
    assert_eq!(st.rows().len(), 2);
    st.apply_update(UiUpdate::EntryUpsert(entry(
        2,
        "Two.",
        Some("둘."),
        EntryState::Done,
    )));
    assert_eq!(st.rows().len(), 2);
    assert_eq!(st.rows()[1].translation, "둘.");

    // 3. Stats
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.123,
        partial_translation_on: false,
        ..StatsSnapshot::default()
    }));
    assert_eq!(st.cost_text(), "Today $0.12");
    assert_eq!(
        st.active_alert().expect("status fallback").text,
        "Partial translation off"
    );

    // 4. Notice beats status fallback
    st.apply_update(UiUpdate::Notice("Settings warning".to_string()));
    assert_eq!(st.active_alert().expect("notice").text, "Settings warning");

    // 5. Source warning beats notice; Source error beats reply error
    st.apply_update(UiUpdate::Source(SourceStatus::Starting));
    assert_eq!(
        st.active_alert().expect("source starting").text,
        "Connecting to Live Captions…"
    );
    assert!(!st.active_alert().expect("not error").is_error);

    // 6. Reply failed beats source warning
    st.apply_update(UiUpdate::Reply(ReplyState::Failed {
        message: "No recent captions.".to_string(),
    }));
    let reply_err = st.active_alert().expect("reply err");
    assert_eq!(reply_err.text, "Error: No recent captions.");
    assert!(reply_err.is_error);

    // Source Unavailable beats reply error
    st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
        reason: "missing".to_string(),
    }));
    let src_err = st.active_alert().expect("src err");
    assert!(src_err.text.contains("Live Captions unavailable"));
    assert!(src_err.is_error);
}

#[test]
fn tab_and_shift_tab_cycle_visible_tabs_and_hide_player_when_closed() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let now = Instant::now();

    assert_eq!(st.active_tab(), ActiveTab::Live);
    assert_eq!(st.visible_tabs(), &[ActiveTab::Live, ActiveTab::Sessions]);

    // Tab cycles Live -> Sessions -> Live when player is closed (Settings is a popup, not a tab).
    assert_eq!(
        st.handle_key(press(KeyCode::Tab), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    // Live-only keys (Enter/r) do not trigger replies while on Sessions tab
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), now),
        (false, TuiAction::None)
    );
    // Global quit still works on Sessions tab
    assert_eq!(
        st.handle_key(press(KeyCode::Char('q')), now),
        (false, TuiAction::Command(UiCommand::Quit))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Tab), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Live);

    // Open player -> 3 tabs visible; Shift+Tab (BackTab) moves backward Live -> Player -> Sessions
    st.set_player_open(true);
    assert_eq!(
        st.visible_tabs(),
        &[ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
    );
    assert_eq!(
        st.handle_key(press(KeyCode::BackTab), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Player);
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT), now),
        (true, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Sessions);

    // Closing player while on Player tab falls back to Sessions
    st.set_active_tab(ActiveTab::Player);
    st.set_player_open(false);
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
}

#[test]
fn formats_recording_hms_and_single_cell_level_meter() {
    assert_eq!(format_elapsed_hms(0), "00:00:00");
    assert_eq!(format_elapsed_hms(754_000), "00:12:34");
    assert_eq!(format_elapsed_hms(3_661_500), "01:01:01");

    let meter = format_level_meter([0.0, 0.5, 1.0]);
    assert_eq!(meter.chars().count(), 3);
    assert_eq!(meter, "▁▅█");
    for ch in LEVEL_BLOCKS {
        let s = ch.to_string();
        assert_eq!(crate::wrap::display_width(&s), 1);
    }
}

#[test]
fn r4_2_hides_partial_off_only_in_non_translate_modes_while_keeping_hotkey_and_notice() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        partial_translation_on: false,
        ..StatsSnapshot::default()
    }));

    // Translate mode keeps PARTIAL_OFF_TEXT unchanged.
    st.set_display_mode(DisplayMode::Translate);
    assert_eq!(
        st.active_alert().map(|a| a.text),
        Some("Partial translation off".to_string())
    );

    // Transcribe and RecordOnly hide PARTIAL_OFF_TEXT when hotkey is healthy.
    for mode in [DisplayMode::Transcribe, DisplayMode::RecordOnly] {
        st.set_display_mode(mode);
        assert_eq!(
            st.active_alert(),
            None,
            "mode {mode:?} must hide partial off"
        );
    }

    // When hotkey registration failed, non-translate modes show ONLY "Hotkey registration failed".
    st.mark_hotkey_failed();
    st.set_display_mode(DisplayMode::Translate);
    assert_eq!(
        st.active_alert().map(|a| a.text),
        Some("Hotkey registration failed · Partial translation off".to_string())
    );
    for mode in [DisplayMode::Transcribe, DisplayMode::RecordOnly] {
        st.set_display_mode(mode);
        assert_eq!(
            st.active_alert().map(|a| a.text),
            Some("Hotkey registration failed".to_string())
        );
    }

    // Notice remains visible in non-translate modes as well.
    st.apply_update(UiUpdate::Notice("Test notice".to_string()));
    st.set_display_mode(DisplayMode::Transcribe);
    assert_eq!(
        st.active_alert().map(|a| a.text),
        Some("Test notice".to_string())
    );
}

#[test]
fn mu1_f9_cycles_mic_globally_and_explorer_takes_precedence() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();

    // Global F9 emits CycleMic on Live, Sessions, and Player tabs.
    assert_eq!(
        st.handle_key(press(KeyCode::F(9)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMic))
    );
    st.set_active_tab(ActiveTab::Sessions);
    assert_eq!(
        st.handle_key(press(KeyCode::F(9)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMic))
    );
    st.set_player_open(true);
    st.set_active_tab(ActiveTab::Player);
    assert_eq!(
        st.handle_key(press(KeyCode::F(9)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMic))
    );

    // When explorer is open on Sessions tab, explorer receives F9 first (does NOT emit CycleMic).
    st.set_active_tab(ActiveTab::Sessions);
    let _ = st.handle_key(press(KeyCode::F(7)), t0);
    assert!(st.is_explorer_open());
    assert_eq!(
        st.handle_key(press(KeyCode::F(9)), t0),
        (false, TuiAction::None)
    );
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert!(!st.is_explorer_open());

    // SessionUpdate::Mic updates mic_mode and mic_captions_state.
    assert!(st.apply_session_update(SessionUpdate::Mic {
        mode: MicMode::Transcribe,
        captions: MicCaptionsState::Pending,
    }));
    assert_eq!(st.mic_mode(), MicMode::Transcribe);
    assert_eq!(st.mic_captions_state(), &MicCaptionsState::Pending);
}

#[test]
fn level_meter_uses_dbfs_scale() {
    let from_dbfs = |db: f32| 10.0_f32.powf(db / 20.0);
    let glyph_for = |level: Level| -> char {
        let v = normalize_level(level);
        let s = format_level_meter([v, v, v]);
        s.chars().next().expect("meter char")
    };

    // Silence, negative, and non-finite inputs map to '▁'.
    assert_eq!(
        glyph_for(Level {
            peak: 0.0,
            rms: 0.0
        }),
        '▁'
    );
    assert_eq!(
        glyph_for(Level {
            peak: -0.5,
            rms: -0.5
        }),
        '▁'
    );
    assert_eq!(
        glyph_for(Level {
            peak: f32::NAN,
            rms: f32::NAN
        }),
        '▁'
    );

    // Specified dBFS anchor points: -70 -> ▁, -60 -> ▁, -42 -> ▃, -33 -> ▄, -26 -> ▅, -6 -> ▇, 0 -> █.
    let cases: &[(f32, char)] = &[
        (-70.0, '▁'),
        (-60.0, '▁'),
        (-42.0, '▃'),
        (-33.0, '▄'),
        (-26.0, '▅'),
        (-6.0, '▇'),
        (0.0, '█'),
    ];
    for &(db, expected) in cases {
        let amp = from_dbfs(db);
        assert_eq!(
            glyph_for(Level {
                peak: amp,
                rms: amp
            }),
            expected,
            "{db} dBFS (rms={amp}) should render as {expected}"
        );
    }

    // Peak fallback when rms is 0 or non-finite.
    assert_eq!(
        glyph_for(Level {
            peak: from_dbfs(-33.0),
            rms: 0.0
        }),
        '▄'
    );
    assert_eq!(
        glyph_for(Level {
            peak: from_dbfs(-26.0),
            rms: f32::NAN
        }),
        '▅'
    );

    // Both primary level and mic_level in TuiState share the same dBFS scale.
    let mut st = TuiState::new(UtcOffset::UTC);
    let amp_sys = from_dbfs(-33.0);
    let amp_mic = from_dbfs(-26.0);
    let _ = st.apply_session_update(SessionUpdate::Recording(RecordingStatus::Active {
        session: SessionId("20261126-level".to_string()),
        name: "레벨".to_string(),
        part: 1,
        elapsed_ms: 1_000,
        level: Level {
            peak: amp_sys,
            rms: amp_sys,
        },
        mic_level: Some(Level {
            peak: amp_mic,
            rms: amp_mic,
        }),
    }));
    let badge = st.recording_badge().expect("active badge");
    assert_eq!(format_level_meter(badge.level_bars), "▁▁▄");
    assert_eq!(
        format_level_meter(badge.mic_level_bars.expect("mic bars")),
        "▁▁▅"
    );
}

#[test]
fn t5_f4_clears_live_and_emits_clear_live_before_new_session_on_all_tabs() {
    let t0 = Instant::now();
    for (idx, tab) in [ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Player]
        .into_iter()
        .enumerate()
    {
        let mut st = TuiState::new(UtcOffset::UTC);
        let id = (idx as u64) + 10;
        st.apply_update(UiUpdate::EntryUpsert(entry(
            id,
            "Before F4.",
            Some("F4 이전."),
            EntryState::Done,
        )));
        if tab == ActiveTab::Player {
            st.set_player_open(true);
        }
        st.set_active_tab(tab);

        let (changed, action) = st.handle_key(press(KeyCode::F(4)), t0);
        assert!(changed, "F4 on {tab:?} must mark screen dirty");
        assert!(st.rows().is_empty(), "F4 on {tab:?} must clear live rows");
        assert_eq!(
            action,
            TuiAction::CommandAndSession(
                UiCommand::ClearLive {
                    keep_from: SentenceId(id + 1)
                },
                SessionCommand::NewSession
            ),
            "F4 on {tab:?} must emit ClearLive then NewSession"
        );
    }
}

#[test]
fn lang_t4_one_shot_alerts_for_same_language_needs_restart_and_failed() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];

    // Normal En -> Ko: no alert.
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: installed.clone(),
        target: Lang::Ko,
    }));
    assert_eq!(st.active_alert(), None);

    // Transition to same language Ko -> Ko in Translate mode -> one-shot non-error notice.
    let same = LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
        installed: installed.clone(),
        target: Lang::Ko,
    };
    assert!(st.apply_session_update(SessionUpdate::Languages(same.clone())));
    let alert = st.active_alert().expect("same-language alert");
    assert_eq!(
        alert.text,
        "Caption language and target language are the same, so nothing is translated"
    );
    assert!(!alert.is_error);

    // Clear alert manually (e.g. F9) and re-send identical Languages update -> does NOT re-fire.
    let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
    assert_eq!(st.active_alert(), None);
    assert!(!st.apply_session_update(SessionUpdate::Languages(same)));
    assert_eq!(st.active_alert(), None);

    // NeedsRestart -> one-shot non-error notice.
    let needs_restart = LanguageStatus {
        caption: CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed: installed.clone(),
        target: Lang::En,
    };
    assert!(st.apply_session_update(SessionUpdate::Languages(needs_restart.clone())));
    let nr_alert = st.active_alert().expect("needs-restart alert");
    assert_eq!(nr_alert.text, "Restart Live Captions to switch to Korean");
    assert!(!nr_alert.is_error);

    // Duplicate NeedsRestart does not re-fire after clearing.
    let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
    assert!(!st.apply_session_update(SessionUpdate::Languages(needs_restart)));
    assert_eq!(st.active_alert(), None);

    // Failed -> one-shot RED error alert.
    let failed = LanguageStatus {
        caption: CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "registry write failed".to_string(),
        },
        installed,
        target: Lang::En,
    };
    assert!(st.apply_session_update(SessionUpdate::Languages(failed.clone())));
    let fail_alert = st.active_alert().expect("failed alert");
    assert_eq!(
        fail_alert.text,
        "Could not switch to Korean: registry write failed"
    );
    assert!(fail_alert.is_error);

    // Duplicate Failed does not re-fire after clearing.
    let _ = st.handle_key(press(KeyCode::F(9)), Instant::now());
    assert!(!st.apply_session_update(SessionUpdate::Languages(failed)));
    assert_eq!(st.active_alert(), None);
}

#[test]
fn renders_empty_state_with_frame_tabs_hints_and_status() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let buf = render_to_buffer(&mut st, 80, 10);
    assert_plain_fg_and_no_bg(&buf);
    let text = buffer_to_text(&buf);
    assert!(text.contains("╭ Live · Sessions "));
    assert!(text.contains("Enter Reply · F2 Record · F9 Mic · Tab Next tab"));
    assert!(text.contains("Translate · Today $0.00"));
}

#[test]
fn renders_all_three_source_statuses_and_notice() {
    let mut st = TuiState::new(UtcOffset::UTC);

    st.apply_update(UiUpdate::Source(SourceStatus::Starting));
    let b1 = render_to_buffer(&mut st, 80, 10);
    assert!(buffer_to_text(&b1).contains("Connecting to Live Captions…"));

    st.apply_update(UiUpdate::Source(SourceStatus::Lost {
        reason: "closed".to_string(),
    }));
    let b2 = render_to_buffer(&mut st, 80, 10);
    assert!(buffer_to_text(&b2).contains("Live Captions disconnected. Reconnecting…"));

    // Framed 80x10 -> alert at last interior row y=7, x=2
    st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
        reason: "missing".to_string(),
    }));
    let b3 = render_to_buffer(&mut st, 80, 10);
    assert!(buffer_to_text(&b3).contains("Live Captions unavailable: missing"));
    assert_eq!(b3[(2, 7)].fg, Color::Red);

    st.apply_update(UiUpdate::Source(SourceStatus::Ready));
    st.apply_update(UiUpdate::Notice("Config file warning".to_string()));
    let b4 = render_to_buffer(&mut st, 80, 10);
    assert!(buffer_to_text(&b4).contains("Config file warning"));
    assert_eq!(b4[(2, 7)].fg, Color::Reset);
}

#[test]
fn renders_cleanly_across_widths_40_80_120_and_heights_10_30() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry(
            1,
            "First sentence for layout width testing across terminals.",
            Some("여러 터미널 폭에서 줄바꿈을 확인하기 위한 첫 번째 문장입니다."),
            EntryState::Done,
        ),
        mk_entry(
            2,
            "Second active sentence right at the bottom.",
            Some("화면 맨 아래에 강조되어 보이는 현재 문장입니다."),
            EntryState::Done,
        ),
    ]));
    st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));

    for width in [40u16, 80, 120] {
        for height in [10u16, 30] {
            let buf = render_to_buffer(&mut st, width, height);
            assert_plain_fg_and_no_bg(&buf);
            let text = buffer_to_text(&buf);
            assert!(
                text.contains("Today $0.05"),
                "cost missing at {width}x{height}:\n{text}"
            );
        }
    }

    // Narrow frameless fallback (< 40 cols) preserves cost and shrinks hints.
    let narrow = render_to_buffer(&mut st, 18, 10);
    assert!(buffer_to_text(&narrow).contains("Today $0.05"));

    st.apply_update(UiUpdate::Reply(ReplyState::Idle));
    let w24_idle = render_to_buffer(&mut st, 24, 10);
    let w24_text = buffer_to_text(&w24_idle);
    assert!(w24_text.contains("Today $0.05"));
    assert!(w24_text.contains("Enter · q"));
}

#[test]
fn renders_dark_and_light_theme_roles_without_dim_or_background() {
    let cases = [
        (
            Theme::Dark,
            Color::Rgb(0xff, 0xff, 0xff),
            Color::Rgb(0xc8, 0xc8, 0xc8),
            Color::Rgb(0x8c, 0x8c, 0x8c),
            Color::Rgb(0x55, 0x55, 0x55),
            Color::Rgb(0xf1, 0x4c, 0x4c),
        ),
        (
            Theme::Light,
            Color::Rgb(0x00, 0x00, 0x00),
            Color::Rgb(0x3c, 0x3c, 0x3c),
            Color::Rgb(0x70, 0x70, 0x70),
            Color::Rgb(0xc4, 0xc4, 0xc4),
            Color::Rgb(0xc6, 0x28, 0x28),
        ),
    ];

    for (theme, primary_fg, body_fg, muted_fg, rule_fg, danger_fg) in cases {
        let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.03,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.set_recording_badge(Some(RecordingBadge {
            name: "Meeting-1125".to_string(),
            elapsed_ms: 754_000,
            level_bars: [0.3, 0.7, 0.2],
            mic_level_bars: None,
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(1, "Past one.", Some("지난 문장."), EntryState::Done),
            mk_entry(2, "Current one.", Some("현재 문장."), EntryState::Done),
        ]));
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
        let _ = st.handle_key(
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            Instant::now(),
        );
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "missing".to_string(),
        }));

        let buf = render_to_buffer(&mut st, 80, 26);
        assert_no_dim_and_no_bg(&buf);

        let find_row = |needle: &str| -> (u16, u16) {
            for y in 0..buf.area.height {
                if let Some(x) = find_substr_x(&buf, y, needle) {
                    return (x, y);
                }
            }
            panic!(
                "missing {needle:?} in theme {theme:?}:\n{}",
                buffer_to_text(&buf)
            );
        };

        // Top frame border & tabs (U-1, U-2)
        assert_eq!(buf[(0, 0)].symbol(), "╭");
        assert_eq!(buf[(0, 0)].fg, rule_fg);
        let x_live_tab = find_substr_x(&buf, 0, "Live").expect("live tab");
        assert_eq!(buf[(x_live_tab, 0)].fg, primary_fg);
        assert!(buf[(x_live_tab, 0)].modifier.contains(Modifier::BOLD));
        let x_sess_tab = find_substr_x(&buf, 0, "Sessions").expect("sessions tab");
        assert_eq!(buf[(x_sess_tab, 0)].fg, muted_fg);

        // Current Korean = primary + BOLD, Past Done = body, English = muted
        let (x, y) = find_row("현재 문장.");
        assert_eq!(buf[(x, y)].fg, primary_fg);
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));

        let (x, y) = find_row("지난 문장.");
        assert_eq!(buf[(x, y)].fg, body_fg);
        assert!(!buf[(x, y)].modifier.contains(Modifier::BOLD));

        let (x, y) = find_row("Current one.");
        assert_eq!(buf[(x, y)].fg, muted_fg);

        // Reply divider = rule; Reply number = muted; Reply En = primary (no bold); Copied/Ko = muted
        let (x, y) = find_row("────");
        assert_eq!(buf[(x, y)].fg, rule_fg);

        let (x_num, y_rep) = find_row("1 Doing great, thanks!");
        assert_eq!(buf[(x_num, y_rep)].fg, muted_fg);
        let (x_en, _) = find_row("Doing great, thanks!");
        assert_eq!(buf[(x_en, y_rep)].fg, primary_fg);
        assert!(!buf[(x_en, y_rep)].modifier.contains(Modifier::BOLD));
        let (x_cop, _) = find_row("Copied");
        assert_eq!(buf[(x_cop, y_rep)].fg, muted_fg);
        let (x_rko, y_rko) = find_row("잘 지내, 고마워!");
        assert_eq!(buf[(x_rko, y_rko)].fg, muted_fg);

        // Error alert = danger
        let (x_err, y_err) = find_row("Live Captions unavailable");
        assert_eq!(buf[(x_err, y_err)].fg, danger_fg);

        // Bottom border hints (y = height - 2): keys = body, desc = muted
        let bottom_y = buf.area.height - 2;
        let x_enter = find_substr_x(&buf, bottom_y, "Enter").expect("Enter key");
        assert_eq!(buf[(x_enter, bottom_y)].fg, body_fg);
        let x_desc = find_substr_x(&buf, bottom_y, "Close").expect("desc");
        assert_eq!(buf[(x_desc, bottom_y)].fg, muted_fg);

        // Outer status bar (y = height - 1): ● = recording (= danger), mode = body, cost & name = muted
        let status_y = buf.area.height - 1;
        let x_dot = find_substr_x(&buf, status_y, "●").expect("recording dot");
        assert_eq!(buf[(x_dot, status_y)].fg, danger_fg);
        let x_name = find_substr_x(&buf, status_y, "Meeting-1125").expect("session name");
        assert_eq!(buf[(x_name, status_y)].fg, muted_fg);
        let x_mode = find_substr_x(&buf, status_y, "Translate").expect("mode");
        assert_eq!(buf[(x_mode, status_y)].fg, body_fg);
        let x_cost = find_substr_x(&buf, status_y, "Today $0.03").expect("cost");
        assert_eq!(buf[(x_cost, status_y)].fg, muted_fg);

        // Scrollbar thumb = rule at x = 78 inside frame
        let many: Vec<LogEntry> = (1..=15)
            .map(|i| {
                mk_entry(
                    i,
                    &format!("En {i}"),
                    Some(&format!("한 {i}")),
                    EntryState::Done,
                )
            })
            .collect();
        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        st.apply_update(UiUpdate::Source(SourceStatus::Ready));
        st.apply_update(UiUpdate::HistoryLoaded(many));
        let _ = render_to_buffer(&mut st, 80, 12);
        let _ = st.handle_key(
            KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
            Instant::now(),
        );
        let buf_sb = render_to_buffer(&mut st, 80, 12);
        assert_no_dim_and_no_bg(&buf_sb);
        let thumb_y = (1..=9u16)
            .find(|&row| buf_sb[(78, row)].symbol() == SCROLLBAR_THUMB_SYMBOL)
            .expect("scrollbar thumb visible");
        assert_eq!(buf_sb[(78, thumb_y)].fg, rule_fg);
    }
}

#[test]
fn frameless_narrow_layout_keeps_spacer_at_height_8_and_omits_at_height_7() {
    let many: Vec<LogEntry> = (1..=12)
        .map(|i| {
            mk_entry(
                i,
                &format!("Caption line {i:02}."),
                Some(&format!("자막 줄 {i:02}.")),
                EntryState::Done,
            )
        })
        .collect();

    // Height 8 (< 10 -> frameless R3b fallback) has blank spacer row at y=6 above footer@7.
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::HistoryLoaded(many.clone()));
    let buf8 = render_to_buffer(&mut st, 80, 8);
    assert_row_is_completely_blank(&buf8, 6);
    assert!(find_substr_x(&buf8, 7, "Today $0.00").is_some());
    assert_ne!(buf8[(0, 0)].symbol(), "╭");

    // Height 7 (< 8 -> frameless without spacer): last history line directly above footer@6.
    let mut st7 = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st7.apply_update(UiUpdate::HistoryLoaded(many));
    let buf7 = render_to_buffer(&mut st7, 80, 7);
    assert!(find_substr_x(&buf7, 5, "Caption line 12.").is_some());
    assert!(find_substr_x(&buf7, 6, "Today $0.00").is_some());
}

#[test]
fn s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic() {
    let sizes: [(u16, u16, bool); 5] = [
        (120, 40, true),
        (80, 24, true),
        (60, 16, true),
        (40, 10, true),
        (39, 9, false),
    ];

    for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
        let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.03,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.set_display_mode(DisplayMode::Transcribe);
        st.set_recording_badge(Some(RecordingBadge {
            name: "Meeting-1125".to_string(),
            elapsed_ms: 754_000,
            level_bars: [0.3, 0.6, 0.2],
            mic_level_bars: None,
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(
                1,
                "VeryLongUnbrokenToken1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                Some("아주긴한글문장이틀안쪽여백을침범하지않고접히는지확인합니다"),
                EntryState::Done,
            ),
            mk_entry(2, "Latest line.", Some("최신 문장."), EntryState::Done),
        ]));

        for (w, h, expect_framed) in sizes {
            let buf = render_to_buffer(&mut st, w, h);
            assert_no_background_colors(&buf);
            if matches!(theme, Theme::Dark | Theme::Light) {
                assert_no_dim_and_no_bg(&buf);
            }

            let text = buffer_to_text(&buf);
            if expect_framed {
                assert_eq!(buf[(0, 0)].symbol(), "╭", "expected frame at {w}x{h}");
                assert_eq!(buf[(w - 1, 0)].symbol(), "╮");
                assert_eq!(buf[(0, h - 2)].symbol(), "╰");
                assert_eq!(buf[(w - 1, h - 2)].symbol(), "╯");
                // Outer status bar left/right 1-cell padding and content
                assert_eq!(buf[(0, h - 1)].symbol(), " ");
                assert_eq!(buf[(w - 1, h - 1)].symbol(), " ");
                assert!(text.contains("Live"));
                assert!(text.contains("Sessions"));
                assert!(!text.contains("Playback"), "player closed -> tab hidden");
                assert!(text.contains("● 00:12:34"));
                assert!(text.contains("Transcribe"));
            } else {
                // 39x9 narrow fallback: NO frame, NO tabs, falls back to R3b layout.
                assert_ne!(buf[(0, 0)].symbol(), "╭", "39x9 must not draw frame");
                assert!(!text.contains("Live · Sessions"));
                assert!(text.contains("Today $0.03"));
                // 39x9 still has blank row above footer (height 9 >= 8)
                assert_row_is_completely_blank(&buf, h - 2);
            }
        }

        // Extreme narrow widths 0..=4 never panic.
        for w in 0..=4u16 {
            let _ = render_to_buffer(&mut st, w, 6);
        }
    }
}

#[test]
fn s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.03,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    st.set_display_mode(DisplayMode::RecordOnly);
    st.set_recording_badge(Some(RecordingBadge {
        name: "VeryLongSessionName-20261125-WeeklyMeeting".to_string(),
        elapsed_ms: 754_000,
        level_bars: [0.3, 0.7, 0.2],
        mic_level_bars: None,
    }));

    // Player closed -> Live · Sessions on left, Settings on right.
    let buf_closed = render_to_buffer(&mut st, 80, 12);
    let top_closed = buffer_to_text(&buf_closed)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(top_closed.contains("Live · Sessions "));
    assert!(!top_closed.contains("Live · Sessions · Settings"));
    assert!(top_closed.contains(" Settings ─╮"));
    assert!(!top_closed.contains("Playback"));

    // Player open -> Playback tab shown, switching to Sessions highlights Sessions tab.
    st.set_player_open(true);
    st.set_active_tab(ActiveTab::Sessions);
    let buf_open = render_to_buffer(&mut st, 80, 12);
    let top_open = buffer_to_text(&buf_open)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(top_open.contains("Live · Sessions · Playback "));
    assert!(!top_open.contains("Playback · Settings"));
    assert!(top_open.contains(" Settings ─╮"));
    let x_sess = find_substr_x(&buf_open, 0, "Sessions").expect("sessions tab");
    assert!(buf_open[(x_sess, 0)].modifier.contains(Modifier::BOLD));

    // Status bar at wide 80 keeps name, level, mode, cost.
    let s80 = buffer_to_text(&buf_open)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(s80.contains("● 00:12:34"));
    assert!(s80.contains("▃▆▂"));
    assert!(s80.contains("VeryLongSessionName"));
    assert!(s80.contains("Record only · Today $0.03"));

    // Status bar at 44 cols (avail 42): core(10)+level(4)+1+mode_cost(25)=40 <= 42 -> drops/trims long name first,
    // keeps level, mode, cost, and recording core!
    let buf44 = render_to_buffer(&mut st, 44, 10);
    let s44 = buffer_to_text(&buf44)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(s44.contains("● 00:12:34"));
    assert!(s44.contains("▃▆▂"));
    assert!(s44.contains("Record only · Today $0.03"));
    assert!(!s44.contains("WeeklyMeeting"));

    // Status bar at 40 cols (avail 38): core(10)+1+mode_cost(25)=36 <= 38 -> drops level, keeps core + mode + cost.
    let buf40 = render_to_buffer(&mut st, 40, 10);
    let s40 = buffer_to_text(&buf40)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(s40.contains("● 00:12:34"));
    assert!(!s40.contains("▃▆▂"));
    assert!(s40.contains("Record only · Today $0.03"));

    // Idle (not recording): left side of status bar is blank, right side shows mode · cost.
    st.set_recording_badge(None);
    let buf_idle = render_to_buffer(&mut st, 60, 12);
    let s_idle = buffer_to_text(&buf_idle)
        .lines()
        .last()
        .unwrap_or("")
        .to_string();
    assert!(!s_idle.contains('●'));
    assert!(s_idle.contains("Record only · Today $0.03"));
}

#[test]
fn r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present() {
    let entries = vec![
        mk_entry(1, "First line.", Some("첫째 줄."), EntryState::Done),
        mk_entry(2, "Last line.", Some("마지막 줄."), EntryState::Done),
    ];

    // 1. Framed layout (80x14, content_h=11, timeline at y=11, Say takes y=7..=10):
    //    Translation is y=1..=6, so alert sits at y=6, blank spacer at y=5, last line at y=4.
    let mut framed = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    framed.apply_update(UiUpdate::HistoryLoaded(entries.clone()));
    framed.apply_update(UiUpdate::Notice("Alert text".to_string()));
    let buf_framed = render_to_buffer(&mut framed, 80, 14);
    assert!(find_substr_x(&buf_framed, 6, "Alert text").is_some());
    // Interior of row 5 (`x = 1..79`) must be completely blank (between vertical borders │).
    for x in 1..79u16 {
        assert_eq!(
            buf_framed[(x, 5)].symbol(),
            " ",
            "expected blank spacer above alert at framed y=5, x={x}:\n{}",
            buffer_to_text(&buf_framed)
        );
    }
    assert!(find_substr_x(&buf_framed, 4, "Last line.").is_some());

    // Without alert in framed layout: last line sits directly on bottom Translation row y=6.
    framed.apply_update(UiUpdate::Notice(String::new()));
    let buf_no_alert = render_to_buffer(&mut framed, 80, 14);
    assert!(find_substr_x(&buf_no_alert, 6, "Last line.").is_some());

    // 2. Narrow frameless layout (38x9): footer at y=8, R3b spacer at y=7, alert at y=6,
    //    R4-3 blank spacer at y=5, last line at y=4.
    let mut narrow = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    narrow.apply_update(UiUpdate::HistoryLoaded(entries));
    narrow.apply_update(UiUpdate::Notice("Narrow alert".to_string()));
    let buf_narrow = render_to_buffer(&mut narrow, 38, 9);
    assert!(find_substr_x(&buf_narrow, 6, "Narrow alert").is_some());
    assert_row_is_completely_blank(&buf_narrow, 5);
    assert!(find_substr_x(&buf_narrow, 4, "Last line.").is_some());
}

#[test]
fn mu2_mu3_status_bar_mic_states_dual_levels_and_shrink_priority() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.03,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));

    let status_row = |s: &mut TuiState, w: u16| -> (Buffer, String) {
        let buf = render_to_buffer(s, w, 12);
        let row = buffer_to_text(&buf)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        (buf, row)
    };

    // 1. MicMode::Off -> omitted completely on right.
    st.set_mic_state(MicMode::Off, MicCaptionsState::Off);
    let (_, r_off) = status_row(&mut st, 80);
    assert!(r_off.contains("Translate · Today $0.03"), "got: {r_off}");
    assert!(!r_off.contains("Mic"), "got: {r_off}");

    // 2. MicMode::Record -> "Mic record" (body).
    st.set_mic_state(MicMode::Record, MicCaptionsState::Off);
    let (b_rec, r_rec) = status_row(&mut st, 80);
    assert!(
        r_rec.contains("Translate · Mic record · Today $0.03"),
        "got: {r_rec}"
    );
    let x_mic = find_substr_x(&b_rec, 11, "Mic record").expect("mic record");
    assert_eq!(b_rec[(x_mic, 11)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));

    // 3. MicMode::Transcribe Pending -> "Mic transcribe…" (muted).
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::Pending);
    let (b_pend, r_pend) = status_row(&mut st, 80);
    assert!(r_pend.contains("Mic transcribe…"), "got: {r_pend}");
    let x_pend = find_substr_x(&b_pend, 11, "Mic transcribe…").expect("mic pending");
    assert_eq!(b_pend[(x_pend, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

    // 4. MicMode::Transcribe Failed -> "Mic transcribe failed" (danger).
    st.set_mic_state(
        MicMode::Transcribe,
        MicCaptionsState::Failed("failed".to_string()),
    );
    let (b_fail, r_fail) = status_row(&mut st, 80);
    assert!(r_fail.contains("Mic transcribe failed"), "got: {r_fail}");
    let x_fail = find_substr_x(&b_fail, 11, "Mic transcribe failed").expect("mic fail");
    assert_eq!(b_fail[(x_fail, 11)].fg, Color::Rgb(0xf1, 0x4c, 0x4c));

    // 5. RecordOnly + Transcribe -> "Mic transcribe" (muted).
    st.set_display_mode(DisplayMode::RecordOnly);
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::Off);
    let (b_ro, r_ro) = status_row(&mut st, 80);
    assert!(
        r_ro.contains("Record only · Mic transcribe · Today $0.03"),
        "got: {r_ro}"
    );
    let x_ro = find_substr_x(&b_ro, 11, "Mic transcribe").expect("mic ro");
    assert_eq!(b_ro[(x_ro, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

    // MicMode::Room follows the same states; without captions it only records.
    st.set_mic_state(MicMode::Room, MicCaptionsState::On);
    assert!(status_row(&mut st, 80).1.contains("· Mic record ·"));
    st.set_display_mode(DisplayMode::Translate);
    for (captions, label, rgb) in [
        (MicCaptionsState::On, "Mic room ", (0xc8, 0xc8, 0xc8)),
        (MicCaptionsState::Off, "Mic room ", (0x8c, 0x8c, 0x8c)),
        (MicCaptionsState::Pending, "Mic room…", (0x8c, 0x8c, 0x8c)),
        (
            MicCaptionsState::Failed("failed".to_string()),
            "Mic room failed",
            (0xf1, 0x4c, 0x4c),
        ),
    ] {
        st.set_mic_state(MicMode::Room, captions);
        let (buf, row) = status_row(&mut st, 80);
        let x = find_substr_x(&buf, 11, label).unwrap_or_else(|| panic!("{label}: {row}"));
        assert_eq!(buf[(x, 11)].fg, Color::Rgb(rgb.0, rgb.1, rgb.2), "{row}");
    }

    // 6. Dual-track recording status bar & shrink priority:
    //    name -> mic level -> system level -> cost -> mic label; core & mode always stay.
    st.set_display_mode(DisplayMode::Translate);
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
    st.set_recording_badge(Some(RecordingBadge {
        name: "Meeting-1125".to_string(),
        elapsed_ms: 754_000,
        level_bars: [0.3, 0.7, 0.2],
        mic_level_bars: Some([0.2, 0.0, 0.0]),
    }));

    // Wide 90 (avail 88): core(10)+dual(16)+name(14)+1+right_full(40)=81 <= 88 -> everything fits.
    let (b_wide, r_wide) = status_row(&mut st, 90);
    assert!(
        r_wide.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁  Meeting-1125"),
        "got: {r_wide}"
    );
    assert!(
        r_wide.contains("Translate · Mic transcribe · Today $0.03"),
        "got: {r_wide}"
    );
    let x_lbl = find_substr_x(&b_wide, 11, "Them").expect("Them label");
    assert_eq!(b_wide[(x_lbl, 11)].fg, Color::Rgb(0x8c, 0x8c, 0x8c));

    // Width 70 (avail 68): dual(26)+1+right_full(40)=67 <= 68 -> name dropped, dual meter + full right kept.
    let (_, r_70) = status_row(&mut st, 70);
    assert!(r_70.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁"), "got: {r_70}");
    assert!(!r_70.contains("Meeting-1125"), "got: {r_70}");
    assert!(
        r_70.contains("Translate · Mic transcribe · Today $0.03"),
        "got: {r_70}"
    );

    // Width 58 (avail 56): dual(67 > 56), single(14+1+40=55 <= 56) -> mic level dropped, system level + full right kept.
    let (_, r_58) = status_row(&mut st, 58);
    assert!(r_58.contains("● 00:12:34 ▃▆▂"), "got: {r_58}");
    assert!(!r_58.contains("Me ▂▁▁"), "got: {r_58}");
    assert!(
        r_58.contains("Translate · Mic transcribe · Today $0.03"),
        "got: {r_58}"
    );

    // Width 54 (avail 52): single(55 > 52), core(10+1+40=51 <= 52) -> both levels dropped, core + full right kept.
    let (_, r_54) = status_row(&mut st, 54);
    assert!(r_54.contains("● 00:12:34"), "got: {r_54}");
    assert!(!r_54.contains("▃▆▂"), "got: {r_54}");
    assert!(
        r_54.contains("Translate · Mic transcribe · Today $0.03"),
        "got: {r_54}"
    );

    // Width 44 (avail 42): core+full(51 > 42), core+mode_mic(10+1+26=37 <= 42) -> cost dropped, mic label kept!
    let (_, r_44) = status_row(&mut st, 44);
    assert!(r_44.contains("● 00:12:34"), "got: {r_44}");
    assert!(r_44.contains("Translate · Mic transcribe"), "got: {r_44}");
    assert!(!r_44.contains("$0.03"), "got: {r_44}");
}

#[test]
fn lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow() {
    use rtt_core::Lang;
    use rtt_session_core::SessionUpdate;

    let status_row = |st: &mut TuiState, w: u16| -> (Buffer, String) {
        let buf = render_to_buffer(st, w, 12);
        let row = buffer_to_text(&buf)
            .lines()
            .last()
            .unwrap_or("")
            .to_string();
        (buf, row)
    };
    let installed = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
    let body_fg = Color::Rgb(0xc8, 0xc8, 0xc8);
    let muted_fg = Color::Rgb(0x8c, 0x8c, 0x8c);
    let danger_fg = Color::Rgb(0xf1, 0x4c, 0x4c);

    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.03,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));

    // 1. Translate: "Translate English→Korean" (body)
    st.set_display_mode(DisplayMode::Translate);
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: installed.clone(),
        target: Lang::Ko,
    }));
    let (b_tr, r_tr) = status_row(&mut st, 80);
    assert!(
        r_tr.contains("Translate English→Korean · Today $0.03"),
        "got: {r_tr}"
    );
    let x_tr = find_substr_x(&b_tr, 11, "Translate English→Korean").expect("translate lang");
    assert_eq!(b_tr[(x_tr, 11)].fg, body_fg);

    // 2. Transcribe: "Transcribe English" (body)
    st.set_display_mode(DisplayMode::Transcribe);
    let (_, r_ts) = status_row(&mut st, 80);
    assert!(
        r_ts.contains("Transcribe English · Today $0.03"),
        "got: {r_ts}"
    );
    assert!(!r_ts.contains('→'), "got: {r_ts}");

    // 3. RecordOnly: "Record only" (no language part)
    st.set_display_mode(DisplayMode::RecordOnly);
    let (_, r_ro) = status_row(&mut st, 80);
    assert!(r_ro.contains("Record only · Today $0.03"), "got: {r_ro}");
    assert!(!r_ro.contains("English"), "got: {r_ro}");

    // 4. Same language in Translate: "Translate Korean→Korean" (muted) + one-shot notice
    st.set_display_mode(DisplayMode::Translate);
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
        installed: installed.clone(),
        target: Lang::Ko,
    }));
    let (b_same, r_same) = status_row(&mut st, 80);
    assert!(
        r_same.contains("Translate Korean→Korean · Today $0.03"),
        "got: {r_same}"
    );
    let x_same = find_substr_x(&b_same, 11, "Translate Korean→Korean").expect("same lang");
    assert_eq!(b_same[(x_same, 11)].fg, muted_fg);
    assert!(buffer_to_text(&b_same)
        .contains("Caption language and target language are the same, so nothing is translated"));

    // 5. Applying: "<to>…" (muted)
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        },
        installed: installed.clone(),
        target: Lang::En,
    }));
    let (b_app, r_app) = status_row(&mut st, 80);
    assert!(
        r_app.contains("Translate Korean…→English · Today $0.03"),
        "got: {r_app}"
    );
    let x_app = find_substr_x(&b_app, 11, "Korean…").expect("applying");
    assert_eq!(b_app[(x_app, 11)].fg, muted_fg);

    // 6. NeedsRestart: "<to> (restart)" (muted) + notice alert (LF-U2)
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::KoKr,
        },
        installed: installed.clone(),
        target: Lang::En,
    }));
    let (b_nr, r_nr) = status_row(&mut st, 80);
    assert!(
        r_nr.contains("Translate Korean (restart)→English · Today $0.03"),
        "got: {r_nr}"
    );
    let x_nr = find_substr_x(&b_nr, 11, "Korean (restart)").expect("needs restart");
    assert_eq!(b_nr[(x_nr, 11)].fg, muted_fg);
    assert!(buffer_to_text(&b_nr).contains("Restart Live Captions to switch to Korean"));

    // 7. Failed: "<to> (failed)" (danger) + RED danger alert (LF-U2)
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Failed {
            to: CaptionLocale::KoKr,
            reason: "timeout".to_string(),
        },
        installed: installed.clone(),
        target: Lang::En,
    }));
    let (b_fl, r_fl) = status_row(&mut st, 80);
    assert!(
        r_fl.contains("Translate Korean (failed)→English · Today $0.03"),
        "got: {r_fl}"
    );
    let x_fl = find_substr_x(&b_fl, 11, "Korean (failed)").expect("failed status");
    assert_eq!(b_fl[(x_fl, 11)].fg, danger_fg);
    let (x_err, y_err) = (0..b_fl.area.height)
        .find_map(|y| {
            find_substr_x(&b_fl, y, "Could not switch to Korean: timeout").map(|x| (x, y))
        })
        .expect("failed red alert");
    assert_eq!(b_fl[(x_err, y_err)].fg, danger_fg);

    // 8. Unknown: language part omitted
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Unknown,
        installed: installed.clone(),
        target: Lang::Ko,
    }));
    let (_, r_unk) = status_row(&mut st, 80);
    assert!(r_unk.contains("Translate · Today $0.03"), "got: {r_unk}");
    assert!(!r_unk.contains('→'), "got: {r_unk}");

    // 9. Narrow width drops language part FIRST while keeping mode, mic, cost, and recording.
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed,
        target: Lang::Ko,
    }));
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
    // Idle at width 44 (avail 42): "Translate English→Korean · Mic transcribe · Today $0.03" = 55 > 42,
    // dropping language gives "Translate · Mic transcribe · Today $0.03" = 40 <= 42 -> mic and cost stay!
    let (_, r_narrow_idle) = status_row(&mut st, 44);
    assert!(
        r_narrow_idle.contains("Translate · Mic transcribe · Today $0.03"),
        "narrow idle must drop language first while keeping mode/mic/cost, got: {r_narrow_idle}"
    );
    assert!(
        !r_narrow_idle.contains("English→Korean"),
        "got: {r_narrow_idle}"
    );

    // Recording at width 56 (avail 54) with session name: language drops before name/level/cost.
    st.set_mic_state(MicMode::Off, MicCaptionsState::Off);
    st.set_recording_badge(Some(RecordingBadge {
        name: "Meeting-1125".to_string(),
        elapsed_ms: 754_000,
        level_bars: [0.3, 0.7, 0.2],
        mic_level_bars: None,
    }));
    let (_, r_narrow_rec) = status_row(&mut st, 56);
    assert!(
        r_narrow_rec.contains("● 00:12:34 ▃▆▂  Meeting-1125"),
        "got: {r_narrow_rec}"
    );
    assert!(
        r_narrow_rec.contains("Translate · Today $0.03"),
        "got: {r_narrow_rec}"
    );
    assert!(
        !r_narrow_rec.contains("English→Korean"),
        "got: {r_narrow_rec}"
    );
}

/// Cross-context keymap invariant tests (`screens-plan` 5.3 & `split-plan` 4.1 I-1, I-2, I-3).
mod keymap_invariants {
    use super::*;
    use crate::explorer::AudioFileExplorer;
    use crate::keymap::{HintItem, KeyMatch, ModMatch};
    use crate::onboarding::OnboardingState;
    use crate::screens::sessions::RenameInput;
    use crate::screens::settings::{
        DestinationPickerState, KeyInputState, ModelPickerState, ReviewDbPickerState,
        ReviewMenuState,
    };
    use rtt_core::{
        ModelPurpose, NotesExport, Provider, RangeSummaryState, RangeSummaryView, Timestamp,
    };
    use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
    use rtt_session_core::SettingsUpdate;

    const ALL_CONTEXTS: [KeyContext; 28] = [
        KeyContext::Global,
        KeyContext::LiveIdle,
        KeyContext::LiveRecordOnly,
        KeyContext::LiveReplyOpen,
        KeyContext::LiveReplyGenerating,
        KeyContext::LiveSay,
        KeyContext::LiveMemo,
        KeyContext::LiveCoachPanel,
        KeyContext::LangPanel,
        KeyContext::LiveSave,
        KeyContext::RangeSummary,
        KeyContext::RangeSummaryFailed,
        KeyContext::Sessions,
        KeyContext::SessionsRename,
        KeyContext::Explorer,
        KeyContext::Player,
        KeyContext::SettingsOverview,
        KeyContext::SettingsKeyInput,
        KeyContext::SettingsModelPicker,
        KeyContext::SettingsDestinationPicker,
        KeyContext::SettingsReviewMenu,
        KeyContext::SettingsReviewDbPicker,
        KeyContext::SettingsDropdown,
        KeyContext::OnboardingCaptionsMissing,
        KeyContext::OnboardingCaptionsConsent,
        KeyContext::OnboardingCaptionsClosed,
        KeyContext::OnboardingKey,
        KeyContext::OnboardingModel,
    ];

    const LIVE_FRAMELESS_CONTEXTS: [KeyContext; 7] = [
        KeyContext::LiveIdle,
        KeyContext::LiveRecordOnly,
        KeyContext::LiveReplyOpen,
        KeyContext::LiveReplyGenerating,
        KeyContext::LiveCoachPanel,
        KeyContext::LangPanel,
        KeyContext::LiveSave,
    ];

    /// Compile-time exhaustiveness guard ensuring every [`KeyContext`] variant is listed in
    /// [`ALL_CONTEXTS`].
    fn assert_context_listed(ctx: KeyContext) {
        let listed = match ctx {
            KeyContext::Global
            | KeyContext::LiveIdle
            | KeyContext::LiveRecordOnly
            | KeyContext::LiveReplyOpen
            | KeyContext::LiveReplyGenerating
            | KeyContext::LiveSay
            | KeyContext::LiveMemo
            | KeyContext::LiveCoachPanel
            | KeyContext::LangPanel
            | KeyContext::LiveSave
            | KeyContext::RangeSummary
            | KeyContext::RangeSummaryFailed
            | KeyContext::Sessions
            | KeyContext::SessionsRename
            | KeyContext::Explorer
            | KeyContext::Player
            | KeyContext::SettingsOverview
            | KeyContext::SettingsKeyInput
            | KeyContext::SettingsModelPicker
            | KeyContext::SettingsDestinationPicker
            | KeyContext::SettingsReviewMenu
            | KeyContext::SettingsReviewDbPicker
            | KeyContext::SettingsDropdown
            | KeyContext::OnboardingCaptionsMissing
            | KeyContext::OnboardingCaptionsConsent
            | KeyContext::OnboardingCaptionsClosed
            | KeyContext::OnboardingKey
            | KeyContext::OnboardingModel => ALL_CONTEXTS.contains(&ctx),
        };
        assert!(listed, "{ctx:?} missing from ALL_CONTEXTS");
    }

    fn is_onboarding_context(ctx: KeyContext) -> bool {
        matches!(
            ctx,
            KeyContext::OnboardingCaptionsMissing
                | KeyContext::OnboardingCaptionsConsent
                | KeyContext::OnboardingCaptionsClosed
                | KeyContext::OnboardingKey
                | KeyContext::OnboardingModel
        )
    }

    /// Constructs an [`OnboardingState`] whose `active_key_context()` equals `Some(ctx)`.
    fn onboarding_state_for_context(ctx: KeyContext) -> OnboardingState {
        let t0 = Instant::now();
        let st = match ctx {
            KeyContext::OnboardingCaptionsMissing => {
                OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0)
            }
            KeyContext::OnboardingCaptionsConsent => OnboardingState::new(
                LiveCaptionsAvailability::NeedsConsent,
                false,
                Theme::Plain,
                t0,
            ),
            KeyContext::OnboardingCaptionsClosed => {
                let mut ob = OnboardingState::new(
                    LiveCaptionsAvailability::NeedsConsent,
                    false,
                    Theme::Plain,
                    t0,
                );
                let _ = ob.on_consent_progress(ConsentProgress::Closed, t0);
                ob
            }
            KeyContext::OnboardingKey => {
                OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0)
            }
            KeyContext::OnboardingModel => {
                let mut ob =
                    OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
                let _ = ob.apply_settings_update(
                    &SettingsUpdate::Models {
                        provider: Provider::OpenAi,
                        last4: "1234".to_string(),
                        pending: true,
                        chat: Vec::new(),
                        speech: Vec::new(),
                    },
                    t0,
                );
                ob
            }
            other => panic!("not an onboarding context: {other:?}"),
        };
        assert_eq!(
            st.active_key_context(),
            Some(ctx),
            "onboarding_state_for_context({ctx:?}) must resolve to Some({ctx:?})"
        );
        st
    }

    fn key_event_from_hit_target(target: HitTarget) -> KeyEvent {
        match target {
            HitTarget::Key(code) => KeyEvent::new(code, KeyModifiers::NONE),
            HitTarget::KeyWith(code, mods) => KeyEvent::new(code, mods),
            other => panic!("binding click_target must be Key or KeyWith, got {other:?}"),
        }
    }

    fn sample_key_event(km: KeyMatch) -> KeyEvent {
        let mods = match km.mods {
            ModMatch::NoCtrlAlt | ModMatch::NoCtrlAltNoShift | ModMatch::Any => KeyModifiers::NONE,
            ModMatch::ShiftNoCtrlAlt => KeyModifiers::SHIFT,
            ModMatch::CtrlNoAlt => KeyModifiers::CONTROL,
        };
        KeyEvent::new(km.code, mods)
    }

    /// Constructs a `TuiState` whose `active_key_context()` equals `ctx`.
    fn state_for_context(ctx: KeyContext) -> TuiState {
        let mut st = TuiState::new(UtcOffset::UTC);
        match ctx {
            KeyContext::Global => panic!("Global is not a standalone screen state"),
            KeyContext::LiveIdle => {}
            KeyContext::LiveRecordOnly => {
                st.set_display_mode(DisplayMode::RecordOnly);
            }
            KeyContext::LiveReplyOpen => {
                st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
            }
            KeyContext::LiveReplyGenerating => {
                st.apply_update(UiUpdate::Reply(ReplyState::Generating {
                    text: String::new(),
                }));
            }
            KeyContext::LiveSay => {
                st.set_say_pane_enabled(true);
                assert!(st.set_live_focus(LiveFocus::Say));
            }
            KeyContext::LiveMemo => {
                assert!(st.open_memo_input());
            }
            KeyContext::LiveCoachPanel => {
                st.open_coach(Instant::now());
            }
            KeyContext::LangPanel => {
                st.live.lang_panel = Some(LangPanelState {
                    selected_row: LangPanelRow::Caption,
                    selected_caption: Some(CaptionLocale::EnUs),
                    original_caption: Some(CaptionLocale::EnUs),
                    selected_target: Lang::Ko,
                    original_target: Lang::Ko,
                });
            }
            KeyContext::LiveSave => {
                st.live.save_panel = Some(crate::screens::live::save::SavePanelState::new());
            }
            KeyContext::Sessions => {
                st.set_active_tab(ActiveTab::Sessions);
            }
            KeyContext::SessionsRename => {
                st.set_active_tab(ActiveTab::Sessions);
                st.sessions.rename_input = Some(RenameInput {
                    id: SessionId("sess-1".to_string()),
                    buffer: "Meeting".to_string(),
                });
            }
            KeyContext::Explorer => {
                st.set_active_tab(ActiveTab::Sessions);
                st.sessions.explorer = Some(AudioFileExplorer::open(
                    Some(&std::env::temp_dir()),
                    &["wav"],
                ));
            }
            KeyContext::Player => {
                st.set_player_open(true);
                st.set_active_tab(ActiveTab::Player);
            }
            KeyContext::SettingsOverview => {
                st.open_settings();
            }
            KeyContext::SettingsKeyInput => {
                st.open_settings();
                st.settings.sub_view = SettingsSubView::KeyInput(KeyInputState::new());
            }
            KeyContext::SettingsModelPicker => {
                st.open_settings();
                st.settings.sub_view = SettingsSubView::ModelPicker(ModelPickerState::new(
                    ModelPurpose::Translate,
                    false,
                    vec![],
                    0,
                    None,
                ));
            }
            KeyContext::SettingsDestinationPicker => {
                st.open_settings();
                st.settings.sub_view = SettingsSubView::DestinationPicker(
                    DestinationPickerState::new(vec![], vec![], &NotesExport::Off),
                );
            }
            KeyContext::SettingsReviewMenu => {
                st.open_settings();
                st.settings.sub_view =
                    SettingsSubView::ReviewMenu(ReviewMenuState::for_export(&NotesExport::Off));
            }
            KeyContext::SettingsReviewDbPicker => {
                st.open_settings();
                st.settings.sub_view = SettingsSubView::ReviewDbPicker(ReviewDbPickerState::new(
                    vec![],
                    vec![],
                    None,
                    false,
                ));
            }
            KeyContext::SettingsDropdown => {
                st.open_settings();
                st.settings.sub_view = SettingsSubView::Dropdown(
                    crate::screens::settings::SettingsDropdownState::target_lang(Lang::Ko),
                );
            }
            KeyContext::RangeSummary => {
                st.range_summary = Some(RangeSummaryView {
                    from: Timestamp::from_millis(1_764_424_920_000),
                    to: Timestamp::from_millis(1_764_426_900_000),
                    title: "Range 14:02\u{2013}14:35".to_string(),
                    state: RangeSummaryState::Done {
                        text: "## Summary\n- Ready".to_string(),
                        at: Timestamp::from_millis(1_764_426_960_000),
                    },
                });
                st.range_summary_ui.open = true;
            }
            KeyContext::RangeSummaryFailed => {
                st.range_summary = Some(RangeSummaryView {
                    from: Timestamp::from_millis(1_764_424_920_000),
                    to: Timestamp::from_millis(1_764_426_900_000),
                    title: "Range 14:02\u{2013}14:35".to_string(),
                    state: RangeSummaryState::Failed(
                        "No saved captions in this range.".to_string(),
                    ),
                });
                st.range_summary_ui.open = true;
            }
            KeyContext::OnboardingCaptionsMissing
            | KeyContext::OnboardingCaptionsConsent
            | KeyContext::OnboardingCaptionsClosed
            | KeyContext::OnboardingKey
            | KeyContext::OnboardingModel => {
                panic!("onboarding context {ctx:?} uses OnboardingState, not TuiState")
            }
        }
        assert_eq!(
            st.active_key_context(),
            ctx,
            "state_for_context({ctx:?}) must resolve to {ctx:?}"
        );
        st
    }

    fn dispatch_lookup_with<'a>(
        km: &'a crate::key_config::RuntimeKeymap,
        state: &TuiState,
        key: &KeyEvent,
    ) -> Option<&'a keymap::Binding> {
        let active = state.active_key_context();
        if active.inherits_global() {
            km.lookup(KeyContext::Global, key)
                .or_else(|| km.lookup(active, key))
        } else {
            km.lookup(active, key)
        }
    }

    fn sample_custom_keymap() -> crate::key_config::RuntimeKeymap {
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("summary".to_string(), "F12".to_string());
        overrides.insert("notes".to_string(), "j".to_string());
        overrides.insert("clear".to_string(), "Ctrl+K".to_string());
        let res = crate::key_config::RuntimeKeymap::from_overrides(&overrides);
        assert!(
            res.notices.is_empty(),
            "sample custom keymap must have zero notices, got {:?}",
            res.notices
        );
        res.keymap
    }

    fn assert_i1_for_keymap(label: &str, km: &crate::key_config::RuntimeKeymap) {
        for ctx in ALL_CONTEXTS {
            assert_context_listed(ctx);
            for inner_w in [40usize, 120usize] {
                for candidate in keymap::hint_candidates(ctx, inner_w) {
                    for item in *candidate {
                        if let HintItem::Full(id)
                        | HintItem::WithLabel(id, _)
                        | HintItem::KeyOnly(id) = *item
                        {
                            assert!(
                                km.find_binding(ctx, id).is_some(),
                                "I-1 violation ({label}): {ctx:?} (width {inner_w}) hint item references missing binding {id:?}"
                            );
                        }
                    }
                }
            }
        }

        for ctx in LIVE_FRAMELESS_CONTEXTS {
            for candidate in keymap::frameless_hint_candidates(ctx) {
                for item in *candidate {
                    if let HintItem::Full(id) | HintItem::WithLabel(id, _) | HintItem::KeyOnly(id) =
                        *item
                    {
                        assert!(
                            km.find_binding(ctx, id).is_some(),
                            "I-1 violation ({label}): frameless {ctx:?} hint item references missing binding {id:?}"
                        );
                    }
                }
            }
        }
    }

    fn assert_i2_for_keymap(label: &str, km: &crate::key_config::RuntimeKeymap) {
        for ctx in ALL_CONTEXTS {
            let table = km.bindings(ctx);
            for (i, a) in table.iter().enumerate() {
                for b in &table[i + 1..] {
                    assert_ne!(
                        a.id, b.id,
                        "I-2 violation ({label}): duplicate BindingId {:?} in {ctx:?}",
                        a.id
                    );
                    for km_a in a.keys {
                        for km_b in b.keys {
                            assert_ne!(
                                km_a, km_b,
                                "I-2 violation ({label}): duplicate KeyMatch {km_a:?} in {ctx:?} between {:?} and {:?}",
                                a.id, b.id
                            );
                            let ev_a = sample_key_event(*km_a);
                            assert!(
                                !km_b.matches(&ev_a),
                                "I-2 violation ({label}): KeyMatch {km_a:?} ({:?}) shadowed/overlapped by {km_b:?} ({:?}) in {ctx:?}",
                                a.id, b.id
                            );
                            let ev_b = sample_key_event(*km_b);
                            assert!(
                                !km_a.matches(&ev_b),
                                "I-2 violation ({label}): KeyMatch {km_b:?} ({:?}) shadowed/overlapped by {km_a:?} ({:?}) in {ctx:?}",
                                b.id, a.id
                            );
                        }
                    }
                }
            }

            // Contexts that inherit Global must not collide with Global bindings.
            if ctx.inherits_global() {
                let global = km.bindings(KeyContext::Global);
                for b in table {
                    for k in b.keys {
                        let ev = sample_key_event(*k);
                        assert!(
                            km.lookup(KeyContext::Global, &ev).is_none(),
                            "I-2 violation ({label}): {ctx:?} binding {:?} ({k:?}) collides with Global binding {:?}",
                            b.id,
                            global
                                .iter()
                                .find(|g| g.keys.iter().any(|gkm| gkm.matches(&ev)))
                                .map(|g| g.id)
                        );
                    }
                }
            }
        }
    }

    fn assert_i3_for_keymap(label: &str, km: &crate::key_config::RuntimeKeymap) {
        for ctx in ALL_CONTEXTS {
            if ctx == KeyContext::Global {
                continue;
            }
            if is_onboarding_context(ctx) {
                let onboarding = onboarding_state_for_context(ctx);
                let active = onboarding
                    .active_key_context()
                    .expect("active onboarding context");
                for candidates in [
                    keymap::hint_candidates(ctx, 40),
                    keymap::hint_candidates(ctx, 120),
                ] {
                    for candidate in candidates {
                        for item in *candidate {
                            let (HintItem::Full(id)
                            | HintItem::WithLabel(id, _)
                            | HintItem::KeyOnly(id)) = *item
                            else {
                                continue;
                            };
                            let binding = km
                                .find_binding(ctx, id)
                                .unwrap_or_else(|| panic!("missing binding {id:?} in {ctx:?}"));
                            if !binding.clickable {
                                continue;
                            }
                            let target = binding.click_target().unwrap_or_else(|| {
                                panic!(
                                    "I-3 violation ({label}): clickable binding {:?} in {ctx:?} has no click_target",
                                    binding.id
                                )
                            });
                            let key = key_event_from_hit_target(target);
                            let resolved = km.lookup(active, &key);
                            assert_eq!(
                                resolved.map(|b| b.id),
                                Some(binding.id),
                                "I-3 violation ({label}): clicking onboarding hint {:?} ({key:?}) in {ctx:?} resolved to {:?}",
                                binding.id,
                                resolved.map(|b| b.id)
                            );
                        }
                    }
                }
                continue;
            }
            let mut state = state_for_context(ctx);
            state.set_keymap(km.clone());
            let mut candidate_sets = vec![
                keymap::hint_candidates(ctx, 40),
                keymap::hint_candidates(ctx, 120),
            ];
            if LIVE_FRAMELESS_CONTEXTS.contains(&ctx) {
                assert_eq!(state.frameless_live_key_context(), ctx);
                candidate_sets.push(keymap::frameless_hint_candidates(ctx));
            }

            for candidates in candidate_sets {
                for candidate in candidates {
                    for item in *candidate {
                        let (HintItem::Full(id)
                        | HintItem::WithLabel(id, _)
                        | HintItem::KeyOnly(id)) = *item
                        else {
                            continue;
                        };
                        let binding = km
                            .find_binding(ctx, id)
                            .unwrap_or_else(|| panic!("missing binding {id:?} in {ctx:?}"));
                        if !binding.clickable {
                            continue;
                        }
                        let target = binding.click_target().unwrap_or_else(|| {
                            panic!(
                                "I-3 violation ({label}): clickable binding {:?} in {ctx:?} has no click_target",
                                binding.id
                            )
                        });
                        let key = key_event_from_hit_target(target);
                        let resolved = dispatch_lookup_with(km, &state, &key);
                        assert_eq!(
                            resolved.map(|b| b.id),
                            Some(binding.id),
                            "I-3 violation ({label}): clicking hint {:?} ({key:?}) in {ctx:?} resolved to {:?}",
                            binding.id,
                            resolved.map(|b| b.id)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn i1_all_hint_items_exist_in_context_bindings() {
        assert_i1_for_keymap("default", &crate::key_config::RuntimeKeymap::new_default());
        assert_i1_for_keymap("custom", &sample_custom_keymap());
    }

    #[test]
    fn i2_no_duplicate_or_overlapping_key_matches_within_context() {
        assert_i2_for_keymap("default", &crate::key_config::RuntimeKeymap::new_default());
        assert_i2_for_keymap("custom", &sample_custom_keymap());
    }

    #[test]
    fn i3_clickable_hints_resolve_to_same_binding_in_active_state() {
        assert_i3_for_keymap("default", &crate::key_config::RuntimeKeymap::new_default());
        assert_i3_for_keymap("custom", &sample_custom_keymap());
    }

    #[test]
    fn i4_live_say_never_triggers_live_or_global_plain_character_bindings() {
        // 1. Structural invariant: LIVE_SAY_BINDINGS must never contain any plain-char KeyMatch.
        for b in keymap::bindings(KeyContext::LiveSay) {
            for km in b.keys {
                if let KeyCode::Char(_) = km.code {
                    assert_eq!(
                        km.mods,
                        ModMatch::CtrlNoAlt,
                        "LiveSay binding {:?} must not bind plain character {km:?}",
                        b.id
                    );
                }
            }
        }

        // 2. Behavioral invariant: every plain-char trigger from Global and Live* contexts
        //    (under both default and custom keymaps) types into Say instead of running its action.
        for km in [
            crate::key_config::RuntimeKeymap::new_default(),
            sample_custom_keymap(),
        ] {
            let mut st = TuiState::new(UtcOffset::UTC);
            st.set_keymap(km.clone());
            st.set_say_pane_enabled(true);
            st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_reply_output())));
            assert!(st.set_live_focus(LiveFocus::Say));
            assert_eq!(st.active_key_context(), KeyContext::LiveSay);

            let t0 = Instant::now();
            let mut expected = String::new();
            for ctx in [
                KeyContext::Global,
                KeyContext::LiveIdle,
                KeyContext::LiveReplyOpen,
                KeyContext::LiveReplyGenerating,
            ] {
                for b in km.bindings(ctx) {
                    for k in b.keys {
                        if let KeyCode::Char(ch) = k.code {
                            if !matches!(k.mods, ModMatch::CtrlNoAlt) {
                                let (changed, action) = st.handle_key(
                                    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
                                    t0,
                                );
                                assert!(
                                    changed,
                                    "char {ch:?} from {ctx:?}/{:?} must edit Say",
                                    b.id
                                );
                                assert_eq!(
                                    action,
                                    TuiAction::None,
                                    "char {ch:?} from {ctx:?}/{:?} must NOT fire action in LiveSay",
                                    b.id
                                );
                                assert_eq!(st.live_focus(), LiveFocus::Say);
                                expected.push(ch);
                            }
                        }
                    }
                }
            }
            assert_eq!(st.say_input(), expected);
        }
    }

    #[test]
    fn i5_ctrl_c_quits_only_in_text_input_contexts_and_is_copy_only_elsewhere() {
        let t0 = Instant::now();
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

        for ctx in ALL_CONTEXTS {
            if ctx == KeyContext::Global {
                continue;
            }
            if is_onboarding_context(ctx) {
                let mut ob = onboarding_state_for_context(ctx);
                let (_, action) = ob.handle_key(ctrl_c, t0);
                assert_eq!(
                    action,
                    crate::onboarding::OnboardingAction::Quit,
                    "onboarding context {ctx:?} must keep Ctrl+C -> Quit"
                );
                continue;
            }

            let mut st = state_for_context(ctx);
            let (_, action) = st.handle_key(ctrl_c, t0);
            if matches!(
                ctx,
                KeyContext::SettingsKeyInput
                    | KeyContext::LiveSay
                    | KeyContext::LiveMemo
                    | KeyContext::SessionsRename
            ) {
                assert_eq!(
                    action,
                    TuiAction::Command(UiCommand::Quit),
                    "text-input context {ctx:?} must keep Ctrl+C -> Quit when nothing is selected"
                );
            } else {
                assert_eq!(
                    action,
                    TuiAction::None,
                    "non-text context {ctx:?} must treat Ctrl+C as copy-only (no quit)"
                );
            }
        }

        // In LiveSay, an active selection still takes priority over Quit on Ctrl+C.
        let mut st = state_for_context(KeyContext::LiveSay);
        st.apply_update(UiUpdate::EntryUpsert(rtt_core::LogEntry {
            id: rtt_core::SentenceId(1),
            at: rtt_core::Timestamp::from_millis(1_000),
            source: "Hello world".to_string(),
            translation: Some("안녕 세상".to_string()),
            state: rtt_core::EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        }));
        let _ = crate::test_support::render_to_buffer(&mut st, 80, 24);
        st.live.selection.selection = Some(crate::selection::Selection {
            pane: crate::selection::SelectablePane::Translation,
            anchor: (1, 0),
            head: (1, 4),
        });
        let (changed, copy_action) = st.handle_key(ctrl_c, t0);
        assert!(changed);
        assert_eq!(copy_action, TuiAction::CopyToClipboard("Hello".to_string()));
        assert!(st.selection().is_none());
        assert!(st.is_selection_copied());

        // Second Ctrl+C in LiveSay (now with no selection) quits as usual.
        assert_eq!(
            st.handle_key(ctrl_c, t0),
            (false, TuiAction::Command(UiCommand::Quit))
        );
    }
}
