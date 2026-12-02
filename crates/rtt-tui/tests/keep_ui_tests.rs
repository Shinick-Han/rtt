//! M1 tests for W1 keep features: older history scrollback, previous note display,
//! `Ctrl+S` Live save panel (without Selection row), and `save` key rebinding (`docs/keep-plan.md` 3.3, 3.4, 6).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use rtt_core::{
    CaptionLocale, ComposeId, ComposeState, EntryState, ExportState, Keynote, Lang, LogEntry,
    NoteId, NotesView, ReviewState, SaveOutcome, SaveRange, SentenceId, Speaker, SummaryState,
    Timestamp, UiCommand, UiUpdate,
};
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use rtt_tui::{
    display_width, format_keys_report, render_tui, BoldCurrentRenderer, RebindableAction,
    RuntimeKeymap, SelectablePane, Theme, TuiAction, TuiState, HISTORY_EARLIER_DIVIDER,
    HISTORY_LOADING_TEXT, HISTORY_START_TEXT, NOTES_EXPORT_LOCAL_TEXT, OLDER_HISTORY_PAGE_LIMIT,
    SAVE_EMPTY_TEXT,
};
use rtt_uicommon::history::MAX_HISTORY_ENTRIES;
use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn ts_utc(year: i32, month: Month, day: u8, h: u8, m: u8, s: u8) -> Timestamp {
    let dt = PrimitiveDateTime::new(
        Date::from_calendar_date(year, month, day).expect("valid date"),
        Time::from_hms(h, m, s).expect("valid time"),
    )
    .assume_utc();
    Timestamp::from_millis((dt.unix_timestamp_nanos() / 1_000_000) as i64)
}

fn mk_entry_at(id: u64, at: Timestamp, src: &str, ko: &str) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at,
        source: src.to_string(),
        translation: Some(ko.to_string()),
        state: EntryState::Done,
        speaker: None,
        lang: None,
        speaker_label: None,
    }
}

fn mk_dialogue_entry(
    id: u64,
    at: Timestamp,
    speaker: Speaker,
    src: &str,
    ko: Option<&str>,
) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at,
        source: src.to_string(),
        translation: ko.map(str::to_string),
        state: EntryState::Done,
        speaker: Some(speaker),
        lang: None,
        speaker_label: None,
    }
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

