//! Embedded Live notes pane and markdown rendering.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use rtt_core::{ExportState, KeynoteKind, NotesView, SummaryState};
use time::UtcOffset;

use crate::chrome::{render_scrollbar, StyledSpanLine};
use crate::hit::{HitTarget, ScrollTarget};
use crate::key_config::RebindableAction;
use crate::layout::{NotesSplit, Splitter};
use crate::screens::live::format_month_day_hm;
use crate::screens::live::memo_input::NOTE_DELETE_CONFIRM_TEXT;
use crate::selection::{
    apply_selection_highlight, sync_notes_keynotes_selectable_lines, sync_notes_selectable_lines,
    sync_summary_selectable_lines, PaneViewport, SelectablePane,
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

fn format_previous_note_header(
    notes: &NotesView,
    local_offset: UtcOffset,
    summary_key: &str,
) -> String {
    if let Some(id) = notes.id.as_ref() {
        if let Some(mdhm) = parse_note_id_mdhm(&id.0) {
            return format!("Previous note · {mdhm} · {summary_key} continue");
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
            return format!("Previous note · {mdhm} · {summary_key} continue");
        }
    }
    format!("Previous note · {summary_key} continue")
}

fn subpane_text_rect(pane: Rect) -> Rect {
    Rect::new(
        pane.x.saturating_add(1),
        pane.y,
        pane.width.saturating_sub(2),
        pane.height,
    )
}

fn subpane_sb_rect(pane: Rect) -> Rect {
    Rect::new(
        pane.x.saturating_add(pane.width.saturating_sub(1)),
        pane.y,
        1,
        pane.height,
    )
}

struct NotesRenderSnapshot {
    notes: NotesView,
    export_state: ExportState,
    summary_key: String,
    local_offset: UtcOffset,
    notes_enabled: bool,
    showing_previous: bool,
    theme: Theme,
}

impl NotesRenderSnapshot {
    fn capture(state: &TuiState) -> Self {
        let showing_previous = state.is_showing_previous_note();
        let notes = if showing_previous {
            state
                .previous_note()
                .cloned()
                .unwrap_or_else(|| state.notes_view().clone())
        } else {
            state.notes_view().clone()
        };
        Self {
            notes,
            export_state: state.notes_export().clone(),
            summary_key: state
                .keymap()
                .active_key_label(RebindableAction::Summary)
                .to_string(),
            local_offset: state.local_offset(),
            notes_enabled: state.settings_status().notes_enabled,
            showing_previous,
            theme: state.theme(),
        }
    }
}

/// Renders the embedded Live notes pane (`notes-plan` N-U2/N-U3/N-C1/N-C2/N-C7/N-C8,
/// `liveui-plan` L-5, L-7, `keep-plan` 3.3, `notesplit-plan` 3.4) inside `text_area`.
///
/// When `notes_split.summary` is `None`, follows the exact legacy single-list path.
/// When `notes_split.summary` is `Some(summary_rect)`, renders key points and summary in
/// independent scrollable/selectable sub-panes.
pub(crate) fn render_notes_content(
    text_area: Rect,
    sb_area: Rect,
    side_by_side: bool,
    notes_split: NotesSplit,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    if let Some(summary_rect) = notes_split.summary {
        render_notes_split_content(side_by_side, notes_split, summary_rect, state, buf);
        return;
    }

    state.set_summary_pane_rendered(false, None);
    state.sync_summary_scroll_metrics(0, 0);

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
    let summary_key = state.keymap().active_key_label(RebindableAction::Summary);

    let (cur_y, rem_h) = if showing_previous {
        render_previous_note_header(
            text_area,
            side_by_side && notes_focused,
            &notes,
            local_offset,
            summary_key,
            theme,
            buf,
        )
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

    let mut item_ranges = std::mem::take(&mut state.live.note_item_line_ranges);
    item_ranges.clear();
    let pending_delete = state.live.pending_note_delete;
    let selected_item = state.live.selected_note_item;
    let mut lines = build_notes_keynotes_lines(
        &KeynotesBuildCtx {
            notes: &notes,
            notes_enabled,
            summary_key,
            local_offset,
            width,
            theme,
            pending_delete,
        },
        &mut item_ranges,
    );
    state.live.note_item_line_ranges = item_ranges;
    append_notes_summary_and_review(&mut lines, &notes, local_offset, width, theme);

    let total_lines = lines.len();
    let scroll_top = state.sync_notes_scroll_metrics(total_lines, list_h);

    render_keynotes_visible_rows(
        Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        &lines,
        scroll_top,
        selected_item,
        theme,
        state.hit_map_mut(),
        buf,
    );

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

    if total_lines > list_h && sb_area.width > 0 && rem_h > 0 {
        let sb = Rect::new(sb_area.x, cur_y, 1, rem_h);
        state.live.sb_keynotes = Some(sb);
        state
            .hit_map_mut()
            .push(sb, HitTarget::Scrollbar(ScrollTarget::Keynotes));
        render_scrollbar(sb, total_lines, list_h, scroll_top, theme, buf);
    } else {
        state.live.sb_keynotes = None;
    }
}

fn render_notes_split_content(
    side_by_side: bool,
    notes_split: NotesSplit,
    summary_rect: Rect,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    state.set_summary_pane_rendered(true, Some(summary_rect));
    state
        .hit_map_mut()
        .push(summary_rect, HitTarget::SummaryPane);
    let snap = NotesRenderSnapshot::capture(state);

    if let Some((sep_rect, Splitter::SummaryWidth)) = notes_split.splitter {
        let rule = snap.theme.rule();
        for y in sep_rect.y..sep_rect.y.saturating_add(sep_rect.height) {
            buf.set_stringn(sep_rect.x, y, "│", 1, rule);
        }
    }

    render_split_keynotes_pane(side_by_side, notes_split.keynotes, &snap, state, buf);
    render_split_summary_pane(summary_rect, &snap, state, buf);
}

fn render_split_keynotes_pane(
    side_by_side: bool,
    pane: Rect,
    snap: &NotesRenderSnapshot,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let text_area = subpane_text_rect(pane);
    let sb_area = subpane_sb_rect(pane);
    if text_area.width == 0 || text_area.height == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        state.live.selection.notes.viewport = PaneViewport::default();
        return;
    }

    let width = usize::from(text_area.width);
    let notes_focused = state.live_focus() == LiveFocus::Notes;
    let (cur_y, rem_h) = if snap.showing_previous {
        render_previous_note_header(
            text_area,
            side_by_side && notes_focused,
            &snap.notes,
            snap.local_offset,
            &snap.summary_key,
            snap.theme,
            buf,
        )
    } else {
        render_notes_header(
            text_area,
            side_by_side,
            &snap.notes,
            &snap.export_state,
            notes_focused,
            snap.theme,
            buf,
        )
    };

    let list_h = usize::from(rem_h);
    if list_h == 0 {
        state.sync_notes_scroll_metrics(0, 0);
        state.live.selection.notes.viewport = PaneViewport::default();
        return;
    }

    let mut item_ranges = std::mem::take(&mut state.live.note_item_line_ranges);
    item_ranges.clear();
    let pending_delete = state.live.pending_note_delete;
    let selected_item = state.live.selected_note_item;
    let lines = build_notes_keynotes_lines(
        &KeynotesBuildCtx {
            notes: &snap.notes,
            notes_enabled: snap.notes_enabled,
            summary_key: &snap.summary_key,
            local_offset: snap.local_offset,
            width,
            theme: snap.theme,
            pending_delete,
        },
        &mut item_ranges,
    );
    state.live.note_item_line_ranges = item_ranges;
    let total_lines = lines.len();
    let scroll_top = state.sync_notes_scroll_metrics(total_lines, list_h);

    render_keynotes_visible_rows(
        Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        &lines,
        scroll_top,
        selected_item,
        snap.theme,
        state.hit_map_mut(),
        buf,
    );

    let notes_vp = PaneViewport {
        area: Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        y_base: cur_y,
        scroll_top,
        visible_lines: total_lines.saturating_sub(scroll_top).min(list_h),
    };
    sync_notes_keynotes_selectable_lines(
        &mut state.live.selection.notes,
        &snap.notes,
        snap.notes_enabled,
        &snap.summary_key,
        snap.local_offset,
        notes_vp,
    );
    apply_selection_highlight(
        SelectablePane::Notes,
        notes_vp,
        &state.live.selection.notes.lines,
        state.live.selection.selection,
        snap.theme,
        buf,
    );

    if total_lines > list_h && sb_area.width > 0 && rem_h > 0 {
        let sb = Rect::new(sb_area.x, cur_y, 1, rem_h);
        state.live.sb_keynotes = Some(sb);
        state
            .hit_map_mut()
            .push(sb, HitTarget::Scrollbar(ScrollTarget::Keynotes));
        render_scrollbar(sb, total_lines, list_h, scroll_top, snap.theme, buf);
    } else {
        state.live.sb_keynotes = None;
    }
}

fn render_split_summary_pane(
    pane: Rect,
    snap: &NotesRenderSnapshot,
    state: &mut TuiState,
    buf: &mut Buffer,
) {
    let text_area = subpane_text_rect(pane);
    let sb_area = subpane_sb_rect(pane);
    if text_area.width == 0 || text_area.height == 0 {
        state.sync_summary_scroll_metrics(0, 0);
        state.live.selection.summary.viewport = PaneViewport::default();
        return;
    }

    let width = usize::from(text_area.width);
    let summary_focused = state.live_focus() == LiveFocus::Summary;
    let (cur_y, rem_h) = render_summary_header(
        text_area,
        &snap.notes,
        snap.local_offset,
        summary_focused,
        snap.theme,
        buf,
    );

    let list_h = usize::from(rem_h);
    if list_h == 0 {
        state.sync_summary_scroll_metrics(0, 0);
        state.live.selection.summary.viewport = PaneViewport::default();
        return;
    }

    let lines = build_summary_body_lines(&snap.notes, width, snap.theme);
    let total_lines = lines.len();
    let scroll_top = state.sync_summary_scroll_metrics(total_lines, list_h);

    for (row_offset, spans) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = cur_y.saturating_add(row_offset as u16);
        if !spans.is_empty() {
            render_span_line_clipped(text_area.x, y, width, spans, buf);
        }
    }

    let summary_vp = PaneViewport {
        area: Rect::new(text_area.x, cur_y, text_area.width, rem_h),
        y_base: cur_y,
        scroll_top,
        visible_lines: total_lines.saturating_sub(scroll_top).min(list_h),
    };
    sync_summary_selectable_lines(&mut state.live.selection.summary, &snap.notes, summary_vp);
    apply_selection_highlight(
        SelectablePane::Summary,
        summary_vp,
        &state.live.selection.summary.lines,
        state.live.selection.selection,
        snap.theme,
        buf,
    );

    if total_lines > list_h && sb_area.width > 0 && rem_h > 0 {
        let sb = Rect::new(sb_area.x, cur_y, 1, rem_h);
        state.live.sb_summary = Some(sb);
        state
            .hit_map_mut()
            .push(sb, HitTarget::Scrollbar(ScrollTarget::Summary));
        render_scrollbar(sb, total_lines, list_h, scroll_top, snap.theme, buf);
    } else {
        state.live.sb_summary = None;
    }
}

