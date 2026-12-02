//! English UI conversion tests for EN-T4 (hint widths & status-bar shrink order),
//! EN-T5 (zero Hangul on rendered screens outside translation lines), and
//! U-6 (80x24 and 52x16 capture report generation without windows or sound).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, ModelInfo, ModelKind, ModelPurpose, Price, Provider,
    ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId, StatsSnapshot, Timestamp, UiUpdate,
    Usage,
};
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, SessionBackend, SessionCommand,
    SessionId, SessionUpdate, SettingsBackend, SettingsCommand, SettingsUpdate,
};
use rtt_tui::{
    display_width, render_onboarding, render_tui, ActiveTab, BoldCurrentRenderer, DisplayMode,
    FakeSessionBackend, FakeSettingsBackend, OnboardingState, RecordingBadge, SettingsRow, Theme,
    TuiState,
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

fn render_tui_text(state: &mut TuiState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    buffer_to_text(terminal.backend().buffer())
}

fn render_onboarding_text(state: &mut OnboardingState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| render_onboarding(frame, state))
        .expect("draw onboarding");
    buffer_to_text(terminal.backend().buffer())
}

fn contains_hangul(s: &str) -> bool {
    s.chars().any(|ch| {
        matches!(
            ch as u32,
            0xAC00..=0xD7A3 | 0x1100..=0x11FF | 0x3130..=0x318F
        )
    })
}

fn sample_entry(id: u64, source: &str, translation: Option<&str>, state: EntryState) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
        source: source.to_string(),
        translation: translation.map(str::to_string),
        state,
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

fn sample_english_replies() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "Can we push the release to Friday?".to_string(),
            target_gloss: None,
            replies: vec![
                ReplyPair {
                    text: "Friday works for me.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "Let me double-check the QA schedule first.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "Thursday afternoon would be safer.".to_string(),
                    gloss: None,
                },
            ],
        }),
        usage: Usage::default(),
    }
}

fn sample_korean_glossed_replies() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "Can we push the release to Friday?".to_string(),
            target_gloss: Some("릴리스를 금요일로 미뤄도 될까?".to_string()),
            replies: vec![
                ReplyPair {
                    text: "Friday works for me.".to_string(),
                    gloss: Some("금요일 괜찮아.".to_string()),
                },
                ReplyPair {
                    text: "Let me double-check the QA schedule first.".to_string(),
                    gloss: Some("먼저 QA 일정부터 다시 확인해 볼게.".to_string()),
                },
                ReplyPair {
                    text: "Thursday afternoon would be safer.".to_string(),
                    gloss: Some("목요일 오후가 더 안전할 것 같아.".to_string()),
                },
            ],
        }),
        usage: Usage::default(),
    }
}

fn sample_models() -> (Vec<ModelInfo>, Vec<ModelInfo>) {
    let chat = vec![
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
    let speech = vec![ModelInfo {
        id: "whisper-1".to_string(),
        kind: ModelKind::Speech,
        price: None,
        suggested: false,
    }];
    (chat, speech)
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
        "rtt_tui_en_captures_{}_{}",
        std::process::id(),
        nanos
    ));
    let sub = dir.join("meetings");
    fs::create_dir_all(&sub).expect("create temp explorer dir");
    fs::write(dir.join("interview-clip.wav"), b"wav").expect("write wav");
    fs::write(dir.join("podcast-ep04.mp3"), b"mp3").expect("write mp3");
    dir
}

// ---- EN-T4: Every hint tier fits intact at its minimum width & English status-bar shrink order ----

