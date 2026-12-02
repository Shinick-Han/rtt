use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Color;
use rtt_core::{
    ComposeId, ComposeState, EntryState, Keynote, KeynoteKind, Lang, LogEntry, NoteId, NotesView,
    ReviewState, SentenceId, Speaker, SummaryState, Timestamp, UiCommand, UiUpdate,
};
use time::UtcOffset;

use crate::chrome::SCROLLBAR_THUMB_SYMBOL;
use crate::current_renderer::BoldCurrentRenderer;
use crate::hit::{HitTarget, MouseInput, ScrollTarget};
use crate::screens::live::render::render_live_content;
use crate::screens::live::say::SayEntry;
use crate::screens::live::timeline_bar::{render_timeline_bar, TimelineDragState, TimelinePopover};
use crate::screens::live::OLDER_HISTORY_PAGE_LIMIT;
use crate::selection::{PaneViewport, SelectableLine, SelectablePane, Selection};
use crate::state::{ActiveTab, TuiAction, TuiState};
use crate::test_support::{buffer_to_text, render_to_buffer};
use crate::theme::Theme;

type SelectableLineTuple<'a> = (&'a str, usize, bool, bool, Option<i64>, Option<usize>, bool);

fn make_entry(
    id: u64,
    at_ms: i64,
    source: &str,
    translation: &str,
    speaker: Option<Speaker>,
) -> LogEntry {
    LogEntry {
        id: SentenceId(id),
        at: Timestamp(at_ms),
        source: source.to_string(),
        translation: (!translation.is_empty()).then(|| translation.to_string()),
        state: EntryState::Done,
        speaker,
        lang: None,
        speaker_label: None,
    }
}

fn normal_render_state() -> TuiState {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_theme(Theme::Dark);
    let entries = [
        make_entry(
            1,
            10_000,
            "First line from speaker one.",
            "Translated first line alpha beta",
            None,
        ),
        make_entry(
            2,
            20_000,
            "Second longer source line wraps cleanly.",
            "Translated second line gamma delta",
            None,
        ),
        make_entry(
            3,
            30_000,
            "Third source line here.",
            "Translated third line epsilon",
            None,
        ),
        make_entry(
            4,
            40_000,
            "Fourth current sentence line.",
            "Translated fourth current line",
            None,
        ),
    ];
    for entry in entries {
        state.apply_update(UiUpdate::EntryUpsert(entry));
    }
    state
}

fn dialogue_render_state() -> TuiState {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_theme(Theme::Dark);
    let entries = [
        make_entry(
            1,
            10_000,
            "Them first source line.",
            "Them first translation text",
            Some(Speaker::Them),
        ),
        make_entry(
            2,
            20_000,
            "Me reply in the middle wraps.",
            "Me middle gloss",
            Some(Speaker::Me),
        ),
        make_entry(
            3,
            30_000,
            "Them highlighted current line.",
            "Them highlighted translation",
            Some(Speaker::Them),
        ),
        make_entry(
            4,
            40_000,
            "Me trailing reply at bottom.",
            "",
            Some(Speaker::Me),
        ),
    ];
    for entry in entries {
        state.apply_update(UiUpdate::EntryUpsert(entry));
    }
    state
}

fn highlighted_cells(buf: &Buffer) -> Vec<(u16, u16)> {
    let selected_bg = Color::Rgb(0x37, 0x37, 0x3d);
    let mut out = Vec::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            if buf[(x, y)].bg == selected_bg {
                out.push((x, y));
            }
        }
    }
    out
}

fn scrollbar_cells(buf: &Buffer, sb_area: Rect) -> Vec<(u16, u16)> {
    let mut out = Vec::new();
    for y in sb_area.y..sb_area.y.saturating_add(sb_area.height) {
        for x in sb_area.x..sb_area.x.saturating_add(sb_area.width) {
            if buf[(x, y)].symbol() == SCROLLBAR_THUMB_SYMBOL {
                out.push((x, y));
            }
        }
    }
    out
}

fn to_selectable_tuples(lines: &[SelectableLine]) -> Vec<SelectableLineTuple<'_>> {
    lines
        .iter()
        .map(|l| {
            (
                l.text.as_str(),
                l.x_offset,
                l.continued,
                l.join_with_space,
                l.timestamp.map(Timestamp::as_millis),
                l.row_index,
                l.copyable,
            )
        })
        .collect()
}

struct RenderExpectation<'a> {
    text: &'a str,
    highlighted: &'a [(u16, u16)],
    scrollbar: &'a [(u16, u16)],
    viewport: PaneViewport,
    lines: &'a [SelectableLineTuple<'a>],
}

