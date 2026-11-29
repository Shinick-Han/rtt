#[cfg(test)]
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Color, Modifier};
use rtt_core::Timestamp;
use rtt_session_core::{MicMode, SessionCommand, SessionUpdate, TranscriptLine};
use time::UtcOffset;

use crate::screens::player::mouse::progress_bar_seek_ms;
use crate::state::tests::{buffer_to_text, find_substr_x, press, render_to_buffer};
use crate::state::{ActiveTab, TuiAction, TuiState};
use crate::theme::Theme;

#[test]
fn u6_player_keys_and_session_updates_drive_tab_follow_seek_and_close() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::SessionBackend;

    let mut backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::new(UtcOffset::UTC);
    let _ = st.apply_session_updates(backend.snapshot());
    let t0 = Instant::now();

    // Opening session via SessionUpdate::Player switches to Player tab automatically
    let open_id = st.sessions()[0].id.clone();
    let updates = backend.handle(SessionCommand::OpenSession(open_id));
    assert!(st.apply_session_updates(updates));
    assert!(st.is_player_open());
    assert_eq!(st.active_tab(), ActiveTab::Player);
    assert!(st.is_player_following());
    assert_eq!(st.player_transcript().len(), 5);

    // Space -> PlayPause
    assert_eq!(
        st.handle_key(press(KeyCode::Char(' ')), t0),
        (false, TuiAction::Session(SessionCommand::PlayPause))
    );
    // Left/Right -> ±5s; Shift+Left/Right -> ±30s
    assert_eq!(
        st.handle_key(press(KeyCode::Left), t0),
        (false, TuiAction::Session(SessionCommand::SeekBy(-5_000)))
    );
    assert_eq!(
        st.handle_key(press(KeyCode::Right), t0),
        (false, TuiAction::Session(SessionCommand::SeekBy(5_000)))
    );
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT), t0),
        (false, TuiAction::Session(SessionCommand::SeekBy(-30_000)))
    );
    assert_eq!(
        st.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT), t0),
        (false, TuiAction::Session(SessionCommand::SeekBy(30_000)))
    );

    // Down/Up -> disables follow and moves selected sentence; Enter -> SeekToLine
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert!(!st.is_player_following());
    assert_eq!(st.player_selected(), 1);
    assert_eq!(
        st.handle_key(press(KeyCode::Down), t0),
        (true, TuiAction::None)
    );
    assert_eq!(st.player_selected(), 2);
    assert_eq!(
        st.handle_key(press(KeyCode::Enter), t0),
        (false, TuiAction::Session(SessionCommand::SeekToLine(2)))
    );

    // End -> re-enables follow
    assert_eq!(
        st.handle_key(press(KeyCode::End), t0),
        (true, TuiAction::None)
    );
    assert!(st.is_player_following());

    // Esc -> ClosePlayer -> applying Player(Closed) hides Player tab & returns to Sessions
    assert_eq!(
        st.handle_key(press(KeyCode::Esc), t0),
        (false, TuiAction::Session(SessionCommand::ClosePlayer))
    );
    let close_updates = backend.handle(SessionCommand::ClosePlayer);
    assert!(st.apply_session_updates(close_updates));
    assert!(!st.is_player_open());
    assert_eq!(st.active_tab(), ActiveTab::Sessions);
    assert!(st.player_transcript().is_empty());
}

#[test]
fn session_update_transcript_upsert_replaces_and_sorts_by_position() {
    use rtt_session_core::AudioPos;

    let mut st = TuiState::new(UtcOffset::UTC);
    let mk_line = |sentence: u64, offset_ms: u64, src: &str, ko: Option<&str>| TranscriptLine {
        sentence,
        pos: AudioPos { part: 1, offset_ms },
        end_ms: Some(offset_ms + 1_000),
        at: Timestamp::from_millis(1_795_521_600_000),
        source: src.to_string(),
        translation: ko.map(str::to_string),
        speaker: None,
        lang: None,
    };

    assert!(
        st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
            2,
            10_000,
            "Second",
            Some("둘째")
        )))
    );
    assert!(
        st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
            1,
            2_000,
            "First",
            Some("첫째")
        )))
    );
    // Should be sorted by offset_ms
    assert_eq!(st.player_transcript()[0].sentence, 1);
    assert_eq!(st.player_transcript()[1].sentence, 2);

    // Replacing same sentence id updates in place
    assert!(
        st.apply_session_update(SessionUpdate::TranscriptUpsert(mk_line(
            2,
            10_000,
            "Second updated",
            Some("둘째 수정")
        )))
    );
    assert_eq!(st.player_transcript().len(), 2);
    assert_eq!(st.player_transcript()[1].source, "Second updated");
}