#[test]
fn en_t4_every_key_hint_tier_renders_intact_at_its_narrowest_width() {
    let bottom_border = |st: &mut TuiState, w: u16| -> String {
        render_tui_text(st, w, 12)
            .lines()
            .nth(10)
            .unwrap_or("")
            .to_string()
    };

    // 1. Live (Translate / Transcribe): check every tier at exact min width (`len + 5`).
    let live_tiers: &[(&str, u16)] = &[
        (
            "Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear",
            78,
        ),
        (
            "Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang",
            63,
        ),
        ("Enter Reply · F2 Record · F9 Mic · Tab Next tab", 52),
        ("Enter Reply · F2 Record · Tab Next tab", 43),
        ("Enter Reply · Tab Next tab", 40),
    ];
    let mut st_live = TuiState::new(UtcOffset::UTC);
    for (idx, &(expected, min_w)) in live_tiers.iter().enumerate() {
        let row = bottom_border(&mut st_live, min_w);
        assert!(
            row.contains(expected),
            "Live tier {idx} must fit whole at width={min_w}: expected {expected:?}, got {row:?}"
        );
        if idx + 1 < live_tiers.len() && min_w > 40 {
            let narrower = bottom_border(&mut st_live, min_w - 1);
            assert!(
                narrower.contains(live_tiers[idx + 1].0),
                "Live width={} should fall back cleanly to tier {}: got {narrower:?}",
                min_w - 1,
                idx + 1
            );
        }
    }

    // 2. Live (RecordOnly)
    let ro_tiers: &[(&str, u16)] = &[
        (
            "F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear",
            64,
        ),
        ("F2 Record · F9 Mic · Tab Next tab · F10 Lang", 49),
        ("F2 Record · F9 Mic · Tab Next tab", 40),
    ];
    let mut st_ro = TuiState::new(UtcOffset::UTC);
    st_ro.set_display_mode(DisplayMode::RecordOnly);
    for (idx, &(expected, min_w)) in ro_tiers.iter().enumerate() {
        let row = bottom_border(&mut st_ro, min_w);
        assert!(
            row.contains(expected),
            "RecordOnly tier {idx} at w={min_w}: expected {expected:?}, got {row:?}"
        );
        if idx + 1 < ro_tiers.len() && min_w > 40 {
            let narrower = bottom_border(&mut st_ro, min_w - 1);
            assert!(
                narrower.contains(ro_tiers[idx + 1].0),
                "RecordOnly w={} fallback failed: {narrower:?}",
                min_w - 1
            );
        }
    }

    // 3. Live (Reply open & Reply generating) fit even at width 40.
    let mut st_rep = TuiState::new(UtcOffset::UTC);
    st_rep.apply_update(UiUpdate::Reply(ReplyState::Done(sample_english_replies())));
    assert!(bottom_border(&mut st_rep, 40).contains("1-3 Copy · Enter Retry · Esc Close"));

    st_rep.apply_update(UiUpdate::Reply(ReplyState::Generating {
        text: String::new(),
    }));
    assert!(bottom_border(&mut st_rep, 40).contains("Suggesting… · q Quit"));

    // 4. Sessions (list, rename, explorer)
    let mut st_sess = TuiState::new(UtcOffset::UTC);
    let backend = FakeSessionBackend::new_demo();
    let _ = st_sess.apply_session_updates(backend.snapshot());
    st_sess.set_active_tab(ActiveTab::Sessions);
    assert!(bottom_border(&mut st_sess, 62)
        .contains("Enter Open · F5 Resume · F6 Rename · Del Delete · F7 File"));
    assert!(bottom_border(&mut st_sess, 61).contains("Enter Open · F5 Resume · F7 File"));
    assert!(bottom_border(&mut st_sess, 40).contains("Enter Open · F5 Resume · F7 File"));

    // Rename
    let t0 = Instant::now();
    let _ = st_sess.handle_key(press(KeyCode::F(6)), t0);
    assert!(bottom_border(&mut st_sess, 40).contains("Enter Confirm · Esc Cancel"));
    let _ = st_sess.handle_key(press(KeyCode::Esc), t0);

    // Explorer
    let dir = temp_explorer_dir();
    st_sess.set_last_open_dir(Some(dir.clone()));
    let _ = st_sess.handle_key(press(KeyCode::F(7)), t0);
    assert!(bottom_border(&mut st_sess, 46).contains("Enter Open · ← Up · F8 Drives · Esc Close"));
    assert!(bottom_border(&mut st_sess, 45).contains("Enter Open · F8 Drives · Esc"));
    assert!(bottom_border(&mut st_sess, 40).contains("Enter Open · F8 Drives · Esc"));
    let _ = st_sess.handle_key(press(KeyCode::Esc), t0);
    let _ = fs::remove_dir_all(&dir);

    // 5. Player
    let mut st_pl = TuiState::new(UtcOffset::UTC);
    let mut b_pl = FakeSessionBackend::new_demo();
    let _ = st_pl.apply_session_updates(b_pl.snapshot());
    let _ = st_pl.apply_session_updates(b_pl.handle(SessionCommand::OpenSession(SessionId(
        "20261125-143000".to_string(),
    ))));
    assert!(bottom_border(&mut st_pl, 50).contains("Space Play · ←→ Seek · Enter Jump · Esc Close"));
    assert!(bottom_border(&mut st_pl, 49).contains("Space Play · ←→ · Esc Close"));
    assert!(bottom_border(&mut st_pl, 40).contains("Space Play · ←→ · Esc Close"));

    // 6. Settings popup bottom border hints
    let mut st_set = TuiState::new(UtcOffset::UTC);
    st_set.open_settings();
    let popup_bottom = |st: &mut TuiState, w: u16, h: u16| -> String {
        let popup = rtt_tui::compute_settings_popup_rect(ratatui::layout::Rect::new(0, 0, w, h));
        render_tui_text(st, w, h)
            .lines()
            .nth(usize::from(popup.bottom().saturating_sub(1)))
            .unwrap_or("")
            .to_string()
    };
    assert!(popup_bottom(&mut st_set, 61, 24)
        .contains("↑↓ Move · Enter Change · Del Delete key · Esc Close"));
    assert!(popup_bottom(&mut st_set, 56, 24).contains("↑↓ Move · Enter Change · Esc Close"));
    assert!(popup_bottom(&mut st_set, 44, 24).contains("↑↓ Move · Enter Change · Esc Close"));
    assert!(popup_bottom(&mut st_set, 40, 24).contains("Enter · Esc"));
}

