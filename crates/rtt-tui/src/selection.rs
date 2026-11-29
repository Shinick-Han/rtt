//! Pane-local drag selection, wrapped-line copy reconstruction, highlight rendering,
//! and timestamp range queries (`keep-plan` section 3.5).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use rtt_core::{ComposeState, NotesView, Speaker, SummaryState, Timestamp};
use rtt_uicommon::format::{FormattedRow, RowStateKind};
use time::UtcOffset;
use unicode_width::UnicodeWidthChar;

use crate::key_config::RebindableAction;
use crate::screens::live::say::{SayEntry, SAY_TRANSLATING_TEXT};
use crate::screens::live::{format_date_divider_ymd, local_ymd, RowMeta, HISTORY_EARLIER_DIVIDER};
use crate::state::{
    format_note_hm, format_review_state, TuiAction, TuiState, COPIED_LABEL,
    NOTES_EMPTY_DISABLED_TEXT, NOTES_EMPTY_ENABLED_TEXT, NOTES_WRITING_SUMMARY_TEXT,
};
use crate::theme::Theme;
use crate::wrap::{
    dialogue_item_width, display_width, truncate_to_width, wrap_right_aligned, wrap_text,
};

/// Duration for which `"Copied"` remains visible on the status bar after copying a selection
/// (`keep-plan` section 3.5).
pub const SELECTION_COPY_FEEDBACK_DURATION: Duration = Duration::from_millis(1500);

/// Live-tab pane that supports drag-to-select and `Ctrl+C` copy (`keep-plan` section 3.5, `notesplit-plan` 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectablePane {
    /// Live translation/transcript history pane (excludes alerts, reply dock, and modals).
    Translation,
    /// Live notes pane body (current note or previous note; excludes header).
    Notes,
    /// Live notes summary sub-pane body (excludes divider/header row).
    Summary,
    /// Live Say translated entry list (excludes the bottom input line).
    Say,
}

/// Content-relative text selection within a single Live pane (`keep-plan` section 3.5).
///
/// Coordinates are `(line, col)` where `line` is the index into the pane's full
/// [`SelectableLines`] list and `col` is the display column offset from the pane's content left
/// edge (2 cells for wide Hangul/CJK characters). Endpoints are inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Pane owning this selection (only one pane can have a selection at a time).
    pub pane: SelectablePane,
    /// Starting `(line, col)` where the drag began.
    pub anchor: (usize, usize),
    /// Current `(line, col)` at the pointer end of the drag.
    pub head: (usize, usize),
}

impl Selection {
    /// Returns `(start, end)` ordered lexicographically by `(line, col)`.
    #[must_use]
    pub fn ordered(self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Returns the inclusive `(start_line, end_line)` range covered by this selection.
    #[must_use]
    pub fn line_range(self) -> (usize, usize) {
        let ((start_line, _), (end_line, _)) = self.ordered();
        (start_line, end_line)
    }

    /// Returns the number of visual lines spanned by this selection (at least 1).
    #[must_use]
    pub fn line_count(self) -> usize {
        let (start_line, end_line) = self.line_range();
        end_line.saturating_sub(start_line).saturating_add(1)
    }
}

/// One rendered visual line tracked for drag selection and smart wrapped-line copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectableLine {
    /// Visible text of this line (excluding leading alignment/indent spaces).
    pub text: String,
    /// Horizontal cell offset from the pane content's left edge.
    pub x_offset: usize,
    /// `true` when this visual line wrapped from the previous line without an explicit newline.
    pub continued: bool,
    /// When `continued` is `true`, whether re-joining with the previous line inserts a space.
    pub join_with_space: bool,
    /// Timestamp of the owning translation entry (`None` for blank separators, Notes, or Say).
    pub timestamp: Option<Timestamp>,
    /// Index of the owning `FormattedRow` in `LiveScreen::rows`, used to keep selection anchored
    /// if older rows are evicted from or prepended to the top.
    pub row_index: Option<usize>,
    /// `false` for non-copyable UI chrome inside a pane (top history banners, date/`Earlier`
    /// dividers, and their trailing blank spacers). Such lines remain selectable on screen so
    /// line numbering stays 1:1, but are omitted when copying text.
    pub copyable: bool,
}

/// Collection of rendered visual lines for one selectable pane.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SelectableLines {
    lines: Vec<SelectableLine>,
}

impl SelectableLines {
    /// Creates an empty line collection.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all stored lines while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Appends a single [`SelectableLine`].
    pub fn push(&mut self, line: SelectableLine) {
        self.lines.push(line);
    }

    /// Appends an empty separator line (`continued = false`, `copyable = true`).
    pub fn push_blank(&mut self) {
        self.lines.push(SelectableLine {
            text: String::new(),
            x_offset: 0,
            continued: false,
            join_with_space: false,
            timestamp: None,
            row_index: None,
            copyable: true,
        });
    }

    /// Appends a non-copyable chrome line (such as a history banner, date/Earlier divider, or
    /// its trailing spacer).
    pub fn push_non_copyable(&mut self, text: String) {
        self.lines.push(SelectableLine {
            text,
            x_offset: 0,
            continued: false,
            join_with_space: false,
            timestamp: None,
            row_index: None,
            copyable: false,
        });
    }

    /// Appends a single non-continued line with the given offset and metadata.
    pub fn push_single(
        &mut self,
        text: String,
        x_offset: usize,
        timestamp: Option<Timestamp>,
        row_index: Option<usize>,
    ) {
        self.lines.push(SelectableLine {
            text,
            x_offset,
            continued: false,
            join_with_space: false,
            timestamp,
            row_index,
            copyable: true,
        });
    }

    /// Appends `wrapped` lines produced from `original`, annotating each line's
    /// `(continued, join_with_space)` metadata from `original`.
    pub fn push_wrapped(
        &mut self,
        original: &str,
        wrapped: Vec<String>,
        x_offset: usize,
        timestamp: Option<Timestamp>,
        row_index: Option<usize>,
    ) {
        let breaks = annotate_wrapped_lines(original, &wrapped);
        for (text, (continued, join_with_space)) in wrapped.into_iter().zip(breaks) {
            self.lines.push(SelectableLine {
                text,
                x_offset,
                continued,
                join_with_space,
                timestamp,
                row_index,
                copyable: true,
            });
        }
    }