/// Extracts the inner framed text columns (`x = 2..width-2`), excluding borders and the scrollbar column.
fn content_row_text(buf: &Buffer, y: u16) -> String {
    let mut row = String::new();
    let end_x = buf.area.width.saturating_sub(2);
    let mut x = 2u16;
    while x < end_x {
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

fn find_text(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buf.area.height {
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
        if let Some(byte_pos) = line.find(needle) {
            let char_idx = line[..byte_pos].chars().count();
            if let Some(&col) = cell_xs.get(char_idx) {
                return Some((col, y));
            }
        }
    }
    None
}

fn click_at(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction) {
    state.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        now,
    )
}

fn wheel_at(state: &mut TuiState, x: u16, y: u16, down: bool, now: Instant) -> (bool, TuiAction) {
    state.handle_mouse(
        MouseEvent {
            kind: if down {
                MouseEventKind::ScrollDown
            } else {
                MouseEventKind::ScrollUp
            },
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        },
        now,
    )
}

fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn w1_scroll_top_requests_older_once_pins_visible_line_and_shows_loading_and_start() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    let t0 = Instant::now();

    // Load 12 entries from Nov 29 afternoon (enough to overflow an 80x16 viewport).
    let base = ts_utc(2026, Month::November, 29, 14, 0, 0).as_millis();
    let initial: Vec<LogEntry> = (1..=12)
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(base + (i as i64) * 10_000),
                &format!("Current sentence number {i:02} with enough text to test anchoring."),
                &format!("현재 문장 {i:02}번입니다."),
            )
        })
        .collect();
    let first_initial_at = initial[0].at;
    st.apply_update(UiUpdate::HistoryLoaded(initial));

    let _ = render_buf(&mut st, 80, 16);

    // Scroll all the way to the top (row 0 = "현재 문장 01번입니다.").
    for _ in 0..10 {
        let (_, act) = st.handle_key(press(KeyCode::PageUp), t0);
        if matches!(act, TuiAction::Command(_)) {
            break;
        }
    }
    // Reset to verify exact top line before requesting older history.
    let mut st_clean = TuiState::new(UtcOffset::UTC);
    st_clean.set_notes_pane(false);
    st_clean.set_say_pane_enabled(false);
    let initial2: Vec<LogEntry> = (1..=12)
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(base + (i as i64) * 10_000),
                &format!("Current sentence number {i:02} with enough text to test anchoring."),
                &format!("현재 문장 {i:02}번입니다."),
            )
        })
        .collect();
    st_clean.apply_update(UiUpdate::HistoryLoaded(initial2));
    let _ = render_buf(&mut st_clean, 80, 16);

    // Scroll step-by-step until scroll_top hits 0 without overshooting.
    while st_clean.scroll_top() > 0 || st_clean.is_following() {
        let (_, act) = st_clean.handle_key(press(KeyCode::Up), t0);
        assert_eq!(act, TuiAction::None);
    }
    let buf_before = render_buf(&mut st_clean, 80, 16);
    let top_visible_before = content_row_text(&buf_before, 1);
    // Rows 1..13 are translation viewport; row 13 is the bottom timeline bar.
    let all_visible_before: Vec<String> =
        (1..13).map(|y| content_row_text(&buf_before, y)).collect();
    assert!(content_row_text(&buf_before, 13).contains("14:00"));
    assert!(
        top_visible_before.contains("현재 문장 01번입니다."),
        "expected row 1 to show first entry before loading older:\n{}",
        buffer_text(&buf_before)
    );
    assert!(!st_clean.is_loading_older_history());

    // One more Up at top sends LoadOlderHistory once.
    let (changed, act) = st_clean.handle_key(press(KeyCode::Up), t0);
    assert!(changed);
    assert_eq!(
        act,
        TuiAction::Command(UiCommand::LoadOlderHistory {
            before: first_initial_at,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
    );
    assert!(st_clean.is_loading_older_history());

    // Loading indicator renders muted at the top row.
    let buf_loading = render_buf(&mut st_clean, 80, 16);
    assert!(
        row_text(&buf_loading, 1).contains(HISTORY_LOADING_TEXT),
        "expected Loading earlier… at top:\n{}",
        buffer_text(&buf_loading)
    );
    let (lx, ly) = find_text(&buf_loading, HISTORY_LOADING_TEXT).expect("loading text");
    assert!(buf_loading[(lx, ly)].modifier.contains(Modifier::DIM));

    // Repeated Up, PgUp, and mouse WheelUp while loading do NOT resend LoadOlderHistory.
    assert_eq!(
        st_clean.handle_key(press(KeyCode::Up), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st_clean.handle_key(press(KeyCode::PageUp), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        wheel_at(&mut st_clean, 10, 4, false, t0),
        (false, TuiAction::None)
    );

    // Deliver 8 older entries (including same SentenceId(1..=8) from an earlier run on Nov 28!).
    let older_base = ts_utc(2026, Month::November, 28, 18, 0, 0).as_millis();
    let older: Vec<LogEntry> = (1..=8)
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(older_base + (i as i64) * 10_000),
                &format!(
                    "Older sentence {i:02} with a much longer English body that wraps across multiple lines in this viewport."
                ),
                &format!("이전 기록 문장 {i:02}번입니다."),
            )
        })
        .collect();
    let oldest_at = older[0].at;
    st_clean.apply_update(UiUpdate::HistoryOlder {
        entries: older,
        reached_start: false,
    });
    assert!(!st_clean.is_loading_older_history());
    assert!(!st_clean.has_reached_history_start());
    assert_eq!(st_clean.rows().len(), 20);

    // CRITICAL: After HistoryOlder is prepended, the viewed lines MUST NOT MOVE!
    let buf_after = render_buf(&mut st_clean, 80, 16);
    let top_visible_after = content_row_text(&buf_after, 1);
    let all_visible_after: Vec<String> = (1..13).map(|y| content_row_text(&buf_after, y)).collect();
    assert!(content_row_text(&buf_after, 13).contains("Nov 28"));
    assert_eq!(
        top_visible_after,
        top_visible_before,
        "top viewed line shifted after HistoryOlder!\nbefore:\n{}\nafter:\n{}",
        buffer_text(&buf_before),
        buffer_text(&buf_after)
    );
    assert_eq!(
        all_visible_after,
        all_visible_before,
        "viewport lines shifted after HistoryOlder!\nbefore:\n{}\nafter:\n{}",
        buffer_text(&buf_before),
        buffer_text(&buf_after)
    );
    assert!(st_clean.scroll_top() > 0);
    assert!(!st_clean.is_following());

    // Scroll up to top of the newly prepended Nov 28 entries.
    while st_clean.scroll_top() > 0 {
        let (_, act) = st_clean.handle_key(press(KeyCode::Up), t0);
        assert_eq!(act, TuiAction::None);
    }
    let buf_older_top = render_buf(&mut st_clean, 80, 16);
    assert!(
        buffer_text(&buf_older_top).contains("이전 기록 문장 01번입니다."),
        "expected older entry 01 at top:\n{}",
        buffer_text(&buf_older_top)
    );

    // Trigger next page via mouse WheelUp at top, and receive reached_start = true.
    let (wheel_changed, wheel_act) = wheel_at(&mut st_clean, 10, 4, false, t0);
    assert!(wheel_changed);
    assert_eq!(
        wheel_act,
        TuiAction::Command(UiCommand::LoadOlderHistory {
            before: oldest_at,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
    );
    st_clean.apply_update(UiUpdate::HistoryOlder {
        entries: Vec::new(),
        reached_start: true,
    });
    assert!(st_clean.has_reached_history_start());

    let buf_start = render_buf(&mut st_clean, 80, 16);
    assert!(
        row_text(&buf_start, 1).contains(HISTORY_START_TEXT),
        "expected Start of saved history at top:\n{}",
        buffer_text(&buf_start)
    );
    let (sx, sy) = find_text(&buf_start, HISTORY_START_TEXT).expect("start banner");
    assert!(buf_start[(sx, sy)].modifier.contains(Modifier::DIM));

    // Once reached_start is true, scrolling up further does NOT emit LoadOlderHistory.
    assert_eq!(
        st_clean.handle_key(press(KeyCode::Up), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st_clean.handle_key(press(KeyCode::PageUp), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        wheel_at(&mut st_clean, 10, 4, false, t0),
        (false, TuiAction::None)
    );
}

#[test]
fn w1_history_older_keeps_viewed_line_stationary_in_dialogue_mode_and_mid_scroll() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    let t0 = Instant::now();

    let base = ts_utc(2026, Month::November, 29, 15, 0, 0).as_millis();
    let initial: Vec<LogEntry> = (1..=10)
        .map(|i| {
            let speaker = if i % 2 == 0 {
                Speaker::Me
            } else {
                Speaker::Them
            };
            mk_dialogue_entry(
                i,
                Timestamp::from_millis(base + (i as i64) * 5_000),
                speaker,
                &format!("Dialogue line {i:02}."),
                Some(&format!("대화 줄 {i:02}.")),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(initial));
    let _ = render_buf(&mut st, 80, 16);

    // Scroll up partway (mid-page, not at top or bottom).
    for _ in 0..8 {
        let _ = st.handle_key(press(KeyCode::Up), t0);
    }
    let buf_before = render_buf(&mut st, 80, 16);
    // Rows 1..13 are dialogue viewport; row 13 is the bottom timeline bar.
    let visible_rows_before: Vec<String> =
        (1..13).map(|y| content_row_text(&buf_before, y)).collect();
    assert!(content_row_text(&buf_before, 13).contains("15:00"));

    let older_base = ts_utc(2026, Month::November, 28, 10, 0, 0).as_millis();
    let older: Vec<LogEntry> = (1..=6)
        .map(|i| {
            mk_dialogue_entry(
                i,
                Timestamp::from_millis(older_base + (i as i64) * 5_000),
                Speaker::Them,
                &format!("Earlier dialogue {i:02}."),
                Some(&format!("이전 대화 {i:02}.")),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryOlder {
        entries: older,
        reached_start: true,
    });

    let buf_after = render_buf(&mut st, 80, 16);
    let visible_rows_after: Vec<String> =
        (1..13).map(|y| content_row_text(&buf_after, y)).collect();
    assert!(content_row_text(&buf_after, 13).contains("Nov 28"));
    assert_eq!(
        visible_rows_after, visible_rows_before,
        "dialogue viewport shifted after HistoryOlder!"
    );
}

#[test]
fn w1_date_dividers_appear_only_in_older_history_across_date_changes() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);

    // Initial today entries (Nov 29) -> NO date divider.
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry_at(
            1,
            ts_utc(2026, Month::November, 29, 14, 0, 0),
            "Today one.",
            "오늘 첫째.",
        ),
        mk_entry_at(
            2,
            ts_utc(2026, Month::November, 29, 14, 5, 0),
            "Today two.",
            "오늘 둘째.",
        ),
    ]));
    let text_today = buffer_text(&render_buf(&mut st, 80, 24));
    assert!(!text_today.contains("── Nov"), "{text_today}");

    // Prepend older entries from the SAME day (Nov 29) -> no date divider, but shows muted "── Earlier ──"
    // between older history and the current run (keep-plan 9 K-2).
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry_at(
            1,
            ts_utc(2026, Month::November, 29, 9, 0, 0),
            "Earlier today.",
            "오늘 아침.",
        )],
        reached_start: false,
    });
    let buf_same_day = render_buf(&mut st, 80, 24);
    let text_same_day = buffer_text(&buf_same_day);
    assert!(
        !text_same_day.contains("── Nov"),
        "same-day older entries must not insert a date divider:\n{text_same_day}"
    );
    assert!(
        text_same_day.contains(HISTORY_EARLIER_DIVIDER),
        "same-day older->live boundary must render Earlier divider:\n{text_same_day}"
    );
    let (ex, ey) = find_text(&buf_same_day, HISTORY_EARLIER_DIVIDER).expect("Earlier divider");
    assert!(buf_same_day[(ex, ey)].modifier.contains(Modifier::DIM));

    // Prepend older entries spanning Nov 27 and Nov 28 -> dividers at Nov 27, Nov 28, Nov 29
    // plus Earlier between earlier-today and current-run entries.
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![
            mk_entry_at(
                1,
                ts_utc(2026, Month::November, 27, 16, 0, 0),
                "Two days ago.",
                "이틀 전.",
            ),
            mk_entry_at(
                2,
                ts_utc(2026, Month::November, 28, 11, 0, 0),
                "Yesterday.",
                "어제.",
            ),
        ],
        reached_start: false,
    });
    let buf = render_buf(&mut st, 80, 40);
    let text = buffer_text(&buf);
    assert!(text.contains("── Nov 27 ──"), "{text}");
    assert!(text.contains("── Nov 28 ──"), "{text}");
    assert!(text.contains("── Nov 29 ──"), "{text}");
    assert!(text.contains(HISTORY_EARLIER_DIVIDER), "{text}");

    // Date divider uses muted style.
    let (dx, dy) = find_text(&buf, "── Nov 28 ──").expect("Nov 28 divider");
    assert!(buf[(dx, dy)].modifier.contains(Modifier::DIM));

    // Only one Nov 29 divider (never repeated between today's own entries).
    assert_eq!(text.matches("── Nov 29 ──").count(), 1, "{text}");

    // When older history is strictly from a previous day (Nov 28) and current run is Nov 29,
    // the date divider "── Nov 29 ──" replaces "── Earlier ──" (keep-plan 9 K-2).
    let mut st_cross = TuiState::new(UtcOffset::UTC);
    st_cross.set_notes_pane(false);
    st_cross.set_say_pane_enabled(false);
    st_cross.apply_update(UiUpdate::HistoryLoaded(vec![mk_entry_at(
        1,
        ts_utc(2026, Month::November, 29, 14, 0, 0),
        "Today live.",
        "오늘 실시간.",
    )]));
    st_cross.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry_at(
            1,
            ts_utc(2026, Month::November, 28, 18, 0, 0),
            "Yesterday old.",
            "어제 옛 기록.",
        )],
        reached_start: true,
    });
    let text_cross = buffer_text(&render_buf(&mut st_cross, 80, 24));
    assert!(text_cross.contains("── Nov 28 ──"), "{text_cross}");
    assert!(text_cross.contains("── Nov 29 ──"), "{text_cross}");
    assert!(
        !text_cross.contains(HISTORY_EARLIER_DIVIDER),
        "cross-day boundary must use date divider instead of Earlier:\n{text_cross}"
    );
}

