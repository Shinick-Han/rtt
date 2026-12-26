//! Live transcript, history, and dialogue rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use rtt_core::Speaker;
use rtt_uicommon::format::{FormattedRow, RowStateKind};

use crate::chrome::hints::register_hint_segment_hits;
use crate::chrome::{build_alert_lines, render_scrollbar, render_span_lines, render_styled_lines};
use crate::current_renderer::{CurrentSentenceInput, CurrentSentenceRenderer};
use crate::hit::{HitTarget, ScrollTarget};
use crate::screens::live::lang_panel::build_lang_panel_lines;
use crate::screens::live::memo_input::render_memo_input_row;
use crate::screens::live::reply::build_reply_lines;
use crate::screens::live::save::{build_save_panel_lines, SavePanelState};
use crate::screens::live::speakers::{render_speaker_popup, speaker_header, speaker_style};
use crate::selection::{
    apply_selection_highlight, sync_translation_selectable_lines, PaneViewport, SelectablePane,
};
use crate::state::{LangPanelRow, TuiState};
use crate::theme::Theme;
use crate::wrap::{
    dialogue_item_width, render_span_line_clipped, truncate_to_width, wrap_right_aligned, wrap_text,
};

/// Renders the Live screen body (alert line, optional reply dock, and scrollable history)
/// inside `text_area`, with optional scrollbar in `sb_area`.
pub(crate) fn render_live_content<R: CurrentSentenceRenderer>(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    let mut remaining_h = text_area.height;
    if remaining_h == 0 || text_area.width == 0 {
        state.sync_scroll_metrics(0, 0);
        state.live.selection.translation.viewport = PaneViewport::default();
        return;
    }

    // Fallback single-row inline memo input when the Say pane is hidden on tight windows (A-1).
    if !state.is_say_pane_visible()
        && !state.is_lang_panel_open()
        && !state.is_save_panel_open()
        && state.live.memo_input.is_some()
        && remaining_h > 0
    {
        let memo_y = text_area.y.saturating_add(remaining_h.saturating_sub(1));
        let local_offset = state.local_offset();
        if let Some(ref mut memo) = state.live.memo_input {
            state.live.memo_cursor_pos = render_memo_input_row(
                text_area.x,
                memo_y,
                usize::from(text_area.width),
                memo,
                local_offset,
                theme,
                buf,
            );
        }
        remaining_h = remaining_h.saturating_sub(1);
    }

    // Alert/info lines at the bottom of the live content area (only when present).
    let alert_lines = build_alert_lines(
        state.active_alert().as_ref(),
        usize::from(text_area.width),
        theme,
    );
    let alert_h = (alert_lines.len() as u16).min(remaining_h);
    if alert_h > 0 {
        let alert_y = text_area
            .y
            .saturating_add(remaining_h.saturating_sub(alert_h));
        render_styled_lines(
            Rect::new(text_area.x, alert_y, text_area.width, alert_h),
            &alert_lines[..usize::from(alert_h)],
            buf,
        );
        remaining_h = remaining_h.saturating_sub(alert_h);
        // R4-3: Reserve 1 blank spacer row above alert lines in both framed and narrow layouts.
        if remaining_h > 0 {
            remaining_h = remaining_h.saturating_sub(1);
        }
    }

    if remaining_h == 0 {
        state.sync_scroll_metrics(0, 0);
        state.live.selection.translation.viewport = PaneViewport::default();
        return;
    }

    // Save panel, F10 language selection panel, or structured reply dock above alert (keep 3.4, U-L1, liveui 4.1).
    if state.live.coach_panel.is_some() {
        remaining_h -= super::coach_panel::render_panel(
            Rect {
                height: remaining_h,
                ..text_area
            },
            state,
            buf,
        );
    } else if let Some(panel) = state.save_panel().cloned() {
        remaining_h = render_save_panel(text_area, remaining_h, &panel, state, buf);
    } else if let Some(panel) = state.lang_panel().cloned() {
        let languages = state.language_status();
        let (panel_lines, hint_segments) = build_lang_panel_lines(
            &panel,
            &languages.caption,
            &languages.installed,
            state.settings.running_engine.is_streaming(),
            usize::from(text_area.width),
            theme,
        );
        let panel_h = (panel_lines.len() as u16).min(remaining_h);
        if panel_h > 0 {
            let panel_y = text_area
                .y
                .saturating_add(remaining_h.saturating_sub(panel_h));
            render_span_lines(
                Rect::new(text_area.x, panel_y, text_area.width, panel_h),
                &panel_lines[..usize::from(panel_h)],
                buf,
            );
            state.set_lang_panel_value_x(text_area.x.saturating_add(19));
            let hit_map = state.hit_map_mut();
            if panel_h > 1 {
                hit_map.push(
                    Rect::new(text_area.x, panel_y.saturating_add(1), text_area.width, 1),
                    HitTarget::LangPanelRow(LangPanelRow::Caption),
                );
            }
            if panel_h > 2 {
                hit_map.push(
                    Rect::new(text_area.x, panel_y.saturating_add(2), text_area.width, 1),
                    HitTarget::LangPanelRow(LangPanelRow::Target),
                );
            }
            if usize::from(panel_h) == panel_lines.len() {
                let hint_y = panel_y.saturating_add(panel_h.saturating_sub(1));
                register_hint_segment_hits(
                    text_area.x,
                    hint_y,
                    usize::from(text_area.width),
                    &hint_segments,
                    hit_map,
                );
            }
            remaining_h = remaining_h.saturating_sub(panel_h);
        }
    } else if state.live.speaker_popup.is_some() {
        remaining_h = render_speaker_popup(text_area, remaining_h, state, buf);
    } else if state.is_reply_open()
        || (state.is_reply_generating() && state.settings_status.reply_backend.is_cli())
    {
        let reply_lines = build_reply_lines(
            if state.is_reply_generating() {
                &[]
            } else {
                state.reply_options()
            },
            &state.settings_status.reply_backend,
            state.is_reply_generating(),
            state.copied_index(),
            usize::from(text_area.width),
            theme,
        );
        let reply_h = (reply_lines.len() as u16).min(remaining_h);
        if reply_h > 0 {
            let reply_y = text_area
                .y
                .saturating_add(remaining_h.saturating_sub(reply_h));
            let max_width = usize::from(text_area.width);
            let hit_map = state.hit_map_mut();
            for (idx, (spans, option_idx)) in
                reply_lines.iter().take(usize::from(reply_h)).enumerate()
            {
                let y = reply_y.saturating_add(idx as u16);
                render_span_line_clipped(text_area.x, y, max_width, spans, buf);
                if let Some(opt) = *option_idx {
                    hit_map.push(
                        Rect::new(text_area.x, y, text_area.width, 1),
                        HitTarget::ReplyOption(opt),
                    );
                }
            }
            remaining_h = remaining_h.saturating_sub(reply_h);
        }
    }

    // History fills all remaining height above replies/alert.
    if remaining_h > 0 {
        render_history(
            Rect::new(text_area.x, text_area.y, text_area.width, remaining_h),
            Rect::new(sb_area.x, text_area.y, 1, remaining_h),
            state,
            current_renderer,
            buf,
        );
    } else {
        state.sync_scroll_metrics(0, 0);
        state.live.selection.translation.viewport = PaneViewport::default();
    }
}