    /// Appends wrapped `(text, x_offset)` lines produced from `original`.
    pub fn push_wrapped_with_offsets(
        &mut self,
        original: &str,
        wrapped: Vec<(String, usize)>,
        timestamp: Option<Timestamp>,
        row_index: Option<usize>,
    ) {
        let texts: Vec<&str> = wrapped.iter().map(|(s, _)| s.as_str()).collect();
        let breaks = annotate_wrapped_strs(original, &texts);
        for ((text, x_offset), (continued, join_with_space)) in wrapped.into_iter().zip(breaks) {
            self.lines.push(SelectableLine {
                text,
                x_offset,
                continued,
                join_with_space,
                timestamp,
                row_index,
                copyable: true,
            });
        }
    }

    /// Returns `true` when no lines are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Returns the number of stored lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Returns the line at `index`, if present.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&SelectableLine> {
        self.lines.get(index)
    }

    /// Returns all stored lines as a slice.
    #[must_use]
    pub fn as_slice(&self) -> &[SelectableLine] {
        &self.lines
    }
}

/// Screen geometry of a selectable pane captured during the latest frame draw (zero allocations).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaneViewport {
    /// Content area rectangle (`text_area`, excluding scrollbar, borders, headers, and inputs).
    pub area: Rect,
    /// First drawn row's terminal `y` coordinate (accounts for bottom-alignment on short lists).
    pub y_base: u16,
    /// Index in [`SelectableLines`] rendered at `y_base`.
    pub scroll_top: usize,
    /// Number of visible lines rendered starting at `y_base`.
    pub visible_lines: usize,
}

impl PaneViewport {
    /// Returns `true` when `(x, y)` lies inside this pane's selectable content rectangle.
    #[must_use]
    pub const fn contains(self, x: u16, y: u16) -> bool {
        self.area.width > 0
            && self.area.height > 0
            && x >= self.area.x
            && x < self.area.x.saturating_add(self.area.width)
            && y >= self.area.y
            && y < self.area.y.saturating_add(self.area.height)
    }

    /// Maps screen coordinates `(x, y)` into content-relative `(line, col)` clamped to this pane.
    #[must_use]
    pub fn map_point(self, total_lines: usize, x: u16, y: u16) -> Option<(usize, usize)> {
        if self.area.width == 0
            || self.area.height == 0
            || self.visible_lines == 0
            || total_lines == 0
        {
            return None;
        }
        let max_x = self
            .area
            .x
            .saturating_add(self.area.width.saturating_sub(1));
        let clamped_x = x.clamp(self.area.x, max_x);
        let col = usize::from(clamped_x.saturating_sub(self.area.x));

        let last_visible_y = self
            .y_base
            .saturating_add(self.visible_lines.saturating_sub(1) as u16);
        let row_offset = if y <= self.y_base {
            0usize
        } else if y >= last_visible_y {
            self.visible_lines.saturating_sub(1)
        } else {
            usize::from(y.saturating_sub(self.y_base))
        };
        let line = self
            .scroll_top
            .saturating_add(row_offset)
            .min(total_lines.saturating_sub(1));
        Some((line, col))
    }
}

/// Cached [`SelectableLines`] and rendered [`PaneViewport`] for a single pane.
#[derive(Debug, Default)]
pub(crate) struct PaneSelectionCache {
    pub(crate) lines: SelectableLines,
    pub(crate) viewport: PaneViewport,
    pub(crate) fingerprint: Option<u64>,
}

/// Live-tab selection state and per-pane line caches.
#[derive(Debug, Default)]
pub(crate) struct LiveSelectionState {
    pub(crate) selection: Option<Selection>,
    pub(crate) dragging: bool,
    pub(crate) copied_until: Option<Instant>,
    pending_translation_remap: Option<((usize, usize), (usize, usize))>,
    pub(crate) translation: PaneSelectionCache,
    pub(crate) notes: PaneSelectionCache,
    pub(crate) summary: PaneSelectionCache,
    pub(crate) say: PaneSelectionCache,
}

impl LiveSelectionState {
    pub(crate) fn clear(&mut self) -> bool {
        let had = self.selection.is_some() || self.dragging;
        self.selection = None;
        self.dragging = false;
        self.pending_translation_remap = None;
        had
    }

    pub(crate) fn clear_if_pane(&mut self, pane: SelectablePane) -> bool {
        if self.selection.is_some_and(|s| s.pane == pane) {
            self.clear()
        } else {
            false
        }
    }

    pub(crate) fn pane_cache(&self, pane: SelectablePane) -> &PaneSelectionCache {
        match pane {
            SelectablePane::Translation => &self.translation,
            SelectablePane::Notes => &self.notes,
            SelectablePane::Summary => &self.summary,
            SelectablePane::Say => &self.say,
        }
    }

    pub(crate) fn pane_cache_mut(&mut self, pane: SelectablePane) -> &mut PaneSelectionCache {
        match pane {
            SelectablePane::Translation => &mut self.translation,
            SelectablePane::Notes => &mut self.notes,
            SelectablePane::Summary => &mut self.summary,
            SelectablePane::Say => &mut self.say,
        }
    }

    /// Captures the `(row_index + prepended, offset_within_row)` anchors for an active
    /// Translation selection before `prepended` older history rows are spliced at the top.
    pub(crate) fn capture_translation_prepend_anchor(&mut self, prepended: usize) {
        if prepended == 0 {
            return;
        }
        let Some(sel) = self.selection else {
            return;
        };
        if sel.pane != SelectablePane::Translation {
            return;
        }
        if let Some((a, h)) = self.pending_translation_remap {
            self.pending_translation_remap = Some(((a.0 + prepended, a.1), (h.0 + prepended, h.1)));
            return;
        }
        let anchor_loc = line_to_row_offset(&self.translation.lines, sel.anchor.0);
        let head_loc = line_to_row_offset(&self.translation.lines, sel.head.0);
        if let (Some((ar, ao)), Some((hr, ho))) = (anchor_loc, head_loc) {
            self.pending_translation_remap = Some((
                (ar.saturating_add(prepended), ao),
                (hr.saturating_add(prepended), ho),
            ));
        }
    }