#[test]
fn w1_k1_k2_startup_older_request_and_restarting_sentence_ids_never_overwrite_older() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    let t0 = Instant::now();
    let now_ts = ts_utc(2026, Month::November, 29, 15, 0, 0);

    // K-1: Engine starts with HistoryLoaded([]) -> TUI queues one startup LoadOlderHistory(before=now, limit=300).
    assert_eq!(st.take_startup_history_request(now_ts), None);
    st.apply_update(UiUpdate::HistoryLoaded(Vec::new()));
    assert_eq!(
        st.take_startup_history_request(now_ts),
        Some(UiCommand::LoadOlderHistory {
            before: now_ts,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
    );
    // One-shot: calling again returns None, and silent startup load does NOT show Loading earlier… on empty screen.
    assert_eq!(st.take_startup_history_request(now_ts), None);
    let empty_text = buffer_text(&render_buf(&mut st, 80, 16));
    assert!(!empty_text.contains(HISTORY_LOADING_TEXT), "{empty_text}");

    // K-1 with an earlier live row already present: before = min(now, first_live.at).
    let mut st_min = TuiState::new(UtcOffset::UTC);
    let earlier_live_ts = ts_utc(2026, Month::November, 29, 14, 59, 0);
    st_min.apply_update(UiUpdate::HistoryLoaded(vec![mk_entry_at(
        1,
        earlier_live_ts,
        "Early live.",
        "이른 실시간.",
    )]));
    assert_eq!(
        st_min.take_startup_history_request(now_ts),
        Some(UiCommand::LoadOlderHistory {
            before: earlier_live_ts,
            limit: OLDER_HISTORY_PAGE_LIMIT,
        })
    );

    // K-2: Startup HistoryOlder delivers past entries with SentenceId(1) and SentenceId(2).
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![
            mk_entry_at(
                1,
                ts_utc(2026, Month::November, 29, 10, 0, 0),
                "Old sentence one.",
                "옛 문장 1.",
            ),
            mk_entry_at(
                2,
                ts_utc(2026, Month::November, 29, 10, 1, 0),
                "Old sentence two.",
                "옛 문장 2.",
            ),
        ],
        reached_start: true,
    });
    assert_eq!(st.rows().len(), 2);
    assert!(st.is_following());

    // New run starts segmenter from SentenceId(1) again: EntryUpsert(1) must APPEND and NEVER overwrite older id=1!
    st.apply_update(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(1),
        at: ts_utc(2026, Month::November, 29, 15, 0, 5),
        source: "Fresh run sentence one".to_string(),
        translation: None,
        state: EntryState::Open,
        speaker: None,
        lang: None,
        speaker_label: None,
    }));
    assert_eq!(st.rows().len(), 3);
    assert_eq!(st.rows()[0].source, "Old sentence one.");
    assert_eq!(st.rows()[0].translation, "옛 문장 1.");
    assert_eq!(st.rows()[2].source, "Fresh run sentence one");

    // Translation arrives for new SentenceId(1): updates ONLY row 2, leaving older row 0 intact!
    st.apply_update(UiUpdate::EntryUpsert(mk_entry_at(
        1,
        ts_utc(2026, Month::November, 29, 15, 0, 6),
        "Fresh run sentence one.",
        "새 실행 문장 1.",
    )));
    assert_eq!(st.rows().len(), 3);
    assert_eq!(st.rows()[0].source, "Old sentence one.");
    assert_eq!(st.rows()[0].translation, "옛 문장 1.");
    assert_eq!(st.rows()[2].source, "Fresh run sentence one.");
    assert_eq!(st.rows()[2].translation, "새 실행 문장 1.");

    // Muted "── Earlier ──" separates older same-day entries from the new run.
    let buf = render_buf(&mut st, 80, 24);
    let text = buffer_text(&buf);
    assert!(text.contains("옛 문장 1."), "{text}");
    assert!(text.contains(HISTORY_EARLIER_DIVIDER), "{text}");
    assert!(text.contains("새 실행 문장 1."), "{text}");

    // Ctrl+L clears both the older bundle and completed live rows, and blocks future older loads.
    let (_, clear_act) = st.handle_key(ctrl('l'), t0);
    assert!(matches!(
        clear_act,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));
    assert!(st.rows().is_empty());

    // Pressing Ctrl+L when ONLY older entries exist (no live sentences yet) must NOT advance live_floor
    // past future live SentenceId(1).
    let mut st_only_old = TuiState::new(UtcOffset::UTC);
    st_only_old.apply_update(UiUpdate::HistoryLoaded(Vec::new()));
    let _ = st_only_old.take_startup_history_request(now_ts);
    st_only_old.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry_at(
            50,
            ts_utc(2026, Month::November, 29, 9, 0, 0),
            "Old high id.",
            "옛 큰 번호.",
        )],
        reached_start: true,
    });
    let _ = st_only_old.handle_key(ctrl('l'), t0);
    assert!(st_only_old.rows().is_empty());
    assert_eq!(st_only_old.live_floor(), SentenceId(0));
    st_only_old.apply_update(UiUpdate::EntryUpsert(mk_entry_at(
        1,
        ts_utc(2026, Month::November, 29, 15, 1, 0),
        "First live after clear.",
        "비우기 뒤 첫 문장.",
    )));
    assert_eq!(st_only_old.rows().len(), 1);
    assert_eq!(st_only_old.rows()[0].source, "First live after clear.");
}

