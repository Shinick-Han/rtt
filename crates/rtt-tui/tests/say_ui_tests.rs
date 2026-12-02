//! W3 Say pane UI, input editing, focus, cursor position, mouse copy/wheel,
//! and `say` key rebinding tests (`docs/say-plan.md` sections 3.2, 3.4, 6).

use std::collections::BTreeMap;
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Position;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, ComposeId, ComposeState, EntryState, Lang, LogEntry, ReplyOutput, ReplyPair,
    ReplySet, ReplyState, SentenceId, StatsSnapshot, Timestamp, UiCommand, UiUpdate, Usage,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus, SessionCommand};
use rtt_tui::test_support::{buffer_to_text, click, find_text, render_to_buffer, wheel};
use rtt_tui::{
    display_width, format_keys_report, render_tui, resolve_say_languages, BoldCurrentRenderer,
    LiveFocus, RebindableAction, RuntimeKeymap, Theme, TuiAction, TuiState, COPIED_LABEL,
    COPY_FEEDBACK_DURATION, MAX_SAY_ENTRIES, MAX_SAY_INPUT_CHARS, SAY_TRANSLATING_TEXT,
};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn type_str(state: &mut TuiState, text: &str, now: Instant) {
    for ch in text.chars() {
        let (changed, action) = state.handle_key(press(KeyCode::Char(ch)), now);
        assert!(changed, "typing {ch:?} must dirty state");
        assert_eq!(
            action,
            TuiAction::None,
            "typing {ch:?} must not emit action"
        );
    }
}

fn make_say_state() -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_say_pane_enabled(true);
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

fn sample_replies() -> ReplyState {
    ReplyState::Done(ReplyOutput {
        raw: String::new(),
        parsed: Some(ReplySet {
            target_text: "Ready?".to_string(),
            target_gloss: None,
            replies: vec![
                ReplyPair {
                    text: "Yes, ready.".to_string(),
                    gloss: None,
                },
                ReplyPair {
                    text: "Give me a minute.".to_string(),
                    gloss: None,
                },
            ],
        }),
        usage: Usage::default(),
    })
}

fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn render_with_cursor(state: &mut TuiState, width: u16, height: u16) -> (String, Position) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    let cursor = terminal.get_cursor_position().expect("cursor position");
    let text = buffer_to_text(terminal.backend().buffer());
    (text, cursor)
}

// ============================================================================
// 1. Input editing: Hangul width, cursor movement, horizontal scroll, 500-char cap
// ============================================================================