fn render_summary_header(
    text_area: Rect,
    notes: &NotesView,
    local_offset: UtcOffset,
    summary_focused: bool,
    theme: Theme,
    buf: &mut Buffer,
) -> (u16, u16) {
    let width = usize::from(text_area.width);
    let label_style = if summary_focused {
        theme.primary_bold()
    } else {
        theme.muted()
    };
    let label = match &notes.summary {
        SummaryState::Done { at, .. } => {
            let hm = format_note_hm(*at, local_offset);
            format!("Summary · {hm}")
        }
        SummaryState::Generating { .. } => NOTES_WRITING_SUMMARY_TEXT.to_string(),
        SummaryState::Failed { .. } | SummaryState::Idle => "Summary".to_string(),
    };
    let label_w = display_width(&label);
    let mut header_spans: StyledSpanLine = vec![(label, label_style)];
    if label_w.saturating_add(2) < width {
        let rule_w = width.saturating_sub(label_w.saturating_add(1));
        header_spans.push((" ".to_string(), label_style));
        header_spans.push(("─".repeat(rule_w), theme.rule()));
    }
    render_span_line_clipped(text_area.x, text_area.y, width, &header_spans, buf);

    let mut cur_y = text_area.y.saturating_add(1);
    let mut rem_h = text_area.height.saturating_sub(1);
    if rem_h >= 3 {
        cur_y = cur_y.saturating_add(1);
        rem_h = rem_h.saturating_sub(1);
    }
    (cur_y, rem_h)
}