#[test]
fn en_t4_status_bar_drops_items_in_strict_english_priority_order() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        partial_translation_on: true,
        ..StatsSnapshot::default()
    }));
    let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    }));
    st.set_mic_state(MicMode::Transcribe, MicCaptionsState::On);
    st.set_recording_badge(Some(RecordingBadge {
        name: "Meeting-1125".to_string(),
        elapsed_ms: 754_000,
        level_bars: [0.3, 0.7, 0.2],
        mic_level_bars: Some([0.2, 0.0, 0.0]),
    }));

    let status_at = |s: &mut TuiState, w: u16| -> String {
        render_tui_text(s, w, 12)
            .lines()
            .last()
            .unwrap_or("")
            .to_string()
    };

    // 1. Wide (100): all items present (recording core, dual meter, name, mode+lang, mic, cost).
    let s100 = status_at(&mut st, 100);
    assert!(
        s100.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁  Meeting-1125"),
        "{s100}"
    );
    assert!(
        s100.contains("Translate English→Korean · Mic transcribe · Today $0.05"),
        "{s100}"
    );

    // 2. Language drops FIRST (w=90): keeps name, dual meter, mic, cost.
    let s90 = status_at(&mut st, 90);
    assert!(!s90.contains("English→Korean"), "{s90}");
    assert!(
        s90.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁  Meeting-1125"),
        "{s90}"
    );
    assert!(
        s90.contains("Translate · Mic transcribe · Today $0.05"),
        "{s90}"
    );

    // 3. Name drops SECOND (w=70): keeps dual meter, mic, cost.
    let s70 = status_at(&mut st, 70);
    assert!(!s70.contains("Meeting-1125"), "{s70}");
    assert!(s70.contains("● 00:12:34 Them ▃▆▂ Me ▂▁▁"), "{s70}");
    assert!(
        s70.contains("Translate · Mic transcribe · Today $0.05"),
        "{s70}"
    );

    // 4. Mic level drops THIRD (w=58): keeps single system level, mic, cost.
    let s58 = status_at(&mut st, 58);
    assert!(!s58.contains("Me ▂▁▁"), "{s58}");
    assert!(s58.contains("● 00:12:34 ▃▆▂"), "{s58}");
    assert!(
        s58.contains("Translate · Mic transcribe · Today $0.05"),
        "{s58}"
    );

    // 5. System level drops FOURTH (w=54): keeps core, mic, cost.
    let s54 = status_at(&mut st, 54);
    assert!(!s54.contains("▃▆▂"), "{s54}");
    assert!(s54.contains("● 00:12:34"), "{s54}");
    assert!(
        s54.contains("Translate · Mic transcribe · Today $0.05"),
        "{s54}"
    );

    // 6. Cost drops FIFTH (w=44): keeps core, mode, mic.
    let s44 = status_at(&mut st, 44);
    assert!(!s44.contains("Today $0.05"), "{s44}");
    assert!(s44.contains("● 00:12:34"), "{s44}");
    assert!(s44.contains("Translate · Mic transcribe"), "{s44}");
}