#[test]
fn w3_say_input_editing_hangul_width_cursor_horizontal_scroll_and_500_char_cap() {
    let t0 = Instant::now();
    let mut st = make_say_state();

    // Enter Say via `i`.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('i')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Say);

    // Type mixed Hangul + ASCII, move cursor with Left/Right/Home/End, edit with Backspace/Delete.
    type_str(&mut st, "안녕 세계", t0);
    assert_eq!(st.say_input(), "안녕 세계");
    assert_eq!(st.say_cursor_byte(), "안녕 세계".len());

    // Move left 3 chars (past '계', '세', ' ') -> between '녕' and ' '.
    for _ in 0..3 {
        assert_eq!(
            st.handle_key(press(KeyCode::Left), t0),
            (true, TuiAction::None)
        );
    }
    type_str(&mut st, "!", t0);
    assert_eq!(st.say_input(), "안녕! 세계");

    // Backspace deletes '!'; Delete deletes ' '.
    assert_eq!(
        st.handle_key(press(KeyCode::Backspace), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_input(), "안녕 세계");
    assert_eq!(
        st.handle_key(press(KeyCode::Delete), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_input(), "안녕세계");

    // Home -> insert prefix; End -> insert suffix.
    assert_eq!(
        st.handle_key(press(KeyCode::Home), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.say_cursor_byte(), 0);
    type_str(&mut st, "Hi ", t0);
    assert_eq!(
        st.handle_key(press(KeyCode::End), t0),
        (true, TuiAction::None)
    );
    type_str(&mut st, "?", t0);
    assert_eq!(st.say_input(), "Hi 안녕세계?");

    // Ctrl+U clears the line; Korean IME Ctrl+ㅕ also clears the line.
    assert_eq!(st.handle_key(ctrl('u'), t0), (true, TuiAction::None));
    assert_eq!(st.say_input(), "");
    assert_eq!(st.say_cursor_byte(), 0);
    assert_eq!(st.handle_key(ctrl('u'), t0), (false, TuiAction::None));

    type_str(&mut st, "지울 문장", t0);
    assert_eq!(st.handle_key(ctrl('ㅕ'), t0), (true, TuiAction::None));
    assert_eq!(st.say_input(), "");

    // Horizontal scrolling at narrow framed width 40x16 (content_w = 36, avail_w = 34):
    // Type 25 Hangul chars (50 display cells > 34) -> tail stays visible & cursor stays inside input row.
    let long_ko = "가나다라마바사아자차카타파하거너더러머버서어저처커";
    assert_eq!(display_width(long_ko), 50);
    type_str(&mut st, long_ko, t0);
    let (screen_end, cursor_end) = render_with_cursor(&mut st, 40, 16);
    assert!(
        screen_end.contains("어저처커"),
        "tail must be scrolled into view:\n{screen_end}"
    );
    assert!(
        !screen_end.contains("가나다"),
        "head must scroll out when cursor is at end:\n{screen_end}"
    );
    assert!(
        cursor_end.x >= 4 && cursor_end.x < 38,
        "cursor_end={cursor_end:?}"
    );

    // Press Home -> head scrolls back into view and cursor sits right after `› `.
    let _ = st.handle_key(press(KeyCode::Home), t0);
    let (screen_home, cursor_home) = render_with_cursor(&mut st, 40, 16);
    assert!(
        screen_home.contains("› 가나다"),
        "head must return on Home:\n{screen_home}"
    );
    assert_eq!(cursor_home.x, 4, "cursor after `› ` at x=2+2=4");

    // 500-char limit: leading/trailing whitespace trimmed, > 500 chars truncated to 500 chars on Enter.
    let _ = st.handle_key(ctrl('u'), t0);
    let over_limit = format!("  {}  ", "한".repeat(520));
    type_str(&mut st, &over_limit, t0);
    let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
    assert!(changed);
    let expected_500 = "한".repeat(MAX_SAY_INPUT_CHARS);
    assert_eq!(
        action,
        TuiAction::Command(UiCommand::Compose {
            id: ComposeId(1),
            text: expected_500.clone(),
        })
    );
    assert_eq!(st.say_input(), "");
    assert_eq!(st.say_entries().len(), 1);
    assert_eq!(st.say_entries()[0].id, ComposeId(1));
    assert_eq!(st.say_entries()[0].source, expected_500);
    assert_eq!(st.say_entries()[0].state, ComposeState::Translating);
}

// ============================================================================
// 2. Enter ignores empty/whitespace-only lines & 30-entry cap + Compose lifecycle
// ============================================================================

#[test]
fn w3_say_enter_ignores_empty_and_caps_list_at_30_with_compose_updates() {
    let t0 = Instant::now();
    let mut st = make_say_state();
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);

    // Empty input -> Enter ignored.
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (false, TuiAction::None)
    );
    assert!(st.say_entries().is_empty());

    // Whitespace-only input -> Enter ignored.
    type_str(&mut st, "     ", t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (false, TuiAction::None)
    );
    assert!(st.say_entries().is_empty());
    let _ = st.handle_key(ctrl('u'), t0);

    // Submit 35 entries -> monotonic ComposeId(1..=35), capped to latest 30 (6..=35).
    for n in 1..=35u64 {
        type_str(&mut st, &format!("문장 {n}"), t0);
        let (changed, action) = st.handle_key(press(KeyCode::Enter), t0);
        assert!(changed);
        assert_eq!(
            action,
            TuiAction::Command(UiCommand::Compose {
                id: ComposeId(n),
                text: format!("문장 {n}"),
            })
        );
    }
    assert_eq!(st.say_entries().len(), MAX_SAY_ENTRIES);
    assert_eq!(st.say_entries().first().unwrap().id, ComposeId(6));
    assert_eq!(st.say_entries().last().unwrap().id, ComposeId(35));

    // Apply UiUpdate::Compose Done and Failed; verify rendering styles.
    st.apply_update(UiUpdate::Compose {
        id: ComposeId(34),
        state: ComposeState::Done {
            text: "Sentence 34.".to_string(),
            target: Lang::En,
        },
    });
    st.apply_update(UiUpdate::Compose {
        id: ComposeId(35),
        state: ComposeState::Failed {
            message: "API key not configured.".to_string(),
        },
    });
    // Evicted ID update is ignored cleanly.
    st.apply_update(UiUpdate::Compose {
        id: ComposeId(1),
        state: ComposeState::Done {
            text: "Ignored".to_string(),
            target: Lang::En,
        },
    });

    let buf = render_to_buffer(&mut st, 80, 24);
    let screen = buffer_to_text(&buf);
    assert!(screen.contains("Sentence 34."), "{screen}");
    assert!(screen.contains("API key not configured."), "{screen}");
    let (err_x, err_y) = find_text(&buf, "API key not configured.").expect("failed msg");
    assert_eq!(buf[(err_x, err_y)].fg, Color::Rgb(0xf1, 0x4c, 0x4c));

    // Verify Translating… text on in-flight entry.
    let mut st_pending = make_say_state();
    let _ = st_pending.handle_key(press(KeyCode::Char('i')), t0);
    type_str(&mut st_pending, "잠깐만요", t0);
    let _ = st_pending.handle_key(press(KeyCode::Enter), t0);
    let buf_p = render_to_buffer(&mut st_pending, 80, 24);
    let txt_p = buffer_to_text(&buf_p);
    assert!(txt_p.contains("잠깐만요"), "{txt_p}");
    assert!(txt_p.contains(SAY_TRANSLATING_TEXT), "{txt_p}");
}

// ============================================================================
// 3. LiveSay character input isolation (n, 1, ㅜ, q, ㅂ) & Global F-keys
// ============================================================================

#[test]
fn w3_say_live_say_types_n_1_jamo_q_and_keeps_global_f_keys() {
    let t0 = Instant::now();
    let mut st = make_say_state();
    st.apply_update(UiUpdate::Reply(sample_replies()));
    assert!(st.notes_pane());

    // Enter LiveSay via Korean IME `ㅑ`.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅑ')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Say);

    // Every character that would otherwise trigger Live or Global shortcuts becomes text input!
    for ch in ['n', '1', 'ㅜ', 'q', 'ㅂ', 'r', 'ㄱ', ' ', 'i', 'ㅑ'] {
        let (changed, action) = st.handle_key(press(KeyCode::Char(ch)), t0);
        assert!(changed, "char {ch:?} must insert into Say");
        assert_eq!(
            action,
            TuiAction::None,
            "char {ch:?} must not trigger action"
        );
    }
    assert_eq!(st.say_input(), "n1ㅜqㅂrㄱ iㅑ");
    assert!(
        st.notes_pane(),
        "n / ㅜ must NOT toggle notes pane in LiveSay"
    );
    assert!(st.is_reply_open(), "1 must NOT copy reply in LiveSay");
    assert_eq!(st.copied_index(), None);

    // Global F-keys (e.g., F2 Record, F3 Mode, F9 Mic) and Ctrl+C still work in LiveSay!
    assert_eq!(
        st.handle_key(press(KeyCode::F(2)), t0),
        (false, TuiAction::Session(SessionCommand::ToggleRecording))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::F(3)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMode))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::F(9)), t0),
        (false, TuiAction::Session(SessionCommand::CycleMic))
    );
    assert_eq!(
        st.handle_key(ctrl('c'), t0),
        (false, TuiAction::Command(UiCommand::Quit))
    );
}