#[test]
fn w1_20000_entry_cap_evicts_oldest_and_re_enables_loading_older() {
    let mut st = TuiState::new(UtcOffset::UTC);
    let t0 = Instant::now();
    let base = ts_utc(2026, Month::November, 29, 10, 0, 0).as_millis();

    // Load 19,990 entries + prepend 10 older entries with reached_start = true -> hits 20,000.
    let initial: Vec<LogEntry> = (11..=(MAX_HISTORY_ENTRIES as u64))
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(base + (i as i64) * 100),
                &format!("Live {i}"),
                &format!("라이브 {i}"),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryLoaded(initial));

    let older: Vec<LogEntry> = (1..=10)
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(base + (i as i64) * 100),
                &format!("Older {i}"),
                &format!("옛 {i}"),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryOlder {
        entries: older,
        reached_start: true,
    });
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES);
    assert!(st.has_reached_history_start());

    // One more live upsert exceeds 20,000 -> evicts oldest 500 -> reached_start resets to false!
    st.apply_update(UiUpdate::EntryUpsert(mk_entry_at(
        (MAX_HISTORY_ENTRIES as u64) + 1,
        Timestamp::from_millis(base + 3_000_000),
        "Overflow live",
        "초과 라이브",
    )));
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES - 500 + 1);
    assert!(!st.has_reached_history_start());

    // Prepending 800 older entries clamps at 20,000 (keeps newest 499 of the 800) and keeps reached_start = false.
    let huge_older: Vec<LogEntry> = (1..=800)
        .map(|i| {
            mk_entry_at(
                i,
                Timestamp::from_millis(base - (800 - i as i64) * 100),
                &format!("Reloaded {i}"),
                &format!("재로드 {i}"),
            )
        })
        .collect();
    st.apply_update(UiUpdate::HistoryOlder {
        entries: huge_older,
        reached_start: true,
    });
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES);
    assert!(!st.has_reached_history_start());
    assert_eq!(st.rows()[0].source, "Reloaded 302");

    // Triggering scroll up after eviction when below cap emits LoadOlderHistory again.
    st.apply_update(UiUpdate::EntryUpsert(mk_entry_at(
        (MAX_HISTORY_ENTRIES as u64) + 2,
        Timestamp::from_millis(base + 3_000_100),
        "Second overflow",
        "두 번째 초과",
    )));
    assert_eq!(st.rows().len(), MAX_HISTORY_ENTRIES - 500 + 1);
    // Move scroll_top to 0 via PageUp/Up without needing to render 20,000 lines.
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    // Directly test scroll at top: follow is true with last_total_lines=0 so prev_top == 0.
    let (changed, act) = st.handle_key(press(KeyCode::Up), t0);
    assert!(changed);
    assert!(matches!(
        act,
        TuiAction::Command(UiCommand::LoadOlderHistory {
            limit: OLDER_HISTORY_PAGE_LIMIT,
            ..
        })
    ));
}