fn build_summary_body_lines(notes: &NotesView, width: usize, theme: Theme) -> Vec<StyledSpanLine> {
    let muted = theme.muted();
    let danger = theme.danger();
    let mut lines: Vec<StyledSpanLine> = Vec::new();

    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if !text.trim().is_empty() {
                lines.extend(build_notes_markdown_lines(text, width, theme));
            }
        }
        SummaryState::Done { markdown, .. } => {
            if !markdown.trim().is_empty() {
                lines.extend(build_notes_markdown_lines(markdown, width, theme));
            }
        }
        SummaryState::Failed { message } => {
            for wrapped in wrap_text(message, width) {
                lines.push(vec![(wrapped, danger)]);
            }
        }
    }

    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        if !lines.is_empty() {
            lines.push(Vec::new());
        }
        let review_style = if is_error { danger } else { muted };
        for wrapped in wrap_text(&review_text, width) {
            lines.push(vec![(wrapped, review_style)]);
        }
    }

    lines
}

fn render_previous_note_header(
    text_area: Rect,
    highlight_focus: bool,
    notes: &NotesView,
    local_offset: UtcOffset,
    summary_key: &str,
    theme: Theme,
    buf: &mut Buffer,
) -> (u16, u16) {
    let width = usize::from(text_area.width);
    let header = truncate_to_width(
        &format_previous_note_header(notes, local_offset, summary_key),
        width,
    );
    let style = if highlight_focus {
        theme.primary_bold()
    } else {
        theme.muted()
    };
    buf.set_stringn(text_area.x, text_area.y, &header, width, style);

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

/// Returns the plain-text prefix rendered before a keynote/memo body (`annot-plan` A-5).
/// Shared between `notes.rs` and `selection.rs` so drag selection aligns 1:1 with rendered cells.
#[must_use]
pub(crate) fn keynote_prefix_text(hm: &str, kind: KeynoteKind) -> String {
    match kind {
        KeynoteKind::Auto => format!("{hm}  "),
        KeynoteKind::Pinned => format!("{hm} ★ "),
        KeynoteKind::Memo => format!("{hm} Memo "),
    }
}

fn render_keynotes_visible_rows(
    area: Rect,
    lines: &[(StyledSpanLine, Option<usize>)],
    scroll_top: usize,
    selected_item: Option<usize>,
    theme: Theme,
    hit_map: &mut crate::hit::HitMap,
    buf: &mut Buffer,
) {
    let width = usize::from(area.width);
    let list_h = usize::from(area.height);
    let selected_style = theme.selected();

    for (row_offset, (spans, item_idx)) in lines.iter().skip(scroll_top).take(list_h).enumerate() {
        let y = area.y.saturating_add(row_offset as u16);
        let is_picked = item_idx.is_some() && *item_idx == selected_item;
        if is_picked {
            for dx in 0..area.width {
                buf[(area.x.saturating_add(dx), y)].set_style(selected_style);
            }
        }
        if !spans.is_empty() {
            if is_picked {
                let mut cursor = 0usize;
                for (text, style) in spans {
                    if cursor >= width {
                        break;
                    }
                    let rem = width.saturating_sub(cursor);
                    let clipped = truncate_to_width(text, rem);
                    let w = display_width(&clipped);
                    if w > 0 {
                        buf.set_stringn(
                            area.x.saturating_add(cursor as u16),
                            y,
                            &clipped,
                            w,
                            style.patch(selected_style),
                        );
                        cursor = cursor.saturating_add(w);
                    }
                }
            } else {
                render_span_line_clipped(area.x, y, width, spans, buf);
            }
        }
        if let Some(idx) = *item_idx {
            hit_map.push(
                Rect::new(area.x, y, area.width, 1),
                HitTarget::NoteItem(idx),
            );
        }
    }
}

struct KeynotesBuildCtx<'a> {
    notes: &'a NotesView,
    notes_enabled: bool,
    summary_key: &'a str,
    local_offset: UtcOffset,
    width: usize,
    theme: Theme,
    pending_delete: Option<usize>,
}