// ============================================================================
// 4. Focus (Esc, Click), border language resolution (6 cases), height threshold
// ============================================================================

#[test]
fn w3_say_focus_esc_click_languages_and_height_threshold() {
    let t0 = Instant::now();

    // 3.2 language resolution table (all 6 cases).
    let lang_cases = [
        (
            CaptionLocaleState::Set(CaptionLocale::EnUs),
            Lang::Ko,
            (Lang::Ko, Some(Lang::En)),
        ),
        (
            CaptionLocaleState::Set(CaptionLocale::JaJp),
            Lang::Ko,
            (Lang::Ko, Some(Lang::Ja)),
        ),
        (
            CaptionLocaleState::Set(CaptionLocale::KoKr),
            Lang::Ko,
            (Lang::Ko, Some(Lang::En)),
        ),
        (
            CaptionLocaleState::Unknown,
            Lang::Ko,
            (Lang::Ko, Some(Lang::En)),
        ),
        (
            CaptionLocaleState::Set(CaptionLocale::JaJp),
            Lang::En,
            (Lang::En, Some(Lang::Ja)),
        ),
        (
            CaptionLocaleState::Set(CaptionLocale::EnUs),
            Lang::En,
            (Lang::En, None),
        ),
        (CaptionLocaleState::Unknown, Lang::En, (Lang::En, None)),
    ];
    for (caption, target, expected) in lang_cases {
        let status = LanguageStatus {
            caption,
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::JaJp,
                CaptionLocale::KoKr,
            ],
            target,
        };
        assert_eq!(resolve_say_languages(&status), expected);
    }

    // Unfocused Say pane shows muted border label and placeholder with active `say` key.
    let mut st = make_say_state();
    let buf0 = render_to_buffer(&mut st, 80, 24);
    let txt0 = buffer_to_text(&buf0);
    assert!(txt0.contains(" Say · Korean → English "), "{txt0}");
    assert!(
        txt0.contains("i  Type what you want to say in Korean, Enter to translate"),
        "{txt0}"
    );
    let (hdr_x, hdr_y) = find_text(&buf0, " Say · Korean → English ").expect("say divider");
    assert!(!buf0[(hdr_x + 1, hdr_y)].modifier.contains(Modifier::BOLD));

    // Clicking the Say pane focuses LiveFocus::Say and bolds the header.
    let (hint_x, hint_y) = find_text(&buf0, "Type what you want").expect("say input placeholder");
    assert_eq!(click(&mut st, hint_x, hint_y, t0), (true, TuiAction::None));
    assert_eq!(st.live_focus(), LiveFocus::Say);

    let buf1 = render_to_buffer(&mut st, 80, 24);
    let txt1 = buffer_to_text(&buf1);
    assert!(buf1[(hdr_x + 1, hdr_y)].modifier.contains(Modifier::BOLD));
    assert!(
        txt1.contains("Enter Send · ↑↓ Scroll · Ctrl+U Clear · Esc Back"),
        "LiveSay bottom hints:\n{txt1}"
    );

    // Type draft, press Esc -> returns to LiveFocus::Translation while preserving draft.
    type_str(&mut st, "초안", t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert_eq!(st.say_input(), "초안");
    let buf2 = render_to_buffer(&mut st, 80, 24);
    assert!(buffer_to_text(&buf2).contains("› 초안"));

    // Height < 13 (content_h < 10) hides Say so Translation keeps >= 6 rows, resetting Say focus.
    assert_eq!(
        st.handle_key(press(KeyCode::Char('i')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Say);
    let buf_short = render_to_buffer(&mut st, 80, 12);
    assert!(!buffer_to_text(&buf_short).contains(" Say · "));
    assert!(!st.is_say_pane_visible());
    assert_eq!(st.live_focus(), LiveFocus::Translation);
}

// ============================================================================
// 5. Cursor position setting (`Frame::set_cursor_position`)
// ============================================================================

#[test]
fn w3_say_sets_terminal_cursor_position_for_hangul_and_clears_when_unfocused() {
    let t0 = Instant::now();
    let mut st = make_say_state();

    // Unfocused: no Say cursor position.
    let _ = render_with_cursor(&mut st, 80, 24);
    assert_eq!(st.say_cursor_position(), None);

    // Focus Say: cursor at (content_x + 2, input_y) = (4, 20) for 80x24 (above 1-row timeline at y=21).
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    let (_, pos_empty) = render_with_cursor(&mut st, 80, 24);
    assert_eq!(st.say_cursor_position(), Some((4, 20)));
    assert_eq!(pos_empty, Position::new(4, 20));

    // Type "가나" (width 4) -> cursor advances by 4 cells to x = 8.
    type_str(&mut st, "가나", t0);
    let (_, pos_ko) = render_with_cursor(&mut st, 80, 24);
    assert_eq!(pos_ko, Position::new(8, 20));

    // Left arrow moves before '나' (width 2) -> cursor moves back 2 cells to x = 6.
    let _ = st.handle_key(press(KeyCode::Left), t0);
    let (_, pos_mid) = render_with_cursor(&mut st, 80, 24);
    assert_eq!(pos_mid, Position::new(6, 20));

    // Esc exits Say -> cursor position cleared.
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    let _ = render_with_cursor(&mut st, 80, 24);
    assert_eq!(st.say_cursor_position(), None);
}

// ============================================================================
// 6. Click copy + Copied timer, wheel scroll, and ClearLive independence
// ============================================================================

#[test]
fn w3_say_click_copy_wheel_scroll_and_clear_live_preserves_say_list() {
    let t0 = Instant::now();
    let mut st = make_say_state();
    st.apply_update(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(1_795_703_520_000),
        source: "Caption line.".to_string(),
        translation: Some("자막 줄.".to_string()),
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }));

    // Submit 5 Say entries so list overflows the 4-row Say list viewport at 80x24.
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    for n in 1..=5u64 {
        type_str(&mut st, &format!("질문 {n}"), t0);
        let _ = st.handle_key(press(KeyCode::Enter), t0);
        st.apply_update(UiUpdate::Compose {
            id: ComposeId(n),
            state: ComposeState::Done {
                text: format!("Question number {n}."),
                target: Lang::En,
            },
        });
    }
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    // Ctrl+L clears Live captions but leaves Say list intact (C-2).
    let (_, clear_act) = st.handle_key(ctrl('l'), t0);
    assert!(matches!(
        clear_act,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));
    assert!(st.rows().is_empty());
    assert_eq!(st.say_entries().len(), 5);

    // Render and click "Question number 5." -> copies translation & shows Copied.
    let buf0 = render_to_buffer(&mut st, 80, 24);
    let (q5_x, q5_y) = find_text(&buf0, "Question number 5.").expect("say entry 5");
    assert_eq!(
        click(&mut st, q5_x, q5_y, t0),
        (
            true,
            TuiAction::CopyToClipboard("Question number 5.".to_string())
        )
    );
    assert_eq!(st.say_copied_id(), Some(ComposeId(5)));
    let buf_copied = render_to_buffer(&mut st, 80, 24);
    assert!(
        buffer_to_text(&buf_copied).contains(&format!("Question number 5. {COPIED_LABEL}")),
        "{}",
        buffer_to_text(&buf_copied)
    );

    // Timer expires Copied after COPY_FEEDBACK_DURATION.
    assert!(!st.tick(t0 + Duration::from_millis(500)));
    assert_eq!(st.say_copied_id(), Some(ComposeId(5)));
    assert!(st.tick(t0 + COPY_FEEDBACK_DURATION));
    assert_eq!(st.say_copied_id(), None);

    // Wheel up over Say scrolls Say list without changing focus from Translation!
    assert_eq!(st.live_focus(), LiveFocus::Translation);
    assert!(st.is_say_following());
    let (w_up, _) = wheel(&mut st, q5_x, q5_y, false, t0);
    assert!(w_up);
    assert!(!st.is_say_following());
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    // Wheel down re-engages follow.
    let (w_dn, _) = wheel(&mut st, q5_x, q5_y, true, t0);
    assert!(w_dn);
    assert!(st.is_say_following());

    // Keyboard Up/Down in LiveSay also scroll the Say list.
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    let _ = render_to_buffer(&mut st, 80, 24);
    assert_eq!(
        st.handle_key(press(KeyCode::Up), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_say_following());
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_say_following());
}

