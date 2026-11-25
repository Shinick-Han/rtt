//! Ratatui layout and role-themed rendering for RTT TUI (docs/tui-plan.md 3.1–3.4, R3).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};
use ratatui::Frame;
use rtt_uicommon::format::{FormattedRow, RowStateKind};
use throbber_widgets_tui::{Throbber, ThrobberState, WhichUse, BRAILLE_SIX};

use crate::current_renderer::{CurrentSentenceInput, CurrentSentenceRenderer};
use crate::state::{AlertLine, TuiState, COPIED_LABEL};
use crate::theme::Theme;
use crate::wrap::{display_width, truncate_to_width, wrap_text};

const MAX_RAW_ALERT_LINES: usize = 3;

/// Single-cell thumb glyph used for the vertical history scrollbar (R2-2).
pub const SCROLLBAR_THUMB_SYMBOL: &str = "│";

/// Minimum total terminal height required to insert the 1-row blank spacer above the footer (R3b).
pub const MIN_HEIGHT_FOR_FOOTER_SPACER: u16 = 8;

type StyledSpanLine = Vec<(String, Style)>;

/// Renders the full RTT terminal screen into `frame` with 1-cell left and right padding:
/// 1. History area (`x = 1..W-2` text, `x = W-1` reserved for optional scrollbar thumb)
/// 2. Reply area (only when structured replies are open; `x = 1..W-2`, preceded by 1 horizontal rule)
/// 3. Alert/info line (only when present; `x = 1..W-2`, plain text)
/// 4. Blank spacer row (1 row directly above footer when `height >= 8`)
/// 5. Footer line (`x = 1..W-2`; cost on left, key hint right-aligned to `x = W-2`)
pub fn render_tui<R: CurrentSentenceRenderer>(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    current_renderer: &R,
) {
    let area = frame.area();
    let footer_spacer_h: u16 = u16::from(area.height >= MIN_HEIGHT_FOR_FOOTER_SPACER);
    if area.width <= 2 || area.height == 0 {
        state.sync_scroll_metrics(
            0,
            usize::from(area.height.saturating_sub(1 + footer_spacer_h)),
        );
        return;
    }

    let buf = frame.buffer_mut();
    let theme = state.theme();
    let inner_x = area.x.saturating_add(1);
    let inner_w = area.width.saturating_sub(2);
    let scrollbar_x = area.x.saturating_add(area.width.saturating_sub(1));

    // 5. Footer occupies the bottom row inside the horizontal padding (`x = 1..W-2`).
    let footer_h: u16 = 1;
    let footer_y = area.y.saturating_add(area.height.saturating_sub(footer_h));
    let cost_text = state.cost_text();
    let reply_open = state.is_reply_open();
    let reply_generating = state.is_reply_generating();
    render_footer(
        Rect::new(inner_x, footer_y, inner_w, footer_h),
        &cost_text,
        reply_open,
        reply_generating,
        theme,
        state.throbber_state_mut(),
        buf,
    );

    // 4. Reserve 1 completely blank spacer row above the footer when total height >= 8 (R3b).
    let mut remaining_h = area
        .height
        .saturating_sub(footer_h)
        .saturating_sub(footer_spacer_h);
    if remaining_h == 0 {
        state.sync_scroll_metrics(0, 0);
        return;
    }

    // 3. Alert/info lines (only when present), inside `x = 1..W-2`.
    let alert_lines = build_alert_lines(state.active_alert().as_ref(), usize::from(inner_w), theme);
    let alert_h = (alert_lines.len() as u16).min(remaining_h);
    if alert_h > 0 {
        let alert_y = area.y.saturating_add(remaining_h.saturating_sub(alert_h));
        render_styled_lines(
            Rect::new(inner_x, alert_y, inner_w, alert_h),
            &alert_lines[..usize::from(alert_h)],
            buf,
        );
        remaining_h = remaining_h.saturating_sub(alert_h);
    }

    if remaining_h == 0 {
        state.sync_scroll_metrics(0, 0);
        return;
    }

    // 2. Reply area (only when structured replies are open), inside `x = 1..W-2`.
    if state.is_reply_open() {
        let reply_lines = build_reply_lines(
            state.reply_options(),
            state.copied_index(),
            usize::from(inner_w),
            theme,
        );
        let reply_h = (reply_lines.len() as u16).min(remaining_h);
        if reply_h > 0 {
            let reply_y = area.y.saturating_add(remaining_h.saturating_sub(reply_h));
            render_span_lines(
                Rect::new(inner_x, reply_y, inner_w, reply_h),
                &reply_lines[..usize::from(reply_h)],
                buf,
            );
            remaining_h = remaining_h.saturating_sub(reply_h);
        }
    }

    // 1. History area fills all remaining height (`x = 1..W-2` text, `x = W-1` scrollbar).
    if remaining_h > 0 {
        let text_area = Rect::new(inner_x, area.y, inner_w, remaining_h);
        let sb_area = Rect::new(scrollbar_x, area.y, 1, remaining_h);
        render_history(text_area, sb_area, state, current_renderer, buf);
    } else {
        state.sync_scroll_metrics(0, 0);
    }
}

fn render_styled_lines(area: Rect, lines: &[(String, Style)], buf: &mut Buffer) {
    for (idx, (text, style)) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y.saturating_add(idx as u16);
        buf.set_stringn(area.x, y, text, usize::from(area.width), *style);
    }
}

fn render_span_line_clipped(
    x: u16,
    y: u16,
    max_width: usize,
    spans: &[(String, Style)],
    buf: &mut Buffer,
) {
    let mut cursor = 0usize;
    for (text, style) in spans {
        if cursor >= max_width {
            break;
        }
        let rem = max_width.saturating_sub(cursor);
        let clipped = truncate_to_width(text, rem);
        let w = display_width(&clipped);
        if w > 0 {
            buf.set_stringn(x.saturating_add(cursor as u16), y, &clipped, w, *style);
            cursor = cursor.saturating_add(w);
        }
    }
}