#[test]
fn u8_player_screen_renders_title_transcript_highlight_progress_bar_and_empty_state() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

    let mut backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates(backend.snapshot());

    // 1. Open recorded session with 5 transcript lines & seek to line 1 (5s / 35s).
    let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
        "20261125-143000".to_string(),
    ))));
    let _ = st.apply_session_updates(backend.handle(SessionCommand::SeekToLine(1)));
    assert_eq!(st.active_tab(), ActiveTab::Player);

    let buf = render_to_buffer(&mut st, 90, 20);
    let text = buffer_to_text(&buf);
    assert!(
        text.contains("Weekly product meeting"),
        "title missing:\n{text}"
    );
    assert!(
        text.contains("녹음과 재생이 이제 단일 스레드 세션 상태를 공유합니다."),
        "current Korean line missing:\n{text}"
    );
    assert!(
        text.contains("Recording and playback now share"),
        "English line missing:\n{text}"
    );
    assert!(
        text.contains("00:05 / 00:35"),
        "progress time missing:\n{text}"
    );
    assert!(text.contains('━'), "elapsed bar missing:\n{text}");
    assert!(text.contains('─'), "remaining bar missing:\n{text}");
    assert!(
        text.contains("Space Play · ←→ Seek · Enter Jump · Esc Close"),
        "player hints missing:\n{text}"
    );

    // Current line Korean text must use primary + BOLD.
    let (x_cur, y_cur) = (0..buf.area.height)
        .find_map(|y| find_substr_x(&buf, y, "녹음과 재생이").map(|x| (x, y)))
        .expect("find current Korean line");
    assert_eq!(buf[(x_cur, y_cur)].fg, Color::Rgb(0xff, 0xff, 0xff));
    assert!(buf[(x_cur, y_cur)].modifier.contains(Modifier::BOLD));

    // Moving selection with Down highlights the selected sentence with `selected` bg.
    let _ = st.handle_key(
        KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
        Instant::now(),
    );
    let buf_sel = render_to_buffer(&mut st, 90, 20);
    let (x_sel, y_sel) = (0..buf_sel.area.height)
        .find_map(|y| find_substr_x(&buf_sel, y, "Space로 일시정지").map(|x| (x, y)))
        .expect("find selected line");
    assert_eq!(buf_sel[(x_sel, y_sel)].bg, Color::Rgb(0x37, 0x37, 0x3d));

    // 2. Open external clip with zero transcript lines -> shows "No transcript" & live_transcribing.
    let _ = st.apply_session_updates(backend.handle(SessionCommand::ClosePlayer));
    let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
        "20261125-110000".to_string(),
    ))));
    let buf_empty = render_to_buffer(&mut st, 80, 14);
    let text_empty = buffer_to_text(&buf_empty);
    assert!(
        text_empty.contains("No transcript"),
        "screen:\n{text_empty}"
    );
    assert!(
        text_empty.contains("Transcribing live"),
        "screen:\n{text_empty}"
    );
}