// ---- EN-T5: Zero Hangul on Live, Sessions, Settings, Language Panel, and First-Run screens ----

#[test]
fn en_t5_no_hangul_on_live_settings_lang_panel_and_onboarding_screens() {
    let t0 = Instant::now();
    let sizes = [(80u16, 24u16), (52u16, 16u16)];

    // 1. Live screens (Translate, Transcribe, RecordOnly, Reply open, Reply generating)
    for (w, h) in sizes {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ja,
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            sample_entry(
                1,
                "Welcome to the weekly sync.",
                Some("Welcome to the weekly sync (translated)."),
                EntryState::Done,
            ),
            sample_entry(2, "Failed caption line.", None, EntryState::Failed),
        ]));

        for mode in [
            DisplayMode::Translate,
            DisplayMode::Transcribe,
            DisplayMode::RecordOnly,
        ] {
            st.set_display_mode(mode);
            let txt = render_tui_text(&mut st, w, h);
            assert!(
                !contains_hangul(&txt),
                "Hangul found on Live ({mode:?}) at {w}x{h}:\n{txt}"
            );
        }

        // Reply open (English replies)
        st.set_display_mode(DisplayMode::Translate);
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_english_replies())));
        let _ = st.handle_key(press(KeyCode::Char('1')), t0);
        let txt_rep = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_rep),
            "Hangul found on Live reply open at {w}x{h}:\n{txt_rep}"
        );

        // Reply generating
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        let txt_gen = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_gen),
            "Hangul found on Live reply generating at {w}x{h}:\n{txt_gen}"
        );

        // F10 Language panel (single installed pack -> shows Windows Settings note)
        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs],
            target: Lang::Ko,
        }));
        let _ = st.handle_key(press(KeyCode::F(10)), t0);
        let txt_lang = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_lang),
            "Hangul found on F10 language panel at {w}x{h}:\n{txt_lang}"
        );
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // Settings popup (with key, without key, key input, model list)
        st.open_settings();
        st.set_exe_path_display(r"C:\Users\user\Tools\rtt\rtt.exe");
        let mut fb_key = FakeSettingsBackend::with_stored_key().with_probe_latency_ms(800);
        st.set_settings_status(fb_key.status());
        let txt_set_key = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_set_key),
            "Hangul found on Settings (with key) at {w}x{h}:\n{txt_set_key}"
        );

        let fb_nokey = FakeSettingsBackend::without_key();
        st.set_settings_status(fb_nokey.status());
        let txt_set_nokey = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_set_nokey),
            "Hangul found on Settings (no key) at {w}x{h}:\n{txt_set_nokey}"
        );

        // Key input sub-view
        st.settings_tab_mut().selected_row = SettingsRow::Key;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        assert!(st.handle_paste("sk-proj-testkey1234f2a9"));
        let txt_key_edit = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_key_edit),
            "Hangul found on Settings key input at {w}x{h}:\n{txt_key_edit}"
        );
        let _ = st.handle_key(press(KeyCode::Esc), t0);

        // Model list sub-view
        st.set_settings_status(fb_key.status());
        st.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        fb_key.send(SettingsCommand::Refresh);
        drain_settings(&mut st, &mut fb_key);
        let txt_models = render_tui_text(&mut st, w, h);
        assert!(
            !contains_hangul(&txt_models),
            "Hangul found on Settings model picker at {w}x{h}:\n{txt_models}"
        );

        // Onboarding screens (Missing, Consent, ApiKey, ModelSelect)
        let mut ob_miss =
            OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);
        let txt_miss = render_onboarding_text(&mut ob_miss, w, h);
        assert!(
            !contains_hangul(&txt_miss),
            "Hangul found on Onboarding Missing at {w}x{h}:\n{txt_miss}"
        );

        let mut ob_cons = OnboardingState::new(
            LiveCaptionsAvailability::NeedsConsent,
            false,
            Theme::Plain,
            t0,
        );
        let _ = ob_cons.on_consent_progress(
            ConsentProgress::WaitingForUser,
            t0 + Duration::from_secs(42),
        );
        let txt_cons = render_onboarding_text(&mut ob_cons, w, h);
        assert!(
            !contains_hangul(&txt_cons),
            "Hangul found on Onboarding Consent at {w}x{h}:\n{txt_cons}"
        );

        let mut ob_key =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
        assert!(ob_key.handle_paste("sk-proj-testkey1234f2a9"));
        let txt_okey = render_onboarding_text(&mut ob_key, w, h);
        assert!(
            !contains_hangul(&txt_okey),
            "Hangul found on Onboarding ApiKey at {w}x{h}:\n{txt_okey}"
        );

        let (chat, speech) = sample_models();
        let mut ob_mod =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
        let _ = ob_mod.apply_settings_update(
            &SettingsUpdate::Models {
                provider: Provider::OpenAi,
                last4: "f2a9".to_string(),
                pending: true,
                chat,
                speech,
            },
            t0,
        );
        let txt_omod = render_onboarding_text(&mut ob_mod, w, h);
        assert!(
            !contains_hangul(&txt_omod),
            "Hangul found on Onboarding ModelSelect at {w}x{h}:\n{txt_omod}"
        );
    }
}

