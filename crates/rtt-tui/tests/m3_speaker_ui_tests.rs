//! M3 speaker voices UI tests: turn-change speaker headers, the `p` naming popup and the
//! `Speaker voices` Settings toggle (headless `TestBackend`, no windows or sound).

use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use rtt_core::{
    EntryState, LogEntry, SentenceId, Speaker, SpeakerSummary, Timestamp, UiCommand, UiUpdate,
};
use rtt_tui::{display_width, render_tui, BoldCurrentRenderer, SettingsRow, TuiAction, TuiState};
use time::UtcOffset;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn render_text(state: &mut TuiState, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal
        .draw(|frame| render_tui(frame, state, &BoldCurrentRenderer))
        .expect("draw tui");
    buffer_text(terminal.backend().buffer())
}

fn buffer_text(buf: &Buffer) -> String {
    let mut lines = Vec::new();
    for y in 0..buf.area.height {
        let mut row = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            row.push_str(sym);
            x = x.saturating_add(display_width(sym).max(1) as u16);
        }
        lines.push(row);
    }
    lines.join("\n")
}

/// Rendered lines whose only content (inside the frame) is exactly `label`.
fn header_count(text: &str, label: &str) -> usize {
    text.lines()
        .filter(|line| line.trim_matches(|c: char| c == '│' || c.is_whitespace()) == label)
        .count()
}

fn entry(id: u64, speaker: Speaker, label: Option<&str>, text: &str) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
        source: text.to_string(),
        translation: Some(format!("{text} (t)")),
        state: EntryState::Done,
        speaker: Some(speaker),
        lang: None,
        speaker_label: label.map(str::to_string),
    }
}

fn speaker(cluster_id: u32, label: &str, tentative: bool, sample: &str) -> SpeakerSummary {
    SpeakerSummary {
        cluster_id,
        label: label.to_string(),
        tentative,
        sample_text: sample.to_string(),
    }
}

#[test]
fn m3_speaker_header_prints_once_per_turn_change() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        entry(1, Speaker::Them, Some("Speaker 1"), "First point"),
        entry(2, Speaker::Them, Some("Speaker 1"), "Same speaker again"),
        entry(3, Speaker::Them, Some("Alice?"), "Alice joins"),
        entry(4, Speaker::Me, None, "My answer"),
        entry(5, Speaker::Them, Some("Speaker 1"), "Back to speaker one"),
    ]));
    let text = render_text(&mut st, 100, 60);
    assert!(text.contains("First point"), "{text}");
    assert!(text.contains("Back to speaker one"), "{text}");
    assert_eq!(header_count(&text, "Speaker 1"), 2, "{text}");
    assert_eq!(header_count(&text, "Alice?"), 1, "{text}");

    // A row continuing the same speaker adds no header.
    st.apply_update(UiUpdate::EntryUpsert(entry(
        6,
        Speaker::Them,
        Some("Speaker 1"),
        "Still speaker one",
    )));
    let text = render_text(&mut st, 100, 60);
    assert!(text.contains("First point"), "{text}");
    assert!(text.contains("Still speaker one"), "{text}");
    assert_eq!(header_count(&text, "Speaker 1"), 2, "{text}");
}

#[test]
fn m3_p_without_speakers_shows_notice_instead_of_popup() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let _ = st.handle_key(press(KeyCode::Char('p')), Instant::now());
    let text = render_text(&mut st, 100, 30);
    assert!(text.contains("No remote speakers detected yet."), "{text}");
    assert!(!text.contains("Name speaker"), "{text}");
}

#[test]
fn m3_p_popup_prefills_tentative_name_and_enter_sends_rename() {
    let t0 = Instant::now();
    let mut st = TuiState::new(UtcOffset::UTC);
    st.apply_update(UiUpdate::Speakers(vec![
        speaker(2, "Alice?", true, "Can we ship on Friday?"),
        speaker(1, "Speaker 1", false, "Sounds good."),
    ]));

    // p -> Enter confirms the tentative match in two keystrokes.
    let _ = st.handle_key(press(KeyCode::Char('p')), t0);
    let text = render_text(&mut st, 100, 30);
    assert!(text.contains("Name speaker"), "{text}");
    assert!(text.contains("> Alice?"), "{text}");
    assert!(text.contains("\"Can we ship on Friday?\""), "{text}");
    assert!(text.contains("Name: Alice "), "{text}");
    assert!(
        text.contains("Up/Down select · Enter save · Esc cancel"),
        "{text}"
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Command(UiCommand::RenameSpeaker {
                cluster_id: 2,
                name: "Alice".to_string(),
            })
        )
    );
    assert!(!render_text(&mut st, 100, 30).contains("Name speaker"));

    // Down selects a non-tentative speaker with an empty input; typing names it.
    let _ = st.handle_key(press(KeyCode::Char('p')), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    let text = render_text(&mut st, 100, 30);
    assert!(text.contains("> Speaker 1"), "{text}");
    assert!(!text.contains("Name: Alice"), "{text}");
    for ch in "Bob".chars() {
        let _ = st.handle_key(press(KeyCode::Char(ch)), t0);
    }
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (
            true,
            TuiAction::Command(UiCommand::RenameSpeaker {
                cluster_id: 1,
                name: "Bob".to_string(),
            })
        )
    );

    // An empty name cancels; Esc closes without a command.
    let _ = st.handle_key(press(KeyCode::Char('p')), t0);
    let _ = st.handle_key(press(KeyCode::Down), t0);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (true, TuiAction::None)
    );
    let _ = st.handle_key(press(KeyCode::Char('p')), t0);
    assert_eq!(st.handle_key(press(KeyCode::Esc), t0).1, TuiAction::None);
    assert!(!render_text(&mut st, 100, 30).contains("Name speaker"));
}

#[test]
fn m3_settings_speaker_voices_toggle_saves_for_next_launch() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_speaker_voices(true, true);
    st.open_settings();
    st.settings_tab_mut().selected_row = SettingsRow::SpeakerVoices;
    let text = render_text(&mut st, 100, 30);
    assert!(text.contains("Speaker voices      On"), "{text}");
    assert!(!text.contains("(next launch)"), "{text}");

    let _ = st.handle_key(press(KeyCode::Enter), Instant::now());
    let text = render_text(&mut st, 100, 30);
    assert!(
        text.contains("Speaker voices      Off (next launch)"),
        "{text}"
    );
    assert_eq!(st.take_pending_speaker_voices_save(), Some(false));
    assert_eq!(st.take_pending_speaker_voices_save(), None);
}
