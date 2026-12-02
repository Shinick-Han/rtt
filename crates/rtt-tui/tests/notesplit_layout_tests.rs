//! Tests for Notes pane key-points/summary split layout, splitter drag, reset, and persistence
//! (`notesplit-plan` sections 3.1–3.3, 3.5, 6 W1).

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rtt_core::{
    CaptionLocale, EntryState, ExportState, Keynote, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, StatsSnapshot, SummaryState, Timestamp, UiUpdate,
};
use rtt_runtime::app::load_tui_config;
use rtt_session_core::{CaptionLocaleState, LanguageStatus};
use rtt_tui::hit::{HitTarget, DOUBLE_CLICK_MS};
use rtt_tui::layout::{
    drag_splitter_pct, live_layout, notes_split, notes_split_with_header, LiveLayoutFlags,
    NotesSplit, PaneSizes, Splitter, DEFAULT_NOTES_WIDTH_PCT, DEFAULT_SUMMARY_HEIGHT_PCT,
    DEFAULT_SUMMARY_WIDTH_PCT, MIN_KEYNOTES_SUB_HEIGHT, MIN_NOTES_SUB_HEIGHT, MIN_NOTES_SUB_WIDTH,
    NOTES_WIDE_HEADER_LINES, PANE_PCT_MAX, PANE_PCT_MIN,
};
use rtt_tui::test_support::render_to_buffer;
use rtt_tui::{persist_layout_config, LiveFocus, TuiState};
use time::UtcOffset;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_notesplit_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn mouse_ev(kind: MouseEventKind, x: u16, y: u16, modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    }
}

fn sample_notes_with_summary(summary: SummaryState, review: ReviewState) -> NotesView {
    NotesView {
        id: Some(NoteId("20261129-143000".to_string())),
        title: "RTT 2026-11-29 14:30".to_string(),
        lines: 18,
        keynotes: vec![
            Keynote {
                at: Timestamp::from_millis(1_764_426_600_000),
                text: "First key point from the conversation.".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp::from_millis(1_764_426_720_000),
                text: "Second key point tracking follow-up actions.".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            },
        ],
        updating: false,
        summary,
        review,
    }
}

fn make_live_state_with_summary() -> TuiState {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
        target: Lang::Ko,
    });
    st.apply_update(UiUpdate::Stats(StatsSnapshot {
        today_usd: 0.05,
        partial_translation_on: true,
        ..Default::default()
    }));
    st.apply_update(UiUpdate::HistoryLoaded(vec![LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(1_764_426_600_000),
        state: EntryState::Done,
        source: "Let us finalize the release layout today.".to_string(),
        translation: Some("We will finalize the release layout today.".to_string()),
        lang: Some(Lang::Ko),
        speaker: None,
        speaker_label: None,
    }]));
    st.apply_update(UiUpdate::NotesExport(ExportState::Local));
    st.apply_update(UiUpdate::Notes(sample_notes_with_summary(
        SummaryState::Done {
            at: Timestamp::from_millis(1_764_426_900_000),
            markdown: "## Summary\n- Split key points and summary panes.".to_string(),
        },
        ReviewState::Idle,
    )));
    st
}

fn assert_wide_split_partition(notes: Rect, split: NotesSplit) {
    let summary = split.summary.expect("expected wide split summary rect");
    let (splitter_rect, kind) = split.splitter.expect("expected wide splitter");
    assert_eq!(kind, Splitter::SummaryHeight);
    assert_eq!(split.keynotes.x, notes.x);
    assert_eq!(split.keynotes.y, notes.y);
    assert_eq!(split.keynotes.width, notes.width);
    assert_eq!(summary.x, notes.x);
    assert_eq!(summary.width, notes.width);
    assert_eq!(summary.y, split.keynotes.y + split.keynotes.height);
    assert_eq!(split.keynotes.height + summary.height, notes.height);
    // Wide layout: the first row of summary is the draggable divider line.
    assert_eq!(
        splitter_rect,
        Rect::new(summary.x, summary.y, summary.width, 1)
    );
}