#[test]
fn mu5_player_dialogue_layout_and_full_width_selected_background() {
    use crate::fake_backend::FakeSessionBackend;
    use rtt_session_core::{SessionBackend, SessionCommand, SessionId};

    let mut backend = FakeSessionBackend::new_dialogue_demo(MicMode::Transcribe);
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates(backend.snapshot());
    let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
        "20261126-dialogue".to_string(),
    ))));
    // Seek to line 4 (Me, newest line) -> playback highlights last non-Me line 3 (Them), NOT Me!
    let _ = st.apply_session_updates(backend.handle(SessionCommand::SeekToLine(4)));

    let buf = render_to_buffer(&mut st, 80, 22);
    let (x_them, y_them) = (1..20u16)
        .find_map(|y| find_substr_x(&buf, y, "너무 쉽다고?").map(|x| (x, y)))
        .expect("Them line in player");
    assert_eq!(x_them, 2);
    assert_eq!(buf[(x_them, y_them)].fg, Color::Rgb(0xff, 0xff, 0xff));
    assert!(buf[(x_them, y_them)].modifier.contains(Modifier::BOLD));

    let (x_me, y_me) = (1..20u16)
        .find_map(|y| find_substr_x(&buf, y, "Maybe you just need").map(|x| (x, y)))
        .expect("Me line in player");
    assert!(x_me > 2, "Me line must be right-aligned in player");
    assert_eq!(buf[(x_me, y_me)].fg, Color::Rgb(0xc8, 0xc8, 0xc8));
    assert!(!buf[(x_me, y_me)].modifier.contains(Modifier::BOLD));

    // Manually select Me line (index 4 -> Up then Down disables follow and selects line 4).
    let t0 = Instant::now();
    let _ = st.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), t0);
    let _ = st.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), t0);
    let buf_sel = render_to_buffer(&mut st, 80, 22);
    let (_, y_sel_me) = (1..20u16)
        .find_map(|y| find_substr_x(&buf_sel, y, "Maybe you just need").map(|x| (x, y)))
        .expect("selected Me line");

    // MU-5: selected background must cover the FULL content width (x = 2..78) of the Me row!
    for x in 2..78u16 {
        assert_eq!(
            buf_sel[(x, y_sel_me)].bg,
            Color::Rgb(0x37, 0x37, 0x3d),
            "expected full-width selected bg at ({x}, {y_sel_me})"
        );
    }
}

#[test]
fn progress_bar_seek_ms_endpoints_midpoints_and_clamping() {
    assert_eq!(progress_bar_seek_ms(5, 5, 0, 10_000), None);
    assert_eq!(progress_bar_seek_ms(5, 5, 1, 10_000), Some(0));
    assert_eq!(progress_bar_seek_ms(5, 5, 21, 0), Some(0));

    // 21 cells: x0=2..=22, denom=20.
    assert_eq!(progress_bar_seek_ms(2, 2, 21, 100_000), Some(0));
    assert_eq!(progress_bar_seek_ms(7, 2, 21, 100_000), Some(25_000));
    assert_eq!(progress_bar_seek_ms(12, 2, 21, 100_000), Some(50_000));
    assert_eq!(progress_bar_seek_ms(17, 2, 21, 100_000), Some(75_000));
    assert_eq!(progress_bar_seek_ms(22, 2, 21, 100_000), Some(100_000));

    // Out-of-bounds x clamps cleanly to [0, duration_ms].
    assert_eq!(progress_bar_seek_ms(0, 2, 21, 100_000), Some(0));
    assert_eq!(progress_bar_seek_ms(50, 2, 21, 100_000), Some(100_000));

    // Large duration_ms never overflows and never exceeds duration_ms.
    assert_eq!(progress_bar_seek_ms(22, 2, 21, u64::MAX), Some(u64::MAX));
}

fn row_text(buf: &ratatui::buffer::Buffer, y: u16) -> String {
    let mut row = String::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = crate::wrap::display_width(sym).max(1) as u16;
        row.push_str(sym);
        x = x.saturating_add(w);
    }
    row
}