    pub(crate) fn apply_pending_translation_remap(&mut self) {
        let Some(((ar, ao), (hr, ho))) = self.pending_translation_remap.take() else {
            return;
        };
        let Some(ref mut sel) = self.selection else {
            return;
        };
        if sel.pane != SelectablePane::Translation {
            return;
        }
        let new_anchor = row_offset_to_line(&self.translation.lines, ar, ao);
        let new_head = row_offset_to_line(&self.translation.lines, hr, ho);
        if let (Some(al), Some(hl)) = (new_anchor, new_head) {
            sel.anchor.0 = al;
            sel.head.0 = hl;
        }
    }

    /// Keeps a Translation selection anchored to the same text when `drop_rows` oldest rows are
    /// evicted from the top of `LiveScreen::rows`.
    pub(crate) fn on_translation_rows_evicted(&mut self, drop_rows: usize) {
        if drop_rows == 0 {
            return;
        }
        let Some(ref mut sel) = self.selection else {
            return;
        };
        if sel.pane != SelectablePane::Translation {
            return;
        }
        let drop_lines = self
            .translation
            .lines
            .as_slice()
            .iter()
            .position(|line| line.row_index.is_some_and(|idx| idx >= drop_rows));
        match drop_lines {
            Some(delta) if sel.anchor.0 >= delta && sel.head.0 >= delta => {
                sel.anchor.0 -= delta;
                sel.head.0 -= delta;
            }
            _ => {
                self.selection = None;
                self.dragging = false;
                self.pending_translation_remap = None;
            }
        }
    }
}

fn line_to_row_offset(lines: &SelectableLines, line_idx: usize) -> Option<(usize, usize)> {
    let row = lines.get(line_idx)?.row_index?;
    let first = lines
        .as_slice()
        .iter()
        .position(|l| l.row_index == Some(row))?;
    Some((row, line_idx.saturating_sub(first)))
}

fn row_offset_to_line(lines: &SelectableLines, row: usize, offset: usize) -> Option<usize> {
    let first = lines
        .as_slice()
        .iter()
        .position(|l| l.row_index == Some(row))?;
    let target = first.saturating_add(offset);
    if target < lines.len() {
        Some(target)
    } else {
        Some(first)
    }
}

/// Computes `(continued, join_with_space)` for each wrapped line produced from `original`.
#[must_use]
pub fn annotate_wrapped_lines(original: &str, wrapped: &[String]) -> Vec<(bool, bool)> {
    let refs: Vec<&str> = wrapped.iter().map(String::as_str).collect();
    annotate_wrapped_strs(original, &refs)
}

fn annotate_wrapped_strs(original: &str, wrapped: &[&str]) -> Vec<(bool, bool)> {
    let mut out = Vec::with_capacity(wrapped.len());
    let bytes = original.as_bytes();
    let mut pos = 0usize;

    for (idx, &line) in wrapped.iter().enumerate() {
        if line.is_empty() {
            while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\r') {
                pos += 1;
            }
            if pos < bytes.len() && bytes[pos] == b'\n' {
                pos += 1;
            }
            out.push((false, false));
            continue;
        }

        let mut saw_newline = false;
        let mut saw_space = false;
        while pos < bytes.len() {
            match bytes[pos] {
                b' ' => {
                    saw_space = true;
                    pos += 1;
                }
                b'\r' => {
                    pos += 1;
                }
                b'\n' => {
                    saw_newline = true;
                    saw_space = false;
                    pos += 1;
                }
                _ => break,
            }
        }

        let continued = idx > 0 && !saw_newline;
        let join_with_space = continued && saw_space;
        out.push((continued, join_with_space));

        // Advance `pos` through `original` matching the characters of `line`.
        for ch in line.chars() {
            if ch == ' ' {
                while pos < bytes.len() && bytes[pos] == b' ' {
                    pos += 1;
                }
            } else if original[pos..].starts_with(ch) {
                pos += ch.len_utf8();
            } else if let Some(rel) = original[pos..].find(ch) {
                pos += rel + ch.len_utf8();
            }
        }
    }

    out
}

/// Extracts the selected text from `lines`, joining wrapped continuation lines without newlines,
/// inserting a single space only when the original wrap point had a space, and omitting
/// non-copyable chrome lines (banners and date/`Earlier` dividers) (`keep-plan` 3.5).
#[must_use]
pub fn extract_selected_text(lines: &SelectableLines, selection: Selection) -> String {
    let (start, end) = selection.ordered();
    let mut out = String::new();
    let mut has_prev = false;
    let mut pending_blank = false;

    for line_idx in start.0..=end.0 {
        let Some(line) = lines.get(line_idx) else {
            continue;
        };
        if !line.copyable {
            continue;
        }
        if line.text.is_empty() {
            if has_prev {
                pending_blank = true;
            }
            continue;
        }
        let slice = slice_line_for_selection(line, line_idx, start, end);
        if has_prev {
            if pending_blank {
                if !slice.is_empty() {
                    out.push_str("\n\n");
                }
                pending_blank = false;
            } else if line.continued {
                if line.join_with_space && !out.is_empty() && !slice.is_empty() {
                    out.push(' ');
                }
            } else if !slice.is_empty() {
                out.push('\n');
            }
        }
        if !slice.is_empty() {
            out.push_str(slice);
            has_prev = true;
        }
    }

    out
}

fn line_col_bounds(line_idx: usize, start: (usize, usize), end: (usize, usize)) -> (usize, usize) {
    let min_col = if line_idx == start.0 { start.1 } else { 0 };
    let max_col = if line_idx == end.0 { end.1 } else { usize::MAX };
    (min_col, max_col)
}

