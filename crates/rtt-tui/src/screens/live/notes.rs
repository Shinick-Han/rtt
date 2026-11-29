//! Embedded Live notes pane and markdown rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use rtt_core::{ExportState, NotesView, SummaryState};
use time::UtcOffset;

use crate::chrome::{render_scrollbar, StyledSpanLine};
use crate::key_config::RebindableAction;
use crate::screens::live::format_month_day_hm;
use crate::selection::{
    apply_selection_highlight, sync_notes_selectable_lines, PaneViewport, SelectablePane,
};
use crate::state::{
    format_note_hm, format_review_state, LiveFocus, TuiState, NOTES_EMPTY_DISABLED_TEXT,
    NOTES_EMPTY_ENABLED_TEXT, NOTES_EXPORT_LOCAL_TEXT, NOTES_EXPORT_PENDING_TEXT,
    NOTES_UPDATING_TEXT, NOTES_WRITING_SUMMARY_TEXT,
};
use crate::theme::Theme;
use crate::wrap::{display_width, render_span_line_clipped, truncate_to_width, wrap_text};

const PREV_NOTE_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn parse_note_id_mdhm(id: &str) -> Option<String> {
    let bytes = id.as_bytes();
    if bytes.len() < 13 || bytes[8] != b'-' {
        return None;
    }
    let month: usize = id.get(4..6)?.parse().ok()?;
    let day: u8 = id.get(6..8)?.parse().ok()?;
    let hour: u8 = id.get(9..11)?.parse().ok()?;
    let min: u8 = id.get(11..13)?.parse().ok()?;
    let m_name = PREV_NOTE_MONTHS.get(month.checked_sub(1)?)?;
    if !(1..=31).contains(&day) || hour > 23 || min > 59 {
        return None;
    }
    Some(format!("{m_name} {day} {hour:02}:{min:02}"))
}

fn format_previous_note_header(notes: &NotesView, local_offset: UtcOffset) -> String {
    if let Some(id) = notes.id.as_ref() {
        if let Some(mdhm) = parse_note_id_mdhm(&id.0) {
            return format!("Previous note · {mdhm}");
        }
    }
    let fallback_ts = notes
        .keynotes
        .first()
        .map(|k| k.at)
        .or(match notes.summary {
            SummaryState::Done { at, .. } => Some(at),
            _ => None,
        });
    if let Some(ts) = fallback_ts {
        if let Some(mdhm) = format_month_day_hm(ts, local_offset) {
            return format!("Previous note · {mdhm}");
        }
    }
    "Previous note".to_string()
}

/// Renders the embedded Live notes pane (`notes-plan` N-U2/N-U3/N-C1/N-C2/N-C7/N-C8,
/// `liveui-plan` L-5, L-7, `keep-plan` 3.3) inside `text_area`.
pub(crate) fn render_notes_content(
    text_area: Rect,
    sb_area: Rect,
    side_by_side: bool,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let theme = state.theme();
    if text_area.width == 0 || text_area.height == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        state.live.selection.notes.viewport = PaneViewport::default();
        return;
    }

    let width = usize::from(text_area.width);
    let local_offset = state.local_offset();
    let notes_enabled = state.settings_status().notes_enabled;
    let notes_focused = state.live_focus() == LiveFocus::Notes;
    let showing_previous = state.is_showing_previous_note();
    let notes = if showing_previous {
        state
            .previous_note()
            .cloned()
            .unwrap_or_else(|| state.notes_view().clone())
    } else {
        state.notes_view().clone()
    };
    let export_state = state.notes_export().clone();

    let (cur_y, rem_h) = if showing_previous {
        render_previous_note_header(text_area, &notes, local_offset, theme, buf)
    } else {
        render_notes_header(
            text_area,
            side_by_side,
            &notes,
            &export_state,
            notes_focused,
            theme,
            buf,
        )
    };

    let list_h = usize::from(rem_h);
    if list_h == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        state.live.selection.notes.viewport = PaneViewport::default();
        return;
    }

    let summary_key = state.keymap().active_key_label(RebindableAction::Summary);
    let mut lines = build_notes_keynotes_lines(
        &notes,
        notes_enabled,
        summary_key,
        local_offset,
        width,
        theme,
    );
    append_notes_summary_and_review(&mut lines, &notes, local_offset, width, theme);

    let total_lines = lines.len();
    let scroll_top = state.sync_notes_scroll_metrics(total_lines, list_h);

    for (row_offset, spans) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = cur_y.saturating_add(row_offset as u16);
        if !spans.is_empty() {
            render_span_line_clipped(text_area.x, y, width, spans, buf);
        }
    }

    let notes_vp = PaneViewport {
        area: Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        y_base: cur_y,
        scroll_top,
        visible_lines: total_lines.saturating_sub(scroll_top).min(list_h),
    };
    sync_notes_selectable_lines(
        &mut state.live.selection.notes,
        &notes,
        notes_enabled,
        summary_key,
        local_offset,
        notes_vp,
    );
    apply_selection_highlight(
        SelectablePane::Notes,
        notes_vp,
        &state.live.selection.notes.lines,
        state.live.selection.selection,
        theme,
        buf,
    );

    if total_lines > list_h {
        render_scrollbar(
            Rect::new(sb_area.x, cur_y, 1, rem_h),
            total_lines,
            list_h,
            scroll_top,
            theme,
            buf,
        );
    }
}