// ---- U-6: Full capture suite at 80x24 and 52x16 for reports/W1-en-captures.md ----

#[test]
fn en_u6_captures_all_screens_at_80x24_and_52x16() {
    let t0 = Instant::now();
    let explorer_dir = temp_explorer_dir();
    let sizes: [(u16, u16); 2] = [(80, 24), (52, 16)];
    let mut report = String::from(
        "# W1 English UI Screen Captures (U-6)\n\n\
         Generated via `ratatui::TestBackend` using `FakeSessionBackend`, `FakeSettingsBackend`, \
         and `OnboardingState` (zero windows, zero sound, zero network calls).\n\n",
    );

    fn push_capture(report: &mut String, title: &str, w: u16, h: u16, screen: &str) {
        let normalized = rtt_tui::test_support::normalize_capture_version(screen);
        report.push_str(&format!(
            "### {title} ({w}x{h})\n\n```text\n{normalized}\n```\n\n"
        ));
    }

    // Helper: base live state
    let make_live_state = |mode: DisplayMode| -> TuiState {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st.set_display_mode(mode);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        let _ = st.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        }));
        let entries = match mode {
            DisplayMode::Translate => vec![
                sample_entry(
                    1,
                    "Welcome everyone, let us review the release checklist.",
                    Some("모두 환영합니다, 릴리스 체크리스트를 함께 확인해 보죠."),
                    EntryState::Done,
                ),
                sample_entry(
                    2,
                    "Can we push the release to Friday?",
                    Some("릴리스를 금요일로 미뤄도 될까?"),
                    EntryState::Done,
                ),
            ],
            DisplayMode::Transcribe => vec![
                sample_entry(
                    1,
                    "Welcome everyone, let us review the release checklist.",
                    None,
                    EntryState::Done,
                ),
                sample_entry(
                    2,
                    "Can we push the release to Friday?",
                    None,
                    EntryState::Done,
                ),
            ],
            DisplayMode::RecordOnly => Vec::new(),
        };
        st.apply_update(UiUpdate::HistoryLoaded(entries));
        if mode == DisplayMode::RecordOnly {
            st.set_recording_badge(Some(RecordingBadge {
                name: "Weekly product meeting".to_string(),
                elapsed_ms: 754_000,
                level_bars: [0.3, 0.7, 0.2],
                mic_level_bars: None,
            }));
        }
        st
    };

    report.push_str("## 1. Live\n\n");
    for &(w, h) in &sizes {
        let mut st_tr = make_live_state(DisplayMode::Translate);
        push_capture(
            &mut report,
            "Live — Translate",
            w,
            h,
            &render_tui_text(&mut st_tr, w, h),
        );

        let mut st_ts = make_live_state(DisplayMode::Transcribe);
        push_capture(
            &mut report,
            "Live — Transcribe",
            w,
            h,
            &render_tui_text(&mut st_ts, w, h),
        );

        let mut st_ro = make_live_state(DisplayMode::RecordOnly);
        push_capture(
            &mut report,
            "Live — Record only",
            w,
            h,
            &render_tui_text(&mut st_ro, w, h),
        );

        let mut st_rep = make_live_state(DisplayMode::Translate);
        st_rep.apply_update(UiUpdate::Reply(ReplyState::Done(
            sample_korean_glossed_replies(),
        )));
        let _ = st_rep.handle_key(press(KeyCode::Char('1')), t0);
        push_capture(
            &mut report,
            "Live — Reply open",
            w,
            h,
            &render_tui_text(&mut st_rep, w, h),
        );

        let mut st_gen = make_live_state(DisplayMode::Translate);
        st_gen.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));
        push_capture(
            &mut report,
            "Live — Suggesting",
            w,
            h,
            &render_tui_text(&mut st_gen, w, h),
        );
    }

    report.push_str("## 2. Sessions, Playback, and File Explorer\n\n");
    for &(w, h) in &sizes {
        // Sessions
        let mut backend = FakeSessionBackend::new_demo();
        let mut st_sess = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st_sess.set_sessions_dir_display(r"C:\Users\demo\Documents\RTT");
        let _ = st_sess.apply_session_updates(backend.snapshot());
        st_sess.set_active_tab(ActiveTab::Sessions);
        push_capture(
            &mut report,
            "Sessions",
            w,
            h,
            &render_tui_text(&mut st_sess, w, h),
        );

        // File explorer
        st_sess.set_last_open_dir(Some(explorer_dir.clone()));
        let _ = st_sess.handle_key(press(KeyCode::F(7)), t0);
        let explorer_txt = render_tui_text(&mut st_sess, w, h);
        assert!(!contains_hangul(&explorer_txt), "{explorer_txt}");
        push_capture(&mut report, "File Explorer", w, h, &explorer_txt);
        let _ = st_sess.handle_key(press(KeyCode::Esc), t0);

        // Playback
        let _ = st_sess.apply_session_updates(backend.handle(SessionCommand::OpenSession(
            SessionId("20261125-143000".to_string()),
        )));
        let _ = st_sess.apply_session_updates(backend.handle(SessionCommand::SeekToLine(1)));
        push_capture(
            &mut report,
            "Playback",
            w,
            h,
            &render_tui_text(&mut st_sess, w, h),
        );
    }

    report.push_str("## 3. Settings Popup\n\n");
    for &(w, h) in &sizes {
        let mut st_key = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st_key.open_settings();
        st_key.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
        st_key.set_language_status(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        });
        let mut fb_key = FakeSettingsBackend::with_stored_key().with_probe_latency_ms(800);
        st_key.set_settings_status(fb_key.status());
        let _ = st_key.apply_settings_update(SettingsUpdate::Probed {
            purpose: ModelPurpose::Translate,
            model: "gpt-5.4-mini".to_string(),
            latency_ms: 800,
        });
        let txt_with_key = render_tui_text(&mut st_key, w, h);
        assert!(!contains_hangul(&txt_with_key), "{txt_with_key}");
        push_capture(&mut report, "Settings — With API key", w, h, &txt_with_key);

        // No key
        let mut st_nokey = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st_nokey.open_settings();
        st_nokey.set_exe_path_display(r"C:\Users\demo\Tools\rtt\rtt.exe");
        st_nokey.set_language_status(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs],
            target: Lang::Ko,
        });
        let fb_nokey = FakeSettingsBackend::without_key();
        st_nokey.set_settings_status(fb_nokey.status());
        let txt_nokey = render_tui_text(&mut st_nokey, w, h);
        assert!(!contains_hangul(&txt_nokey), "{txt_nokey}");
        push_capture(&mut report, "Settings — No API key", w, h, &txt_nokey);

        // Model list
        st_key.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
        let _ = st_key.handle_key(press(KeyCode::Enter), t0);
        fb_key.send(SettingsCommand::Refresh);
        drain_settings(&mut st_key, &mut fb_key);
        let txt_models = render_tui_text(&mut st_key, w, h);
        assert!(!contains_hangul(&txt_models), "{txt_models}");
        push_capture(&mut report, "Settings — Model list", w, h, &txt_models);
        let _ = st_key.handle_key(press(KeyCode::Esc), t0);

        // Change API key
        st_key.settings_tab_mut().selected_row = SettingsRow::Key;
        let _ = st_key.handle_key(press(KeyCode::Enter), t0);
        assert!(st_key.handle_paste("sk-proj-samplekey1234f2a9"));
        let txt_change_key = render_tui_text(&mut st_key, w, h);
        assert!(!contains_hangul(&txt_change_key), "{txt_change_key}");
        push_capture(
            &mut report,
            "Settings — Change API key",
            w,
            h,
            &txt_change_key,
        );
    }

    report.push_str("## 4. Language Panel (F10)\n\n");
    for &(w, h) in &sizes {
        let mut st_lang = make_live_state(DisplayMode::Translate);
        let _ = st_lang.apply_session_update(SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs],
            target: Lang::Ko,
        }));
        let _ = st_lang.handle_key(press(KeyCode::F(10)), t0);
        push_capture(
            &mut report,
            "Language Panel (F10)",
            w,
            h,
            &render_tui_text(&mut st_lang, w, h),
        );
    }

    report.push_str("## 5. First-Run Onboarding\n\n");
    for &(w, h) in &sizes {
        let mut ob_missing =
            OnboardingState::new(LiveCaptionsAvailability::Missing, false, Theme::Plain, t0);
        let txt_miss = render_onboarding_text(&mut ob_missing, w, h);
        assert!(!contains_hangul(&txt_miss), "{txt_miss}");
        push_capture(
            &mut report,
            "Onboarding — Live Captions unavailable",
            w,
            h,
            &txt_miss,
        );

        let mut ob_consent = OnboardingState::new(
            LiveCaptionsAvailability::NeedsConsent,
            false,
            Theme::Plain,
            t0,
        );
        let _ = ob_consent.on_consent_progress(
            ConsentProgress::WaitingForUser,
            t0 + Duration::from_secs(42),
        );
        let txt_cons = render_onboarding_text(&mut ob_consent, w, h);
        assert!(!contains_hangul(&txt_cons), "{txt_cons}");
        push_capture(
            &mut report,
            "Onboarding — Waiting for consent",
            w,
            h,
            &txt_cons,
        );

        let mut ob_key =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
        assert!(ob_key.handle_paste("sk-proj-samplekey1234f2a9"));
        let txt_key = render_onboarding_text(&mut ob_key, w, h);
        assert!(!contains_hangul(&txt_key), "{txt_key}");
        push_capture(&mut report, "Onboarding — API key", w, h, &txt_key);

        let (chat, speech) = sample_models();
        let mut ob_model =
            OnboardingState::new(LiveCaptionsAvailability::Ready, false, Theme::Plain, t0);
        let _ = ob_model.apply_settings_update(
            &SettingsUpdate::Models {
                provider: Provider::OpenAi,
                last4: "f2a9".to_string(),
                pending: true,
                chat,
                speech,
            },
            t0,
        );
        let txt_model = render_onboarding_text(&mut ob_model, w, h);
        assert!(!contains_hangul(&txt_model), "{txt_model}");
        push_capture(&mut report, "Onboarding — Select model", w, h, &txt_model);
    }

    if let Some(out_path) = std::env::var_os("RTT_WRITE_EN_CAPTURES") {
        fs::write(&out_path, &report).expect("write capture report");
    }

    let _ = fs::remove_dir_all(&explorer_dir);
}
