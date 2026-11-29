//! Sessions list and audio file explorer rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use crate::chrome::{render_scrollbar, StyledSpanLine};
use crate::hit::{HitTarget, ScrollTarget};
use crate::key_config::RebindableAction;
use crate::state::{format_duration_compact, format_session_datetime, TuiState};
use crate::wrap::{middle_truncate_path, render_span_line_clipped, truncate_to_width};

/// Renders the Sessions screen (U-7) or the audio file explorer modal (U-9) inside the frame.
pub(crate) fn render_sessions_content(
    text_area: Rect,
    sb_area: Rect,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    state.set_sessions_scrollbar_rect(Rect::default());
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    // If the file explorer overlay is open (F7), it occupies the full Sessions content area (U-9).
    if state.is_explorer_open() {
        let (explorer, hit_map) = state.explorer_and_hit_map_mut();
        if let Some(explorer) = explorer {
            explorer.render_with_hits(text_area, theme, hit_map, buf);
        }
        return;
    }

    let width = usize::from(text_area.width);
    let muted = theme.muted();

    // Row 0: sessions_dir path (muted, middle-truncated if wider than content width, U-7).
    let mut cur_y = text_area.y;
    let mut rem_h = text_area.height;
    let dir_display = state.sessions_dir_display().to_string();
    if !dir_display.is_empty() && rem_h > 0 {
        let clipped = middle_truncate_path(&dir_display, width);
        buf.set_stringn(text_area.x, cur_y, &clipped, width, muted);
        cur_y = cur_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }

    if rem_h == 0 {
        return;
    }

    // Bottom slot: inline rename prompt, delete-confirm notice, or session alert.
    let bottom_bar: Option<StyledSpanLine> = if let Some(buf_text) = state.rename_buffer() {
        Some(vec![
            ("Rename: ".to_string(), muted),
            (format!("{buf_text}_"), theme.primary()),
        ])
    } else if state.pending_trash_id().is_some() {
        Some(vec![(
            "Press Delete again to move to trash.".to_string(),
            muted,
        )])
    } else if let Some(alert) = state.session_alert() {
        let style = if alert.is_error {
            theme.danger()
        } else {
            muted
        };
        Some(vec![(alert.text.clone(), style)])
    } else {
        None
    };

    if let Some(bar_spans) = bottom_bar {
        let bar_y = cur_y.saturating_add(rem_h.saturating_sub(1));
        render_span_line_clipped(text_area.x, bar_y, width, &bar_spans, buf);
        rem_h = rem_h.saturating_sub(1);
        // R4-3: Reserve 1 blank spacer row above alert/status bar when room remains.
        if rem_h > 0 {
            rem_h = rem_h.saturating_sub(1);
        }
    }

    if rem_h == 0 {
        return;
    }

    // Blank spacer below directory header when height allows.
    if !dir_display.is_empty() && rem_h >= 3 {
        cur_y = cur_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }

    let list_h = usize::from(rem_h);
    let scroll_top = state.sync_session_list_scroll(list_h);

    if state.sessions().is_empty() {
        let record_key = state.keymap().active_key_label(RebindableAction::Record);
        let empty_raw = format!("No sessions · {record_key} Record · F7 Open file");
        let empty_msg = truncate_to_width(&empty_raw, width);
        buf.set_stringn(text_area.x, cur_y, &empty_msg, width, muted);
        return;
    }

    render_session_rows(
        Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        Rect::new(sb_area.x, cur_y, 1, rem_h),
        scroll_top,
        state,
        buf,
    );
}

fn render_session_rows(
    list_area: Rect,
    sb_area: Rect,
    scroll_top: usize,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    let width = usize::from(list_area.width);
    let list_h = usize::from(list_area.height);
    let muted = theme.muted();
    let body = theme.body();
    let selected_style = theme.selected();
    let rec_style = theme.recording();

    let local_offset = state.local_offset();
    let selected_idx = state.session_selected();
    let rec_id = state.recording_session_id().cloned();
    let total = state.sessions().len();

    for (row_offset, session) in state
        .sessions()
        .iter()
        .skip(scroll_top)
        .take(list_h)
        .enumerate()
    {
        let idx = scroll_top + row_offset;
        let y = list_area.y.saturating_add(row_offset as u16);
        let is_selected = idx == selected_idx;
        let is_recording = rec_id.as_ref() == Some(&session.id);

        if is_selected {
            for dx in 0..list_area.width {
                buf[(list_area.x.saturating_add(dx), y)].set_style(selected_style);
            }
        }

        let apply_sel = |base: Style| -> Style {
            if is_selected {
                base.patch(selected_style)
            } else {
                base
            }
        };

        let date_str = format_session_datetime(session.created_at, local_offset);
        let name_str = if session.external {
            format!("{} (external)", session.name)
        } else {
            session.name.clone()
        };
        let meta_str = if session.missing_media {
            "Missing audio".to_string()
        } else {
            let dur = format_duration_compact(session.total_duration_ms);
            if session.lines == 1 {
                format!("{dur}  1 line")
            } else {
                format!("{dur}  {} lines", session.lines)
            }
        };

        let mut spans: StyledSpanLine = Vec::new();
        if is_recording {
            spans.push(("● ".to_string(), apply_sel(rec_style)));
        }

        if session.missing_media {
            spans.push((
                format!("{date_str}  {name_str}  {meta_str}"),
                apply_sel(muted),
            ));
        } else {
            spans.push((format!("{date_str}  "), apply_sel(muted)));
            spans.push((name_str, apply_sel(body)));
            spans.push((format!("  {meta_str}"), apply_sel(muted)));
        }

        render_span_line_clipped(list_area.x, y, width, &spans, buf);
    }

    let visible_rows = total.saturating_sub(scroll_top).min(list_h);
    {
        let hit_map = state.hit_map_mut();
        for row_offset in 0..visible_rows {
            let idx = scroll_top + row_offset;
            let y = list_area.y.saturating_add(row_offset as u16);
            hit_map.push(
                Rect::new(list_area.x, y, list_area.width, 1),
                HitTarget::SessionRow(idx),
            );
        }
    }

    if total > list_h {
        render_scrollbar(sb_area, total, list_h, scroll_top, theme, buf);
        state
            .hit_map_mut()
            .push(sb_area, HitTarget::Scrollbar(ScrollTarget::Sessions));
        state.set_sessions_scrollbar_rect(sb_area);
    }
}