fn slice_line_for_selection(
    line: &SelectableLine,
    line_idx: usize,
    start: (usize, usize),
    end: (usize, usize),
) -> &str {
    if line.text.is_empty() {
        return "";
    }
    let (min_col, max_col) = line_col_bounds(line_idx, start, end);
    let mut col = line.x_offset;
    let mut byte_start: Option<usize> = None;
    let mut byte_end = 0usize;
    let mut prev_selected = false;

    for (byte_idx, ch) in line.text.char_indices() {
        let cw = ch.width().unwrap_or(0);
        let selected = if cw == 0 {
            prev_selected
        } else {
            let ch_end = col.saturating_add(cw);
            let overlaps = col <= max_col && ch_end > min_col;
            col = ch_end;
            overlaps
        };
        if selected {
            if byte_start.is_none() {
                byte_start = Some(byte_idx);
            }
            byte_end = byte_idx.saturating_add(ch.len_utf8());
        }
        prev_selected = selected;
    }

    match byte_start {
        Some(s) if s < byte_end => &line.text[s..byte_end],
        _ => "",
    }
}

/// Computes the half-open `[start_col, end_col)` cell range to highlight on `line_idx`, snapped to
/// full display-width character boundaries so wide Hangul/CJK characters are never split.
#[must_use]
pub fn selected_cell_range_for_line(
    line: &SelectableLine,
    line_idx: usize,
    start: (usize, usize),
    end: (usize, usize),
) -> Option<(usize, usize)> {
    if line_idx < start.0 || line_idx > end.0 || line.text.is_empty() {
        return None;
    }
    let (min_col, max_col) = line_col_bounds(line_idx, start, end);
    let mut col = line.x_offset;
    let mut hl_start: Option<usize> = None;
    let mut hl_end = 0usize;

    for ch in line.text.chars() {
        let cw = ch.width().unwrap_or(0);
        if cw == 0 {
            continue;
        }
        let ch_end = col.saturating_add(cw);
        if col <= max_col && ch_end > min_col {
            if hl_start.is_none() {
                hl_start = Some(col);
            }
            hl_end = ch_end;
        }
        col = ch_end;
    }

    hl_start.filter(|&s| s < hl_end).map(|s| (s, hl_end))
}

/// Applies the theme's selection highlight style onto cells covered by `selection` inside `buf`.
pub(crate) fn apply_selection_highlight(
    pane: SelectablePane,
    viewport: PaneViewport,
    lines: &SelectableLines,
    selection: Option<Selection>,
    theme: Theme,
    buf: &mut Buffer,
) {
    let Some(sel) = selection else {
        return;
    };
    if sel.pane != pane || viewport.visible_lines == 0 || viewport.area.width == 0 {
        return;
    }

    let (start, end) = sel.ordered();
    let max_cols = usize::from(viewport.area.width);
    let style = theme.selected();

    for row_offset in 0..viewport.visible_lines {
        let line_idx = viewport.scroll_top.saturating_add(row_offset);
        if line_idx < start.0 || line_idx > end.0 {
            continue;
        }
        let Some(line) = lines.get(line_idx) else {
            continue;
        };
        let Some((col_start, col_end)) = selected_cell_range_for_line(line, line_idx, start, end)
        else {
            continue;
        };
        let y = viewport.y_base.saturating_add(row_offset as u16);
        let clipped_end = col_end.min(max_cols);
        for col in col_start..clipped_end {
            let x = viewport.area.x.saturating_add(col as u16);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(style);
            }
        }
    }
}

/// Returns the inclusive `(from, to)` timestamp range of entries spanned by a Translation-pane
/// selection (`keep-plan` sections 3.4 & 3.5). Returns `None` for non-Translation selections or
/// selections covering no timestamped entries.
#[must_use]
pub fn selection_time_range(
    lines: &SelectableLines,
    selection: Selection,
) -> Option<(Timestamp, Timestamp)> {
    if selection.pane != SelectablePane::Translation {
        return None;
    }
    let (start_line, end_line) = selection.line_range();
    let mut from: Option<Timestamp> = None;
    let mut to: Option<Timestamp> = None;

    for line_idx in start_line..=end_line {
        let Some(ts) = lines.get(line_idx).and_then(|l| l.timestamp) else {
            continue;
        };
        if from.is_none() {
            from = Some(ts);
        }
        to = Some(ts);
    }

    match (from, to) {
        (Some(a), Some(b)) => Some((a.min(b), a.max(b))),
        _ => None,
    }
}

fn hash_row_state_kind(kind: RowStateKind, h: &mut DefaultHasher) {
    (kind as u8).hash(h);
}

fn hash_speaker(speaker: Option<Speaker>, h: &mut DefaultHasher) {
    let tag: u8 = match speaker {
        None => 0,
        Some(Speaker::Them) => 1,
        Some(Speaker::Me) => 2,
        Some(Speaker::Unknown) => 3,
    };
    tag.hash(h);
}

fn date_divider_for_row(
    row_meta: &[RowMeta],
    idx: usize,
    local_offset: UtcOffset,
) -> Option<String> {
    let meta = row_meta.get(idx)?;
    if !row_meta.iter().any(|m| m.is_older) {
        return None;
    }
    let cur_date = local_ymd(meta.at, local_offset)?;
    if idx == 0 {
        let newest_date = local_ymd(row_meta.last()?.at, local_offset)?;
        if meta.is_older && cur_date != newest_date {
            return Some(format_date_divider_ymd(cur_date));
        }
        return None;
    }
    let prev = row_meta.get(idx - 1)?;
    if !prev.is_older && !meta.is_older {
        return None;
    }
    let prev_date = local_ymd(prev.at, local_offset)?;
    if cur_date != prev_date {
        Some(format_date_divider_ymd(cur_date))
    } else if prev.is_older && !meta.is_older {
        Some(HISTORY_EARLIER_DIVIDER.to_string())
    } else {
        None
    }
}