fn render_span_lines(area: Rect, lines: &[StyledSpanLine], buf: &mut Buffer) {
    let max_width = usize::from(area.width);
    for (idx, spans) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y.saturating_add(idx as u16);
        render_span_line_clipped(area.x, y, max_width, spans, buf);
    }
}

fn build_alert_lines(
    alert: Option<&AlertLine>,
    width: usize,
    theme: Theme,
) -> Vec<(String, Style)> {
    let Some(alert) = alert else {
        return Vec::new();
    };
    if width == 0 {
        return Vec::new();
    }

    let style = if alert.is_error {
        theme.danger()
    } else {
        theme.muted()
    };

    if alert.is_raw {
        wrap_text(&alert.text, width)
            .into_iter()
            .take(MAX_RAW_ALERT_LINES)
            .map(|line| (line, style))
            .collect()
    } else {
        vec![(truncate_to_width(&alert.text, width), style)]
    }
}

fn build_reply_lines(
    replies: &[(String, String)],
    copied_index: Option<usize>,
    width: usize,
    theme: Theme,
) -> Vec<StyledSpanLine> {
    if width == 0 {
        return Vec::new();
    }

    let mut out: Vec<StyledSpanLine> = Vec::new();
    let primary = theme.primary();
    let muted = theme.muted();
    let rule = theme.rule();

    // Single horizontal divider spanning the inner padded width (3.1, 3.2, R3-3).
    out.push(vec![("─".repeat(width), rule)]);

    let content_width = width.saturating_sub(2).max(1);
    let copied_suffix_w = 1usize.saturating_add(display_width(COPIED_LABEL));

    for (idx, (en, ko)) in replies.iter().enumerate() {
        let is_copied = copied_index == Some(idx);
        let en_wrapped = wrap_text(en, content_width);
        let prefix = format!("{} ", idx + 1);
        let total_en_lines = en_wrapped.len();
        let mut copied_placed = false;

        if total_en_lines == 0 {
            let mut spans = vec![(prefix, muted)];
            if is_copied {
                spans.push((COPIED_LABEL.to_string(), muted));
            }
            out.push(spans);
        } else {
            for (line_idx, line) in en_wrapped.into_iter().enumerate() {
                let lead = if line_idx == 0 {
                    prefix.clone()
                } else {
                    "  ".to_string()
                };
                let is_last = line_idx + 1 == total_en_lines;
                let line_w = display_width(&line);
                let mut spans = vec![(lead, muted), (line, primary)];
                if is_copied && is_last && line_w.saturating_add(copied_suffix_w) <= content_width {
                    spans.push((format!(" {COPIED_LABEL}"), muted));
                    copied_placed = true;
                }
                out.push(spans);
            }
            if is_copied && !copied_placed {
                out.push(vec![
                    ("  ".to_string(), muted),
                    (COPIED_LABEL.to_string(), muted),
                ]);
            }
        }

        let ko_wrapped = wrap_text(ko, content_width);
        for line in ko_wrapped {
            out.push(vec![("  ".to_string(), muted), (line, muted)]);
        }
    }

    out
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

fn render_footer(
    area: Rect,
    cost_text: &str,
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

    // Require at least 1 cell gap after the cost string; shrink or drop hint before touching cost.
    let available_for_hint = width.saturating_sub(cost_w.saturating_add(1));
    if available_for_hint == 0 {
        return;
    }

    if reply_generating {
        let candidates: &[&[(&str, bool)]] = &[
            &[("추천 중 · ", false), ("q", true), (" 종료", false)],
            &[("추천 중", false)],
        ];
        let spinner_prefix_w = 2usize; // 1-cell braille glyph + 1 separating space
        if let Some(segments) = candidates.iter().copied().find(|segs| {
            spinner_prefix_w.saturating_add(hint_segments_width(segs)) <= available_for_hint
        }) {
            let label_w = hint_segments_width(segments);
            let total_w = spinner_prefix_w.saturating_add(label_w);
            let hint_x = area.x.saturating_add(width.saturating_sub(total_w) as u16);

            // Render the 1-cell spinner + separating space via `throbber-widgets-tui`.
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
            // Very narrow fallback: render truncated "<spinner> 추천 중" without touching cost.
            let throbber = Throbber::default()
                .throbber_set(BRAILLE_SIX)
                .use_type(WhichUse::Spin);
            let sym = throbber.to_symbol_span(throbber_state);
            let combined = format!("{}추천 중", sym.content);
            let truncated = truncate_to_width(&combined, available_for_hint);
            let trunc_w = display_width(&truncated);
            if trunc_w > 0 && cost_w.saturating_add(1).saturating_add(trunc_w) <= width {
                let hint_x = area.x.saturating_add(width.saturating_sub(trunc_w) as u16);
                buf.set_stringn(hint_x, area.y, &truncated, trunc_w, muted);
            }
        }
        return;
    }

    let candidates: &[&[(&str, bool)]] = if reply_open {
        &[
            &[
                ("1-3", true),
                (" 복사 · ", false),
                ("Enter", true),
                (" 다시 · ", false),
                ("Esc", true),
                (" 닫기", false),
            ],
            &[
                ("1-3", true),
                (" 복사 · ", false),
                ("Enter", true),
                (" · ", false),
                ("Esc", true),
            ],
            &[("1-3", true), (" · ", false), ("Esc", true)],
        ]
    } else {
        &[
            &[
                ("Enter", true),
                (" 답변 · ", false),
                ("q", true),
                (" 종료", false),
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
        // Ultra-narrow fallback: truncate shortest hint while preserving role styles.
        let shortest = candidates[candidates.len() - 1];
        let spans = hint_segments_to_spans(shortest, theme);
        let hint_x = area
            .x
            .saturating_add(width.saturating_sub(available_for_hint) as u16);
        render_span_line_clipped(hint_x, area.y, available_for_hint, &spans, buf);
    }
}

fn build_past_entry_lines(row: &FormattedRow, width: usize, theme: Theme) -> Vec<(String, Style)> {
    let mut lines = Vec::new();
    let body = theme.body();
    let muted = theme.muted();

    if !row.translation.is_empty() {
        let ko_style = match row.state_kind {
            RowStateKind::Done => body,
            RowStateKind::Pending | RowStateKind::Failed => muted,
        };
        for line in wrap_text(&row.translation, width) {
            lines.push((line, ko_style));
        }
    }

    for line in wrap_text(&row.source, width) {
        lines.push((line, muted));
    }

    lines
}

fn render_history<R: CurrentSentenceRenderer>(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    let text_w = text_area.width;
    let width = usize::from(text_w);
    let viewport_h = usize::from(text_area.height);
    if width == 0 || viewport_h == 0 {
        state.sync_scroll_metrics(0, viewport_h);
        return;
    }

    let row_count = state.rows().len();
    if row_count == 0 {
        state.sync_scroll_metrics(0, viewport_h);
        return;
    }

    let theme = state.theme();

    // Build all past entries (0..row_count - 1) plus blank separator lines between items.
    let mut past_lines: Vec<(String, Style)> = Vec::new();
    for row in &state.rows()[..row_count - 1] {
        let entry_lines = build_past_entry_lines(row, width, theme);
        past_lines.extend(entry_lines);
        // One blank line separating this item from the next item (3.1).
        past_lines.push((String::new(), Style::default()));
    }

    // Measure the newest (current) entry through the pluggable renderer (3.4) with padded width.
    let current_h = {
        let last_row = &state.rows()[row_count - 1];
        current_renderer.measure_height(CurrentSentenceInput {
            korean: &last_row.translation,
            english: &last_row.source,
            state: last_row.state_kind,
            width: text_w,
            theme,
        })
    };

    let past_h = past_lines.len();
    let total_lines = past_h.saturating_add(current_h);
    let scroll_top = state.sync_scroll_metrics(total_lines, viewport_h);

    // Anchor to bottom when total content is shorter than the viewport so the newest entry
    // sits directly above the bottom dock (matching rtt-ui).
    let y_base = if total_lines < viewport_h {
        text_area
            .y
            .saturating_add(viewport_h.saturating_sub(total_lines) as u16)
    } else {
        text_area.y
    };

    let visible_end = scroll_top.saturating_add(viewport_h).min(total_lines);

    // Draw visible slice of past_lines ([0..past_h)).
    if scroll_top < past_h {
        let past_end = visible_end.min(past_h);
        for (offset, (text, style)) in past_lines[scroll_top..past_end].iter().enumerate() {
            if !text.is_empty() {
                let y = y_base.saturating_add(offset as u16);
                buf.set_stringn(text_area.x, y, text, width, *style);
            }
        }
    }

    // Draw visible slice of current entry ([past_h..past_h + current_h)).
    if visible_end > past_h && current_h > 0 {
        let last_row = &state.rows()[row_count - 1];
        let current_input = CurrentSentenceInput {
            korean: &last_row.translation,
            english: &last_row.source,
            state: last_row.state_kind,
            width: text_w,
            theme,
        };
        let cur_start = scroll_top.max(past_h);
        let skip_rows = cur_start.saturating_sub(past_h);
        let visible_rows = visible_end.saturating_sub(cur_start);
        let y_offset = cur_start.saturating_sub(scroll_top);
        let slice_rect = Rect::new(
            text_area.x,
            y_base.saturating_add(y_offset as u16),
            text_w,
            visible_rows as u16,
        );
        current_renderer.render(current_input, slice_rect, skip_rows, buf);
    }

    // Draw thumb-only `rule`-styled scrollbar in the rightmost column only when scrolled up
    // (follow == false) and content overflows the viewport (R2-2, R3-1, R3-3).
    if !state.is_following() && total_lines > viewport_h {
        let max_scroll = total_lines.saturating_sub(viewport_h);
        let mut sb_state = ScrollbarState::new(max_scroll.saturating_add(1))
            .viewport_content_length(viewport_h)
            .position(scroll_top);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol(SCROLLBAR_THUMB_SYMBOL)
            .thumb_style(theme.rule());
        StatefulWidget::render(scrollbar, sb_area, buf, &mut sb_state);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::style::{Color, Modifier};
    use ratatui::Terminal;
    use rtt_core::{
        EntryState, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId,
        SourceStatus, StatsSnapshot, Timestamp, UiUpdate, Usage,
    };
    use time::UtcOffset;

    use crate::current_renderer::BoldCurrentRenderer;

    use super::*;

    fn render_to_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        let renderer = BoldCurrentRenderer;
        terminal
            .draw(|frame| render_tui(frame, state, &renderer))
            .expect("draw");
        terminal.backend().buffer().clone()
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

    fn mk_entry(id: u64, src: &str, ko: Option<&str>, state: EntryState) -> LogEntry {
        LogEntry {
            id: SentenceId(id),
            at: Timestamp::from_millis(1_795_521_600_000 + (id as i64) * 1_000),
            source: src.to_string(),
            translation: ko.map(str::to_string),
            state,
        }
    }

    fn sample_replies() -> ReplyOutput {
        ReplyOutput {
            raw: "raw".to_string(),
            parsed: Some(ReplySet {
                target_en: "How are you?".to_string(),
                target_ko: "어떻게 지내?".to_string(),
                replies: vec![
                    ReplyPair {
                        en: "Doing great, thanks!".to_string(),
                        ko: "잘 지내, 고마워!".to_string(),
                    },
                    ReplyPair {
                        en: "Pretty busy this week.".to_string(),
                        ko: "이번 주는 좀 바빠.".to_string(),
                    },
                    ReplyPair {
                        en: "Not bad at all.".to_string(),
                        ko: "전혀 나쁘지 않아.".to_string(),
                    },
                ],
            }),
            usage: Usage::default(),
        }
    }

    fn assert_no_background_colors(buf: &Buffer) {
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                assert_eq!(buf[(x, y)].bg, Color::Reset, "unexpected bg at ({x},{y})");
            }
        }
    }

    fn assert_plain_fg_and_no_bg(buf: &Buffer) {
        assert_no_background_colors(buf);
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let cell = &buf[(x, y)];
                assert!(
                    matches!(cell.fg, Color::Reset | Color::Red),
                    "unexpected plain fg {:?} at ({x},{y})",
                    cell.fg
                );
            }
        }
    }

    fn assert_no_dim_and_no_bg(buf: &Buffer) {
        assert_no_background_colors(buf);
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let cell = &buf[(x, y)];
                assert!(
                    !cell.modifier.contains(Modifier::DIM),
                    "unexpected DIM modifier at ({x},{y}) symbol={:?}",
                    cell.symbol()
                );
            }
        }
    }

    fn find_substr_x(buf: &Buffer, y: u16, needle: &str) -> Option<u16> {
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
        let byte_pos = line.find(needle)?;
        let char_idx = line[..byte_pos].chars().count();
        cell_xs.get(char_idx).copied()
    }

    #[test]
    fn renders_empty_state_with_cost_and_hints() {
        let mut st = TuiState::new(UtcOffset::UTC);
        let buf = render_to_buffer(&mut st, 80, 10);
        assert_plain_fg_and_no_bg(&buf);
        let text = buffer_to_text(&buf);
        assert!(text.contains("오늘 $0.00"));
        assert!(text.contains("Enter 답변 · q 종료"));
    }

    #[test]
    fn renders_all_four_entry_states_and_current_bold_emphasis() {
        let mut st = TuiState::new(UtcOffset::UTC);
        // 1. Open (no Korean line)
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence without translation",
            None,
            EntryState::Open,
        )));
        let buf_open = render_to_buffer(&mut st, 80, 10);
        let text_open = buffer_to_text(&buf_open);
        assert!(text_open.contains("Open sentence without translation"));
        assert!(!text_open.contains("번역 실패"));

        // 2. Translating + partial translation as current entry -> BOLD Korean, DIM English (R1-3)
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Open sentence translating",
            Some("번역 중인 문장"),
            EntryState::Translating,
        )));
        let buf_part = render_to_buffer(&mut st, 80, 10);
        let text_part = buffer_to_text(&buf_part);
        assert!(text_part.contains("번역 중인 문장"));
        // Left padding at x=0 -> text starts at x=1; height 10 has footer@9, spacer@8 -> ko@6, en@7.
        assert!(buf_part[(1, 6)].modifier.contains(Modifier::BOLD));
        assert!(!buf_part[(1, 6)].modifier.contains(Modifier::DIM));
        assert!(buf_part[(1, 7)].modifier.contains(Modifier::DIM));

        // 3. Past Done (normal), Past Pending (DIM), Past Failed (DIM), Current Done (BOLD)
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(1, "Past done.", Some("지난 완료."), EntryState::Done),
            mk_entry(
                2,
                "Past partial.",
                Some("지난 중간 번역."),
                EntryState::Translating,
            ),
            mk_entry(3, "Failed source.", None, EntryState::Failed),
            mk_entry(
                4,
                "Current finished.",
                Some("현재 완료 문장."),
                EntryState::Done,
            ),
        ]));
        let buf_done = render_to_buffer(&mut st, 80, 15);
        assert_plain_fg_and_no_bg(&buf_done);
        let text_done = buffer_to_text(&buf_done);
        assert!(text_done.contains("지난 완료."));
        assert!(text_done.contains("지난 중간 번역."));
        assert!(text_done.contains("번역 실패"));
        assert!(text_done.contains("현재 완료 문장."));
        assert!(text_done.contains("Current finished."));

        // Height 15 -> footer@14, spacer@13; 4 entries = 11 lines anchored at rows 2..12 (x=1):
        assert!(!buf_done[(1, 2)].modifier.contains(Modifier::BOLD));
        assert!(!buf_done[(1, 2)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(1, 5)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(1, 8)].modifier.contains(Modifier::DIM));
        assert!(buf_done[(1, 11)].modifier.contains(Modifier::BOLD));
        assert!(buf_done[(1, 12)].modifier.contains(Modifier::DIM));

        // 4. Current Failed entry renders "번역 실패" in DIM (not BOLD).
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            5,
            "Current failed source.",
            None,
            EntryState::Failed,
        )));
        let buf_cur_fail = render_to_buffer(&mut st, 80, 15);
        assert!(buf_cur_fail[(1, 11)].modifier.contains(Modifier::DIM));
        assert!(!buf_cur_fail[(1, 11)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn renders_all_three_source_statuses_and_notice() {
        let mut st = TuiState::new(UtcOffset::UTC);

        // Starting
        st.apply_update(UiUpdate::Source(SourceStatus::Starting));
        let b1 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b1).contains("라이브 캡션 연결 중…"));

        // Lost
        st.apply_update(UiUpdate::Source(SourceStatus::Lost {
            reason: "closed".to_string(),
        }));
        let b2 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b2).contains("라이브 캡션이 끊겼습니다. 다시 연결 중…"));

        // Unavailable (ANSI Red in Plain; height 10 -> footer@9, spacer@8, alert@7)
        st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
            reason: "없음".to_string(),
        }));
        let b3 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b3).contains("라이브 캡션을 사용할 수 없습니다: 없음"));
        assert_eq!(b3[(1, 7)].fg, Color::Red);

        // Ready clears source banner -> Notice visible
        st.apply_update(UiUpdate::Source(SourceStatus::Ready));
        st.apply_update(UiUpdate::Notice("설정 파일 경고".to_string()));
        let b4 = render_to_buffer(&mut st, 80, 10);
        assert!(buffer_to_text(&b4).contains("설정 파일 경고"));
        assert_eq!(b4[(1, 7)].fg, Color::Reset);
    }

    #[test]
    fn renders_all_five_reply_states_and_copied_indicator() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));

        // 1. Idle
        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let b_idle = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_idle).contains("Enter 답변 · q 종료"));

        // 2. Generating (spinner + "추천 중", no ellipsis)
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: "partial".to_string(),
        }));
        let b_gen = render_to_buffer(&mut st, 80, 20);
        assert_plain_fg_and_no_bg(&b_gen);
        let t_gen = buffer_to_text(&b_gen);
        assert!(t_gen.contains("추천 중"));
        assert!(!t_gen.contains("추천 중…"));
        assert!(BRAILLE_SIX.symbols.iter().any(|sym| t_gen.contains(sym)));

        // 3. Structured + copied indicator
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
        let b_struct = render_to_buffer(&mut st, 80, 20);
        assert_plain_fg_and_no_bg(&b_struct);
        let t_struct = buffer_to_text(&b_struct);
        assert!(t_struct.contains("────"));
        assert!(t_struct.contains("1 Doing great, thanks!"));
        assert!(t_struct.contains("잘 지내, 고마워!"));
        assert!(t_struct.contains("1-3 복사 · Enter 다시 · Esc 닫기"));

        let now = Instant::now();
        let _ = st.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), now);
        let b_copied = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_copied).contains("Doing great, thanks! 복사됨"));

        // 4. Raw
        st.apply_update(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
            raw: "아직 충분한 문맥이 없습니다.".to_string(),
            parsed: None,
            usage: Usage::default(),
        })));
        let b_raw = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_raw).contains("아직 충분한 문맥이 없습니다."));

        // 5. Failed (ANSI Red in Plain; height 20 -> footer@19, spacer@18, alert@17)
        st.apply_update(UiUpdate::Reply(ReplyState::Failed {
            message: "최근 자막이 없습니다.".to_string(),
        }));
        let b_fail = render_to_buffer(&mut st, 80, 20);
        assert!(buffer_to_text(&b_fail).contains("오류: 최근 자막이 없습니다."));
        assert_eq!(b_fail[(1, 17)].fg, Color::Red);
    }

    #[test]
    fn renders_cleanly_across_widths_40_80_120_and_heights_10_30() {
        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.apply_update(UiUpdate::HistoryLoaded(vec![
            mk_entry(
                1,
                "First sentence for layout width testing across terminals.",
                Some("여러 터미널 폭에서 줄바꿈을 확인하기 위한 첫 번째 문장입니다."),
                EntryState::Done,
            ),
            mk_entry(
                2,
                "Second active sentence right at the bottom.",
                Some("화면 맨 아래에 강조되어 보이는 현재 문장입니다."),
                EntryState::Done,
            ),
        ]));
        st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));

        for width in [40u16, 80, 120] {
            for height in [10u16, 30] {
                let buf = render_to_buffer(&mut st, width, height);
                assert_plain_fg_and_no_bg(&buf);
                let text = buffer_to_text(&buf);
                assert!(
                    text.contains("오늘 $0.05"),
                    "cost missing at {width}x{height}:\n{text}"
                );
            }
        }

        // Narrow footer widths shrink key hints first using the same IME-safe keys, preserving cost.
        let w40_open = render_to_buffer(&mut st, 40, 10);
        let w40_text = buffer_to_text(&w40_open);
        assert!(w40_text.contains("오늘 $0.05"));
        assert!(w40_text.contains("1-3 복사 · Enter · Esc"));

        let narrow = render_to_buffer(&mut st, 18, 10);
        assert!(buffer_to_text(&narrow).contains("오늘 $0.05"));

        st.apply_update(UiUpdate::Reply(ReplyState::Idle));
        let w24_idle = render_to_buffer(&mut st, 24, 10);
        let w24_text = buffer_to_text(&w24_idle);
        assert!(w24_text.contains("오늘 $0.05"));
        assert!(w24_text.contains("Enter · q"));
    }

    #[test]
    fn custom_current_sentence_renderer_plugs_in_without_layout_changes() {
        struct TallMockRenderer;
        impl CurrentSentenceRenderer for TallMockRenderer {
            fn measure_height(&self, _input: CurrentSentenceInput<'_>) -> usize {
                4
            }
            fn render(
                &self,
                input: CurrentSentenceInput<'_>,
                area: Rect,
                skip_rows: usize,
                buf: &mut Buffer,
            ) {
                let rows = [
                    format!("BIG-TOP: {}", input.korean),
                    format!("BIG-BOT: {}", input.korean),
                    String::new(),
                    input.english.to_string(),
                ];
                for (i, line) in rows
                    .iter()
                    .skip(skip_rows)
                    .take(usize::from(area.height))
                    .enumerate()
                {
                    buf.set_stringn(
                        area.x,
                        area.y + i as u16,
                        line,
                        usize::from(area.width),
                        input.theme.primary(),
                    );
                }
            }
        }

        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Plugged in.",
            Some("교체 가능"),
            EntryState::Done,
        )));

        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        let custom = TallMockRenderer;
        terminal
            .draw(|frame| render_tui(frame, &mut st, &custom))
            .expect("draw");
        let text = buffer_to_text(terminal.backend().buffer());
        assert!(text.contains("BIG-TOP: 교체 가능"));
        assert!(text.contains("BIG-BOT: 교체 가능"));
        assert!(text.contains("Plugged in."));
    }

    #[test]
    fn renders_spinner_left_of_generating_label_at_widths_40_and_80() {
        for sym in BRAILLE_SIX.symbols {
            assert_eq!(
                display_width(sym),
                1,
                "spinner symbol {sym:?} must be 1 cell wide"
            );
        }

        let mut st = TuiState::new(UtcOffset::UTC);
        st.apply_update(UiUpdate::Stats(StatsSnapshot {
            today_usd: 0.05,
            partial_translation_on: true,
            ..StatsSnapshot::default()
        }));
        st.apply_update(UiUpdate::Reply(ReplyState::Generating {
            text: String::new(),
        }));

        for width in [40u16, 80u16] {
            let buf = render_to_buffer(&mut st, width, 10);
            assert_plain_fg_and_no_bg(&buf);

            let footer_y = 9u16;
            let text = buffer_to_text(&buf);
            let sym0 = BRAILLE_SIX.symbols[0];
            let expected = format!("{sym0} 추천 중 · q 종료");
            assert!(
                text.contains(&expected),
                "expected {expected:?} at width={width}, got:\n{text}"
            );
            assert!(!text.contains("추천 중…"));

            // Right edge aligns to width - 2 (1-cell right padding at width - 1).
            let expected_w = display_width(&expected) as u16;
            let spinner_x = (width - 1) - expected_w;
            assert_eq!(buf[(spinner_x, footer_y)].symbol(), sym0);
            assert!(buf[(spinner_x, footer_y)].modifier.contains(Modifier::DIM));
            assert_eq!(buf[(spinner_x, footer_y)].fg, Color::Reset);
            assert_eq!(buf[(spinner_x, footer_y)].bg, Color::Reset);
            assert_eq!(buf[(spinner_x + 1, footer_y)].symbol(), " ");
            assert_eq!(buf[(spinner_x + 2, footer_y)].symbol(), "추");
            assert_eq!(buf[(width - 1, footer_y)].symbol(), " ");
        }

        // Advancing 100ms rotates the spinner to the next BRAILLE_SIX frame.
        let later = Instant::now() + std::time::Duration::from_millis(120);
        assert!(st.tick(later));
        let buf_next = render_to_buffer(&mut st, 80, 10);
        let expected_next = format!("{} 추천 중 · q 종료", BRAILLE_SIX.symbols[1]);
        assert!(buffer_to_text(&buf_next).contains(&expected_next));
    }

    #[test]
    fn renders_scrollbar_only_when_scrolled_up_and_reserves_rightmost_column() {
        let entries: Vec<LogEntry> = (1..=15)
            .map(|i| {
                mk_entry(
                    i,
                    &format!("Sentence number {i:02} with enough words to test wrapping cleanly."),
                    Some(&format!(
                        "{i:02}번 문장입니다. 좌우 여백과 줄바꿈 폭을 확인합니다."
                    )),
                    EntryState::Done,
                )
            })
            .collect();

        for width in [40u16, 80u16, 120u16] {
            let height = 12u16;
            let history_h = height - 2; // 10 rows above 1-row spacer + 1-row footer
            let right_col = width - 1;
            let mut st = TuiState::new(UtcOffset::UTC);
            st.apply_update(UiUpdate::HistoryLoaded(entries.clone()));

            // (a) Following mode: left padding (x=0) and right column (x=W-1) are blank.
            let buf_follow = render_to_buffer(&mut st, width, height);
            assert_plain_fg_and_no_bg(&buf_follow);
            for y in 0..height {
                assert_eq!(buf_follow[(0, y)].symbol(), " ");
            }
            for y in 0..history_h {
                assert_eq!(buf_follow[(right_col, y)].symbol(), " ");
            }

            // (b) Scroll to top -> thumb visible near top, DIM, no track/arrows, none in spacer row.
            let now = Instant::now();
            for _ in 0..10 {
                let _ = st.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), now);
            }
            assert!(!st.is_following());
            assert_eq!(st.scroll_top(), 0);
            let buf_top = render_to_buffer(&mut st, width, height);
            assert_plain_fg_and_no_bg(&buf_top);
            assert_eq!(buf_top[(right_col, height - 2)].symbol(), " ");

            let top_thumb_rows: Vec<u16> = (0..history_h)
                .filter(|&y| buf_top[(right_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(!top_thumb_rows.is_empty());
            assert_eq!(top_thumb_rows[0], 0);
            for y in 0..history_h {
                let cell = &buf_top[(right_col, y)];
                if cell.symbol() == SCROLLBAR_THUMB_SYMBOL {
                    assert!(cell.modifier.contains(Modifier::DIM));
                    assert_eq!(cell.fg, Color::Reset);
                } else {
                    assert_eq!(cell.symbol(), " ");
                }
            }

            // Scroll into middle -> thumb shifts downward.
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            let _ = st.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), now);
            let buf_mid = render_to_buffer(&mut st, width, height);
            let mid_thumb_rows: Vec<u16> = (0..history_h)
                .filter(|&y| buf_mid[(right_col, y)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .collect();
            assert!(!mid_thumb_rows.is_empty());
            assert!(mid_thumb_rows[0] > top_thumb_rows[0]);

            // (c) End returns to follow mode -> scrollbar disappears completely.
            let _ = st.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), now);
            assert!(st.is_following());
            let buf_end = render_to_buffer(&mut st, width, height);
            for y in 0..history_h {
                assert_eq!(buf_end[(right_col, y)].symbol(), " ");
            }
        }

        // (d) Verify CurrentSentenceRenderer receives padded width (area.width - 2) and theme.
        struct WidthAndThemeCapture {
            seen_width: std::cell::Cell<u16>,
            seen_theme: std::cell::Cell<Theme>,
        }
        impl CurrentSentenceRenderer for WidthAndThemeCapture {
            fn measure_height(&self, input: CurrentSentenceInput<'_>) -> usize {
                self.seen_width.set(input.width);
                self.seen_theme.set(input.theme);
                1
            }
            fn render(
                &self,
                input: CurrentSentenceInput<'_>,
                area: Rect,
                _skip_rows: usize,
                _buf: &mut Buffer,
            ) {
                assert_eq!(input.width, area.width);
                assert_eq!(area.x, 1);
            }
        }
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st.apply_update(UiUpdate::EntryUpsert(mk_entry(
            1,
            "Width check.",
            Some("폭 확인"),
            EntryState::Done,
        )));
        let cap = WidthAndThemeCapture {
            seen_width: std::cell::Cell::new(0),
            seen_theme: std::cell::Cell::new(Theme::Plain),
        };
        let backend = TestBackend::new(80, 10);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| render_tui(frame, &mut st, &cap))
            .expect("draw");
        assert_eq!(cap.seen_width.get(), 78);
        assert_eq!(cap.seen_theme.get(), Theme::Dark);
    }

    #[test]
    fn renders_dark_and_light_theme_roles_without_dim_or_background() {
        let cases = [
            (
                Theme::Dark,
                Color::Rgb(0xff, 0xff, 0xff),
                Color::Rgb(0xc8, 0xc8, 0xc8),
                Color::Rgb(0x8c, 0x8c, 0x8c),
                Color::Rgb(0x55, 0x55, 0x55),
                Color::Rgb(0xf1, 0x4c, 0x4c),
            ),
            (
                Theme::Light,
                Color::Rgb(0x00, 0x00, 0x00),
                Color::Rgb(0x3c, 0x3c, 0x3c),
                Color::Rgb(0x70, 0x70, 0x70),
                Color::Rgb(0xc4, 0xc4, 0xc4),
                Color::Rgb(0xc6, 0x28, 0x28),
            ),
        ];

        for (theme, primary_fg, body_fg, muted_fg, rule_fg, danger_fg) in cases {
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.apply_update(UiUpdate::Stats(StatsSnapshot {
                today_usd: 0.03,
                partial_translation_on: true,
                ..StatsSnapshot::default()
            }));
            st.apply_update(UiUpdate::HistoryLoaded(vec![
                mk_entry(1, "Past one.", Some("지난 문장."), EntryState::Done),
                mk_entry(2, "Current one.", Some("현재 문장."), EntryState::Done),
            ]));
            st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
            let _ = st.handle_key(
                KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
                Instant::now(),
            );
            st.apply_update(UiUpdate::Source(SourceStatus::Unavailable {
                reason: "없음".to_string(),
            }));

            let buf = render_to_buffer(&mut st, 80, 20);
            assert_no_dim_and_no_bg(&buf);

            // Find rows by text content for exact role assertions.
            let find_row = |needle: &str| -> (u16, u16) {
                for y in 0..buf.area.height {
                    if let Some(x) = find_substr_x(&buf, y, needle) {
                        return (x, y);
                    }
                }
                panic!(
                    "missing {needle:?} in theme {theme:?}:\n{}",
                    buffer_to_text(&buf)
                );
            };

            // Current Korean = primary + BOLD
            let (x, y) = find_row("현재 문장.");
            assert_eq!(buf[(x, y)].fg, primary_fg);
            assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));

            // Past Done Korean = body (no BOLD)
            let (x, y) = find_row("지난 문장.");
            assert_eq!(buf[(x, y)].fg, body_fg);
            assert!(!buf[(x, y)].modifier.contains(Modifier::BOLD));

            // English source = muted
            let (x, y) = find_row("Current one.");
            assert_eq!(buf[(x, y)].fg, muted_fg);

            // Horizontal divider = rule
            let (x, y) = find_row("────");
            assert_eq!(buf[(x, y)].fg, rule_fg);

            // Reply number = muted, Reply English = primary (NO BOLD!), "복사됨" = muted, Reply Ko = muted
            let (x_num, y_rep) = find_row("1 Doing great, thanks!");
            assert_eq!(buf[(x_num, y_rep)].fg, muted_fg);
            let (x_en, _) = find_row("Doing great, thanks!");
            assert_eq!(buf[(x_en, y_rep)].fg, primary_fg);
            assert!(!buf[(x_en, y_rep)].modifier.contains(Modifier::BOLD));
            let (x_cop, _) = find_row("복사됨");
            assert_eq!(buf[(x_cop, y_rep)].fg, muted_fg);
            let (x_rko, y_rko) = find_row("잘 지내, 고마워!");
            assert_eq!(buf[(x_rko, y_rko)].fg, muted_fg);

            // Error alert = danger
            let (x_err, y_err) = find_row("라이브 캡션을 사용할 수 없습니다");
            assert_eq!(buf[(x_err, y_err)].fg, danger_fg);

            // Footer: cost = muted, key names = body, descriptions/dot = muted
            let footer_y = 19u16;
            let x_cost = find_substr_x(&buf, footer_y, "오늘 $0.03").expect("cost");
            assert_eq!(buf[(x_cost, footer_y)].fg, muted_fg);
            let x_key_enter = find_substr_x(&buf, footer_y, "Enter").expect("Enter key");
            assert_eq!(buf[(x_key_enter, footer_y)].fg, body_fg);
            let x_key_esc = find_substr_x(&buf, footer_y, "Esc").expect("Esc key");
            assert_eq!(buf[(x_key_esc, footer_y)].fg, body_fg);
            let x_desc = find_substr_x(&buf, footer_y, "닫기").expect("desc");
            assert_eq!(buf[(x_desc, footer_y)].fg, muted_fg);

            // Scrollbar thumb = rule (check with overflowing history scrolled up)
            let many: Vec<LogEntry> = (1..=15)
                .map(|i| {
                    mk_entry(
                        i,
                        &format!("En {i}"),
                        Some(&format!("한 {i}")),
                        EntryState::Done,
                    )
                })
                .collect();
            st.apply_update(UiUpdate::Reply(ReplyState::Idle));
            st.apply_update(UiUpdate::Source(SourceStatus::Ready));
            st.apply_update(UiUpdate::HistoryLoaded(many));
            let _ = render_to_buffer(&mut st, 80, 10);
            let _ = st.handle_key(
                KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                Instant::now(),
            );
            let buf_sb = render_to_buffer(&mut st, 80, 10);
            assert_no_dim_and_no_bg(&buf_sb);
            let thumb_y = (0..8u16)
                .find(|&row| buf_sb[(79, row)].symbol() == SCROLLBAR_THUMB_SYMBOL)
                .expect("scrollbar thumb visible");
            assert_eq!(buf_sb[(79, thumb_y)].fg, rule_fg);
            assert_eq!(buf_sb[(79, 8)].symbol(), " ");
        }
    }

    #[test]
    fn enforces_side_padding_and_narrow_widths_without_panic_or_overflow() {
        for theme in [Theme::Dark, Theme::Light, Theme::Plain] {
            let mut st = TuiState::with_theme(UtcOffset::UTC, theme);
            st.apply_update(UiUpdate::Stats(StatsSnapshot {
                today_usd: 0.05,
                partial_translation_on: true,
                ..StatsSnapshot::default()
            }));
            st.apply_update(UiUpdate::HistoryLoaded(vec![
                mk_entry(
                    1,
                    "VeryLongUnbrokenTokenWithoutSpaces1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                    Some("아주긴한글문장이여백을침범하지않고정확히줄바꿈되는지확인합니다"),
                    EntryState::Done,
                ),
                mk_entry(2, "Latest line.", Some("최신 문장."), EntryState::Done),
            ]));
            st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));

            // Extreme narrow widths (0..=4) must never panic and keep no bg.
            for width in [0u16, 1, 2, 3, 4, 10, 40, 80, 120] {
                let buf = render_to_buffer(&mut st, width, 12);
                assert_no_background_colors(&buf);
                if width >= 2 {
                    for y in 0..buf.area.height {
                        assert_eq!(
                            buf[(0, y)].symbol(),
                            " ",
                            "left padding violated at width={width}, y={y}, theme={theme:?}"
                        );
                        assert_eq!(
                            buf[(width - 1, y)].symbol(),
                            " ",
                            "right padding violated while following at width={width}, y={y}"
                        );
                    }
                }
            }

            // Verify footer hint right edge aligns exactly to column width - 2 (left of scrollbar col).
            let buf80 = render_to_buffer(&mut st, 80, 20);
            let footer_y = 19u16;
            assert_eq!(buf80[(79, footer_y)].symbol(), " ");
            // "닫기" ends at col 78 ("기" occupies cols 77..=78).
            assert_eq!(buf80[(77, footer_y)].symbol(), "기");
        }
    }

    fn assert_row_is_completely_blank(buf: &Buffer, y: u16) {
        for x in 0..buf.area.width {
            assert_eq!(
                buf[(x, y)].symbol(),
                " ",
                "expected completely blank spacer row y={y}, found {:?} at x={x}",
                buf[(x, y)].symbol()
            );
        }
    }

    #[test]
    fn leaves_blank_row_above_footer_at_height_8_plus_and_omits_at_height_7() {
        let many: Vec<LogEntry> = (1..=12)
            .map(|i| {
                mk_entry(
                    i,
                    &format!("Caption line {i:02}."),
                    Some(&format!("자막 줄 {i:02}.")),
                    EntryState::Done,
                )
            })
            .collect();

        // (a) Height >= 8 (boundary 8 and normal 16): row directly above footer is all blank
        // across all 3 modes: replies closed (incl. scrolled up), replies open, and alert present.
        for height in [8u16, 16u16] {
            let spacer_y = height - 2;

            // 1. Replies closed (following and scrolled up with scrollbar)
            let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
            st.apply_update(UiUpdate::HistoryLoaded(many.clone()));
            let buf_closed = render_to_buffer(&mut st, 80, height);
            assert_row_is_completely_blank(&buf_closed, spacer_y);

            let _ = st.handle_key(
                KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
                Instant::now(),
            );
            let buf_scrolled = render_to_buffer(&mut st, 80, height);
            assert_row_is_completely_blank(&buf_scrolled, spacer_y);

            // 2. Replies open + (c) last reply line sits directly above spacer row
            st.apply_update(UiUpdate::Reply(ReplyState::Done(sample_replies())));
            let buf_open = render_to_buffer(&mut st, 80, 16);
            assert_row_is_completely_blank(&buf_open, 14);
            assert!(
                find_substr_x(&buf_open, 13, "전혀 나쁘지 않아.").is_some(),
                "expected last reply line directly above spacer row at y=13:\n{}",
                buffer_to_text(&buf_open)
            );
            assert!(find_substr_x(&buf_open, 15, "오늘 $0.00").is_some());

            // Also verify height 8 boundary with replies open keeps row 6 blank
            let buf_open_8 = render_to_buffer(&mut st, 80, 8);
            assert_row_is_completely_blank(&buf_open_8, 6);

            // 3. Alert line present sits directly above spacer row
            st.apply_update(UiUpdate::Reply(ReplyState::Idle));
            st.apply_update(UiUpdate::Notice("알림 테스트".to_string()));
            let buf_alert = render_to_buffer(&mut st, 80, height);
            assert_row_is_completely_blank(&buf_alert, spacer_y);
            assert!(find_substr_x(&buf_alert, spacer_y - 1, "알림 테스트").is_some());
        }

        // (b) Height 7 (< 8): NO blank spacer row above footer.
        let mut st7 = TuiState::with_theme(UtcOffset::UTC, Theme::Dark);
        st7.apply_update(UiUpdate::HistoryLoaded(many));
        let buf7_hist = render_to_buffer(&mut st7, 80, 7);
        assert!(
            find_substr_x(&buf7_hist, 5, "Caption line 12.").is_some(),
            "expected history last line directly above footer at height 7:\n{}",
            buffer_to_text(&buf7_hist)
        );
        assert!(find_substr_x(&buf7_hist, 6, "오늘 $0.00").is_some());

        st7.apply_update(UiUpdate::Notice("좁은 높이 알림".to_string()));
        let buf7_alert = render_to_buffer(&mut st7, 80, 7);
        assert!(
            find_substr_x(&buf7_alert, 5, "좁은 높이 알림").is_some(),
            "expected alert directly above footer at height 7:\n{}",
            buffer_to_text(&buf7_alert)
        );
    }
}