fn assert_narrow_split_partition(notes: Rect, split: NotesSplit) {
    let summary = split.summary.expect("expected narrow split summary rect");
    let (splitter_rect, kind) = split.splitter.expect("expected narrow splitter");
    assert_eq!(kind, Splitter::SummaryWidth);
    assert_eq!(split.keynotes.x, notes.x);
    assert_eq!(split.keynotes.y, notes.y);
    assert_eq!(split.keynotes.height, notes.height);
    assert_eq!(splitter_rect.x, split.keynotes.x + split.keynotes.width);
    assert_eq!(splitter_rect.y, notes.y);
    assert_eq!(splitter_rect.width, 1);
    assert_eq!(splitter_rect.height, notes.height);
    assert_eq!(summary.x, splitter_rect.x + 1);
    assert_eq!(summary.y, notes.y);
    assert_eq!(summary.height, notes.height);
    assert_eq!(split.keynotes.width + 1 + summary.width, notes.width);
}

#[test]
fn w1_notes_split_wide_default_extremes_minimums_and_two_line_header() {
    let defaults = PaneSizes::default();
    assert_eq!(defaults.summary_height_pct, DEFAULT_SUMMARY_HEIGHT_PCT);
    assert_eq!(defaults.summary_width_pct, DEFAULT_SUMMARY_WIDTH_PCT);
    assert!(!defaults.is_custom(Splitter::SummaryHeight));
    assert!(!defaults.is_custom(Splitter::SummaryWidth));

    // Default 50% on even (20) and odd (21) heights.
    let notes_20 = Rect::new(72, 1, 47, 20);
    let split_20 = notes_split(notes_20, true, true, &defaults);
    assert_wide_split_partition(notes_20, split_20);
    assert_eq!(split_20.keynotes.height, 10);
    assert_eq!(split_20.summary.unwrap().height, 10);

    let notes_21 = Rect::new(72, 1, 47, 21);
    let split_21 = notes_split(notes_21, true, true, &defaults);
    assert_wide_split_partition(notes_21, split_21);
    assert_eq!(split_21.summary.unwrap().height, 11); // round(21 * 50 / 100) = 11
    assert_eq!(split_21.keynotes.height, 10);

    // Extreme percentages 10% and 90% clamp to MIN_NOTES_SUB_HEIGHT (3) and 2-line header min (4).
    let pct_10 = PaneSizes::from_optional(None, None, None, Some(PANE_PCT_MIN), None);
    let split_10 = notes_split(notes_20, true, true, &pct_10);
    assert_wide_split_partition(notes_20, split_10);
    assert_eq!(split_10.summary.unwrap().height, MIN_NOTES_SUB_HEIGHT); // 20*10% = 2 -> clamped to 3
    assert_eq!(split_10.keynotes.height, 17);

    let pct_90 = PaneSizes::from_optional(None, None, None, Some(PANE_PCT_MAX), None);
    let split_90 = notes_split(notes_20, true, true, &pct_90);
    assert_wide_split_partition(notes_20, split_90);
    assert_eq!(split_90.keynotes.height, MIN_KEYNOTES_SUB_HEIGHT); // 2-line header + 2 = 4
    assert_eq!(split_90.summary.unwrap().height, 16);

    // Minimum height boundary with default 2-line header (4 + 3 = 7).
    assert_eq!(NOTES_WIDE_HEADER_LINES, 2);
    assert_eq!(MIN_KEYNOTES_SUB_HEIGHT, 4);
    let too_short = Rect::new(72, 1, 47, 6);
    assert_eq!(
        notes_split(too_short, true, true, &defaults),
        NotesSplit::unsplit(too_short)
    );

    let exact_min = Rect::new(72, 1, 47, 7);
    let split_min = notes_split(exact_min, true, true, &defaults);
    assert_wide_split_partition(exact_min, split_min);
    assert_eq!(split_min.keynotes.height, 4);
    assert_eq!(split_min.summary.unwrap().height, 3);

    // Explicit header line counts: 1-line header -> min 3 (total 6); 2-line header -> min 4 (total 7).
    let one_line = notes_split_with_header(too_short, true, true, 1, &defaults);
    assert_wide_split_partition(too_short, one_line);
    assert_eq!(one_line.keynotes.height, 3);
    assert_eq!(one_line.summary.unwrap().height, 3);

    let two_line_short = notes_split_with_header(too_short, true, true, 2, &defaults);
    assert_eq!(two_line_short, NotesSplit::unsplit(too_short));

    // has_summary == false never splits.
    assert_eq!(
        notes_split(notes_20, true, false, &pct_90),
        NotesSplit::unsplit(notes_20)
    );
}