fn translation_fingerprint(
    rows: &[FormattedRow],
    row_meta: &[RowMeta],
    rows_version: u64,
    top_banner: Option<&str>,
    local_offset: UtcOffset,
    width: usize,
    dialogue_mode: bool,
) -> u64 {
    let mut h = DefaultHasher::new();
    rows_version.hash(&mut h);
    width.hash(&mut h);
    dialogue_mode.hash(&mut h);
    top_banner.hash(&mut h);
    local_offset.whole_seconds().hash(&mut h);
    rows.len().hash(&mut h);
    row_meta.len().hash(&mut h);
    let older_count = row_meta.iter().take_while(|m| m.is_older).count();
    older_count.hash(&mut h);
    if let Some(first) = rows.first() {
        first.source.hash(&mut h);
        first.translation.hash(&mut h);
        hash_row_state_kind(first.state_kind, &mut h);
        hash_speaker(first.speaker, &mut h);
    }
    if let Some(meta) = row_meta.first() {
        meta.at.as_millis().hash(&mut h);
        meta.is_older.hash(&mut h);
    }
    if let Some(last) = rows.last() {
        last.source.hash(&mut h);
        last.translation.hash(&mut h);
        hash_row_state_kind(last.state_kind, &mut h);
        hash_speaker(last.speaker, &mut h);
    }
    if let Some(meta) = row_meta.last() {
        meta.at.as_millis().hash(&mut h);
        meta.is_older.hash(&mut h);
    }
    h.finish()
}

/// Rebuilds the Translation pane's [`SelectableLines`] only when its inputs changed, records its
/// latest rendered [`PaneViewport`], and applies any pending selection remap from `HistoryOlder`.
pub(crate) fn sync_translation_selectable_lines(
    selection: &mut LiveSelectionState,
    rows: &[FormattedRow],
    row_meta: &[RowMeta],
    rows_version: u64,
    top_banner: Option<&str>,
    local_offset: UtcOffset,
    viewport: PaneViewport,
) {
    selection.translation.viewport = viewport;
    let width = usize::from(viewport.area.width);
    if width == 0 || rows.is_empty() {
        if !selection.translation.lines.is_empty() || selection.translation.fingerprint.is_some() {
            selection.translation.lines.clear();
            selection.translation.fingerprint = None;
        }
        return;
    }

    let dialogue_mode = rows.iter().any(|r| r.speaker.is_some());
    let fp = translation_fingerprint(
        rows,
        row_meta,
        rows_version,
        top_banner,
        local_offset,
        width,
        dialogue_mode,
    );
    if selection.translation.fingerprint == Some(fp) {
        return;
    }

    selection.translation.lines.clear();
    if let Some(banner) = top_banner {
        selection
            .translation
            .lines
            .push_non_copyable(truncate_to_width(banner, width));
        selection.translation.lines.push_non_copyable(String::new());
    }
    if dialogue_mode {
        fill_dialogue_selectable_lines(
            &mut selection.translation.lines,
            rows,
            row_meta,
            local_offset,
            width,
        );
    } else {
        fill_standard_selectable_lines(
            &mut selection.translation.lines,
            rows,
            row_meta,
            local_offset,
            width,
        );
    }
    selection.translation.fingerprint = Some(fp);
    selection.apply_pending_translation_remap();
}

fn fill_standard_selectable_lines(
    out: &mut SelectableLines,
    rows: &[FormattedRow],
    row_meta: &[RowMeta],
    local_offset: UtcOffset,
    width: usize,
) {
    for (idx, row) in rows.iter().enumerate() {
        if idx > 0 {
            out.push_blank();
        }
        if let Some(div) = date_divider_for_row(row_meta, idx, local_offset) {
            out.push_non_copyable(truncate_to_width(&div, width));
            out.push_non_copyable(String::new());
        }
        let ts = row_meta.get(idx).map(|m| m.at);
        if !row.translation.is_empty() {
            let wrapped = wrap_text(&row.translation, width);
            out.push_wrapped(&row.translation, wrapped, 0, ts, Some(idx));
        }
        let wrapped_src = wrap_text(&row.source, width);
        out.push_wrapped(&row.source, wrapped_src, 0, ts, Some(idx));
    }
}

fn fill_dialogue_selectable_lines(
    out: &mut SelectableLines,
    rows: &[FormattedRow],
    row_meta: &[RowMeta],
    local_offset: UtcOffset,
    width: usize,
) {
    let item_w = dialogue_item_width(width);
    for (idx, row) in rows.iter().enumerate() {
        if idx > 0 {
            out.push_blank();
        }
        if let Some(div) = date_divider_for_row(row_meta, idx, local_offset) {
            out.push_non_copyable(truncate_to_width(&div, width));
            out.push_non_copyable(String::new());
        }
        let ts = row_meta.get(idx).map(|m| m.at);
        if row.speaker == Some(Speaker::Me) {
            let src_aligned: Vec<(String, usize)> = wrap_right_aligned(&row.source, width)
                .into_iter()
                .map(|a| (a.text, a.x_offset))
                .collect();
            out.push_wrapped_with_offsets(&row.source, src_aligned, ts, Some(idx));
            if !row.translation.is_empty() {
                let tr_aligned: Vec<(String, usize)> = wrap_right_aligned(&row.translation, width)
                    .into_iter()
                    .map(|a| (a.text, a.x_offset))
                    .collect();
                out.push_wrapped_with_offsets(&row.translation, tr_aligned, ts, Some(idx));
            }
        } else {
            if !row.translation.is_empty() {
                let wrapped = wrap_text(&row.translation, item_w);
                out.push_wrapped(&row.translation, wrapped, 0, ts, Some(idx));
            }
            let wrapped_src = wrap_text(&row.source, item_w);
            out.push_wrapped(&row.source, wrapped_src, 0, ts, Some(idx));
        }
    }
}

fn hash_summary_and_review(notes: &NotesView, h: &mut DefaultHasher) {
    match &notes.summary {
        SummaryState::Idle => 0u8.hash(h),
        SummaryState::Generating { text } => {
            1u8.hash(h);
            text.hash(h);
        }
        SummaryState::Done { at, markdown } => {
            2u8.hash(h);
            at.as_millis().hash(h);
            markdown.hash(h);
        }
        SummaryState::Failed { message } => {
            3u8.hash(h);
            message.hash(h);
        }
    }
    if let Some((review_text, is_error)) = format_review_state(&notes.review) {
        review_text.hash(h);
        is_error.hash(h);
    }
}

