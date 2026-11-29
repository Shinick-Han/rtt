//! M2 integration tests for user-configurable key bindings (`tui.json` `"keys"`)
//! and the `rtt --keys` CLI option (`docs/split-plan.md` sections 5 & 8).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;
use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Terminal;
use rtt_core::{CaptionLocale, Lang, UiCommand};
use rtt_runtime::app::{load_tui_config, parse_tui_config_str};
use rtt_session_core::{
    CaptionLocaleState, LanguageStatus, MicCaptionsState, MicMode, SessionCommand, SessionUpdate,
};
use rtt_tui::{
    display_width, format_keys_for_data_dir, korean_jamo_for_ascii_letter, render_tui, ActiveTab,
    BoldCurrentRenderer, HitTarget, RebindableAction, RuntimeKeymap, TuiAction, TuiState,
};
use time::UtcOffset;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn shift_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::SHIFT)
}

fn ctrl_key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn render_buf(state: &mut TuiState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw tui");
    terminal.backend().buffer().clone()
}

fn row_text(buf: &Buffer, y: u16) -> String {
    let mut row = String::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        row.push_str(sym);
        x = x.saturating_add(w);
    }
    row.trim_end().to_string()
}

fn buffer_text(buf: &Buffer) -> String {
    (0..buf.area.height)
        .map(|y| row_text(buf, y))
        .collect::<Vec<_>>()
        .join("\n")
}

fn click_at(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction) {
    let down = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };
    state.handle_mouse(down, now)
}

fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn m2_key_spec_parsing_valid_invalid_and_tui_config_resilience() {
    // All four supported syntaxes (case-insensitive): F1..F12, Shift+F1..Shift+F12, Ctrl+<letter>, single letter/digit.
    let valid = RuntimeKeymap::from_overrides(&overrides(&[
        ("record", "shift+f2"),
        ("mode", "F11"),
        ("new_session", "shift+f12"),
        ("summary", "f12"),
        ("mic", "SHIFT+F9"),
        ("language", "f1"),
        ("settings", "shift+f1"),
        ("clear", "ctrl+k"),
        ("notes", "J"),
        ("reply", "7"),
    ]));
    assert!(
        valid.notices.is_empty(),
        "unexpected notices: {:?}",
        valid.notices
    );
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::Record),
        "Shift+F2"
    );
    assert_eq!(valid.keymap.active_key_label(RebindableAction::Mode), "F11");
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::NewSession),
        "Shift+F12"
    );
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::Summary),
        "F12"
    );
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::Mic),
        "Shift+F9"
    );
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::Language),
        "F1"
    );
    assert_eq!(
        valid.keymap.active_key_label(RebindableAction::Clear),
        "Ctrl+K"
    );
    assert_eq!(valid.keymap.active_key_label(RebindableAction::Notes), "j");
    assert_eq!(valid.keymap.active_key_label(RebindableAction::Reply), "7");

    // Explicit default "Enter" for reply is accepted with no notice.
    let reply_enter = RuntimeKeymap::from_overrides(&overrides(&[("reply", "enter")]));
    assert!(reply_enter.notices.is_empty());
    assert_eq!(
        reply_enter.keymap.active_key_label(RebindableAction::Reply),
        "Enter"
    );

    // Unsupported specs and unknown action produce exact notice formats.
    let invalid = RuntimeKeymap::from_overrides(&overrides(&[
        ("foo", "F12"),
        ("clear", "Ctrl+Alt+K"),
        ("notes", "F0"),
        ("summary", "F13"),
        ("mode", "F01"),
        ("mic", "Ctrl+1"),
        ("record", "ab"),
        ("language", ""),
        ("reply", "Shift+K"),
    ]));
    assert!(invalid
        .notices
        .contains(&"Key setting ignored: foo (unknown action)".to_string()));
    assert!(invalid
        .notices
        .contains(&"Key setting ignored: clear = \"Ctrl+Alt+K\" (unsupported key)".to_string()));
    assert_eq!(invalid.notices.len(), 9, "notices: {:?}", invalid.notices);
    for action in RebindableAction::ALL {
        assert_eq!(
            invalid.keymap.active_key_label(action),
            action.default_key()
        );
    }

    // tui.json parsing: valid entries kept, non-string entry ignored with notice, unknown top-level keys preserved.
    let parsed = parse_tui_config_str(
        r#"{
            "unknown_top_level": 42,
            "notes_pane": false,
            "keys": {
                "summary": "F12",
                "clear": 123,
                "notes": "j"
            }
        }"#,
    );
    assert!(!parsed.config.notes_pane);
    assert_eq!(
        parsed.config.keys.get("summary").map(String::as_str),
        Some("F12")
    );
    assert_eq!(
        parsed.config.keys.get("notes").map(String::as_str),
        Some("j")
    );
    assert!(!parsed.config.keys.contains_key("clear"));
    assert_eq!(
        parsed.notices,
        vec!["Key setting ignored: clear (expected a string)".to_string()]
    );

    // Non-object "keys" reports invalid field notice without crashing.
    let bad_keys = parse_tui_config_str(r#"{ "keys": ["F12"] }"#);
    assert!(bad_keys.config.keys.is_empty());
    assert_eq!(
        bad_keys.notices,
        vec!["Invalid 'keys' value in tui.json; using default.".to_string()]
    );
}