#[test]
fn w1_notes_split_narrow_default_extremes_minimums_and_fallback() {
    let defaults = PaneSizes::default();

    // Narrow 80x24 -> notes width 78 (avail 77): 50% rounds to 39 summary, 38 keynotes, 1 splitter.
    let notes_78 = Rect::new(1, 10, 78, 6);
    let split_78 = notes_split(notes_78, false, true, &defaults);
    assert_narrow_split_partition(notes_78, split_78);
    assert_eq!(split_78.keynotes.width, 38);
    assert_eq!(split_78.summary.unwrap().width, 39);
    assert_eq!(split_78.splitter.unwrap().0, Rect::new(39, 10, 1, 6));

    // Extreme percentages 10% and 90% clamp to MIN_NOTES_SUB_WIDTH (24) on each side.
    let pct_10 = PaneSizes::from_optional(None, None, None, None, Some(PANE_PCT_MIN));
    let split_10 = notes_split(notes_78, false, true, &pct_10);
    assert_narrow_split_partition(notes_78, split_10);
    assert_eq!(split_10.summary.unwrap().width, MIN_NOTES_SUB_WIDTH);
    assert_eq!(split_10.keynotes.width, 77 - MIN_NOTES_SUB_WIDTH);

    let pct_90 = PaneSizes::from_optional(None, None, None, None, Some(PANE_PCT_MAX));
    let split_90 = notes_split(notes_78, false, true, &pct_90);
    assert_narrow_split_partition(notes_78, split_90);
    assert_eq!(split_90.keynotes.width, MIN_NOTES_SUB_WIDTH);
    assert_eq!(split_90.summary.unwrap().width, 77 - MIN_NOTES_SUB_WIDTH);

    // Minimum width boundary: 24 + 1 + 24 = 49 fits; 48 does not split.
    let too_narrow = Rect::new(1, 10, 48, 6);
    assert_eq!(
        notes_split(too_narrow, false, true, &defaults),
        NotesSplit::unsplit(too_narrow)
    );

    let exact_min = Rect::new(1, 10, 49, 6);
    let split_min = notes_split(exact_min, false, true, &defaults);
    assert_narrow_split_partition(exact_min, split_min);
    assert_eq!(split_min.keynotes.width, MIN_NOTES_SUB_WIDTH);
    assert_eq!(split_min.summary.unwrap().width, MIN_NOTES_SUB_WIDTH);

    // has_summary == false or degenerate rects stay unsplit.
    assert_eq!(
        notes_split(notes_78, false, false, &pct_90),
        NotesSplit::unsplit(notes_78)
    );
    let empty_h = Rect::new(1, 10, 78, 0);
    assert_eq!(
        notes_split(empty_h, false, true, &defaults),
        NotesSplit::unsplit(empty_h)
    );
}