// ============================================================================
// 7. Rebindable `say` action: default, rebinding, placeholder update, conflicts, --keys
// ============================================================================

#[test]
fn w3_say_key_rebinding_conflicts_placeholder_and_cli_keys() {
    assert_eq!(RebindableAction::COUNT, 15);
    assert_eq!(RebindableAction::ALL.len(), 15);
    assert_eq!(RebindableAction::Say.name(), "say");
    assert_eq!(RebindableAction::Say.default_key(), "i");
    assert_eq!(
        RebindableAction::from_name("say"),
        Some(RebindableAction::Say)
    );

    // Default --keys report lists `say` with default `i`.
    let default_report = format_keys_report(&RuntimeKeymap::new_default(), &[]);
    assert!(
        default_report.contains("say           i           i"),
        "default --keys:\n{default_report}"
    );

    // Rebind `say` to `j`: `j`/`ㅓ` enter Say, old `i`/`ㅑ` do not, and placeholder shows `j`.
    let rebound = RuntimeKeymap::from_overrides(&overrides(&[("say", "j")]));
    assert!(rebound.notices.is_empty(), "notices: {:?}", rebound.notices);
    let t0 = Instant::now();
    let mut st = make_say_state();
    st.set_keymap(rebound.keymap);

    let buf_unfocused = render_to_buffer(&mut st, 80, 24);
    assert!(
        buffer_to_text(&buf_unfocused)
            .contains("j  Type what you want to say in Korean, Enter to translate"),
        "{}",
        buffer_to_text(&buf_unfocused)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('i')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅑ')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Char('j')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Say);
    let _ = st.handle_key(press(KeyCode::Esc), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Char('ㅓ')), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.live_focus(), LiveFocus::Say);

    // Conflicts: say=n (default Notes), notes=i (default Say), say=q (Quit), say=1 (Copy),
    // record=Ctrl+U (fixed LiveSay Clear), pairwise say=F12 + clear=F12.
    let c1 = RuntimeKeymap::from_overrides(&overrides(&[("say", "n")]));
    assert!(
        c1.notices
            .contains(&"Key setting ignored: say = \"n\" (already used by Notes)".to_string()),
        "{:?}",
        c1.notices
    );
    let c2 = RuntimeKeymap::from_overrides(&overrides(&[("notes", "i")]));
    assert!(
        c2.notices
            .contains(&"Key setting ignored: notes = \"i\" (already used by Say)".to_string()),
        "{:?}",
        c2.notices
    );
    let c3 = RuntimeKeymap::from_overrides(&overrides(&[("say", "q"), ("record", "Ctrl+U")]));
    assert!(
        c3.notices
            .contains(&"Key setting ignored: say = \"q\" (already used by Quit)".to_string()),
        "{:?}",
        c3.notices
    );
    assert!(
        c3.notices.contains(
            &"Key setting ignored: record = \"Ctrl+U\" (already used by Clear)".to_string()
        ),
        "{:?}",
        c3.notices
    );
    let pair = RuntimeKeymap::from_overrides(&overrides(&[("say", "F12"), ("clear", "F12")]));
    assert_eq!(pair.notices.len(), 2, "{:?}", pair.notices);

    // Valid swap between `say` and `notes`.
    let swap = RuntimeKeymap::from_overrides(&overrides(&[("say", "n"), ("notes", "i")]));
    assert!(swap.notices.is_empty(), "{:?}", swap.notices);
    assert_eq!(swap.keymap.active_key_label(RebindableAction::Say), "n");
    assert_eq!(swap.keymap.active_key_label(RebindableAction::Notes), "i");

    // Headless `rtt --keys` binary output includes `say`.
    let dir = std::env::temp_dir().join(format!("rtt-w3-say-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = Command::new(env!("CARGO_BIN_EXE_rtt"))
        .arg("--keys")
        .env("RTT_DATA_DIR", &dir)
        .output()
        .expect("run rtt --keys");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("say           i           i"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================================
// 8. Live before/after screen capture check (default off vs enabled on)
// ============================================================================

#[test]
fn w3_say_live_captures_before_and_after_at_120x30_and_80x24() {
    let t0 = Instant::now();
    let entries = vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(1_795_703_520_000),
            source: "Can we move the release check to tomorrow morning?".to_string(),
            translation: Some("내일 오전으로 릴리스 점검을 옮겨도 될까?".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(1_795_703_535_000),
            source: "Sure, I will share the updated checklist tonight.".to_string(),
            translation: Some("좋아, 오늘 밤에 수정된 체크리스트 공유할게.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: Some(Lang::En),
            speaker_label: None,
        },
    ];

    for (w, h) in [(120u16, 30u16), (80u16, 24u16)] {
        let mut before = make_say_state();
        before.set_say_pane_enabled(false);
        before.apply_update(UiUpdate::HistoryLoaded(entries.clone()));
        let before_txt = buffer_to_text(&render_to_buffer(&mut before, w, h));
        assert!(!before_txt.contains(" Say · "), "{before_txt}");

        let mut after = make_say_state();
        after.apply_update(UiUpdate::HistoryLoaded(entries.clone()));
        let _ = after.handle_key(press(KeyCode::Char('i')), t0);
        type_str(&mut after, "오전 10시에 잠깐 볼 수 있을까?", t0);
        let _ = after.handle_key(press(KeyCode::Enter), t0);
        after.apply_update(UiUpdate::Compose {
            id: ComposeId(1),
            state: ComposeState::Done {
                text: "Could we meet briefly at 10 AM?".to_string(),
                target: Lang::En,
            },
        });
        type_str(&mut after, "지금 화면 공유할게", t0);
        let after_txt = buffer_to_text(&render_to_buffer(&mut after, w, h));
        assert!(
            after_txt.contains(" Say · Korean → English "),
            "{after_txt}"
        );
        assert!(
            after_txt.contains("Could we meet briefly at 10 AM?"),
            "{after_txt}"
        );
        assert!(after_txt.contains("› 지금 화면 공유할게"), "{after_txt}");

        if std::env::var_os("RTT_PRINT_SAY_CAPTURES").is_some() {
            println!("=== BEFORE {w}x{h} ===\n{before_txt}\n");
            println!("=== AFTER {w}x{h} ===\n{after_txt}\n");
        }
    }
}