fn render_previous_note_header(
    text_area: Rect,
    notes: &NotesView,
    local_offset: UtcOffset,
    theme: Theme,
    buf: &mut Buffer,
) -> (u16, u16) {
    let width = usize::from(text_area.width);
    let header = truncate_to_width(&format_previous_note_header(notes, local_offset), width);
    buf.set_stringn(text_area.x, text_area.y, &header, width, theme.muted());

    let mut cur_y = text_area.y.saturating_add(1);
    let mut rem_h = text_area.height.saturating_sub(1);
    if rem_h >= 3 {
        cur_y = cur_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }
    (cur_y, rem_h)
}

fn render_notes_header(
    text_area: Rect,
    side_by_side: bool,
    notes: &NotesView,
    export_state: &ExportState,
    notes_focused: bool,
    theme: Theme,
    buf: &mut Buffer,
) -> (u16, u16) {
    let width = usize::from(text_area.width);
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let muted = theme.muted();

    let mut cur_y = text_area.y;
    let mut rem_h = text_area.height;

    // Header row: when a note segment has started, show title + line count + export status;
    // in side-by-side layout when empty, show a compact "Notes" header so L-7 focus bolding is visible.
    if notes.id.is_some() {
        let title_style = if side_by_side {
            if notes_focused {
                primary_bold
            } else {
                body
            }
        } else {
            primary_bold
        };
        let count_label = format!(" · {} lines", notes.lines);
        let left_spans: StyledSpanLine = vec![
            (notes.title.clone(), title_style),
            (count_label.clone(), muted),
        ];
        let left_w = display_width(&notes.title).saturating_add(display_width(&count_label));

        let export_label = match export_state {
            ExportState::Local => NOTES_EXPORT_LOCAL_TEXT.to_string(),
            ExportState::Saved { target } => format!("Saved to {target}"),
            ExportState::Pending { .. } => NOTES_EXPORT_PENDING_TEXT.to_string(),
        };
        let right_text = if notes.updating {
            format!("{export_label} · {NOTES_UPDATING_TEXT}")
        } else {
            export_label
        };
        let right_w = display_width(&right_text);

        if left_w.saturating_add(2).saturating_add(right_w) <= width {
            render_span_line_clipped(text_area.x, cur_y, width, &left_spans, buf);
            let rx = text_area
                .x
                .saturating_add(width.saturating_sub(right_w) as u16);
            buf.set_stringn(rx, cur_y, &right_text, right_w, muted);
            cur_y = cur_y.saturating_add(1);
            rem_h = rem_h.saturating_sub(1);
        } else {
            // Narrow layout (e.g. 52x16 with a long export target): stack export/updating status on row 1
            // so neither the title nor N-C7/N-C8 gets clipped.
            render_span_line_clipped(text_area.x, cur_y, width, &left_spans, buf);
            cur_y = cur_y.saturating_add(1);
            rem_h = rem_h.saturating_sub(1);
            if rem_h > 0 {
                let clipped_right = truncate_to_width(&right_text, width);
                let rw = display_width(&clipped_right);
                let rx = text_area.x.saturating_add(width.saturating_sub(rw) as u16);
                buf.set_stringn(rx, cur_y, &clipped_right, rw, muted);
                cur_y = cur_y.saturating_add(1);
                rem_h = rem_h.saturating_sub(1);
            }
        }

        // Blank spacer below header when height allows.
        if rem_h >= 3 {
            cur_y = cur_y.saturating_add(1);
            rem_h = rem_h.saturating_sub(1);
        }
    } else if side_by_side {
        let header_style = if notes_focused { primary_bold } else { muted };
        buf.set_stringn(text_area.x, cur_y, "Notes", width, header_style);
        cur_y = cur_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
        if rem_h >= 3 {
            cur_y = cur_y.saturating_add(1);
            rem_h = rem_h.saturating_sub(1);
        }
    }

    (cur_y, rem_h)
}