#[test]
fn player_hints_pin_all_candidates_and_click_targets() {
    use crate::chrome::ctx::RenderCtx;
    use crate::chrome::hints::{render_bottom_border_hints, BorderHintState};
    use crate::fake_backend::FakeSessionBackend;
    use crate::hit::{HitMap, HitTarget};
    use crate::keymap::KeyContext;
    use crate::state::DisplayMode;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use rtt_session_core::{SessionBackend, SessionId};
    use throbber_widgets_tui::ThrobberState;

    let mut backend = FakeSessionBackend::new_demo();
    let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
    let _ = st.apply_session_updates(backend.snapshot());
    let _ = st.apply_session_updates(backend.handle(SessionCommand::OpenSession(SessionId(
        "20261125-143000".to_string(),
    ))));
    assert_eq!(st.active_tab(), ActiveTab::Player);

    // 1. Wide (w=60): full candidate with Seek text and 5 distinct click targets.
    let buf_wide = render_to_buffer(&mut st, 60, 14);
    assert_eq!(
        row_text(&buf_wide, 12),
        "╰────────── Space Play · ←→ Seek · Enter Jump · Esc Close ─╯"
    );
    let hits_wide: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 12)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_wide,
        vec![
            HitTarget::Key(KeyCode::Char(' ')),
            HitTarget::Key(KeyCode::Left),
            HitTarget::Key(KeyCode::Right),
            HitTarget::Key(KeyCode::Enter),
            HitTarget::Key(KeyCode::Esc),
        ]
    );
    let seek_x = find_substr_x(&buf_wide, 12, "Seek").expect("Seek label");
    assert_eq!(
        st.hit_map().hit(seek_x, 12),
        None,
        "'Seek' text must not be clickable"
    );

    // 2. Medium (w=40): drops Seek & Enter Jump.
    let buf_med = render_to_buffer(&mut st, 40, 14);
    assert_eq!(
        row_text(&buf_med, 12),
        "╰──────── Space Play · ←→ · Esc Close ─╯"
    );
    let hits_med: Vec<HitTarget> = st
        .hit_map()
        .entries()
        .iter()
        .filter(|(r, _)| r.y == 12)
        .map(|(_, t)| *t)
        .collect();
    assert_eq!(
        hits_med,
        vec![
            HitTarget::Key(KeyCode::Char(' ')),
            HitTarget::Key(KeyCode::Left),
            HitTarget::Key(KeyCode::Right),
            HitTarget::Key(KeyCode::Esc),
        ]
    );

    // 3. Narrow (w=24): shortest candidate `Space · Esc`.
    let area = Rect::new(0, 0, 24, 1);
    let mut buf_narrow = Buffer::empty(area);
    let mut hm_narrow = HitMap::default();
    let mut throbber = ThrobberState::default();
    let mut ctx = RenderCtx {
        theme: Theme::Dark,
        hit_map: &mut hm_narrow,
        throbber: &mut throbber,
        now: Instant::now(),
    };
    render_bottom_border_hints(
        area,
        &BorderHintState {
            context: KeyContext::Player,
            active_tab: ActiveTab::Player,
            display_mode: DisplayMode::Translate,
            lang_panel_open: false,
            reply_open: false,
            reply_generating: false,
            rename_active: false,
            explorer_open: false,
            settings_subview_open: false,
        },
        &mut ctx,
        &mut buf_narrow,
    );
    assert_eq!(row_text(&buf_narrow, 0), "╰──────── Space · Esc ─╯");
    let hits_narrow: Vec<HitTarget> = hm_narrow.entries().iter().map(|(_, t)| *t).collect();
    assert_eq!(
        hits_narrow,
        vec![
            HitTarget::Key(KeyCode::Char(' ')),
            HitTarget::Key(KeyCode::Esc),
        ]
    );
}

#[test]
fn player_keymap_invariants_hold() {
    use crate::hit::HitTarget;
    use crate::keymap::{self, HintItem, KeyContext};

    let ctx = KeyContext::Player;
    let table = keymap::bindings(ctx);
    assert!(!table.is_empty());

    // I-2: no duplicate KeyMatch in Player.
    let mut seen = Vec::new();
    for b in table {
        for &km in b.keys {
            assert!(!seen.contains(&km), "duplicate KeyMatch {km:?} in Player");
            seen.push(km);
        }
    }

    // I-1 & I-3: every hint item resolves and clickable targets round-trip through lookup.
    let candidates = keymap::hint_candidates(ctx, 80);
    assert!(!candidates.is_empty());
    for candidate in candidates {
        for &item in *candidate {
            let id = match item {
                HintItem::Full(id) | HintItem::KeyOnly(id) => id,
                HintItem::Sep | HintItem::Text(_) => continue,
            };
            let b = keymap::find_binding(ctx, id)
                .unwrap_or_else(|| panic!("missing binding {id:?} in Player"));
            if let Some(target) = b.click_target() {
                let ev = match target {
                    HitTarget::Key(code) => KeyEvent::new(code, KeyModifiers::NONE),
                    HitTarget::KeyWith(code, mods) => KeyEvent::new(code, mods),
                    other => panic!("unexpected hint click target {other:?}"),
                };
                let resolved = keymap::lookup(ctx, &ev)
                    .unwrap_or_else(|| panic!("click {ev:?} did not resolve in Player"));
                assert_eq!(resolved.id, b.id, "click mismatch in Player");
            }
        }
    }
}