fn build_notes_keynotes_lines(
    ctx: &KeynotesBuildCtx<'_>,
    item_ranges: &mut Vec<(usize, usize)>,
) -> Vec<(StyledSpanLine, Option<usize>)> {
    let notes = ctx.notes;
    let notes_enabled = ctx.notes_enabled;
    let summary_key = ctx.summary_key;
    let local_offset = ctx.local_offset;
    let width = ctx.width;
    let theme = ctx.theme;
    let pending_delete = ctx.pending_delete;
    let body = theme.body();
    let muted = theme.muted();
    let danger = theme.danger();
    let mut lines: Vec<(StyledSpanLine, Option<usize>)> = Vec::new();

    if notes.id.is_none()
        && notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
    {
        let empty_copy = notes_empty_copy(notes_enabled, summary_key);
        for wrapped in wrap_text(&empty_copy, width) {
            lines.push((vec![(wrapped, muted)], None));
        }
        return lines;
    }

    // Keynotes (`annot-plan` A-5, D-2):
    // - Auto:   "HH:MM  text"
    // - Pinned: "HH:MM ★ text"
    // - Memo:   "HH:MM Memo text" (with muted "Memo")
    for (item_idx, kn) in notes.keynotes.iter().enumerate() {
        let start_line = lines.len();
        let hm = format_note_hm(kn.at, local_offset);
        let prefix_plain = keynote_prefix_text(&hm, kn.kind);
        let prefix_w = display_width(&prefix_plain);
        let indent_w = if width > prefix_w + 4 { prefix_w } else { 0 };
        let text_w = width.saturating_sub(indent_w).max(1);
        let wrapped = wrap_text(&kn.text, text_w);
        let is_deleting = pending_delete == Some(item_idx);

        if is_deleting {
            lines.push((
                vec![(truncate_to_width(NOTE_DELETE_CONFIRM_TEXT, width), danger)],
                Some(item_idx),
            ));
            for chunk in wrapped.into_iter().skip(1) {
                if indent_w > 0 {
                    lines.push((
                        vec![(" ".repeat(indent_w), muted), (chunk, muted)],
                        Some(item_idx),
                    ));
                } else {
                    lines.push((vec![(chunk, muted)], Some(item_idx)));
                }
            }
        } else if wrapped.is_empty() {
            lines.push((
                keynote_prefix_spans(&hm, kn.kind, muted, body),
                Some(item_idx),
            ));
        } else {
            for (idx, chunk) in wrapped.into_iter().enumerate() {
                if idx == 0 {
                    let mut spans = keynote_prefix_spans(&hm, kn.kind, muted, body);
                    spans.push((chunk, body));
                    lines.push((spans, Some(item_idx)));
                } else if indent_w > 0 {
                    lines.push((
                        vec![(" ".repeat(indent_w), muted), (chunk, body)],
                        Some(item_idx),
                    ));
                } else {
                    lines.push((vec![(chunk, body)], Some(item_idx)));
                }
            }
        }
        item_ranges.push((start_line, lines.len()));
    }

    if notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
        && matches!(notes.review, rtt_core::ReviewState::Idle)
    {
        let empty_copy = notes_empty_copy(notes_enabled, summary_key);
        for wrapped in wrap_text(&empty_copy, width) {
            lines.push((vec![(wrapped, muted)], None));
        }
    }

    lines
}

