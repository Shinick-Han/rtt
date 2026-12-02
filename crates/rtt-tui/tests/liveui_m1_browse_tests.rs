//! LIVEUI M1 integration tests for Sessions, file explorer, and Playback mouse input
//! (UT-5 in `docs/liveui-plan.md`).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{Speaker, Timestamp};
use rtt_session_core::{
    AudioPos, PlayerStatus, SessionBackend, SessionCommand, SessionId, SessionSummary,
    SessionUpdate, TranscriptLine,
};
use rtt_tui::test_support::{
    buffer_to_text, click, double_click, find_text, find_text_in_row, render_to_buffer, wheel,
};
use rtt_tui::{ActiveTab, FakeSessionBackend, Theme, TuiAction, TuiState, WHEEL_STEP};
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
        "rtt_liveui_m1_w2_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_sessions(count: usize) -> Vec<SessionSummary> {
    let base_ms = 1_795_521_600_000i64;
    (0..count)
        .map(|i| SessionSummary {
            id: SessionId(format!("20261127-1000{i:02}")),
            name: format!("Project sync {i:02}"),
            created_at: Timestamp::from_millis(base_ms - (i as i64) * 60_000),
            total_duration_ms: 45_000 + (i as u64) * 10_000,
            parts: 1,
            lines: (i as u32) + 2,
            has_translation: true,
            external: false,
            missing_media: false,
        })
        .collect()
}

fn make_sessions_state(count: usize) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    st.set_sessions_dir_display("C:\\Sessions\\Demo");
    let _ = st.apply_session_updates([SessionUpdate::List(make_sessions(count))]);
    st.set_active_tab(ActiveTab::Sessions);
    st
}

fn make_transcript(count: usize, dialogue: bool) -> Vec<TranscriptLine> {
    let base_ms = 1_795_521_600_000i64;
    (0..count)
        .map(|i| {
            let speaker = if dialogue {
                Some(if i % 2 == 1 {
                    Speaker::Me
                } else {
                    Speaker::Them
                })
            } else {
                None
            };
            TranscriptLine {
                sentence: (i as u64) + 1,
                pos: AudioPos {
                    part: 1,
                    offset_ms: (i as u64) * 15_000,
                },
                end_ms: Some(((i as u64) + 1) * 15_000 - 1_000),
                at: Timestamp::from_millis(base_ms + (i as i64) * 15_000),
                source: format!("Source utterance number {i:02} for playback testing."),
                translation: Some(format!("Translated line number {i:02} rendered above.")),
                speaker,
                lang: None,
                speaker_label: None,
            }
        })
        .collect()
}

fn make_player_state(
    duration_ms: Option<u64>,
    position_ms: u64,
    current_line: Option<usize>,
    lines: Vec<TranscriptLine>,
) -> TuiState {
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates([
        SessionUpdate::Player(PlayerStatus::Open {
            session: SessionId("20261127-120000".to_string()),
            title: "Design review".to_string(),
            duration_ms,
            position_ms,
            playing: false,
            finished: false,
            current_line,
            live_transcribing: false,
        }),
        SessionUpdate::Transcript(lines),
    ]);
    assert_eq!(st.active_tab(), ActiveTab::Player);
    st
}

fn find_progress_bar_span(buf: &ratatui::buffer::Buffer, y: u16) -> (u16, u16) {
    let mut start: Option<u16> = None;
    let mut end: u16 = 0;
    for x in 0..buf.area.width {
        let sym = buf[(x, y)].symbol();
        if sym == "━" || sym == "─" {
            if start.is_none() {
                start = Some(x);
            }
            end = x;
        }
    }
    let x0 = start.expect("progress bar glyphs on row");
    (x0, end - x0 + 1)
}

// ============================================================================
// UT-5a: Sessions list click, double-click, wheel, scrolled selection
// ============================================================================