fn notes_empty_copy(notes_enabled: bool, summary_key: &str) -> String {
    if notes_enabled {
        NOTES_EMPTY_ENABLED_TEXT.to_string()
    } else if summary_key == RebindableAction::Summary.default_key() {
        NOTES_EMPTY_DISABLED_TEXT.to_string()
    } else {
        format!("Live notes are off. Press {summary_key} for a summary.")
    }
}

fn build_notes_keynotes_lines(
    notes: &NotesView,
    notes_enabled: bool,
    summary_key: &str,
    local_offset: UtcOffset,
    width: usize,
    theme: Theme,
) -> Vec<StyledSpanLine> {
    let body = theme.body();
    let muted = theme.muted();
    let mut lines: Vec<StyledSpanLine> = Vec::new();

    if notes.id.is_none()
        && notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
    {
        let empty_copy = notes_empty_copy(notes_enabled, summary_key);
        for wrapped in wrap_text(&empty_copy, width) {
            lines.push(vec![(wrapped, muted)]);
        }
        return lines;
    }

    // Keynotes: "HH:MM  text" (timestamp muted, body wrapped with hanging indent).
    for kn in &notes.keynotes {
        let hm = format_note_hm(kn.at, local_offset);
        let prefix = format!("{hm}  ");
        let prefix_w = display_width(&prefix);
        let indent_w = if width > prefix_w + 4 { prefix_w } else { 0 };
        let text_w = width.saturating_sub(indent_w).max(1);
        let wrapped = wrap_text(&kn.text, text_w);
        if wrapped.is_empty() {
            lines.push(vec![(prefix, muted)]);
        } else {
            for (idx, chunk) in wrapped.into_iter().enumerate() {
                if idx == 0 {
                    lines.push(vec![(prefix.clone(), muted), (chunk, body)]);
                } else if indent_w > 0 {
                    lines.push(vec![(" ".repeat(indent_w), muted), (chunk, body)]);
                } else {
                    lines.push(vec![(chunk, body)]);
                }
            }
        }
    }

    if notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
        && matches!(notes.review, rtt_core::ReviewState::Idle)
    {
        let empty_copy = notes_empty_copy(notes_enabled, summary_key);
        for wrapped in wrap_text(&empty_copy, width) {
            lines.push(vec![(wrapped, muted)]);
        }
    }

    lines
}