fn notes_fingerprint(params: &NotesSelectableParams<'_>, width: usize) -> u64 {
    let mut h = DefaultHasher::new();
    width.hash(&mut h);
    params.include_summary.hash(&mut h);
    params.notes_enabled.hash(&mut h);
    params.summary_key.hash(&mut h);
    params.local_offset.whole_seconds().hash(&mut h);
    params
        .notes
        .id
        .as_ref()
        .map(|id| id.0.as_str())
        .hash(&mut h);
    params.notes.lines.hash(&mut h);
    params.notes.keynotes.len().hash(&mut h);
    for kn in &params.notes.keynotes {
        kn.at.as_millis().hash(&mut h);
        kn.kind.hash(&mut h);
        kn.text.hash(&mut h);
    }
    hash_summary_and_review(params.notes, &mut h);
    h.finish()
}

fn summary_fingerprint(notes: &NotesView, width: usize) -> u64 {
    let mut h = DefaultHasher::new();
    width.hash(&mut h);
    hash_summary_and_review(notes, &mut h);
    h.finish()
}

struct NotesSelectableParams<'a> {
    notes: &'a NotesView,
    notes_enabled: bool,
    summary_key: &'a str,
    local_offset: UtcOffset,
    viewport: PaneViewport,
    include_summary: bool,
}

/// Rebuilds the Notes pane's [`SelectableLines`] (combined keynotes + summary when unsplit) only
/// when its content or width changed, and records its latest rendered [`PaneViewport`].
pub(crate) fn sync_notes_selectable_lines(
    cache: &mut PaneSelectionCache,
    notes: &NotesView,
    notes_enabled: bool,
    summary_key: &str,
    local_offset: UtcOffset,
    viewport: PaneViewport,
) {
    sync_notes_selectable_inner(
        cache,
        NotesSelectableParams {
            notes,
            notes_enabled,
            summary_key,
            local_offset,
            viewport,
            include_summary: true,
        },
    );
}

/// Rebuilds the split Notes key-points sub-pane's [`SelectableLines`] (key points only, excluding
/// summary/review) only when its content or width changed, and records its latest [`PaneViewport`].
pub(crate) fn sync_notes_keynotes_selectable_lines(
    cache: &mut PaneSelectionCache,
    notes: &NotesView,
    notes_enabled: bool,
    summary_key: &str,
    local_offset: UtcOffset,
    viewport: PaneViewport,
) {
    sync_notes_selectable_inner(
        cache,
        NotesSelectableParams {
            notes,
            notes_enabled,
            summary_key,
            local_offset,
            viewport,
            include_summary: false,
        },
    );
}

fn sync_notes_selectable_inner(cache: &mut PaneSelectionCache, params: NotesSelectableParams<'_>) {
    cache.viewport = params.viewport;
    let width = usize::from(params.viewport.area.width);
    if width == 0 || params.viewport.area.height == 0 {
        if !cache.lines.is_empty() || cache.fingerprint.is_some() {
            cache.lines.clear();
            cache.fingerprint = None;
        }
        return;
    }

    let fp = notes_fingerprint(&params, width);
    if cache.fingerprint == Some(fp) {
        return;
    }

    cache.lines.clear();
    fill_notes_keynotes_selectable_lines(&mut cache.lines, &params, width);
    if params.include_summary {
        append_notes_summary_selectable(&mut cache.lines, params.notes, params.local_offset, width);
    }
    cache.fingerprint = Some(fp);
}

/// Rebuilds the split Summary sub-pane's [`SelectableLines`] (excluding the divider/header row)
/// only when its content or width changed, and records its latest [`PaneViewport`].
pub(crate) fn sync_summary_selectable_lines(
    cache: &mut PaneSelectionCache,
    notes: &NotesView,
    viewport: PaneViewport,
) {
    cache.viewport = viewport;
    let width = usize::from(viewport.area.width);
    if width == 0 || viewport.area.height == 0 {
        if !cache.lines.is_empty() || cache.fingerprint.is_some() {
            cache.lines.clear();
            cache.fingerprint = None;
        }
        return;
    }

    let fp = summary_fingerprint(notes, width);
    if cache.fingerprint == Some(fp) {
        return;
    }

    cache.lines.clear();
    fill_summary_body_selectable(&mut cache.lines, notes, width);
    cache.fingerprint = Some(fp);
}

fn fill_notes_keynotes_selectable_lines(
    out: &mut SelectableLines,
    params: &NotesSelectableParams<'_>,
    width: usize,
) {
    let notes = params.notes;
    let notes_enabled = params.notes_enabled;
    let summary_key = params.summary_key;
    let local_offset = params.local_offset;
    let empty_copy = || {
        if notes_enabled {
            NOTES_EMPTY_ENABLED_TEXT.to_string()
        } else if summary_key == RebindableAction::Summary.default_key() {
            NOTES_EMPTY_DISABLED_TEXT.to_string()
        } else {
            format!("Live notes are off. Press {summary_key} for a summary.")
        }
    };

    if notes.id.is_none()
        && notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
    {
        let copy = empty_copy();
        let wrapped = wrap_text(&copy, width);
        out.push_wrapped(&copy, wrapped, 0, None, None);
        return;
    }

    for kn in &notes.keynotes {
        let hm = format_note_hm(kn.at, local_offset);
        let prefix = crate::screens::live::notes::keynote_prefix_text(&hm, kn.kind);
        let prefix_w = display_width(&prefix);
        let indent_w = if width > prefix_w + 4 { prefix_w } else { 0 };
        let text_w = width.saturating_sub(indent_w).max(1);
        let wrapped = wrap_text(&kn.text, text_w);
        if wrapped.is_empty() {
            out.push_single(prefix, 0, None, None);
        } else {
            let breaks = annotate_wrapped_lines(&kn.text, &wrapped);
            for (idx, (chunk, (continued, join_with_space))) in
                wrapped.into_iter().zip(breaks).enumerate()
            {
                if idx == 0 {
                    out.push(SelectableLine {
                        text: format!("{prefix}{chunk}"),
                        x_offset: 0,
                        continued: false,
                        join_with_space: false,
                        timestamp: None,
                        row_index: None,
                        copyable: true,
                    });
                } else {
                    out.push(SelectableLine {
                        text: chunk,
                        x_offset: indent_w,
                        continued,
                        join_with_space,
                        timestamp: None,
                        row_index: None,
                        copyable: true,
                    });
                }
            }
        }
    }

    if notes.keynotes.is_empty()
        && matches!(notes.summary, SummaryState::Idle)
        && matches!(notes.review, rtt_core::ReviewState::Idle)
    {
        let copy = empty_copy();
        let wrapped = wrap_text(&copy, width);
        out.push_wrapped(&copy, wrapped, 0, None, None);
    }
}