#[test]
fn w1_ctrl_l_stops_older_history_loading_and_ignores_inflight_older() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    let t0 = Instant::now();

    let base = ts_utc(2026, Month::November, 29, 14, 0, 0).as_millis();
    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry_at(1, Timestamp::from_millis(base), "First.", "첫째."),
        mk_entry_at(2, Timestamp::from_millis(base + 1_000), "Second.", "둘째."),
    ]));
    let _ = render_buf(&mut st, 80, 16);

    // Start loading older history.
    let (_, act) = st.handle_key(press(KeyCode::Up), t0);
    assert!(matches!(
        act,
        TuiAction::Command(UiCommand::LoadOlderHistory { .. })
    ));
    assert!(st.is_loading_older_history());

    // Press Ctrl+L to clear live screen.
    let (cleared, clear_act) = st.handle_key(ctrl('l'), t0);
    assert!(cleared);
    assert!(matches!(
        clear_act,
        TuiAction::Command(UiCommand::ClearLive { .. })
    ));
    assert!(st.rows().is_empty());
    assert!(!st.is_loading_older_history());

    // Late in-flight HistoryOlder arriving after Ctrl+L is ignored.
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry_at(
            1,
            Timestamp::from_millis(base - 60_000),
            "Ghost older.",
            "유령 옛 기록.",
        )],
        reached_start: true,
    });
    assert!(st.rows().is_empty());
    assert!(!st.has_reached_history_start());

    // Even after a fresh post-clear entry arrives, scrolling up at top NEVER loads older history.
    st.apply_update(UiUpdate::EntryUpsert(mk_entry_at(
        3,
        Timestamp::from_millis(base + 5_000),
        "Fresh after clear.",
        "비우기 뒤 새 문장.",
    )));
    let _ = render_buf(&mut st, 80, 16);
    assert_eq!(
        st.handle_key(press(KeyCode::Up), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        st.handle_key(press(KeyCode::PageUp), t0),
        (false, TuiAction::None)
    );
    assert_eq!(
        wheel_at(&mut st, 10, 4, false, t0),
        (false, TuiAction::None)
    );
    assert!(!st.is_loading_older_history());
}