fn assert_render_case(
    dialogue: bool,
    scroll_up_lines: usize,
    selection: Option<Selection>,
    text_w: u16,
    height: u16,
    expected: &RenderExpectation<'_>,
) {
    let mut state = if dialogue {
        dialogue_render_state()
    } else {
        normal_render_state()
    };
    let text_area = Rect::new(0, 0, text_w, height);
    let sb_area = Rect::new(text_w, 0, 1, height);
    let renderer = BoldCurrentRenderer;

    let mut warmup = Buffer::empty(Rect::new(0, 0, text_w + 1, height));
    state.hit_map_mut().clear();
    render_live_content(text_area, sb_area, &mut state, &renderer, &mut warmup);

    if scroll_up_lines > 0 {
        assert!(state.scroll_up(scroll_up_lines));
    }
    state.live.selection.selection = selection;

    let mut buf = Buffer::empty(Rect::new(0, 0, text_w + 1, height));
    state.hit_map_mut().clear();
    render_live_content(text_area, sb_area, &mut state, &renderer, &mut buf);

    assert_eq!(buffer_to_text(&buf), expected.text);
    assert_eq!(highlighted_cells(&buf), expected.highlighted);
    assert_eq!(scrollbar_cells(&buf, sb_area), expected.scrollbar);
    assert_eq!(state.live.sb_translation, Some(sb_area));
    assert_eq!(
        state.hit_map().hit(sb_area.x, sb_area.y),
        Some(HitTarget::Scrollbar(ScrollTarget::Translation))
    );
    assert_eq!(state.live.selection.translation.viewport, expected.viewport);
    assert_eq!(
        to_selectable_tuples(state.live.selection.translation.lines.as_slice()),
        expected.lines
    );
}

#[test]
fn r_p1_normal_history_width_24_follow_scrolled_and_selection() {
    const LINES: &[SelectableLineTuple<'_>] = &[
        (
            "Translated first line",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("alpha beta", 0, true, true, Some(10_000), Some(0), true),
        (
            "First line from speaker",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("one.", 0, true, true, Some(10_000), Some(0), true),
        ("", 0, false, false, None, None, true),
        (
            "Translated second line",
            0,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        ("gamma delta", 0, true, true, Some(20_000), Some(1), true),
        (
            "Second longer source",
            0,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        (
            "line wraps cleanly.",
            0,
            true,
            true,
            Some(20_000),
            Some(1),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Translated third line",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("epsilon", 0, true, true, Some(30_000), Some(2), true),
        (
            "Third source line here.",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Translated fourth",
            0,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
        ("current line", 0, true, true, Some(40_000), Some(3), true),
        (
            "Fourth current sentence",
            0,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
        ("line.", 0, true, true, Some(40_000), Some(3), true),
    ];

    let follow_vp = PaneViewport {
        area: Rect::new(0, 0, 24, 8),
        y_base: 0,
        scroll_top: 10,
        visible_lines: 8,
    };
    let follow_text = concat!(
        "Translated third line\n",
        "epsilon\n",
        "Third source line here.\n",
        "\n",
        "Translated fourth\n",
        "current line\n",
        "Fourth current sentence\n",
        "line."
    );
    assert_render_case(
        false,
        0,
        None,
        24,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        false,
        0,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (11, 2),
            head: (13, 10),
        }),
        24,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (3, 2),
                (4, 2),
                (5, 2),
                (6, 2),
                (7, 2),
                (8, 2),
                (9, 2),
                (10, 2),
                (11, 2),
                (12, 2),
                (13, 2),
                (14, 2),
                (15, 2),
                (16, 2),
                (17, 2),
                (18, 2),
                (19, 2),
                (20, 2),
                (21, 2),
                (22, 2),
            ],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );

    let scrolled_vp = PaneViewport {
        area: Rect::new(0, 0, 24, 8),
        y_base: 0,
        scroll_top: 7,
        visible_lines: 8,
    };
    let scrolled_text = concat!(
        "Second longer source\n",
        "line wraps cleanly.\n",
        "\n",
        "Translated third line   │\n",
        "epsilon                 │\n",
        "Third source line here. │\n",
        "                        │\n",
        "Translated fourth"
    );
    let scrolled_sb = &[(24, 3), (24, 4), (24, 5), (24, 6)];
    assert_render_case(
        false,
        3,
        None,
        24,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        false,
        3,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (8, 2),
            head: (10, 10),
        }),
        24,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 1),
                (9, 1),
                (10, 1),
                (11, 1),
                (12, 1),
                (13, 1),
                (14, 1),
                (15, 1),
                (16, 1),
                (17, 1),
                (18, 1),
                (0, 3),
                (1, 3),
                (2, 3),
                (3, 3),
                (4, 3),
                (5, 3),
                (6, 3),
                (7, 3),
                (8, 3),
                (9, 3),
                (10, 3),
            ],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
}

#[test]
fn r_p1_normal_history_width_48_follow_scrolled_and_selection() {
    const LINES: &[SelectableLineTuple<'_>] = &[
        (
            "Translated first line alpha beta",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        (
            "First line from speaker one.",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Translated second line gamma delta",
            0,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        (
            "Second longer source line wraps cleanly.",
            0,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Translated third line epsilon",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        (
            "Third source line here.",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Translated fourth current line",
            0,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
        (
            "Fourth current sentence line.",
            0,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
    ];

    let follow_vp = PaneViewport {
        area: Rect::new(0, 0, 48, 8),
        y_base: 0,
        scroll_top: 3,
        visible_lines: 8,
    };
    let follow_text = concat!(
        "Translated second line gamma delta\n",
        "Second longer source line wraps cleanly.\n",
        "\n",
        "Translated third line epsilon\n",
        "Third source line here.\n",
        "\n",
        "Translated fourth current line\n",
        "Fourth current sentence line."
    );
    assert_render_case(
        false,
        0,
        None,
        48,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        false,
        0,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (4, 2),
            head: (6, 10),
        }),
        48,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 1),
                (9, 1),
                (10, 1),
                (11, 1),
                (12, 1),
                (13, 1),
                (14, 1),
                (15, 1),
                (16, 1),
                (17, 1),
                (18, 1),
                (19, 1),
                (20, 1),
                (21, 1),
                (22, 1),
                (23, 1),
                (24, 1),
                (25, 1),
                (26, 1),
                (27, 1),
                (28, 1),
                (29, 1),
                (30, 1),
                (31, 1),
                (32, 1),
                (33, 1),
                (34, 1),
                (35, 1),
                (36, 1),
                (37, 1),
                (38, 1),
                (39, 1),
                (0, 3),
                (1, 3),
                (2, 3),
                (3, 3),
                (4, 3),
                (5, 3),
                (6, 3),
                (7, 3),
                (8, 3),
                (9, 3),
                (10, 3),
            ],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );

    let scrolled_vp = PaneViewport {
        area: Rect::new(0, 0, 48, 8),
        y_base: 0,
        scroll_top: 0,
        visible_lines: 8,
    };
    let scrolled_text = concat!(
        "Translated first line alpha beta                │\n",
        "First line from speaker one.                    │\n",
        "                                                │\n",
        "Translated second line gamma delta              │\n",
        "Second longer source line wraps cleanly.        │\n",
        "                                                │\n",
        "Translated third line epsilon\n",
        "Third source line here."
    );
    let scrolled_sb = &[(48, 0), (48, 1), (48, 2), (48, 3), (48, 4), (48, 5)];
    assert_render_case(
        false,
        3,
        None,
        48,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        false,
        3,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (1, 2),
            head: (3, 10),
        }),
        48,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 1),
                (9, 1),
                (10, 1),
                (11, 1),
                (12, 1),
                (13, 1),
                (14, 1),
                (15, 1),
                (16, 1),
                (17, 1),
                (18, 1),
                (19, 1),
                (20, 1),
                (21, 1),
                (22, 1),
                (23, 1),
                (24, 1),
                (25, 1),
                (26, 1),
                (27, 1),
                (0, 3),
                (1, 3),
                (2, 3),
                (3, 3),
                (4, 3),
                (5, 3),
                (6, 3),
                (7, 3),
                (8, 3),
                (9, 3),
                (10, 3),
            ],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
}