#[test]
fn w1_live_layout_idle_summary_matches_existing_layout_and_has_visible_summary_rules() {
    let default_prefs = PaneSizes::default();
    let custom_prefs = PaneSizes::from_optional(Some(45), Some(40), Some(25), Some(70), Some(30));

    // When has_summary is false, custom summary percentages must not alter LiveLayout at all.
    for (w, h) in [(50u16, 13u16), (78, 21), (100, 27), (118, 27), (140, 35)] {
        let interior = Rect::new(1, 1, w, h);
        let flags = LiveLayoutFlags {
            has_summary: false,
            ..LiveLayoutFlags::default()
        };
        let l_def = live_layout(interior, &default_prefs, flags);
        let l_with_summary_only = live_layout(
            interior,
            &PaneSizes::from_optional(None, None, None, Some(75), Some(25)),
            flags,
        );
        assert_eq!(l_def, l_with_summary_only);
        assert!(!l_def
            .splitters
            .iter()
            .any(|(_, s)| matches!(s, Splitter::SummaryHeight | Splitter::SummaryWidth)));
        assert_eq!(l_def.notes_split, l_def.notes.map(NotesSplit::unsplit));

        let l_custom = live_layout(interior, &custom_prefs, flags);
        assert!(!l_custom
            .splitters
            .iter()
            .any(|(_, s)| matches!(s, Splitter::SummaryHeight | Splitter::SummaryWidth)));
        assert_eq!(
            l_custom.notes_split,
            l_custom.notes.map(NotesSplit::unsplit)
        );
    }

    // TuiState::has_visible_summary checks current note or previous note (summary or review).
    let mut st = TuiState::new(UtcOffset::UTC);
    assert!(!st.has_visible_summary());

    // Previous note with Idle summary and Idle review -> false.
    st.apply_update(UiUpdate::PreviousNote(sample_notes_with_summary(
        SummaryState::Idle,
        ReviewState::Idle,
    )));
    assert!(st.is_showing_previous_note());
    assert!(!st.has_visible_summary());

    // Previous note with Done summary -> true.
    st.apply_update(UiUpdate::PreviousNote(sample_notes_with_summary(
        SummaryState::Done {
            at: Timestamp::from_millis(1_764_426_900_000),
            markdown: "- Done".to_string(),
        },
        ReviewState::Idle,
    )));
    assert!(st.is_showing_previous_note());
    assert!(st.has_visible_summary());

    // Current note receives a keynote (still Idle summary/review) -> replaces previous note -> false.
    st.apply_update(UiUpdate::Notes(sample_notes_with_summary(
        SummaryState::Idle,
        ReviewState::Idle,
    )));
    assert!(!st.is_showing_previous_note());
    assert!(!st.has_visible_summary());

    // Non-idle review alone -> true.
    st.apply_update(UiUpdate::Notes(sample_notes_with_summary(
        SummaryState::Idle,
        ReviewState::Drafting,
    )));
    assert!(st.has_visible_summary());

    // Generating summary -> true; Failed summary -> true.
    st.apply_update(UiUpdate::Notes(sample_notes_with_summary(
        SummaryState::Generating {
            text: String::new(),
        },
        ReviewState::Idle,
    )));
    assert!(st.has_visible_summary());

    st.apply_update(UiUpdate::Notes(sample_notes_with_summary(
        SummaryState::Failed {
            message: "rate limited".to_string(),
        },
        ReviewState::Idle,
    )));
    assert!(st.has_visible_summary());
}