#[test]
fn w1_previous_note_shows_muted_header_without_export_and_switches_on_current_content() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    st.set_say_pane_enabled(false);

    let prev = NotesView {
        id: Some(NoteId("20261129-143605".to_string())),
        title: "RTT 2026-11-29 14:36".to_string(),
        lines: 42,
        keynotes: vec![Keynote {
            at: ts_utc(2026, Month::November, 29, 14, 38, 0),
            text: "Agreed on release checklist.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: SummaryState::Done {
            at: ts_utc(2026, Month::November, 29, 14, 45, 0),
            markdown: "## Decisions\n- Ship keep in 0.10.0.".to_string(),
        },
        review: ReviewState::Idle,
    };
    st.apply_update(UiUpdate::NotesExport(ExportState::Saved {
        target: "Obsidian · Vault".to_string(),
    }));
    st.apply_update(UiUpdate::PreviousNote(prev));
    assert!(st.is_showing_previous_note());

    let buf_prev = render_buf(&mut st, 120, 24);
    let text_prev = buffer_text(&buf_prev);
    assert!(
        text_prev.contains("Previous note · Nov 29 14:36"),
        "missing previous note header:\n{text_prev}"
    );
    assert!(
        text_prev.contains("Agreed on release checklist."),
        "missing previous keynote:\n{text_prev}"
    );
    assert!(
        text_prev.contains("Ship keep in 0.10.0."),
        "missing previous summary:\n{text_prev}"
    );
    // Export status line MUST NOT be shown for PreviousNote.
    assert!(
        !text_prev.contains(NOTES_EXPORT_LOCAL_TEXT),
        "unexpected local export badge:\n{text_prev}"
    );
    assert!(
        !text_prev.contains("Saved to Obsidian"),
        "unexpected remote export badge:\n{text_prev}"
    );
    let (hx, hy) = find_text(&buf_prev, "Previous note · Nov 29 14:36").expect("prev header");
    assert!(buf_prev[(hx, hy)].modifier.contains(Modifier::DIM));

    // A started current note with NO keynotes and Idle summary STILL shows the previous note.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-151000".to_string())),
        title: "RTT 2026-11-29 15:10".to_string(),
        lines: 3,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));
    assert!(st.is_showing_previous_note());

    // As soon as the current note receives its first keynote, immediately switch to current note.
    st.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-151000".to_string())),
        title: "RTT 2026-11-29 15:10".to_string(),
        lines: 8,
        keynotes: vec![Keynote {
            at: ts_utc(2026, Month::November, 29, 15, 12, 0),
            text: "New live key point.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));
    assert!(!st.is_showing_previous_note());

    let text_cur = buffer_text(&render_buf(&mut st, 120, 24));
    assert!(!text_cur.contains("Previous note"), "{text_cur}");
    assert!(text_cur.contains("RTT 2026-11-29 15:10"), "{text_cur}");
    assert!(text_cur.contains("New live key point."), "{text_cur}");
    assert!(text_cur.contains("Saved to Obsidian"), "{text_cur}");

    // Also verify switching when current note gets a summary (even with 0 keynotes).
    let mut st2 = TuiState::new(UtcOffset::UTC);
    st2.apply_update(UiUpdate::PreviousNote(NotesView {
        id: Some(NoteId("20261128-090000".to_string())),
        title: "RTT 2026-11-28 09:00".to_string(),
        lines: 10,
        keynotes: vec![Keynote {
            at: ts_utc(2026, Month::November, 28, 9, 5, 0),
            text: "Yesterday keynote.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));
    assert!(st2.is_showing_previous_note());
    st2.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("20261129-152000".to_string())),
        title: "RTT 2026-11-29 15:20".to_string(),
        lines: 4,
        keynotes: Vec::new(),
        updating: false,
        summary: SummaryState::Generating {
            text: String::new(),
        },
        review: ReviewState::Idle,
    }));
    assert!(!st2.is_showing_previous_note());
}

#[test]
fn w1_save_panel_keys_mouse_inflight_guard_and_outcome_alerts() {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_notes_pane(false);
    st.set_say_pane_enabled(false);
    let t0 = Instant::now();

    // Ctrl+S opens save panel with 5 M1 options (no Selection row in M1).
    let (changed, act) = st.handle_key(ctrl('s'), t0);
    assert!(changed);
    assert_eq!(act, TuiAction::None);
    assert!(st.is_save_panel_open());
    let panel = st.save_panel().expect("save panel open");
    let labels: Vec<&str> = panel.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Last 10 minutes",
            "Last 30 minutes",
            "Last hour",
            "Since last clear",
            "Today",
        ]
    );
    assert_eq!(panel.selected, 0);

    // Unrelated keys are blocked while LiveSave modal is open.
    for blocked in [
        press(KeyCode::Char('q')),
        press(KeyCode::Tab),
        press(KeyCode::F(2)),
        press(KeyCode::F(10)),
        press(KeyCode::Char('n')),
        ctrl('l'),
    ] {
        assert_eq!(
            st.handle_key(blocked, t0),
            (false, TuiAction::None),
            "key {blocked:?} must be ignored in LiveSave"
        );
        assert!(st.is_save_panel_open());
    }

    // Esc closes without sending SaveLive.
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_save_panel_open());

    // Korean IME Ctrl+ㄴ also opens save panel; verify Down/Up + Enter for each option.
    let expected_ranges = [
        SaveRange::LastMinutes(10),
        SaveRange::LastMinutes(30),
        SaveRange::LastMinutes(60),
        SaveRange::SinceClear,
        SaveRange::Today,
    ];
    for (idx, expected) in expected_ranges.into_iter().enumerate() {
        let (opened, _) = st.handle_key(ctrl('ㄴ'), t0);
        assert!(opened);
        for _ in 0..idx {
            let (moved, _) = st.handle_key(press(KeyCode::Down), t0);
            assert!(moved);
        }
        assert_eq!(st.save_panel().unwrap().selected, idx);
        let (confirmed, save_act) = st.handle_key(press(KeyCode::Enter), t0);
        assert!(confirmed);
        assert!(!st.is_save_panel_open());
        assert!(st.is_save_in_flight());
        assert_eq!(
            save_act,
            TuiAction::Command(UiCommand::SaveLive { range: expected })
        );

        // While save is in flight, Ctrl+S does NOT reopen or resend.
        assert_eq!(st.handle_key(ctrl('s'), t0), (false, TuiAction::None));
        assert!(!st.is_save_panel_open());

        // Complete the in-flight save so next iteration can proceed.
        st.apply_update(UiUpdate::SaveResult(SaveOutcome::Saved {
            path: r"C:\Users\demo\Documents\RTT\Saved\Live 2026-11-29 1436-1510.md".to_string(),
            lines: 128,
        }));
        assert!(!st.is_save_in_flight());
    }

    // Verify all 3 SaveResult outcome alerts.
    let saved_alert = st.active_alert().expect("saved alert");
    assert_eq!(
        saved_alert.text,
        r"Saved 128 lines to C:\Users\demo\Documents\RTT\Saved\Live 2026-11-29 1436-1510.md"
    );
    assert!(!saved_alert.is_error);

    st.apply_update(UiUpdate::SaveResult(SaveOutcome::Empty));
    let empty_alert = st.active_alert().expect("empty alert");
    assert_eq!(empty_alert.text, SAVE_EMPTY_TEXT);
    assert!(!empty_alert.is_error);

    st.apply_update(UiUpdate::SaveResult(SaveOutcome::Failed {
        message: "Disk full".to_string(),
    }));
    let fail_alert = st.active_alert().expect("failed alert");
    assert_eq!(fail_alert.text, "Disk full");
    assert!(fail_alert.is_error);
    let buf_err = render_buf(&mut st, 80, 16);
    let (ex, ey) = find_text(&buf_err, "Disk full").expect("failed alert rendered");
    assert_eq!(buf_err[(ex, ey)].fg, Color::Red);

    // Mouse: click selects, wheel moves, double-click confirms SaveLive, Esc hint closes.
    let _ = st.handle_key(ctrl('s'), t0);
    let buf_panel = render_buf(&mut st, 80, 20);
    let text_panel = buffer_text(&buf_panel);
    assert!(text_panel.contains("Last 10 minutes"), "{text_panel}");
    assert!(text_panel.contains("Today"), "{text_panel}");
    assert!(text_panel.contains("Enter Save"), "{text_panel}");
    assert!(text_panel.contains("Esc Close"), "{text_panel}");

    let (today_x, today_y) = find_text(&buf_panel, "Today").expect("Today row");
    let (sel_changed, sel_act) = click_at(&mut st, today_x, today_y, t0);
    assert!(sel_changed);
    assert_eq!(sel_act, TuiAction::None);
    assert_eq!(st.save_panel().unwrap().selected, 4);

    // Wheel up moves from Today(4) -> Since last clear(3).
    let (wheel_changed, wheel_act) = wheel_at(&mut st, today_x, today_y, false, t0);
    assert!(wheel_changed);
    assert_eq!(wheel_act, TuiAction::None);
    assert_eq!(st.save_panel().unwrap().selected, 3);

    // Double-click on "Last hour" confirms SaveLive { range: LastMinutes(60) }.
    let (hour_x, hour_y) = find_text(&buf_panel, "Last hour").expect("Last hour row");
    let t1 = t0 + Duration::from_secs(1);
    let (c1, a1) = click_at(&mut st, hour_x, hour_y, t1);
    assert!(c1);
    assert_eq!(a1, TuiAction::None);
    assert_eq!(st.save_panel().unwrap().selected, 2);
    let (c2, a2) = click_at(&mut st, hour_x, hour_y, t1 + Duration::from_millis(100));
    assert!(c2);
    assert!(!st.is_save_panel_open());
    assert_eq!(
        a2,
        TuiAction::Command(UiCommand::SaveLive {
            range: SaveRange::LastMinutes(60)
        })
    );

    // Clicking Esc Close inline hint closes the save panel.
    st.apply_update(UiUpdate::SaveResult(SaveOutcome::Empty));
    let _ = st.handle_key(ctrl('s'), t1 + Duration::from_secs(1));
    let buf_panel2 = render_buf(&mut st, 80, 20);
    let (esc_x, esc_y) = find_text(&buf_panel2, "Esc Close").expect("Esc Close hint");
    let (closed, close_act) = click_at(&mut st, esc_x, esc_y, t1 + Duration::from_secs(2));
    assert!(closed);
    assert_eq!(close_act, TuiAction::None);
    assert!(!st.is_save_panel_open());
}