fn render_save_panel(
    text_area: Rect,
    remaining_h: u16,
    panel: &SavePanelState,
    state: &mut TuiState,
    buf: &mut Buffer,
) -> u16 {
    let theme = state.theme();
    let (panel_lines, hint_segments) =
        build_save_panel_lines(panel, usize::from(text_area.width), theme);
    let panel_h = (panel_lines.len() as u16).min(remaining_h);
    if panel_h == 0 {
        return remaining_h;
    }
    let panel_y = text_area
        .y
        .saturating_add(remaining_h.saturating_sub(panel_h));
    render_span_lines(
        Rect::new(text_area.x, panel_y, text_area.width, panel_h),
        &panel_lines[..usize::from(panel_h)],
        buf,
    );
    let hit_map = state.hit_map_mut();
    for idx in 0..panel.options.len() {
        let row_offset = (idx + 1) as u16;
        if panel_h > row_offset {
            hit_map.push(
                Rect::new(
                    text_area.x,
                    panel_y.saturating_add(row_offset),
                    text_area.width,
                    1,
                ),
                HitTarget::PickerRow(idx),
            );
        }
    }
    if usize::from(panel_h) == panel_lines.len() {
        let hint_y = panel_y.saturating_add(panel_h.saturating_sub(1));
        register_hint_segment_hits(
            text_area.x,
            hint_y,
            usize::from(text_area.width),
            &hint_segments,
            hit_map,
        );
    }
    remaining_h.saturating_sub(panel_h)
}