fn keynote_prefix_spans(
    hm: &str,
    kind: KeynoteKind,
    muted: ratatui::style::Style,
    body: ratatui::style::Style,
) -> StyledSpanLine {
    match kind {
        KeynoteKind::Auto => vec![(format!("{hm}  "), muted)],
        KeynoteKind::Pinned => vec![(format!("{hm} "), muted), ("★ ".to_string(), body)],
        KeynoteKind::Memo => vec![(format!("{hm} Memo "), muted)],
    }
}

fn append_notes_summary_and_review(
    lines: &mut Vec<(StyledSpanLine, Option<usize>)>,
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
                lines.push((Vec::new(), None));
            }
            lines.push((vec![(NOTES_WRITING_SUMMARY_TEXT.to_string(), muted)], None));
            if !text.trim().is_empty() {
                lines.push((Vec::new(), None));
                lines.extend(
                    build_notes_markdown_lines(text, width, theme)
                        .into_iter()
                        .map(|s| (s, None)),
                );
            }
        }
        SummaryState::Done { at, markdown } => {
            if !lines.is_empty() {
                lines.push((Vec::new(), None));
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
            lines.push((divider, None));
            if !markdown.trim().is_empty() {
                lines.push((Vec::new(), None));
                lines.extend(
                    build_notes_markdown_lines(markdown, width, theme)
                        .into_iter()
                        .map(|s| (s, None)),
                );
            }
        }
        SummaryState::Failed { message } => {
            if !lines.is_empty() {
                lines.push((Vec::new(), None));
            }
            for wrapped in wrap_text(message, width) {
                lines.push((vec![(wrapped, danger)], None));
            }
        }
    }

    // Meeting brief review status line below the summary (review-plan R-17, RV-1..RV-7).
    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        if !lines.is_empty() {
            lines.push((Vec::new(), None));
        }
        let review_style = if is_error { danger } else { muted };
        for wrapped in wrap_text(&review_text, width) {
            lines.push((vec![(wrapped, review_style)], None));
        }
    }
}