#[test]
fn w1_save_action_rebinding_conflicts_korean_alias_and_keys_report() {
    assert_eq!(RebindableAction::COUNT, 15);
    assert_eq!(RebindableAction::ALL.len(), 15);
    assert_eq!(RebindableAction::Save.name(), "save");
    assert_eq!(RebindableAction::Save.default_key(), "Ctrl+S");
    assert_eq!(
        RebindableAction::from_name("save"),
        Some(RebindableAction::Save)
    );

    let report = format_keys_report(&RuntimeKeymap::new_default(), &[]);
    assert!(
        report.contains("save          Ctrl+S      Ctrl+S"),
        "default --keys missing save:\n{report}"
    );

    // Rebind save to Ctrl+E -> Ctrl+E and Korean IME Ctrl+ㄷ open save panel; Ctrl+S/Ctrl+ㄴ ignored.
    let rebound = RuntimeKeymap::from_overrides(&overrides(&[("save", "Ctrl+E")]));
    assert!(rebound.notices.is_empty(), "notices: {:?}", rebound.notices);
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_keymap(rebound.keymap);
    let t0 = Instant::now();

    assert_eq!(st.handle_key(ctrl('s'), t0), (false, TuiAction::None));
    assert_eq!(st.handle_key(ctrl('ㄴ'), t0), (false, TuiAction::None));
    assert!(!st.is_save_panel_open());

    let (opened_ascii, _) = st.handle_key(ctrl('e'), t0);
    assert!(opened_ascii);
    assert!(st.is_save_panel_open());
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    let (opened_jamo, _) = st.handle_key(ctrl('ㄷ'), t0);
    assert!(opened_jamo);
    assert!(st.is_save_panel_open());

    // Conflicts with fixed bindings, default bindings, pairwise overrides, and valid swap.
    let fixed = RuntimeKeymap::from_overrides(&overrides(&[("save", "Tab")]));
    assert!(
        fixed.notices.contains(
            &"Key setting ignored: save = \"Tab\" (already used by Next tab)".to_string()
        ),
        "notices: {:?}",
        fixed.notices
    );

    let default_conflict = RuntimeKeymap::from_overrides(&overrides(&[("save", "Ctrl+L")]));
    assert!(
        default_conflict.notices.contains(
            &"Key setting ignored: save = \"Ctrl+L\" (already used by Clear)".to_string()
        ),
        "notices: {:?}",
        default_conflict.notices
    );

    let pairwise = RuntimeKeymap::from_overrides(&overrides(&[("save", "F12"), ("clear", "F12")]));
    assert_eq!(pairwise.notices.len(), 2, "notices: {:?}", pairwise.notices);

    let swap =
        RuntimeKeymap::from_overrides(&overrides(&[("save", "Ctrl+L"), ("clear", "Ctrl+S")]));
    assert!(swap.notices.is_empty(), "notices: {:?}", swap.notices);
    assert_eq!(
        swap.keymap.active_key_label(RebindableAction::Save),
        "Ctrl+L"
    );
    assert_eq!(
        swap.keymap.active_key_label(RebindableAction::Clear),
        "Ctrl+S"
    );
}

fn drag_select(state: &mut TuiState, x0: u16, y0: u16, x1: u16, y1: u16, now: Instant) {
    let _ = state.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x0,
            row: y0,
            modifiers: KeyModifiers::NONE,
        },
        now,
    );
    let _ = state.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: x1,
            row: y1,
            modifiers: KeyModifiers::NONE,
        },
        now + Duration::from_millis(20),
    );
    let _ = state.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: x1,
            row: y1,
            modifiers: KeyModifiers::NONE,
        },
        now + Duration::from_millis(40),
    );
}

#[test]
fn w1_m2_save_panel_selection_row_connects_translation_selection_only() {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
    let t0 = Instant::now();

    let ts_old = ts_utc(2026, Month::November, 29, 10, 0, 0);
    let ts_cur1 = ts_utc(2026, Month::November, 29, 14, 30, 0);
    let ts_cur2 = ts_utc(2026, Month::November, 29, 14, 31, 0);

    st.apply_update(UiUpdate::HistoryLoaded(vec![
        mk_entry_at(1, ts_cur1, "First current sentence.", "첫 번째 현재 문장."),
        mk_entry_at(2, ts_cur2, "Second current sentence.", "두 번째 현재 문장."),
    ]));
    st.apply_update(UiUpdate::HistoryOlder {
        entries: vec![mk_entry_at(
            1,
            ts_old,
            "Earlier morning sentence.",
            "오전 이전 문장.",
        )],
        reached_start: true,
    });
    st.apply_update(UiUpdate::PreviousNote(NotesView {
        id: Some(NoteId("20261129-143605".to_string())),
        title: "RTT 2026-11-29 14:36".to_string(),
        lines: 12,
        keynotes: vec![Keynote {
            at: ts_utc(2026, Month::November, 29, 14, 36, 0),
            text: "Confirm rollout schedule with QA.".to_string(),
            kind: rtt_core::KeynoteKind::Auto,
        }],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));
    // Add one Say entry so we can test Say-pane selection too.
    let _ = st.handle_key(press(KeyCode::Char('i')), t0);
    for ch in "hello".chars() {
        let _ = st.handle_key(press(KeyCode::Char(ch)), t0);
    }
    let (_, say_cmd) = st.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        say_cmd,
        TuiAction::Command(UiCommand::Compose {
            id: ComposeId(1),
            text: "hello".to_string(),
        })
    );
    st.apply_update(UiUpdate::Compose {
        id: ComposeId(1),
        state: ComposeState::Done {
            text: "Hello everyone.".to_string(),
            target: Lang::En,
        },
    });
    let _ = st.handle_key(press(KeyCode::Esc), t0);

    let buf = render_buf(&mut st, 120, 30);

    // 1. Translation selection spanning 3 entries (older + 2 current) -> "Selection (3 lines)" at top & default!
    let (x_start, y_start) = find_text(&buf, "Earlier morning").expect("older entry");
    let (x_end, y_end) = find_text(&buf, "Second current").expect("second current entry");
    drag_select(&mut st, x_start, y_start, x_end + 10, y_end, t0);
    assert_eq!(
        st.selection().map(|s| s.pane),
        Some(SelectablePane::Translation)
    );
    assert_eq!(st.selection_time_range(), Some((ts_old, ts_cur2)));

    let (opened, _) = st.handle_key(ctrl('s'), t0 + Duration::from_millis(100));
    assert!(opened);
    let panel = st.save_panel().expect("save panel open");
    assert_eq!(panel.options.len(), 6);
    assert_eq!(panel.selected, 0);
    assert_eq!(panel.options[0].label, "Selection (3 lines)");
    assert_eq!(
        panel.options[0].range,
        SaveRange::Between {
            from: ts_old,
            to: ts_cur2,
        }
    );
    assert_eq!(panel.options[1].label, "Last 10 minutes");

    let (confirmed, save_act) =
        st.handle_key(press(KeyCode::Enter), t0 + Duration::from_millis(150));
    assert!(confirmed);
    assert_eq!(
        save_act,
        TuiAction::Command(UiCommand::SaveLive {
            range: SaveRange::Between {
                from: ts_old,
                to: ts_cur2,
            }
        })
    );
    st.apply_update(UiUpdate::SaveResult(SaveOutcome::Saved {
        path: r"C:\tmp\Live.md".to_string(),
        lines: 3,
    }));

    // 2. Notes selection -> NO Selection row in save panel (5 options).
    let (nx, ny) = find_text(&buf, "Confirm rollout").expect("notes keynote");
    drag_select(
        &mut st,
        nx,
        ny,
        nx + 14,
        ny,
        t0 + Duration::from_millis(300),
    );
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Notes));
    assert_eq!(st.selection_time_range(), None);
    let _ = st.handle_key(ctrl('s'), t0 + Duration::from_millis(400));
    let notes_panel = st.save_panel().expect("save panel open");
    assert_eq!(notes_panel.options.len(), 5);
    assert_eq!(notes_panel.options[0].label, "Last 10 minutes");
    let _ = st.handle_key(press(KeyCode::Esc), t0 + Duration::from_millis(450));

    // 3. Say selection -> NO Selection row in save panel (5 options).
    let (sx, sy) = find_text(&buf, "Hello everyone.").expect("say entry");
    drag_select(
        &mut st,
        sx,
        sy,
        sx + 10,
        sy,
        t0 + Duration::from_millis(600),
    );
    assert_eq!(st.selection().map(|s| s.pane), Some(SelectablePane::Say));
    assert_eq!(st.selection_time_range(), None);
    let _ = st.handle_key(ctrl('s'), t0 + Duration::from_millis(700));
    let say_panel = st.save_panel().expect("save panel open");
    assert_eq!(say_panel.options.len(), 5);
    assert_eq!(say_panel.options[0].label, "Last 10 minutes");
    let _ = st.handle_key(press(KeyCode::Esc), t0 + Duration::from_millis(750));
}