fn build_past_entry_lines(row: &FormattedRow, width: usize, theme: Theme) -> Vec<(String, Style)> {
    let mut lines = Vec::new();
    let body = theme.body();
    let muted = theme.muted();

    let has_translation = !row.translation.is_empty();
    if has_translation {
        let ko_style = match row.state_kind {
            RowStateKind::Done => body,
            RowStateKind::Pending | RowStateKind::Failed => muted,
        };
        for line in wrap_text(&row.translation, width) {
            lines.push((line, ko_style));
        }
    }

    // R4-1: In transcribe mode (Done without translation), promote source text to `body`.
    let en_style = if !has_translation && row.state_kind == RowStateKind::Done {
        body
    } else {
        muted
    };
    for line in wrap_text(&row.source, width) {
        lines.push((line, en_style));
    }

    lines
}

struct PositionedLine {
    text: String,
    x_offset: usize,
    style: Style,
}

fn build_dialogue_me_lines(
    row: &FormattedRow,
    content_width: usize,
    theme: Theme,
) -> Vec<PositionedLine> {
    let mut lines = Vec::new();
    let body = theme.body();
    let muted = theme.muted();

    // MU-4: Me lines are right-aligned (80% width, or 100% when < 40), English in `body` (no bold),
    // optional translation (`translate_me`) below in `muted`.
    for aligned in wrap_right_aligned(&row.source, content_width) {
        lines.push(PositionedLine {
            text: aligned.text,
            x_offset: aligned.x_offset,
            style: body,
        });
    }
    if !row.translation.is_empty() {
        for aligned in wrap_right_aligned(&row.translation, content_width) {
            lines.push(PositionedLine {
                text: aligned.text,
                x_offset: aligned.x_offset,
                style: muted,
            });
        }
    }
    lines
}

fn build_dialogue_row_lines(
    row: &FormattedRow,
    content_width: usize,
    item_width: usize,
    theme: Theme,
) -> Vec<PositionedLine> {
    if row.speaker == Some(Speaker::Me) {
        build_dialogue_me_lines(row, content_width, theme)
    } else {
        build_past_entry_lines(row, item_width, theme)
            .into_iter()
            .map(|(text, style)| PositionedLine {
                text,
                x_offset: 0,
                style,
            })
            .collect()
    }
}

/// Speaker header line above `rows[idx]` on a turn change (M3).
fn header_positioned_line(state: &TuiState, idx: usize, width: usize) -> Option<PositionedLine> {
    let label = speaker_header(state.rows(), idx)?;
    Some(PositionedLine {
        text: truncate_to_width(label, width),
        x_offset: 0,
        style: speaker_style(label, state.theme()),
    })
}

fn blank_positioned_line() -> PositionedLine {
    PositionedLine {
        text: String::new(),
        x_offset: 0,
        style: Style::default(),
    }
}