#[test]
fn m2_collision_checks_fixed_bindings_pairwise_swaps_and_chains() {
    // Fixed bindings: Tab, Ctrl+C, q, Copy(1), Sessions File(F7) for global summary.
    let fixed = RuntimeKeymap::from_overrides(&overrides(&[
        ("summary", "Tab"),
        ("clear", "Ctrl+C"),
        ("notes", "q"),
        ("language", "1"),
        ("record", "F7"),
    ]));
    assert!(
        fixed.notices.contains(
            &"Key setting ignored: summary = \"Tab\" (already used by Next tab)".to_string()
        ),
        "notices: {:?}",
        fixed.notices
    );
    assert!(
        fixed.notices.contains(
            &"Key setting ignored: clear = \"Ctrl+C\" (already used by Copy)".to_string()
        ),
        "notices: {:?}",
        fixed.notices
    );
    assert!(
        fixed
            .notices
            .contains(&"Key setting ignored: notes = \"q\" (already used by Quit)".to_string()),
        "notices: {:?}",
        fixed.notices
    );
    assert!(
        fixed
            .notices
            .contains(&"Key setting ignored: language = \"1\" (already used by Copy)".to_string()),
        "notices: {:?}",
        fixed.notices
    );
    assert!(
        fixed
            .notices
            .contains(&"Key setting ignored: record = \"F7\" (already used by File)".to_string()),
        "notices: {:?}",
        fixed.notices
    );

    // Live-only action CAN use F7 because it is not active in Sessions.
    let live_f7 = RuntimeKeymap::from_overrides(&overrides(&[("notes", "F7")]));
    assert!(live_f7.notices.is_empty(), "notices: {:?}", live_f7.notices);
    assert_eq!(
        live_f7.keymap.active_key_label(RebindableAction::Notes),
        "F7"
    );

    // Pairwise conflict between two user overrides: BOTH ignored.
    let pair = RuntimeKeymap::from_overrides(&overrides(&[("summary", "F12"), ("clear", "F12")]));
    assert_eq!(pair.notices.len(), 2, "notices: {:?}", pair.notices);
    assert!(pair
        .notices
        .contains(&"Key setting ignored: clear = \"F12\" (conflicts with summary)".to_string()));
    assert!(pair
        .notices
        .contains(&"Key setting ignored: summary = \"F12\" (conflicts with clear)".to_string()));
    assert_eq!(
        pair.keymap.active_key_label(RebindableAction::Summary),
        "F8"
    );
    assert_eq!(
        pair.keymap.active_key_label(RebindableAction::Clear),
        "Ctrl+L"
    );

    // Valid swap between two rebindable actions succeeds cleanly.
    let swap = RuntimeKeymap::from_overrides(&overrides(&[("summary", "F9"), ("mic", "F8")]));
    assert!(swap.notices.is_empty(), "notices: {:?}", swap.notices);
    assert_eq!(
        swap.keymap.active_key_label(RebindableAction::Summary),
        "F9"
    );
    assert_eq!(swap.keymap.active_key_label(RebindableAction::Mic), "F8");

    // Cascading rejection: mic="Tab" fails -> mic stays F9 -> summary="F9" fails as already used by Mic.
    let cascade = RuntimeKeymap::from_overrides(&overrides(&[("summary", "F9"), ("mic", "Tab")]));
    assert!(cascade
        .notices
        .contains(&"Key setting ignored: mic = \"Tab\" (already used by Next tab)".to_string()));
    assert!(cascade
        .notices
        .contains(&"Key setting ignored: summary = \"F9\" (already used by Mic)".to_string()));
    assert_eq!(
        cascade.keymap.active_key_label(RebindableAction::Summary),
        "F8"
    );
    assert_eq!(cascade.keymap.active_key_label(RebindableAction::Mic), "F9");
}