fn fill_summary_body_selectable(out: &mut SelectableLines, notes: &NotesView, width: usize) {
    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if !text.trim().is_empty() {
                append_notes_markdown_selectable(out, text, width);
            }
        }
        SummaryState::Done { markdown, .. } => {
            if !markdown.trim().is_empty() {
                append_notes_markdown_selectable(out, markdown, width);
            }
        }
        SummaryState::Failed { message } => {
            let wrapped = wrap_text(message, width);
            out.push_wrapped(message, wrapped, 0, None, None);
        }
    }

    if let Some((review_text, _)) = format_review_state(&notes.review) {
        if !out.is_empty() {
            out.push_blank();
        }
        let wrapped = wrap_text(&review_text, width);
        out.push_wrapped(&review_text, wrapped, 0, None, None);
    }
}

fn append_notes_summary_selectable(
    out: &mut SelectableLines,
    notes: &NotesView,
    local_offset: UtcOffset,
    width: usize,
) {
    match &notes.summary {
        SummaryState::Idle => {}
        SummaryState::Generating { text } => {
            if !out.is_empty() {
                out.push_blank();
            }
            out.push_single(NOTES_WRITING_SUMMARY_TEXT.to_string(), 0, None, None);
            if !text.trim().is_empty() {
                out.push_blank();
                append_notes_markdown_selectable(out, text, width);
            }
        }
        SummaryState::Done { at, markdown } => {
            if !out.is_empty() {
                out.push_blank();
            }
            let hm = format_note_hm(*at, local_offset);
            let label = format!("Summary · {hm}");
            out.push_single(label, 0, None, None);
            if !markdown.trim().is_empty() {
                out.push_blank();
                append_notes_markdown_selectable(out, markdown, width);
            }
        }
        SummaryState::Failed { message } => {
            if !out.is_empty() {
                out.push_blank();
            }
            let wrapped = wrap_text(message, width);
            out.push_wrapped(message, wrapped, 0, None, None);
        }
    }

    if let Some((review_text, _)) = format_review_state(&notes.review) {
        if !out.is_empty() {
            out.push_blank();
        }
        let wrapped = wrap_text(&review_text, width);
        out.push_wrapped(&review_text, wrapped, 0, None, None);
    }
}

fn append_notes_markdown_selectable(out: &mut SelectableLines, markdown: &str, width: usize) {
    let start_len = out.len();
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_end().trim_start();
        if trimmed.is_empty() {
            if out.len() > start_len && !out.as_slice().last().is_some_and(|l| l.text.is_empty()) {
                out.push_blank();
            }
            continue;
        }

        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                let heading_text = rest.trim();
                if !heading_text.is_empty() {
                    let wrapped = wrap_text(heading_text, width);
                    out.push_wrapped(heading_text, wrapped, 0, None, None);
                }
                continue;
            }
        }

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
                out.push_single(marker.to_string(), 0, None, None);
            } else {
                let breaks = annotate_wrapped_lines(item_text, &wrapped);
                for (idx, (chunk, (continued, join_with_space))) in
                    wrapped.into_iter().zip(breaks).enumerate()
                {
                    if idx == 0 {
                        out.push(SelectableLine {
                            text: format!("{marker}{chunk}"),
                            x_offset: 0,
                            continued: false,
                            join_with_space: false,
                            timestamp: None,
                            row_index: None,
                            copyable: true,
                        });
                    } else {
                        out.push(SelectableLine {
                            text: chunk,
                            x_offset: indent_w,
                            continued,
                            join_with_space,
                            timestamp: None,
                            row_index: None,
                            copyable: true,
                        });
                    }
                }
            }
        } else {
            let wrapped = wrap_text(trimmed, width);
            out.push_wrapped(trimmed, wrapped, 0, None, None);
        }
    }

    while out.len() > start_len && out.as_slice().last().is_some_and(|l| l.text.is_empty()) {
        out.lines.pop();
    }
}

/// Builds [`SelectableLines`] for the Say entry list in exact line-index lockstep with
/// `build_say_entry_lines` (called only when the Say line cache rebuilds).
#[must_use]
pub(crate) fn build_say_selectable_lines(
    entries: &[SayEntry],
    copied_id: Option<rtt_core::ComposeId>,
    width: usize,
) -> SelectableLines {
    let mut out = SelectableLines::new();
    if width == 0 || entries.is_empty() {
        return out;
    }

    let copied_suffix_w = 1usize.saturating_add(display_width(COPIED_LABEL));

    for entry in entries {
        let src_wrapped = wrap_text(&entry.source, width);
        out.push_wrapped(&entry.source, src_wrapped, 0, None, None);

        match &entry.state {
            ComposeState::Translating => {
                out.push_single(
                    truncate_to_width(SAY_TRANSLATING_TEXT, width),
                    0,
                    None,
                    None,
                );
            }
            ComposeState::Done { text, .. } => {
                let is_copied = copied_id == Some(entry.id);
                let wrapped = wrap_text(text, width);
                let total = wrapped.len();
                let mut copied_placed = false;
                if total == 0 {
                    if is_copied {
                        // Keep line count aligned without copying the transient "Copied" badge.
                        out.push_blank();
                    }
                } else {
                    let breaks = annotate_wrapped_lines(text, &wrapped);
                    for (line_idx, (line, (continued, join_with_space))) in
                        wrapped.into_iter().zip(breaks).enumerate()
                    {
                        let is_last = line_idx + 1 == total;
                        let line_w = display_width(&line);
                        if is_copied && is_last && line_w.saturating_add(copied_suffix_w) <= width {
                            copied_placed = true;
                        }
                        out.push(SelectableLine {
                            text: line,
                            x_offset: 0,
                            continued,
                            join_with_space,
                            timestamp: None,
                            row_index: None,
                            copyable: true,
                        });
                    }
                    if is_copied && !copied_placed {
                        out.push_blank();
                    }
                }
            }
            ComposeState::Failed { message } => {
                let wrapped = wrap_text(message, width);
                out.push_wrapped(message, wrapped, 0, None, None);
            }
        }
    }

    out
}