/// Renders Markdown summary lines for the Notes tab (`notes-plan` N-U2):
/// `#` headings are bold with leading `#` markers hidden; bullet/list lines keep their markers.
pub(crate) fn build_notes_markdown_lines(
    markdown: &str,
    width: usize,
    theme: Theme,
) -> Vec<StyledSpanLine> {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Modifier;
    use rtt_core::{
        CaptionLocale, EntryState, ExportState, Keynote, Lang, LogEntry, NoteId, NotesView,
        ReviewState, SentenceId, SummaryState, Timestamp, UiUpdate,
    };
    use rtt_session_core::{CaptionLocaleState, LanguageStatus};
    use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

    use super::*;
    use crate::key_config::RuntimeKeymap;
    use crate::state::tests::render_to_buffer;
    use crate::state::TuiState;
    use crate::theme::Theme;

    fn ts_utc(year: i32, month: Month, day: u8, h: u8, m: u8, s: u8) -> Timestamp {
        let dt = PrimitiveDateTime::new(
            Date::from_calendar_date(year, month, day).unwrap(),
            Time::from_hms(h, m, s).unwrap(),
        )
        .assume_utc();
        Timestamp::from_millis((dt.unix_timestamp_nanos() / 1_000_000) as i64)
    }

    fn render_full(st: &mut TuiState, w: u16, h: u16) -> Buffer {
        render_to_buffer(st, w, h)
    }

    fn buf_text(buf: &Buffer) -> String {
        let area = buf.area;
        let mut out = String::new();
        for y in 0..area.height {
            let mut row = String::new();
            for x in 0..area.width {
                row.push_str(buf[(x, y)].symbol());
            }
            out.push_str(row.trim_end());
            if y + 1 < area.height {
                out.push('\n');
            }
        }
        out
    }

    fn find_sub(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
        let area = buf.area;
        for y in 0..area.height {
            let mut row = String::new();
            for x in 0..area.width {
                row.push_str(buf[(x, y)].symbol());
            }
            if let Some(byte_idx) = row.find(needle) {
                let col = display_width(&row[..byte_idx]) as u16;
                return Some((col, y));
            }
        }
        None
    }

    fn sample_prev_note() -> NotesView {
        NotesView {
            id: Some(NoteId("20261128-143605".to_string())),
            title: "RTT 2026-11-28 14:36".to_string(),
            lines: 24,
            keynotes: vec![
                Keynote {
                    at: ts_utc(2026, Month::November, 28, 14, 38, 0),
                    text: "Agreed on v0.10.0 release checklist.".to_string(),
                    kind: rtt_core::KeynoteKind::Auto,
                },
                Keynote {
                    at: ts_utc(2026, Month::November, 28, 14, 42, 0),
                    text: "Resume continues persisted notes on F8.".to_string(),
                    kind: rtt_core::KeynoteKind::Auto,
                },
            ],
            updating: false,
            summary: SummaryState::Done {
                at: ts_utc(2026, Month::November, 28, 14, 45, 0),
                markdown: "## Decisions\n- Ship resume support in 0.10.0.".to_string(),
            },
            review: ReviewState::Idle,
        }
    }

    #[test]
    fn w1_previous_note_header_shows_f8_continue_and_respects_rebound_summary_key() {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st.set_say_pane_enabled(false);
        st.apply_update(UiUpdate::PreviousNote(sample_prev_note()));

        let buf = render_full(&mut st, 120, 30);
        let text = buf_text(&buf);
        assert!(
            text.contains("Previous note · Nov 28 14:36 · F8 continue"),
            "missing default F8 continue header:\n{text}"
        );
        let (hx, hy) =
            find_sub(&buf, "Previous note · Nov 28 14:36 · F8 continue").expect("header position");
        assert!(buf[(hx, hy)].modifier.contains(Modifier::DIM));

        // Rebinding `summary` to F12 updates the previous-note header key label.
        let mut overrides = BTreeMap::new();
        overrides.insert("summary".to_string(), "F12".to_string());
        let resolved = RuntimeKeymap::from_overrides(&overrides);
        assert!(resolved.notices.is_empty());
        st.set_keymap(resolved.keymap);

        let buf_rebound = render_full(&mut st, 120, 30);
        let text_rebound = buf_text(&buf_rebound);
        assert!(
            text_rebound.contains("Previous note · Nov 28 14:36 · F12 continue"),
            "missing rebound F12 continue header:\n{text_rebound}"
        );
        assert!(
            !text_rebound.contains("F8 continue"),
            "stale default key label remained:\n{text_rebound}"
        );

        // Fallback timestamp and no-timestamp formatting also append `{key} continue`.
        let mut no_id = sample_prev_note();
        no_id.id = None;
        assert_eq!(
            format_previous_note_header(&no_id, UtcOffset::UTC, "F12"),
            "Previous note · Nov 28 14:38 · F12 continue"
        );
        let no_ts = NotesView::default();
        assert_eq!(
            format_previous_note_header(&no_ts, UtcOffset::UTC, "F12"),
            "Previous note · F12 continue"
        );
    }

    #[test]
    fn w1_previous_note_header_truncates_after_timestamp_in_narrow_pane() {
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st.apply_update(UiUpdate::PreviousNote(sample_prev_note()));

        // Width 32 fits "Previous note · Nov 28 14:36" (28 cols) and clips the trailing "F8 continue" first.
        let area = Rect::new(0, 0, 32, 6);
        let mut buf = Buffer::empty(area);
        render_notes_content(
            Rect::new(0, 0, 31, 6),
            Rect::new(31, 0, 1, 6),
            true,
            NotesSplit::unsplit(area),
            &mut st,
            &mut buf,
        );
        let first_line = buf_text(&buf).lines().next().unwrap_or("").to_string();
        assert!(
            first_line.starts_with("Previous note · Nov 28 14:36"),
            "timestamp should survive before trailing hint is clipped: {first_line:?}"
        );
        assert!(
            !first_line.contains("F8 continue"),
            "trailing continue hint should be clipped in 31-col pane: {first_line:?}"
        );
        assert!(display_width(&first_line) <= 31);

        // Even narrower (20 cols) truncates cleanly within width without panicking.
        let narrow = Rect::new(0, 0, 20, 6);
        let mut narrow_buf = Buffer::empty(narrow);
        render_notes_content(
            Rect::new(0, 0, 19, 6),
            Rect::new(19, 0, 1, 6),
            true,
            NotesSplit::unsplit(narrow),
            &mut st,
            &mut narrow_buf,
        );
        let narrow_line = buf_text(&narrow_buf)
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        assert!(narrow_line.starts_with("Previous note"), "{narrow_line:?}");
        assert!(display_width(&narrow_line) <= 19);
    }

    #[test]
    fn w1_previous_note_is_discarded_after_current_content_and_stays_gone_after_clear() {
        // 1. Current note receives a keynote -> previous_note dropped permanently, even after empty NotesView (Ctrl+L).
        let mut st = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st.set_say_pane_enabled(false);
        st.apply_update(UiUpdate::PreviousNote(sample_prev_note()));
        assert!(st.is_showing_previous_note());
        assert!(st.previous_note().is_some());

        // Empty current note does NOT discard previous_note yet.
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261129-100000".to_string())),
            title: "RTT 2026-11-29 10:00".to_string(),
            lines: 2,
            keynotes: Vec::new(),
            updating: false,
            summary: SummaryState::Idle,
            review: ReviewState::Idle,
        }));
        assert!(st.is_showing_previous_note());
        assert!(st.previous_note().is_some());

        // Current note receives a keynote -> previous_note is discarded.
        st.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261129-100000".to_string())),
            title: "RTT 2026-11-29 10:00".to_string(),
            lines: 6,
            keynotes: vec![Keynote {
                at: ts_utc(2026, Month::November, 29, 10, 2, 0),
                text: "Current run key point.".to_string(),
                kind: rtt_core::KeynoteKind::Auto,
            }],
            updating: false,
            summary: SummaryState::Idle,
            review: ReviewState::Idle,
        }));
        assert!(!st.is_showing_previous_note());
        assert!(st.previous_note().is_none());

        // Simulated Ctrl+L pushes an empty NotesView -> previous_note MUST NOT reappear.
        st.apply_update(UiUpdate::Notes(NotesView::default()));
        assert!(!st.is_showing_previous_note());
        assert!(st.previous_note().is_none());
        let after_clear = buf_text(&render_full(&mut st, 120, 30));
        assert!(
            !after_clear.contains("Previous note"),
            "stale previous note reappeared after clear:\n{after_clear}"
        );

        // 2. Current note gets non-Idle summary (e.g. F8 resume Generating) -> discarded and stays gone after clear.
        let mut st2 = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st2.apply_update(UiUpdate::PreviousNote(sample_prev_note()));
        st2.apply_update(UiUpdate::Notes(NotesView {
            id: Some(NoteId("20261128-143605".to_string())),
            title: "RTT 2026-11-28 14:36".to_string(),
            lines: 10,
            keynotes: Vec::new(),
            updating: false,
            summary: SummaryState::Generating {
                text: String::new(),
            },
            review: ReviewState::Idle,
        }));
        assert!(!st2.is_showing_previous_note());
        assert!(st2.previous_note().is_none());
        st2.apply_update(UiUpdate::Notes(NotesView::default()));
        assert!(!st2.is_showing_previous_note());
        assert!(st2.previous_note().is_none());

        // 3. Current note gets non-Idle review state via NotesReview -> discarded and stays gone after clear.
        let mut st3 = TuiState::with_theme(UtcOffset::UTC, Theme::Plain);
        st3.apply_update(UiUpdate::PreviousNote(sample_prev_note()));
        let cur_id = NoteId("20261129-110000".to_string());
        st3.apply_update(UiUpdate::Notes(NotesView {
            id: Some(cur_id.clone()),
            title: "RTT 2026-11-29 11:00".to_string(),
            lines: 1,
            keynotes: Vec::new(),
            updating: false,
            summary: SummaryState::Idle,
            review: ReviewState::Idle,
        }));
        assert!(st3.is_showing_previous_note());
        st3.apply_update(UiUpdate::NotesReview {
            id: cur_id,
            state: ReviewState::Drafting,
        });
        assert!(!st3.is_showing_previous_note());
        assert!(st3.previous_note().is_none());
        st3.apply_update(UiUpdate::Notes(NotesView::default()));
        assert!(!st3.is_showing_previous_note());
        assert!(st3.previous_note().is_none());
    }

    #[test]
    fn w1_resume_previous_note_header_captures_120x30_and_80x24() {
        let make_state = || {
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
            st.apply_update(UiUpdate::NotesExport(ExportState::Local));
            st.apply_update(UiUpdate::HistoryLoaded(Vec::new()));
            st.apply_update(UiUpdate::HistoryOlder {
                entries: vec![LogEntry {
                    id: SentenceId(1),
                    at: ts_utc(2026, Month::November, 28, 14, 44, 0),
                    state: EntryState::Done,
                    source: "Let us pick this up again tomorrow afternoon.".to_string(),
                    translation: Some("We will revisit this topic tomorrow.".to_string()),
                    lang: Some(Lang::Ko),
                    speaker: None,
                }],
                reached_start: true,
            });
            st.apply_update(UiUpdate::PreviousNote(sample_prev_note()));
            st
        };

        let print = std::env::var_os("RTT_PRINT_RESUME_CAPTURES").is_some();
        for (w, h) in [(120u16, 30u16), (80, 24)] {
            let mut st = make_state();
            let buf = render_full(&mut st, w, h);
            let text = buf_text(&buf);
            if w >= 100 {
                assert!(
                    text.contains("Previous note · Nov 28 14:36 · F8 continue"),
                    "{w}x{h} missing continue header:\n{text}"
                );
            } else {
                // At 80x24 with a Done summary, Notes splits left/right so the 36-col keynotes
                // header keeps the timestamp while clipping the trailing continue hint.
                assert!(
                    text.contains("Previous note · Nov 28 14:36"),
                    "{w}x{h} missing previous note timestamp header:\n{text}"
                );
            }
            assert!(
                text.contains("Summary · 14:45") && text.contains("Decisions"),
                "{w}x{h} missing split previous summary:\n{text}"
            );
            if print {
                println!("=== RESUME_HEADER_{w}x{h} ===");
                println!("{text}");
            }
        }
    }
}