fn build_dialogue_before_lines(
    state: &TuiState,
    highlight_idx: Option<usize>,
    width: usize,
    item_w: usize,
    row_line_starts: &mut Vec<usize>,
) -> Vec<PositionedLine> {
    let theme = state.theme();
    let rows = state.rows();
    let mut before_lines: Vec<PositionedLine> = Vec::new();
    if let Some(banner) = state.history_top_banner() {
        before_lines.push(PositionedLine {
            text: truncate_to_width(banner, width),
            x_offset: 0,
            style: theme.muted(),
        });
        before_lines.push(blank_positioned_line());
    }
    let before_end_idx = highlight_idx.unwrap_or(rows.len());
    for (idx, row) in rows[..before_end_idx].iter().enumerate() {
        if idx > 0 {
            before_lines.push(blank_positioned_line());
        }
        if let Some(div) = state.date_divider_before_row(idx) {
            before_lines.push(PositionedLine {
                text: truncate_to_width(&div, width),
                x_offset: 0,
                style: theme.muted(),
            });
            before_lines.push(blank_positioned_line());
        }
        row_line_starts.push(before_lines.len());
        before_lines.extend(header_positioned_line(state, idx, width));
        before_lines.extend(build_dialogue_row_lines(row, width, item_w, theme));
    }
    if let Some(hi) = highlight_idx {
        if before_end_idx > 0 {
            before_lines.push(blank_positioned_line());
        }
        if let Some(div) = state.date_divider_before_row(hi) {
            before_lines.push(PositionedLine {
                text: truncate_to_width(&div, width),
                x_offset: 0,
                style: theme.muted(),
            });
            before_lines.push(blank_positioned_line());
        }
        row_line_starts.push(before_lines.len());
        before_lines.extend(header_positioned_line(state, hi, width));
    }
    before_lines
}

fn build_dialogue_after_lines(
    state: &TuiState,
    highlight_idx: Option<usize>,
    cur_end_h: usize,
    width: usize,
    item_w: usize,
    row_line_starts: &mut Vec<usize>,
) -> Vec<PositionedLine> {
    let theme = state.theme();
    let rows = state.rows();
    let mut after_lines: Vec<PositionedLine> = Vec::new();
    if let Some(hi) = highlight_idx {
        for (offset, row) in rows[hi + 1..].iter().enumerate() {
            let idx = hi + 1 + offset;
            after_lines.push(blank_positioned_line());
            if let Some(div) = state.date_divider_before_row(idx) {
                after_lines.push(PositionedLine {
                    text: truncate_to_width(&div, width),
                    x_offset: 0,
                    style: theme.muted(),
                });
                after_lines.push(blank_positioned_line());
            }
            row_line_starts.push(cur_end_h.saturating_add(after_lines.len()));
            after_lines.extend(header_positioned_line(state, idx, width));
            after_lines.extend(build_dialogue_row_lines(row, width, item_w, theme));
        }
    }
    after_lines
}

fn render_positioned_slice(
    text_area: Rect,
    y_start: u16,
    lines: &[PositionedLine],
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    for (offset, line) in lines.iter().enumerate() {
        if !line.text.is_empty() && line.x_offset < width {
            let y = y_start.saturating_add(offset as u16);
            let avail_w = width.saturating_sub(line.x_offset);
            buf.set_stringn(
                text_area.x.saturating_add(line.x_offset as u16),
                y,
                &line.text,
                avail_w,
                line.style,
            );
        }
    }
}

fn render_translation_scrollbar(
    sb_area: Rect,
    total_lines: usize,
    viewport_h: usize,
    scroll_top: usize,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    if total_lines > viewport_h && sb_area.width > 0 && sb_area.height > 0 {
        state.live.sb_translation = Some(sb_area);
        state
            .hit_map_mut()
            .push(sb_area, HitTarget::Scrollbar(ScrollTarget::Translation));
        if !state.is_following() {
            render_scrollbar(
                sb_area,
                total_lines,
                viewport_h,
                scroll_top,
                state.theme(),
                buf,
            );
        }
    } else {
        state.live.sb_translation = None;
    }
}