#[test]
fn r_p1_dialogue_history_width_24_follow_scrolled_and_selection() {
    const LINES: &[SelectableLineTuple<'_>] = &[
        (
            "Them first translation",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("text", 0, true, true, Some(10_000), Some(0), true),
        (
            "Them first source line.",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Me reply in the middle",
            2,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        ("wraps.", 18, true, true, Some(20_000), Some(1), true),
        (
            "Me middle gloss",
            9,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Them highlighted",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("translation", 0, true, true, Some(30_000), Some(2), true),
        (
            "Them highlighted current",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("line.", 0, true, true, Some(30_000), Some(2), true),
        ("", 0, false, false, None, None, true),
        (
            "Me trailing reply at",
            4,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
        ("bottom.", 17, true, true, Some(40_000), Some(3), true),
    ];

    let follow_vp = PaneViewport {
        area: Rect::new(0, 0, 24, 8),
        y_base: 0,
        scroll_top: 7,
        visible_lines: 8,
    };
    let follow_text = concat!(
        "\n",
        "Them highlighted\n",
        "translation\n",
        "Them highlighted current\n",
        "line.\n",
        "\n",
        "    Me trailing reply at\n",
        "                 bottom."
    );
    assert_render_case(
        true,
        0,
        None,
        24,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        true,
        0,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (8, 2),
            head: (10, 10),
        }),
        24,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 1),
                (9, 1),
                (10, 1),
                (11, 1),
                (12, 1),
                (13, 1),
                (14, 1),
                (15, 1),
                (0, 2),
                (1, 2),
                (2, 2),
                (3, 2),
                (4, 2),
                (5, 2),
                (6, 2),
                (7, 2),
                (8, 2),
                (9, 2),
                (10, 2),
                (0, 3),
                (1, 3),
                (2, 3),
                (3, 3),
                (4, 3),
                (5, 3),
                (6, 3),
                (7, 3),
                (8, 3),
                (9, 3),
                (10, 3),
            ],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );

    let scrolled_vp = PaneViewport {
        area: Rect::new(0, 0, 24, 8),
        y_base: 0,
        scroll_top: 4,
        visible_lines: 8,
    };
    let scrolled_text = concat!(
        "  Me reply in the middle\n",
        "                  wraps.\n",
        "         Me middle gloss│\n",
        "                        │\n",
        "Them highlighted        │\n",
        "translation             │\n",
        "Them highlighted current\n",
        "line."
    );
    let scrolled_sb = &[(24, 2), (24, 3), (24, 4), (24, 5)];
    assert_render_case(
        true,
        3,
        None,
        24,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        true,
        3,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (5, 2),
            head: (7, 10),
        }),
        24,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[
                (18, 1),
                (19, 1),
                (20, 1),
                (21, 1),
                (22, 1),
                (23, 1),
                (9, 2),
                (10, 2),
                (11, 2),
                (12, 2),
                (13, 2),
                (14, 2),
                (15, 2),
                (16, 2),
                (17, 2),
                (18, 2),
                (19, 2),
                (20, 2),
                (21, 2),
                (22, 2),
                (23, 2),
            ],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
}