fn append_notes_summary_and_review(
    lines: &mut Vec<StyledSpanLine>,
    notes: &NotesView,
    local_offset: UtcOffset,
    width: usize,
    theme: Theme,
) {
    let muted = theme.muted();
    let rule = theme.rule();
    let danger = theme.danger();

    // Summary section (idle / generating / done / failed).
    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if !lines.is_empty() {
                lines.push(Vec::new());
            }
            lines.push(vec![(NOTES_WRITING_SUMMARY_TEXT.to_string(), muted)]);
            if !text.trim().is_empty() {
                lines.push(Vec::new());
                lines.extend(build_notes_markdown_lines(text, width, theme));
            }
        }
        SummaryState::Done { at, markdown } => {
            if !lines.is_empty() {
                lines.push(Vec::new());
            }
            let hm = format_note_hm(*at, local_offset);
            let label = format!("Summary · {hm}");
            let label_w = display_width(&label);
            let mut divider: StyledSpanLine = vec![(label, muted)];
            if label_w.saturating_add(2) < width {
                let rule_w = width.saturating_sub(label_w.saturating_add(1));
                divider.push((" ".to_string(), muted));
                divider.push(("─".repeat(rule_w), rule));
            }
            lines.push(divider);
            if !markdown.trim().is_empty() {
                lines.push(Vec::new());
                lines.extend(build_notes_markdown_lines(markdown, width, theme));
            }
        }
        SummaryState::Failed { message } => {
            if !lines.is_empty() {
                lines.push(Vec::new());
            }
            for wrapped in wrap_text(message, width) {
                lines.push(vec![(wrapped, danger)]);
            }
        }
    }

    // Meeting brief review status line below the summary (review-plan R-17, RV-1..RV-7).
    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        if !lines.is_empty() {
            lines.push(Vec::new());
        }
        let review_style = if is_error { danger } else { muted };
        for wrapped in wrap_text(&review_text, width) {
            lines.push(vec![(wrapped, review_style)]);
        }
    }
}

/// Renders Markdown summary lines for the Notes tab (`notes-plan` N-U2):
/// `#` headings are bold with leading `#` markers hidden; bullet/list lines keep their markers.
fn build_notes_markdown_lines(markdown: &str, width: usize, theme: Theme) -> Vec<StyledSpanLine> {
    let primary_bold = theme.primary_bold();
    let body = theme.body();
    let mut out: Vec<StyledSpanLine> = Vec::new();

    for raw_line in markdown.lines() {
        let trimmed_end = raw_line.trim_end();
        let trimmed = trimmed_end.trim_start();
        if trimmed.is_empty() {
            if !out.is_empty() && !out.last().is_some_and(Vec::is_empty) {
                out.push(Vec::new());
            }
            continue;
        }

        // Markdown heading: 1..=6 leading `#` followed by space (or end of line).
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                let heading_text = rest.trim();
                if !heading_text.is_empty() {
                    for wrapped in wrap_text(heading_text, width) {
                        out.push(vec![(wrapped, primary_bold)]);
                    }
                }
                continue;
            }
        }

        // Preserve bullet prefix (`- `, `* `, `• `) with a clean hanging indent on wrapped lines.
        let bullet_prefix = trimmed
            .strip_prefix("- ")
            .map(|r| ("- ", r))
            .or_else(|| trimmed.strip_prefix("* ").map(|r| ("* ", r)))
            .or_else(|| trimmed.strip_prefix("• ").map(|r| ("• ", r)));

        if let Some((marker, item_text)) = bullet_prefix {
            let marker_w = display_width(marker);
            let indent_w = if width > marker_w + 4 { marker_w } else { 0 };
            let text_w = width.saturating_sub(indent_w).max(1);
            let wrapped = wrap_text(item_text, text_w);
            if wrapped.is_empty() {
                out.push(vec![(marker.to_string(), body)]);
            } else {
                for (idx, chunk) in wrapped.into_iter().enumerate() {
                    if idx == 0 {
                        out.push(vec![(format!("{marker}{chunk}"), body)]);
                    } else if indent_w > 0 {
                        out.push(vec![(format!("{}{chunk}", " ".repeat(indent_w)), body)]);
                    } else {
                        out.push(vec![(chunk, body)]);
                    }
                }
            }
        } else {
            for wrapped in wrap_text(trimmed, width) {
                out.push(vec![(wrapped, body)]);
            }
        }
    }

    while out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out
}