fn finish_translation_pane(
    sb_area: Rect,
    total_lines: usize,
    vp: PaneViewport,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let viewport_h = usize::from(vp.area.height);
    render_translation_scrollbar(sb_area, total_lines, viewport_h, vp.scroll_top, state, buf);

    let top_banner = state.history_top_banner();
    let local_offset = state.local_offset();
    let theme = state.theme();
    sync_translation_selectable_lines(
        &mut state.live.selection,
        &state.live.rows,
        &state.live.row_meta,
        state.live.rows_version,
        top_banner,
        local_offset,
        vp,
    );
    apply_selection_highlight(
        SelectablePane::Translation,
        vp,
        &state.live.selection.translation.lines,
        state.live.selection.selection,
        theme,
        buf,
    );
}

fn render_dialogue_history<R: CurrentSentenceRenderer>(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    current_renderer: &R,
    buf: &mut Buffer,
) {
    let width = usize::from(text_area.width);
    let viewport_h = usize::from(text_area.height);
    let theme = state.theme();
    let item_w = dialogue_item_width(width);
    let item_w_u16 = item_w as u16;

    // MU-4: Highlight (`primary_bold`) goes ONLY to the last Them/Unknown/None entry.
    // Chronological order is strictly preserved: trailing Me entries stay below it.
    let highlight_idx = state
        .rows()
        .iter()
        .rposition(|r| r.speaker != Some(Speaker::Me));

    let mut row_line_starts = std::mem::take(&mut state.live.row_line_starts);
    row_line_starts.clear();
    let before_lines =
        build_dialogue_before_lines(state, highlight_idx, width, item_w, &mut row_line_starts);

    let current_h = if let Some(hi) = highlight_idx {
        let row = &state.rows()[hi];
        current_renderer.measure_height(CurrentSentenceInput {
            korean: &row.translation,
            english: &row.source,
            state: row.state_kind,
            width: item_w_u16,
            theme,
        })
    } else {
        0
    };

    let before_h = before_lines.len();
    let cur_end_h = before_h.saturating_add(current_h);
    let after_lines = build_dialogue_after_lines(
        state,
        highlight_idx,
        cur_end_h,
        width,
        item_w,
        &mut row_line_starts,
    );
    state.live.row_line_starts = row_line_starts;

    let total_lines = cur_end_h.saturating_add(after_lines.len());
    let scroll_top = state.sync_scroll_metrics(total_lines, viewport_h);

    let y_base = if total_lines < viewport_h {
        text_area
            .y
            .saturating_add(viewport_h.saturating_sub(total_lines) as u16)
    } else {
        text_area.y
    };
    let visible_end = scroll_top.saturating_add(viewport_h).min(total_lines);

    // 1. Render lines before highlighted entry.
    if scroll_top < before_h {
        let seg_end = visible_end.min(before_h);
        render_positioned_slice(text_area, y_base, &before_lines[scroll_top..seg_end], buf);
    }

    // 2. Render highlighted Them/Unknown/None entry at its chronological position via current_renderer.
    if let Some(hi) = highlight_idx {
        if current_h > 0 && visible_end > before_h && scroll_top < cur_end_h {
            let row = &state.rows()[hi];
            let current_input = CurrentSentenceInput {
                korean: &row.translation,
                english: &row.source,
                state: row.state_kind,
                width: item_w_u16,
                theme,
            };
            let seg_start = scroll_top.max(before_h);
            let seg_end = visible_end.min(cur_end_h);
            let skip_rows = seg_start.saturating_sub(before_h);
            let visible_rows = seg_end.saturating_sub(seg_start);
            let y_offset = seg_start.saturating_sub(scroll_top);
            let slice_rect = Rect::new(
                text_area.x,
                y_base.saturating_add(y_offset as u16),
                item_w_u16,
                visible_rows as u16,
            );
            current_renderer.render(current_input, slice_rect, skip_rows, buf);
        }
    }

    // 3. Render trailing Me entries below the highlighted entry.
    if visible_end > cur_end_h {
        let seg_start = scroll_top.max(cur_end_h);
        let after_start = seg_start.saturating_sub(cur_end_h);
        let after_end = visible_end.saturating_sub(cur_end_h);
        let y_start_offset = seg_start.saturating_sub(scroll_top);
        render_positioned_slice(
            text_area,
            y_base.saturating_add(y_start_offset as u16),
            &after_lines[after_start..after_end],
            buf,
        );
    }

    let vp = PaneViewport {
        area: text_area,
        y_base,
        scroll_top,
        visible_lines: visible_end.saturating_sub(scroll_top),
    };
    finish_translation_pane(sb_area, total_lines, vp, state, buf);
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
        state.live.selection.translation.viewport = PaneViewport::default();
        return;
    }

    let row_count = state.rows().len();
    if row_count == 0 {
        state.live.row_line_starts.clear();
        state.sync_scroll_metrics(0, viewport_h);
        state.live.selection.translation.viewport = PaneViewport::default();
        return;
    }

    // MU-4: Switch to dialogue layout ONLY when at least one row has `speaker.is_some()`.
    // When all rows have `speaker == None`, the render path below is 100% unchanged.
    if state.rows().iter().any(|r| r.speaker.is_some()) {
        render_dialogue_history(text_area, sb_area, state, current_renderer, buf);
        return;
    }

    let theme = state.theme();
    let mut row_line_starts = std::mem::take(&mut state.live.row_line_starts);
    row_line_starts.clear();

    let mut past_lines: Vec<(String, Style)> = Vec::new();
    if let Some(banner) = state.history_top_banner() {
        past_lines.push((truncate_to_width(banner, width), theme.muted()));
        past_lines.push((String::new(), Style::default()));
    }
    for idx in 0..(row_count - 1) {
        if let Some(div) = state.date_divider_before_row(idx) {
            past_lines.push((truncate_to_width(&div, width), theme.muted()));
            past_lines.push((String::new(), Style::default()));
        }
        row_line_starts.push(past_lines.len());
        if let Some(label) = speaker_header(state.rows(), idx) {
            past_lines.push((truncate_to_width(label, width), speaker_style(label, theme)));
        }
        let entry_lines = build_past_entry_lines(&state.rows()[idx], width, theme);
        past_lines.extend(entry_lines);
        past_lines.push((String::new(), Style::default()));
    }
    if let Some(div) = state.date_divider_before_row(row_count - 1) {
        past_lines.push((truncate_to_width(&div, width), theme.muted()));
        past_lines.push((String::new(), Style::default()));
    }
    row_line_starts.push(past_lines.len());
    if let Some(label) = speaker_header(state.rows(), row_count - 1) {
        past_lines.push((truncate_to_width(label, width), speaker_style(label, theme)));
    }
    state.live.row_line_starts = row_line_starts;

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

    let y_base = if total_lines < viewport_h {
        text_area
            .y
            .saturating_add(viewport_h.saturating_sub(total_lines) as u16)
    } else {
        text_area.y
    };

    let visible_end = scroll_top.saturating_add(viewport_h).min(total_lines);

    if scroll_top < past_h {
        let past_end = visible_end.min(past_h);
        for (offset, (text, style)) in past_lines[scroll_top..past_end].iter().enumerate() {
            if !text.is_empty() {
                let y = y_base.saturating_add(offset as u16);
                buf.set_stringn(text_area.x, y, text, width, *style);
            }
        }
    }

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

    let vp = PaneViewport {
        area: text_area,
        y_base,
        scroll_top,
        visible_lines: visible_end.saturating_sub(scroll_top),
    };
    finish_translation_pane(sb_area, total_lines, vp, state, buf);
}