#[test]
fn w1_drag_summary_splitters_wide_and_narrow_saves_once_on_release() {
    let dir = temp_dir("drag_summary");
    fs::write(dir.join("tui.json"), "{\n  \"unknown_keep\": \"yes\"\n}\n").expect("seed tui.json");

    // 1. Wide 120x30 -> SummaryHeight drag updates live, saves once on release, keeps focus.
    let mut st = make_live_state_with_summary();
    let _ = render_to_buffer(&mut st, 120, 30);
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    let wide_sep_y = (1..28u16)
        .find(|&y| st.hit_map().hit(90, y) == Some(HitTarget::Splitter(Splitter::SummaryHeight)))
        .expect("SummaryHeight splitter registered in wide hit_map");

    let t0 = Instant::now();
    // Click and release without moving does not schedule a save.
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            90,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            90,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(50),
    );
    assert_eq!(st.take_pending_layout_save(), None);

    // Start a real drag after the double-click window.
    let t1 = t0 + Duration::from_millis(DOUBLE_CLICK_MS + 100);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            90,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t1,
    );
    let target_y = wide_sep_y.saturating_sub(3);
    let (changed1, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            10, // drag continues even outside notes x-range
            target_y,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(20),
    );
    assert!(changed1);
    assert_eq!(
        st.take_pending_layout_save(),
        None,
        "must not save mid-drag"
    );
    assert_eq!(st.live_focus(), LiveFocus::Translation);

    let (changed2, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            10,
            target_y.saturating_sub(1),
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(40),
    );
    assert!(changed2);
    assert_eq!(st.take_pending_layout_save(), None, "still mid-drag");

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            10,
            target_y.saturating_sub(1),
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(60),
    );
    let saved_wide = st
        .take_pending_layout_save()
        .expect("drag release schedules exactly 1 save");
    assert_eq!(st.take_pending_layout_save(), None);
    assert!(saved_wide.is_custom(Splitter::SummaryHeight));
    assert!(saved_wide.summary_height_pct > DEFAULT_SUMMARY_HEIGHT_PCT);

    // Re-rendering reflects the new splitter row immediately.
    let _ = render_to_buffer(&mut st, 120, 30);
    let new_wide_sep_y = (1..28u16)
        .find(|&y| st.hit_map().hit(90, y) == Some(HitTarget::Splitter(Splitter::SummaryHeight)))
        .expect("moved SummaryHeight splitter");
    assert!(new_wide_sep_y < wide_sep_y);

    persist_layout_config(&dir, saved_wide);
    let loaded_wide = load_tui_config(&dir);
    assert!(loaded_wide.notices.is_empty());
    assert_eq!(
        loaded_wide.config.layout.summary_height,
        Some(saved_wide.summary_height_pct)
    );

    // 2. Narrow 80x24 -> SummaryWidth drag updates live, saves once on release.
    let _ = render_to_buffer(&mut st, 80, 24);
    let narrow_sep = (1..79u16)
        .find_map(|x| {
            (1..22u16).find_map(|y| {
                (st.hit_map().hit(x, y) == Some(HitTarget::Splitter(Splitter::SummaryWidth)))
                    .then_some((x, y))
            })
        })
        .expect("SummaryWidth splitter registered in narrow hit_map");

    let t2 = t1 + Duration::from_millis(DOUBLE_CLICK_MS + 200);
    // Modifier drag must be ignored.
    let (mod_changed, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            narrow_sep.0,
            narrow_sep.1,
            KeyModifiers::SHIFT,
        ),
        t2,
    );
    assert!(!mod_changed);

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            narrow_sep.0,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t2 + Duration::from_millis(10),
    );
    let target_x = narrow_sep.0.saturating_sub(8);
    let (narrow_changed, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Drag(MouseButton::Left),
            target_x,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t2 + Duration::from_millis(30),
    );
    assert!(narrow_changed);
    assert_eq!(st.take_pending_layout_save(), None);

    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            target_x,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t2 + Duration::from_millis(50),
    );
    let saved_narrow = st
        .take_pending_layout_save()
        .expect("narrow drag release schedules 1 save");
    assert_eq!(st.take_pending_layout_save(), None);
    assert!(saved_narrow.is_custom(Splitter::SummaryWidth));
    assert!(saved_narrow.summary_width_pct > DEFAULT_SUMMARY_WIDTH_PCT);

    persist_layout_config(&dir, saved_narrow);
    let loaded_both = load_tui_config(&dir);
    assert_eq!(
        loaded_both.config.layout.summary_height,
        Some(saved_wide.summary_height_pct)
    );
    assert_eq!(
        loaded_both.config.layout.summary_width,
        Some(saved_narrow.summary_width_pct)
    );
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("tui.json")).expect("read"))
            .expect("json");
    assert_eq!(raw["unknown_keep"], "yes");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn w1_double_click_summary_splitters_resets_only_that_value_and_saves_once() {
    let dir = temp_dir("double_click_summary");
    let mut st = make_live_state_with_summary();
    let custom = PaneSizes::from_optional(Some(45), None, None, Some(70), Some(32));
    st.set_pane_sizes(custom);
    persist_layout_config(&dir, custom);

    // 1. Wide 120x30: double-click SummaryHeight resets only summary_height.
    let _ = render_to_buffer(&mut st, 120, 30);
    let wide_sep_y = (1..28u16)
        .find(|&y| st.hit_map().hit(95, y) == Some(HitTarget::Splitter(Splitter::SummaryHeight)))
        .expect("custom SummaryHeight splitter");

    let t0 = Instant::now();
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            95,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t0,
    );
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            95,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(30),
    );
    assert_eq!(st.take_pending_layout_save(), None);

    let (reset_wide, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            95,
            wide_sep_y,
            KeyModifiers::NONE,
        ),
        t0 + Duration::from_millis(120),
    );
    assert!(reset_wide);
    let pending_wide = st
        .take_pending_layout_save()
        .expect("double-click schedules 1 save");
    assert_eq!(st.take_pending_layout_save(), None);
    assert!(!pending_wide.is_custom(Splitter::SummaryHeight));
    assert_eq!(pending_wide.summary_height_pct, DEFAULT_SUMMARY_HEIGHT_PCT);
    assert!(pending_wide.is_custom(Splitter::NotesWidth));
    assert_eq!(pending_wide.notes_width_pct, 45);
    assert!(pending_wide.is_custom(Splitter::SummaryWidth));
    assert_eq!(pending_wide.summary_width_pct, 32);

    persist_layout_config(&dir, pending_wide);
    let after_wide = load_tui_config(&dir);
    assert_eq!(after_wide.config.layout.summary_height, None);
    assert_eq!(after_wide.config.layout.summary_width, Some(32));
    assert_eq!(after_wide.config.layout.notes_width, Some(45));

    // 2. Narrow 80x24: double-click SummaryWidth resets only summary_width.
    let _ = render_to_buffer(&mut st, 80, 24);
    let narrow_sep = (1..79u16)
        .find_map(|x| {
            (1..22u16).find_map(|y| {
                (st.hit_map().hit(x, y) == Some(HitTarget::Splitter(Splitter::SummaryWidth)))
                    .then_some((x, y))
            })
        })
        .expect("custom SummaryWidth splitter");

    let t1 = t0 + Duration::from_millis(DOUBLE_CLICK_MS + 200);
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            narrow_sep.0,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t1,
    );
    let _ = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Up(MouseButton::Left),
            narrow_sep.0,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(30),
    );
    let (reset_narrow, _) = st.handle_mouse(
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            narrow_sep.0,
            narrow_sep.1,
            KeyModifiers::NONE,
        ),
        t1 + Duration::from_millis(120),
    );
    assert!(reset_narrow);
    let pending_narrow = st
        .take_pending_layout_save()
        .expect("double-click narrow schedules 1 save");
    assert_eq!(st.take_pending_layout_save(), None);
    assert!(!pending_narrow.is_custom(Splitter::SummaryWidth));
    assert_eq!(pending_narrow.summary_width_pct, DEFAULT_SUMMARY_WIDTH_PCT);
    assert_eq!(pending_narrow.notes_width_pct, 45);
    assert_ne!(pending_narrow.notes_width_pct, DEFAULT_NOTES_WIDTH_PCT);

    persist_layout_config(&dir, pending_narrow);
    let after_narrow = load_tui_config(&dir);
    assert_eq!(after_narrow.config.layout.summary_height, None);
    assert_eq!(after_narrow.config.layout.summary_width, None);
    assert_eq!(after_narrow.config.layout.notes_width, Some(45));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn w1_notesplit_boundary_positions_and_drag_math_capture_120x30_and_80x24() {
    let flags_summary = LiveLayoutFlags {
        has_summary: true,
        ..LiveLayoutFlags::default()
    };

    // Wide 120x30 -> framed interior 118x27 (timeline takes y=27, body=26, Say=6+1 -> upper_h=19).
    let int_120x30 = Rect::new(1, 1, 118, 27);
    let l_wide_50 = live_layout(int_120x30, &PaneSizes::default(), flags_summary);
    let notes_wide = l_wide_50.notes.expect("wide notes");
    let ns_wide_50 = l_wide_50.notes_split.expect("wide notes_split");
    assert_wide_split_partition(notes_wide, ns_wide_50);
    assert_eq!(notes_wide, Rect::new(72, 1, 47, 19));
    assert_eq!(ns_wide_50.keynotes, Rect::new(72, 1, 47, 9));
    assert_eq!(ns_wide_50.summary, Some(Rect::new(72, 10, 47, 10)));
    assert_eq!(
        l_wide_50.splitter_rect(Splitter::SummaryHeight),
        Some(Rect::new(72, 10, 47, 1))
    );

    // Drag to y=7 -> raw_h = 20 - 7 = 13 -> cells_to_pct(13, 19) = 68%.
    let pct_68 = drag_splitter_pct(
        Splitter::SummaryHeight,
        int_120x30,
        &PaneSizes::default(),
        flags_summary,
        90,
        7,
    )
    .expect("pct at y=7");
    assert_eq!(pct_68, 68);
    let prefs_68 = PaneSizes::from_optional(None, None, None, Some(pct_68), None);
    let l_wide_68 = live_layout(int_120x30, &prefs_68, flags_summary);
    assert_eq!(
        l_wide_68.splitter_rect(Splitter::SummaryHeight),
        Some(Rect::new(72, 7, 47, 1))
    );
    assert_eq!(
        l_wide_68.notes_split.unwrap().keynotes,
        Rect::new(72, 1, 47, 6)
    );
    assert_eq!(
        l_wide_68.notes_split.unwrap().summary,
        Some(Rect::new(72, 7, 47, 13))
    );

    // Drag past top edge (y=0) clamps keynotes to MIN_KEYNOTES_SUB_HEIGHT (4) -> summary 15 (79%).
    let pct_top = drag_splitter_pct(
        Splitter::SummaryHeight,
        int_120x30,
        &PaneSizes::default(),
        flags_summary,
        90,
        0,
    )
    .expect("clamped top pct");
    assert_eq!(pct_top, 79);

    // Drag past bottom edge (y=25) clamps summary to MIN_NOTES_SUB_HEIGHT (3) -> 16%.
    let pct_bot = drag_splitter_pct(
        Splitter::SummaryHeight,
        int_120x30,
        &PaneSizes::default(),
        flags_summary,
        90,
        25,
    )
    .expect("clamped bottom pct");
    assert_eq!(pct_bot, 16);

    // Narrow 80x24 -> framed interior 78x21 (timeline at y=21, Say=5+1 -> upper_h=14 -> notes y=10..15).
    let int_80x24 = Rect::new(1, 1, 78, 21);
    let l_narrow_50 = live_layout(int_80x24, &PaneSizes::default(), flags_summary);
    let notes_narrow = l_narrow_50.notes.expect("narrow notes");
    let ns_narrow_50 = l_narrow_50.notes_split.expect("narrow notes_split");
    assert_narrow_split_partition(notes_narrow, ns_narrow_50);
    assert_eq!(notes_narrow, Rect::new(1, 10, 78, 5));
    assert_eq!(ns_narrow_50.keynotes, Rect::new(1, 10, 38, 5));
    assert_eq!(
        l_narrow_50.splitter_rect(Splitter::SummaryWidth),
        Some(Rect::new(39, 10, 1, 5))
    );
    assert_eq!(ns_narrow_50.summary, Some(Rect::new(40, 10, 39, 5)));

    // Drag narrow SummaryWidth to x=30 -> raw_w = 79 - 31 = 48 -> cells_to_pct(48, 77) = 62%.
    let pct_w62 = drag_splitter_pct(
        Splitter::SummaryWidth,
        int_80x24,
        &PaneSizes::default(),
        flags_summary,
        30,
        12,
    )
    .expect("narrow pct at x=30");
    assert_eq!(pct_w62, 62);
    let prefs_w62 = PaneSizes::from_optional(None, None, None, None, Some(pct_w62));
    let l_narrow_62 = live_layout(int_80x24, &prefs_w62, flags_summary);
    assert_eq!(
        l_narrow_62.splitter_rect(Splitter::SummaryWidth),
        Some(Rect::new(30, 10, 1, 5))
    );
    assert_eq!(
        l_narrow_62.notes_split.unwrap().keynotes,
        Rect::new(1, 10, 29, 5)
    );
    assert_eq!(
        l_narrow_62.notes_split.unwrap().summary,
        Some(Rect::new(31, 10, 48, 5))
    );

    // Narrow 52x16 -> framed interior 50x13: notes hidden (upper_h = 9 < 12), no summary splitter.
    let int_52x16 = Rect::new(1, 1, 50, 13);
    let l_52 = live_layout(int_52x16, &PaneSizes::default(), flags_summary);
    assert_eq!(l_52.notes, None);
    assert_eq!(l_52.notes_split, None);
    assert_eq!(l_52.splitter_rect(Splitter::SummaryWidth), None);

    // Narrow 50x24 -> interior width 48 (< 49 needed for 24+1+24): notes shown, stays unsplit.
    let int_50x24 = Rect::new(1, 1, 48, 21);
    let l_50 = live_layout(int_50x24, &PaneSizes::default(), flags_summary);
    let notes_48 = l_50.notes.expect("notes shown in 48x21");
    assert_eq!(notes_48.width, 48);
    assert_eq!(l_50.notes_split, Some(NotesSplit::unsplit(notes_48)));
    assert_eq!(l_50.splitter_rect(Splitter::SummaryWidth), None);
}
