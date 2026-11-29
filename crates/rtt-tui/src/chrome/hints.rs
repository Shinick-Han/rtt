//! Bottom border key hints and frameless narrow-window footer rendering.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::StatefulWidget;
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::chrome::StyledSpanLine;
use crate::hit::{HitMap, HitTarget};
use crate::state::{ActiveTab, DisplayMode};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width};

pub(crate) type HintSegment = (&'static str, bool, Option<HitTarget>);

pub(crate) fn border_hint_segments_width(segments: &[HintSegment]) -> usize {
    segments
        .iter()
        .map(|(text, _, _)| display_width(text))
        .sum()
}

pub(crate) fn border_hint_segments_to_spans(
    segments: &[HintSegment],
    theme: Theme,
) -> StyledSpanLine {
    segments
        .iter()
        .map(|(text, is_key, _)| {
            let style = if *is_key { theme.body() } else { theme.muted() };
            ((*text).to_string(), style)
        })
        .collect()
}

pub(crate) fn register_hint_segment_hits(
    start_x: u16,
    y: u16,
    max_width: usize,
    segments: &[HintSegment],
    hit_map: &mut HitMap,
) {
    let mut cursor = 0usize;
    let mut active_hit: Option<(u16, u16, HitTarget)> = None;
    for &(text, _, target) in segments {
        if cursor >= max_width {
            break;
        }
        let w = display_width(text).min(max_width.saturating_sub(cursor));
        if w > 0 {
            let cell_x = start_x.saturating_add(cursor as u16);
            let w_u16 = w as u16;
            match (active_hit, target) {
                (Some((hx, hw, ht)), Some(t)) if ht == t && hx.saturating_add(hw) == cell_x => {
                    active_hit = Some((hx, hw.saturating_add(w_u16), ht));
                }
                (prev, next) => {
                    if let Some((hx, hw, ht)) = prev {
                        hit_map.push(Rect::new(hx, y, hw, 1), ht);
                    }
                    active_hit = next.map(|t| (cell_x, w_u16, t));
                }
            }
            cursor = cursor.saturating_add(w);
        }
    }
    if let Some((hx, hw, ht)) = active_hit {
        hit_map.push(Rect::new(hx, y, hw, 1), ht);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_bottom_border_hints(
    area: Rect,
    active_tab: ActiveTab,
    display_mode: DisplayMode,
    lang_panel_open: bool,
    reply_open: bool,
    reply_generating: bool,
    rename_active: bool,
    explorer_open: bool,
    settings_subview_open: bool,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    hit_map: &mut HitMap,
    buf: &mut Buffer,
) {
    if area.width < 2 || area.height == 0 {
        return;
    }
    let rule = theme.rule();
    let muted = theme.muted();
    let y = area.y;
    let inner_w = usize::from(area.width.saturating_sub(2));

    buf.set_stringn(area.x, y, "╰", 1, rule);
    buf.set_stringn(
        area.x.saturating_add(area.width.saturating_sub(1)),
        y,
        "╯",
        1,
        rule,
    );
    if inner_w > 0 {
        buf.set_stringn(
            area.x.saturating_add(1),
            y,
            "─".repeat(inner_w),
            inner_w,
            rule,
        );
    }

    // Reserve 1 "─" before `╯` and 1 leading/trailing space around hints inside `inner_w`.
    let trailing_rule = 1usize;
    let max_hint_w = inner_w.saturating_sub(trailing_rule.saturating_add(2));
    if max_hint_w == 0 {
        return;
    }

    if (active_tab == ActiveTab::Live && lang_panel_open)
        || (active_tab == ActiveTab::Settings && settings_subview_open)
    {
        // F10 language panel and Settings sub-views display their own key hints inside the pane.
        return;
    }

    const K_ENTER: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Enter));
    const K_ESC: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Esc));
    const K_TAB: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Tab));
    const K_SPACE: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char(' ')));
    const K_DEL: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Delete));
    const K_LEFT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Left));
    const K_RIGHT: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Right));
    const K_UP: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Up));
    const K_DOWN: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Down));
    const K_Q: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char('q')));
    const K_N: Option<HitTarget> = Some(HitTarget::Key(KeyCode::Char('n')));
    const K_F2: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(2)));
    const K_F5: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(5)));
    const K_F6: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(6)));
    const K_F7: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(7)));
    const K_F8: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(8)));
    const K_F9: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(9)));
    const K_F10: Option<HitTarget> = Some(HitTarget::Key(KeyCode::F(10)));
    const K_CTRL_L: Option<HitTarget> = Some(HitTarget::KeyWith(
        KeyCode::Char('l'),
        KeyModifiers::CONTROL,
    ));

    if active_tab == ActiveTab::Live && reply_generating {
        let candidates: &[&[HintSegment]] = &[
            &[
                ("Suggesting… · ", false, None),
                ("q", true, K_Q),
                (" Quit", false, K_Q),
            ],
            &[("Suggesting…", false, None)],
        ];
        let spinner_prefix_w = 2usize;
        if let Some(segments) = candidates.iter().copied().find(|segs| {
            spinner_prefix_w.saturating_add(border_hint_segments_width(segs)) <= max_hint_w
        }) {
            let label_w = border_hint_segments_width(segments);
            let total_w = spinner_prefix_w.saturating_add(label_w);
            let padded_w = total_w.saturating_add(2);
            let start_x = area
                .x
                .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
                .saturating_sub(padded_w as u16);

            buf.set_stringn(start_x, y, " ", 1, rule);
            let throbber = Throbber::default()
                .style(muted)
                .throbber_style(muted)
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            StatefulWidget::render(
                throbber,
                Rect::new(start_x.saturating_add(1), y, spinner_prefix_w as u16, 1),
                buf,
                throbber_state,
            );
            let text_x = start_x.saturating_add(1 + spinner_prefix_w as u16);
            let spans = border_hint_segments_to_spans(segments, theme);
            render_span_line_clipped(text_x, y, label_w, &spans, buf);
            register_hint_segment_hits(text_x, y, label_w, segments, hit_map);
            buf.set_stringn(start_x.saturating_add(1 + total_w as u16), y, " ", 1, rule);
        }
        return;
    }

    let candidates: &[&[HintSegment]] = match active_tab {
        ActiveTab::Live if reply_open => &[
            &[
                ("1-3", true, None),
                (" Copy · ", false, None),
                ("Enter", true, K_ENTER),
                (" Retry", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("1-3", true, None),
                (" Copy · ", false, None),
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
            &[
                ("1-3", true, None),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Live if display_mode == DisplayMode::RecordOnly && inner_w >= 100 => &[
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Summary", false, K_F8),
                (" · ", false, None),
                ("n", true, K_N),
                (" Notes", false, K_N),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
        ],
        ActiveTab::Live if display_mode == DisplayMode::RecordOnly => &[
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("F2", true, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
        ActiveTab::Live if inner_w >= 100 => &[
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Summary", false, K_F8),
                (" · ", false, None),
                ("n", true, K_N),
                (" Notes", false, K_N),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
        ],
        ActiveTab::Live => &[
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
                (" · ", false, None),
                ("Ctrl+L", true, K_CTRL_L),
                (" Clear", false, K_CTRL_L),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
                (" · ", false, None),
                ("F10", true, K_F10),
                (" Lang", false, K_F10),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("F9", true, K_F9),
                (" Mic", false, K_F9),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("F2", true, K_F2),
                (" Record", false, K_F2),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Reply", false, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
        ActiveTab::Sessions if rename_active => &[
            &[
                ("Enter", true, K_ENTER),
                (" Confirm", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Cancel", false, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Sessions if explorer_open => &[
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("←", true, K_LEFT),
                (" Up", false, K_LEFT),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Drives", false, K_F8),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F8", true, K_F8),
                (" Drives", false, K_F8),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Sessions => &[
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F5", true, K_F5),
                (" Resume", false, K_F5),
                (" · ", false, None),
                ("F6", true, K_F6),
                (" Rename", false, K_F6),
                (" · ", false, None),
                ("Del", true, K_DEL),
                (" Delete", false, K_DEL),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" Open", false, K_ENTER),
                (" · ", false, None),
                ("F5", true, K_F5),
                (" Resume", false, K_F5),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("F7", true, K_F7),
                (" File", false, K_F7),
            ],
        ],
        ActiveTab::Player => &[
            &[
                ("Space", true, K_SPACE),
                (" Play", false, K_SPACE),
                (" · ", false, None),
                ("←", true, K_LEFT),
                ("→", true, K_RIGHT),
                (" Seek · ", false, None),
                ("Enter", true, K_ENTER),
                (" Jump", false, K_ENTER),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Space", true, K_SPACE),
                (" Play", false, K_SPACE),
                (" · ", false, None),
                ("←", true, K_LEFT),
                ("→", true, K_RIGHT),
                (" · ", false, None),
                ("Esc", true, K_ESC),
                (" Close", false, K_ESC),
            ],
            &[
                ("Space", true, K_SPACE),
                (" · ", false, None),
                ("Esc", true, K_ESC),
            ],
        ],
        ActiveTab::Settings => &[
            &[
                ("↑", true, K_UP),
                ("↓", true, K_DOWN),
                (" Move · ", false, None),
                ("Enter", true, K_ENTER),
                (" Change", false, K_ENTER),
                (" · ", false, None),
                ("Del", true, K_DEL),
                (" Delete key", false, K_DEL),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("↑", true, K_UP),
                ("↓", true, K_DOWN),
                (" Move · ", false, None),
                ("Enter", true, K_ENTER),
                (" Change", false, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
                (" Next tab", false, K_TAB),
            ],
            &[
                ("Enter", true, K_ENTER),
                (" · ", false, None),
                ("Tab", true, K_TAB),
            ],
        ],
    };

    if let Some(segments) = candidates
        .iter()
        .copied()
        .find(|segs| border_hint_segments_width(segs) <= max_hint_w)
    {
        let hint_w = border_hint_segments_width(segments);
        let padded_w = hint_w.saturating_add(2);
        let start_x = area
            .x
            .saturating_add(area.width.saturating_sub(1 + trailing_rule as u16))
            .saturating_sub(padded_w as u16);

        let mut spans: StyledSpanLine = Vec::with_capacity(segments.len() + 2);
        spans.push((" ".to_string(), rule));
        spans.extend(border_hint_segments_to_spans(segments, theme));
        spans.push((" ".to_string(), rule));
        render_span_line_clipped(start_x, y, padded_w, &spans, buf);
        register_hint_segment_hits(start_x.saturating_add(1), y, hint_w, segments, hit_map);
    }
}

fn hint_segments_width(segments: &[(&str, bool)]) -> usize {
    segments.iter().map(|(text, _)| display_width(text)).sum()
}

fn hint_segments_to_spans(segments: &[(&str, bool)], theme: Theme) -> StyledSpanLine {
    segments
        .iter()
        .map(|(text, is_key)| {
            let style = if *is_key { theme.body() } else { theme.muted() };
            ((*text).to_string(), style)
        })
        .collect()
}

/// R3b footer used only in frameless narrow mode (`width < 40` or `height < 10`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_frameless_footer(
    area: Rect,
    cost_text: &str,
    display_mode: DisplayMode,
    lang_panel_open: bool,
    reply_open: bool,
    reply_generating: bool,
    theme: Theme,
    throbber_state: &mut ThrobberState,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    if width == 0 || area.height == 0 {
        return;
    }

    let muted = theme.muted();
    let cost = truncate_to_width(cost_text, width);
    let cost_w = display_width(&cost);
    buf.set_stringn(area.x, area.y, &cost, width, muted);

    let available_for_hint = width.saturating_sub(cost_w.saturating_add(1));
    if available_for_hint == 0 {
        return;
    }

    if reply_generating && !lang_panel_open {
        let candidates: &[&[(&str, bool)]] = &[
            &[("Suggesting… · ", false), ("q", true), (" Quit", false)],
            &[("Suggesting…", false)],
        ];
        let spinner_prefix_w = 2usize;
        if let Some(segments) = candidates.iter().copied().find(|segs| {
            spinner_prefix_w.saturating_add(hint_segments_width(segs)) <= available_for_hint
        }) {
            let label_w = hint_segments_width(segments);
            let total_w = spinner_prefix_w.saturating_add(label_w);
            let hint_x = area.x.saturating_add(width.saturating_sub(total_w) as u16);

            let throbber = Throbber::default()
                .style(muted)
                .throbber_style(muted)
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            StatefulWidget::render(
                throbber,
                Rect::new(hint_x, area.y, spinner_prefix_w as u16, 1),
                buf,
                throbber_state,
            );

            let spans = hint_segments_to_spans(segments, theme);
            render_span_line_clipped(
                hint_x.saturating_add(spinner_prefix_w as u16),
                area.y,
                label_w,
                &spans,
                buf,
            );
        } else {
            let throbber = Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            let sym = throbber.to_symbol_span(throbber_state);
            let combined = format!("{}Suggesting…", sym.content);
            let truncated = truncate_to_width(&combined, available_for_hint);
            let trunc_w = display_width(&truncated);
            if trunc_w > 0 && cost_w.saturating_add(1).saturating_add(trunc_w) <= width {
                let hint_x = area.x.saturating_add(width.saturating_sub(trunc_w) as u16);
                buf.set_stringn(hint_x, area.y, &truncated, trunc_w, muted);
            }
        }
        return;
    }

    let candidates: &[&[(&str, bool)]] = if lang_panel_open {
        &[
            &[
                ("Enter", true),
                (" Apply · ", false),
                ("Esc", true),
                (" Close", false),
            ],
            &[("Enter", true), (" · ", false), ("Esc", true)],
        ]
    } else if reply_open {
        &[
            &[
                ("1-3", true),
                (" Copy · ", false),
                ("Enter", true),
                (" Retry · ", false),
                ("Esc", true),
                (" Close", false),
            ],
            &[
                ("1-3", true),
                (" Copy · ", false),
                ("Enter", true),
                (" · ", false),
                ("Esc", true),
            ],
            &[("1-3", true), (" · ", false), ("Esc", true)],
        ]
    } else if display_mode == DisplayMode::RecordOnly {
        &[
            &[
                ("F2", true),
                (" Record · ", false),
                ("q", true),
                (" Quit", false),
            ],
            &[("q", true), (" Quit", false)],
        ]
    } else {
        &[
            &[
                ("Enter", true),
                (" Reply · ", false),
                ("q", true),
                (" Quit", false),
            ],
            &[("Enter", true), (" · ", false), ("q", true)],
        ]
    };

    if let Some(segments) = candidates
        .iter()
        .copied()
        .find(|segs| hint_segments_width(segs) <= available_for_hint)
    {
        let hint_w = hint_segments_width(segments);
        let hint_x = area.x.saturating_add(width.saturating_sub(hint_w) as u16);
        let spans = hint_segments_to_spans(segments, theme);
        render_span_line_clipped(hint_x, area.y, hint_w, &spans, buf);
    } else {
        let shortest = candidates[candidates.len() - 1];
        let spans = hint_segments_to_spans(shortest, theme);
        let hint_x = area
            .x
            .saturating_add(width.saturating_sub(available_for_hint) as u16);
        render_span_line_clipped(hint_x, area.y, available_for_hint, &spans, buf);
    }
}