impl TuiState {
    /// Returns the active pane-local text selection, if any (`keep-plan` 3.5).
    #[must_use]
    pub fn selection(&self) -> Option<Selection> {
        self.live.selection.selection
    }

    /// Returns `true` while the status-bar `"Copied"` indicator for selection copy is active.
    #[must_use]
    pub fn is_selection_copied(&self) -> bool {
        self.live.selection.copied_until.is_some()
    }

    /// Clears the active text selection (if any) and returns `true` if one was cleared.
    pub fn clear_selection(&mut self) -> bool {
        self.live.selection.clear()
    }

    /// Cancels an in-progress selection drag without disturbing unrelated state.
    pub(crate) fn cancel_selection_drag(&mut self) {
        self.live.selection.dragging = false;
    }

    /// Returns the [`SelectableLines`] currently cached for `pane`.
    #[must_use]
    pub fn pane_selectable_lines(&self, pane: SelectablePane) -> &SelectableLines {
        match pane {
            SelectablePane::Translation => &self.live.selection.translation.lines,
            SelectablePane::Notes => &self.live.selection.notes.lines,
            SelectablePane::Summary => &self.live.selection.summary.lines,
            SelectablePane::Say => self.live.say.selectable_lines(),
        }
    }

    /// Extracts the currently selected text across wrapped lines, if a selection is active.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.live.selection.selection?;
        let lines = self.pane_selectable_lines(sel.pane);
        Some(extract_selected_text(lines, sel))
    }

    /// Returns the inclusive `(from, to)` timestamp range covered by a Translation-pane selection
    /// (`keep-plan` sections 3.4 & 3.5). Returns `None` when nothing is selected or when the
    /// selection belongs to Notes or Say.
    #[must_use]
    pub fn selection_time_range(&self) -> Option<(Timestamp, Timestamp)> {
        let sel = self.live.selection.selection?;
        selection_time_range(&self.live.selection.translation.lines, sel)
    }

    /// Copies the active selection (if any), clears it, and shows `"Copied"` on the status bar
    /// for [`SELECTION_COPY_FEEDBACK_DURATION`].
    pub(crate) fn copy_active_selection(&mut self, now: Instant) -> (bool, TuiAction) {
        let Some(sel) = self.live.selection.selection else {
            return (false, TuiAction::None);
        };
        let text = extract_selected_text(self.pane_selectable_lines(sel.pane), sel);
        self.live.selection.clear();
        if text.is_empty() {
            return (true, TuiAction::None);
        }
        self.live.selection.copied_until = Some(now + SELECTION_COPY_FEEDBACK_DURATION);
        (true, TuiAction::CopyToClipboard(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotate_wrapped_lines_distinguishes_spaces_unbroken_korean_and_newlines() {
        let en = "The quick brown fox";
        let en_wrapped = wrap_text(en, 10);
        assert_eq!(en_wrapped, vec!["The quick", "brown fox"]);
        assert_eq!(
            annotate_wrapped_lines(en, &en_wrapped),
            vec![(false, false), (true, true)]
        );

        let ko_unbroken = "가나다라마바사";
        let ko_wrapped = wrap_text(ko_unbroken, 4);
        assert_eq!(ko_wrapped, vec!["가나", "다라", "마바", "사"]);
        assert_eq!(
            annotate_wrapped_lines(ko_unbroken, &ko_wrapped),
            vec![(false, false), (true, false), (true, false), (true, false)]
        );

        let ko_spaced = "오늘 날씨가 정말 좋아요";
        let ko_sp_wrapped = wrap_text(ko_spaced, 12);
        assert_eq!(ko_sp_wrapped, vec!["오늘 날씨가", "정말 좋아요"]);
        assert_eq!(
            annotate_wrapped_lines(ko_spaced, &ko_sp_wrapped),
            vec![(false, false), (true, true)]
        );

        let multi_para = "First line\nSecond line";
        let para_wrapped = wrap_text(multi_para, 40);
        assert_eq!(para_wrapped, vec!["First line", "Second line"]);
        assert_eq!(
            annotate_wrapped_lines(multi_para, &para_wrapped),
            vec![(false, false), (false, false)]
        );
    }

    #[test]
    fn extract_selected_text_handles_hangul_width_and_continuation_joining() {
        let mut lines = SelectableLines::new();
        let ko = "가나다라마바사";
        lines.push_wrapped(ko, wrap_text(ko, 4), 0, None, None);
        let en = "Hello world again";
        lines.push_wrapped(en, wrap_text(en, 11), 0, None, None);

        // Selecting across col 1 of '가'[0..2) through col 2 of '나'[2..4) selects full "가나".
        let sel_ko = Selection {
            pane: SelectablePane::Translation,
            anchor: (0, 1),
            head: (0, 2),
        };
        assert_eq!(extract_selected_text(&lines, sel_ko), "가나");
        assert_eq!(
            selected_cell_range_for_line(lines.get(0).unwrap(), 0, (0, 1), (0, 2)),
            Some((0, 4))
        );

        // Selecting across wrapped unbroken Korean lines joins with no space.
        let sel_ko_multi = Selection {
            pane: SelectablePane::Translation,
            anchor: (0, 0),
            head: (3, 1),
        };
        assert_eq!(
            extract_selected_text(&lines, sel_ko_multi),
            "가나다라마바사"
        );

        // Selecting across wrapped English lines joins with a single space.
        let sel_en_multi = Selection {
            pane: SelectablePane::Translation,
            anchor: (4, 6),
            head: (5, 4),
        };
        assert_eq!(extract_selected_text(&lines, sel_en_multi), "world again");

        // Selecting across separate entries (non-continued) preserves newline.
        let sel_cross = Selection {
            pane: SelectablePane::Translation,
            anchor: (3, 0),
            head: (4, 4),
        };
        assert_eq!(extract_selected_text(&lines, sel_cross), "사\nHello");
    }
}