#[test]
fn r_p1_dialogue_history_width_48_follow_scrolled_and_selection() {
    const LINES: &[SelectableLineTuple<'_>] = &[
        (
            "Them first translation text",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        (
            "Them first source line.",
            0,
            false,
            false,
            Some(10_000),
            Some(0),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Me reply in the middle wraps.",
            19,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        (
            "Me middle gloss",
            33,
            false,
            false,
            Some(20_000),
            Some(1),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Them highlighted translation",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        (
            "Them highlighted current line.",
            0,
            false,
            false,
            Some(30_000),
            Some(2),
            true,
        ),
        ("", 0, false, false, None, None, true),
        (
            "Me trailing reply at bottom.",
            20,
            false,
            false,
            Some(40_000),
            Some(3),
            true,
        ),
    ];

    let follow_vp = PaneViewport {
        area: Rect::new(0, 0, 48, 8),
        y_base: 0,
        scroll_top: 2,
        visible_lines: 8,
    };
    let follow_text = concat!(
        "\n",
        "                   Me reply in the middle wraps.\n",
        "                                 Me middle gloss\n",
        "\n",
        "Them highlighted translation\n",
        "Them highlighted current line.\n",
        "\n",
        "                    Me trailing reply at bottom."
    );
    assert_render_case(
        true,
        0,
        None,
        48,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        true,
        0,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (3, 2),
            head: (5, 10),
        }),
        48,
        8,
        &RenderExpectation {
            text: follow_text,
            highlighted: &[
                (19, 1),
                (20, 1),
                (21, 1),
                (22, 1),
                (23, 1),
                (24, 1),
                (25, 1),
                (26, 1),
                (27, 1),
                (28, 1),
                (29, 1),
                (30, 1),
                (31, 1),
                (32, 1),
                (33, 1),
                (34, 1),
                (35, 1),
                (36, 1),
                (37, 1),
                (38, 1),
                (39, 1),
                (40, 1),
                (41, 1),
                (42, 1),
                (43, 1),
                (44, 1),
                (45, 1),
                (46, 1),
                (47, 1),
                (33, 2),
                (34, 2),
                (35, 2),
                (36, 2),
                (37, 2),
                (38, 2),
                (39, 2),
                (40, 2),
                (41, 2),
                (42, 2),
                (43, 2),
                (44, 2),
                (45, 2),
                (46, 2),
                (47, 2),
            ],
            scrollbar: &[],
            viewport: follow_vp,
            lines: LINES,
        },
    );

    let scrolled_vp = PaneViewport {
        area: Rect::new(0, 0, 48, 8),
        y_base: 0,
        scroll_top: 0,
        visible_lines: 8,
    };
    let scrolled_text = concat!(
        "Them first translation text                     │\n",
        "Them first source line.                         │\n",
        "                                                │\n",
        "                   Me reply in the middle wraps.│\n",
        "                                 Me middle gloss│\n",
        "                                                │\n",
        "Them highlighted translation\n",
        "Them highlighted current line."
    );
    let scrolled_sb = &[(48, 0), (48, 1), (48, 2), (48, 3), (48, 4), (48, 5)];
    assert_render_case(
        true,
        3,
        None,
        48,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
    assert_render_case(
        true,
        3,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (1, 2),
            head: (3, 25),
        }),
        48,
        8,
        &RenderExpectation {
            text: scrolled_text,
            highlighted: &[
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 1),
                (9, 1),
                (10, 1),
                (11, 1),
                (12, 1),
                (13, 1),
                (14, 1),
                (15, 1),
                (16, 1),
                (17, 1),
                (18, 1),
                (19, 1),
                (20, 1),
                (21, 1),
                (22, 1),
                (19, 3),
                (20, 3),
                (21, 3),
                (22, 3),
                (23, 3),
                (24, 3),
                (25, 3),
            ],
            scrollbar: scrolled_sb,
            viewport: scrolled_vp,
            lines: LINES,
        },
    );
}