#[test]
fn w1_m2_live_captures_at_80x24_and_120x30_older_previous_note_save_and_selection() {
    let make_keep_state = || {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.set_language_status(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        });
        st.apply_update(UiUpdate::Stats(rtt_core::StatsSnapshot {
            today_usd: 0.04,
            partial_translation_on: true,
            ..Default::default()
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry_at(
                1,
                ts_utc(2026, Month::November, 29, 14, 36, 5),
                "That's a great point about the build.",
                "빌드에 대해 좋은 지적이에요.",
            ),
            mk_entry_at(
                2,
                ts_utc(2026, Month::November, 29, 14, 36, 12),
                "Let's ship the release after tests pass.",
                "테스트가 통과하면 릴리스를 내보내죠.",
            ),
        ]));
        st.apply_update(UiUpdate::HistoryOlder {
            entries: vec![mk_entry_at(
                1,
                ts_utc(2026, Month::November, 29, 10, 15, 0),
                "Morning standup check completed.",
                "오전 스탠드업 점검을 마쳤습니다.",
            )],
            reached_start: true,
        });
        st.apply_update(UiUpdate::PreviousNote(NotesView {
            id: Some(NoteId("20261129-143605".to_string())),
            title: "RTT 2026-11-29 14:36".to_string(),
            lines: 18,
            keynotes: vec![
                Keynote {
                    at: ts_utc(2026, Month::November, 29, 14, 36, 0),
                    text: "Release checklist approved for 0.10.0.".to_string(),
                    kind: rtt_core::KeynoteKind::Auto,
                },
                Keynote {
                    at: ts_utc(2026, Month::November, 29, 14, 42, 0),
                    text: "Keep history scrollback capped at 20,000 rows.".to_string(),
                    kind: rtt_core::KeynoteKind::Auto,
                },
            ],
            updating: false,
            summary: SummaryState::Idle,
            review: ReviewState::Idle,
        }));
        st
    };

    let print = std::env::var_os("RTT_PRINT_KEEP_CAPTURES").is_some();
    let t0 = Instant::now();

    for (w, h) in [(120u16, 30u16), (80, 24)] {
        // Scene A: Older history + Earlier divider + Previous note
        let mut st = make_keep_state();
        let buf_a = render_buf(&mut st, w, h);
        let text_a = buffer_text(&buf_a);
        assert!(
            text_a.contains(HISTORY_EARLIER_DIVIDER),
            "{w}x{h}:\n{text_a}"
        );
        assert!(
            text_a.contains("Previous note · Nov 29 14:36"),
            "{w}x{h}:\n{text_a}"
        );
        if print {
            println!("=== SCENE_A_{w}x{h} ===");
            println!("{text_a}");
        }

        // Scene B: Translation selection highlight + Save panel open with Selection (2 lines)
        let (x1, y1) = find_text(&buf_a, "That's a great").expect("line 1");
        let (x2, y2) = find_text(&buf_a, "Let's ship").expect("line 2");
        drag_select(&mut st, x1, y1, x2 + 12, y2, t0);
        let buf_sel = render_buf(&mut st, w, h);
        // Verify selection highlight style is applied in Translation pane.
        let sel_bg = Theme::Dark.selected().bg.expect("dark selected bg");
        let mut selected_rows: Vec<(u16, u16, u16)> = Vec::new();
        for y in 0..h {
            let xs: Vec<u16> = (0..w).filter(|&x| buf_sel[(x, y)].bg == sel_bg).collect();
            if let (Some(&first), Some(&last)) = (xs.first(), xs.last()) {
                selected_rows.push((y, first, last));
            }
        }
        assert!(
            !selected_rows.is_empty(),
            "expected highlighted selection at {w}x{h}"
        );
        if print {
            println!("=== SCENE_SEL_{w}x{h} ===");
            println!("selected_rows(y, x_start..=x_end) = {selected_rows:?}");
            println!("{}", buffer_text(&buf_sel));
        }

        let _ = st.handle_key(ctrl('s'), t0 + Duration::from_millis(100));
        let buf_save = render_buf(&mut st, w, h);
        let text_save = buffer_text(&buf_save);
        assert!(
            text_save.contains("Selection (2 lines)"),
            "{w}x{h}:\n{text_save}"
        );
        assert!(
            text_save.contains("Last 10 minutes"),
            "{w}x{h}:\n{text_save}"
        );
        assert!(text_save.contains("Today"), "{w}x{h}:\n{text_save}");
        if print {
            println!("=== SCENE_SAVE_{w}x{h} ===");
            println!("{text_save}");
        }
    }
}