#[test]
fn ut5_sessions_click_double_click_wheel_and_scrolled_list() {
    let t0 = Instant::now();
    let mut st = make_sessions_state(6);

    // Render and click row 2 found via find_text.
    let buf = render_to_buffer(&mut st, 80, 24);
    let (x2, y2) = find_text(&buf, "Project sync 02").expect("row 2 visible");
    assert_eq!(click(&mut st, x2, y2, t0), (true, TuiAction::None));
    assert_eq!(st.session_selected(), 2);

    // Arm pending_trash via Delete, then click row 4 -> selects row 4 and clears pending_trash.
    let _ = st.handle_key(press(KeyCode::Delete), t0);
    assert!(st.pending_trash_id().is_some());
    let (x4, y4) = find_text(&buf, "Project sync 04").expect("row 4 visible");
    assert_eq!(
        click(&mut st, x4, y4, t0 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 4);
    assert!(st.pending_trash_id().is_none());

    // Clicking empty space below the last session row does nothing.
    let (_, y5) = find_text(&buf, "Project sync 05").expect("row 5 visible");
    assert_eq!(
        click(&mut st, x4, y5 + 2, t0 + Duration::from_secs(2)),
        (false, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 4);

    // Double-click on row 1 matches pressing Enter on row 1 (M-1).
    let mut st_key = make_sessions_state(6);
    let _ = st_key.handle_key(press(KeyCode::Down), t0);
    let expected_enter = st_key.handle_key(press(KeyCode::Enter), t0);
    assert_eq!(
        expected_enter,
        (
            false,
            TuiAction::Session(SessionCommand::OpenSession(SessionId(
                "20261127-100001".to_string()
            )))
        )
    );

    let (x1, y1) = find_text(&buf, "Project sync 01").expect("row 1 visible");
    let (changed, action) = double_click(&mut st, x1, y1, t0 + Duration::from_secs(3));
    assert!(changed);
    assert_eq!(st.session_selected(), 1);
    assert_eq!(action, expected_enter.1);

    // Wheel down moves selection by WHEEL_STEP (3), matching 3x Down key (M-3).
    let buf2 = render_to_buffer(&mut st, 80, 24);
    let (wx, wy) = find_text(&buf2, "Project sync 01").expect("row 1 for wheel");
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(4)),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 1 + WHEEL_STEP);

    // Wheel down again clamps at the last session (index 5).
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(5)),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 5);
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(6)),
        (false, TuiAction::None)
    );

    // Wheel up moves by 3 and clamps at 0.
    assert_eq!(
        wheel(&mut st, wx, wy, false, t0 + Duration::from_secs(7)),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 2);
    assert_eq!(
        wheel(&mut st, wx, wy, false, t0 + Duration::from_secs(8)),
        (true, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 0);
    assert_eq!(
        wheel(&mut st, wx, wy, false, t0 + Duration::from_secs(9)),
        (false, TuiAction::None)
    );

    // Scrolled viewport: 10 sessions in a 10-row-tall terminal (4 visible list rows).
    let mut st_scroll = make_sessions_state(10);
    let buf_small = render_to_buffer(&mut st_scroll, 80, 10);
    let (sx, sy) = find_text(&buf_small, "Project sync 00").expect("row 0 in small frame");
    // Wheel down twice -> index 6, forcing list scroll.
    let _ = wheel(&mut st_scroll, sx, sy, true, t0);
    let _ = wheel(&mut st_scroll, sx, sy, true, t0 + Duration::from_millis(50));
    assert_eq!(st_scroll.session_selected(), 6);

    let buf_scrolled = render_to_buffer(&mut st_scroll, 80, 10);
    let (x5, y5_s) = find_text(&buf_scrolled, "Project sync 05").expect("row 5 scrolled into view");
    assert_eq!(
        click(&mut st_scroll, x5, y5_s, t0 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert_eq!(st_scroll.session_selected(), 5);
}

// ============================================================================
// UT-5b: Sessions inline rename modal blocks list clicks and wheel (M-8)
// ============================================================================

#[test]
fn ut5_sessions_rename_modal_ignores_list_clicks_and_wheel() {
    let t0 = Instant::now();
    let mut st = make_sessions_state(4);
    assert_eq!(st.session_selected(), 0);

    // Start inline rename on row 0 via F6.
    let _ = st.handle_key(press(KeyCode::F(6)), t0);
    assert!(st.rename_buffer().is_some());

    let buf = render_to_buffer(&mut st, 80, 24);
    let (x2, y2) = find_text(&buf, "Project sync 02").expect("row 2 visible behind rename");

    // Single click, double-click, and wheel on session rows are all ignored during rename.
    assert_eq!(click(&mut st, x2, y2, t0), (false, TuiAction::None));
    assert_eq!(st.session_selected(), 0);
    assert!(st.rename_buffer().is_some());

    assert_eq!(
        double_click(&mut st, x2, y2, t0 + Duration::from_secs(1)),
        (false, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 0);
    assert!(st.rename_buffer().is_some());

    assert_eq!(
        wheel(&mut st, x2, y2, true, t0 + Duration::from_secs(2)),
        (false, TuiAction::None)
    );
    assert_eq!(st.session_selected(), 0);
    assert!(st.rename_buffer().is_some());

    // Top tab click is also blocked during rename.
    let (lx, ly) = find_text(&buf, "Live").expect("Live tab");
    assert_eq!(
        click(&mut st, lx, ly, t0 + Duration::from_secs(3)),
        (false, TuiAction::None)
    );
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    assert!(st.rename_buffer().is_some());

    // Bottom hint bar Esc Cancel button still works inside rename modal.
    let (ex, ey) = find_text(&buf, "Esc Cancel").expect("Esc Cancel button");
    assert_eq!(
        click(&mut st, ex, ey, t0 + Duration::from_secs(4)),
        (true, TuiAction::None)
    );
    assert!(st.rename_buffer().is_none());
}

// ============================================================================
// UT-5c: File explorer click, double-click, wheel, scroll, drive picker, M-8
// ============================================================================

#[test]
fn ut5_explorer_click_double_click_wheel_scroll_and_drive_picker() {
    let t0 = Instant::now();
    let root = temp_dir("explorer");
    let sub = root.join("alpha_sub");
    fs::create_dir_all(&sub).expect("create subdir");
    let nested_wav = sub.join("nested_clip.wav");
    fs::write(&nested_wav, b"wav").expect("write nested wav");
    for i in 1..=8 {
        fs::write(root.join(format!("track_{i:02}.wav")), b"wav").expect("write track wav");
    }

    let drive_b = temp_dir("drive_b");
    fs::write(drive_b.join("second_drive.mp3"), b"mp3").expect("write second drive mp3");

    let mut st = make_sessions_state(2);
    st.set_last_open_dir(Some(root.clone()));
    let _ = st.handle_key(press(KeyCode::F(7)), t0);
    assert!(st.is_explorer_open());

    // M-8: top border tab click is ignored while explorer modal is open.
    let buf = render_to_buffer(&mut st, 80, 24);
    let (lx, ly) = find_text(&buf, "Live").expect("Live tab");
    assert_eq!(click(&mut st, lx, ly, t0), (false, TuiAction::None));
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    assert!(st.is_explorer_open());

    // Click selects `track_03.wav`.
    let (t3x, t3y) = find_text(&buf, "track_03.wav").expect("track_03 visible");
    assert_eq!(
        click(&mut st, t3x, t3y, t0 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.explorer()
            .and_then(|e| e.current())
            .map(|f| f.name.as_str()),
        Some("track_03.wav")
    );
    let idx_t3 = st.explorer().and_then(|e| e.selected_idx()).expect("idx");

    // Wheel down moves by WHEEL_STEP (3), matching 3x Down key (M-3).
    assert_eq!(
        wheel(&mut st, t3x, t3y, true, t0 + Duration::from_secs(2)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.explorer().and_then(|e| e.selected_idx()),
        Some(idx_t3 + WHEEL_STEP)
    );

    // Wheel up moves back by WHEEL_STEP (3).
    assert_eq!(
        wheel(&mut st, t3x, t3y, false, t0 + Duration::from_secs(3)),
        (true, TuiAction::None)
    );
    assert_eq!(st.explorer().and_then(|e| e.selected_idx()), Some(idx_t3));

    // Scrolled small viewport (80x10): navigate down to last item so list scrolls,
    // then click a scrolled-in entry found via find_text.
    let _ = st.handle_key(press(KeyCode::End), t0 + Duration::from_secs(4));
    let buf_small = render_to_buffer(&mut st, 80, 10);
    let (t7x, t7y) =
        find_text(&buf_small, "track_07.wav").expect("track_07 visible in scrolled viewport");
    assert_eq!(
        click(&mut st, t7x, t7y, t0 + Duration::from_secs(5)),
        (true, TuiAction::None)
    );
    assert_eq!(
        st.explorer()
            .and_then(|e| e.current())
            .map(|f| f.name.as_str()),
        Some("track_07.wav")
    );

    // Scroll back to top, double-click subdirectory `alpha_sub/` -> navigates into it.
    let _ = st.handle_key(press(KeyCode::Home), t0 + Duration::from_secs(6));
    let buf_top = render_to_buffer(&mut st, 80, 24);
    let (sub_x, sub_y) = find_text(&buf_top, "alpha_sub/").expect("alpha_sub visible");
    let (changed, action) = double_click(&mut st, sub_x, sub_y, t0 + Duration::from_secs(7));
    assert!(changed);
    assert_eq!(action, TuiAction::None);
    assert!(st.is_explorer_open());
    assert_eq!(st.explorer().map(|e| e.cwd()), Some(sub.as_path()));

    // Inside `alpha_sub`, double-click `nested_clip.wav` -> closes explorer and emits OpenFile.
    let buf_sub = render_to_buffer(&mut st, 80, 24);
    let (wav_x, wav_y) = find_text(&buf_sub, "nested_clip.wav").expect("nested_clip visible");
    let (changed_open, action_open) =
        double_click(&mut st, wav_x, wav_y, t0 + Duration::from_secs(8));
    assert!(changed_open);
    assert!(!st.is_explorer_open());
    assert_eq!(
        action_open,
        TuiAction::Session(SessionCommand::OpenFile(nested_wav.clone()))
    );

    // Re-open explorer and test drive-picker click, wheel, and double-click.
    let _ = st.handle_key(press(KeyCode::F(7)), t0 + Duration::from_secs(9));
    st.explorer_mut()
        .expect("explorer reopened")
        .open_drive_picker_with(vec![root.clone(), drive_b.clone()]);
    assert!(st.explorer().is_some_and(|e| e.is_picking_drive()));

    let buf_drv = render_to_buffer(&mut st, 120, 24);
    let (dx, dy) = find_text(&buf_drv, "w2_drive_b").expect("second drive row visible");
    assert_eq!(
        click(&mut st, dx, dy, t0 + Duration::from_secs(10)),
        (true, TuiAction::None)
    );
    assert_eq!(st.explorer().map(|e| e.drive_selected()), Some(1));

    // Wheel up in drive picker clamps back to 0.
    assert_eq!(
        wheel(&mut st, dx, dy, false, t0 + Duration::from_secs(11)),
        (true, TuiAction::None)
    );
    assert_eq!(st.explorer().map(|e| e.drive_selected()), Some(0));

    // Double-click second drive switches cwd and exits drive picker.
    let (drv_changed, drv_action) = double_click(&mut st, dx, dy, t0 + Duration::from_secs(12));
    assert!(drv_changed);
    assert_eq!(drv_action, TuiAction::None);
    assert!(st.explorer().is_some_and(|e| !e.is_picking_drive()));
    assert_eq!(st.explorer().map(|e| e.cwd()), Some(drive_b.as_path()));

    // Esc Close button in explorer hint bar closes explorer.
    let buf_after = render_to_buffer(&mut st, 80, 24);
    let (ex, ey) = find_text(&buf_after, "Esc Close").expect("Esc Close button");
    assert_eq!(
        click(&mut st, ex, ey, t0 + Duration::from_secs(13)),
        (true, TuiAction::None)
    );
    assert!(!st.is_explorer_open());

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&drive_b);
}

// ============================================================================
// UT-5d: Playback transcript click, double-click, wheel, separator, dialogue
// ============================================================================

#[test]
fn ut5_playback_transcript_click_double_click_and_wheel() {
    let t0 = Instant::now();
    let mut st = make_player_state(Some(90_000), 0, Some(0), make_transcript(6, false));
    assert!(st.is_player_following());

    let buf = render_to_buffer(&mut st, 80, 24);

    // Clicking the translation row of line 2 selects line 2 and disengages auto-follow.
    let (x2, y2) = find_text(&buf, "Translated line number 02").expect("line 2 translation");
    assert_eq!(click(&mut st, x2, y2, t0), (true, TuiAction::None));
    assert!(!st.is_player_following());
    assert_eq!(st.player_selected(), 2);

    // Clicking the source row of line 1 also selects line 1.
    let (x1, y1) = find_text(&buf, "Source utterance number 01").expect("line 1 source");
    assert_eq!(
        click(&mut st, x1, y1, t0 + Duration::from_secs(1)),
        (true, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 1);

    // Clicking the blank separator row between line 0 (source) and line 1 (translation) does nothing.
    let (_, y0_src) = find_text(&buf, "Source utterance number 00").expect("line 0 source");
    let (_, y1_tr) = find_text(&buf, "Translated line number 01").expect("line 1 translation");
    assert_eq!(y1_tr, y0_src + 2, "expected 1 blank separator row");
    assert_eq!(
        click(&mut st, x1, y0_src + 1, t0 + Duration::from_secs(2)),
        (false, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 1);

    // Double-clicking line 3 emits SeekToLine(3), matching Enter on line 3 (M-1).
    let (x3, y3) = find_text(&buf, "Translated line number 03").expect("line 3 translation");
    let (changed_dc, action_dc) = double_click(&mut st, x3, y3, t0 + Duration::from_secs(3));
    assert!(changed_dc);
    assert_eq!(st.player_selected(), 3);
    assert_eq!(action_dc, TuiAction::Session(SessionCommand::SeekToLine(3)));

    // Re-enable auto-follow via End (returns to current_line=0), then wheel down -> moves by 3 (M-3).
    let _ = st.handle_key(press(KeyCode::End), t0 + Duration::from_secs(4));
    assert!(st.is_player_following());
    let buf_follow = render_to_buffer(&mut st, 80, 24);
    let (wx, wy) = find_text(&buf_follow, "Translated line number 00").expect("line 0 for wheel");
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(5)),
        (true, TuiAction::None)
    );
    assert!(!st.is_player_following());
    assert_eq!(st.player_selected(), WHEEL_STEP);

    // Wheel down again clamps at last index (5).
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(6)),
        (true, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 5);
    assert_eq!(
        wheel(&mut st, wx, wy, true, t0 + Duration::from_secs(7)),
        (false, TuiAction::None)
    );

    // Wheel up moves by 3 and clamps at 0.
    assert_eq!(
        wheel(&mut st, wx, wy, false, t0 + Duration::from_secs(8)),
        (true, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 2);
    assert_eq!(
        wheel(&mut st, wx, wy, false, t0 + Duration::from_secs(9)),
        (true, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 0);

    // Dialogue mode: right-aligned Speaker::Me line is also selectable and double-clickable.
    let mut st_dlg = make_player_state(Some(60_000), 0, Some(0), make_transcript(4, true));
    let buf_dlg = render_to_buffer(&mut st_dlg, 80, 24);
    let (mx, my) = find_text(&buf_dlg, "Source utterance number 01").expect("Me line visible");
    assert_eq!(click(&mut st_dlg, mx, my, t0), (true, TuiAction::None));
    assert_eq!(st_dlg.player_selected(), 1);
    let (_, me_act) = double_click(&mut st_dlg, mx, my, t0 + Duration::from_secs(1));
    assert_eq!(me_act, TuiAction::Session(SessionCommand::SeekToLine(1)));
}

// ============================================================================
// UT-5e: Playback progress bar SeekTo (first=0, last=duration, mid=ratio)
// ============================================================================

#[test]
fn ut5_playback_progress_bar_seek_ratio_endpoints_and_bounds() {
    let t0 = Instant::now();
    let duration_ms = 100_000u64;
    let mut st = make_player_state(
        Some(duration_ms),
        25_000,
        Some(1),
        make_transcript(4, false),
    );

    for (w, h) in [(80u16, 24u16), (120u16, 30u16)] {
        let buf = render_to_buffer(&mut st, w, h);
        let (label_x, bar_y) = find_text(&buf, "00:25 / 01:40")
            .unwrap_or_else(|| panic!("progress label at {w}x{h}:\n{}", buffer_to_text(&buf)));
        let (bar_x0, bar_w) = find_progress_bar_span(&buf, bar_y);
        assert!(bar_w >= 10, "expected wide progress bar at {w}x{h}");
        assert!(
            bar_x0 + bar_w < label_x,
            "bar must not overlap right-aligned time label"
        );

        // First cell -> SeekTo(0).
        assert_eq!(
            click(&mut st, bar_x0, bar_y, t0),
            (false, TuiAction::Session(SessionCommand::SeekTo(0)))
        );

        // Last cell -> SeekTo(duration_ms), never exceeding duration.
        let last_x = bar_x0 + bar_w - 1;
        assert_eq!(
            click(&mut st, last_x, bar_y, t0 + Duration::from_secs(1)),
            (
                false,
                TuiAction::Session(SessionCommand::SeekTo(duration_ms))
            )
        );

        // Middle cell -> exact proportional SeekTo in (0, duration_ms).
        let mid_offset = (bar_w - 1) / 2;
        let mid_x = bar_x0 + mid_offset;
        let expected_mid =
            ((u128::from(mid_offset) * u128::from(duration_ms)) / u128::from(bar_w - 1)) as u64;
        assert!(expected_mid > 0 && expected_mid < duration_ms);
        assert_eq!(
            click(&mut st, mid_x, bar_y, t0 + Duration::from_secs(2)),
            (
                false,
                TuiAction::Session(SessionCommand::SeekTo(expected_mid))
            )
        );

        // Rapid second click on the bar (classified as DoubleClick) still seeks cleanly.
        let (_, rapid_act) = double_click(&mut st, mid_x, bar_y, t0 + Duration::from_secs(3));
        assert_eq!(
            rapid_act,
            TuiAction::Session(SessionCommand::SeekTo(expected_mid))
        );

        // Clicking the right-aligned time label does NOT seek.
        assert_eq!(
            click(&mut st, label_x, bar_y, t0 + Duration::from_secs(4)),
            (false, TuiAction::None)
        );

        // Wheeling on the progress bar does nothing.
        assert_eq!(
            wheel(&mut st, mid_x, bar_y, true, t0 + Duration::from_secs(5)),
            (false, TuiAction::None)
        );
    }

    // Unknown duration (duration_ms = None): clicking progress bar is a no-op.
    let mut st_unknown = make_player_state(None, 5_000, None, make_transcript(2, false));
    let buf_unk = render_to_buffer(&mut st_unknown, 80, 24);
    let (_, unk_y) = find_text(&buf_unk, "00:05 / --:--").expect("unknown duration label");
    let (unk_x0, _) = find_progress_bar_span(&buf_unk, unk_y);
    assert_eq!(
        click(&mut st_unknown, unk_x0, unk_y, t0),
        (false, TuiAction::None)
    );

    // End-to-end check with FakeSessionBackend: SeekTo updates position without exceeding duration.
    let mut backend = FakeSessionBackend::new_demo();
    let mut st_live = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st_live.apply_session_updates(backend.snapshot());
    let open_updates = backend.handle(SessionCommand::OpenSession(SessionId(
        "20261125-143000".to_string(),
    )));
    let _ = st_live.apply_session_updates(open_updates);
    let buf_demo = render_to_buffer(&mut st_live, 80, 24);
    let (_, demo_y) = find_text(&buf_demo, "/ 00:35").expect("demo progress row");
    assert!(find_text_in_row(&buf_demo, demo_y, "00:35").is_some());
    let (dx0, dw) = find_progress_bar_span(&buf_demo, demo_y);

    // Click end of bar -> SeekTo(35_000) -> backend clamps cleanly to 35_000.
    let (_, seek_end) = click(&mut st_live, dx0 + dw - 1, demo_y, t0);
    let TuiAction::Session(cmd) = seek_end else {
        panic!("expected SessionCommand::SeekTo, got {seek_end:?}");
    };
    assert_eq!(cmd, SessionCommand::SeekTo(35_000));
    let upd = backend.handle(cmd);
    let _ = st_live.apply_session_updates(upd);
    assert!(matches!(
        st_live.player_status(),
        PlayerStatus::Open {
            position_ms: 35_000,
            ..
        }
    ));
}