#[test]
fn m2_korean_jamo_aliases_and_old_keys_disabled_after_rebind() {
    // Verify all 26 ASCII letters map to 26 distinct Korean 2-beolsik jamo.
    let mut seen = BTreeSet::new();
    for ch in 'a'..='z' {
        let jamo = korean_jamo_for_ascii_letter(ch).expect("letter has jamo");
        assert!(seen.insert(jamo), "duplicate jamo for {ch}: {jamo}");
        assert_eq!(
            korean_jamo_for_ascii_letter(ch.to_ascii_uppercase()),
            Some(jamo)
        );
    }
    assert_eq!(seen.len(), 26);
    assert_eq!(korean_jamo_for_ascii_letter('m'), Some('ㅡ'));
    assert_eq!(korean_jamo_for_ascii_letter('k'), Some('ㅏ'));
    assert_eq!(korean_jamo_for_ascii_letter('g'), Some('ㅎ'));
    assert_eq!(korean_jamo_for_ascii_letter('7'), None);

    let res = RuntimeKeymap::from_overrides(&overrides(&[
        ("summary", "F12"),
        ("clear", "Ctrl+K"),
        ("notes", "j"),
        ("reply", "g"),
    ]));
    assert!(res.notices.is_empty(), "notices: {:?}", res.notices);

    let t0 = Instant::now();
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_keymap(res.keymap);

    // 1. Old keys and old jamo aliases no longer trigger rebound actions.
    assert_eq!(
        state.handle_key(key(KeyCode::F(8)), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(ctrl_key('l'), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(ctrl_key('ㅣ'), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Char('n')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Char('ㅜ')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Enter), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Char(' ')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Char('r')), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        state.handle_key(key(KeyCode::Char('ㄱ')), t0),
        (false, TuiAction::None)
    );

    // 2. Rebound keys + new Korean 2-beolsik jamo aliases trigger the exact actions.
    let (_, act_summary) = state.handle_key(key(KeyCode::F(12)), t0);
    assert_eq!(act_summary, TuiAction::Command(UiCommand::RequestSummary));

    let (_, act_clear_ascii) = state.handle_key(ctrl_key('k'), t0);
    assert!(matches!(
        act_clear_ascii,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));

    let (_, act_clear_jamo) = state.handle_key(ctrl_key('ㅏ'), t0);
    assert!(matches!(
        act_clear_jamo,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));

    let was_shown = state.notes_pane();
    let (changed_j, _) = state.handle_key(key(KeyCode::Char('j')), t0);
    assert!(changed_j);
    assert_eq!(state.notes_pane(), !was_shown);

    let (changed_jamo, _) = state.handle_key(key(KeyCode::Char('ㅓ')), t0);
    assert!(changed_jamo);
    assert_eq!(state.notes_pane(), was_shown);

    let (_, act_reply_ascii) = state.handle_key(key(KeyCode::Char('g')), t0);
    assert_eq!(act_reply_ascii, TuiAction::Command(UiCommand::RequestReply));

    let (_, act_reply_jamo) = state.handle_key(key(KeyCode::Char('ㅎ')), t0);
    assert_eq!(act_reply_jamo, TuiAction::Command(UiCommand::RequestReply));
}

#[test]
fn m2_rebound_hints_clicks_status_bar_and_empty_prompts_follow_single_binding() {
    let res = RuntimeKeymap::from_overrides(&overrides(&[
        ("record", "Shift+F2"),
        ("mode", "F11"),
        ("summary", "F12"),
        ("mic", "Shift+F9"),
        ("language", "F1"),
        ("settings", "Shift+F1"),
        ("clear", "Ctrl+K"),
        ("notes", "j"),
    ]));
    assert!(res.notices.is_empty(), "notices: {:?}", res.notices);

    let t0 = Instant::now();
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_keymap(res.keymap);
    state.apply_session_update(SessionUpdate::Mic {
        mode: MicMode::Record,
        captions: MicCaptionsState::Off,
    });
    state.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    let mut status = state.settings_status().clone();
    status.notes_enabled = false;
    state.set_settings_status(status);

    // Wide 120x30: shows all Live hints with rebound keys + notes disabled prompt with F12.
    let buf_wide = render_buf(&mut state, 120, 30);
    let border_wide = row_text(&buf_wide, 28);
    assert!(
        border_wide.contains("Shift+F2 Record"),
        "got: {border_wide}"
    );
    assert!(border_wide.contains("Shift+F9 Mic"), "got: {border_wide}");
    assert!(border_wide.contains("F1 Lang"), "got: {border_wide}");
    assert!(border_wide.contains("Ctrl+K Clear"), "got: {border_wide}");
    assert!(border_wide.contains("F12 Summary"), "got: {border_wide}");
    assert!(border_wide.contains("j Notes"), "got: {border_wide}");
    assert!(!border_wide.contains("F8 Summary"), "got: {border_wide}");
    assert!(!border_wide.contains("Ctrl+L Clear"), "got: {border_wide}");

    // Clicking bottom-border hint buttons fires the rebound actions identically to keyboard.
    let key_hits: Vec<_> = state
        .hit_map()
        .entries()
        .iter()
        .copied()
        .filter(|(r, t)| r.y == 28 && matches!(t, HitTarget::Key(_) | HitTarget::KeyWith(_, _)))
        .collect();
    assert!(
        key_hits
            .iter()
            .any(|(_, t)| *t == HitTarget::Key(KeyCode::F(12))),
        "expected F12 hit target in bottom border: {key_hits:?}"
    );
    assert!(
        key_hits
            .iter()
            .any(|(_, t)| *t == HitTarget::KeyWith(KeyCode::Char('k'), KeyModifiers::CONTROL)),
        "expected Ctrl+K hit target in bottom border: {key_hits:?}"
    );
    assert!(
        key_hits
            .iter()
            .any(|(_, t)| *t == HitTarget::Key(KeyCode::Char('j'))),
        "expected 'j' hit target in bottom border: {key_hits:?}"
    );

    let (summary_rect, _) = key_hits
        .iter()
        .find(|(_, t)| *t == HitTarget::Key(KeyCode::F(12)))
        .copied()
        .unwrap();
    let (_, click_summary) = click_at(&mut state, summary_rect.x + 1, summary_rect.y, t0);
    assert_eq!(click_summary, TuiAction::Command(UiCommand::RequestSummary));

    // Clicking F12 Summary revealed the notes pane even with live notes off; empty copy shows F12.
    let buf_with_notes = render_buf(&mut state, 120, 30);
    let full_with_notes = buffer_text(&buf_with_notes);
    assert!(
        full_with_notes.contains("Live notes are off. Press F12 for a summary."),
        "expected rebound summary key in notes empty prompt:\n{full_with_notes}"
    );

    // Verify status-bar clicks use rebound mode(F11), mic(Shift+F9), lang(F1).
    let status_hits: Vec<_> = state
        .hit_map()
        .entries()
        .iter()
        .copied()
        .filter(|(r, _)| r.y == 29)
        .collect();
    let (mode_rect, _) = status_hits
        .iter()
        .find(|(_, t)| *t == HitTarget::Key(KeyCode::F(11)))
        .copied()
        .expect("status bar Mode hit should use rebound F11");
    let (_, click_mode) = click_at(&mut state, mode_rect.x, mode_rect.y, t0);
    assert_eq!(click_mode, TuiAction::Session(SessionCommand::CycleMode));

    let (mic_rect, _) = status_hits
        .iter()
        .find(|(_, t)| *t == HitTarget::KeyWith(KeyCode::F(9), KeyModifiers::SHIFT))
        .copied()
        .expect("status bar Mic hit should use rebound Shift+F9");
    let (_, click_mic) = click_at(&mut state, mic_rect.x, mic_rect.y, t0);
    assert_eq!(click_mic, TuiAction::Session(SessionCommand::CycleMic));

    let (lang_rect, _) = status_hits
        .iter()
        .find(|(_, t)| *t == HitTarget::Key(KeyCode::F(1)))
        .copied()
        .expect("status bar Lang hit should use rebound F1");
    let (changed_lang, _) = click_at(&mut state, lang_rect.x, lang_rect.y, t0);
    assert!(changed_lang);
    assert!(state.is_lang_panel_open());

    // Close lang panel and switch to Sessions tab: empty sessions copy uses rebound Shift+F2.
    let _ = state.handle_key(key(KeyCode::Esc), t0);
    state.set_active_tab(ActiveTab::Sessions);
    let sess_buf = render_buf(&mut state, 80, 24);
    let sess_text = buffer_text(&sess_buf);
    assert!(
        sess_text.contains("No sessions · Shift+F2 Record · F7 Open file"),
        "expected rebound record key in empty sessions prompt:\n{sess_text}"
    );
    let (_, rec_act) = state.handle_key(shift_key(KeyCode::F(2)), t0);
    assert_eq!(rec_act, TuiAction::Session(SessionCommand::ToggleRecording));
    assert_eq!(
        state.handle_key(key(KeyCode::F(2)), t0),
        (false, TuiAction::None)
    );
}

#[test]
fn m2_custom_example_hint_bar_shrinks_cleanly_at_80x24_and_52x16() {
    let res = RuntimeKeymap::from_overrides(&overrides(&[
        ("summary", "F12"),
        ("clear", "Ctrl+K"),
        ("notes", "j"),
    ]));
    assert!(res.notices.is_empty());

    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_keymap(res.keymap);

    let buf_80 = render_buf(&mut state, 80, 24);
    let border_80 = row_text(&buf_80, 22);
    assert!(
        border_80.contains("Ctrl+K Clear"),
        "80x24 border: {border_80}"
    );
    assert!(!border_80.contains("Ctrl+L"), "80x24 border: {border_80}");

    let buf_52 = render_buf(&mut state, 52, 16);
    let border_52 = row_text(&buf_52, 14);
    assert!(
        border_52.contains("Enter Reply"),
        "52x16 border: {border_52}"
    );
    assert!(border_52.contains("F2 Record"), "52x16 border: {border_52}");
    assert!(
        !border_52.contains("Ctrl+K"),
        "52x16 must drop Clear first: {border_52}"
    );

    if std::env::var_os("RTT_PRINT_M2_HINTS").is_some() {
        let buf_120 = render_buf(&mut state, 120, 30);
        println!("120x30: {}", row_text(&buf_120, 28));
        println!("80x24:  {border_80}");
        println!("52x16:  {border_52}");
    }
}

#[test]
fn m2_cli_keys_flag_runs_headless_without_tty_and_reports_overrides_and_notices() {
    let dir = std::env::temp_dir().join(format!(
        "rtt-m2-keys-cli-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");

    // 1. No tui.json -> defaults, zero Notices section, exit 0 without TTY.
    let bin = env!("CARGO_BIN_EXE_rtt");
    let out_default = Command::new(bin)
        .arg("--keys")
        .env("RTT_DATA_DIR", &dir)
        .output()
        .expect("run rtt --keys");
    assert!(
        out_default.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_default.stderr)
    );
    let stdout_default = String::from_utf8_lossy(&out_default.stdout);
    assert!(stdout_default.contains("record"), "got:\n{stdout_default}");
    assert!(stdout_default.contains("F2"), "got:\n{stdout_default}");
    assert!(stdout_default.contains("summary"), "got:\n{stdout_default}");
    assert!(stdout_default.contains("F8"), "got:\n{stdout_default}");
    assert!(
        !stdout_default.contains("Notices:"),
        "got:\n{stdout_default}"
    );
    assert_eq!(stdout_default, format_keys_for_data_dir(&dir));

    // 2. Custom tui.json with valid overrides + invalid/conflicting entries.
    fs::write(
        dir.join("tui.json"),
        r#"{
            "keys": {
                "summary": "F12",
                "clear": "Ctrl+K",
                "notes": "j",
                "foo": "F1",
                "mode": "Tab",
                "mic": "Ctrl+Alt+K",
                "record": 123
            }
        }"#,
    )
    .expect("write tui.json");

    let loaded = load_tui_config(&dir);
    assert_eq!(
        loaded.config.keys.get("summary").map(String::as_str),
        Some("F12")
    );

    let out_custom = Command::new(bin)
        .arg("--keys")
        .env("RTT_DATA_DIR", &dir)
        .output()
        .expect("run rtt --keys custom");
    assert!(out_custom.status.success());
    let stdout_custom = String::from_utf8_lossy(&out_custom.stdout);
    assert!(
        stdout_custom.contains("summary       F12         F8"),
        "got:\n{stdout_custom}"
    );
    assert!(
        stdout_custom.contains("clear         Ctrl+K      Ctrl+L"),
        "got:\n{stdout_custom}"
    );
    assert!(
        stdout_custom.contains("notes         j           n"),
        "got:\n{stdout_custom}"
    );
    assert!(stdout_custom.contains("Notices:"), "got:\n{stdout_custom}");
    assert!(
        stdout_custom.contains("Key setting ignored: record (expected a string)"),
        "got:\n{stdout_custom}"
    );
    assert!(
        stdout_custom.contains("Key setting ignored: foo (unknown action)"),
        "got:\n{stdout_custom}"
    );
    assert!(
        stdout_custom.contains("Key setting ignored: mode = \"Tab\" (already used by Next tab)"),
        "got:\n{stdout_custom}"
    );
    assert!(
        stdout_custom.contains("Key setting ignored: mic = \"Ctrl+Alt+K\" (unsupported key)"),
        "got:\n{stdout_custom}"
    );

    // 3. --help mentions --keys.
    let out_help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run rtt --help");
    assert!(out_help.status.success());
    let stdout_help = String::from_utf8_lossy(&out_help.stdout);
    assert!(
        stdout_help.contains("--keys"),
        "help missing --keys:\n{stdout_help}"
    );

    let _ = fs::remove_dir_all(&dir);
}