fn timeline_and_scroll_state() -> TuiState {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_theme(Theme::Dark);
    for i in 1..=8u64 {
        state.apply_update(UiUpdate::EntryUpsert(make_entry(
            i,
            (i as i64) * 10_000,
            &format!("Source line {i}"),
            &format!("Translation line {i}"),
            None,
        )));
    }
    let text_area = Rect::new(0, 0, 30, 6);
    let sb_area = Rect::new(30, 0, 1, 6);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 10));
    state.hit_map_mut().clear();
    render_live_content(
        text_area,
        sb_area,
        &mut state,
        &BoldCurrentRenderer,
        &mut buf,
    );
    render_timeline_bar(Rect::new(0, 8, 60, 1), &mut state, &mut buf);
    assert_eq!(state.live.last_total_lines, 23);
    assert_eq!(state.live.last_viewport_height, 6);
    assert_eq!(state.live.sb_translation, Some(sb_area));
    state
}

fn left_down(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

fn left_up(x: u16, y: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn u_p1_scrollbar_drag_to_top_middle_and_same_position() {
    let now = Instant::now();

    // Drag to top from bottom follow: scrolls to 0 and triggers LoadOlderHistory.
    let mut state = timeline_and_scroll_state();
    let res = state.mouse_live(
        MouseInput::ScrollbarDragStart {
            target: ScrollTarget::Translation,
            y: 0,
        },
        now,
    );
    assert_eq!(
        res,
        (
            true,
            TuiAction::Command(UiCommand::LoadOlderHistory {
                before: Timestamp(10_000),
                limit: OLDER_HISTORY_PAGE_LIMIT,
            }),
        )
    );
    assert_eq!(state.live.scroll_top, 0);
    assert!(!state.live.follow);

    // Drag to top again while already loading at top: no-op.
    assert_eq!(
        state.mouse_live(MouseInput::ScrollbarDragMove { y: 0 }, now),
        (false, TuiAction::None)
    );
    assert_eq!(state.live.scroll_top, 0);
    assert!(!state.live.follow);

    // Drag at top when already at top (scroll_top == 0, max_scroll > 0) and not loading yet.
    let mut at_top = timeline_and_scroll_state();
    at_top.live.scroll_top = 0;
    at_top.live.follow = false;
    assert_eq!(
        at_top.mouse_live(
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 0,
            },
            now,
        ),
        (
            true,
            TuiAction::Command(UiCommand::LoadOlderHistory {
                before: Timestamp(10_000),
                limit: OLDER_HISTORY_PAGE_LIMIT,
            }),
        )
    );
    assert_eq!(at_top.live.scroll_top, 0);
    assert!(!at_top.live.follow);

    // Drag to middle from bottom (sb height=6 -> max_p=5, max_scroll=17, y=2 -> round(34/5)=7).
    let mut mid = timeline_and_scroll_state();
    assert_eq!(
        mid.mouse_live(
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 2,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(mid.live.scroll_top, 7);
    assert!(!mid.live.follow);

    // Drag staying at same middle position: no-op.
    assert_eq!(
        mid.mouse_live(MouseInput::ScrollbarDragMove { y: 2 }, now),
        (false, TuiAction::None)
    );
    assert_eq!(mid.live.scroll_top, 7);
    assert!(!mid.live.follow);

    // Drag down to another middle position (y=3 -> round(51/5)=10).
    assert_eq!(
        mid.mouse_live(MouseInput::ScrollbarDragMove { y: 3 }, now),
        (true, TuiAction::None)
    );
    assert_eq!(mid.live.scroll_top, 10);
    assert!(!mid.live.follow);

    assert_eq!(
        mid.mouse_live(MouseInput::ScrollbarDragEnd, now),
        (false, TuiAction::None)
    );
    assert_eq!(mid.live.active_scrollbar_drag, None);

    // Drag staying at bottom while already following: no-op.
    let mut at_bottom = timeline_and_scroll_state();
    assert_eq!(
        at_bottom.mouse_live(
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 5,
            },
            now,
        ),
        (false, TuiAction::None)
    );
    assert_eq!(at_bottom.live.scroll_top, 17);
    assert!(at_bottom.live.follow);
}

#[test]
fn u_p1_scrollbar_drag_bottom_refollows_when_follow_disabled() {
    let now = Instant::now();

    // Already positioned at max_scroll (17) with follow == false: dragging to bottom (y=5)
    // re-engages follow via scroll_down(0).
    let mut state = timeline_and_scroll_state();
    state.live.scroll_top = 17;
    state.live.follow = false;

    assert_eq!(
        state.mouse_live(
            MouseInput::ScrollbarDragStart {
                target: ScrollTarget::Translation,
                y: 5,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(state.live.scroll_top, 17);
    assert!(state.live.follow);

    // Dragging from middle (7) to bottom (y=5) scrolls down and re-engages follow.
    state.live.scroll_top = 7;
    state.live.follow = false;
    assert_eq!(
        state.mouse_live(MouseInput::ScrollbarDragMove { y: 5 }, now),
        (true, TuiAction::None)
    );
    assert_eq!(state.live.scroll_top, 17);
    assert!(state.live.follow);
}

fn click_timeline(state: &mut TuiState, x: u16) -> Option<(bool, TuiAction)> {
    assert_eq!(
        state.try_handle_timeline_mouse(left_down(x, 8)),
        Some((false, TuiAction::None))
    );
    state.try_handle_timeline_mouse(left_up(x, 8))
}

#[test]
fn u_p2_timestamp_jump_backward_forward_top_and_same() {
    // Backward from bottom follow to col=20 (x=27 -> ts=39787 -> row 3 -> line 9).
    let mut state = timeline_and_scroll_state();
    assert_eq!(
        click_timeline(&mut state, 27),
        Some((true, TuiAction::None))
    );
    assert_eq!(state.live.scroll_top, 9);
    assert!(!state.live.follow);

    // Clicking the same timestamp column (line 9 == cur_top) is a no-op.
    assert_eq!(
        click_timeline(&mut state, 27),
        Some((false, TuiAction::None))
    );
    assert_eq!(state.live.scroll_top, 9);
    assert!(!state.live.follow);

    // Backward to col=0 (x=7 -> ts=10000 -> row 0 -> line 0): scrolls to 0 and triggers LoadOlderHistory.
    assert_eq!(
        click_timeline(&mut state, 7),
        Some((
            true,
            TuiAction::Command(UiCommand::LoadOlderHistory {
                before: Timestamp(10_000),
                limit: OLDER_HISTORY_PAGE_LIMIT,
            }),
        ))
    );
    assert_eq!(state.live.scroll_top, 0);
    assert!(!state.live.follow);

    // Forward from top (0) to col=10 (x=17 -> ts=24894 -> row 1 -> line 3).
    assert_eq!(
        click_timeline(&mut state, 17),
        Some((true, TuiAction::None))
    );
    assert_eq!(state.live.scroll_top, 3);
    assert!(!state.live.follow);

    // Forward from line 3 to col=46 (x=53, !is_now -> ts=78511 -> row 7 -> line 21 clamped to 17).
    assert_eq!(
        click_timeline(&mut state, 53),
        Some((true, TuiAction::None))
    );
    assert_eq!(state.live.scroll_top, 17);
    assert!(state.live.follow);

    // Already at top (scroll_top == 0, max_scroll > 0) and not loading yet: requests older history.
    let mut at_top = timeline_and_scroll_state();
    at_top.live.scroll_top = 0;
    at_top.live.follow = false;
    assert_eq!(
        click_timeline(&mut at_top, 7),
        Some((
            true,
            TuiAction::Command(UiCommand::LoadOlderHistory {
                before: Timestamp(10_000),
                limit: OLDER_HISTORY_PAGE_LIMIT,
            }),
        ))
    );
    assert_eq!(at_top.live.scroll_top, 0);
    assert!(!at_top.live.follow);
}

#[test]
fn u_p2_timestamp_jump_bottom_without_follow_and_no_matching_row() {
    // At max_scroll (17) with follow == false: timestamp jump to col=46 (x=53, !is_now,
    // target_top == 17) does NOT re-engage follow (differs from scrollbar drag U-P1).
    let mut state = timeline_and_scroll_state();
    state.live.scroll_top = 17;
    state.live.follow = false;
    assert_eq!(
        click_timeline(&mut state, 53),
        Some((false, TuiAction::None))
    );
    assert_eq!(state.live.scroll_top, 17);
    assert!(!state.live.follow);

    // No matching row: popover jump when row_meta is empty calls jump_translation_to_timestamp
    // directly and leaves scroll_top/follow untouched.
    let mut empty_popover = timeline_and_scroll_state();
    empty_popover.live.scroll_top = 5;
    empty_popover.live.follow = false;
    empty_popover.live.row_meta.clear();
    empty_popover.live.timeline_popover = Some(TimelinePopover {
        col: 10,
        pinned: true,
    });
    empty_popover.live.timeline_popover_items = vec![(Rect::new(10, 4, 20, 1), Timestamp(30_000))];
    assert_eq!(
        empty_popover.try_handle_timeline_mouse(left_down(12, 4)),
        Some((true, TuiAction::None))
    );
    assert_eq!(empty_popover.live.scroll_top, 5);
    assert!(!empty_popover.live.follow);
    assert_eq!(empty_popover.live.timeline_popover, None);

    // No matching row: timeline click release when row_meta is empty returns (false, None).
    let mut empty_click = timeline_and_scroll_state();
    empty_click.live.scroll_top = 5;
    empty_click.live.follow = false;
    empty_click.live.row_meta.clear();
    empty_click.live.timeline_drag = Some(TimelineDragState {
        anchor_x: 27,
        current_x: 27,
        moved: false,
        on_marker: false,
    });
    assert_eq!(
        empty_click.try_handle_timeline_mouse(left_up(27, 8)),
        Some((false, TuiAction::None))
    );
    assert_eq!(empty_click.live.scroll_top, 5);
    assert!(!empty_click.live.follow);
}

fn selection_start_state(now: Instant) -> TuiState {
    let mut state = TuiState::new(UtcOffset::UTC);
    state.set_theme(Theme::Dark);
    for i in 1..=12u64 {
        state.apply_update(UiUpdate::EntryUpsert(make_entry(
            i,
            (i as i64) * 10_000,
            &format!("Live source sentence number {i}."),
            &format!("Live translated sentence number {i}."),
            None,
        )));
    }
    state.apply_update(UiUpdate::Notes(NotesView {
        id: Some(NoteId("note-1".to_string())),
        title: "Test note".to_string(),
        lines: 12,
        keynotes: vec![
            Keynote {
                at: Timestamp(10_000),
                text: "First keynote item".to_string(),
                kind: KeynoteKind::Auto,
            },
            Keynote {
                at: Timestamp(20_000),
                text: "Second keynote item".to_string(),
                kind: KeynoteKind::Pinned,
            },
        ],
        updating: false,
        summary: SummaryState::Idle,
        review: ReviewState::Idle,
    }));
    for i in 1..=8u64 {
        state.live.say.entries.push(SayEntry {
            id: ComposeId(i),
            source: format!("Say source {i}"),
            state: ComposeState::Done {
                text: format!("Say translated {i}"),
                target: Lang::En,
            },
        });
    }
    state.live.say.entries_version = state.live.say.entries_version.wrapping_add(1);
    let _ = render_to_buffer(&mut state, 120, 30);

    state.live.say.copied_id = Some(ComposeId(1));
    state.live.say.copied_until = Some(now + Duration::from_secs(5));
    state.live.selected_note_item = Some(0);
    state.live.pending_note_delete = Some(0);
    state
}

#[test]
fn u_p3_selection_start_drag_and_wheel_on_translation_pane() {
    let now = Instant::now();

    // Drag start on Translation pane: sets selection + dragging, clears note item selection,
    // preserves Say copied indicator.
    let mut drag = selection_start_state(now);
    assert_eq!(
        drag.mouse_live(
            MouseInput::SelectStart {
                target: HitTarget::LivePane,
                anchor_x: 4,
                anchor_y: 2,
                x: 8,
                y: 3,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(
        drag.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (17, 2),
            head: (18, 6),
        })
    );
    assert!(drag.live.selection.dragging);
    assert_eq!(drag.live.say.copied_id, Some(ComposeId(1)));
    assert!(drag.live.say.copied_until.is_some());
    assert_eq!(drag.live.selected_note_item, None);
    assert_eq!(drag.live.pending_note_delete, None);

    // Wheel start on Translation pane (scroll up by WHEEL_STEP=3 from scroll_top=16 -> 13):
    // head maps using the scrolled viewport.
    let mut wheel = selection_start_state(now);
    assert_eq!(
        wheel.mouse_live(
            MouseInput::SelectWheel {
                target: HitTarget::LivePane,
                start: Some((4, 2)),
                down: false,
                x: 8,
                y: 3,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(wheel.live.scroll_top, 13);
    assert!(!wheel.live.follow);
    assert_eq!(
        wheel.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Translation,
            anchor: (17, 2),
            head: (15, 6),
        })
    );
    assert!(wheel.live.selection.dragging);
    assert_eq!(wheel.live.say.copied_id, Some(ComposeId(1)));
    assert!(wheel.live.say.copied_until.is_some());
    assert_eq!(wheel.live.selected_note_item, None);
    assert_eq!(wheel.live.pending_note_delete, None);
}

#[test]
fn u_p3_selection_start_drag_and_wheel_on_say_and_notes_clears_indicators() {
    let now = Instant::now();

    // Drag start on Say pane clears Say copied indicator AND note item selection.
    let mut say_drag = selection_start_state(now);
    assert_eq!(
        say_drag.mouse_live(
            MouseInput::SelectStart {
                target: HitTarget::SayPane,
                anchor_x: 4,
                anchor_y: 22,
                x: 9,
                y: 23,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(
        say_drag.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Say,
            anchor: (12, 2),
            head: (13, 7),
        })
    );
    assert!(say_drag.live.selection.dragging);
    assert_eq!(say_drag.live.say.copied_id, None);
    assert_eq!(say_drag.live.say.copied_until, None);
    assert_eq!(say_drag.live.selected_note_item, None);
    assert_eq!(say_drag.live.pending_note_delete, None);

    // Wheel start on Say pane (scroll up by WHEEL_STEP=3 from say scroll_top=11 -> 8)
    // clears Say copied indicator AND note item selection.
    let mut say_wheel = selection_start_state(now);
    assert_eq!(
        say_wheel.mouse_live(
            MouseInput::SelectWheel {
                target: HitTarget::SayEntry(0),
                start: Some((4, 22)),
                down: false,
                x: 9,
                y: 23,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(say_wheel.live.say.scroll_top, 8);
    assert!(!say_wheel.live.say.follow);
    assert_eq!(
        say_wheel.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Say,
            anchor: (12, 2),
            head: (10, 7),
        })
    );
    assert!(say_wheel.live.selection.dragging);
    assert_eq!(say_wheel.live.say.copied_id, None);
    assert_eq!(say_wheel.live.say.copied_until, None);
    assert_eq!(say_wheel.live.selected_note_item, None);
    assert_eq!(say_wheel.live.pending_note_delete, None);

    // Drag start on Notes pane clears note item selection and preserves Say copied indicator.
    let mut notes_drag = selection_start_state(now);
    assert_eq!(
        notes_drag.mouse_live(
            MouseInput::SelectStart {
                target: HitTarget::NoteItem(0),
                anchor_x: 75,
                anchor_y: 3,
                x: 80,
                y: 4,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(
        notes_drag.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Notes,
            anchor: (0, 2),
            head: (1, 7),
        })
    );
    assert!(notes_drag.live.selection.dragging);
    assert_eq!(notes_drag.live.say.copied_id, Some(ComposeId(1)));
    assert_eq!(notes_drag.live.selected_note_item, None);
    assert_eq!(notes_drag.live.pending_note_delete, None);

    // Wheel start on Notes pane clears note item selection and preserves Say copied indicator.
    let mut notes_wheel = selection_start_state(now);
    assert_eq!(
        notes_wheel.mouse_live(
            MouseInput::SelectWheel {
                target: HitTarget::NotesPane,
                start: Some((75, 3)),
                down: true,
                x: 80,
                y: 4,
            },
            now,
        ),
        (true, TuiAction::None)
    );
    assert_eq!(
        notes_wheel.live.selection.selection,
        Some(Selection {
            pane: SelectablePane::Notes,
            anchor: (0, 2),
            head: (1, 7),
        })
    );
    assert!(notes_wheel.live.selection.dragging);
    assert_eq!(notes_wheel.live.say.copied_id, Some(ComposeId(1)));
    assert_eq!(notes_wheel.live.selected_note_item, None);
    assert_eq!(notes_wheel.live.pending_note_delete, None);
}

#[test]
fn u_p3_selection_start_drag_and_wheel_outside_viewport_or_inactive_tab_noop() {
    let now = Instant::now();

    // Outside viewport: drag and wheel both return (false, None) without clearing indicators.
    for input in [
        MouseInput::SelectStart {
            target: HitTarget::SayPane,
            anchor_x: 0,
            anchor_y: 0,
            x: 4,
            y: 22,
        },
        MouseInput::SelectWheel {
            target: HitTarget::SayPane,
            start: Some((0, 0)),
            down: false,
            x: 4,
            y: 22,
        },
    ] {
        let mut state = selection_start_state(now);
        assert_eq!(state.mouse_live(input, now), (false, TuiAction::None));
        assert_eq!(state.live.selection.selection, None);
        assert!(!state.live.selection.dragging);
        assert_eq!(state.live.say.copied_id, Some(ComposeId(1)));
        assert!(state.live.say.copied_until.is_some());
        assert_eq!(state.live.selected_note_item, Some(0));
        assert_eq!(state.live.pending_note_delete, Some(0));
    }

    // Inactive tab (Sessions): drag and wheel both return (false, None) without clearing indicators.
    for input in [
        MouseInput::SelectStart {
            target: HitTarget::SayPane,
            anchor_x: 4,
            anchor_y: 22,
            x: 9,
            y: 23,
        },
        MouseInput::SelectWheel {
            target: HitTarget::SayPane,
            start: Some((4, 22)),
            down: false,
            x: 9,
            y: 23,
        },
    ] {
        let mut state = selection_start_state(now);
        state.active_tab = ActiveTab::Sessions;
        assert_eq!(state.mouse_live(input, now), (false, TuiAction::None));
        assert_eq!(state.live.selection.selection, None);
        assert!(!state.live.selection.dragging);
        assert_eq!(state.live.say.copied_id, Some(ComposeId(1)));
        assert!(state.live.say.copied_until.is_some());
        assert_eq!(state.live.selected_note_item, Some(0));
        assert_eq!(state.live.pending_note_delete, Some(0));
    }
}
